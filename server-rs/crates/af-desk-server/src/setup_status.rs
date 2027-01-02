use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use af_desk_db::write::now_iso;
use af_redact::redact_sensitive_text;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;

use crate::agy_account::resolve_user_home_dir;
pub use crate::providers::agy_usage_probe::HostAgyObservation;
use crate::providers::drivers::build_enriched_path_with_system_dirs;
use crate::providers::{LoginVerification, ProviderDescriptor, SupportedProvider};

const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(300);
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const LOGIN_EXPIRY_WARNING_DAYS: i64 = 3;
const MIN_NODE_MAJOR: u64 = 24;
const MAX_DETAIL_CHARS: usize = 300;
pub(crate) const VERSION_MANAGER_OFFLINE_ENV: [(&str, &str); 2] =
    [("MISE_OFFLINE", "1"), ("AQUA_DISABLE_LAZY_INSTALL", "true")];

/// Fix command shown for a setup check item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetupCommand {
    pub kind: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Detection result for a single CLI tool in `/api/setup/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetupCheck {
    pub id: String,
    pub label: String,
    pub state: String,
    pub installed: bool,
    pub version: Option<String>,
    pub executable_path: Option<String>,
    pub logged_in: Option<bool>,
    pub auth_method: Option<String>,
    pub account: Option<String>,
    pub login_expires_at: Option<String>,
    #[serde(default)]
    pub login_deferred_to_session: bool,
    #[serde(default)]
    pub sdk_required: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub fix: Option<SetupCommand>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub broken: Vec<BrokenExecutable>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BrokenCode {
    DanglingLink,
    NotExecutable,
    ShimTargetMissing,
}

impl BrokenCode {
    pub fn reason(self) -> &'static str {
        match self {
            Self::DanglingLink => "없는 파일을 가리킵니다",
            Self::NotExecutable => "실행 권한이 없습니다",
            Self::ShimTargetMissing => "없는 패키지 파일을 가리킵니다",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrokenExecutable {
    pub path: String,
    pub code: BrokenCode,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeRules {
    Unix,
    Windows,
}

impl ProbeRules {
    pub(crate) const HOST: Self = if cfg!(windows) {
        Self::Windows
    } else {
        Self::Unix
    };
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ExecutableProbe {
    pub(crate) executable: Option<PathBuf>,
    pub(crate) broken: Vec<BrokenExecutable>,
}

/// Warning entry included in `/api/setup/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetupWarning {
    pub id: String,
    pub message: String,
}

/// Response payload for `GET /api/setup/status`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub checked_at: String,
    pub setup_completed: bool,
    pub ready: bool,
    pub checks: Vec<SetupCheck>,
    pub warnings: Vec<SetupWarning>,
}

/// Search path and timeout configuration for CLI setup probes.
#[derive(Debug, Clone)]
pub struct SetupProbeEnv {
    pub path: String,
    pub home: PathBuf,
    pub system_dirs: Vec<PathBuf>,
    pub use_enriched_home_dirs: bool,
    pub command_timeout: Duration,
    pub agy_usage_probe_enabled: bool,
    pub agy_usage_probe_timeout: Duration,
    pub class_b_off_override: Option<bool>,
    pub agy_home_override: Option<PathBuf>,
    pub claude_config_dir_override: Option<PathBuf>,
    pub(crate) probe_rules: ProbeRules,
    pub(crate) host_agy_usage: std::sync::OnceLock<HostAgyObservation>,
    pub(crate) previous_agy_usage: Option<HostAgyObservation>,
}

impl SetupProbeEnv {
    pub fn for_production(data_dir: &Path) -> Self {
        let home = resolve_user_home_dir(data_dir);
        if let Some(bin_dir) = crate::providers::drivers::isolated_bin_dir_from_env() {
            return Self::for_isolated_path(bin_dir, home, DEFAULT_COMMAND_TIMEOUT);
        }
        let path = std::env::var("PATH").unwrap_or_default();
        Self {
            path,
            home,
            system_dirs: vec![
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ],
            use_enriched_home_dirs: true,
            command_timeout: DEFAULT_COMMAND_TIMEOUT,
            agy_usage_probe_enabled: crate::providers::agy_usage_probe::AGY_USAGE_PROBE_ENABLED,
            agy_usage_probe_timeout: crate::providers::agy_usage_probe::AGY_USAGE_PROBE_TIMEOUT,
            class_b_off_override: None,
            agy_home_override: None,
            claude_config_dir_override: None,
            probe_rules: ProbeRules::HOST,
            host_agy_usage: std::sync::OnceLock::new(),
            previous_agy_usage: None,
        }
    }

    pub fn for_isolated_path(bin_dir: PathBuf, home: PathBuf, command_timeout: Duration) -> Self {
        Self {
            path: bin_dir.display().to_string(),
            home,
            system_dirs: Vec::new(),
            use_enriched_home_dirs: false,
            command_timeout,
            agy_usage_probe_enabled: crate::providers::agy_usage_probe::AGY_USAGE_PROBE_ENABLED,
            agy_usage_probe_timeout: command_timeout,
            class_b_off_override: None,
            agy_home_override: None,
            claude_config_dir_override: None,
            probe_rules: ProbeRules::HOST,
            host_agy_usage: std::sync::OnceLock::new(),
            previous_agy_usage: None,
        }
    }

