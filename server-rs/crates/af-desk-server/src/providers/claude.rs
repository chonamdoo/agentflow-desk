use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Map, Value};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub use crate::cli_output::extract_claude_or_agy_tool_events;
use af_desk_db::TokenCells;

use crate::cli_turn_types::{
    CliUsageSnapshot, ParsedCliOutput, SessionCostSpan, SessionCostTotal, StreamSpeaker,
    ToolProfile, TurnPermissionPolicy, UsageReport,
};
use crate::model_discovery::{
    ChildDiscoveryEnv, DISCOVERY_TIMEOUT, DiscoveryBatch, DiscoveryFailure, MAX_DISCOVERY_ITEMS,
    OmittedModelCollector, OmittedModelReason, apply_child_discovery_env, non_empty_str,
    read_discovery_json_line_matching, run_discovery_cli_with_auth_check, run_discovery_rpc,
    validate_discovered_model_id,
};
use crate::provider_update::compare_cli_versions;
use crate::providers::drivers::{
    frame_prompt, is_safe_effort_token, isolated_bin_dir_from_env, json_f64, json_i64,
    json_object_has_error_signal, non_empty_trimmed, parse_json_values_fwd,
};
use crate::providers::login_dirs::{LoginDirGuard, LoginDirRule};
use crate::providers::{
    AccountEnvSpec, AccountRuntimeEnv, ApiKeyEnv, BotRouting, Capabilities, CliSyncSpec,
    CliUpdateSpec, ConfigRootSpec, DiscoveryContext, InstallHint, InstructionChannel,
    InstructionPolicy, IsolationScope, LoginVerification, ModelDiscoverer, ModelOrchestrationEntry,
    ModelOrchestrationQuery, ModelPolicy, ModelRefreshPolicy, OrchestrationTransport,
    PermissionMapping, ProcessSpec, ProfileDirEnv, ProviderAdapter, ProviderDescriptor,
    ProviderError, QuotaProbe, QuotaRefreshPolicy, ResolvedPermission, SetupProbe, SetupSpec,
    StartupTimeout, StdioControlSpec, StreamDialect, SubscriptionGuard, SupportedProvider,
    TurnLauncher, TurnOutput, TurnRequest, TurnSpec, TurnTransport, VisualDecisionSupport,
    resolve_model_orchestration_from_table,
};
use crate::setup_status::{
    LOGIN_EXPIRY_WARNING_DAYS, SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms,
    expires_within, fix_cmd, locate_provider_binary, parse_version, run_cli_command,
};
use af_protocol::pm_delegation::OrchestrationCapability;
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};

const FIRST_VERSION_REPORTING_SESSION_COST_TOTAL: &str = "2.1.277";

pub const CLAUDE_SESSION_ISOLATION_ARGS: &[&str] = &[
    "--strict-mcp-config",
    "--disable-slash-commands",
    "--no-chrome",
];

pub const CLAUDE_AF_WORKER_ISOLATION_ARGS: &[&str] = CLAUDE_SESSION_ISOLATION_ARGS;

pub const CLAUDE_BOT_ISOLATION_ARGS: &[&str] =
    &["--setting-sources", "", "--no-session-persistence"];

fn split_claude_tool_specs(raw: &str) -> Vec<&str> {
    let mut specs = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '(' => {
                if start.is_none() {
                    start = Some(idx);
                }
                depth += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
            }
            ',' | ' ' | '\t' | '\n' | '\r' if depth == 0 => {
                if let Some(s) = start.take() {
                    let piece = raw[s..idx].trim();
                    if !piece.is_empty() {
                        specs.push(piece);
                    }
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(idx);
                }
            }
        }
    }
    if let Some(s) = start {
        let piece = raw[s..].trim();
        if !piece.is_empty() {
            specs.push(piece);
        }
    }
    specs
}

fn is_claude_af_bash_tool_spec(spec: &str) -> bool {
    if spec == "Bash" {
        return true;
    }
    let Some(inner) = spec.strip_prefix("Bash(").and_then(|s| s.strip_suffix(')')) else {
        return false;
    };
    matches!(inner.trim(), "*" | "af *" | "af:*")
}

pub fn claude_exec_args_non_interactive(exec_args: &[String]) -> bool {
    let mut permission_mode: Option<&str> = None;
    let mut dangerously_skip = false;
    let mut allows_bash_tool = false;
    for_each_claude_option_token(exec_args, |flag, values| {
        if flag == "--dangerously-skip-permissions" && values.is_empty() {
            dangerously_skip = true;
        } else if flag == "--permission-mode"
            && let Some(val) = values.first()
        {
            permission_mode = Some(val.trim());
            dangerously_skip = false;
        } else if matches!(flag, "--allowedTools" | "--allowed-tools") {
            for val in values {
                if split_claude_tool_specs(val)
                    .into_iter()
                    .any(is_claude_af_bash_tool_spec)
                {
                    allows_bash_tool = true;
                }
            }
        }
    });
    if dangerously_skip {
        return true;
    }
    match permission_mode {
        Some("auto" | "bypassPermissions") => true,
        Some("acceptEdits" | "dontAsk") => allows_bash_tool,
        _ => false,
    }
}

pub const CLAUDE_SESSION_NOT_FOUND_SIGNATURES: &[&str] = &[];

pub fn matches_claude_session_not_found_signature(
    stdout: &str,
    stderr: &str,
    signatures: &[&str],
) -> bool {
    let stdout_trimmed = stdout.trim();
    let stderr_trimmed = stderr.trim();
    signatures.iter().any(|sig| {
        let needle = sig.trim();
        !needle.is_empty() && (stdout_trimmed == needle || stderr_trimmed == needle)
    })
}

pub mod missing_resume_class_b {
    use super::{SupportedProvider, for_each_claude_option_token};
    use crate::cli_turn_types::CliTurnError;

    pub const UNSHIP_TRIGGER: &str = "Remove missing_resume_class_b and its single call in providers/drivers.rs once the turn error path shows recovery guidance from the structured startup_failure_reason resume_target_not_found that Claude CLI 2.1.358 already returns, or once the CLI stderr itself tells the person how to recover.";
    const MISSING_RESUME_STDERR_PREFIX: &str = "No conversation found with session ID: ";
    const MISSING_RESUME_GUIDANCE: &str = "현재 실행 환경에서 이어 갈 Claude 대화 기록을 찾지 못했습니다.\n원래 계정에서 이 대화를 다시 열거나, 현재 계정으로 새 대화를 직접 시작해주세요.\n기존 대화와 재개 ID는 바꾸지 않았고 자동 재시도는 하지 않았습니다.";

    fn is_canonical_hyphenated_uuid(raw: &str) -> bool {
        raw.len() == 36
            && uuid::Uuid::parse_str(raw)
                .is_ok_and(|parsed| parsed.to_string().eq_ignore_ascii_case(raw))
    }

    fn extract_single_resume_token(args: &[String]) -> Option<&str> {
        let mut found = None;
        let mut count = 0usize;
        for_each_claude_option_token(args, |flag, values| {
            if flag != "--resume" {
                return;
            }
            count += 1;
            if let [raw] = values
                && !raw.is_empty()
                && !raw.starts_with('-')
            {
                found = Some(*raw);
            }
        });
        if count == 1 { found } else { None }
    }

    fn matches_exact_missing_resume_stderr(stderr: &str, requested_token: &str) -> bool {
        if !is_canonical_hyphenated_uuid(requested_token) {
            return false;
        }
        let Some(found_id) = stderr.trim().strip_prefix(MISSING_RESUME_STDERR_PREFIX) else {
            return false;
        };
        found_id == requested_token
    }

    pub(crate) fn annotate_if_matched(
        provider_label: &str,
        mut error: CliTurnError,
        args: &[String],
        stderr: &str,
        resume_requested: bool,
        class_b_disabled: bool,
    ) -> CliTurnError {
        if class_b_disabled
            || !resume_requested
            || !matches!(error.code, "cli_error" | "cli_exit_nonzero")
            || SupportedProvider::from_id(provider_label) != Ok(SupportedProvider::Claude)
        {
            return error;
        }
        let Some(requested_token) = extract_single_resume_token(args) else {
            return error;
        };
        if matches_exact_missing_resume_stderr(stderr, requested_token)
            && (error.code != "cli_error" || error.message.contains(stderr.trim()))
        {
            error.message = MISSING_RESUME_GUIDANCE.to_string();
        }
        error
    }
}

mod auto_mode_fallback {
    use super::*;

    /// Default TTL for caching explicit Claude `--permission-mode auto` rejections per `(account_id, cli_version, model)`.
    pub const CLAUDE_AUTO_MODE_REJECTION_TTL: Duration = Duration::from_secs(600);
    /// Environment variable that disables Class B optional harnesses when set to `"1"`.
    pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
    const MAX_AUTO_MODE_REJECTION_ENTRIES: usize = 256;
    const MAX_CLI_VERSION_ENTRIES: usize = 64;

    fn class_b_off_from(value: Option<&str>) -> bool {
        value.is_some_and(|v| v.trim() == "1")
    }