    pub fn with_claude_config_dir_override(mut self, dir: Option<PathBuf>) -> Self {
        self.claude_config_dir_override = dir;
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_agy_usage_probe(mut self, enabled: bool) -> Self {
        self.agy_usage_probe_enabled = enabled;
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_agy_usage_probe_timeout(mut self, timeout: Duration) -> Self {
        self.agy_usage_probe_timeout = timeout;
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_class_b_off(mut self, off: bool) -> Self {
        self.class_b_off_override = Some(off);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_probe_rules(mut self, rules: ProbeRules) -> Self {
        self.probe_rules = rules;
        self
    }

    pub(crate) fn effective_search_path(&self) -> String {
        if !self.use_enriched_home_dirs {
            return self.path.clone();
        }
        let sys_refs: Vec<&Path> = self.system_dirs.iter().map(PathBuf::as_path).collect();
        build_enriched_path_with_system_dirs(Some(&self.home), Some(&self.path), &sys_refs)
    }
}

struct SetupCacheInner {
    cached: Option<(Instant, SetupStatus)>,
    host_agy_usage: Option<HostAgyObservation>,
    ttl: Duration,
    test_env: Option<SetupProbeEnv>,
    stale_providers: Vec<(SupportedProvider, u64)>,
    invalidation_seq: u64,
    invalidated_at: std::collections::HashMap<SupportedProvider, DateTime<Utc>>,
}

impl Default for SetupCacheInner {
    fn default() -> Self {
        Self {
            cached: None,
            host_agy_usage: None,
            ttl: DEFAULT_CACHE_TTL,
            test_env: None,
            stale_providers: Vec::new(),
            invalidation_seq: 0,
            invalidated_at: Default::default(),
        }
    }
}

/// TTL cache and serialized runner for `GET /api/setup/status`.
#[derive(Default)]
pub struct SetupStatusCache {
    inner: Mutex<SetupCacheInner>,
    refresh_lock: tokio::sync::Mutex<()>,
}

impl crate::event_hub::ProviderLoginStatusCache for SetupStatusCache {
    fn invalidate_provider(&self, provider_id: &str) {
        SetupStatusCache::invalidate_provider(self, provider_id);
    }
}

impl SetupStatusCache {
    #[cfg(any(test, feature = "test-support"))]
    pub fn configure_for_test(&self, env: Option<SetupProbeEnv>, ttl: Option<Duration>) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.test_env = env;
        if let Some(custom_ttl) = ttl {
            guard.ttl = custom_ttl;
        }
        guard.cached = None;
        guard.host_agy_usage = None;
        guard.stale_providers.clear();
        guard.invalidated_at.clear();
    }

    pub fn probe_env(&self, data_dir: &Path) -> SetupProbeEnv {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .test_env
            .clone()
            .unwrap_or_else(|| SetupProbeEnv::for_production(data_dir))
    }

    pub fn invalidate_provider(&self, provider_id: &str) {
        let Ok(provider) = SupportedProvider::from_id(provider_id) else {
            return;
        };
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if provider.tracks_host_usage_in_setup_cache() {
            guard.host_agy_usage = None;
        }
        guard.invalidated_at.insert(provider, Utc::now());
        guard.invalidation_seq += 1;
        let seq = guard.invalidation_seq;
        match guard
            .stale_providers
            .iter_mut()
            .find(|(stale, _)| *stale == provider)
        {
            Some(entry) => entry.1 = seq,
            None => guard.stale_providers.push((provider, seq)),
        }
    }

    pub async fn get_status(
        &self,
        data_dir: &Path,
        setup_completed: bool,
        refresh: bool,
    ) -> SetupStatus {
        let disabled_providers = af_desk_db::read_disabled_providers(data_dir);
        if !refresh
            && let Some(cached) = self.read_fresh_cached(setup_completed, &disabled_providers)
        {
            return cached;
        }
        let _refresh_guard = self.refresh_lock.lock().await;
        let disabled_providers = af_desk_db::read_disabled_providers(data_dir);
        if !refresh
            && let Some(cached) = self.read_fresh_cached(setup_completed, &disabled_providers)
        {
            return cached;
        }
        let (mut env, previous, fresh_since, stale) = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let env = guard
                .test_env
                .clone()
                .unwrap_or_else(|| SetupProbeEnv::for_production(data_dir));
            let previous = guard.cached.as_ref().map(|(_, s)| s.clone());
            let fresh_since = guard
                .cached
                .as_ref()
                .map(|(at, _)| *at)
                .filter(|at| at.elapsed() < guard.ttl);
            (env, previous, fresh_since, guard.stale_providers.clone())
        };

        let agy_disabled = crate::providers::host_usage_provider()
            .is_some_and(|p| af_desk_db::is_provider_disabled(p.id(), &disabled_providers));
        env.agy_usage_probe_enabled &= refresh && !agy_disabled;
        env.host_agy_usage.take();
        env.previous_agy_usage = self.host_agy_usage();
        if !refresh
            && !stale.is_empty()
            && let (Some(cached_at), Some(prev)) = (fresh_since, previous.as_ref())
        {
            let providers: Vec<SupportedProvider> =
                stale.iter().map(|(provider, _)| *provider).collect();
            let status = refresh_provider_checks(
                &env,
                setup_completed,
                prev,
                &providers,
                &disabled_providers,
            )
            .await;
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if agy_disabled {
                guard.host_agy_usage = None;
            }
            guard.cached = Some((cached_at, status.clone()));
            guard.stale_providers.retain(|entry| !stale.contains(entry));
            return status;
        }

        let status = run_all_checks(
            &env,
            setup_completed,
            previous.as_ref(),
            &disabled_providers,
        )
        .await;
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.cached = Some((Instant::now(), status.clone()));
        guard.stale_providers.retain(|entry| !stale.contains(entry));
        if agy_disabled {
            guard.host_agy_usage = None;
        } else if env.agy_usage_probe_enabled
            && !guard
                .stale_providers
                .iter()
                .any(|(p, _)| p.tracks_host_usage_in_setup_cache())
        {
            guard.host_agy_usage = env.host_agy_usage.take();
        }
        status
    }

    pub(crate) fn host_agy_usage(&self) -> Option<HostAgyObservation> {
        let guard = self.inner.lock().ok()?;
        guard
            .host_agy_usage
            .as_ref()
            .filter(|o| o.is_fresh(guard.ttl))
            .cloned()
    }

    pub fn host_observation_current(&self, provider: SupportedProvider, observed_at: &str) -> bool {
        let Ok(guard) = self.inner.lock() else {
            return false;
        };
        guard
            .invalidated_at
            .get(&provider)
            .is_none_or(|at| DateTime::parse_from_rfc3339(observed_at).is_ok_and(|obs| obs > *at))
    }

    pub async fn confirm_manual_host_login(
        &self,
        provider: SupportedProvider,
        env: &SetupProbeEnv,
        data_dir: &Path,
        started_at: DateTime<Utc>,
    ) -> bool {
        let _refresh = self.refresh_lock.lock().await;
        let disabled = af_desk_db::read_disabled_providers(data_dir);
        if af_desk_db::is_provider_disabled(provider.id(), &disabled) {
            return false;
        }
        let previous = self
            .inner
            .lock()
            .ok()
            .and_then(|guard| guard.cached.clone());
        let refreshed = if let Some((at, status)) = previous
            && self.cached_host_provider_ready(provider) == Some(false)
        {
            Some((
                at,
                refresh_provider_checks(
                    env,
                    status.setup_completed,
                    &status,
                    &[provider],
                    &disabled,
                )
                .await,
            ))
        } else {
            None
        };
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        if guard
            .invalidated_at
            .get(&provider)
            .is_some_and(|at| *at > started_at)
        {
            return false;
        }
        if let Some(cached) = refreshed {
            guard.cached = Some(cached);
        }
        guard.stale_providers.retain(|(p, _)| *p != provider);
        drop(guard);
        self.cached_host_provider_ready(provider) != Some(false)
    }

    pub fn cached_host_provider_ready(&self, provider: SupportedProvider) -> Option<bool> {
        let Ok(guard) = self.inner.lock() else {
            return Some(false);
        };
        if guard.stale_providers.iter().any(|(p, _)| *p == provider) {
            return Some(false);
        }
        let (_, status) = guard.cached.as_ref()?;
        let check = status
            .checks
            .iter()
            .find(|c| SupportedProvider::from_id(&c.id).ok() == Some(provider))?;
        Some(check.installed && check.logged_in != Some(false))
    }

    fn read_fresh_cached(
        &self,
        setup_completed: bool,
        disabled_providers: &[String],
    ) -> Option<SetupStatus> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (cached_at, status) = guard.cached.as_ref()?;
        if cached_at.elapsed() >= guard.ttl || !guard.stale_providers.is_empty() {
            return None;
        }
        let mut out = status.clone();
        out.setup_completed = setup_completed;
        out.ready = is_setup_ready(&out.checks, disabled_providers);
        Some(out)
    }
}

pub fn login_command_spec(tool: &str) -> Option<(&'static str, Vec<&'static str>)> {
    if let Ok(provider) = SupportedProvider::from_id(tool) {
        let setup = provider.descriptor().setup;
        return setup
            .sign_in_command()
            .map(|command| (command, setup.login_args.to_vec()));
    }
    match tool {
        "gh" => Some(("gh auth login", vec!["auth", "login"])),
        _ => None,
    }
}

pub fn login_command_refusal(provider: &str, unknown: &str) -> String {
    SupportedProvider::from_id(provider).map_or_else(
        |_| unknown.to_string(),
        |known| {
            format!(
                "{} runs without a login command",
                known.descriptor().display_name
            )
        },
    )
}

async fn run_all_checks(
    env: &SetupProbeEnv,
    setup_completed: bool,
    previous: Option<&SetupStatus>,
    disabled_providers: &[String],
) -> SetupStatus {
    let provider_futs = SupportedProvider::ALL
        .into_iter()
        .map(|provider| provider.probe_setup(env));
    let (provider_checks, gh, git, node) = tokio::join!(
        futures_util::future::join_all(provider_futs),
        check_gh(env),
        check_git(env),
        check_node(env),
    );
    let mut checks = provider_checks;
    checks.extend([gh, git, node]);
    let ready = is_setup_ready(&checks, disabled_providers);
    let warnings = build_warnings(&checks, previous);
    SetupStatus {
        checked_at: now_iso(),
        setup_completed,
        ready,
        checks,
        warnings,
    }
}

async fn refresh_provider_checks(
    env: &SetupProbeEnv,
    setup_completed: bool,
    previous: &SetupStatus,
    providers: &[SupportedProvider],
    disabled_providers: &[String],
) -> SetupStatus {
    let fresh =
        futures_util::future::join_all(providers.iter().map(|provider| provider.probe_setup(env)))
            .await;
    let refreshed: Vec<String> = fresh.iter().map(|check| check.id.clone()).collect();
    let mut checks = previous.checks.clone();
    for check in fresh {
        if let Some(slot) = checks.iter_mut().find(|slot| slot.id == check.id) {
            *slot = check;
        }
    }
    let ready = is_setup_ready(&checks, disabled_providers);
    let fresh_warnings = build_warnings(&checks, Some(previous));
    let warnings = checks
        .iter()
        .flat_map(|check| {
            let source = if refreshed.contains(&check.id) {
                &fresh_warnings
            } else {
                &previous.warnings
            };
            source
                .iter()
                .filter(|warning| warning.id == check.id)
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect();
    SetupStatus {
        checked_at: now_iso(),
        setup_completed,
        ready,
        checks,
        warnings,
    }
}

fn is_setup_ready(checks: &[SetupCheck], disabled_providers: &[String]) -> bool {
    checks.iter().any(|check| {
        let Ok(provider) = SupportedProvider::from_id(&check.id) else {
            return false;
        };
        if af_desk_db::is_provider_disabled(provider.id(), disabled_providers) {
            return false;
        }
        match provider.descriptor().setup.login_verification {
            LoginVerification::CliStatusCommand => check.installed && check.logged_in == Some(true),
            LoginVerification::DeferredToSession => {
                check.installed && check.logged_in != Some(false)
            }
            LoginVerification::NotRequired => check.installed,
        }
    })
}

fn build_warnings(checks: &[SetupCheck], previous: Option<&SetupStatus>) -> Vec<SetupWarning> {
    checks
        .iter()
        .filter(|check| {
            check.state == "warning"
                || ((check.state == "missing"
                    || (!check.installed && check.state == "error" && !check.broken.is_empty()))
                    && previous.is_some_and(|prev| {
                        prev.checks
                            .iter()
                            .any(|before| before.id == check.id && before.state == "ok")
                    }))
        })
        .map(|check| SetupWarning {
            id: check.id.clone(),
            message: check.message.clone(),
        })
        .collect()
}

pub(crate) fn base_provider_check(desc: &ProviderDescriptor) -> SetupCheck {
    let mut check = base_check(desc.id, desc.setup.label);
    check.login_deferred_to_session = match desc.setup.login_verification {
        LoginVerification::CliStatusCommand | LoginVerification::NotRequired => false,
        LoginVerification::DeferredToSession => true,
    };
    check.sdk_required = desc.setup.sdk_required;
    check
}

fn base_check(id: &str, label: &str) -> SetupCheck {
    SetupCheck {
        id: id.to_string(),
        label: label.to_string(),
        state: "missing".to_string(),
        installed: false,
        version: None,
        executable_path: None,
        logged_in: None,
        auth_method: None,
        account: None,
        login_expires_at: None,
        login_deferred_to_session: false,
        sdk_required: false,
        message: String::new(),
        detail: None,
        fix: None,
        duration_ms: 0,
        broken: Vec::new(),
    }
}

pub(crate) fn fix_cmd(kind: &str, command: &str, url: Option<&str>) -> SetupCommand {
    SetupCommand {
        kind: kind.to_string(),
        command: command.to_string(),
        url: url.map(ToString::to_string),
    }
}

pub(crate) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn check_gh(env: &SetupProbeEnv) -> SetupCheck {
    let started = Instant::now();
    let mut check = base_check("gh", "GitHub CLI");
    let Some(bin) = find_executable("gh", env) else {
        check.fix = gh_install_command(std::env::consts::OS)
            .map(|cmd| fix_cmd("install", cmd, Some("https://cli.github.com")));
        check.message = if check.fix.is_some() {
            "GitHub CLI가 설치되지 않았습니다 (선택)".to_string()
        } else {
            "GitHub CLI가 설치되지 않았습니다 (선택 · https://github.com/cli/cli#installation 참고)"
                .to_string()
        };
        check.duration_ms = elapsed_ms(started);
        return check;
    };

    check.installed = true;
    check.executable_path = Some(bin.display().to_string());
    let (ver_run, json_run) = tokio::join!(
        run_cli_command(&bin, &["--version"], env),
        run_cli_command(&bin, &["auth", "status", "--json", "hosts"], env),
    );
    if ver_run.code == Some(0) {
        check.version = parse_version(&ver_run.stdout);
    }

    let auth = if let Some(parsed) = parse_gh_auth_json(&json_run.stdout) {
        parsed
    } else if json_run.timed_out {
        check.state = "warning".to_string();
        check.message = "GitHub CLI 로그인 상태 확인 시간이 초과되었습니다".to_string();
        check.detail = Some(format_run_detail("gh auth status", &json_run));
        check.fix = Some(fix_cmd("login", "gh auth login", None));
        check.duration_ms = elapsed_ms(started);
        return check;
    } else {
        let text_run = run_cli_command(&bin, &["auth", "status"], env).await;
        let combined = format!("{}\n{}", text_run.stdout, text_run.stderr);
        parse_gh_auth_text(text_run.code, &combined)
    };

    if !auth.logged_in {
        check.state = "missing".to_string();
        check.logged_in = Some(false);
        check.message = "GitHub CLI 로그인이 필요합니다".to_string();
        check.fix = Some(fix_cmd("login", "gh auth login", None));
    } else {
        check.state = "ok".to_string();
        check.logged_in = Some(true);
        check.account = auth.account;
        check.message = "로그인됨".to_string();
    }
    check.duration_ms = elapsed_ms(started);
    check
}

async fn check_git(env: &SetupProbeEnv) -> SetupCheck {
    let started = Instant::now();
    let mut check = base_check("git", "git");
    let Some(bin) = find_executable("git", env) else {
        check.fix = git_install_command(std::env::consts::OS)
            .map(|cmd| fix_cmd("install", cmd, Some("https://git-scm.com/downloads")));
        check.message = if check.fix.is_some() {
            "git이 설치되지 않았습니다".to_string()
        } else {
            "git이 설치되지 않았습니다 (패키지 관리자로 설치 · https://git-scm.com/downloads)"
                .to_string()
        };
        check.duration_ms = elapsed_ms(started);
        return check;
    };

    let (ver_run, name_run, email_run) = tokio::join!(
        run_cli_command(&bin, &["--version"], env),
        run_cli_command(&bin, &["config", "--get", "user.name"], env),
        run_cli_command(&bin, &["config", "--get", "user.email"], env),
    );
    if ver_run.code != Some(0) {
        check.message = "git을 실행할 수 없습니다".to_string();
        check.detail = Some(format_run_detail("git --version", &ver_run));
        check.fix = git_install_command(std::env::consts::OS)
            .map(|cmd| fix_cmd("install", cmd, Some("https://git-scm.com/downloads")));
        check.duration_ms = elapsed_ms(started);
        return check;
    }

    check.installed = true;
    check.executable_path = Some(bin.display().to_string());
    check.version = parse_version(&ver_run.stdout);
    let user = name_run.stdout.trim();
    let email = email_run.stdout.trim();
    check.account = match (user.is_empty(), email.is_empty()) {
        (false, false) => Some(format!("{user} <{email}>")),
        (false, true) => Some(user.to_string()),
        (true, false) => Some(email.to_string()),
        (true, true) => None,
    };

    if user.is_empty() || email.is_empty() {
        check.state = "warning".to_string();
        check.message = "git user.name과 user.email이 설정되지 않았습니다".to_string();
        check.fix = Some(fix_cmd(
            "configure",
            "git config --global user.name \"Your Name\" && git config --global user.email \"you@example.com\"",
            None,
        ));
    } else {
        check.state = "ok".to_string();
        check.message = "사용자 정보 설정됨".to_string();
    }
    check.duration_ms = elapsed_ms(started);
    check
}

async fn check_node(env: &SetupProbeEnv) -> SetupCheck {
    let started = Instant::now();
    let mut check = base_check("node", "Node.js");
    let Some(bin) = find_executable("node", env) else {
        check.message = format!(
            "Node.js가 설치되지 않았습니다 (Node.js {MIN_NODE_MAJOR} 이상 필요 · https://nodejs.org)"
        );
        check.duration_ms = elapsed_ms(started);
        return check;
    };

    let ver_run = run_cli_command(&bin, &["--version"], env).await;
    check.executable_path = Some(bin.display().to_string());
    if ver_run.timed_out {
        check.installed = true;
        check.state = "warning".to_string();
        check.message = "Node.js 버전 확인 시간이 초과되었습니다".to_string();
        check.detail = Some(format_run_detail("node --version", &ver_run));
        check.duration_ms = elapsed_ms(started);
        return check;
    }
    if ver_run.code != Some(0) {
        check.state = "missing".to_string();
        check.message = format!(
            "Node.js를 실행할 수 없습니다 (Node.js {MIN_NODE_MAJOR} 이상 필요 · https://nodejs.org)"
        );
        check.detail = Some(format_run_detail("node --version", &ver_run));
        check.duration_ms = elapsed_ms(started);
        return check;
    }

    check.installed = true;
    let version = parse_version(&ver_run.stdout);
    check.version = version.clone();
    let major = version
        .as_deref()
        .and_then(|v| v.split('.').next())
        .and_then(|m| m.parse::<u64>().ok())
        .unwrap_or(0);

    if major < MIN_NODE_MAJOR {
        check.state = "missing".to_string();
        check.message = format!("Node.js {MIN_NODE_MAJOR} 이상이 필요합니다 (https://nodejs.org)");
        if version.is_none() {
            check.detail = Some(format_run_detail("node --version", &ver_run));
        }
    } else {
        check.state = "ok".to_string();
        check.message = format!("Node.js {}", version.as_deref().unwrap_or(""));
    }
    check.duration_ms = elapsed_ms(started);
    check
}

fn gh_install_command(os: &str) -> Option<&'static str> {
    match os {
        "macos" => Some("brew install gh"),
        "windows" => Some("winget install --id GitHub.cli"),
        _ => None,
    }
}

fn git_install_command(os: &str) -> Option<&'static str> {
    match os {
        "macos" => Some("xcode-select --install"),
        "windows" => Some("winget install --id Git.Git"),
        _ => None,
    }
}

pub fn find_executable(bin_name: &str, env: &SetupProbeEnv) -> Option<PathBuf> {
    probe_search_path(bin_name, env).executable
}

fn probe_search_path(bin_name: &str, env: &SetupProbeEnv) -> ExecutableProbe {
    probe_executable(
        bin_name,
        std::env::split_paths(&env.effective_search_path()),
        env.probe_rules,
    )
}

pub(crate) fn locate_provider_binary(
    desc: &ProviderDescriptor,
    env: &SetupProbeEnv,
    check: &mut SetupCheck,
    started: Instant,
) -> Option<PathBuf> {
    let probe = probe_search_path(desc.binary_name, env);
    check.broken = probe.broken;
    if probe.executable.is_some() {
        return probe.executable;
    }
    check.fix = Some(fix_cmd(
        "install",
        desc.setup.install.command,
        desc.setup.install.docs_url,
    ));
    check.message = match check.broken.first() {
        Some(first) => {
            check.state = "error".to_string();
            format!(
                "{}가 설치되어 있지만 깨졌습니다: `{}` {}. 다시 설치하거나 남은 shim을 지우세요",
                desc.setup.label, first.path, first.reason
            )
        }
        None => format!("{}가 설치되지 않았습니다", desc.setup.label),
    };
    check.duration_ms = elapsed_ms(started);
    None
}

const MAX_BROKEN_COPIES: usize = 8;
const SHIM_READ_LIMIT: u64 = 64 * 1024;
const CMD_SHIM_PREFIXES: &[&str] = &["%dp0%\\", "%~dp0\\"];
const SH_SHIM_PREFIXES: &[&str] = &["$basedir/", "$basedir\\"];

#[derive(Debug, Clone, Copy)]
enum Candidate {
    UnixBin,
    WindowsBin,
    WindowsCmd,
    WindowsPs1,
}

enum Verdict {
    Executable,
    Broken(BrokenCode, Option<String>),
    Skip,
}

impl ProbeRules {
    fn candidates(self, bin_name: &str) -> Vec<(String, Candidate)> {
        match self {
            Self::Unix => vec![(bin_name.to_string(), Candidate::UnixBin)],
            Self::Windows => vec![
                (bin_name.to_string(), Candidate::WindowsBin),
                (format!("{bin_name}.cmd"), Candidate::WindowsCmd),
                (format!("{bin_name}.ps1"), Candidate::WindowsPs1),
            ],
        }
    }