    fn class_b_is_off() -> bool {
        class_b_off_from(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
    }

    const NON_PERMISSION_FAILURE_SIGNALS: &[&str] = &[
        "oauth",
        "re-login",
        "re-auth",
        "reauth",
        "session expired",
        "token expired",
        "not logged in",
        "please login",
        "please log in",
        "claude auth login",
        "claude login",
        "log in",
        "sign in",
        "login required",
        "authentication failure",
        "authentication failed",
        "authentication error",
        "authentication required",
        "invalid authentication",
        "unauthenticated",
        "unauthorized",
        "invalid_grant",
        "invalid_token",
        "credentials",
        "invalid api key",
        "invalid api_key",
        "missing api key",
        "missing api_key",
        "expired api key",
        "expired api_key",
        "api key invalid",
        "api key expired",
        "api key required",
        "network",
        "internet",
        "offline",
        "connection",
        "econnrefused",
        "econnreset",
        "etimedout",
        "enotfound",
        "socket hang up",
        "fetch failed",
        "timeout",
        "timed out",
        "service unavailable",
        "temporarily unavailable",
        "bad gateway",
        "http 502",
        "http 503",
        "http 504",
        "http 429",
        "status 502",
        "status 503",
        "status 504",
        "status 429",
        "502 bad gateway",
        "503 service",
        "504 gateway",
        "429 too many",
        "too many requests",
        "rate limit",
        "rate_limit",
        "overloaded",
    ];

    const AMBIGUOUS_AUTH_FAILURE_SIGNALS: &[&str] = &["api key", "api_key", "authentication"];

    const FLAG_REJECTION_PHRASES: &[&str] = &[
        "invalid choice",
        "allowed choices",
        "invalid value",
        "invalid argument",
        "not supported",
        "unsupported",
        "not available",
        "is unavailable",
        "disabled by",
        "is disabled",
        "not enabled",
        "cannot be used",
        "cannot use",
        "not allowed",
    ];

    const INVALID_PERMISSION_MODE_PHRASES: &[&str] = &[
        "invalid permission mode: auto",
        "invalid permission mode 'auto'",
        "invalid permission mode \"auto\"",
        "unsupported permission mode: auto",
        "unsupported permission mode 'auto'",
        "unsupported permission mode \"auto\"",
    ];

    const EXPLICIT_AUTO_MODE_REJECTIONS: &[&str] = &[
        "auto mode is not supported",
        "auto-mode is not supported",
        "auto mode is unsupported",
        "auto-mode is unsupported",
        "auto mode not supported",
        "auto-mode not supported",
        "auto mode is not available",
        "auto-mode is not available",
        "auto mode is unavailable",
        "auto-mode is unavailable",
        "auto mode not available",
        "auto-mode not available",
        "auto mode is disabled",
        "auto-mode is disabled",
        "auto mode disabled by",
        "auto-mode disabled by",
        "auto mode is not enabled",
        "auto-mode is not enabled",
        "auto mode not enabled",
        "auto-mode not enabled",
        "auto mode cannot be used",
        "auto-mode cannot be used",
        "cannot use auto mode",
        "cannot use auto-mode",
        "auto mode is only available",
        "auto-mode is only available",
        "auto mode requires ",
        "auto-mode requires ",
    ];

    static AUTO_MODE_REJECTION_CACHE: OnceLock<Mutex<ClaudeAutoModeRejectionCache>> =
        OnceLock::new();
    static CLAUDE_CLI_VERSIONS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

    fn normalize_error_line(raw: &str) -> String {
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
    }

    fn line_has_non_permission_failure_signal(line: &str) -> bool {
        NON_PERMISSION_FAILURE_SIGNALS
            .iter()
            .any(|signal| line.contains(signal))
    }

    fn line_has_ambiguous_auth_signal(line: &str) -> bool {
        AMBIGUOUS_AUTH_FAILURE_SIGNALS
            .iter()
            .any(|signal| line.contains(signal))
    }

    fn line_matches_explicit_auto_mode_rejection(line: &str) -> bool {
        EXPLICIT_AUTO_MODE_REJECTIONS
            .iter()
            .any(|phrase| line.contains(phrase))
    }

    fn line_explicitly_rejects_auto_permission_mode(line: &str) -> bool {
        if line.is_empty() || line_has_non_permission_failure_signal(line) {
            return false;
        }
        if line.contains("unknown option")
            && (line.contains("'--permission-mode'")
                || line.contains("\"--permission-mode\"")
                || line.contains("unknown option --permission-mode")
                || line.contains("unknown option: --permission-mode"))
        {
            return true;
        }
        let flag_mentions_auto = line.contains("--permission-mode")
            && (line.contains("'auto'")
                || line.contains("\"auto\"")
                || line.contains("--permission-mode auto")
                || line.contains("--permission-mode=auto")
                || line.contains("argument auto"));
        if flag_mentions_auto
            && FLAG_REJECTION_PHRASES
                .iter()
                .any(|phrase| line.contains(phrase))
        {
            return true;
        }
        if INVALID_PERMISSION_MODE_PHRASES
            .iter()
            .any(|phrase| line.contains(phrase))
        {
            return true;
        }
        let mentions_auto_permission_mode = line.contains("auto permission mode")
            || line.contains("permission mode 'auto'")
            || line.contains("permission mode \"auto\"")
            || line.contains("permission mode auto");
        if mentions_auto_permission_mode
            && FLAG_REJECTION_PHRASES
                .iter()
                .any(|phrase| line.contains(phrase))
        {
            return true;
        }
        line_matches_explicit_auto_mode_rejection(line)
    }

    /// Returns `true` when Claude CLI output explicitly indicates `--permission-mode auto` is unsupported or blocked by CLI version, plan, model, or org policy.
    pub fn claude_rejected_auto_permission_mode(stdout: &str, stderr: &str) -> bool {
        let lines: Vec<String> = stderr
            .lines()
            .chain(stdout.lines())
            .map(normalize_error_line)
            .filter(|line| !line.is_empty())
            .collect();
        if lines
            .iter()
            .any(|line| line_has_non_permission_failure_signal(line))
        {
            return false;
        }
        let ambiguous_lines: Vec<&String> = lines
            .iter()
            .filter(|line| line_has_ambiguous_auth_signal(line))
            .collect();
        if !ambiguous_lines.is_empty() {
            return ambiguous_lines
                .iter()
                .all(|line| line_matches_explicit_auto_mode_rejection(line));
        }
        lines
            .iter()
            .any(|line| line_explicitly_rejects_auto_permission_mode(line))
    }

    /// Rewrites a one-shot Claude `TurnTransport` from `--permission-mode auto` to `--permission-mode acceptEdits` for single-retry fallback.
    pub fn transport_with_claude_accept_edits_fallback(
        transport: &TurnTransport,
    ) -> Option<TurnTransport> {
        let TurnTransport::OneShotCli {
            spawn,
            dialect,
            startup_timeout,
            interactive_control,
        } = transport
        else {
            return None;
        };
        let mut args = spawn.args.clone();
        let mut updates = Vec::new();
        for_each_claude_option_value(&args, "--permission-mode", |found| match found {
            ClaudeOptionValue::Separate(val_at) if args[val_at] == "auto" => {
                updates.push((val_at, "acceptEdits".to_string()));
            }
            ClaudeOptionValue::Inline(arg_at) if args[arg_at] == "--permission-mode=auto" => {
                updates.push((arg_at, "--permission-mode=acceptEdits".to_string()));
            }
            ClaudeOptionValue::Separate(_) | ClaudeOptionValue::Inline(_) => {}
        });
        let replaced = !updates.is_empty();
        for (idx, value) in updates {
            args[idx] = value;
        }
        replaced.then(|| TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input: spawn.input.clone(),
                args,
                env: spawn.env.clone(),
                env_remove: spawn.env_remove.clone(),
                login_guard: spawn.login_guard,
                settings_at: spawn.settings_at,
                write_boundary: spawn.write_boundary,
            },
            dialect: *dialect,
            startup_timeout: *startup_timeout,
            interactive_control: interactive_control.clone(),
        })
    }

    /// In-process short-TTL cache of `(account_id, cli_version, model)` tuples whose Claude CLI explicitly rejected `--permission-mode auto`.
    #[derive(Debug)]
    pub struct ClaudeAutoModeRejectionCache {
        ttl: Duration,
        entries: HashMap<(String, String, String), Instant>,
    }

    impl Default for ClaudeAutoModeRejectionCache {
        fn default() -> Self {
            Self::new(CLAUDE_AUTO_MODE_REJECTION_TTL)
        }
    }

    impl ClaudeAutoModeRejectionCache {
        /// Creates a rejection cache with the given entry TTL.
        pub fn new(ttl: Duration) -> Self {
            Self {
                ttl,
                entries: HashMap::new(),
            }
        }

        fn normalize_key(
            account_id: Option<&str>,
            cli_version: &str,
            model: Option<&str>,
        ) -> (String, String, String) {
            let account = account_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("default")
                .to_string();
            let trimmed_version = cli_version.trim();
            let version = if trimmed_version.is_empty() {
                "unknown".to_string()
            } else {
                trimmed_version.to_string()
            };
            let normalized_model = model
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .unwrap_or_else(|| "default".to_string());
            (account, version, normalized_model)
        }

        /// Returns `true` when `(account_id, cli_version, model)` has an active non-expired rejection entry at `now`.
        pub fn is_rejected_at(
            &mut self,
            account_id: Option<&str>,
            cli_version: &str,
            model: Option<&str>,
            now: Instant,
        ) -> bool {
            let key = Self::normalize_key(account_id, cli_version, model);
            let Some(&rejected_at) = self.entries.get(&key) else {
                return false;
            };
            if now.saturating_duration_since(rejected_at) < self.ttl {
                true
            } else {
                self.entries.remove(&key);
                false
            }
        }

        /// Records an explicit `--permission-mode auto` rejection for `(account_id, cli_version, model)` at `now`.
        pub fn record_rejection_at(
            &mut self,
            account_id: Option<&str>,
            cli_version: &str,
            model: Option<&str>,
            now: Instant,
        ) {
            self.entries
                .retain(|_, ts| now.saturating_duration_since(*ts) < self.ttl);
            let key = Self::normalize_key(account_id, cli_version, model);
            if self.entries.len() >= MAX_AUTO_MODE_REJECTION_ENTRIES
                && !self.entries.contains_key(&key)
                && let Some(oldest_key) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, ts)| **ts)
                    .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_key);
            }
            self.entries.insert(key, now);
        }

        /// Removes any cached rejection record for `(account_id, cli_version, model)`.
        pub fn clear_rejection(
            &mut self,
            account_id: Option<&str>,
            cli_version: &str,
            model: Option<&str>,
        ) {
            let key = Self::normalize_key(account_id, cli_version, model);
            self.entries.remove(&key);
        }
    }

    fn binary_fingerprint(bin_path: &Path) -> String {
        let canonical = std::fs::canonicalize(bin_path).unwrap_or_else(|_| bin_path.to_path_buf());
        match std::fs::metadata(&canonical) {
            Ok(meta) => {
                let mtime_nanos = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                #[cfg(unix)]
                let inode = {
                    use std::os::unix::fs::MetadataExt;
                    meta.ino()
                };
                #[cfg(not(unix))]
                let inode: u64 = 0;
                format!(
                    "{}@{inode}:{}:{mtime_nanos}",
                    canonical.display(),
                    meta.len()
                )
            }
            Err(_) => canonical.display().to_string(),
        }
    }

    pub fn claude_binary_fingerprint(bin_path: &Path) -> String {
        binary_fingerprint(bin_path)
    }

    const MIN_CLAUDE_SUBAGENT_STOP_VERSION: (u64, u64, u64) = (2, 1, 353);
    const CLAUDE_SUBAGENT_STOP_NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(60);
    const CLAUDE_SUBAGENT_STOP_VERSION_TIMEOUT: Duration = Duration::from_secs(3);

    static CLAUDE_SUBAGENT_STOP_VERSION_CACHE: OnceLock<Mutex<HashMap<String, (bool, Instant)>>> =
        OnceLock::new();

    pub fn claude_version_supports_subagent_stop(raw: &str) -> bool {
        let Some((major, minor, patch, is_prerelease)) = parse_claude_semver(raw) else {
            return false;
        };
        let tuple = (major, minor, patch);
        tuple > MIN_CLAUDE_SUBAGENT_STOP_VERSION
            || (tuple == MIN_CLAUDE_SUBAGENT_STOP_VERSION && !is_prerelease)
    }

    fn parse_claude_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
        for token in raw.split_whitespace() {
            let trimmed = token
                .trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | '"' | '\''))
                .trim_start_matches(['v', 'V']);
            let Some((core, rest)) = split_semver_core(trimmed) else {
                continue;
            };
            let mut parts = core.split('.');
            let major = parts.next()?.parse::<u64>().ok()?;
            let minor = parts.next()?.parse::<u64>().ok()?;
            let patch = parts.next()?.parse::<u64>().ok()?;
            if parts.next().is_some() {
                continue;
            }
            let is_prerelease = rest.starts_with('-');
            return Some((major, minor, patch, is_prerelease));
        }
        None
    }

    fn split_semver_core(token: &str) -> Option<(&str, &str)> {
        let first = token.as_bytes().first().copied()?;
        if !first.is_ascii_digit() {
            return None;
        }
        let split_at = token.find(['-', '+']).unwrap_or(token.len());
        let (core, rest) = token.split_at(split_at);
        if core.bytes().all(|b| b.is_ascii_digit() || b == b'.') && core.matches('.').count() == 2 {
            Some((core, rest))
        } else {
            None
        }
    }

    pub(super) fn record_claude_subagent_stop_version_for_fingerprint(
        fingerprint: &str,
        raw_output: &str,
    ) {
        let supported = claude_version_supports_subagent_stop(raw_output);
        let cache = CLAUDE_SUBAGENT_STOP_VERSION_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(mut guard) = cache.lock() {
            if guard.len() >= MAX_CLI_VERSION_ENTRIES && !guard.contains_key(fingerprint) {
                guard.clear();
            }
            guard.insert(fingerprint.to_string(), (supported, Instant::now()));
        }
    }

    pub(super) fn record_claude_cli_version_for_fingerprint(fingerprint: &str, version: &str) {
        let trimmed = version.trim();
        if trimmed.is_empty() {
            return;
        }
        let map = CLAUDE_CLI_VERSIONS.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(mut guard) = map.lock() {
            if guard.len() >= MAX_CLI_VERSION_ENTRIES && !guard.contains_key(fingerprint) {
                guard.clear();
            }
            guard.insert(fingerprint.to_string(), trimmed.to_string());
        }
    }

    fn cached_claude_subagent_stop_support_for_fingerprint(fingerprint: &str) -> Option<bool> {
        if let Some(cache) = CLAUDE_SUBAGENT_STOP_VERSION_CACHE.get()
            && let Ok(guard) = cache.lock()
            && let Some((supported, probed_at)) = guard.get(fingerprint)
            && (*supported || probed_at.elapsed() < CLAUDE_SUBAGENT_STOP_NEGATIVE_CACHE_TTL)
        {
            return Some(*supported);
        }
        let probed = CLAUDE_CLI_VERSIONS
            .get()
            .and_then(|map| map.lock().ok())
            .and_then(|guard| guard.get(fingerprint).cloned())?;
        Some(claude_version_supports_subagent_stop(&probed))
    }

    pub fn cached_claude_subagent_stop_support(bin_path: &Path) -> Option<bool> {
        let fingerprint = binary_fingerprint(bin_path);
        cached_claude_subagent_stop_support_for_fingerprint(&fingerprint)
    }

    pub async fn probe_claude_subagent_stop_support_for_fingerprint(
        bin_path: &Path,
        expected_fingerprint: &str,
        account_env: &AccountRuntimeEnv,
    ) -> bool {
        if binary_fingerprint(bin_path) != expected_fingerprint {
            return false;
        }
        if let Some(cached) =
            cached_claude_subagent_stop_support_for_fingerprint(expected_fingerprint)
        {
            return cached && binary_fingerprint(bin_path) == expected_fingerprint;
        }
        let mut cmd = tokio::process::Command::new(bin_path);
        cmd.arg("--version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        crate::providers::drivers::strip_parent_session_env(&mut cmd);
        for key in &account_env.env_remove {
            cmd.env_remove(key);
        }
        for (key, value) in &account_env.env {
            cmd.env(key, value);
        }
        let output = tokio::time::timeout(CLAUDE_SUBAGENT_STOP_VERSION_TIMEOUT, cmd.output()).await;
        if binary_fingerprint(bin_path) != expected_fingerprint {
            return false;
        }
        match output {
            Ok(Ok(out)) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if let Some(ver) = crate::setup_status::parse_version(&stdout) {
                    record_claude_cli_version_for_fingerprint(expected_fingerprint, &ver);
                }
                record_claude_subagent_stop_version_for_fingerprint(expected_fingerprint, &stdout);
                claude_version_supports_subagent_stop(&stdout)
            }
            _ => {
                record_claude_subagent_stop_version_for_fingerprint(expected_fingerprint, "");
                false
            }
        }
    }

    pub async fn probe_claude_subagent_stop_support(
        bin_path: &Path,
        account_env: &AccountRuntimeEnv,
    ) -> bool {
        let pre_fingerprint = binary_fingerprint(bin_path);
        probe_claude_subagent_stop_support_for_fingerprint(bin_path, &pre_fingerprint, account_env)
            .await
    }

    /// Records a probed Claude CLI version for `bin_path` so auto-mode rejection cache keys invalidate on CLI upgrade.
    pub fn record_claude_cli_version(bin_path: &Path, version: &str) {
        let fingerprint = binary_fingerprint(bin_path);
        record_claude_cli_version_for_fingerprint(&fingerprint, version);
    }

    /// Computes a cache-key string combining any probed Claude CLI version with `bin_path`'s canonical path and file metadata.
    pub fn claude_cli_version_key(bin_path: &Path) -> String {
        let fingerprint = binary_fingerprint(bin_path);
        let probed = CLAUDE_CLI_VERSIONS
            .get()
            .and_then(|map| map.lock().ok())
            .and_then(|guard| guard.get(&fingerprint).cloned());
        match probed {
            Some(version) => format!("{version}|{fingerprint}"),
            None => fingerprint,
        }
    }

    fn global_cache() -> &'static Mutex<ClaudeAutoModeRejectionCache> {
        AUTO_MODE_REJECTION_CACHE
            .get_or_init(|| Mutex::new(ClaudeAutoModeRejectionCache::default()))
    }

    fn is_claude_auto_mode_rejected_with_class_b_off(
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
        class_b_off: bool,
    ) -> bool {
        if class_b_off {
            return false;
        }
        global_cache().lock().ok().is_some_and(|mut cache| {
            cache.is_rejected_at(account_id, cli_version, model, Instant::now())
        })
    }

    fn record_claude_auto_mode_rejection_with_class_b_off(
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
        class_b_off: bool,
    ) {
        if class_b_off {
            return;
        }
        if let Ok(mut cache) = global_cache().lock() {
            cache.record_rejection_at(account_id, cli_version, model, Instant::now());
        }
    }

    /// Records an explicit `--permission-mode auto` rejection in the process-local short-TTL cache.
    #[cfg(any(test, feature = "test-support"))]
    pub fn record_claude_auto_mode_rejection(
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
    ) {
        record_claude_auto_mode_rejection_with_class_b_off(
            account_id,
            cli_version,
            model,
            class_b_is_off(),
        );
    }

    /// Clears any cached `--permission-mode auto` rejection for `(account_id, cli_version, model)`.
    pub fn clear_claude_auto_mode_rejection(
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
    ) {
        if let Ok(mut cache) = global_cache().lock() {
            cache.clear_rejection(account_id, cli_version, model);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn apply_cached_claude_auto_fallback_with_class_b_off(
        transport: TurnTransport,
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
        class_b_off: bool,
    ) -> (TurnTransport, bool) {
        if class_b_off {
            return (transport, false);
        }
        if is_claude_auto_mode_rejected_with_class_b_off(account_id, cli_version, model, false)
            && let Some(fallback) = transport_with_claude_accept_edits_fallback(&transport)
        {
            return (fallback, true);
        }
        (transport, false)
    }

    /// Rewrites `transport` to `--permission-mode acceptEdits` up front when `(account_id, cli_version, model)` is in the short-TTL rejection cache.
    #[cfg(any(test, feature = "test-support"))]
    pub fn apply_cached_claude_auto_fallback(
        transport: TurnTransport,
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
    ) -> (TurnTransport, bool) {
        apply_cached_claude_auto_fallback_with_class_b_off(
            transport,
            account_id,
            cli_version,
            model,
            class_b_is_off(),
        )
    }

    pub(super) fn maybe_fallback_after_claude_auto_rejection_with_class_b_off(
        transport: &TurnTransport,
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
        err_code: &str,
        err_message: &str,
        class_b_off: bool,
    ) -> Option<TurnTransport> {
        if class_b_off {
            return None;
        }
        if !matches!(err_code, "cli_exit_nonzero" | "cli_error")
            || !claude_rejected_auto_permission_mode("", err_message)
        {
            return None;
        }
        let fallback = transport_with_claude_accept_edits_fallback(transport)?;
        record_claude_auto_mode_rejection_with_class_b_off(account_id, cli_version, model, false);
        Some(fallback)
    }

    /// Checks whether a failed Claude CLI attempt explicitly rejected `--permission-mode auto`, records the rejection in the short-TTL cache, and returns the `acceptEdits` fallback transport.
    pub fn maybe_fallback_after_claude_auto_rejection(
        transport: &TurnTransport,
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
        err_code: &str,
        err_message: &str,
    ) -> Option<TurnTransport> {
        maybe_fallback_after_claude_auto_rejection_with_class_b_off(
            transport,
            account_id,
            cli_version,
            model,
            err_code,
            err_message,
            class_b_is_off(),
        )
    }

    /// Inputs for preparing the Class B Claude `--permission-mode auto` rejection fallback boundary.
    pub struct ClaudeAutoFallbackRequest<'a> {
        pub provider: SupportedProvider,
        pub permission: ResolvedPermission,
        pub resolved_account_id: Option<&'a str>,
        pub account_env: &'a AccountRuntimeEnv,
        pub cli_binary: &'a Path,
        pub model: Option<&'a str>,
    }

    /// Single cohesive Class B boundary encapsulating Claude `--permission-mode auto` rejection caching and single-retry fallback for one session turn.
    #[derive(Debug, Clone)]
    pub struct ClaudeAutoFallbackSession {
        account_id: Option<String>,
        cli_version: String,
        model: Option<String>,
        used_cached_fallback: bool,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct ClaudePermissionObservation {
        pub permission_mode: Option<String>,
        pub permission_denied: bool,
    }

    impl ClaudePermissionObservation {
        pub fn observe(&mut self, val: &Value) {
            let Some(obj) = val.as_object() else {
                return;
            };
            match obj.get("type").and_then(Value::as_str) {
                Some("system") => match obj.get("subtype").and_then(Value::as_str) {
                    Some("init" | "status") => {
                        if let Some(mode) = obj
                            .get("permissionMode")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|mode| !mode.is_empty())
                        {
                            self.permission_mode = Some(mode.to_string());
                        }
                    }
                    Some("permission_denied") => self.permission_denied = true,
                    Some(_) | None => {}
                },
                Some("result") => {
                    if obj
                        .get("permission_denials")
                        .and_then(Value::as_array)
                        .is_some_and(|denials| !denials.is_empty())
                    {
                        self.permission_denied = true;
                    }
                }
                Some(_) | None => {}
            }
        }

        pub fn silently_downgraded(&self) -> bool {
            self.permission_mode.as_deref() == Some("default")
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ClaudeAutoCompletion {
        Completed,
        DowngradeRecorded,
        RetryInAcceptEdits,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ClaudeAutoFallbackDecision {
        account_id: Option<String>,
        cli_version: String,
        model: Option<String>,
        cached_rejection: bool,
    }

    impl ClaudeAutoFallbackDecision {
        pub fn starts_in_accept_edits(&self) -> bool {
            self.cached_rejection
        }

        pub fn apply(
            &self,
            transport: TurnTransport,
        ) -> (TurnTransport, Option<ClaudeAutoFallbackSession>) {
            let (transport, used_cached_fallback) = if self.cached_rejection {
                match transport_with_claude_accept_edits_fallback(&transport) {
                    Some(fallback) => (fallback, true),
                    None => (transport, false),
                }
            } else {
                (transport, false)
            };
            (
                transport,
                Some(ClaudeAutoFallbackSession {
                    account_id: self.account_id.clone(),
                    cli_version: self.cli_version.clone(),
                    model: self.model.clone(),
                    used_cached_fallback,
                }),
            )
        }
    }

    impl ClaudeAutoFallbackSession {
        /// Applies any cached `acceptEdits` fallback before spawning a Claude turn and returns a session handle for post-attempt cache updates.
        pub fn prepare(
            req: ClaudeAutoFallbackRequest<'_>,
            transport: TurnTransport,
        ) -> (TurnTransport, Option<Self>) {
            Self::prepare_with_class_b_off(req, transport, class_b_is_off())
        }

        pub(super) fn prepare_with_class_b_off(
            req: ClaudeAutoFallbackRequest<'_>,
            transport: TurnTransport,
            class_b_off: bool,
        ) -> (TurnTransport, Option<Self>) {
            match Self::decide_with_class_b_off(req, class_b_off) {
                Some(decision) => decision.apply(transport),
                None => (transport, None),
            }
        }

        pub fn decide(req: ClaudeAutoFallbackRequest<'_>) -> Option<ClaudeAutoFallbackDecision> {
            Self::decide_with_class_b_off(req, class_b_is_off())
        }

        pub(super) fn decide_with_class_b_off(
            req: ClaudeAutoFallbackRequest<'_>,
            class_b_off: bool,
        ) -> Option<ClaudeAutoFallbackDecision> {
            if class_b_off
                || req.provider != SupportedProvider::Claude
                || req.permission.policy() != TurnPermissionPolicy::WorkspaceAutoEdit
                || ClaudeAdapter::uses_interactive_stdio(req.permission, IsolationScope::Session)
            {
                return None;
            }
            let account_id = req
                .resolved_account_id
                .or_else(|| {
                    req.account_env
                        .env
                        .get("CLAUDE_CONFIG_DIR")
                        .map(String::as_str)
                })
                .map(ToOwned::to_owned);
            let cli_version = claude_cli_version_key(req.cli_binary);
            let model = req
                .model
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let cached_rejection = is_claude_auto_mode_rejected_with_class_b_off(
                account_id.as_deref(),
                &cli_version,
                model.as_deref(),
                false,
            );
            Some(ClaudeAutoFallbackDecision {
                account_id,
                cli_version,
                model,
                cached_rejection,
            })
        }

        /// Clears any cached rejection for this turn's `(account_id, cli_version, model)` when `--permission-mode auto` succeeded.
        pub fn on_success(&self) {
            if !self.used_cached_fallback {
                clear_claude_auto_mode_rejection(
                    self.account_id.as_deref(),
                    &self.cli_version,
                    self.model.as_deref(),
                );
            }
        }

        pub fn on_completed(
            &self,
            attempted: &TurnTransport,
            observation: &ClaudePermissionObservation,
        ) -> ClaudeAutoCompletion {
            let requested_auto = !self.used_cached_fallback
                && transport_with_claude_accept_edits_fallback(attempted).is_some();
            if !requested_auto {
                return ClaudeAutoCompletion::Completed;
            }
            if !observation.silently_downgraded() {
                self.on_success();
                return ClaudeAutoCompletion::Completed;
            }
            record_claude_auto_mode_rejection_with_class_b_off(
                self.account_id.as_deref(),
                &self.cli_version,
                self.model.as_deref(),
                false,
            );
            if observation.permission_denied {
                ClaudeAutoCompletion::RetryInAcceptEdits
            } else {
                ClaudeAutoCompletion::DowngradeRecorded
            }
        }

        /// Evaluates a failed attempt and returns an `acceptEdits` retry transport when `--permission-mode auto` was explicitly rejected.
        pub fn fallback_on_error(
            &self,
            transport: &TurnTransport,
            err_code: &str,
            err_message: &str,
        ) -> Option<TurnTransport> {
            if self.used_cached_fallback {
                return None;
            }
            maybe_fallback_after_claude_auto_rejection(
                transport,
                self.account_id.as_deref(),
                &self.cli_version,
                self.model.as_deref(),
                err_code,
                err_message,
            )
        }
    }

    #[cfg(test)]
    pub(super) fn test_class_b_off_from(value: Option<&str>) -> bool {
        class_b_off_from(value)
    }

    #[cfg(test)]
    pub(super) fn test_record_claude_auto_mode_rejection_class_b_on(
        account_id: Option<&str>,
        cli_version: &str,
        model: Option<&str>,
    ) {
        record_claude_auto_mode_rejection_with_class_b_off(account_id, cli_version, model, false);
    }
}

pub use auto_mode_fallback::{
    CLAUDE_AUTO_MODE_REJECTION_TTL, ClaudeAutoCompletion, ClaudeAutoFallbackDecision,
    ClaudeAutoFallbackRequest, ClaudeAutoFallbackSession, ClaudeAutoModeRejectionCache,
    ClaudePermissionObservation, cached_claude_subagent_stop_support, claude_binary_fingerprint,
    claude_cli_version_key, claude_rejected_auto_permission_mode,
    claude_version_supports_subagent_stop, clear_claude_auto_mode_rejection,
    maybe_fallback_after_claude_auto_rejection, probe_claude_subagent_stop_support,
    probe_claude_subagent_stop_support_for_fingerprint, record_claude_cli_version,
    transport_with_claude_accept_edits_fallback,
};
#[cfg(any(test, feature = "test-support"))]
pub use auto_mode_fallback::{
    apply_cached_claude_auto_fallback, record_claude_auto_mode_rejection,
};

/// Adapter implementation for the `claude` (Claude Code) provider CLI.
pub struct ClaudeAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Claude.registration();
const CLAUDE_ORCHESTRATION_DESCRIPTORS: &[ModelOrchestrationEntry] = &[];

fn is_claude_orchestration_alias(raw: &str) -> bool {
    let base = raw.split_once('[').map_or(raw, |(head, _)| head);
    matches!(
        base.to_ascii_lowercase().as_str(),
        "default" | "opus" | "sonnet" | "haiku" | "opusplan" | "sonnetplan"
    )
}

pub const CLAUDE_INSTALL_METHODS: &[super::CliInstallMethodSpec] = &[
    super::CliInstallMethodSpec {
        method: super::CliInstallMethod::Native,
        version_source: super::OfficialVersionSource::GithubReleases {
            owner: "anthropics",
            repo: "claude-code",
            tag_prefixes: &["v"],
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    },
    super::CliInstallMethodSpec {
        method: super::CliInstallMethod::Npm,
        version_source: super::OfficialVersionSource::NpmRegistry {
            package: "@anthropic-ai/claude-code",
            github_release_repo: Some(("anthropics", "claude-code", &["v"])),
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    },
    super::CliInstallMethodSpec {
        method: super::CliInstallMethod::Homebrew,
        version_source: super::OfficialVersionSource::GithubReleases {
            owner: "anthropics",
            repo: "claude-code",
            tag_prefixes: &["v"],
        },
        channel: "stable",
        self_update_supported: false,
        update_argv: &[],
        min_compatible_version: Some("1.0.0"),
        max_compatible_major: None,
    },
];

impl ProviderAdapter for ClaudeAdapter {
    const RUNTIME_SAFE_ARGS: &'static [super::runtime_settings::AllowedArgRule] = &[
        super::runtime_settings::AllowedArgRule::Bool("--verbose"),
        super::runtime_settings::AllowedArgRule::Bool("--debug"),
    ];
    const SKILL_TRANSPORT: super::SkillTransport = super::SkillTransport::StdioConfig;
    const MCP_CALL_DEADLINE: super::McpCallDeadline =
        super::McpCallDeadline::Configured(super::mcp_call_deadline::LONG_SESSION_MCP_CALL_LIMIT);
    const SUPPORTS_SESSION_WORK_TOOLS_MCP: bool = true;
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport = OrchestrationTransport::StreamJson;
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Available,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::Delta,
            can_disable_native: false,
            scoped_mcp: true,
        };
    const ACCOUNT_CAPABILITIES: af_protocol::ProviderAccountCapabilities =
        af_protocol::ProviderAccountCapabilities {
            official_login: true,
            identity_verification: true,
            isolated_multi_profile: true,
            individual_logout: true,
            concurrent_multi_account: true,
            per_account_usage_source: true,
            latest_version_check: true,
            opt_in_auto_update: false,
        };
    const RESET_BOUND_IDENTITY_ON_REBIND: bool = true;
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: REGISTRATION.id,
        aliases: REGISTRATION.aliases,
        binary_name: "claude",
        display_name: REGISTRATION.display_name,
        setup: SetupSpec {
            label: "Claude Code",
            subtitle: "Anthropic 구독 CLI",
            install: InstallHint {
                command: "npm install -g @anthropic-ai/claude-code",
                docs_url: None,
            },
            login_command: super::claude_auth::CLAUDE_OFFICIAL_LOGIN_COMMAND,
            login_args: super::claude_auth::CLAUDE_OFFICIAL_LOGIN_ARGS,
            local_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostBrowser,
            ),
            remote_login_args: super::claude_auth::CLAUDE_REMOTE_LOGIN_ARGS,
            remote_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostBrowser,
            ),
            login_verification: LoginVerification::CliStatusCommand,
            legacy_account_aliases: REGISTRATION.legacy_account_aliases,
            oauth_origins: &[
                super::OAuthOriginSpec {
                    host: "claude.ai",
                    path_prefix: "/oauth/authorize",
                },
                super::OAuthOriginSpec {
                    host: "claude.com",
                    path_prefix: "/cai/oauth/authorize",
                },
                super::OAuthOriginSpec {
                    host: "platform.claude.com",
                    path_prefix: "/oauth/authorize",
                },
                super::OAuthOriginSpec {
                    host: "console.anthropic.com",
                    path_prefix: "/oauth/authorize",
                },
            ],
            device_verification_origins: &[],
            sdk_required: true,
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::SystemPromptEveryTurn,
            handoff_on_resume: false,
            reports_compaction: true,
            session_self_read_root_files: &[
                "CLAUDE.md",
                ".claude/CLAUDE.md",
                "CLAUDE.local.md",
                "AGENTS.md",
                ".claude/AGENTS.md",
            ],
            bot_self_read_root_files: &[],
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::BackgroundStale,
            reasoning_effort: true,
            strict_live_effort_validation: false,
            visual_decision: VisualDecisionSupport::EveryModel,
            boxing_decision: VisualDecisionSupport::Unsupported,
        },
        quota_refresh: QuotaRefreshPolicy::LastTurnObserved,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        cli_sync: Some(CliSyncSpec {
            user_dir: ".claude",
            file_name: "CLAUDE.md",
            project_legacy_file: Some("CLAUDE.md"),
        }),
        config_root: Some(ConfigRootSpec {
            dir: ".claude",
            write_root: ConfigWriteRoot::Claude,
            blocked_files: &[".credentials.json"],
            editable_files: &[],
        }),
        team: crate::providers::claude_team::TEAM,
        login_store: None,
        login_dir_rule: LoginDirRule::Argv(|args, run| {
            crate::providers::claude_isolation::deny_login_dirs(args, run.settings_at, run.dirs)
        }),
        account_env: AccountEnvSpec {
            catalog_env_prefixes: &["ANTHROPIC_", "CLAUDE_"],
            profile_dir: ProfileDirEnv::ClaudeConfigDir,
            isolated_extra_env: &[],
            subscription_env_removals: super::claude_auth::CLAUDE_SUBSCRIPTION_BLOCKED_ENV_VARS,
            isolated_only_subscription_removals: &["CLAUDE_CODE_OAUTH_TOKEN"],
            subscription_guard: SubscriptionGuard::StripEnvAndPreflight,
            api_key: ApiKeyEnv {
                api_key_var: "ANTHROPIC_API_KEY",
                base_url_var: Some("ANTHROPIC_BASE_URL"),
                clear_vars_without_endpoint: &["ANTHROPIC_BASE_URL"],
                always_clear_vars: &[],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::Standard,
            output: TurnOutput::Stream(StreamDialect::ClaudeStreamJson),
        },
        capabilities: Capabilities {
            room_routing: BotRouting::DeskMcpTools,
            bot_routing: BotRouting::ResponseTags,
            auto_fallback: true,
            auto_fallback_priority: Some(2),
            af_coding_delegation: true,
            text_only_one_shot: true,
            display_only_text: None,
            supports_isolated_bot_resume: REGISTRATION.supports_isolated_bot_resume,
            supports_session_continuation: true,
            read_only: crate::providers::ReadOnlySupport::Native,
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: crate::providers::StructuredProgressSupport::Supported,
            live_subagent_stream: crate::providers::StructuredProgressSupport::Supported,
            deliver_now: true,
            live_tool_approval: true,
            auto_edit_tool_approval: true,
            interactive_question: true,
            subagents: true,
            fork_handoff: true,
            images: true,
            plan_mode: true,
            subagent_stop: true,
            history_hide: false,
            hooks: true,
            skill_switches: true,
            mcp_sse: super::McpSseSupport::Native,
            forbids_supervised_mutating_mcp: false,
            config_dir_override: true,
            cli_memory: crate::providers::CliMemory::AutoSaves {
                turn_off: turn_off_claude_auto_memory,
                drops_resume: false,
            },
        },
        af_worker: super::AfWorkerSpec {
            exec_args: super::WorkerExecArgs {
                workspace_auto: &["--permission-mode", "auto"],
                full_bypass: &["--dangerously-skip-permissions"],
            },
            managed_cost_unobserved: false,
            model_flag: Some("--model"),
            effort_arg: super::EffortArgFormat::Flag("--effort"),
            non_interactive_exec_args: claude_exec_args_non_interactive,
        },
        isolation_args: super::IsolationArgs {
            session: CLAUDE_SESSION_ISOLATION_ARGS,
            bot_extra: CLAUDE_BOT_ISOLATION_ARGS,
            af_worker: CLAUDE_AF_WORKER_ISOLATION_ARGS,
        },
        skills: super::SkillSpec {
            user_dir: Some(".claude/skills"),
            extra_user_dirs: &[],
            project_dir: Some(".claude/skills"),
            user_command_dirs: &[".claude/commands"],
            project_command_dirs: &[".claude/commands"],
            subagent_dir: Some(".claude/agents"),
            subagent_format: super::SubagentFormat::MarkdownFrontmatter,
            override_store: Some(super::SkillOverrideStore::SettingsJson),
        },
        hooks: super::HookSpec {
            sources: &[
                super::HookSourceSpec {
                    scope: super::HookSourceScope::User,
                    path: super::HookSourcePath::File(".claude/settings.json"),
                    format: super::HookFormat::SettingsHooksJson,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::Project,
                    path: super::HookSourcePath::File(".claude/settings.json"),
                    format: super::HookFormat::SettingsHooksJson,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::Local,
                    path: super::HookSourcePath::File(".claude/settings.local.json"),
                    format: super::HookFormat::SettingsHooksJson,
                },
            ],
        },
        unrecorded_worker: true,
        cli_update: CliUpdateSpec {
            managed_local_cli: REGISTRATION.managed_local_cli,
            latest_version_check: true,
            opt_in_auto_update: false,
            update_argv: &["update"],
            disable_auto_update_env: None,
            latest_version_source: Some(
                "https://api.github.com/repos/anthropics/claude-code/releases/latest",
            ),
            install_methods: CLAUDE_INSTALL_METHODS,
        },
    };

    const USES_LEGACY_TOKEN_RESEED: bool = true;

    fn format_headless_worker_args(
        &self,
        args: &mut Vec<String>,
        input: Option<String>,
        exec_args: &[String],
    ) -> Result<(), &'static str> {
        let text_pos = args
            .iter()
            .position(|arg| arg == "-p")
            .map_or(0, |index| index + 1);
        args.splice(text_pos..text_pos, input);
        args.extend(exec_args.iter().cloned());
        Ok(())
    }

    fn headless_worker_session_id(&self, event: &Value) -> Option<String> {
        (event["type"] == "system" && event["subtype"] == "init")
            .then(|| non_empty_trimmed(event.get("session_id")))
            .flatten()
    }

    async fn check_post_update_account_auth(
        &self,
        input: super::PostUpdateAuthCheckInput,
    ) -> crate::provider_update_auto::AccountAuthCheckState {
        let run = crate::setup_status::run_account_cli_command(
            &input.bin,
            &["auth", "status", "--json"],
            &input.probe_env,
            &input.extra_env,
            &input.env_remove,
            input.profile_env_key,
        )
        .await;
        if run.timed_out {
            return crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "claude_auth_status_timeout".to_string(),
            };
        }
        let combined = format!("{}\n{}", run.stdout, run.stderr);
        if let Some(parsed) = super::claude_auth::parse_claude_auth_status(&run.stdout)
            .or_else(|| super::claude_auth::parse_claude_auth_status(&combined))
        {
            if parsed.logged_in {
                let non_sub = parsed.auth_method.as_deref().is_some_and(|m| {
                    matches!(
                        m.to_ascii_lowercase().as_str(),
                        "api_key" | "console" | "bedrock" | "vertex" | "foundry"
                    )
                });
                if non_sub {
                    crate::provider_update_auto::AccountAuthCheckState::Unauthenticated
                } else {
                    crate::provider_update_auto::AccountAuthCheckState::Authenticated {
                        identity: parsed.account_id.or(parsed.email),
                    }
                }
            } else {
                crate::provider_update_auto::AccountAuthCheckState::Unauthenticated
            }
        } else if run.code != Some(0) {
            crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "claude_auth_status_failed".to_string(),
            }
        } else {
            crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "claude_auth_status_unparseable".to_string(),
            }
        }
    }

    fn should_preflight_subscription_turn(
        &self,
        data_dir: &Path,
        account_id: &str,
        env: &std::collections::BTreeMap<String, String>,
    ) -> bool {
        self.allows_subscription_turn_auth(env)
            && super::claude_auth::should_run_live_claude_preflight(data_dir, account_id)
    }

    fn allows_subscription_turn_auth(
        &self,
        env: &std::collections::BTreeMap<String, String>,
    ) -> bool {
        !env.contains_key("ANTHROPIC_API_KEY")
    }

    fn default_host_account_value(&self) -> Option<Value> {
        Some(super::claude_auth::host_default_claude_account_value())
    }

    async fn preflight_subscription_turn(
        &self,
        account: &Value,
        data_dir: &Path,
        probe_env: &SetupProbeEnv,
    ) -> Result<Option<u64>, super::SubscriptionTurnPreflightError> {
        super::claude_auth::preflight_claude_subscription_turn(account, data_dir, probe_env)
            .await
            .map(|preflight| Some(preflight.auth_generation))
            .map_err(|pre_err| super::SubscriptionTurnPreflightError {
                identity_mismatch: pre_err.failure_class
                    == super::claude_auth::ClaudeAuthFailureClass::AccountOrgMismatch,
                clears_existing_login: pre_err.code == "account_login_required"
                    || pre_err.failure_class.clears_existing_login(),
                code: pre_err.code,
                message: pre_err.message,
            })
    }

    fn reconcile_subscription_turn_failure(
        &self,
        data_dir: &Path,
        account_id: &str,
        started_gen: u64,
        code: &'static str,
        message: &str,
    ) -> bool {
        let failure_class = super::claude_auth::classify_claude_turn_error(code, message, None);
        let disposition = super::claude_auth::record_claude_turn_auth_failure(
            data_dir,
            account_id,
            started_gen,
            failure_class,
        );
        failure_class.clears_existing_login()
            && disposition
                != super::claude_auth::ClaudeStaleErrorDisposition::IgnoredStaleGeneration
    }

    async fn logout_account_for_route(
        &self,
        req: &super::RouteAccountLogoutRequest<'_>,
    ) -> super::RouteAccountLogoutOutcome {
        match super::claude_auth::logout_claude_isolated_account(
            req.account,
            req.data_dir,
            req.probe_env,
        )
        .await
        {
            Ok(logged_out) => super::RouteAccountLogoutOutcome::LoggedOut {
                auth_generation: Some(logged_out.auth_generation as i64),
                snapshot: Box::new(
                    crate::provider_secrets_store::AccountProbeSnapshot::needs_login(
                        None,
                        None,
                        "Claude Code 로그인이 필요합니다".to_string(),
                    ),
                ),
            },
            Err(super::claude_auth::ClaudeLogoutError::Unsupported(msg)) => {
                super::RouteAccountLogoutOutcome::Unsupported(msg)
            }
            Err(
                super::claude_auth::ClaudeLogoutError::NotInstalled(msg)
                | super::claude_auth::ClaudeLogoutError::Failed(msg),
            ) => super::RouteAccountLogoutOutcome::Failed {
                status: http::StatusCode::INTERNAL_SERVER_ERROR,
                code: "account_logout_failed",
                message: msg,
            },
        }
    }

    fn resolve_model_orchestration(
        &self,
        query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        resolve_model_orchestration_from_table(
            CLAUDE_ORCHESTRATION_DESCRIPTORS,
            query,
            Self::ORCHESTRATION_TRANSPORT,
            is_claude_orchestration_alias,
        )
    }

    fn reset_bound_identity_for_rebind(
        &self,
        data_dir: &Path,
        account_id: &str,
        auth_generation: i64,
    ) {
        let _ = super::claude_auth::reset_claude_bound_identity_for_rebind(
            data_dir,
            account_id,
            Some(auth_generation),
        );
    }

    fn clear_account_state(&self, data_dir: &Path, account_id: &str) {
        super::claude_auth::remove_claude_auth_record(data_dir, account_id);
    }

    fn build_login_command_payload(
        &self,
        account_id: &str,
        data_dir: &Path,
        validated_profile_dir: Option<&Path>,
    ) -> Option<Value> {
        let home_dir = crate::agy_account::resolve_user_home_dir(data_dir);
        super::claude_auth::build_claude_login_command_payload(
            account_id,
            validated_profile_dir,
            &home_dir,
        )
    }

    async fn probe_account_identity(
        &self,
        ctx: &super::AccountIdentityProbeContext<'_>,
    ) -> super::AccountIdentityProbeOutcome {
        let desc = &Self::DESCRIPTOR;
        if crate::setup_status::find_executable(desc.binary_name, ctx.probe_env).is_none() {
            let snap = crate::provider_secrets_store::AccountProbeSnapshot::not_connected(Some(
                format!("{} CLI가 설치되지 않았습니다", desc.display_name),
            ));
            return super::AccountIdentityProbeOutcome {
                verification_state:
                    crate::account_auth_runtime::AccountVerificationState::Unverified,
                isolation_status: crate::account_auth_runtime::AccountIsolationStatus::Unverified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::None,
                identity_subject: None,
                identity_org: None,
                failure_class: snap
                    .failure_class
                    .as_deref()
                    .and_then(crate::account_auth_runtime::AccountFailureClass::parse),
                error_message: snap.error_message.clone(),
                snapshot: Some(snap),
            };
        }
        let res = super::claude_auth::probe_claude_subscription_account(
            ctx.account,
            ctx.data_dir,
            ctx.probe_env,
        )
        .await;
        let mut snap = res.snapshot;
        snap.verification_state = Some(res.record.verification_state.as_str().to_string());
        snap.isolation_status = Some(res.record.isolation_status.as_str().to_string());
        let (identity_source, identity_source_str) = match res.record.identity_source {
            super::claude_auth::ClaudeIdentitySource::CliStatus => (
                crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                "official_cli",
            ),
            super::claude_auth::ClaudeIdentitySource::None => (
                crate::account_auth_runtime::AccountIdentitySource::None,
                "none",
            ),
        };
        snap.identity_source = Some(identity_source_str.to_string());
        snap.identity_subject = res
            .record
            .identity_subject_hash
            .clone()
            .or_else(|| snap.account_email.clone());
        snap.identity_org = res.record.identity_org_id.clone();
        snap.failure_class = res.record.failure_class.map(|c| c.as_str().to_string());
        snap.auth_generation = Some(ctx.auth_generation);
        let verification_state = match res.record.verification_state.as_str() {
            "verified" => crate::account_auth_runtime::AccountVerificationState::Verified,
            "needs_login" => crate::account_auth_runtime::AccountVerificationState::NeedsLogin,
            "unsupported" => crate::account_auth_runtime::AccountVerificationState::Unsupported,
            _ => crate::account_auth_runtime::AccountVerificationState::Unverified,
        };
        let isolation_status = match res.record.isolation_status.as_str() {
            "isolated_verified" => {
                crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified
            }
            "host_shared" => crate::account_auth_runtime::AccountIsolationStatus::HostShared,
            "unsupported" => crate::account_auth_runtime::AccountIsolationStatus::Unsupported,
            _ => crate::account_auth_runtime::AccountIsolationStatus::Unverified,
        };
        super::AccountIdentityProbeOutcome {
            verification_state,
            isolation_status,
            identity_source,
            identity_subject: snap.identity_subject.clone(),
            identity_org: snap.identity_org.clone(),
            failure_class: snap
                .failure_class
                .as_deref()
                .and_then(crate::account_auth_runtime::AccountFailureClass::parse),
            error_message: snap.error_message.clone(),
            snapshot: Some(snap),
        }
    }
}