    fn dir_identity(self, dir: &Path) -> Vec<std::ffi::OsString> {
        dir.components()
            .map(|part| match self {
                Self::Unix => part.as_os_str().to_os_string(),
                Self::Windows => part.as_os_str().to_ascii_lowercase(),
            })
            .collect()
    }
}

impl ExecutableProbe {
    fn record(&mut self, path: &Path, code: BrokenCode, target: Option<String>) {
        let path = path.display().to_string();
        if self.broken.len() >= MAX_BROKEN_COPIES || self.broken.iter().any(|b| b.path == path) {
            return;
        }
        self.broken.push(BrokenExecutable {
            path,
            code,
            reason: code.reason().to_string(),
            target,
        });
    }
}

pub(crate) fn probe_executable<I>(bin_name: &str, dirs: I, rules: ProbeRules) -> ExecutableProbe
where
    I: IntoIterator<Item = PathBuf>,
{
    let mut probe = ExecutableProbe::default();
    let mut seen: Vec<Vec<std::ffi::OsString>> = Vec::new();
    for dir in dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let identity = rules.dir_identity(&dir);
        if seen.contains(&identity) {
            continue;
        }
        seen.push(identity);
        for (name, candidate) in rules.candidates(bin_name) {
            let path = dir.join(name);
            match judge_candidate(&dir, &path, candidate) {
                Verdict::Executable => {
                    probe.executable = Some(path);
                    return probe;
                }
                Verdict::Broken(code, target) => probe.record(&path, code, target),
                Verdict::Skip => {}
            }
        }
    }
    probe
}