const CLAUDE_AUTO_MEMORY_OFF_ENV: &str = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";
const CLAUDE_READ_ONLY_TOOLS: &str = "Read,Grep,Glob,WebSearch,WebFetch";
const CLAUDE_BOT_WORKSPACE_WRITE_TOOLS: &str = "Read,Edit,Write,Glob,Grep,WebSearch,WebFetch";

fn claude_tool_profile_args(profile: ToolProfile, isolation: IsolationScope) -> Vec<String> {
    match profile {
        ToolProfile::NoTools => vec!["--tools".to_string(), String::new()],
        ToolProfile::ReadOnlyExplorer => match isolation {
            IsolationScope::Session | IsolationScope::AfWorker => {
                vec!["--tools".to_string(), CLAUDE_READ_ONLY_TOOLS.to_string()]
            }
            IsolationScope::Bot => vec![
                "--tools".to_string(),
                CLAUDE_READ_ONLY_TOOLS.to_string(),
                "--allowedTools".to_string(),
                CLAUDE_READ_ONLY_TOOLS.to_string(),
            ],
        },
        ToolProfile::WriteWorker => Vec::new(),
    }
}

fn claude_abs_dir_glob_rule(tool: &str, dir: &Path) -> Option<String> {
    let resolved = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let raw = resolved.display().to_string();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let prefixed = if trimmed.starts_with('/') {
        format!("/{trimmed}")
    } else {
        format!("//{trimmed}")
    };
    Some(format!("{tool}({prefixed}/**)"))
}

fn turn_off_claude_auto_memory(transport: &mut TurnTransport) -> Result<(), ProviderError> {
    let TurnTransport::OneShotCli { spawn, .. } = transport else {
        return Err(crate::providers::cli_memory_not_off());
    };
    let account_env = AccountRuntimeEnv {
        env: spawn.env.clone(),
        env_remove: spawn.env_remove.clone(),
    };
    let inherited = std::env::var("CLAUDE_CONFIG_DIR").ok();
    let config_dir = super::claude_isolation::resolve_effective_claude_config_dir_with(
        &account_env,
        inherited.as_deref(),
        isolated_bin_dir_from_env().is_some(),
    )?
    .or_else(|| {
        spawn
            .env
            .get("HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .map(|home| home.join(".claude"))
    })
    .ok_or_else(crate::providers::cli_memory_not_off)?;
    let mut config_dirs = vec![config_dir.clone()];
    if let Ok(resolved) = std::fs::canonicalize(&config_dir)
        && resolved != config_dir
    {
        config_dirs.push(resolved);
    }
    let deny_rules = config_dirs
        .iter()
        .flat_map(|dir| {
            ["Read", "Edit", "Write"]
                .map(|tool| format!("{tool}(/{}/**)", dir.join("projects").display()))
        })
        .collect::<Vec<_>>()
        .join(",");
    let known = claude_option_value_at(&spawn.args, "--disallowedTools")
        .and_then(|at| spawn.args.get_mut(at));
    match known {
        Some(rules) => {
            rules.push(',');
            rules.push_str(&deny_rules);
        }
        None => spawn
            .args
            .extend(["--disallowedTools".to_string(), deny_rules]),
    }
    spawn
        .env_remove
        .retain(|key| key != CLAUDE_AUTO_MEMORY_OFF_ENV);
    spawn
        .env
        .insert(CLAUDE_AUTO_MEMORY_OFF_ENV.to_string(), "1".to_string());
    Ok(())
}

fn claude_protected_name_deny_rules(dir: &Path) -> Vec<String> {
    let mut rules = Vec::new();
    for tool in ["Edit", "Write"] {
        let Some(root_glob) = claude_abs_dir_glob_rule(tool, dir) else {
            continue;
        };
        let Some(base) = root_glob.strip_suffix("/**)") else {
            continue;
        };
        for name in crate::workspace_isolation::BOT_PROTECTED_PATH_NAMES {
            let class_name: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphabetic() {
                        format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
                    } else {
                        c.to_string()
                    }
                })
                .collect();
            for spelling in [name, class_name.as_str()] {
                rules.push(format!("{base}/**/{spelling})"));
                rules.push(format!("{base}/**/{spelling}/**)"));
            }
        }
    }
    rules
}

impl ClaudeAdapter {
    pub(super) const fn uses_interactive_stdio(
        permission: ResolvedPermission,
        isolation: IsolationScope,
    ) -> bool {
        matches!(isolation, IsolationScope::Session)
            && !permission.rejects_interactive_prompts()
            && !matches!(permission.profile(), ToolProfile::NoTools)
            && matches!(
                permission.policy(),
                TurnPermissionPolicy::Supervised | TurnPermissionPolicy::WorkspaceAutoEdit
            )
    }

    fn permission_plan_for_scope(
        &self,
        permission: ResolvedPermission,
        isolation: IsolationScope,
    ) -> Vec<String> {
        let interactive_stdio = Self::uses_interactive_stdio(permission, isolation);
        let mut args = if permission.policy() == TurnPermissionPolicy::BotWorkspaceWrite {
            vec![
                "--tools".to_string(),
                CLAUDE_BOT_WORKSPACE_WRITE_TOOLS.to_string(),
                "--permission-mode".to_string(),
                "dontAsk".to_string(),
            ]
        } else {
            let mut inner = claude_tool_profile_args(permission.profile(), isolation);
            match permission.policy() {
                TurnPermissionPolicy::WorkspaceAutoEdit => {
                    inner.push("--permission-mode".to_string());
                    inner.push(
                        if interactive_stdio {
                            "acceptEdits"
                        } else {
                            "auto"
                        }
                        .to_string(),
                    );
                }
                TurnPermissionPolicy::FullBypass => {
                    inner.push("--dangerously-skip-permissions".to_string());
                }
                TurnPermissionPolicy::UnattendedReject => {
                    inner.push("--permission-mode".to_string());
                    inner.push("dontAsk".to_string());
                }
                TurnPermissionPolicy::BotWorkspaceWrite
                | TurnPermissionPolicy::ReadOnly
                | TurnPermissionPolicy::Supervised => {}
            }
            if interactive_stdio {
                inner.push("--input-format".to_string());
                inner.push("stream-json".to_string());
                if permission.policy() == TurnPermissionPolicy::Supervised {
                    inner.push("--replay-user-messages".to_string());
                }
                inner.push("--permission-prompt-tool".to_string());
                inner.push("stdio".to_string());
            }
            inner
        };
        let has_mode = has_claude_option(&args, "--permission-mode");
        let force_dont_ask = (permission.rejects_interactive_prompts()
            && permission.policy() != TurnPermissionPolicy::FullBypass)
            || (permission.profile() == ToolProfile::ReadOnlyExplorer
                && matches!(
                    isolation,
                    IsolationScope::Session | IsolationScope::AfWorker
                ));
        if force_dont_ask && !has_mode {
            args.push("--permission-mode".to_string());
            args.push("dontAsk".to_string());
        }
        args
    }
}

impl PermissionMapping for ClaudeAdapter {
    type Plan = Vec<String>;

    fn permission_plan(&self, permission: ResolvedPermission) -> Vec<String> {
        self.permission_plan_for_scope(permission, IsolationScope::Session)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaudeOptionValue {
    Separate(usize),
    Inline(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaudeFlagArity {
    None,
    Single,
    Variadic,
}

fn claude_flag_arity(arg: &str) -> ClaudeFlagArity {
    if matches!(
        arg,
        "--tools"
            | "--allowedTools"
            | "--allowed-tools"
            | "--disallowedTools"
            | "--disallowed-tools"
            | "--add-dir"
            | "--mcp-config"
    ) {
        ClaudeFlagArity::Variadic
    } else if matches!(
        arg,
        "--append-system-prompt"
            | "--system-prompt"
            | "--resume"
            | "--model"
            | "--effort"
            | "--output-format"
            | "--input-format"
            | "--permission-prompt-tool"
            | "--settings"
            | "--permission-mode"
            | "--setting-sources"
            | "--max-turns"
    ) {
        ClaudeFlagArity::Single
    } else {
        ClaudeFlagArity::None
    }
}

fn for_each_claude_option_raw<'a>(
    args: &'a [String],
    mut visit: impl FnMut(&'a str, usize, Option<&'a str>, &'a [String]),
) {
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        if arg == "--" {
            break;
        }
        if arg.starts_with('-')
            && let Some((flag, value)) = arg.split_once('=')
        {
            visit(flag, at, Some(value), &[]);
            at += 1;
            continue;
        }
        match claude_flag_arity(arg) {
            ClaudeFlagArity::Variadic => {
                let start = (at + 1).min(args.len());
                let mut end = (at + 2).min(args.len());
                while end < args.len() && !args[end].starts_with('-') && args[end] != "--" {
                    end += 1;
                }
                visit(arg, at, None, &args[start..end]);
                at = end;
            }
            ClaudeFlagArity::Single => {
                let end = (at + 2).min(args.len());
                let start = (at + 1).min(args.len());
                visit(arg, at, None, &args[start..end]);
                at = end;
            }
            ClaudeFlagArity::None => {
                visit(arg, at, None, &[]);
                at += 1;
            }
        }
    }
}

fn for_each_claude_option_token<'a>(
    args: &'a [String],
    mut visit: impl FnMut(&'a str, &[&'a str]),
) {
    for_each_claude_option_raw(args, |flag, _, inline, sep| {
        if let Some(value) = inline {
            visit(flag, &[value]);
        } else {
            let borrowed: Vec<&'a str> = sep.iter().map(String::as_str).collect();
            visit(flag, &borrowed);
        }
    });
}

fn for_each_claude_option_value(
    args: &[String],
    option: &str,
    mut visit: impl FnMut(ClaudeOptionValue),
) {
    for_each_claude_option_raw(args, |flag, at, inline, sep| {
        if flag != option {
            return;
        }
        if inline.is_some() {
            visit(ClaudeOptionValue::Inline(at));
        } else if !sep.is_empty() {
            visit(ClaudeOptionValue::Separate(at + 1));
        }
    });
}

fn has_claude_option(args: &[String], option: &str) -> bool {
    let mut found = false;
    for_each_claude_option_value(args, option, |_| found = true);
    found
}

fn claude_option_value_at(args: &[String], option: &str) -> Option<usize> {
    let mut found = None;
    for_each_claude_option_value(args, option, |match_pos| {
        if found.is_none()
            && let ClaudeOptionValue::Separate(at) = match_pos
        {
            found = Some(at);
        }
    });
    found
}

fn append_claude_allowed_tools(args: &mut Vec<String>, extra_tools: &[String]) {
    if extra_tools.is_empty() {
        return;
    }
    if let Some(at) = claude_option_value_at(args, "--allowedTools") {
        let mut existing: Vec<String> = args[at]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        for tool in extra_tools {
            if !existing.iter().any(|cur| cur == tool) {
                existing.push(tool.clone());
            }
        }
        args[at] = existing.join(",");
    } else {
        args.push("--allowedTools".to_string());
        args.push(extra_tools.join(","));
    }
}

pub(crate) fn claude_mcp_allowed_tools(server_name: &str, tool_names: &[String]) -> Vec<String> {
    let mut counts = HashMap::new();
    let mut candidates = Vec::new();
    for tool in tool_names {
        let normalized = tool.replace('.', "_");
        let qualified = format!("mcp__{server_name}__{normalized}");
        if qualified.len() > 64
            || normalized.is_empty()
            || !normalized
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            continue;
        }
        *counts.entry(qualified.clone()).or_insert(0usize) += 1;
        candidates.push(qualified);
    }
    candidates.retain(|name| counts[name] == 1);
    candidates
}

pub(crate) fn attach_room_routing(
    spawn: &mut ProcessSpec,
    url: &str,
    token_env: &str,
    token: &str,
    names: &[String],
) {
    let config = serde_json::json!({"mcpServers":{"afdesk":{"type":"http","url":url,"headers":{"Authorization":format!("Bearer ${{{token_env}}}")}}}});
    spawn.env.insert(token_env.to_owned(), token.to_owned());
    spawn
        .args
        .extend(["--mcp-config".to_owned(), config.to_string()]);
    let tools = claude_mcp_allowed_tools("afdesk", names);
    append_claude_allowed_tools(&mut spawn.args, &tools);
}

pub(crate) fn append_claude_mcp_attachment(
    args: &mut Vec<String>,
    config_path: &Path,
    server_name: &str,
    allowed_tool_names: &[String],
) {
    args.push("--mcp-config".to_string());
    args.push(config_path.display().to_string());
    let mcp_tools = claude_mcp_allowed_tools(server_name, allowed_tool_names);
    append_claude_allowed_tools(args, &mcp_tools);
}

impl ClaudeAdapter {
    pub fn try_launch(&self, request: &TurnRequest<'_>) -> Result<TurnTransport, ProviderError> {
        let isolation_plan =
            crate::providers::claude_isolation::validate_and_build_claude_session_isolation(
                request,
            )?;
        let mut args = Vec::new();
        let clean_resume = request
            .resume_token
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let clean_model = request
            .model
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));
        let clean_effort = request.effort.map(str::trim).filter(|s| !s.is_empty());
        let available_handoff = request
            .handoff_context
            .map(str::trim)
            .filter(|context| !context.is_empty());
        let handoff_context = available_handoff.filter(|_| request.resume_token.is_none());

        let effective_prompt = crate::chat_attachments::append_attachments_prompt_block(
            request.prompt,
            handoff_context,
            request.attachments,
        );
        let framed_prompt = frame_prompt(&effective_prompt, None, handoff_context);
        let interactive_stdio = Self::uses_interactive_stdio(request.permission, request.isolation);
        let supervised_stdio =
            interactive_stdio && request.permission.policy() == TurnPermissionPolicy::Supervised;
        let auto_edit_stdio = interactive_stdio
            && request.permission.policy() == TurnPermissionPolicy::WorkspaceAutoEdit;
        args.push("-p".to_string());
        args.push("--output-format".to_string());
        args.push("stream-json".to_string());
        args.push("--verbose".to_string());
        args.push("--include-partial-messages".to_string());
        let isolation_args = match request.isolation {
            IsolationScope::AfWorker => CLAUDE_AF_WORKER_ISOLATION_ARGS,
            IsolationScope::Session | IsolationScope::Bot => CLAUDE_SESSION_ISOLATION_ARGS,
        };
        args.extend(isolation_args.iter().map(|arg| (*arg).to_string()));
        let settings = match isolation_plan.as_ref() {
            Some(plan) => Some(plan.settings_json.clone()),
            None => supervised_stdio
                .then_some(crate::tool_approvals::CLAUDE_SUPERVISED_ASK_TOOLS)
                .or_else(|| {
                    auto_edit_stdio.then_some(crate::turn_control_wire::CLAUDE_AUTO_EDIT_ASK_TOOLS)
                })
                .map(|ask_tools| {
                    serde_json::json!({
                        "permissions": {
                            "ask": ask_tools,
                        }
                    })
                    .to_string()
                }),
        };
        let wants_fast_mode = request
            .service_tier
            .map(str::trim)
            .is_some_and(|t| t.eq_ignore_ascii_case("fast"));
        let settings = if wants_fast_mode {
            let mut merged = settings
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(obj) = merged.as_object_mut() {
                obj.insert("fastMode".to_string(), Value::Bool(true));
            }
            Some(merged.to_string())
        } else {
            settings
        };
        let mut settings_at = settings.map(|settings| {
            args.push("--settings".to_string());
            args.push(settings);
            args.len() - 1
        });
        if let Some(rp) = request.instructions.as_deref() {
            args.push("--append-system-prompt".to_string());
            args.push(rp.to_string());
        }
        if let Some(tok) = clean_resume {
            args.push("--resume".to_string());
            args.push(tok.to_string());
        }
        if let Some(m) = clean_model {
            args.push("--model".to_string());
            args.push(m.to_string());
        }
        if let Some(e) = clean_effort {
            let norm_effort = e.to_ascii_lowercase();
            if is_safe_effort_token(&norm_effort) {
                args.push("--effort".to_string());
                args.push(norm_effort);
            }
        }
        args.extend(self.permission_plan_for_scope(request.permission, request.isolation));
        let (effective_cwd, readable_dirs, rule_dirs) = match isolation_plan.as_ref() {
            Some(plan) => {
                let mut canonical_rule_dirs: Vec<std::path::PathBuf> = Vec::with_capacity(
                    plan.canonical_attachments.len() + plan.canonical_extra_readable_dirs.len(),
                );
                for att in &plan.canonical_attachments {
                    if let Some(parent) = att.parent()
                        && !canonical_rule_dirs
                            .iter()
                            .any(|existing| existing == parent)
                    {
                        canonical_rule_dirs.push(parent.to_path_buf());
                    }
                }
                for extra_dir in &plan.canonical_extra_readable_dirs {
                    if !canonical_rule_dirs
                        .iter()
                        .any(|existing| existing == extra_dir)
                    {
                        canonical_rule_dirs.push(extra_dir.clone());
                    }
                }
                (
                    plan.canonical_cwd.as_deref(),
                    plan.add_dirs.clone(),
                    canonical_rule_dirs,
                )
            }
            None => {
                let mut dirs =
                    crate::chat_attachments::collect_attachment_parent_dirs(request.attachments);
                for extra_dir in request.extra_readable_dirs {
                    if !extra_dir.as_os_str().is_empty()
                        && !dirs.iter().any(|existing| existing == extra_dir)
                    {
                        dirs.push(extra_dir.clone());
                    }
                }
                (request.cwd, dirs.clone(), dirs)
            }
        };
        for dir in &readable_dirs {
            args.push("--add-dir".to_string());
            args.push(dir.display().to_string());
        }
        if auto_edit_stdio {
            let mut deny_candidates = readable_dirs.clone();
            for dir in &rule_dirs {
                if !deny_candidates.iter().any(|existing| existing == dir) {
                    deny_candidates.push(dir.clone());
                }
            }
            if !deny_candidates.is_empty() {
                super::claude_isolation::deny_add_dir_edits(
                    &mut args,
                    &mut settings_at,
                    effective_cwd,
                    &deny_candidates,
                );
            }
        }
        let has_attachments = !request.attachments.is_empty();
        let has_web_url = request.permission.grants_web_url(request.prompt);
        let has_extra_readable_dirs = !request.extra_readable_dirs.is_empty()
            && request.permission.profile() != ToolProfile::NoTools;
        if request.permission.policy() == TurnPermissionPolicy::BotWorkspaceWrite {
            let mut scoped_rules: Vec<String> = Vec::new();
            if let Some(cwd) = effective_cwd {
                for tool in ["Read", "Edit", "Write", "Glob", "Grep"] {
                    if let Some(rule) = claude_abs_dir_glob_rule(tool, cwd) {
                        scoped_rules.push(rule);
                    }
                }
            }
            for dir in &rule_dirs {
                if let Some(rule) = claude_abs_dir_glob_rule("Read", dir) {
                    scoped_rules.push(rule);
                }
            }
            scoped_rules.push("WebSearch".to_string());
            scoped_rules.push("WebFetch".to_string());
            append_claude_allowed_tools(&mut args, &scoped_rules);
            if let Some(cwd) = effective_cwd {
                let deny_rules = claude_protected_name_deny_rules(cwd);
                if !deny_rules.is_empty() {
                    args.push("--disallowedTools".to_string());
                    args.push(deny_rules.join(","));
                }
            }
        } else if request.permission.profile() == ToolProfile::ReadOnlyExplorer
            && matches!(
                request.isolation,
                IsolationScope::Session | IsolationScope::AfWorker
            )
            && request.permission.policy() != TurnPermissionPolicy::UnattendedReject
        {
            let mut ro_rules: Vec<String> = Vec::new();
            if let Some(cwd) = effective_cwd {
                for tool in ["Read", "Grep", "Glob"] {
                    if let Some(rule) = claude_abs_dir_glob_rule(tool, cwd) {
                        ro_rules.push(rule);
                    }
                }
            }
            for dir in &rule_dirs {
                for tool in ["Read", "Grep", "Glob"] {
                    if let Some(rule) = claude_abs_dir_glob_rule(tool, dir) {
                        ro_rules.push(rule);
                    }
                }
            }
            if ro_rules.is_empty() {
                for tool in ["Read", "Grep", "Glob"] {
                    ro_rules.push(tool.to_string());
                }
            }
            if request.permission.allows_read_only_web_search() {
                ro_rules.push("WebSearch".to_string());
                ro_rules.push("WebFetch".to_string());
            }
            append_claude_allowed_tools(&mut args, &ro_rules);
        } else if (has_attachments || has_web_url || has_extra_readable_dirs)
            && request.permission.policy() != TurnPermissionPolicy::UnattendedReject
        {
            let mut unlocked_tools: Vec<String> = Vec::new();
            let mut allowed_rules: Vec<String> = Vec::new();
            if has_attachments {
                unlocked_tools.push("Read".to_string());
                if request.permission.profile() == ToolProfile::NoTools && !rule_dirs.is_empty() {
                    for dir in &rule_dirs {
                        if let Some(rule) = claude_abs_dir_glob_rule("Read", dir) {
                            allowed_rules.push(rule);
                        }
                    }
                } else if request.permission.profile() != ToolProfile::NoTools {
                    allowed_rules.push("Read".to_string());
                }
            }
            if has_extra_readable_dirs {
                for dir in &rule_dirs {
                    if let Some(rule) = claude_abs_dir_glob_rule("Read", dir)
                        && !allowed_rules.iter().any(|existing| existing == &rule)
                    {
                        allowed_rules.push(rule);
                    }
                }
            }
            if has_web_url {
                unlocked_tools.push("WebFetch".to_string());
                allowed_rules.push("WebFetch".to_string());
            }
            if request.permission.profile() == ToolProfile::NoTools
                && let Some(at) = claude_option_value_at(&args, "--tools")
            {
                let mut existing: Vec<String> = args[at]
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
                for tool in &unlocked_tools {
                    if !existing.iter().any(|cur| cur == tool) {
                        existing.push(tool.clone());
                    }
                }
                args[at] = existing.join(",");
            }
            append_claude_allowed_tools(&mut args, &allowed_rules);
        }
        match request.isolation {
            IsolationScope::AfWorker => {}
            IsolationScope::Session => {
                if let Some(wi) = &request.session_work_items_mcp
                    && (wi.allowed_when_read_only()
                        || request.permission.allows_session_work_items_mcp())
                    && let Some(config_path) = &wi.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &wi.server_name,
                        &wi.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_lsp_bridge(IsolationScope::Session)
                    && let Some(lsp) = &request.lsp_bridge_mcp
                    && let Some(config_path) = &lsp.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &lsp.server_name,
                        &lsp.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_inline_report_mcp(IsolationScope::Session)
                    && let Some(ir) = &request.inline_report_mcp
                    && let Some(config_path) = &ir.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &ir.server_name,
                        &ir.allowed_tool_names,
                    );
                }
                if !crate::mcp_schema_compat::is_class_b_off()
                    && request
                        .permission
                        .allows_fallback_todo_mcp(IsolationScope::Session)
                    && let Some(fb) = &request.fallback_todo_mcp
                    && let Some(config_path) = &fb.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &fb.server_name,
                        &fb.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_secret_request_mcp(IsolationScope::Session)
                    && let Some(sr) = &request.secret_request_mcp
                    && let Some(config_path) = &sr.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &sr.server_name,
                        &sr.allowed_tool_names,
                    );
                }
                if let Some(ro) = &request.readonly_mcp
                    && let Some(config_path) = &ro.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &ro.server_name,
                        &ro.allowed_tool_names,
                    );
                    crate::pm_swarm_argv::claude::append_pm_swarm_mcp_args(
                        &mut args,
                        ro.pm_swarm.as_ref(),
                    );
                }
                if request.permission.allows_skill_mcp(IsolationScope::Session)
                    && let Some(sm) = &request.skill_mcp
                    && let Some(config_path) = &sm.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &sm.server_name,
                        &sm.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_external_mcp_installs(IsolationScope::Session)
                    && let Some(ext) = &request.external_mcp
                    && !ext.servers.is_empty()
                    && ext.servers.iter().all(|srv| {
                        request.permission.allows_external_mcp_server(
                            SupportedProvider::Claude,
                            IsolationScope::Session,
                            &srv.risk_tier,
                        )
                    })
                    && let Some(config_path) = &ext.mcp_config_path
                {
                    args.push("--mcp-config".to_string());
                    args.push(config_path.display().to_string());
                }
            }
            IsolationScope::Bot => {
                args.extend(
                    CLAUDE_BOT_ISOLATION_ARGS
                        .iter()
                        .map(|arg| (*arg).to_string()),
                );
                let mut attached_bot_mcp = false;
                if let Some(ro) = &request.readonly_mcp
                    && let Some(config_path) = &ro.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &ro.server_name,
                        &ro.allowed_tool_names,
                    );
                    attached_bot_mcp = true;
                }
                if request.permission.allows_skill_mcp(IsolationScope::Bot)
                    && let Some(sm) = &request.skill_mcp
                    && let Some(config_path) = &sm.mcp_config_path
                {
                    append_claude_mcp_attachment(
                        &mut args,
                        config_path,
                        &sm.server_name,
                        &sm.allowed_tool_names,
                    );
                    attached_bot_mcp = true;
                }
                if request
                    .permission
                    .allows_external_mcp_installs(IsolationScope::Bot)
                    && let Some(ext) = &request.external_mcp
                    && !ext.servers.is_empty()
                    && ext.servers.iter().all(|srv| {
                        request.permission.allows_external_mcp_server(
                            SupportedProvider::Claude,
                            IsolationScope::Bot,
                            &srv.risk_tier,
                        )
                    })
                    && let Some(config_path) = &ext.mcp_config_path
                {
                    args.push("--mcp-config".to_string());
                    args.push(config_path.display().to_string());
                    let bot_tools = ext.claude_bot_allowed_tools();
                    append_claude_allowed_tools(&mut args, &bot_tools);
                    attached_bot_mcp = true;
                }
                if attached_bot_mcp && !has_claude_option(&args, "--permission-mode") {
                    args.push("--permission-mode".to_string());
                    args.push("dontAsk".to_string());
                }
            }
        }

        let interactive_control = interactive_stdio.then(|| StdioControlSpec {
            app_server: None,
            initial_user_message: serde_json::json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": framed_prompt,
                }
            })
            .to_string(),
        });

        let mut env = request.account_env.env.clone();
        let mut env_remove = request.account_env.env_remove.clone();
        let inherited_cfg = std::env::var("CLAUDE_CONFIG_DIR").ok();
        let effective_config_dir =
            crate::providers::claude_isolation::resolve_effective_claude_config_dir_with(
                request.account_env,
                inherited_cfg.as_deref(),
                isolated_bin_dir_from_env().is_some(),
            )?;
        super::claude_auth::enforce_claude_subscription_spawn_boundary(
            &mut env,
            &mut env_remove,
            effective_config_dir.as_deref(),
            effective_cwd,
        )
        .map_err(|message| ProviderError::IsolationRejected {
            code: "account_identity_unverified",
            message,
        })?;
        if let Some((key, value)) = Self::DESCRIPTOR.cli_update.disable_auto_update_env {
            env.insert(key.to_string(), value.to_string());
        }
        Ok(TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input: (!interactive_stdio).then_some(framed_prompt),
                args,
                env,
                env_remove,
                login_guard: LoginDirGuard::for_turn(
                    SupportedProvider::Claude,
                    request.isolation,
                    isolation_plan.is_some(),
                ),
                settings_at,
                write_boundary: Default::default(),
            },
            dialect: StreamDialect::ClaudeStreamJson,
            startup_timeout: Self::DESCRIPTOR.turn.startup_timeout,
            interactive_control,
        })
    }
}

impl TurnLauncher for ClaudeAdapter {
    fn checked_launch(&self, request: &TurnRequest<'_>) -> Result<TurnTransport, ProviderError> {
        self.try_launch(request)
    }

    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        self.try_launch(request)
            .unwrap_or_else(|err| panic!("claude isolation check failed closed: {err}"))
    }
}

impl SetupProbe for ClaudeAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        let started = Instant::now();
        let desc = &Self::DESCRIPTOR;
        let mut check = base_provider_check(desc);
        let Some(bin) = locate_provider_binary(desc, env, &mut check, started) else {
            return check;
        };

        check.installed = true;
        check.executable_path = Some(bin.display().to_string());
        let pre_probe_fingerprint = claude_binary_fingerprint(&bin);
        let (ver_run, auth_run) = tokio::join!(
            run_cli_command(&bin, &["--version"], env),
            run_cli_command(&bin, &["auth", "status"], env),
        );
        if ver_run.code == Some(0) {
            check.version = parse_version(&ver_run.stdout);
            if claude_binary_fingerprint(&bin) == pre_probe_fingerprint {
                auto_mode_fallback::record_claude_subagent_stop_version_for_fingerprint(
                    &pre_probe_fingerprint,
                    &ver_run.stdout,
                );
                if let Some(ref version) = check.version {
                    auto_mode_fallback::record_claude_cli_version_for_fingerprint(
                        &pre_probe_fingerprint,
                        version,
                    );
                }
            }
        }

        let login = fix_cmd("login", desc.setup.login_command, None);
        if auth_run.timed_out {
            check.state = "warning".to_string();
            check.message = format!(
                "{} 로그인 상태 확인 시간이 초과되었습니다",
                desc.setup.label
            );
            check.detail = Some(super::claude_auth::redact_claude_status_error(&auth_run));
            check.fix = Some(login);
            check.duration_ms = elapsed_ms(started);
            return check;
        }

        let Some(auth) = super::claude_auth::parse_claude_auth_status(&auth_run.stdout) else {
            check.state = "warning".to_string();
            check.message = format!("{} 로그인 상태를 확인할 수 없습니다", desc.setup.label);
            check.detail = Some(super::claude_auth::redact_claude_status_error(&auth_run));
            check.fix = Some(login);
            check.duration_ms = elapsed_ms(started);
            return check;
        };

        check.logged_in = Some(auth.logged_in);
        check.auth_method = auth.auth_method.clone();
        check.account = auth.email.clone();
        check.login_expires_at = auth.login_expires_at.clone();

        if super::claude_auth::check_claude_status_billing_boundary(&auth).is_err() {
            check.state = "warning".to_string();
            check.message = format!(
                "{} 구독 로그인 대신 API 키 또는 다른 인증 경로가 감지되었습니다",
                desc.setup.label
            );
            check.fix = Some(login);
        } else if !auth.logged_in {
            check.state = "missing".to_string();
            check.message = format!("{} 로그인이 필요합니다", desc.setup.label);
            check.fix = Some(login);
        } else if expires_within(auth.login_expires_at.as_deref(), LOGIN_EXPIRY_WARNING_DAYS) {
            check.state = "warning".to_string();
            check.message = format!(
                "{} 로그인이 곧 만료됩니다. 다시 로그인하세요",
                desc.setup.label
            );
            check.fix = Some(login);
        } else {
            check.state = "ok".to_string();
            check.message = "로그인됨".to_string();
        }
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for ClaudeAdapter {
    async fn discover(
        &self,
        ctx: &DiscoveryContext<'_>,
    ) -> Result<DiscoveryBatch, DiscoveryFailure> {
        discover_claude_models(ctx.bin_path, ctx.child_env).await
    }
}

pub(crate) fn is_claude_terminal_record(value: &Value) -> bool {
    matches!(value["type"].as_str(), Some("result" | "error"))
        || (value.get("type").is_none()
            && (value["result"].is_string() || json_object_has_error_signal(value)))
}

pub(crate) fn is_claude_leftover_team_notice(result: &Value) -> bool {
    result["num_turns"] == 0 && result["origin"]["kind"] == "task-notification"
}

impl QuotaProbe for ClaudeAdapter {
    async fn probe_quota(
        &self,
        _data_dir: &Path,
        _home: &Path,
        _env_path: Option<&str>,
        _account: Option<&Value>,
    ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
        None
    }
}

pub(crate) fn claude_answer_text(result: &Value) -> Option<String> {
    if json_object_has_error_signal(result) {
        return None;
    }
    let keys: &[&str] = if result["type"] == "result" {
        &["result", "response", "text"]
    } else {
        &["result"]
    };
    keys.iter()
        .find_map(|key| non_empty_trimmed(result.get(*key)))
}

pub fn parse_claude_output(stdout: &str, result: Option<&Value>) -> ParsedCliOutput {
    let values = parse_json_values_fwd(stdout);
    let mut tool_events = Vec::new();
    for val in &values {
        extract_claude_or_agy_tool_events(val, &mut tool_events, 0);
    }
    ParsedCliOutput {
        text: result.and_then(claude_answer_text).unwrap_or_default(),
        resume_token: result
            .and_then(|v| non_empty_trimmed(v.get("session_id")))
            .or_else(|| {
                values
                    .iter()
                    .rev()
                    .find_map(|v| non_empty_trimmed(v.get("session_id")))
            }),
        tool_events,
    }
}

fn apply_claude_model_usage(model_usage: &Value, snapshot: &mut CliUsageSnapshot) {
    let Some(map) = model_usage.as_object() else {
        return;
    };
    let mut best_model: Option<(i64, String)> = None;
    let mut input = 0i64;
    let mut output = 0i64;
    let mut cache_read = 0i64;
    let mut cache_write = 0i64;
    let mut reasoning = 0i64;
    let mut sum_cost = 0.0f64;
    let mut any_cost = false;
    let mut any_tokens_field = false;

    for (model_name, entry) in map {
        let e_in_opt = json_i64(entry, &["inputTokens", "input_tokens"]);
        let e_out_opt = json_i64(entry, &["outputTokens", "output_tokens"]);
        let e_cr_opt = json_i64(
            entry,
            &[
                "cacheReadInputTokens",
                "cache_read_input_tokens",
                "cacheReadTokens",
            ],
        );
        let e_cw_opt = json_i64(
            entry,
            &[
                "cacheCreationInputTokens",
                "cache_creation_input_tokens",
                "cacheWriteTokens",
            ],
        );
        let e_reas_opt = json_i64(
            entry,
            &["thinkingTokens", "thinking_tokens", "reasoningTokens"],
        );
        if e_in_opt.is_some()
            || e_out_opt.is_some()
            || e_cr_opt.is_some()
            || e_cw_opt.is_some()
            || e_reas_opt.is_some()
        {
            any_tokens_field = true;
        }
        let e_in = e_in_opt.unwrap_or(0);
        let e_out = e_out_opt.unwrap_or(0);
        let e_cr = e_cr_opt.unwrap_or(0);
        let e_cw = e_cw_opt.unwrap_or(0);
        let e_reas = e_reas_opt.unwrap_or(0);
        input += e_in;
        output += e_out;
        cache_read += e_cr;
        cache_write += e_cw;
        reasoning += e_reas;
        if let Some(cost) = json_f64(entry, &["costUSD", "cost_usd", "total_cost_usd"])
            && cost >= 0.0
        {
            sum_cost += cost;
            any_cost = true;
        }
        let trimmed_name = model_name.trim();
        if !trimmed_name.is_empty() {
            let weight = e_in + e_out + e_cr + e_cw + e_reas;
            if best_model
                .as_ref()
                .is_none_or(|(best_w, _)| weight > *best_w)
            {
                best_model = Some((weight, trimmed_name.to_string()));
            }
        }
    }

    if snapshot.model.is_none() {
        snapshot.model = best_model.map(|(_, name)| name);
    }
    if !snapshot.has_tokens() && (input + output + cache_read + cache_write + reasoning) > 0 {
        snapshot.input_tokens = input;
        snapshot.output_tokens = output;
        snapshot.cache_read_tokens = cache_read;
        snapshot.cache_write_tokens = cache_write;
        snapshot.reasoning_tokens = reasoning;
    }
    if any_tokens_field {
        snapshot.usage_observed = true;
    }
    if snapshot.reported_cost_usd.is_none() && any_cost {
        snapshot.reported_cost_usd = Some(sum_cost);
    }
}