fn judge_candidate(dir: &Path, path: &Path, candidate: Candidate) -> Verdict {
    match candidate {
        Candidate::UnixBin => judge_unix_copy(dir, path),
        Candidate::WindowsBin => judge_windows_copy(dir, path, SH_SHIM_PREFIXES, true),
        Candidate::WindowsCmd => judge_windows_copy(dir, path, CMD_SHIM_PREFIXES, false),
        Candidate::WindowsPs1 => judge_windows_copy(dir, path, SH_SHIM_PREFIXES, false),
    }
}

fn judge_unix_copy(dir: &Path, path: &Path) -> Verdict {
    if fs::symlink_metadata(path).is_err() {
        return Verdict::Skip;
    }
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && has_exec_bit(&meta) => Verdict::Executable,
        Ok(meta) if meta.is_file() => Verdict::Broken(BrokenCode::NotExecutable, None),
        Ok(_) => Verdict::Skip,
        Err(err) => classify_unix_metadata_error(dir, path, &err),
    }
}

fn classify_unix_metadata_error(dir: &Path, path: &Path, err: &std::io::Error) -> Verdict {
    if err.kind() == std::io::ErrorKind::NotFound || is_link_loop(err) {
        let target = fs::read_link(path)
            .ok()
            .map(|link| dir.join(link).display().to_string());
        Verdict::Broken(BrokenCode::DanglingLink, target)
    } else {
        Verdict::Skip
    }
}

fn judge_windows_copy(dir: &Path, path: &Path, prefixes: &[&str], runnable: bool) -> Verdict {
    if !fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
        return Verdict::Skip;
    }
    let missing_target = shim_target(dir, path, prefixes)
        .filter(|target| matches!(Path::new(target).try_exists(), Ok(false)));
    match missing_target {
        Some(target) => Verdict::Broken(BrokenCode::ShimTargetMissing, Some(target)),
        None if runnable => Verdict::Executable,
        None => Verdict::Skip,
    }
}

fn shim_target(dir: &Path, path: &Path, prefixes: &[&str]) -> Option<String> {
    use std::io::Read;
    let mut raw = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(SHIM_READ_LIMIT)
        .read_to_end(&mut raw)
        .ok()?;
    let text = String::from_utf8_lossy(&raw);
    let rest = text
        .lines()
        .flat_map(quoted_tokens)
        .filter_map(|token| strip_prefix_ascii_ci(token, prefixes))
        .last()?;
    let relative: String = rest
        .chars()
        .map(|c| match c {
            '/' | '\\' => std::path::MAIN_SEPARATOR,
            other => other,
        })
        .collect();
    Some(format!(
        "{}{}{relative}",
        dir.display(),
        std::path::MAIN_SEPARATOR
    ))
}

fn quoted_tokens(line: &str) -> impl Iterator<Item = &str> {
    let pieces: Vec<&str> = line.split('"').collect();
    let closed = pieces.len().saturating_sub(1);
    pieces
        .into_iter()
        .enumerate()
        .filter(move |(index, _)| index % 2 == 1 && *index < closed)
        .map(|(_, piece)| piece)
}

fn strip_prefix_ascii_ci<'a>(token: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|prefix| {
        token
            .get(..prefix.len())
            .filter(|head| head.eq_ignore_ascii_case(prefix))
            .and_then(|_| token.get(prefix.len()..))
    })
}

#[cfg(unix)]
fn has_exec_bit(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn has_exec_bit(_meta: &fs::Metadata) -> bool {
    true
}

#[cfg(unix)]
fn is_link_loop(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(libc::ELOOP)
}

#[cfg(not(unix))]
fn is_link_loop(_err: &std::io::Error) -> bool {
    false
}

pub(crate) struct CommandRun {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) timed_out: bool,
    pub(crate) spawn_error: Option<String>,
}

pub(crate) async fn run_cli_command(
    program: &Path,
    args: &[&str],
    env: &SetupProbeEnv,
) -> CommandRun {
    let mut cmd = Command::new(program);
    if crate::providers::drivers::isolated_bin_dir_from_env().is_some() {
        crate::providers::drivers::apply_isolated_env_clear(&mut cmd);
    }
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    crate::providers::drivers::strip_parent_session_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    for provider in SupportedProvider::ALL {
        let account_env = provider.descriptor().account_env;
        for key in account_env.subscription_removals(false) {
            cmd.env_remove(key);
        }
    }
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", env.effective_search_path())
        .env("HOME", &env.home)
        .envs(VERSION_MANAGER_OFFLINE_ENV);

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

    match tokio::time::timeout(env.command_timeout, child.wait_with_output()).await {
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

pub(crate) async fn run_account_cli_command(
    program: &Path,
    args: &[&str],
    env: &SetupProbeEnv,
    extra_env: &std::collections::BTreeMap<String, String>,
    env_remove: &[String],
    profile_env_key: &str,
) -> CommandRun {
    let mut cmd = Command::new(program);
    if crate::providers::drivers::isolated_bin_dir_from_env().is_some()
        || !env.use_enriched_home_dirs
    {
        crate::providers::drivers::apply_isolated_env_clear(&mut cmd);
    }
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    crate::providers::drivers::strip_parent_session_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    if !env.use_enriched_home_dirs && !extra_env.contains_key(profile_env_key) {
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
        .envs(VERSION_MANAGER_OFFLINE_ENV)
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

    match tokio::time::timeout(env.command_timeout, child.wait_with_output()).await {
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

pub(crate) fn format_run_detail(label: &str, run: &CommandRun) -> String {
    if run.timed_out {
        return format!("`{label}` 실행 시간이 초과되었습니다.");
    }
    if let Some(ref err) = run.spawn_error {
        return clip_redacted(&format!("`{label}` 실행 실패: {err}"));
    }
    let code_text = run
        .code
        .map(|c| c.to_string())
        .unwrap_or_else(|| "none".to_string());
    let mut parts = vec![format!("`{label}` 종료 코드: {code_text}")];
    let stderr = clip_redacted(&run.stderr);
    let stdout = clip_redacted(&run.stdout);
    if !stderr.is_empty() {
        parts.push(format!("stderr: {stderr}"));
    }
    if !stdout.is_empty() {
        parts.push(format!("stdout: {stdout}"));
    }
    parts.join("\n")
}

fn clip_redacted(raw: &str) -> String {
    let redacted = redact_sensitive_text(raw.trim());
    let trimmed = redacted.trim();
    if trimmed.chars().count() <= MAX_DETAIL_CHARS {
        return trimmed.to_string();
    }
    let prefix: String = trimmed.chars().take(MAX_DETAIL_CHARS - 3).collect();
    format!("{prefix}...")
}

pub(crate) fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

pub(crate) fn is_update_notice_line(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.contains("update available")
        || lower.contains("new version")
        || lower.contains("is available")
        || lower.contains("upgrade available")
        || lower.contains("latest version")
        || lower.contains("please update")
        || lower.contains("please upgrade")
        || lower.contains("outdated")
        || lower.contains("downloading")
        || lower.contains("installing")
        || lower.starts_with("update ")
        || lower.starts_with("latest ")
        || lower.starts_with("mise ")
        || lower.starts_with("mise:")
        || lower.starts_with("aqua ")
        || lower.starts_with("aqua:")
}

fn is_notice_name_token(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "update"
            | "updated"
            | "latest"
            | "current"
            | "new"
            | "available"
            | "upgrade"
            | "outdated"
            | "notice"
            | "warn"
            | "warning"
            | "info"
            | "downloading"
            | "installing"
            | "mise"
            | "aqua"
    )
}

fn is_cli_name_token(token: &str) -> bool {
    !token.is_empty()
        && !is_notice_name_token(token)
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn is_version_trailing_sep(token: &str) -> bool {
    matches!(token, "-" | "--" | "–" | "—" | "|" | ":" | ",")
}

fn parse_exact_semver(token: &str) -> Option<String> {
    let candidate = token
        .strip_prefix('v')
        .or_else(|| token.strip_prefix('V'))
        .unwrap_or(token);
    let parsed = parse_first_version(candidate)?;
    (parsed.len() == candidate.len()).then_some(parsed)
}

fn parse_standalone_version_line(line: &str) -> Option<String> {
    let head = line
        .split_once('(')
        .map_or(line, |(before, _)| before)
        .trim();
    if head.is_empty() {
        return None;
    }
    let mut parts = head.split_whitespace();
    let first = parts.next()?;
    let Some(second) = parts.next() else {
        return parse_exact_semver(first);
    };
    let Some(third) = parts.next() else {
        return is_cli_name_token(first)
            .then(|| parse_exact_semver(second))
            .flatten();
    };
    if is_cli_name_token(first) && second.eq_ignore_ascii_case("version") && parts.next().is_none()
    {
        return parse_exact_semver(third);
    }
    if is_cli_name_token(first) && is_version_trailing_sep(third) {
        return parse_exact_semver(second);
    }
    None
}

pub fn parse_version(output: &str) -> Option<String> {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if let Some(version) = lines
        .iter()
        .find_map(|line| parse_standalone_version_line(line))
    {
        return Some(version);
    }
    lines
        .iter()
        .filter(|line| !is_update_notice_line(line))
        .find_map(|line| parse_first_version(line))
}

fn parse_first_version(output: &str) -> Option<String> {
    let bytes = output.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'.' {
            continue;
        }
        i += 1;
        let minor_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == minor_start {
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < bytes.len() && matches!(bytes[i], b'-' | b'+') {
            let suffix_start = i + 1;
            let mut j = suffix_start;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'.' | b'_' | b'-'))
            {
                j += 1;
            }
            if j > suffix_start {
                i = j;
            }
        }
        return Some(output[start..i].to_string());
    }
    None
}

#[cfg(test)]
pub(crate) struct ClaudeAuth {
    pub(crate) logged_in: bool,
    pub(crate) auth_method: Option<String>,
    pub(crate) account: Option<String>,
    pub(crate) login_expires_at: Option<String>,
}

#[cfg(test)]
pub(crate) fn parse_claude_auth(stdout: &str) -> Option<ClaudeAuth> {
    let status = crate::providers::claude_auth::parse_claude_auth_status(stdout)?;
    Some(ClaudeAuth {
        logged_in: status.logged_in,
        auth_method: status.auth_method,
        account: status.email,
        login_expires_at: status.login_expires_at,
    })
}

pub(crate) fn expires_within(iso: Option<&str>, days: i64) -> bool {
    let Some(raw) = iso else {
        return false;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    let remaining = parsed.with_timezone(&Utc).signed_duration_since(Utc::now());
    remaining < chrono::Duration::days(days)
}

pub(crate) struct CodexLogin {
    pub(crate) logged_in: bool,
    pub(crate) auth_method: Option<String>,
}

pub(crate) fn parse_codex_login(code: Option<i32>, output: &str) -> CodexLogin {
    let trimmed = output.trim();
    let lower = trimmed.to_ascii_lowercase();
    if code == Some(0)
        && let Some(idx) = lower.find("logged in using ")
    {
        let after = trimmed[idx + "logged in using ".len()..].trim();
        let method = after
            .strip_prefix("an ")
            .or_else(|| after.strip_prefix("An "))
            .or_else(|| after.strip_prefix("a "))
            .or_else(|| after.strip_prefix("A "))
            .unwrap_or(after)
            .lines()
            .next()
            .unwrap_or("")
            .trim();
        if !method.is_empty() {
            return CodexLogin {
                logged_in: true,
                auth_method: Some(method.to_string()),
            };
        }
    }
    if lower.contains("not logged in") {
        return CodexLogin {
            logged_in: false,
            auth_method: None,
        };
    }
    CodexLogin {
        logged_in: code == Some(0),
        auth_method: None,
    }
}

struct GhAuth {
    logged_in: bool,
    account: Option<String>,
}

fn parse_gh_auth_json(stdout: &str) -> Option<GhAuth> {
    let raw: Value = serde_json::from_str(stdout.trim()).ok()?;
    let hosts = raw.get("hosts")?.as_object()?;
    let accounts: Vec<&Value> = hosts
        .get("github.com")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().collect())
        .unwrap_or_else(|| {
            hosts
                .values()
                .filter_map(Value::as_array)
                .flat_map(|arr| arr.iter())
                .collect()
        });
    let Some(active) = accounts
        .iter()
        .copied()
        .find(|entry| entry.get("active").and_then(Value::as_bool) == Some(true))
        .or_else(|| accounts.first().copied())
    else {
        return Some(GhAuth {
            logged_in: false,
            account: None,
        });
    };
    let logged_in = active.get("state").and_then(Value::as_str) == Some("success");
    let account = active
        .get("login")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some(GhAuth { logged_in, account })
}

fn parse_gh_auth_text(code: Option<i32>, output: &str) -> GhAuth {
    let lower = output.to_ascii_lowercase();
    let Some(idx) = lower.find("logged in to ") else {
        return GhAuth {
            logged_in: false,
            account: None,
        };
    };
    let tail = &output[idx + "logged in to ".len()..];
    let mut parts = tail.split_whitespace();
    let _host = parts.next();
    let account = match (parts.next(), parts.next()) {
        (Some(kw), Some(login))
            if kw.eq_ignore_ascii_case("account") || kw.eq_ignore_ascii_case("as") =>
        {
            let cleaned = login.trim_end_matches(['(', ')', ',', '.']);
            (!cleaned.is_empty()).then(|| cleaned.to_string())
        }
        _ => None,
    };
    GhAuth {
        logged_in: code == Some(0) && account.is_some(),
        account,
    }
}

#[cfg(test)]
#[path = "setup_status_broken_tests.rs"]
mod broken_tests;

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("af-setup-status-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn write_fake_bin(dir: &Path, name: &str, script: &str) {
        let path = dir.join(name);
        fs::write(&path, script).expect("write script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[test]
    fn parses_versions_and_auth_outputs_without_secrets() {
        assert_eq!(
            parse_version("2.1.300 (Claude Code)").as_deref(),
            Some("2.1.300")
        );
        assert_eq!(
            parse_version("codex-cli 0.160.0-beta.1").as_deref(),
            Some("0.160.0-beta.1")
        );
        assert_eq!(parse_version("v24.2.0").as_deref(), Some("24.2.0"));
        assert_eq!(parse_version("no version here"), None);
        for (raw, expected) in [
            ("agy 1.6.7", Some("1.6.7")),
            (
                "Update available: 1.7.0 (current: 1.6.7)\nagy 1.6.7",
                Some("1.6.7"),
            ),
            ("mise WARN 2026.1.0 is outdated\nagy 1.6.7", Some("1.6.7")),
            ("Downloading helper 3.2.1...\n1.6.7", Some("1.6.7")),
            ("helper v0.9.1 starting...\nagy 1.6.7", Some("1.6.7")),
            ("agy 1.6.7\nUpdate available: 1.7.0", Some("1.6.7")),
            ("A new version 1.7.0 is available.", None),
            ("Update available: 1.7.0", None),
            ("2.1.300 (Claude Code)", Some("2.1.300")),
            ("gh version 2.60.0 (2024-10-01)", Some("2.60.0")),
            ("agy 1.6.7 (new version 1.7.0 is available)", Some("1.6.7")),
            ("Latest 1.7.0 (update available)\nagy 1.6.7", Some("1.6.7")),
            ("Update 1.7.0 (current: 1.6.7)\nagy 1.6.7", Some("1.6.7")),
            ("agy 1.6.7 - update available: 1.7.0", Some("1.6.7")),
            ("mise WARN 2026.1.0 is outdated", None),
            ("Latest 1.7.0", None),
        ] {
            assert_eq!(
                parse_version(raw).as_deref(),
                expected,
                "raw version output: {raw:?}"
            );
        }

        let claude = parse_claude_auth(
            r#"{"loggedIn":true,"authMethod":"oauth","email":"dev@example.com","loginExpiresAt":"2099-01-01T00:00:00Z"}"#,
        )
        .expect("claude auth");
        assert!(claude.logged_in);
        assert_eq!(claude.auth_method.as_deref(), Some("oauth"));
        assert_eq!(claude.account.as_deref(), Some("dev@example.com"));

        let codex_ok = parse_codex_login(Some(0), "Logged in using ChatGPT\n");
        assert!(codex_ok.logged_in);
        assert_eq!(codex_ok.auth_method.as_deref(), Some("ChatGPT"));

        let codex_api = parse_codex_login(Some(0), "Logged in using an API key");
        assert!(codex_api.logged_in);
        assert_eq!(codex_api.auth_method.as_deref(), Some("API key"));

        let codex_no = parse_codex_login(Some(1), "Not logged in");
        assert!(!codex_no.logged_in);

        let gh_json = parse_gh_auth_json(
            r#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"octocat"}]}}"#,
        )
        .expect("gh json");
        assert!(gh_json.logged_in);
        assert_eq!(gh_json.account.as_deref(), Some("octocat"));

        let gh_text =
            parse_gh_auth_text(Some(0), "Logged in to github.com account octocat (keyring)");
        assert!(gh_text.logged_in);
        assert_eq!(gh_text.account.as_deref(), Some("octocat"));
    }

    #[test]
    fn parses_logged_out_claude_2_1_345_and_codex_0_177_1_probe_fixtures() {
        let claude_out = parse_claude_auth(
            r#"{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","loginExpiresAt":null,"consoleProfileSignInOffered":true}"#,
        )
        .expect("claude logged-out json");
        assert!(!claude_out.logged_in);
        assert_eq!(claude_out.auth_method.as_deref(), Some("none"));
        assert_eq!(claude_out.account, None);
        assert_eq!(claude_out.login_expires_at, None);

        assert_eq!(
            parse_version("codex-cli 0.177.1").as_deref(),
            Some("0.177.1")
        );
        let codex_out = parse_codex_login(Some(1), "Not logged in");
        assert!(!codex_out.logged_in);
        assert_eq!(codex_out.auth_method, None);
    }

    #[tokio::test]
    async fn agy_is_detected_by_binary_presence_only_without_spawning_process() {
        let root = temp_dir("agy-neutral");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let agy_marker = root.join("agy-was-spawned");
        write_fake_bin(
            &bin_dir,
            "agy",
            &format!(
                "#!/bin/sh\necho spawned > '{}'\nexit 1\n",
                agy_marker.display()
            ),
        );

        let cache = SetupStatusCache::default();
        cache.configure_for_test(
            Some(
                SetupProbeEnv::for_isolated_path(
                    bin_dir.clone(),
                    home_dir.clone(),
                    Duration::from_secs(2),
                )
                .with_class_b_off(true),
            ),
            Some(Duration::from_secs(60)),
        );

        let status = cache.get_status(&root, false, false).await;
        assert!(!agy_marker.exists());
        assert!(status.ready);
        assert!(status.warnings.is_empty());

        let agy = status
            .checks
            .iter()
            .find(|c| c.id == "agy")
            .expect("agy check");
        assert_eq!(agy.state, "unknown");
        assert!(agy.installed);
        assert_eq!(agy.logged_in, None);
        assert_eq!(agy.version, None);
        assert_eq!(agy.message, "세션 시작 시 확인");
        assert_eq!(
            agy.fix.as_ref().map(|f| f.command.as_str()),
            Some("agy acp --login")
        );

        let refreshed = cache.get_status(&root, false, true).await;
        assert!(!agy_marker.exists());
        assert!(refreshed.ready);

        write_fake_bin(
            &bin_dir,
            "agy",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'agy 1.5.25'; exit 0; fi\nif [ \"$1\" = \"usage\" ] && [ \"$2\" = \"--json\" ]; then echo '{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{\"groups\":[]}}}'; exit 0; fi\nexit 1\n",
        );
        let default_env =
            SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(2))
                .with_class_b_off(false);
        assert!(default_env.agy_usage_probe_enabled);
        cache.configure_for_test(Some(default_env), Some(Duration::from_secs(60)));
        let probed = cache.get_status(&root, false, true).await;
        let probed_agy = probed.checks.iter().find(|c| c.id == "agy").expect("agy");
        assert_eq!(probed_agy.state, "ok");
        assert_eq!(probed_agy.logged_in, Some(true));
        assert!(!probed_agy.login_deferred_to_session);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn probes_claude_codex_gh_git_node_caches_by_ttl_and_refreshes_on_demand() {
        let root = temp_dir("full-probe");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let claude_counter = root.join("claude.hits");
        let codex_state = root.join("codex.state");
        fs::write(&codex_state, "out").expect("codex out");

        write_fake_bin(
            &bin_dir,
            "claude",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho hit >> '{}'\necho '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"dev@example.com\"}}'\n",
                claude_counter.display()
            ),
        );
        write_fake_bin(
            &bin_dir,
            "codex",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\nread -r state < '{}'\nif [ \"$state\" = \"in\" ]; then\n  echo 'Logged in using ChatGPT'\n  exit 0\nfi\necho 'Not logged in'\nexit 1\n",
                codex_state.display()
            ),
        );
        write_fake_bin(
            &bin_dir,
            "gh",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'gh version 2.60.0'\n  exit 0\nfi\necho '{\"hosts\":{\"github.com\":[{\"state\":\"success\",\"active\":true,\"login\":\"octocat\"}]}}'\n",
        );
        write_fake_bin(
            &bin_dir,
            "git",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'git version 2.45.0'\n  exit 0\nfi\nif [ \"$3\" = \"user.name\" ]; then\n  echo 'Desk User'\n  exit 0\nfi\nif [ \"$3\" = \"user.email\" ]; then\n  echo 'desk@example.com'\n  exit 0\nfi\nexit 1\n",
        );
        write_fake_bin(&bin_dir, "node", "#!/bin/sh\necho 'v24.1.0'\n");

        let cache = SetupStatusCache::default();
        cache.configure_for_test(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir,
                home_dir,
                Duration::from_secs(2),
            )),
            Some(Duration::from_secs(60)),
        );

        let first = cache.get_status(&root, false, false).await;
        assert!(first.ready);
        assert!(!first.setup_completed);
        let ids: Vec<&str> = first.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["claude", "codex", "agy", "grok", "gh", "git", "node"]
        );

        let claude = first
            .checks
            .iter()
            .find(|c| c.id == "claude")
            .expect("claude");
        assert_eq!(claude.state, "ok");
        assert!(claude.sdk_required);
        assert_eq!(claude.logged_in, Some(true));
        assert_eq!(claude.version.as_deref(), Some("2.1.300"));
        assert_eq!(claude.account.as_deref(), Some("dev@example.com"));

        let codex = first
            .checks
            .iter()
            .find(|c| c.id == "codex")
            .expect("codex");
        assert_eq!(codex.state, "missing");
        assert!(!codex.sdk_required);
        assert!(codex.installed);
        assert_eq!(codex.logged_in, Some(false));
        assert_eq!(
            codex.fix.as_ref().map(|f| f.command.as_str()),
            Some("codex login")
        );

        let agy = first.checks.iter().find(|c| c.id == "agy").expect("agy");
        assert_eq!(agy.state, "missing");
        assert!(!agy.sdk_required);
        assert!(!agy.installed);

        let grok = first.checks.iter().find(|c| c.id == "grok").expect("grok");
        assert_eq!(grok.state, "missing");
        assert!(!grok.sdk_required);
        assert!(!grok.installed);

        let gh = first.checks.iter().find(|c| c.id == "gh").expect("gh");
        assert_eq!(gh.state, "ok");
        assert!(!gh.sdk_required);
        assert_eq!(gh.account.as_deref(), Some("octocat"));

        let git = first.checks.iter().find(|c| c.id == "git").expect("git");
        assert_eq!(git.state, "ok");
        assert_eq!(git.account.as_deref(), Some("Desk User <desk@example.com>"));

        let node = first.checks.iter().find(|c| c.id == "node").expect("node");
        assert_eq!(node.state, "ok");
        assert_eq!(node.version.as_deref(), Some("24.1.0"));

        fs::write(&codex_state, "in").expect("codex in");
        let cached = cache.get_status(&root, true, false).await;
        assert!(cached.setup_completed);
        assert_eq!(
            cached
                .checks
                .iter()
                .find(|c| c.id == "codex")
                .expect("codex")
                .state,
            "missing"
        );
        assert_eq!(
            fs::read_to_string(&claude_counter)
                .expect("hits")
                .lines()
                .count(),
            1
        );

        let refreshed = cache.get_status(&root, true, true).await;
        let codex_after = refreshed
            .checks
            .iter()
            .find(|c| c.id == "codex")
            .expect("codex");
        assert_eq!(codex_after.state, "ok");
        assert_eq!(codex_after.logged_in, Some(true));
        assert_eq!(codex_after.auth_method.as_deref(), Some("ChatGPT"));
        assert_eq!(
            fs::read_to_string(&claude_counter)
                .expect("hits")
                .lines()
                .count(),
            2
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn slow_cli_times_out_cleanly_without_blocking_other_checks() {
        let root = temp_dir("timeout");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        write_fake_bin(
            &bin_dir,
            "claude",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300'\n  exit 0\nfi\nexec /bin/sleep 5\n",
        );
        write_fake_bin(
            &bin_dir,
            "codex",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '0.160.0'\n  exit 0\nfi\necho 'Logged in using ChatGPT'\n",
        );

        let cache = SetupStatusCache::default();
        cache.configure_for_test(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir,
                home_dir,
                Duration::from_millis(600),
            )),
            Some(Duration::from_secs(60)),
        );

        let status = cache.get_status(&root, false, true).await;
        assert!(status.ready);
        let claude = status
            .checks
            .iter()
            .find(|c| c.id == "claude")
            .expect("claude");
        assert_eq!(claude.state, "warning");
        assert!(claude.detail.as_deref().unwrap_or("").contains("초과"));
        let codex = status
            .checks
            .iter()
            .find(|c| c.id == "codex")
            .expect("codex");
        assert_eq!(codex.state, "ok");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_commands_omit_non_shell_guidance_on_linux() {
        assert_eq!(gh_install_command("macos"), Some("brew install gh"));
        assert_eq!(
            gh_install_command("windows"),
            Some("winget install --id GitHub.cli")
        );
        assert_eq!(gh_install_command("linux"), None);

        assert_eq!(git_install_command("macos"), Some("xcode-select --install"));
        assert_eq!(
            git_install_command("windows"),
            Some("winget install --id Git.Git")
        );
        assert_eq!(git_install_command("linux"), None);
    }

    #[tokio::test]
    async fn node_check_reports_detail_on_broken_or_timed_out_binary_without_prose_fix_command() {
        let root = temp_dir("node-diagnostics");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");

        let mut env =
            SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir, Duration::from_secs(5));

        let missing = check_node(&env).await;
        assert_eq!(missing.state, "missing");
        assert!(!missing.installed);
        assert_eq!(missing.fix, None);
        assert!(missing.message.contains("https://nodejs.org"));

        write_fake_bin(&bin_dir, "node", "#!/bin/sh\necho 'v20.11.0'\n");
        let outdated = check_node(&env).await;
        assert_eq!(outdated.state, "missing");
        assert!(outdated.installed);
        assert_eq!(outdated.version.as_deref(), Some("20.11.0"));
        assert_eq!(outdated.fix, None);
        assert!(outdated.message.contains("https://nodejs.org"));

        write_fake_bin(
            &bin_dir,
            "node",
            "#!/bin/sh\necho 'dyld: Library not loaded' >&2\nexit 134\n",
        );
        let broken = check_node(&env).await;
        assert_eq!(broken.state, "missing");
        assert!(!broken.installed);
        assert_eq!(broken.fix, None);
        assert!(broken.executable_path.is_some());
        let broken_detail = broken.detail.as_deref().unwrap_or("");
        assert!(broken_detail.contains("134"), "detail: {broken_detail}");
        assert!(
            broken_detail.contains("dyld: Library not loaded"),
            "detail: {broken_detail}"
        );

        write_fake_bin(&bin_dir, "node", "#!/bin/sh\nexec /bin/sleep 5\n");
        env.command_timeout = Duration::from_millis(400);
        let timed_out = check_node(&env).await;
        assert_eq!(timed_out.state, "warning");
        assert!(timed_out.installed);
        assert_eq!(timed_out.fix, None);
        assert!(
            timed_out.detail.as_deref().unwrap_or("").contains("초과"),
            "detail: {:?}",
            timed_out.detail
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_cli_command_strips_isolated_env_vars() {
        if std::env::var_os("AFDESK_SETUP_ISOLATED_ENV_CHILD").is_none() {
            let root = temp_dir("isolated-env");
            let bin_dir = root.join("bin");
            fs::create_dir_all(&bin_dir).expect("bin");
            let exe = std::env::current_exe().expect("current_exe");
            let out = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "setup_status::tests::run_cli_command_strips_isolated_env_vars",
                    "--nocapture",
                ])
                .env("AFDESK_SETUP_ISOLATED_ENV_CHILD", "1")
                .env(crate::providers::drivers::AFDESK_TEST_ENV_VAR, "1")
                .env(
                    crate::providers::drivers::AFDESK_ISOLATED_BIN_DIR_ENV_VAR,
                    &bin_dir,
                )
                .env("ANTHROPIC_API_KEY", "canary-secret")
                .env("OPENAI_API_KEY", "canary-secret")
                .output()
                .expect("spawn child test");
            let _ = fs::remove_dir_all(&root);
            assert!(
                out.status.success(),
                "child failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }

        let bin_dir = PathBuf::from(
            std::env::var(crate::providers::drivers::AFDESK_ISOLATED_BIN_DIR_ENV_VAR)
                .expect("isolated bin dir"),
        );
        let home_dir = bin_dir.parent().expect("root").join("home");
        fs::create_dir_all(&home_dir).expect("home");
        let env_bin = ["/usr/bin/env", "/bin/env"]
            .into_iter()
            .find(|p| Path::new(p).is_file())
            .expect("env binary");
        write_fake_bin(&bin_dir, "dump-env", &format!("#!/bin/sh\n{env_bin}\n"));
        let probe_env =
            SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir, Duration::from_secs(2));
        let run = run_cli_command(&bin_dir.join("dump-env"), &[], &probe_env).await;
        assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
        let keys: Vec<&str> = run
            .stdout
            .lines()
            .filter_map(|line| line.split_once('=').map(|(k, _)| k))
            .collect();
        assert!(keys.contains(&"PATH"), "missing PATH: {keys:?}");
        assert!(keys.contains(&"HOME"), "missing HOME: {keys:?}");
        assert!(
            run.stdout.lines().any(|line| line == "MISE_OFFLINE=1"),
            "missing MISE_OFFLINE=1: {}",
            run.stdout
        );
        assert!(
            run.stdout
                .lines()
                .any(|line| line == "AQUA_DISABLE_LAZY_INSTALL=true"),
            "missing AQUA_DISABLE_LAZY_INSTALL=true: {}",
            run.stdout
        );
        for forbidden in [
            "AFDESK_TEST",
            "AFDESK_ISOLATED_BIN_DIR",
            "AFDESK_SETUP_ISOLATED_ENV_CHILD",
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "CARGO_MANIFEST_DIR",
        ] {
            assert!(
                !keys.contains(&forbidden),
                "run_cli_command leaked {forbidden}: {keys:?}"
            );
        }
    }

    fn write_claude_and_codex(bin_dir: &Path, root: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let claude_hits = root.join("claude.hits");
        let claude_slow = root.join("claude.slow");
        let codex_state = root.join("codex.state");
        fs::write(&codex_state, "in").expect("codex in");
        write_fake_bin(
            bin_dir,
            "claude",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo '2.1.300 (Claude Code)'\n  exit 0\nfi\necho hit >> '{}'\nif [ -e '{}' ]; then\n  /bin/sleep 1\nfi\necho '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"dev@example.com\"}}'\n",
                claude_hits.display(),
                claude_slow.display()
            ),
        );
        write_fake_bin(
            bin_dir,
            "codex",
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo 'codex-cli 0.160.0'\n  exit 0\nfi\nread -r state < '{}'\nif [ \"$state\" = \"in\" ]; then\n  echo 'Logged in using ChatGPT'\n  exit 0\nfi\necho 'Not logged in'\nexit 1\n",
                codex_state.display()
            ),
        );
        (claude_hits, claude_slow, codex_state)
    }

    fn isolated_cache(root: &Path) -> (SetupStatusCache, PathBuf) {
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");
        let cache = SetupStatusCache::default();
        cache.configure_for_test(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir,
                Duration::from_secs(5),
            )),
            Some(Duration::from_secs(600)),
        );
        (cache, bin_dir)
    }

    fn hit_count(path: &Path) -> usize {
        fs::read_to_string(path)
            .map(|raw| raw.lines().count())
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn refreshing_one_stale_provider_keeps_other_providers_cached_warnings() {
        let root = temp_dir("stale-keeps-warnings");
        let (cache, bin_dir) = isolated_cache(&root);
        let (_, _, codex_state) = write_claude_and_codex(&bin_dir, &root);

        cache.get_status(&root, false, false).await;
        fs::write(&codex_state, "out").expect("codex out");
        let refreshed = cache.get_status(&root, false, true).await;
        assert!(
            refreshed.warnings.iter().any(|w| w.id == "codex"),
            "codex going ok to missing raises a warning: {:?}",
            refreshed.warnings
        );

        cache.invalidate_provider("claude");
        let partial = cache.get_status(&root, false, false).await;
        assert!(
            partial.warnings.iter().any(|w| w.id == "codex"),
            "refreshing only claude must keep codex's cached warning: {:?}",
            partial.warnings
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn invalidation_during_a_running_probe_is_not_lost() {
        let root = temp_dir("stale-during-probe");
        let (cache, bin_dir) = isolated_cache(&root);
        let cache = Arc::new(cache);
        let (claude_hits, claude_slow, _) = write_claude_and_codex(&bin_dir, &root);

        cache.get_status(&root, false, false).await;
        cache.invalidate_provider("claude");
        fs::write(&claude_slow, "1").expect("slow");
        let probing = {
            let cache = Arc::clone(&cache);
            let root = root.clone();
            tokio::spawn(async move { cache.get_status(&root, false, false).await })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        cache.invalidate_provider("claude");
        probing.await.expect("probe task");
        fs::remove_file(&claude_slow).expect("fast");

        let hits_before = hit_count(&claude_hits);
        cache.get_status(&root, false, false).await;
        assert!(
            hit_count(&claude_hits) > hits_before,
            "a second auth failure that arrived mid-probe must trigger another claude probe"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_cli_command_strips_provider_api_key_envs_and_keeps_host_home_env() {
        if std::env::var_os("AFDESK_SETUP_HOST_HYGIENE_CHILD").is_none() {
            let exe = std::env::current_exe().expect("current_exe");
            let mut child = std::process::Command::new(exe);
            child
                .args([
                    "--exact",
                    "setup_status::tests::run_cli_command_strips_provider_api_key_envs_and_keeps_host_home_env",
                    "--nocapture",
                ])
                .env("AFDESK_SETUP_HOST_HYGIENE_CHILD", "1")
                .env_remove(crate::providers::drivers::AFDESK_ISOLATED_BIN_DIR_ENV_VAR);
            for provider in SupportedProvider::ALL {
                let account_env = provider.descriptor().account_env;
                child.env(account_env.profile_dir.env_var_name(), "/tmp/host-profile");
                for key in account_env.subscription_removals(false) {
                    child.env(key, "leaked-key");
                }
            }
            let out = child.output().expect("spawn child test");
            assert!(
                out.status.success(),
                "child failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }

        let root = temp_dir("host-hygiene");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin");
        fs::create_dir_all(&home_dir).expect("home");
        let env_bin = ["/usr/bin/env", "/bin/env"]
            .into_iter()
            .find(|p| Path::new(p).is_file())
            .expect("env binary");
        write_fake_bin(&bin_dir, "dump-env", &format!("#!/bin/sh\n{env_bin}\n"));
        let probe_env =
            SetupProbeEnv::for_isolated_path(bin_dir.clone(), home_dir, Duration::from_secs(2));
        let run = run_cli_command(&bin_dir.join("dump-env"), &[], &probe_env).await;
        assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
        let keys: Vec<&str> = run
            .stdout
            .lines()
            .filter_map(|line| line.split_once('=').map(|(k, _)| k))
            .collect();
        for provider in SupportedProvider::ALL {
            let account_env = provider.descriptor().account_env;
            let profile_key = account_env.profile_dir.env_var_name();
            assert!(
                keys.contains(&profile_key),
                "run_cli_command must preserve inherited host {profile_key}: {keys:?}"
            );
            for api_key in account_env.subscription_removals(false) {
                assert!(
                    !keys.contains(&api_key.as_str()),
                    "run_cli_command leaked {api_key}: {keys:?}"
                );
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn disabled_providers_are_excluded_from_setup_ready() {
        let root = temp_dir("disabled-ready");
        let (cache, bin_dir) = isolated_cache(&root);
        write_fake_bin(
            &bin_dir,
            SupportedProvider::Claude.descriptor().binary_name,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '2.1.300'; exit 0; fi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"dev@example.com\"}'\n",
        );

        let enabled_status = cache.get_status(&root, false, true).await;
        assert!(enabled_status.ready);

        fs::write(
            root.join("settings.json"),
            serde_json::json!({
                "providers": {
                    "disabled": [SupportedProvider::Claude.id()]
                }
            })
            .to_string(),
        )
        .expect("write disabled settings");

        let cached_after_disable = cache.get_status(&root, false, false).await;
        assert!(
            !cached_after_disable.ready,
            "disabled provider must not make cached setup status ready"
        );
        let refreshed_after_disable = cache.get_status(&root, false, true).await;
        assert!(
            !refreshed_after_disable.ready,
            "disabled provider must not make refreshed setup status ready"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