fn extract_claude_cache_creation_split(usage: &Value, flat_cache_write: i64) -> (i64, i64, bool) {
    let Some(cc) = usage
        .get("cache_creation")
        .or_else(|| usage.get("cacheCreation"))
        .filter(|v| v.is_object())
    else {
        return (flat_cache_write.max(0), 0, false);
    };
    let w5m = json_i64(cc, &["ephemeral_5m_input_tokens", "ephemeral5mInputTokens"])
        .unwrap_or(0)
        .max(0);
    let w1h = json_i64(cc, &["ephemeral_1h_input_tokens", "ephemeral1hInputTokens"])
        .unwrap_or(0)
        .max(0);
    if w5m == 0 && w1h == 0 && flat_cache_write > 0 {
        return (flat_cache_write.max(0), 0, false);
    }
    (w5m, w1h, true)
}

fn is_claude_sidechain_event(val: &Value) -> bool {
    if val.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    val.get("parent_tool_use_id")
        .or_else(|| val.get("parentToolUseId"))
        .is_some_and(|v| match v {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => true,
        })
}

fn claude_usage_object_has_token_fields(usage: &Value) -> bool {
    if !usage.is_object() {
        return false;
    }
    json_i64(usage, &["input_tokens", "inputTokens"]).is_some()
        || json_i64(usage, &["output_tokens", "outputTokens"]).is_some()
        || json_i64(
            usage,
            &[
                "cache_read_input_tokens",
                "cacheReadInputTokens",
                "cache_read_tokens",
                "cacheReadTokens",
                "cached_input_tokens",
            ],
        )
        .is_some()
        || json_i64(
            usage,
            &[
                "cache_creation_input_tokens",
                "cacheCreationInputTokens",
                "cache_write_tokens",
                "cacheWriteTokens",
            ],
        )
        .is_some()
        || json_i64(
            usage,
            &[
                "thinking_tokens",
                "thinkingTokens",
                "reasoning_tokens",
                "reasoningTokens",
            ],
        )
        .is_some()
        || usage
            .get("cache_creation")
            .or_else(|| usage.get("cacheCreation"))
            .filter(|v| v.is_object())
            .is_some_and(|cc| {
                json_i64(cc, &["ephemeral_5m_input_tokens", "ephemeral5mInputTokens"]).is_some()
                    || json_i64(cc, &["ephemeral_1h_input_tokens", "ephemeral1hInputTokens"])
                        .is_some()
            })
}

fn claude_model_usage_has_token_fields(model_usage: &Value) -> bool {
    let Some(map) = model_usage.as_object() else {
        return false;
    };
    map.values().any(claude_usage_object_has_token_fields)
}

fn apply_claude_message_usage_record(
    val: &Value,
    msg_id: Option<String>,
    model: Option<String>,
    usage: &Value,
    snapshot: &mut CliUsageSnapshot,
    saw_result: bool,
) {
    if snapshot.model.is_none() && model.is_some() {
        snapshot.model = model;
    }
    if !usage.is_object() {
        return;
    }
    let inp = json_i64(usage, &["input_tokens", "inputTokens"])
        .unwrap_or(0)
        .max(0);
    let out = json_i64(usage, &["output_tokens", "outputTokens"])
        .unwrap_or(0)
        .max(0);
    let cr = json_i64(
        usage,
        &[
            "cache_read_input_tokens",
            "cacheReadInputTokens",
            "cache_read_tokens",
            "cacheReadTokens",
            "cached_input_tokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let cw = json_i64(
        usage,
        &[
            "cache_creation_input_tokens",
            "cacheCreationInputTokens",
            "cache_write_tokens",
            "cacheWriteTokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let reas = json_i64(
        usage,
        &[
            "thinking_tokens",
            "thinkingTokens",
            "reasoning_tokens",
            "reasoningTokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let (w5m, w1h, has_granular) = extract_claude_cache_creation_split(usage, cw);
    let effective_cw = cw.max(w5m + w1h);
    if inp + out + cr + effective_cw + reas == 0 {
        return;
    }
    let is_sidechain = is_claude_sidechain_event(val);
    let (delta_inp, delta_out, delta_cr, delta_cw, delta_reas) = {
        let metrics = snapshot.cache_metrics_mut();
        let is_new_message = match msg_id.as_ref() {
            Some(id) => metrics.seen_message_ids.insert(id.clone()),
            None => true,
        };
        let step_context = inp + cr + effective_cw;
        if !is_sidechain && step_context > 0 {
            metrics.last_context_tokens = Some(step_context);
            metrics.peak_context_tokens = Some(
                metrics
                    .peak_context_tokens
                    .map_or(step_context, |prev| prev.max(step_context)),
            );
        }
        if is_new_message {
            metrics.api_request_count = Some(metrics.api_request_count.unwrap_or(0) + 1);
            if has_granular || effective_cw > 0 {
                metrics.cache_write_5m_tokens =
                    Some(metrics.cache_write_5m_tokens.unwrap_or(0) + w5m);
                metrics.cache_write_1h_tokens =
                    Some(metrics.cache_write_1h_tokens.unwrap_or(0) + w1h);
            }
        }
        metrics.stream_usage.count(
            if is_sidechain {
                StreamSpeaker::Teammate
            } else {
                StreamSpeaker::Leader
            },
            msg_id.as_deref(),
            TokenCells {
                input_tokens: inp,
                output_tokens: out,
                cache_read_tokens: cr,
                cache_write_tokens: effective_cw,
                cache_write_1h_tokens: w1h,
                reasoning_tokens: reas,
            },
        );
        if saw_result {
            (0, 0, 0, 0, 0)
        } else if let Some(id) = msg_id {
            let prev = metrics
                .assistant_message_usage
                .get(&id)
                .copied()
                .unwrap_or([0; 5]);
            let next = [
                prev[0].max(inp),
                prev[1].max(out),
                prev[2].max(cr),
                prev[3].max(effective_cw),
                prev[4].max(reas),
            ];
            metrics.assistant_message_usage.insert(id, next);
            (
                next[0] - prev[0],
                next[1] - prev[1],
                next[2] - prev[2],
                next[3] - prev[3],
                next[4] - prev[4],
            )
        } else {
            (inp, out, cr, effective_cw, reas)
        }
    };
    if saw_result {
        snapshot.report = UsageReport::SoFar;
    } else {
        snapshot.input_tokens = snapshot.input_tokens.saturating_add(delta_inp);
        snapshot.output_tokens = snapshot.output_tokens.saturating_add(delta_out);
        snapshot.cache_read_tokens = snapshot.cache_read_tokens.saturating_add(delta_cr);
        snapshot.cache_write_tokens = snapshot.cache_write_tokens.saturating_add(delta_cw);
        snapshot.reasoning_tokens = snapshot.reasoning_tokens.saturating_add(delta_reas);
        snapshot.usage_observed = true;
    }
}

fn apply_claude_assistant_usage(val: &Value, snapshot: &mut CliUsageSnapshot, saw_result: bool) {
    if val.get("type").and_then(Value::as_str) != Some("assistant") {
        return;
    }
    let Some(message) = val.get("message").and_then(Value::as_object) else {
        return;
    };
    let model = non_empty_trimmed(message.get("model"));
    if snapshot.model.is_none() && model.is_some() {
        snapshot.model = model.clone();
    }
    let Some(usage) = message.get("usage").filter(|u| u.is_object()) else {
        return;
    };
    let msg_id = non_empty_trimmed(message.get("id"));
    apply_claude_message_usage_record(val, msg_id, model, usage, snapshot, saw_result);
}

fn claude_stream_scope_key(val: &Value) -> Option<String> {
    val.get("parent_tool_use_id")
        .or_else(|| val.get("parentToolUseId"))
        .and_then(|v| match v {
            Value::Null => None,
            Value::String(s) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
                Some(other.to_string())
            }
        })
}

fn apply_claude_stream_event_usage(val: &Value, snapshot: &mut CliUsageSnapshot, saw_result: bool) {
    if val.get("type").and_then(Value::as_str) != Some("stream_event") {
        return;
    }
    let Some(event) = val.get("event").and_then(Value::as_object) else {
        return;
    };
    let scope_key = claude_stream_scope_key(val);
    match event.get("type").and_then(Value::as_str) {
        Some("message_start") => {
            let Some(message) = event.get("message").and_then(Value::as_object) else {
                return;
            };
            let msg_id = non_empty_trimmed(message.get("id"));
            let model = non_empty_trimmed(message.get("model"));
            if snapshot.model.is_none() && model.is_some() {
                snapshot.model = model.clone();
            }
            if let Some(id) = msg_id.clone() {
                snapshot
                    .cache_metrics_mut()
                    .active_stream_message_ids
                    .insert(scope_key, id);
            } else if let Some(metrics) = snapshot.cache_metrics.as_deref_mut() {
                metrics.active_stream_message_ids.remove(&scope_key);
            }
            if let Some(usage) = message.get("usage").filter(|u| u.is_object()) {
                apply_claude_message_usage_record(val, msg_id, model, usage, snapshot, saw_result);
            }
        }
        Some("message_delta") => {
            let Some(usage) = event.get("usage").filter(|u| u.is_object()) else {
                return;
            };
            let Some(msg_id) = snapshot
                .cache_metrics
                .as_deref()
                .and_then(|m| m.active_stream_message_ids.get(&scope_key).cloned())
            else {
                return;
            };
            apply_claude_message_usage_record(val, Some(msg_id), None, usage, snapshot, saw_result);
        }
        Some("message_stop") => {
            if let Some(metrics) = snapshot.cache_metrics.as_deref_mut() {
                metrics.active_stream_message_ids.remove(&scope_key);
            }
        }
        _ => {}
    }
}

fn apply_claude_result_object(res: &Value, snapshot: &mut CliUsageSnapshot) {
    let mut parsed = CliUsageSnapshot {
        model: snapshot.model.clone(),
        ..CliUsageSnapshot::default()
    };
    if let Some(m) = non_empty_trimmed(res.get("model")) {
        parsed.model = Some(m);
    }
    if let Some(cost) = json_f64(res, &["total_cost_usd", "cost_usd", "costUsd"])
        && cost >= 0.0
    {
        parsed.reported_cost_usd = Some(cost);
    }
    let mut has_granular_cw = false;
    let mut parsed_w5m = 0;
    let mut parsed_w1h = 0;
    if let Some(usage) = res
        .get("usage")
        .filter(|u| claude_usage_object_has_token_fields(u))
    {
        let inp_opt = json_i64(usage, &["input_tokens", "inputTokens"]);
        let out_opt = json_i64(usage, &["output_tokens", "outputTokens"]);
        let cr_opt = json_i64(
            usage,
            &[
                "cache_read_input_tokens",
                "cacheReadInputTokens",
                "cache_read_tokens",
                "cacheReadTokens",
                "cached_input_tokens",
            ],
        );
        let cw_opt = json_i64(
            usage,
            &[
                "cache_creation_input_tokens",
                "cacheCreationInputTokens",
                "cache_write_tokens",
                "cacheWriteTokens",
            ],
        );
        let reas_opt = json_i64(
            usage,
            &[
                "thinking_tokens",
                "thinkingTokens",
                "reasoning_tokens",
                "reasoningTokens",
            ],
        );
        parsed.usage_observed = true;
        parsed.input_tokens = inp_opt.unwrap_or(0);
        parsed.output_tokens = out_opt.unwrap_or(0);
        parsed.cache_read_tokens = cr_opt.unwrap_or(0);
        parsed.cache_write_tokens = cw_opt.unwrap_or(0);
        parsed.reasoning_tokens = reas_opt.unwrap_or(0);
        let (w5m, w1h, has_granular) =
            extract_claude_cache_creation_split(usage, parsed.cache_write_tokens);
        has_granular_cw = has_granular;
        parsed_w5m = w5m;
        parsed_w1h = w1h;
        if has_granular && parsed.cache_write_tokens == 0 {
            parsed.cache_write_tokens = w5m + w1h;
        }
    }
    if let Some(model_usage) = res
        .get("model_usage_since_last_result")
        .or_else(|| res.get("modelUsage"))
    {
        apply_claude_model_usage(model_usage, &mut parsed);
    }

    if let Some(m) = parsed.model.take() {
        snapshot.model = Some(m);
    }
    if let Some(cost) = parsed.reported_cost_usd {
        snapshot.reported_cost_usd = Some(cost);
    }
    if parsed.usage_observed && (parsed.has_tokens() || !snapshot.has_tokens()) {
        snapshot.input_tokens = parsed.input_tokens;
        snapshot.output_tokens = parsed.output_tokens;
        snapshot.cache_read_tokens = parsed.cache_read_tokens;
        snapshot.cache_write_tokens = parsed.cache_write_tokens;
        snapshot.reasoning_tokens = parsed.reasoning_tokens;
        snapshot.usage_observed = true;
        if has_granular_cw {
            let metrics = snapshot.cache_metrics_mut();
            metrics.cache_write_5m_tokens = Some(parsed_w5m);
            metrics.cache_write_1h_tokens = Some(parsed_w1h);
        } else if snapshot.cache_write_1h_tokens().unwrap_or(0) == 0
            && (res
                .get("usage")
                .is_some_and(claude_usage_object_has_token_fields)
                || (snapshot.cache_write_tokens > 0 && snapshot.cache_write_5m_tokens().is_none()))
        {
            let cw = snapshot.cache_write_tokens.max(0);
            let metrics = snapshot.cache_metrics_mut();
            metrics.cache_write_5m_tokens = Some(cw);
            metrics.cache_write_1h_tokens = Some(0);
        }
    }
}

fn count_claude_usage_since_last_result(res: &Value, snapshot: &mut CliUsageSnapshot) {
    let counted = snapshot
        .cache_metrics
        .as_deref()
        .and_then(|metrics| metrics.counted_result_usage);
    let since_last_result = res
        .get("model_usage_since_last_result")
        .and_then(Value::as_object);
    if counted.is_none() && since_last_result.is_none() {
        return;
    }
    let mut total = counted.unwrap_or_default();
    for entry in since_last_result.into_iter().flat_map(Map::values) {
        let count = |key: &str| json_i64(entry, &[key]).unwrap_or(0).max(0);
        total.input_tokens += count("inputTokens");
        total.output_tokens += count("outputTokens");
        total.cache_read_tokens += count("cacheReadInputTokens");
        total.cache_write_tokens += count("cacheCreationInputTokens");
        total.cache_write_1h_tokens += count("cacheCreationEphemeral1hInputTokens");
    }
    snapshot.cache_metrics_mut().counted_result_usage = Some(total);
    if total == TokenCells::default() {
        return;
    }
    snapshot.input_tokens = total.input_tokens;
    snapshot.output_tokens = total.output_tokens;
    snapshot.cache_read_tokens = total.cache_read_tokens;
    snapshot.cache_write_tokens = total.cache_write_tokens;
    snapshot.reasoning_tokens = 0;
    snapshot.usage_observed = true;
    let metrics = snapshot.cache_metrics_mut();
    metrics.cache_write_1h_tokens = Some(total.cache_write_1h_tokens);
    metrics.cache_write_5m_tokens =
        Some((total.cache_write_tokens - total.cache_write_1h_tokens).max(0));
}

fn session_cost_total_from_init(init: &Value) -> Option<SessionCostTotal> {
    let version = non_empty_trimmed(init.get("claude_code_version"))?;
    let session_id = non_empty_trimmed(init.get("session_id"))?;
    compare_cli_versions(&version, FIRST_VERSION_REPORTING_SESSION_COST_TOTAL)?
        .is_ge()
        .then_some(SessionCostTotal {
            session_id,
            span: SessionCostSpan::SingleTurn,
        })
}

pub fn ingest_claude_value(val: &Value, snapshot: &mut CliUsageSnapshot, saw_result: &mut bool) {
    if val.get("type").and_then(Value::as_str) == Some("system") && snapshot.model.is_none() {
        snapshot.model = non_empty_trimmed(val.get("model"));
    }
    let ev_type = val.get("type").and_then(Value::as_str);
    let ev_subtype = val.get("subtype").and_then(Value::as_str);
    if ev_type == Some("system") && ev_subtype == Some("init") {
        snapshot.session_cost_total = session_cost_total_from_init(val);
    }
    if ev_type == Some("compact_boundary")
        || (ev_type == Some("system") && ev_subtype == Some("compact_boundary"))
    {
        snapshot.cache_metrics_mut().compact_boundary_seen = true;
    }
    apply_claude_assistant_usage(val, snapshot, *saw_result);
    apply_claude_stream_event_usage(val, snapshot, *saw_result);
    let is_result = ev_type == Some("result");
    let has_usage_fields = val
        .get("usage")
        .is_some_and(claude_usage_object_has_token_fields)
        || val
            .get("modelUsage")
            .is_some_and(claude_model_usage_has_token_fields)
        || val.get("total_cost_usd").is_some()
        || val.get("cost_usd").is_some()
        || val.get("costUsd").is_some();
    if is_result {
        *saw_result = true;
        apply_claude_result_object(val, snapshot);
        count_claude_usage_since_last_result(val, snapshot);
        if let Some(metrics) = snapshot.cache_metrics.as_deref_mut() {
            metrics.stream_usage.close_result();
        }
        snapshot.report = UsageReport::Final;
    } else if !*saw_result && ev_type != Some("system") && has_usage_fields {
        apply_claude_result_object(val, snapshot);
    }
}

/// Parses Claude `control_response` initialize payload into picker model JSON objects.
pub fn parse_claude_control_models(payload: &Value) -> Result<Vec<Value>, String> {
    let batch = parse_claude_control_models_with_omissions(payload)?;
    if batch.models.is_empty() {
        return Err("Claude initialize returned zero usable models".to_string());
    }
    Ok(batch.models)
}

pub fn parse_claude_control_models_with_omissions(
    payload: &Value,
) -> Result<DiscoveryBatch, String> {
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
    let mut seen = HashSet::new();
    let mut omitted = OmittedModelCollector::default();
    if models_arr.len() > MAX_DISCOVERY_ITEMS {
        omitted.record_many(
            OmittedModelReason::PolicyBlocked,
            models_arr.len() - MAX_DISCOVERY_ITEMS,
        );
    }
    for (idx, raw) in models_arr.iter().take(MAX_DISCOVERY_ITEMS).enumerate() {
        if !raw.is_object() {
            omitted.record(OmittedModelReason::InvalidEntry, None);
            continue;
        }
        let Some(id) = validate_discovered_model_id(
            raw.get("value").and_then(Value::as_str),
            &mut seen,
            &mut omitted,
        ) else {
            continue;
        };
        let label = non_empty_str(raw.get("displayName")).unwrap_or(&id);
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
        let service_tiers = if raw.get("supportsFastMode").and_then(Value::as_bool) == Some(true) {
            vec![serde_json::json!({
                "id": "fast",
                "label": "Fast",
                "description": "Faster responses, increased usage"
            })]
        } else {
            Vec::new()
        };

        let mut obj = Map::new();
        obj.insert("id".to_string(), Value::String(id.clone()));
        if let Some(resolved) = non_empty_str(raw.get("resolvedModel"))
            && af_protocol::policy::is_valid_model_id(resolved)
            && resolved != id
        {
            obj.insert(
                "resolvedId".to_string(),
                Value::String(resolved.to_string()),
            );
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
        obj.insert("serviceTiers".to_string(), Value::Array(service_tiers));
        obj.insert("isDefault".to_string(), Value::Bool(is_default));
        out.push(Value::Object(obj));
    }

    Ok(DiscoveryBatch {
        models: out,
        omitted,
    })
}

async fn discover_claude_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    if child_env.subscription_only {
        let mut status = Command::new(bin_path);
        status
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        apply_child_discovery_env(&mut status, child_env);
        let stdout_text =
            run_discovery_cli_with_auth_check(&mut status, DISCOVERY_TIMEOUT, |text| {
                super::claude_auth::parse_claude_auth_status(text)
                    .is_some_and(|status| !status.logged_in)
            })
            .await?;
        let parsed = super::claude_auth::parse_claude_auth_status(&stdout_text);
        let valid_subscription = parsed.as_ref().is_some_and(|status| {
            status.logged_in
                && super::claude_auth::check_claude_status_billing_boundary(status).is_ok()
                && matches!(
                    status.subscription_type.as_deref(),
                    Some("pro" | "max" | "team" | "enterprise")
                )
        });
        if !valid_subscription {
            return Err(DiscoveryFailure::AuthRequired);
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
    ]);
    apply_child_discovery_env(&mut cmd, child_env);

    run_discovery_rpc(&mut cmd, DISCOVERY_TIMEOUT, async |mut stdin, lines| {
        let init_req =
            r#"{"type":"control_request","request_id":"req_1","request":{"subtype":"initialize"}}"#;
        stdin
            .write_all(format!("{init_req}\n").as_bytes())
            .await
            .map_err(|_| "Failed writing claude initialize request".to_string())?;
        stdin
            .flush()
            .await
            .map_err(|_| "Failed flushing claude initialize request".to_string())?;

        let response = read_discovery_json_line_matching(lines, |val| {
            val.get("type").and_then(Value::as_str) == Some("control_response")
        })
        .await?;
        parse_claude_control_models_with_omissions(&response)
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use serde_json::json;

    use crate::cli_turn_types::CliUsageSnapshot;
    use crate::providers::{ProcessSpec, StartupTimeout, StreamDialect, TurnTransport};

    use super::{
        CLAUDE_AUTO_MODE_REJECTION_TTL, ClaudeAutoModeRejectionCache,
        apply_cached_claude_auto_fallback, claude_cli_version_key,
        claude_rejected_auto_permission_mode, clear_claude_auto_mode_rejection,
        ingest_claude_value, maybe_fallback_after_claude_auto_rejection, record_claude_cli_version,
    };

    fn sample_claude_auto_transport() -> TurnTransport {
        TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input: Some("hello".to_string()),
                args: vec![
                    "-p".to_string(),
                    "--permission-mode".to_string(),
                    "auto".to_string(),
                ],
                env: BTreeMap::new(),
                env_remove: Vec::new(),
                login_guard: Default::default(),
                settings_at: None,
                write_boundary: Default::default(),
            },
            dialect: StreamDialect::ClaudeStreamJson,
            startup_timeout: StartupTimeout::Standard,
            interactive_control: None,
        }
    }

    #[test]
    fn auto_permission_mode_matcher_accepts_explicit_cli_and_plan_rejections() {
        let valid_rejections = [
            "error: option '--permission-mode <mode>' argument 'auto' is invalid choice. Allowed choices are acceptEdits, bypassPermissions, dontAsk, plan.",
            "error: unknown option '--permission-mode'",
            "Error: --permission-mode auto is not supported in this CLI version.",
            "Error: --permission-mode=auto is not available for your account.",
            "Error: Invalid permission mode 'auto'. Allowed choices are acceptEdits, plan.",
            "Error: Permission mode \"auto\" is not supported on this plan.",
            "Error: Auto mode is not available on your current plan.",
            "Error: Auto mode is disabled by your organization administrator.",
            "Error: Auto mode is not enabled for this organization.",
            "Error: Auto mode is not supported for this model.",
            "Error: Auto mode requires a Max or Enterprise plan.",
            "Error: Cannot use auto mode with Haiku.",
            "Error: Cannot use auto permission mode on this model.",
            r#"{"type":"result","is_error":true,"result":"Auto mode is not available for your plan"}"#,
        ];
        for sample in valid_rejections {
            assert!(
                claude_rejected_auto_permission_mode("", sample),
                "expected explicit rejection match for stderr: {sample}"
            );
        }
        assert!(claude_rejected_auto_permission_mode(
            r#"{"type":"result","is_error":true,"result":"Auto mode is disabled by your org"}"#,
            ""
        ));
    }

    #[test]
    fn auto_permission_mode_matcher_rejects_oauth_network_and_generic_auto_errors() {
        let non_matches = [
            (
                "",
                "Error: OAuth session expired. Please run claude login to re-authenticate.",
            ),
            (
                "",
                "Error: OAuth token expired while running in auto mode; requires login.",
            ),
            (
                "",
                "Error: auto-refresh OAuth credentials failed: session expired, service unavailable",
            ),
            ("", "Error: Auto mode requires you to log in first."),
            (
                "",
                "Error: Auto mode is unavailable due to authentication failure.",
            ),
            (
                "",
                "Error: 503 Service Unavailable while initializing auto mode",
            ),
            (
                "",
                "Error: ECONNREFUSED connecting to api.anthropic.com in auto mode",
            ),
            (
                "",
                "Error: API temporarily unavailable while starting auto mode",
            ),
            (
                "",
                "Error: Auto mode timed out waiting for network connection",
            ),
            (
                "",
                "Error: Rate limit exceeded (429 Too Many Requests); auto mode request could not be completed",
            ),
            ("", "Error: auto-compact is not available in this session"),
            ("", "Error: auto-update is disabled by environment variable"),
            (
                "",
                "error: option '--model <model>' argument 'auto' is invalid choice. Allowed choices are sonnet, opus.",
            ),
            ("", "error: unknown option '--auto-approve'"),
            (
                "Discussing --permission-mode auto in user prompt",
                "API service unavailable",
            ),
            (
                "auto mode documentation",
                "requires re-login after token expired",
            ),
        ];
        for (stdout, stderr) in non_matches {
            assert!(
                !claude_rejected_auto_permission_mode(stdout, stderr),
                "must NOT false-match stdout={stdout:?} stderr={stderr:?}"
            );
        }
    }

    #[test]
    fn auto_permission_mode_matcher_handles_multiline_oauth_and_explicit_api_key_rejections() {
        assert!(
            claude_rejected_auto_permission_mode(
                "",
                "Error: Auto mode is not available with API key authentication."
            ),
            "explicit API key rejection must not false-negative"
        );
        assert!(
            claude_rejected_auto_permission_mode(
                "",
                "Error: Auto mode is not available with API key authentication.\nPlease switch to a subscription plan."
            ),
            "multiline explicit API key rejection with benign hint must match"
        );
        assert!(
            !claude_rejected_auto_permission_mode(
                "",
                "Error: Auto mode is not available.\nOAuth token expired. Please run claude login."
            ),
            "multiline auto-mode line followed by OAuth token expired must not false-positive"
        );
        assert!(
            !claude_rejected_auto_permission_mode(
                "Auto mode is not available",
                "OAuth token expired"
            ),
            "cross-stream auto-mode stdout with OAuth failure stderr must not false-positive"
        );
        assert!(
            !claude_rejected_auto_permission_mode(
                "",
                "Error: Auto mode is not available.\nInvalid API key provided."
            ),
            "multiline auto-mode line followed by invalid API key must not false-positive"
        );
        assert!(
            !claude_rejected_auto_permission_mode(
                "",
                "Error: Auto mode is unavailable due to authentication failure."
            ),
            "authentication failure must not false-positive"
        );
    }

    #[test]
    fn auto_mode_rejection_cache_scopes_by_account_cli_version_and_model_and_expires_after_ttl() {
        let mut cache = ClaudeAutoModeRejectionCache::new(CLAUDE_AUTO_MODE_REJECTION_TTL);
        let t0 = Instant::now();

        assert!(!cache.is_rejected_at(Some("acc-pro"), "2.1.100", Some("claude-haiku-4-5"), t0));
        cache.record_rejection_at(Some("acc-pro"), "2.1.100", Some("claude-haiku-4-5"), t0);

        assert!(cache.is_rejected_at(
            Some("acc-pro"),
            "2.1.100",
            Some("Claude-Haiku-4-5"),
            t0 + Duration::from_secs(599)
        ));
        assert!(!cache.is_rejected_at(
            Some("acc-pro"),
            "2.1.100",
            Some("claude-opus-5-5"),
            t0 + Duration::from_secs(10)
        ));
        assert!(!cache.is_rejected_at(
            Some("acc-pro"),
            "2.1.100",
            Some("claude-sonnet-5-5"),
            t0 + Duration::from_secs(10)
        ));
        assert!(!cache.is_rejected_at(
            Some("acc-pro"),
            "2.1.100",
            None,
            t0 + Duration::from_secs(10)
        ));
        assert!(!cache.is_rejected_at(
            Some("acc-max"),
            "2.1.100",
            Some("claude-haiku-4-5"),
            t0 + Duration::from_secs(10)
        ));
        assert!(!cache.is_rejected_at(
            Some("acc-pro"),
            "2.1.101",
            Some("claude-haiku-4-5"),
            t0 + Duration::from_secs(10)
        ));

        assert!(!cache.is_rejected_at(
            Some("acc-pro"),
            "2.1.100",
            Some("claude-haiku-4-5"),
            t0 + CLAUDE_AUTO_MODE_REJECTION_TTL
        ));

        cache.record_rejection_at(None, "2.1.100", None, t0);
        assert!(cache.is_rejected_at(None, "2.1.100", None, t0 + Duration::from_secs(1)));
        assert!(cache.is_rejected_at(None, "2.1.100", Some("  "), t0 + Duration::from_secs(1)));
        cache.clear_rejection(None, "2.1.100", None);
        assert!(!cache.is_rejected_at(None, "2.1.100", None, t0 + Duration::from_secs(1)));
    }

    #[test]
    fn cli_version_key_invalidates_on_binary_upgrade_or_probed_version_change() {
        let dir = std::env::temp_dir().join(format!("af-claude-ver-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let bin = dir.join("claude");
        std::fs::write(&bin, "#!/bin/sh\necho 2.1.100\n").expect("write v1");

        let key_v1 = claude_cli_version_key(&bin);
        record_claude_cli_version(&bin, "2.1.100");
        let key_v1_probed = claude_cli_version_key(&bin);
        assert_ne!(key_v1, key_v1_probed);
        assert!(key_v1_probed.starts_with("2.1.100|"));

        record_claude_cli_version(&bin, "2.1.101");
        let key_v1_reprobed = claude_cli_version_key(&bin);
        assert_ne!(key_v1_probed, key_v1_reprobed);
        assert!(key_v1_reprobed.starts_with("2.1.101|"));

        std::fs::write(&bin, "#!/bin/sh\necho 2.2.0-upgraded-binary\n").expect("write v2");
        let key_v2 = claude_cli_version_key(&bin);
        assert_ne!(key_v1_reprobed, key_v2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_boundary_ignores_auth_errors_caches_explicit_rejection_and_honors_class_b_off() {
        let acct = format!("acc-fallback-{}", uuid::Uuid::new_v4());
        let ver = "2.1.99|test-bin";
        let haiku = Some("claude-haiku-4-5");
        let opus = Some("claude-opus-5-5");
        let transport = sample_claude_auto_transport();

        assert!(super::auto_mode_fallback::test_class_b_off_from(Some("1")));
        assert!(super::auto_mode_fallback::test_class_b_off_from(Some(
            " 1 "
        )));
        for other in [None, Some("0"), Some(""), Some("true")] {
            assert!(!super::auto_mode_fallback::test_class_b_off_from(other));
        }

        assert!(
            maybe_fallback_after_claude_auto_rejection(
                &transport,
                Some(&acct),
                ver,
                haiku,
                "auth_required",
                "Auto mode is not available on your current plan.",
            )
            .is_none()
        );
        let (_, hit_after_auth) =
            apply_cached_claude_auto_fallback(transport.clone(), Some(&acct), ver, haiku);
        assert!(!hit_after_auth);

        assert!(
            super::auto_mode_fallback::maybe_fallback_after_claude_auto_rejection_with_class_b_off(
                &transport,
                Some(&acct),
                ver,
                haiku,
                "cli_exit_nonzero",
                "error: option '--permission-mode <mode>' argument 'auto' is invalid choice.",
                true,
            )
            .is_none(),
            "AFDESK_B_OFF=1 must disable fallback retry and cache writes"
        );
        let (_, hit_after_off) =
            apply_cached_claude_auto_fallback(transport.clone(), Some(&acct), ver, haiku);
        assert!(!hit_after_off);

        let fallback = maybe_fallback_after_claude_auto_rejection(
            &transport,
            Some(&acct),
            ver,
            haiku,
            "cli_exit_nonzero",
            "Error: Cannot use auto mode with Haiku.",
        )
        .expect("explicit rejection must return acceptEdits fallback");
        match fallback {
            TurnTransport::OneShotCli { spawn, .. } => {
                assert!(
                    spawn
                        .args
                        .windows(2)
                        .any(|w| w == ["--permission-mode", "acceptEdits"])
                );
            }
            TurnTransport::AcpSession { .. } => panic!("expected one-shot cli transport"),
        }

        let (opus_transport, opus_hit) =
            apply_cached_claude_auto_fallback(transport.clone(), Some(&acct), ver, opus);
        assert!(!opus_hit, "Haiku rejection must not downgrade Opus");
        match opus_transport {
            TurnTransport::OneShotCli { spawn, .. } => {
                assert!(
                    spawn
                        .args
                        .windows(2)
                        .any(|w| w == ["--permission-mode", "auto"])
                );
            }
            TurnTransport::AcpSession { .. } => panic!("expected one-shot cli transport"),
        }

        let (off_transport, off_hit) =
            super::auto_mode_fallback::apply_cached_claude_auto_fallback_with_class_b_off(
                transport.clone(),
                Some(&acct),
                ver,
                haiku,
                true,
            );
        assert!(!off_hit, "AFDESK_B_OFF=1 must bypass cached auto fallback");
        match off_transport {
            TurnTransport::OneShotCli { spawn, .. } => {
                assert!(
                    spawn
                        .args
                        .windows(2)
                        .any(|w| w == ["--permission-mode", "auto"])
                );
            }
            TurnTransport::AcpSession { .. } => panic!("expected one-shot cli transport"),
        }

        let (cached_transport, cache_hit) =
            apply_cached_claude_auto_fallback(transport, Some(&acct), ver, haiku);
        assert!(cache_hit);
        match cached_transport {
            TurnTransport::OneShotCli { spawn, .. } => {
                assert!(
                    spawn
                        .args
                        .windows(2)
                        .any(|w| w == ["--permission-mode", "acceptEdits"])
                );
            }
            TurnTransport::AcpSession { .. } => panic!("expected one-shot cli transport"),
        }

        clear_claude_auto_mode_rejection(Some(&acct), ver, haiku);
    }

    #[test]
    fn assistant_usage_tracks_peak_and_last_context_across_deduped_steps_excluding_sidechains() {
        let mut snap = CliUsageSnapshot::default();
        let events = [
            json!({
                "type": "assistant",
                "parent_tool_use_id": null,
                "message": {
                    "id": "msg_main_1",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 2_000,
                        "output_tokens": 300,
                        "cache_read_input_tokens": 40_000,
                        "cache_creation_input_tokens": 3_000
                    }
                }
            }),
            json!({
                "type": "assistant",
                "parent_tool_use_id": null,
                "message": {
                    "id": "msg_main_1",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 2_000,
                        "output_tokens": 300,
                        "cache_read_input_tokens": 40_000,
                        "cache_creation_input_tokens": 3_000
                    }
                }
            }),
            json!({
                "type": "assistant",
                "parent_tool_use_id": "toolu_sub_1",
                "message": {
                    "id": "msg_sidechain_huge",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 1_000,
                        "output_tokens": 100,
                        "cache_read_input_tokens": 90_000,
                        "cache_creation_input_tokens": 8_000
                    }
                }
            }),
            json!({
                "type": "assistant",
                "parent_tool_use_id": null,
                "message": {
                    "id": "msg_main_2",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 1_000,
                        "output_tokens": 250,
                        "cache_read_input_tokens": 15_000,
                        "cache_creation_input_tokens": 2_000
                    }
                }
            }),
            json!({
                "type": "result",
                "result": "done",
                "usage": {
                    "input_tokens": 4_000,
                    "output_tokens": 650,
                    "cache_read_input_tokens": 145_000,
                    "cache_creation_input_tokens": 13_000
                }
            }),
        ];
        let mut saw_result = false;
        for ev in &events {
            ingest_claude_value(ev, &mut snap, &mut saw_result);
        }
        assert!(saw_result);
        assert_eq!(snap.api_request_count(), Some(3));
        assert_eq!(snap.last_context_tokens(), Some(18_000));
        assert_eq!(snap.peak_context_tokens(), Some(45_000));
    }

    #[test]
    fn claude_launch_includes_partial_messages_for_deep_drill_and_session_turns() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, BotTurnContext, BotWriteMode, EffectiveInstructions, IsolationScope,
            ResolvedPermission, SupportedProvider, TurnInstructions, TurnLauncher, TurnRequest,
        };

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();

        let deep_drill_pass1 = super::ClaudeAdapter.launch(&TurnRequest {
            prompt: "deep drill topic",
            resume_token: None,
            model: Some("claude-opus-5-5"),
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: crate::providers::resolve_bot_turn_permission(
                crate::providers::BotTurnPermissionInput {
                    profile: ToolProfile::NoTools,
                    write_mode: BotWriteMode::ReadOnly,
                    context: BotTurnContext::DeepDrillPass1,
                    cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
                },
            )
            .permission,
            isolation: IsolationScope::Bot,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        let pass1_args = &deep_drill_pass1.spawn_spec().args;
        assert!(
            pass1_args
                .windows(2)
                .any(|w| w == ["--output-format", "stream-json"]),
            "expected stream-json output format: {pass1_args:?}"
        );
        assert!(
            pass1_args.iter().any(|a| a == "--verbose"),
            "expected --verbose: {pass1_args:?}"
        );
        assert!(
            pass1_args.iter().any(|a| a == "--include-partial-messages"),
            "expected --include-partial-messages on Deep Drill Pass 1 to stream progress during long thinking: {pass1_args:?}"
        );

        let session_turn = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "analyze codebase",
            resume_token: None,
            model: Some("claude-opus-5-5"),
            effort: Some("high"),
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        let session_args = &session_turn.spawn_spec().args;
        assert!(
            session_args
                .iter()
                .any(|a| a == "--include-partial-messages"),
            "expected --include-partial-messages on Claude session turns: {session_args:?}"
        );
    }

    #[test]
    fn claude_prompt_is_delivered_once_by_stdin() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
            SupportedProvider, TurnInstructions, TurnRequest,
        };

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();
        let prompt = "deliver-once-marker";
        let handoff = "[Previous Conversation Handoff]\nUser: prior";

        for (policy, isolation, unattended, by_stdin) in [
            (
                TurnPermissionPolicy::Supervised,
                IsolationScope::Session,
                false,
                true,
            ),
            (
                TurnPermissionPolicy::Supervised,
                IsolationScope::Session,
                true,
                false,
            ),
            (
                TurnPermissionPolicy::Supervised,
                IsolationScope::AfWorker,
                false,
                false,
            ),
            (
                TurnPermissionPolicy::WorkspaceAutoEdit,
                IsolationScope::Session,
                false,
                true,
            ),
            (
                TurnPermissionPolicy::WorkspaceAutoEdit,
                IsolationScope::Session,
                true,
                false,
            ),
            (
                TurnPermissionPolicy::WorkspaceAutoEdit,
                IsolationScope::AfWorker,
                false,
                false,
            ),
            (
                TurnPermissionPolicy::FullBypass,
                IsolationScope::Session,
                false,
                false,
            ),
            (
                TurnPermissionPolicy::ReadOnly,
                IsolationScope::Session,
                false,
                false,
            ),
        ] {
            for (resume_token, handoff_context) in
                [(None, None), (None, Some(handoff)), (Some("tok-1"), None)]
            {
                let label = format!(
                    "{policy:?} {isolation:?} unattended={unattended} resume={resume_token:?} handoff={handoff_context:?}"
                );
                let transport = SupportedProvider::Claude.launch(&TurnRequest {
                    prompt,
                    resume_token,
                    model: None,
                    effort: None,
                    service_tier: None,
                    instructions: &instructions,
                    handoff_context,
                    permission: ResolvedPermission::from_parts(
                        ToolProfile::WriteWorker,
                        policy,
                        unattended,
                    ),
                    isolation,
                    account_env: &account_env,
                    routing: None,
                    readonly_mcp: None,
                    session_work_items_mcp: None,
                    lsp_bridge_mcp: None,
                    inline_report_mcp: None,
                    fallback_todo_mcp: None,
                    secret_request_mcp: None,
                    skill_mcp: None,
                    external_mcp: None,
                    attachments: &[],
                    extra_readable_dirs: &[],
                    cwd: None,
                });
                let TurnTransport::OneShotCli {
                    spawn,
                    interactive_control,
                    ..
                } = transport
                else {
                    panic!("{label}: expected one-shot cli transport");
                };
                let args = &spawn.args;
                let framed = super::frame_prompt(prompt, None, handoff_context);
                let argv_deliveries = args.iter().filter(|arg| arg.contains(prompt)).count();
                assert_eq!(args[0], "-p", "{label}: {args:?}");

                if by_stdin {
                    assert_eq!(argv_deliveries, 0, "{label}: {args:?}");
                    assert_eq!(args[1], "--output-format", "{label}: {args:?}");
                    for pair in [
                        ["--input-format", "stream-json"],
                        ["--permission-prompt-tool", "stdio"],
                    ] {
                        assert!(args.windows(2).any(|w| w == pair), "{label}: {args:?}");
                    }
                    let control = interactive_control.expect("supervised stdin control");
                    let frame: serde_json::Value =
                        serde_json::from_str(&control.initial_user_message).expect("user frame");
                    assert_eq!(
                        frame,
                        json!({
                            "type": "user",
                            "message": { "role": "user", "content": framed }
                        }),
                        "{label}"
                    );
                } else {
                    assert_eq!(argv_deliveries, 0, "{label}: {args:?}");
                    assert_eq!(spawn.input.as_ref(), Some(&framed), "{label}: {args:?}");
                    assert_eq!(args[1], "--output-format", "{label}: {args:?}");
                    assert!(interactive_control.is_none(), "{label}");
                    assert!(
                        !args
                            .iter()
                            .any(|a| a == "--input-format" || a == "--permission-prompt-tool"),
                        "{label}: {args:?}"
                    );
                }
            }
        }
    }

    fn claude_args_for_cwd_turn(
        policy: crate::cli_turn_types::TurnPermissionPolicy,
        profile: crate::cli_turn_types::ToolProfile,
        cwd: &std::path::Path,
        isolation: crate::providers::IsolationScope,
    ) -> Vec<String> {
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, ResolvedPermission, SupportedProvider,
            TurnInstructions, TurnRequest,
        };
        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();
        SupportedProvider::Claude
            .launch(&TurnRequest {
                prompt: "edit repo",
                resume_token: None,
                model: Some("claude-opus-5-5"),
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: ResolvedPermission::from_parts(profile, policy, false),
                isolation,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(cwd),
            })
            .spawn_spec()
            .args
            .clone()
    }

    #[test]
    fn only_a_known_cli_memory_can_be_turned_off_and_existing_rules_stay() {
        use crate::providers::{CliMemory, ProcessSpec, SupportedProvider, TurnTransport};
        let transport = |args: &[&str]| TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input: None,
                args: args.iter().map(ToString::to_string).collect(),
                env: std::collections::BTreeMap::from([(
                    "CLAUDE_CONFIG_DIR".to_string(),
                    "/nonexistent/profile".to_string(),
                )]),
                env_remove: vec!["CLAUDE_CODE_DISABLE_AUTO_MEMORY".to_string()],
                login_guard: Default::default(),
                settings_at: None,
                write_boundary: Default::default(),
            },
            dialect: super::StreamDialect::ClaudeStreamJson,
            startup_timeout: super::StartupTimeout::Standard,
            interactive_control: None,
        };
        let rules = "Read(//nonexistent/profile/projects/**),\
                     Edit(//nonexistent/profile/projects/**),\
                     Write(//nonexistent/profile/projects/**)";
        let memory = SupportedProvider::Claude
            .descriptor()
            .capabilities
            .cli_memory;
        for (before, after) in [
            (
                vec!["-p"],
                vec!["-p".to_string(), "--disallowedTools".into(), rules.into()],
            ),
            (
                vec!["--disallowedTools", "Edit(//work/.git)", "--no-chrome"],
                vec![
                    "--disallowedTools".to_string(),
                    format!("Edit(//work/.git),{rules}"),
                    "--no-chrome".into(),
                ],
            ),
            (
                vec!["--append-system-prompt", "--disallowedTools", "--no-chrome"],
                vec![
                    "--append-system-prompt".to_string(),
                    "--disallowedTools".into(),
                    "--no-chrome".into(),
                    "--disallowedTools".into(),
                    rules.into(),
                ],
            ),
        ] {
            let mut changed = transport(&before);
            memory.turn_off(&mut changed).expect("memory off");
            let TurnTransport::OneShotCli { spawn, .. } = &changed else {
                panic!("one-shot transport");
            };
            assert_eq!(spawn.args, after);
            assert_eq!(spawn.env["CLAUDE_CODE_DISABLE_AUTO_MEMORY"], "1");
            assert!(spawn.env_remove.is_empty());

            let mut same = transport(&before);
            CliMemory::NeverSaves
                .turn_off(&mut same)
                .expect("nothing to turn off");
            assert_eq!(same, transport(&before));
            let refused = CliMemory::Unknown.turn_off(&mut same).unwrap_err();
            assert_eq!(refused.code(), "capability_unavailable");
        }
    }

    #[test]
    fn an_option_value_that_reads_like_an_option_is_skipped() {
        let mut args = Vec::new();
        for flag in ["--append-system-prompt", "--resume", "--model", "--effort"] {
            args.extend([flag.to_string(), "--tools".to_string()]);
        }
        assert_eq!(super::claude_option_value_at(&args, "--tools"), None);
        args.extend(["--tools".to_string(), "Read".to_string()]);
        assert_eq!(super::claude_option_value_at(&args, "--tools"), Some(9));
    }

    #[test]
    fn claude_bot_workspace_write_denies_nested_git_and_agent_flow_writes() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        let root =
            std::env::temp_dir().join(format!("af-claude-deny-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&root).expect("cwd");
        let canon = std::fs::canonicalize(&root).expect("canon");

        for isolation in [
            crate::providers::IsolationScope::Session,
            crate::providers::IsolationScope::Bot,
        ] {
            let write_args = claude_args_for_cwd_turn(
                TurnPermissionPolicy::BotWorkspaceWrite,
                ToolProfile::WriteWorker,
                &root,
                isolation,
            );
            let idx = write_args
                .iter()
                .position(|a| a == "--disallowedTools")
                .unwrap_or_else(|| panic!("{isolation:?} write turn must emit --disallowedTools"));
            let denied = write_args[idx + 1].clone();
            assert!(
                write_args
                    .get(idx + 2)
                    .is_none_or(|next| next.starts_with('-')),
                "{isolation:?}: variadic --disallowedTools must be followed by a flag: {write_args:?}"
            );
            for tool in ["Edit", "Write"] {
                for name in [
                    ".git",
                    ".agent-flow",
                    ".[gG][iI][tT]",
                    ".[aA][gG][eE][nN][tT]-[fF][lL][oO][wW]",
                ] {
                    for suffix in ["", "/**"] {
                        let expected = format!("{tool}(/{}/**/{name}{suffix})", canon.display());
                        assert!(
                            denied.split(',').any(|r| r == expected),
                            "{isolation:?}: missing {expected} in {denied}"
                        );
                    }
                }
            }

            let ro_args = claude_args_for_cwd_turn(
                TurnPermissionPolicy::ReadOnly,
                ToolProfile::ReadOnlyExplorer,
                &root,
                isolation,
            );
            assert!(
                !ro_args.iter().any(|a| a == "--disallowedTools"),
                "{isolation:?}: read-only turn must not emit deny rules: {ro_args:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn claude_readonly_session_emits_dont_ask_and_scoped_read_grep_glob_for_cwd_and_extra_dirs() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
            SupportedProvider, TurnInstructions, TurnRequest,
        };

        let root = std::env::temp_dir().join(format!(
            "af-claude-ro-scope-{}",
            af_desk_db::write::new_uuid()
        ));
        let leader_dir = root.join("leader");
        let project_dir = root.join("project");
        std::fs::create_dir_all(&leader_dir).expect("leader dir");
        std::fs::create_dir_all(&project_dir).expect("project dir");
        let canon_leader = std::fs::canonicalize(&leader_dir).expect("canon leader");
        let canon_project = std::fs::canonicalize(&project_dir).expect("canon project");

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();
        let transport = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "review repo",
            resume_token: None,
            model: Some("claude-opus-5-5"),
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: std::slice::from_ref(&project_dir),
            cwd: Some(leader_dir.as_path()),
        });
        let args = &transport.spawn_spec().args;
        assert!(
            args.windows(2)
                .any(|w| w == ["--tools", "Read,Grep,Glob,WebSearch,WebFetch"]),
            "expected Read,Grep,Glob,WebSearch,WebFetch tools: {args:?}"
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--permission-mode", "dontAsk"]),
            "expected --permission-mode dontAsk: {args:?}"
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == project_dir.display().to_string()),
            "expected --add-dir project_dir: {args:?}"
        );
        let allowed = args
            .windows(2)
            .find(|w| w[0] == "--allowedTools")
            .map(|w| w[1].as_str())
            .expect("expected --allowedTools");
        for dir in [&canon_leader, &canon_project] {
            for tool in ["Read", "Grep", "Glob"] {
                let expected = format!("{tool}(/{}/**)", dir.display());
                assert!(
                    allowed.split(',').any(|r| r == expected),
                    "missing {expected} in {allowed}"
                );
            }
        }
        for required in ["WebSearch", "WebFetch"] {
            assert!(
                allowed.split(',').any(|r| r == required),
                "missing {required} in {allowed}"
            );
        }
        for forbidden in ["Edit", "Write", "Bash"] {
            assert!(
                !allowed.contains(forbidden),
                "ReadOnlyExplorer Session must never allow {forbidden}: {allowed}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn claude_supervised_extra_readable_dirs_unlocks_read_glob_only_never_edit_or_write() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
            SupportedProvider, TurnInstructions, TurnRequest,
        };

        let root = std::env::temp_dir().join(format!(
            "af-claude-staged-read-{}",
            af_desk_db::write::new_uuid()
        ));
        let ws_dir = root.join("workspace");
        let skills_dir = root.join("data/skills-readonly");
        std::fs::create_dir_all(&ws_dir).expect("ws dir");
        std::fs::create_dir_all(&skills_dir).expect("skills dir");
        let canon_skills = std::fs::canonicalize(&skills_dir).expect("canon skills");
        let expected_read_rule = format!("Read(/{}/**)", canon_skills.display());

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();

        let supervised = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "implement helper",
            resume_token: None,
            model: Some("claude-opus-5-5"),
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: std::slice::from_ref(&canon_skills),
            cwd: Some(ws_dir.as_path()),
        });
        let sup_args = &supervised.spawn_spec().args;
        assert!(
            sup_args
                .windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == canon_skills.display().to_string()),
            "Supervised must pass --add-dir skills-readonly: {sup_args:?}"
        );
        let allowed = sup_args
            .windows(2)
            .find(|w| w[0] == "--allowedTools")
            .map(|w| w[1].as_str())
            .expect("Supervised extra_readable_dirs must emit --allowedTools");
        assert!(
            allowed.split(',').any(|r| r == expected_read_rule),
            "missing {expected_read_rule} in {allowed}"
        );
        assert!(
            !allowed.contains("Edit") && !allowed.contains("Write"),
            "Supervised skills-readonly must never allow Edit or Write: {allowed}"
        );

        for blocked_perm in [
            ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                false,
            ),
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                true,
            ),
        ] {
            let blocked = SupportedProvider::Claude.launch(&TurnRequest {
                prompt: "implement helper",
                resume_token: None,
                model: Some("claude-opus-5-5"),
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: blocked_perm,
                isolation: IsolationScope::Session,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: std::slice::from_ref(&canon_skills),
                cwd: Some(ws_dir.as_path()),
            });
            let blocked_args = &blocked.spawn_spec().args;
            assert!(
                !blocked_args.iter().any(|a| a.contains(&expected_read_rule)),
                "blocked permission {blocked_perm:?} must not allow Read(skills-readonly): {blocked_args:?}"
            );
        }

        let real_extra = root.join("real[id],dir");
        std::fs::create_dir_all(&real_extra).expect("real extra dir");
        let canon_real_extra = std::fs::canonicalize(&real_extra).expect("canon real extra");
        let att_path = ws_dir.join("spec.png");
        std::fs::write(&att_path, b"png").expect("att file");
        let canon_ws = std::fs::canonicalize(&ws_dir).expect("canon ws");
        let attachment = crate::chat_attachments::SavedChatAttachment {
            id: "att-1".to_string(),
            name: "spec.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 3,
            path: att_path,
            is_image: true,
            image_number: Some(1),
        };
        let auto_edit = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "edit workspace",
            resume_token: None,
            model: Some("claude-opus-5-5"),
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: std::slice::from_ref(&attachment),
            extra_readable_dirs: std::slice::from_ref(&real_extra),
            cwd: Some(ws_dir.as_path()),
        });
        let auto_args = &auto_edit.spawn_spec().args;
        assert!(
            !auto_args.iter().any(|a| a == "--disallowedTools"),
            "auto-edit add-dir denies must live in settings permissions.deny: {auto_args:?}"
        );
        let settings_idx = auto_args
            .iter()
            .position(|a| a == "--settings")
            .expect("auto-edit settings arg");
        let settings_val: serde_json::Value =
            serde_json::from_str(&auto_args[settings_idx + 1]).expect("settings json");
        assert_eq!(
            settings_val["permissions"]["ask"],
            serde_json::json!(["Bash(rm *)", "Bash(rmdir *)", "Bash(mv *)"])
        );
        let deny_list: Vec<&str> = settings_val["permissions"]["deny"]
            .as_array()
            .expect("deny array")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        let expected_canon_deny = format!(
            "Edit(/{}/**)",
            super::super::claude_isolation::escape_claude_glob_path(
                &canon_real_extra.display().to_string()
            )
        );
        let expected_raw_deny = format!(
            "Edit(/{}/**)",
            super::super::claude_isolation::escape_claude_glob_path(
                &real_extra.display().to_string()
            )
        );
        assert!(
            deny_list.contains(&expected_canon_deny.as_str()),
            "missing canonical deny {expected_canon_deny} in {deny_list:?}"
        );
        assert!(
            deny_list.contains(&expected_raw_deny.as_str()),
            "missing original deny {expected_raw_deny} in {deny_list:?}"
        );
        let ws_deny = format!(
            "Edit(/{}/**)",
            super::super::claude_isolation::escape_claude_glob_path(
                &canon_ws.display().to_string()
            )
        );
        assert!(
            !deny_list.contains(&ws_deny.as_str()),
            "cwd attachment must not deny cwd edits ({ws_deny}): {deny_list:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn workspace_auto_request<'a>(
        account: &'a str,
        cli: &'a std::path::Path,
        model: &'a str,
        env: &'a crate::providers::AccountRuntimeEnv,
    ) -> super::ClaudeAutoFallbackRequest<'a> {
        super::ClaudeAutoFallbackRequest {
            provider: crate::providers::SupportedProvider::Claude,
            permission: crate::providers::ResolvedPermission::from_parts(
                crate::cli_turn_types::ToolProfile::WriteWorker,
                crate::cli_turn_types::TurnPermissionPolicy::WorkspaceAutoEdit,
                true,
            ),
            resolved_account_id: Some(account),
            account_env: env,
            cli_binary: cli,
            model: Some(model),
        }
    }

    struct DowngradeFixture {
        account: String,
        cli: std::path::PathBuf,
        model: &'static str,
        env: crate::providers::AccountRuntimeEnv,
    }

    impl DowngradeFixture {
        pub fn new(label: &str) -> Self {
            let fixture = Self {
                account: format!("acc-1439-{label}-{}", uuid::Uuid::new_v4()),
                cli: std::path::PathBuf::from(format!("/nonexistent/af-1439-{label}-claude")),
                model: "claude-haiku-4-5",
                env: crate::providers::AccountRuntimeEnv::default(),
            };
            fixture.clear();
            fixture
        }

        fn decide(&self) -> super::ClaudeAutoFallbackDecision {
            super::ClaudeAutoFallbackSession::decide_with_class_b_off(
                workspace_auto_request(&self.account, &self.cli, self.model, &self.env),
                false,
            )
            .expect("claude workspace auto decision")
        }

        pub fn start(&self) -> (TurnTransport, super::ClaudeAutoFallbackSession) {
            let (transport, session) = self.decide().apply(sample_claude_auto_transport());
            (transport, session.expect("fallback session"))
        }

        fn cached(&self) -> bool {
            self.decide().starts_in_accept_edits()
        }

        fn clear(&self) {
            clear_claude_auto_mode_rejection(
                Some(&self.account),
                &claude_cli_version_key(&self.cli),
                Some(self.model),
            );
        }
    }

    fn observe_stream(events: &[serde_json::Value]) -> super::ClaudePermissionObservation {
        let mut evidence = crate::providers::TurnExecutionEvidence::for_turn(false);
        for event in events {
            crate::providers::drivers::observe_stream_value_evidence(
                StreamDialect::ClaudeStreamJson,
                event,
                &mut evidence,
            );
        }
        evidence.claude_permission
    }

    fn denied_write_events() -> Vec<serde_json::Value> {
        vec![
            json!({"type": "system", "subtype": "permission_denied", "tool_name": "Write", "message": "Claude requested permissions to write to c882.txt, but you haven't granted it yet."}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "is_error": true, "content": "Claude requested permissions to write to c882.txt"}]}}),
            json!({"type": "result", "subtype": "success", "is_error": false, "result": "done", "permission_denials": [{"tool_name": "Write", "tool_use_id": "t1"}]}),
        ]
    }

    fn transport_permission_mode(transport: &TurnTransport) -> Option<String> {
        transport
            .spawn_spec()
            .args
            .windows(2)
            .find(|w| w[0] == "--permission-mode")
            .map(|w| w[1].clone())
    }

    #[test]
    fn permission_observation_tracks_status_then_init_downgrade_ordering() {
        let mut events = vec![
            json!({"type": "system", "subtype": "status", "permissionMode": "default"}),
            json!({"type": "system", "subtype": "init", "permissionMode": "default", "session_id": "s1"}),
        ];
        let clean = observe_stream(&events);
        assert_eq!(clean.permission_mode.as_deref(), Some("default"));
        assert!(clean.silently_downgraded());
        assert!(!clean.permission_denied);

        events.extend(denied_write_events());
        let denied = observe_stream(&events);
        assert!(denied.silently_downgraded());
        assert!(denied.permission_denied);
    }

    #[test]
    fn permission_observation_tracks_init_auto_then_status_default_ordering() {
        let mut events = vec![
            json!({"type": "system", "subtype": "init", "permissionMode": "auto", "session_id": "s1"}),
            json!({"type": "system", "subtype": "status", "status": null, "permissionMode": "default"}),
        ];
        let clean = observe_stream(&events);
        assert_eq!(clean.permission_mode.as_deref(), Some("default"));
        assert!(clean.silently_downgraded());
        assert!(!clean.permission_denied);

        events.extend(denied_write_events());
        let denied = observe_stream(&events);
        assert!(denied.silently_downgraded());
        assert!(denied.permission_denied);
    }

    #[test]
    fn permission_observation_detects_each_denial_signal_and_ignores_blank_modes() {
        let mut only_system = super::ClaudePermissionObservation::default();
        only_system.observe(
            &json!({"type": "system", "subtype": "permission_denied", "tool_name": "Write"}),
        );
        assert!(only_system.permission_denied);
        assert_eq!(only_system.permission_mode, None);

        let mut only_result = super::ClaudePermissionObservation::default();
        only_result.observe(&json!({"type": "result", "subtype": "success", "permission_denials": [{"tool_name": "Write"}]}));
        assert!(only_result.permission_denied);

        let mut empty = super::ClaudePermissionObservation::default();
        empty.observe(&json!({"type": "system", "subtype": "init", "permissionMode": "auto"}));
        empty.observe(&json!({"type": "system", "subtype": "status", "permissionMode": "  "}));
        empty.observe(&json!({"type": "system", "subtype": "status", "status": null}));
        empty.observe(&json!({"type": "assistant", "permissionMode": "default"}));
        empty.observe(&json!({"type": "result", "subtype": "success", "permission_denials": []}));
        assert_eq!(empty.permission_mode.as_deref(), Some("auto"));
        assert!(!empty.silently_downgraded());
        assert!(!empty.permission_denied);
    }

    #[test]
    fn silent_downgrade_with_denial_caches_fallback_and_retries_once_in_accept_edits() {
        let fixture = DowngradeFixture::new("retry");
        let (attempted, session) = fixture.start();
        assert_eq!(
            transport_permission_mode(&attempted).as_deref(),
            Some("auto")
        );
        let mut events = vec![
            json!({"type": "system", "subtype": "init", "permissionMode": "auto"}),
            json!({"type": "system", "subtype": "status", "permissionMode": "default"}),
        ];
        events.extend(denied_write_events());

        assert_eq!(
            session.on_completed(&attempted, &observe_stream(&events)),
            super::ClaudeAutoCompletion::RetryInAcceptEdits
        );
        assert!(fixture.cached());
        let retry = super::transport_with_claude_accept_edits_fallback(&attempted)
            .expect("acceptEdits retry transport");
        assert_eq!(
            transport_permission_mode(&retry).as_deref(),
            Some("acceptEdits")
        );

        let (next, next_session) = fixture.start();
        assert_eq!(
            transport_permission_mode(&next).as_deref(),
            Some("acceptEdits")
        );
        let retry_ok = observe_stream(&[
            json!({"type": "system", "subtype": "init", "permissionMode": "acceptEdits"}),
            json!({"type": "result", "subtype": "success", "is_error": false, "result": "wrote c882.txt", "permission_denials": []}),
        ]);
        assert_eq!(
            next_session.on_completed(&next, &retry_ok),
            super::ClaudeAutoCompletion::Completed
        );
        assert!(
            fixture.cached(),
            "acceptEdits success must not clear the cached downgrade"
        );
        fixture.clear();
    }

    #[test]
    fn silent_downgrade_without_denial_records_fallback_without_retry_or_clearing() {
        let fixture = DowngradeFixture::new("record");
        let (attempted, session) = fixture.start();
        let read_only = observe_stream(&[
            json!({"type": "system", "subtype": "status", "permissionMode": "default"}),
            json!({"type": "system", "subtype": "init", "permissionMode": "default"}),
            json!({"type": "result", "subtype": "success", "is_error": false, "result": "listed files", "permission_denials": []}),
        ]);

        assert_eq!(
            session.on_completed(&attempted, &read_only),
            super::ClaudeAutoCompletion::DowngradeRecorded
        );
        assert!(
            fixture.cached(),
            "downgrade must be cached for the next turn"
        );
        let (next, _) = fixture.start();
        assert_eq!(
            transport_permission_mode(&next).as_deref(),
            Some("acceptEdits")
        );
        fixture.clear();
    }

    #[test]
    fn active_auto_mode_denials_never_fall_back_to_accept_edits() {
        let fixture = DowngradeFixture::new("active-auto");
        let (attempted, session) = fixture.start();
        record_claude_auto_mode_rejection_for_test(&fixture);
        let mut events =
            vec![json!({"type": "system", "subtype": "init", "permissionMode": "auto"})];
        events.extend(denied_write_events());
        let observation = observe_stream(&events);
        assert!(observation.permission_denied);
        assert!(!observation.silently_downgraded());

        assert_eq!(
            session.on_completed(&attempted, &observation),
            super::ClaudeAutoCompletion::Completed
        );
        assert!(
            !fixture.cached(),
            "honored auto mode must clear any stale downgrade"
        );

        for mode in [None, Some("acceptEdits"), Some("bypassPermissions")] {
            let (attempted, session) = fixture.start();
            let observation = super::ClaudePermissionObservation {
                permission_mode: mode.map(ToOwned::to_owned),
                permission_denied: true,
            };
            assert_eq!(
                session.on_completed(&attempted, &observation),
                super::ClaudeAutoCompletion::Completed,
                "{mode:?}"
            );
            assert!(!fixture.cached(), "{mode:?}");
        }
    }

    #[test]
    fn accept_edits_attempt_never_re_retries_after_downgrade_signals() {
        let fixture = DowngradeFixture::new("no-loop");
        record_claude_auto_mode_rejection_for_test(&fixture);
        let (cached_transport, cached_session) = fixture.start();
        assert_eq!(
            transport_permission_mode(&cached_transport).as_deref(),
            Some("acceptEdits")
        );
        let downgraded_denied = super::ClaudePermissionObservation {
            permission_mode: Some("default".to_string()),
            permission_denied: true,
        };
        assert_eq!(
            cached_session.on_completed(&cached_transport, &downgraded_denied),
            super::ClaudeAutoCompletion::Completed
        );
        assert!(
            cached_session
                .fallback_on_error(
                    &cached_transport,
                    "cli_exit_nonzero",
                    "Error: Cannot use auto mode with Haiku."
                )
                .is_none()
        );
        assert!(fixture.cached());

        fixture.clear();
        let (auto_transport, fresh_session) = fixture.start();
        let accept_edits = super::transport_with_claude_accept_edits_fallback(&auto_transport)
            .expect("acceptEdits transport");
        assert!(super::transport_with_claude_accept_edits_fallback(&accept_edits).is_none());
        assert_eq!(
            fresh_session.on_completed(&accept_edits, &downgraded_denied),
            super::ClaudeAutoCompletion::Completed
        );
        assert!(!fixture.cached());
    }

    fn record_claude_auto_mode_rejection_for_test(fixture: &DowngradeFixture) {
        super::auto_mode_fallback::test_record_claude_auto_mode_rejection_class_b_on(
            Some(&fixture.account),
            &claude_cli_version_key(&fixture.cli),
            Some(fixture.model),
        );
    }

    #[test]
    fn claude_assistant_message_usage_is_tracked_without_result_and_deduplicates_message_id() {
        let mut snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut saw_result = false;
        super::ingest_claude_value(
            &json!({
                "type": "assistant",
                "message": {
                    "id": "msg_1",
                    "model": "claude-sonnet-4-6",
                    "usage": {
                        "input_tokens": 4400,
                        "output_tokens": 10,
                        "cache_read_input_tokens": 200
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert!(snapshot.has_usage());
        assert!(snapshot.usage_observed);
        assert_eq!(snapshot.input_tokens, 4400);
        assert_eq!(snapshot.output_tokens, 10);
        assert_eq!(snapshot.cache_read_tokens, 200);
        assert_eq!(snapshot.last_context_tokens(), Some(4600));
        assert_eq!(snapshot.api_request_count(), Some(1));

        super::ingest_claude_value(
            &json!({
                "type": "assistant",
                "message": {
                    "id": "msg_1",
                    "model": "claude-sonnet-4-6",
                    "usage": {
                        "input_tokens": 4400,
                        "output_tokens": 55,
                        "cache_read_input_tokens": 200
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert_eq!(snapshot.input_tokens, 4400);
        assert_eq!(snapshot.output_tokens, 55);
        assert_eq!(snapshot.cache_read_tokens, 200);
        assert_eq!(snapshot.api_request_count(), Some(1));

        super::ingest_claude_value(
            &json!({
                "type": "assistant",
                "message": {
                    "id": "msg_2",
                    "model": "claude-sonnet-4-6",
                    "usage": {
                        "input_tokens": 1000,
                        "output_tokens": 45
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert_eq!(snapshot.input_tokens, 5400);
        assert_eq!(snapshot.output_tokens, 100);
        assert_eq!(snapshot.api_request_count(), Some(2));

        super::ingest_claude_value(
            &json!({
                "type": "result",
                "subtype": "success",
                "usage": {
                    "input_tokens": 5400,
                    "output_tokens": 105,
                    "cache_read_input_tokens": 200
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert!(saw_result);
        assert!(snapshot.usage_observed);
        assert_eq!(snapshot.input_tokens, 5400);
        assert_eq!(snapshot.output_tokens, 105);
        assert_eq!(snapshot.cache_read_tokens, 200);
    }

    #[test]
    fn claude_cost_only_result_without_assistant_usage_keeps_usage_observed_false() {
        let mut snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut saw_result = false;
        super::ingest_claude_value(
            &json!({
                "type": "result",
                "subtype": "success",
                "total_cost_usd": 0.04
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert!(saw_result);
        assert!(!snapshot.usage_observed);
        assert!(!snapshot.has_tokens());
        assert_eq!(snapshot.reported_cost_usd, Some(0.04));
        assert!(snapshot.has_usage());
    }

    #[test]
    fn claude_system_task_notification_and_empty_or_zero_usage_do_not_clobber_assistant_tokens() {
        let mut snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut saw_result = false;
        super::ingest_claude_value(
            &json!({
                "type": "assistant",
                "message": {
                    "id": "msg_task_1",
                    "model": "claude-sonnet-4-6",
                    "usage": {
                        "input_tokens": 4400,
                        "output_tokens": 50
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        super::ingest_claude_value(
            &json!({
                "type": "system",
                "subtype": "task_notification",
                "usage": {
                    "total_tokens": 512,
                    "tool_uses": 3,
                    "duration_ms": 900
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        super::ingest_claude_value(
            &json!({
                "type": "system",
                "subtype": "task_progress",
                "usage": {}
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert_eq!(snapshot.input_tokens, 4400);
        assert_eq!(snapshot.output_tokens, 50);
        assert!(snapshot.usage_observed);

        super::ingest_claude_value(
            &json!({
                "type": "result",
                "subtype": "error_during_execution",
                "usage": {
                    "input_tokens": 0,
                    "output_tokens": 0
                },
                "modelUsage": {}
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert!(saw_result);
        assert_eq!(snapshot.input_tokens, 4400);
        assert_eq!(snapshot.output_tokens, 50);
        assert!(snapshot.usage_observed);
    }

    #[test]
    fn claude_stream_event_message_start_and_delta_track_midstream_usage_and_deduplicate_assistant()
    {
        let mut snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut saw_result = false;
        super::ingest_claude_value(
            &json!({
                "type": "stream_event",
                "event": {
                    "type": "message_start",
                    "message": {
                        "id": "msg_stream_1",
                        "model": "claude-sonnet-4-6",
                        "usage": {
                            "input_tokens": 3200,
                            "output_tokens": 1,
                            "cache_read_input_tokens": 800,
                            "cache_creation_input_tokens": 100
                        }
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        super::ingest_claude_value(
            &json!({
                "type": "stream_event",
                "event": {
                    "type": "message_delta",
                    "delta": { "stop_reason": "end_turn" },
                    "usage": { "output_tokens": 145 }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert!(snapshot.has_usage());
        assert!(snapshot.usage_observed);
        assert_eq!(snapshot.model.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(snapshot.input_tokens, 3200);
        assert_eq!(snapshot.output_tokens, 145);
        assert_eq!(snapshot.cache_read_tokens, 800);
        assert_eq!(snapshot.cache_write_tokens, 100);
        assert_eq!(snapshot.last_context_tokens(), Some(4100));
        assert_eq!(snapshot.api_request_count(), Some(1));

        super::ingest_claude_value(
            &json!({
                "type": "stream_event",
                "event": { "type": "message_stop" }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        super::ingest_claude_value(
            &json!({
                "type": "assistant",
                "message": {
                    "id": "msg_stream_1",
                    "model": "claude-sonnet-4-6",
                    "usage": {
                        "input_tokens": 3200,
                        "output_tokens": 145,
                        "cache_read_input_tokens": 800,
                        "cache_creation_input_tokens": 100
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert_eq!(snapshot.input_tokens, 3200);
        assert_eq!(snapshot.output_tokens, 145);
        assert_eq!(snapshot.cache_read_tokens, 800);
        assert_eq!(snapshot.cache_write_tokens, 100);
        assert_eq!(snapshot.api_request_count(), Some(1));
    }

    #[test]
    fn claude_turn_usage_adds_what_each_result_counted_since_the_previous_one() {
        let first = json!({"type": "result", "subtype": "success", "is_error": false,
            "usage": {"input_tokens": 4, "cache_creation_input_tokens": 20866,
                "cache_read_input_tokens": 50180, "output_tokens": 635,
                "cache_creation": {"ephemeral_1h_input_tokens": 20866, "ephemeral_5m_input_tokens": 0}},
            "modelUsage": {"claude-sonnet-5-6": {"inputTokens": 4, "outputTokens": 635,
                "cacheReadInputTokens": 50180, "cacheCreationInputTokens": 20866,
                "cacheCreationEphemeral1hInputTokens": 20866, "thinkingTokens": 0}},
            "model_usage_since_last_result": {"claude-sonnet-5-6": {"inputTokens": 4,
                "outputTokens": 635, "cacheReadInputTokens": 50180,
                "cacheCreationInputTokens": 20866,
                "cacheCreationEphemeral1hInputTokens": 20866, "thinkingTokens": 0}}});
        let second = json!({"type": "result", "subtype": "success", "is_error": false,
            "usage": {"input_tokens": 4, "cache_creation_input_tokens": 2758,
                "cache_read_input_tokens": 74719, "output_tokens": 846,
                "cache_creation": {"ephemeral_1h_input_tokens": 2758, "ephemeral_5m_input_tokens": 0}},
            "modelUsage": {"claude-sonnet-5-6": {"inputTokens": 28, "outputTokens": 5455,
                "cacheReadInputTokens": 327026, "cacheCreationInputTokens": 68854,
                "cacheCreationEphemeral1hInputTokens": 23624, "thinkingTokens": 1328}},
            "model_usage_since_last_result": {"claude-sonnet-5-6": {"inputTokens": 24,
                "outputTokens": 4820, "cacheReadInputTokens": 276846,
                "cacheCreationInputTokens": 47988,
                "cacheCreationEphemeral1hInputTokens": 2758, "thinkingTokens": 1328}}});
        let counts_after = |results: &[&serde_json::Value]| {
            let mut snapshot = CliUsageSnapshot::default();
            let mut saw_result = false;
            for result in results {
                super::ingest_claude_value(result, &mut snapshot, &mut saw_result);
            }
            (
                [
                    snapshot.input_tokens,
                    snapshot.output_tokens,
                    snapshot.cache_read_tokens,
                    snapshot.cache_write_tokens,
                    snapshot.reasoning_tokens,
                ],
                snapshot.cache_write_5m_tokens(),
                snapshot.cache_write_1h_tokens(),
            )
        };
        assert_eq!(
            counts_after(&[&first, &second]),
            ([28, 5455, 327_026, 68_854, 0], Some(45_230), Some(23_624))
        );
        assert_eq!(
            counts_after(&[&second]),
            ([24, 4820, 276_846, 47_988, 0], Some(45_230), Some(2758))
        );

        let resumed_result = |since_last_result: serde_json::Value| {
            json!({"type": "result", "subtype": "success", "is_error": true,
                "usage": {"input_tokens": 0, "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 0, "output_tokens": 0},
                "modelUsage": {"claude-sonnet-5-6": {"inputTokens": 10, "outputTokens": 900,
                    "thinkingTokens": 700, "cacheReadInputTokens": 0,
                    "cacheCreationInputTokens": 0}},
                "model_usage_since_last_result": since_last_result})
        };
        assert_eq!(counts_after(&[&resumed_result(json!({}))]).0, [0; 5]);
        let team_only = resumed_result(json!({"claude-sonnet-5-6": {"inputTokens": 3,
            "outputTokens": 50, "thinkingTokens": 40}}));
        assert_eq!(counts_after(&[&team_only]).0, [3, 50, 0, 0, 0]);
    }

    #[test]
    fn claude_cost_is_a_session_total_only_from_the_version_that_restores_it() {
        let total_for = |init: serde_json::Value| {
            let mut snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
            let mut saw_result = false;
            super::ingest_claude_value(&init, &mut snapshot, &mut saw_result);
            super::ingest_claude_value(
                &json!({"type": "result", "session_id": "s1", "total_cost_usd": 0.3}),
                &mut snapshot,
                &mut saw_result,
            );
            assert_eq!(snapshot.reported_cost_usd, Some(0.3));
            snapshot.session_cost_total
        };
        let init = |version: &str| {
            json!({
                "type": "system",
                "subtype": "init",
                "session_id": "s1",
                "claude_code_version": version
            })
        };
        let restored = Some(crate::cli_turn_types::SessionCostTotal {
            session_id: "s1".to_string(),
            span: crate::cli_turn_types::SessionCostSpan::SingleTurn,
        });
        for version in ["2.1.277", "2.1.356", "2.2.0", "3.0.0"] {
            assert_eq!(total_for(init(version)), restored, "{version}");
        }
        for version in ["2.1.276", "2.1.99", "2.0.300", "1.9.999", "unknown", ""] {
            assert_eq!(total_for(init(version)), None, "{version}");
        }
        assert_eq!(
            total_for(json!({"type": "system", "subtype": "init", "session_id": "s1"})),
            None
        );
    }

    #[test]
    fn claude_model_usage_does_not_overwrite_observed_turn_model() {
        let mut snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut saw_result = false;
        super::ingest_claude_value(
            &json!({
                "type": "system",
                "subtype": "init",
                "model": "claude-opus-4-6"
            }),
            &mut snapshot,
            &mut saw_result,
        );
        super::ingest_claude_value(
            &json!({
                "type": "assistant",
                "message": {
                    "id": "msg_opus_1",
                    "model": "claude-opus-4-6",
                    "usage": {
                        "input_tokens": 2000,
                        "output_tokens": 120
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        super::ingest_claude_value(
            &json!({
                "type": "result",
                "subtype": "success",
                "usage": {
                    "input_tokens": 2000,
                    "output_tokens": 120
                },
                "modelUsage": {
                    "claude-opus-4-6": {
                        "inputTokens": 2000,
                        "outputTokens": 120
                    },
                    "claude-haiku-4-5": {
                        "inputTokens": 500,
                        "cacheReadInputTokens": 50000,
                        "outputTokens": 40
                    }
                }
            }),
            &mut snapshot,
            &mut saw_result,
        );
        assert_eq!(snapshot.model.as_deref(), Some("claude-opus-4-6"));
        assert_eq!(snapshot.input_tokens, 2000);
        assert_eq!(snapshot.output_tokens, 120);

        let mut fallback_snapshot = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut fallback_saw_result = false;
        super::ingest_claude_value(
            &json!({
                "type": "result",
                "subtype": "success",
                "modelUsage": {
                    "claude-haiku-4-5": {
                        "inputTokens": 500,
                        "outputTokens": 40
                    }
                }
            }),
            &mut fallback_snapshot,
            &mut fallback_saw_result,
        );
        assert_eq!(fallback_snapshot.model.as_deref(), Some("claude-haiku-4-5"));
    }

    #[tokio::test]
    async fn mid_probe_binary_swap_fails_closed_without_poisoning_version_cache() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "af-claude-ver-swap-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let bin = dir.join("fake-claude");
        let replacement = dir.join("fake-claude-old");
        std::fs::write(&replacement, "#!/bin/sh\necho '2.1.352 (Claude Code)'\n")
            .expect("write replacement");
        std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o700))
            .expect("chmod replacement");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nmv '{}' '{}'\necho '2.1.353 (Claude Code)'\n",
                replacement.display(),
                bin.display()
            ),
        )
        .expect("write bin");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).expect("chmod bin");

        let pre_fp = super::claude_binary_fingerprint(&bin);
        let env = crate::providers::AccountRuntimeEnv::default();
        let first =
            super::probe_claude_subagent_stop_support_for_fingerprint(&bin, &pre_fp, &env).await;
        assert!(!first);
        assert_eq!(super::cached_claude_subagent_stop_support(&bin), None);

        let second = super::probe_claude_subagent_stop_support(&bin, &env).await;
        assert!(!second);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_orchestration_fails_closed_for_unverified_aliases_and_unknown_models() {
        use super::{
            ClaudeAdapter, ModelOrchestrationQuery, OrchestrationCapability,
            OrchestrationTransport, ProviderAdapter,
        };
        use crate::providers::ObservedNativeOrchestrationSignal;

        for (model_id, resolved_model_id, transport, probe_ok, signal) in [
            (
                Some("default"),
                None,
                OrchestrationTransport::StreamJson,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("opus"),
                None,
                OrchestrationTransport::StreamJson,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("claude-opus-4-6"),
                Some("claude-opus-4-6"),
                OrchestrationTransport::StreamJson,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("claude-opus-4-6"),
                Some("claude-opus-4-6"),
                OrchestrationTransport::AcpStdio,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("claude-opus-4-6"),
                Some("claude-opus-4-6"),
                OrchestrationTransport::StreamJson,
                false,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("claude-opus-4-6"),
                Some("claude-opus-4-6"),
                OrchestrationTransport::StreamJson,
                true,
                ObservedNativeOrchestrationSignal::NativeSwarmObserved,
            ),
        ] {
            let cap = ClaudeAdapter.resolve_model_orchestration(&ModelOrchestrationQuery {
                model_id,
                resolved_model_id,
                cli_version: Some("2.1.353"),
                fingerprint_matched: true,
                transport,
                probe_ok,
                observed_signal: signal,
            });
            assert_eq!(cap, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);
            assert!(!cap.allows_native_exclusive());
            assert!(!cap.allows_host_exclusive());
        }
        assert!(super::is_claude_orchestration_alias("opus[1m]"));
        assert!(super::is_claude_orchestration_alias("default"));
        assert!(!super::is_claude_orchestration_alias("claude-opus-4-6"));
    }

    #[test]
    fn accept_edits_retry_rewrites_the_permission_mode() {
        let decoy_only = test_transport_with_args(vec![
            "--system-prompt".to_string(),
            "--permission-mode=auto".to_string(),
            "--max-turns".to_string(),
            "--permission-mode=auto".to_string(),
            "--append-system-prompt".to_string(),
            "--permission-mode auto".to_string(),
            "--model".to_string(),
            "--permission-mode=auto".to_string(),
            "--settings".to_string(),
            "{\"note\":\"--permission-mode\"}".to_string(),
            "--".to_string(),
            "--permission-mode".to_string(),
            "auto".to_string(),
        ]);
        assert!(super::transport_with_claude_accept_edits_fallback(&decoy_only).is_none());

        let after_variadic = test_transport_with_args(vec![
            "--allowedTools".to_string(),
            "Read".to_string(),
            "Write".to_string(),
            "--add-dir".to_string(),
            "/tmp/a".to_string(),
            "/tmp/b".to_string(),
            "--permission-mode".to_string(),
            "auto".to_string(),
        ]);
        let retried_variadic = super::transport_with_claude_accept_edits_fallback(&after_variadic)
            .expect("flag after variadic options should be rewritten");
        assert_eq!(
            retried_variadic.spawn_spec().args,
            vec![
                "--allowedTools",
                "Read",
                "Write",
                "--add-dir",
                "/tmp/a",
                "/tmp/b",
                "--permission-mode",
                "acceptEdits",
            ]
        );

        let mixed_separate = test_transport_with_args(vec![
            "--append-system-prompt".to_string(),
            "--permission-mode".to_string(),
            "auto".to_string(),
            "--permission-mode".to_string(),
            "auto".to_string(),
            "--".to_string(),
            "--permission-mode".to_string(),
            "auto".to_string(),
        ]);
        let retried = super::transport_with_claude_accept_edits_fallback(&mixed_separate)
            .expect("real separate flag should be rewritten");
        assert_eq!(
            retried.spawn_spec().args,
            vec![
                "--append-system-prompt",
                "--permission-mode",
                "auto",
                "--permission-mode",
                "acceptEdits",
                "--",
                "--permission-mode",
                "auto",
            ]
        );

        let mixed_inline = test_transport_with_args(vec![
            "--model".to_string(),
            "--permission-mode=auto".to_string(),
            "--permission-mode=auto".to_string(),
            "--".to_string(),
            "--permission-mode=auto".to_string(),
        ]);
        let retried_inline = super::transport_with_claude_accept_edits_fallback(&mixed_inline)
            .expect("real inline flag should be rewritten");
        assert_eq!(
            retried_inline.spawn_spec().args,
            vec![
                "--model",
                "--permission-mode=auto",
                "--permission-mode=acceptEdits",
                "--",
                "--permission-mode=auto",
            ]
        );
    }

    #[test]
    fn bot_tool_turn_keeps_its_permission_mode() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ReadOnlyMcpAttachment,
            ResolvedPermission, SupportedProvider, TurnInstructions, TurnRequest,
        };

        let dir = std::env::temp_dir().join(format!("af-claude-bot-mode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let mcp_cfg = dir.join("mcp.json");
        std::fs::write(&mcp_cfg, "{}").expect("mcp cfg");
        let readonly_mcp = ReadOnlyMcpAttachment {
            url: "http://127.0.0.1:1/mcp".to_string(),
            token: "tok".to_string(),
            server_name: "afdesk_ro".to_string(),
            allowed_tool_names: vec!["list_items".to_string()],
            mcp_config_path: Some(mcp_cfg),
            pm_swarm: None,
        };
        let account_env = AccountRuntimeEnv::default();

        let launch_args =
            |instruction: &str, policy: TurnPermissionPolicy, profile: ToolProfile| {
                let instructions = TurnInstructions::compose(
                    Some(instruction.to_string()),
                    EffectiveInstructions::empty_for_compat(),
                );
                SupportedProvider::Claude
                    .launch(&TurnRequest {
                        prompt: "check status",
                        resume_token: None,
                        model: Some("claude-opus-5-5"),
                        effort: None,
                        service_tier: None,
                        instructions: &instructions,
                        handoff_context: None,
                        permission: ResolvedPermission::from_parts(profile, policy, false),
                        isolation: IsolationScope::Bot,
                        account_env: &account_env,
                        routing: None,
                        readonly_mcp: Some(readonly_mcp.clone()),
                        session_work_items_mcp: None,
                        lsp_bridge_mcp: None,
                        inline_report_mcp: None,
                        fallback_todo_mcp: None,
                        secret_request_mcp: None,
                        skill_mcp: None,
                        external_mcp: None,
                        attachments: &[],
                        extra_readable_dirs: &[],
                        cwd: Some(&dir),
                    })
                    .spawn_spec()
                    .args
                    .clone()
            };

        let readonly_args = launch_args(
            "--permission-mode",
            TurnPermissionPolicy::ReadOnly,
            ToolProfile::NoTools,
        );
        let mode_at = super::claude_option_value_at(&readonly_args, "--permission-mode")
            .expect("decoy instruction must not suppress --permission-mode dontAsk");
        assert_eq!(readonly_args[mode_at], "dontAsk");

        let auto_args = launch_args(
            "--permission-mode=dontAsk",
            TurnPermissionPolicy::WorkspaceAutoEdit,
            ToolProfile::WriteWorker,
        );
        let mut seen_modes = Vec::new();
        super::for_each_claude_option_value(&auto_args, "--permission-mode", |pos| match pos {
            super::ClaudeOptionValue::Separate(at) => seen_modes.push(auto_args[at].clone()),
            super::ClaudeOptionValue::Inline(at) => seen_modes.push(auto_args[at].clone()),
        });
        assert_eq!(seen_modes, vec!["auto"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_exec_args_non_interactive_ignores_flag_values_and_post_separator_args() {
        let args = |raw: &[&str]| -> Vec<String> { raw.iter().map(|s| (*s).to_string()).collect() };
        assert!(!super::claude_exec_args_non_interactive(&args(&[
            "--system-prompt",
            "--permission-mode=auto",
        ])));
        assert!(!super::claude_exec_args_non_interactive(&args(&[
            "--system-prompt",
            "--dangerously-skip-permissions",
        ])));
        assert!(!super::claude_exec_args_non_interactive(&args(&[
            "--",
            "--dangerously-skip-permissions",
        ])));
        assert!(!super::claude_exec_args_non_interactive(&args(&[
            "--",
            "--permission-mode",
            "auto",
        ])));
        assert!(super::claude_exec_args_non_interactive(&args(&[
            "--system-prompt",
            "decoy",
            "--permission-mode",
            "auto",
        ])));
        assert!(super::claude_exec_args_non_interactive(&args(&[
            "--permission-mode",
            "acceptEdits",
            "--allowedTools",
            "Read",
            "Bash(af *)",
        ])));
        assert!(super::claude_exec_args_non_interactive(&args(&[
            "--allowedTools=Bash",
            "--permission-mode=dontAsk",
        ])));
        assert!(super::claude_exec_args_non_interactive(&args(&[
            "--dangerously-skip-permissions",
        ])));
    }

    #[test]
    fn oauth_origins_include_current_and_legacy_official_authorize_endpoints() {
        let origins: Vec<(&str, &str)> =
            <super::ClaudeAdapter as crate::providers::ProviderAdapter>::DESCRIPTOR
                .setup
                .oauth_origins
                .iter()
                .map(|o| (o.host, o.path_prefix))
                .collect();
        for expected in [
            ("claude.ai", "/oauth/authorize"),
            ("claude.com", "/cai/oauth/authorize"),
            ("platform.claude.com", "/oauth/authorize"),
            ("console.anthropic.com", "/oauth/authorize"),
        ] {
            assert!(
                origins.contains(&expected),
                "missing {expected:?} in {origins:?}"
            );
        }
    }

    #[test]
    fn claude_fast_mode_discovery_and_settings_merge() {
        let payload = serde_json::json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "response": {
                    "models": [
                        {
                            "value": "opus",
                            "displayName": "Opus",
                            "supportsFastMode": true,
                            "supportedEffortLevels": ["medium", "high"]
                        },
                        {
                            "value": "haiku",
                            "displayName": "Haiku",
                            "supportsFastMode": false
                        }
                    ]
                }
            }
        });
        let models = super::parse_claude_control_models(&payload).expect("parse models");
        assert_eq!(models[0]["serviceTiers"][0]["id"], "fast");
        assert_eq!(models[0]["serviceTiers"][0]["label"], "Fast");
        assert_eq!(models[1]["serviceTiers"], serde_json::json!([]));

        let instructions = crate::providers::TurnInstructions::compose(
            None,
            crate::providers::EffectiveInstructions::empty_for_compat(),
        );
        let env = crate::providers::AccountRuntimeEnv::default();
        let transport =
            crate::providers::SupportedProvider::Claude.launch(&crate::providers::TurnRequest {
                prompt: "hi",
                resume_token: None,
                model: Some("opus"),
                effort: Some("high"),
                service_tier: Some("fast"),
                instructions: &instructions,
                handoff_context: None,
                permission: crate::providers::ResolvedPermission::from_parts(
                    crate::cli_turn_types::ToolProfile::WriteWorker,
                    crate::cli_turn_types::TurnPermissionPolicy::Supervised,
                    false,
                ),
                isolation: crate::providers::IsolationScope::Session,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: None,
            });
        let TurnTransport::OneShotCli { spawn, .. } = transport else {
            panic!("expected one-shot cli");
        };
        let settings_flags: Vec<usize> = spawn
            .args
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (a == "--settings").then_some(i))
            .collect();
        assert_eq!(settings_flags.len(), 1);
        let parsed: serde_json::Value =
            serde_json::from_str(&spawn.args[settings_flags[0] + 1]).expect("settings json");
        assert_eq!(parsed["fastMode"], true);
        assert!(parsed["permissions"]["ask"].is_array());
    }

    fn test_transport_with_args(args: Vec<String>) -> crate::providers::TurnTransport {
        use std::collections::BTreeMap;
        crate::providers::TurnTransport::OneShotCli {
            spawn: crate::providers::ProcessSpec {
                input: Some(String::new()),
                args,
                env: BTreeMap::new(),
                env_remove: Vec::new(),
                login_guard: Default::default(),
                settings_at: None,
                write_boundary: Default::default(),
            },
            dialect: crate::providers::StreamDialect::ClaudeStreamJson,
            startup_timeout: crate::providers::StartupTimeout::Standard,
            interactive_control: None,
        }
    }
}
