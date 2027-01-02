use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_protocol::provider_login::{
    PROVIDER_LOGIN_DEFAULT_TTL_SECS, PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
    PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS, ProviderLoginAttemptState, ProviderLoginCommandRequest,
    ProviderLoginInteraction, ProviderLoginSessionResponse, ProviderLoginVerificationState,
};
use chrono::{SecondsFormat, Utc};
use tokio::sync::watch;
use uuid::Uuid;

use crate::process_group::{
    is_process_group_alive, is_safe_child_pgid, reap_child_process_group, reap_held_process_group,
    signal_process_group,
};

pub const PROVIDER_LOGIN_DEFAULT_POLL_INTERVAL_MS: u64 = 1_500;
pub const PROVIDER_LOGIN_DEFAULT_REAP_GRACE: Duration = Duration::from_millis(500);
pub const PROVIDER_LOGIN_MAX_DEVICE_CODE_LEN: usize = 64;
pub const PROVIDER_LOGIN_MAX_MESSAGE_LEN: usize = 240;
const PROVIDER_LOGIN_MAX_OUTPUT_BYTES: usize = 16 * 1024;
pub const PROVIDER_LOGIN_MAX_TERMINAL_RECORDS: usize = 256;
const PROVIDER_LOGIN_OUTPUT_DRAIN_GRACE: Duration = Duration::from_millis(250);
pub const PROVIDER_LOGIN_FORBIDDEN_MESSAGE: &str =
    "Provider login must be started on the host machine.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderLoginSpec {
    pub provider_id: String,
    pub official_login_enabled: bool,
    pub binary_name: String,
    pub login_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub env_remove: Vec<String>,
    pub cwd: PathBuf,
    pub interaction: ProviderLoginInteraction,
    pub rebind: bool,
    pub allowed_oauth_origins: Vec<(String, String)>,
    pub allowed_device_verification_origins: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct ProviderLoginStartContext {
    pub account_id: String,
    pub owner_session: String,
    pub auth_generation: u64,
    pub profile_dir: Option<PathBuf>,
    pub spec: ProviderLoginSpec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginAttemptBindingCheck<'a> {
    Unchecked,
    Valid {
        provider_id: &'a str,
        profile_dir: Option<&'a std::path::Path>,
    },
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderLoginVerificationResult {
    pub verified: bool,
    pub verification_state: ProviderLoginVerificationState,
    pub reason_code: Option<String>,
    pub message: Option<String>,
}

pub struct ProviderLoginSpawned {
    pub interaction: ProviderLoginInteraction,
    pub verification_state: ProviderLoginVerificationState,
    pub device_user_code: Option<String>,
    pub pgid: Option<u32>,
    pub child: Option<tokio::process::Child>,
}

pub type AuthGenerationReader = Arc<dyn Fn() -> Option<u64> + Send + Sync>;

pub type BeforeNewSpawnHook = Box<
    dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<u64, ProviderLoginError>> + Send>> + Send,
>;

pub type VerifyAfterExitHook = Box<
    dyn FnOnce() -> Pin<Box<dyn Future<Output = ProviderLoginVerificationResult> + Send>> + Send,
>;

#[derive(Default)]
pub struct ProviderLoginStartOptions {
    pub generation_reader: Option<AuthGenerationReader>,
    pub before_new_spawn: Option<BeforeNewSpawnHook>,
    pub verify_after_exit: Option<VerifyAfterExitHook>,
    pub allow_mobile_device_code: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ActiveLoopbackSession {
    pub attempt_id: String,
    pub account_id: String,
    pub provider_id: String,
    pub profile_dir: Option<PathBuf>,
    pub owner_session: String,
    pub auth_generation: u64,
    pub assigned_port: u16,
    pub assigned_path: String,
    pub expected_oauth_state: Option<String>,
}

impl std::fmt::Debug for ActiveLoopbackSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveLoopbackSession")
            .field("attempt_id", &self.attempt_id)
            .field("account_id", &self.account_id)
            .field("provider_id", &self.provider_id)
            .field("profile_dir", &self.profile_dir)
            .field("owner_session", &self.owner_session)
            .field("auth_generation", &self.auth_generation)
            .field("assigned_port", &self.assigned_port)
            .field("assigned_path", &self.assigned_path)
            .field(
                "expected_oauth_state",
                &self.expected_oauth_state.as_deref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

pub trait ProviderLoginRunner: Send + Sync {
    fn spawn_login(
        &self,
        ctx: &ProviderLoginStartContext,
    ) -> Result<ProviderLoginSpawned, ProviderLoginError>;

    fn verify_after_exit(
        &self,
        ctx: &ProviderLoginStartContext,
    ) -> Pin<Box<dyn Future<Output = ProviderLoginVerificationResult> + Send + '_>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderLoginError {
    Unsupported,
    Conflict(&'static str),
    NotFound,
    Forbidden,
    StaleAttempt,
    ShuttingDown,
    SpawnFailed(&'static str),
}

impl ProviderLoginError {
    pub const fn status_and_code(&self) -> (http::StatusCode, &'static str, &'static str) {
        match self {
            Self::Unsupported => (
                http::StatusCode::CONFLICT,
                "login_unsupported",
                "This provider does not support managed official CLI login sessions.",
            ),
            Self::Conflict(reason) => (
                http::StatusCode::CONFLICT,
                reason,
                "Another login attempt is already active for this account.",
            ),
            Self::NotFound => (
                http::StatusCode::NOT_FOUND,
                "login_attempt_not_found",
                "Login attempt was not found for this account.",
            ),
            Self::Forbidden => (
                http::StatusCode::FORBIDDEN,
                "forbidden",
                PROVIDER_LOGIN_FORBIDDEN_MESSAGE,
            ),
            Self::StaleAttempt => (
                http::StatusCode::CONFLICT,
                "login_attempt_stale",
                "Login attempt is stale because the account auth generation changed.",
            ),
            Self::ShuttingDown => (
                http::StatusCode::SERVICE_UNAVAILABLE,
                "login_manager_shutting_down",
                "Server is shutting down and cannot start a login session.",
            ),
            Self::SpawnFailed(message) => (
                http::StatusCode::INTERNAL_SERVER_ERROR,
                "login_spawn_failed",
                message,
            ),
        }
    }
}

pub struct ProcessLoginRunner;

impl ProviderLoginRunner for ProcessLoginRunner {
    fn spawn_login(
        &self,
        ctx: &ProviderLoginStartContext,
    ) -> Result<ProviderLoginSpawned, ProviderLoginError> {
        if !ctx.spec.official_login_enabled {
            return Err(ProviderLoginError::Unsupported);
        }
        if ctx.spec.binary_name.trim().is_empty() {
            return Err(ProviderLoginError::SpawnFailed(
                "Login command executable is empty.",
            ));
        }
        let mut cmd = tokio::process::Command::new(&ctx.spec.binary_name);
        cmd.args(&ctx.spec.login_args)
            .current_dir(&ctx.spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in &ctx.spec.env_remove {
            cmd.env_remove(key);
        }
        for (key, value) in &ctx.spec.env {
            cmd.env(key, value);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        let child = cmd.spawn().map_err(|_| {
            ProviderLoginError::SpawnFailed("Failed to launch official CLI login process.")
        })?;
        let pgid = derive_safe_login_pgid(Some(&child), None);
        Ok(ProviderLoginSpawned {
            interaction: ctx.spec.interaction,
            verification_state: ProviderLoginVerificationState::NeedsLogin,
            device_user_code: None,
            pgid,
            child: Some(child),
        })
    }

    fn verify_after_exit(
        &self,
        _ctx: &ProviderLoginStartContext,
    ) -> Pin<Box<dyn Future<Output = ProviderLoginVerificationResult> + Send + '_>> {
        Box::pin(async {
            ProviderLoginVerificationResult {
                verified: false,
                verification_state: ProviderLoginVerificationState::Unverified,
                reason_code: Some("verification_required".to_owned()),
                message: Some(
                    "Official CLI exited; run account verification to confirm login.".to_owned(),
                ),
            }
        })
    }
}

pub fn derive_safe_login_pgid(
    child: Option<&tokio::process::Child>,
    reported_pgid: Option<u32>,
) -> Option<u32> {
    match child {
        Some(c) => {
            let child_pid = c.id()?;
            if !is_safe_child_pgid(child_pid) {
                return None;
            }
            if let Some(reported) = reported_pgid
                && reported != child_pid
            {
                return None;
            }
            Some(child_pid)
        }
        None => reported_pgid.filter(|&id| is_safe_child_pgid(id)),
    }
}

pub fn parse_login_command_request(
    body: &[u8],
) -> Result<ProviderLoginCommandRequest, &'static str> {
    let trimmed = body.trim_ascii();
    if trimmed.is_empty() {
        return Ok(ProviderLoginCommandRequest::CopyCommand { rebind: None });
    }
    serde_json::from_slice::<ProviderLoginCommandRequest>(trimmed)
        .map_err(|_| "Invalid login-command request payload.")
}

pub fn sanitize_response_for_actor(
    resp: ProviderLoginSessionResponse,
    actor: &str,
) -> ProviderLoginSessionResponse {
    sanitize_response_for_actor_with_device_code(resp, actor, false)
}

pub fn sanitize_response_for_actor_with_device_code(
    mut resp: ProviderLoginSessionResponse,
    actor: &str,
    allow_mobile_device_code: bool,
) -> ProviderLoginSessionResponse {
    let device_code_allowed = actor.starts_with("desktop_owner:")
        || actor.starts_with("ssh_attach:")
        || (allow_mobile_device_code
            && (actor == "mobile:standard" || actor.starts_with("mobile:standard:")));
    let awaiting_user = resp.state == ProviderLoginAttemptState::AwaitingUser;
    if !device_code_allowed
        || !awaiting_user
        || resp.interaction != ProviderLoginInteraction::DeviceCode
    {
        resp.device_user_code = None;
        resp.device_verification_url = None;
    } else {
        resp.device_user_code = resp
            .device_user_code
            .as_deref()
            .and_then(sanitize_device_user_code);
        resp.device_verification_url = resp
            .device_verification_url
            .as_deref()
            .and_then(sanitize_device_verification_url);
    }
    if !device_code_allowed || !awaiting_user {
        resp.authorization_url = None;
    }
    resp.message = resp.message.as_deref().and_then(sanitize_message);
    resp
}

fn authority_has_at_sign(raw_url: &str) -> bool {
    let Some((_, after_scheme)) = raw_url.split_once("://") else {
        return true;
    };
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    after_scheme[..authority_end].contains('@')
}

fn sanitize_device_verification_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control() || c == '\0')
        || authority_has_at_sign(trimmed)
    {
        return None;
    }
    let raw_path = extract_raw_path_before_parse(trimmed)?;
    if !is_safe_non_root_callback_path(raw_path) {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https"
        || !matches!(parsed.port(), None | Some(443))
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.host(), Some(url::Host::Domain(_)))
        || parsed.path() != raw_path
    {
        return None;
    }
    Some(parsed.as_str().to_owned())
}

fn sanitize_device_user_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > PROVIDER_LOGIN_MAX_DEVICE_CODE_LEN {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b' '))
    {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn sanitize_message(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control())
        .take(PROVIDER_LOGIN_MAX_MESSAGE_LEN)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn strip_ansi_escape_sequences(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    let mut prev_esc = false;
                    for next in chars.by_ref() {
                        if next == '\x07' || (prev_esc && next == '\\') {
                            break;
                        }
                        prev_esc = next == '\x1b';
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            continue;
        }
        out.push(ch);
    }
    out
}

fn strip_urls_from_diagnostic(raw: &str) -> String {
    let mut parts = Vec::new();
    for token in raw.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if lower.contains("http://") || lower.contains("https://") {
            parts.push("[url-omitted]");
        } else {
            parts.push(token);
        }
    }
    parts.join(" ")
}

fn sanitize_login_diagnostic_message(raw: &str) -> Option<String> {
    let no_ansi = strip_ansi_escape_sequences(raw);
    let no_urls = strip_urls_from_diagnostic(&no_ansi);
    let redacted = af_redact::redact_sensitive_text(&no_urls);
    sanitize_message(&redacted)
}

fn is_loopback_http_url(url: &str) -> bool {
    if url.contains('\\') {
        return false;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn slice_http_url_candidate(text: &str) -> &str {
    let end = text
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | ',' | ';' | '`')
        })
        .unwrap_or(text.len());
    text[..end].trim_end_matches('.')
}

fn detect_untrusted_http_url(cleaned: &str) -> bool {
    let lower = cleaned.to_ascii_lowercase();
    for (idx, _) in lower.match_indices("http://") {
        let candidate = slice_http_url_candidate(&cleaned[idx..]);
        if !is_loopback_http_url(candidate) {
            return true;
        }
    }
    false
}

pub fn extract_raw_path_before_parse(raw_url: &str) -> Option<&str> {
    let after_scheme = raw_url.split_once("://")?.1;
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let rest = &after_scheme[authority_end..];
    if !rest.starts_with('/') {
        return None;
    }
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    Some(&rest[..path_end])
}

pub fn is_safe_non_root_callback_path(path: &str) -> bool {
    if !path.starts_with('/') || path == "/" || path.starts_with("//") {
        return false;
    }
    if path.contains('\\') || path.chars().any(|c| c.is_control() || c == '\0') {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%5c") || lower.contains("%2f%2f") {
        return false;
    }
    !path.split('/').any(|seg| seg == "..")
}

fn is_allowed_origin_and_prefix(
    raw_url: &str,
    parsed: &url::Url,
    origins: &[(String, String)],
) -> bool {
    if origins.is_empty() || parsed.scheme() != "https" || authority_has_at_sign(raw_url) {
        return false;
    }
    if !matches!(parsed.port(), None | Some(443)) {
        return false;
    }
    let Some(raw_path) = extract_raw_path_before_parse(raw_url) else {
        return false;
    };
    if !is_safe_non_root_callback_path(raw_path) || raw_path != parsed.path() {
        return false;
    }
    let Some(url::Host::Domain(host)) = parsed.host() else {
        return false;
    };
    let path = parsed.path();
    origins.iter().any(|(allowed_host, prefix)| {
        let norm_prefix = prefix.trim_end_matches('/');
        let path_matches = if norm_prefix.is_empty() {
            false
        } else if prefix.ends_with('/') {
            path == norm_prefix || path.starts_with(prefix)
        } else {
            path == norm_prefix || path == format!("{norm_prefix}/")
        };
        host.eq_ignore_ascii_case(allowed_host) && path_matches
    })
}

fn is_allowed_oauth_authorize_url(
    raw_url: &str,
    parsed: &url::Url,
    allowed_oauth_origins: &[(String, String)],
) -> bool {
    is_allowed_origin_and_prefix(raw_url, parsed, allowed_oauth_origins)
}

fn is_allowed_device_verification_url(
    raw_url: &str,
    parsed: &url::Url,
    allowed_device_verification_origins: &[(String, String)],
) -> bool {
    if parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
    {
        is_allowed_origin_and_prefix(raw_url, parsed, allowed_device_verification_origins)
    } else {
        false
    }
}

fn parse_loopback_listener_parts(candidate: &str) -> Option<(u16, String)> {
    if candidate.contains('\\') || candidate.chars().any(|c| c.is_control() || c == '\0') {
        return None;
    }
    let raw_path = extract_raw_path_before_parse(candidate)?;
    if !is_safe_non_root_callback_path(raw_path) {
        return None;
    }
    let parsed = url::Url::parse(candidate).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let is_loopback_host = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.octets() == [127, 0, 0, 1],
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        _ => false,
    };
    if !is_loopback_host {
        return None;
    }
    let port = parsed.port().filter(|&p| p > 0)?;
    let path = parsed.path();
    if path != raw_path || !is_safe_non_root_callback_path(path) {
        return None;
    }
    Some((port, path.to_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OAuthRedirectTarget {
    authorization_url: String,
    port: u16,
    path: String,
    expected_oauth_state: Option<String>,
}

const MAX_OAUTH_STATE_LEN: usize = 1024;

fn extract_single_oauth_state(parsed: &url::Url) -> Result<Option<String>, ()> {
    let mut found: Option<String> = None;
    for (k, v) in parsed.query_pairs() {
        if k == "state" {
            if found.is_some() {
                return Err(());
            }
            let val = v.into_owned();
            if val.is_empty()
                || val.len() > MAX_OAUTH_STATE_LEN
                || val.chars().any(|c| c.is_control() || c == '\0')
            {
                return Err(());
            }
            found = Some(val);
        }
    }
    Ok(found)
}

fn extract_oauth_redirect_from_line(
    cleaned: &str,
    allowed_oauth_origins: &[(String, String)],
) -> Option<OAuthRedirectTarget> {
    let lower = cleaned.to_ascii_lowercase();
    for (idx, _) in lower.match_indices("https://") {
        let candidate = slice_http_url_candidate(&cleaned[idx..]);
        if candidate.contains('\\')
            || candidate.chars().any(|c| c.is_control() || c == '\0')
            || authority_has_at_sign(candidate)
        {
            continue;
        }
        if let Ok(parsed) = url::Url::parse(candidate)
            && parsed.scheme() == "https"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && is_allowed_oauth_authorize_url(candidate, &parsed, allowed_oauth_origins)
        {
            let Ok(expected_oauth_state) = extract_single_oauth_state(&parsed) else {
                continue;
            };
            for (k, v) in parsed.query_pairs() {
                if (k == "redirect_uri" || k == "callback_url")
                    && let Some((port, path)) = parse_loopback_listener_parts(&v)
                {
                    return Some(OAuthRedirectTarget {
                        authorization_url: parsed.as_str().to_owned(),
                        port,
                        path,
                        expected_oauth_state,
                    });
                }
            }
        }
    }
    None
}

fn extract_device_verification_url_from_line(
    cleaned: &str,
    allowed_oauth_origins: &[(String, String)],
    allowed_device_verification_origins: &[(String, String)],
    fail_on_unknown_https: bool,
) -> (Option<String>, bool) {
    if allowed_device_verification_origins.is_empty() {
        return (None, false);
    }
    let lower = cleaned.to_ascii_lowercase();
    let mut verified_url = None;
    let mut bad_url = false;
    for (idx, _) in lower.match_indices("https://") {
        let candidate = slice_http_url_candidate(&cleaned[idx..]);
        if candidate.contains('\\')
            || candidate.chars().any(|c| c.is_control() || c == '\0')
            || authority_has_at_sign(candidate)
        {
            if fail_on_unknown_https {
                bad_url = true;
            }
            continue;
        }
        let Ok(parsed) = url::Url::parse(candidate) else {
            if fail_on_unknown_https {
                bad_url = true;
            }
            continue;
        };
        if parsed.username().is_empty()
            && parsed.password().is_none()
            && is_allowed_oauth_authorize_url(candidate, &parsed, allowed_oauth_origins)
        {
            continue;
        }
        if is_allowed_device_verification_url(
            candidate,
            &parsed,
            allowed_device_verification_origins,
        ) {
            if verified_url.is_none() {
                verified_url = Some(parsed.as_str().to_owned());
            }
        } else if fail_on_unknown_https {
            bad_url = true;
        }
    }
    if bad_url {
        (None, true)
    } else {
        (verified_url, false)
    }
}

fn is_device_code_prompt_cue(line: &str) -> bool {
    let lower = strip_urls_from_diagnostic(line).to_ascii_lowercase();
    if lower.contains("error") || lower.contains("failed") || lower.contains("exit code") {
        return false;
    }
    [
        "one-time code",
        "enter this code",
        "enter code",
        "verification code",
        "device code",
        "user code",
        "following code",
        "code below",
    ]
    .iter()
    .any(|cue| lower.contains(cue))
}

fn extract_standalone_device_user_code(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !(7..=16).contains(&trimmed.len()) {
        return None;
    }
    if af_redact::contains_known_plaintext_secret_prefix(trimmed) {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('-').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    if !parts.iter().all(|seg| {
        (3..=8).contains(&seg.len())
            && seg
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    }) {
        return None;
    }
    sanitize_device_user_code(trimmed)
}

fn has_diagnostic_code_prefix(lower_before: &str) -> bool {
    if let Some(prev_ch) = lower_before.chars().next_back()
        && !prev_ch.is_whitespace()
    {
        return true;
    }
    let trimmed = lower_before.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    let prev_word = trimmed
        .rsplit(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | '[' | '{' | ':' | '|'))
        .next()
        .unwrap_or("");
    matches!(
        prev_word,
        "error"
            | "exit"
            | "status"
            | "reason"
            | "return"
            | "err"
            | "http"
            | "response"
            | "result"
            | "failure"
            | "fault"
    )
}

fn extract_device_user_code_from_line(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("http://") || lower.contains("https://") {
        return None;
    }
    if af_redact::contains_known_plaintext_secret_prefix(line) {
        return None;
    }
    let explicit_prefixes = [
        "user code:",
        "device code:",
        "one-time code:",
        "enter code:",
    ];
    let rest = explicit_prefixes
        .iter()
        .find_map(|prefix| {
            let pos = lower.find(prefix)?;
            Some(line[pos + prefix.len()..].trim())
        })
        .or_else(|| {
            lower.match_indices("code:").find_map(|(pos, _)| {
                if has_diagnostic_code_prefix(&lower[..pos]) {
                    None
                } else {
                    Some(line[pos + "code:".len()..].trim())
                }
            })
        })?;
    let candidate = rest
        .split_whitespace()
        .next()?
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | ';' | ')' | ']'));
    if !(4..=32).contains(&candidate.len()) {
        return None;
    }
    if !candidate
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    if !candidate.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    if af_redact::contains_known_plaintext_secret_prefix(candidate) {
        return None;
    }
    sanitize_device_user_code(candidate)
}

const LOGIN_SCAN_LINE_CAP: usize = 1024;
const LOGIN_SCAN_OVERLAP_BYTES: usize = 512;

fn tail_from_char_boundary(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut start = text.len() - max_bytes;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

struct ScannedLoginLine {
    device_code: Option<String>,
    device_verification_url: Option<String>,
    oauth_redirect: Option<OAuthRedirectTarget>,
    untrusted_url_detected: bool,
}

impl ScannedLoginLine {
    fn is_interesting(&self) -> bool {
        self.device_code.is_some()
            || self.device_verification_url.is_some()
            || self.oauth_redirect.is_some()
    }
}

struct OutputScanState {
    buf: Vec<u8>,
    truncated: bool,
    pending_line: String,
    line_overflowed: bool,
    untrusted_url_detected: bool,
    standalone_code_lines_remaining: u8,
    device_code_mode: bool,
    allowed_oauth_origins: Vec<(String, String)>,
    allowed_device_verification_origins: Vec<(String, String)>,
}

impl OutputScanState {
    fn new(
        allowed_oauth_origins: Vec<(String, String)>,
        allowed_device_verification_origins: Vec<(String, String)>,
        device_code_mode: bool,
    ) -> Self {
        Self {
            buf: Vec::new(),
            truncated: false,
            pending_line: String::new(),
            line_overflowed: false,
            untrusted_url_detected: false,
            standalone_code_lines_remaining: 0,
            device_code_mode,
            allowed_oauth_origins,
            allowed_device_verification_origins,
        }
    }

    fn push_bytes(&mut self, chunk: &[u8]) -> ScannedLoginLine {
        if self.buf.len() < PROVIDER_LOGIN_MAX_OUTPUT_BYTES {
            let room = PROVIDER_LOGIN_MAX_OUTPUT_BYTES - self.buf.len();
            let take = chunk.len().min(room);
            self.buf.extend_from_slice(&chunk[..take]);
            if take < chunk.len() {
                self.truncated = true;
            }
        } else {
            self.truncated = true;
        }
        let text = String::from_utf8_lossy(chunk);
        let mut device_code = None;
        let mut device_verification_url = None;
        let mut oauth_redirect = None;
        for ch in text.chars() {
            if matches!(ch, '\n' | '\r') {
                let flushed = self.flush_line();
                if device_code.is_none() {
                    device_code = flushed.device_code;
                }
                if device_verification_url.is_none() {
                    device_verification_url = flushed.device_verification_url;
                }
                if flushed.oauth_redirect.is_some() {
                    oauth_redirect = flushed.oauth_redirect;
                }
                if flushed.untrusted_url_detected {
                    self.untrusted_url_detected = true;
                }
            } else {
                self.pending_line.push(ch);
                if self.pending_line.len() >= LOGIN_SCAN_LINE_CAP {
                    let cleaned = strip_ansi_escape_sequences(&self.pending_line);
                    if detect_untrusted_http_url(&cleaned) {
                        self.untrusted_url_detected = true;
                    }
                    if self.device_code_mode
                        && extract_device_verification_url_from_line(
                            &cleaned,
                            &self.allowed_oauth_origins,
                            &self.allowed_device_verification_origins,
                            true,
                        )
                        .1
                    {
                        self.untrusted_url_detected = true;
                    }
                    self.line_overflowed = true;
                    self.pending_line =
                        tail_from_char_boundary(&self.pending_line, LOGIN_SCAN_OVERLAP_BYTES);
                }
            }
        }
        ScannedLoginLine {
            device_code,
            device_verification_url,
            oauth_redirect,
            untrusted_url_detected: self.untrusted_url_detected,
        }
    }

    fn finish(&mut self) -> (ScannedLoginLine, String) {
        let mut flushed = self.flush_line();
        if flushed.untrusted_url_detected {
            self.untrusted_url_detected = true;
        }
        flushed.untrusted_url_detected = self.untrusted_url_detected;
        let captured = String::from_utf8_lossy(&self.buf).into_owned();
        (flushed, captured)
    }

    fn flush_line(&mut self) -> ScannedLoginLine {
        let overflowed = std::mem::take(&mut self.line_overflowed);
        if self.pending_line.is_empty() {
            return ScannedLoginLine {
                device_code: None,
                device_verification_url: None,
                oauth_redirect: None,
                untrusted_url_detected: false,
            };
        }
        let raw = std::mem::take(&mut self.pending_line);
        let cleaned = strip_ansi_escape_sequences(&raw);
        let trimmed = cleaned.trim();
        let bad_http = detect_untrusted_http_url(&cleaned);
        let (raw_device_url, bad_https) = if bad_http {
            (None, false)
        } else {
            extract_device_verification_url_from_line(
                &cleaned,
                &self.allowed_oauth_origins,
                &self.allowed_device_verification_origins,
                self.device_code_mode,
            )
        };
        let device_verification_url = if overflowed || bad_http || bad_https {
            None
        } else {
            raw_device_url
        };
        let bad_url = bad_http || bad_https;
        let oauth_redirect = if bad_url || overflowed {
            None
        } else {
            extract_oauth_redirect_from_line(&cleaned, &self.allowed_oauth_origins)
        };
        let mut code = if bad_url || overflowed {
            None
        } else {
            extract_device_user_code_from_line(&cleaned)
        };
        if !bad_url && !overflowed {
            if code.is_some() {
                self.standalone_code_lines_remaining = 0;
            } else if self.standalone_code_lines_remaining > 0 {
                if !trimmed.is_empty() {
                    if let Some(standalone) = extract_standalone_device_user_code(trimmed) {
                        code = Some(standalone);
                        self.standalone_code_lines_remaining = 0;
                    } else if is_device_code_prompt_cue(trimmed) {
                        self.standalone_code_lines_remaining = 4;
                    } else {
                        self.standalone_code_lines_remaining =
                            self.standalone_code_lines_remaining.saturating_sub(1);
                    }
                }
            } else if is_device_code_prompt_cue(trimmed) {
                self.standalone_code_lines_remaining = 4;
            }
        }
        ScannedLoginLine {
            device_code: code,
            device_verification_url,
            oauth_redirect,
            untrusted_url_detected: bad_url,
        }
    }
}

fn apply_scanned_login_metadata(rec: &mut AttemptRecord, scanned: ScannedLoginLine) {
    if rec.state.is_terminal() || rec.state != ProviderLoginAttemptState::AwaitingUser {
        return;
    }
    if let Some(target) = scanned.oauth_redirect {
        let can_set_listener = rec.assigned_loopback_port.is_none()
            || rec
                .assigned_loopback_path
                .as_deref()
                .is_none_or(|p| p == "/");
        if can_set_listener {
            rec.assigned_loopback_port = Some(target.port);
            rec.assigned_loopback_path = Some(target.path);
            rec.authorization_url = Some(target.authorization_url);
            rec.expected_oauth_state = target.expected_oauth_state;
        }
    }
    if let Some(url) = scanned.device_verification_url
        && rec.device_verification_url.is_none()
    {
        rec.device_verification_url = Some(url);
    }
    if let Some(code) = scanned.device_code
        && rec.device_user_code.is_none()
    {
        rec.interaction = ProviderLoginInteraction::DeviceCode;
        rec.device_user_code = Some(code);
    }
}

fn spawn_bounded_output_reader<R>(
    mut reader: R,
    inner: Arc<Mutex<ManagerInner>>,
    attempt_id: String,
    untrusted_tx: watch::Sender<bool>,
    allowed_oauth_origins: Vec<(String, String)>,
    allowed_device_verification_origins: Vec<(String, String)>,
    device_code_mode: bool,
) -> tokio::task::JoinHandle<String>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    use tokio::io::AsyncReadExt;

    tokio::spawn(async move {
        let mut chunk = [0_u8; 2048];
        let mut scanner = OutputScanState::new(
            allowed_oauth_origins,
            allowed_device_verification_origins,
            device_code_mode,
        );
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let scanned = scanner.push_bytes(&chunk[..n]);
                    if scanned.untrusted_url_detected {
                        untrusted_tx.send_replace(true);
                    } else if scanned.is_interesting() {
                        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(rec) = guard.attempts.get_mut(&attempt_id) {
                            apply_scanned_login_metadata(rec, scanned);
                        }
                    }
                }
            }
        }
        let (scanned, captured) = scanner.finish();
        if scanned.untrusted_url_detected {
            untrusted_tx.send_replace(true);
        } else if scanned.is_interesting() {
            let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = guard.attempts.get_mut(&attempt_id) {
                apply_scanned_login_metadata(rec, scanned);
            }
        }
        captured
    })
}

async fn wait_for_untrusted_output(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
    std::future::pending::<()>().await;
}

fn abort_output_readers(
    stdout_task: &mut Option<tokio::task::JoinHandle<String>>,
    stderr_task: &mut Option<tokio::task::JoinHandle<String>>,
) {
    if let Some(task) = stdout_task.take() {
        task.abort();
    }
    if let Some(task) = stderr_task.take() {
        task.abort();
    }
}

async fn collect_output_readers(
    stdout_task: &mut Option<tokio::task::JoinHandle<String>>,
    stderr_task: &mut Option<tokio::task::JoinHandle<String>>,
    grace: Duration,
) -> (String, String) {
    let deadline = tokio::time::Instant::now() + grace;
    let take_one = |task: Option<tokio::task::JoinHandle<String>>| async move {
        let Some(mut handle) = task else {
            return String::new();
        };
        match tokio::time::timeout_at(deadline, &mut handle).await {
            Ok(Ok(text)) => text,
            Ok(Err(_)) => String::new(),
            Err(_) => {
                handle.abort();
                String::new()
            }
        }
    };
    tokio::join!(take_one(stdout_task.take()), take_one(stderr_task.take()))
}

async fn reap_login_child(
    child: &mut Option<tokio::process::Child>,
    pgid: Option<u32>,
    reap_grace: Duration,
) {
    if let (Some(mut c), Some(pgid)) = (child.take(), pgid) {
        reap_held_process_group(&mut c, pgid, reap_grace).await;
    } else if let Some(mut c) = child.take() {
        let _ = c.kill().await;
        let _ = c.wait().await;
    } else if let Some(pgid) = pgid {
        reap_child_process_group(Some(pgid), reap_grace).await;
    }
}

fn format_expiry(ttl: Duration) -> String {
    let millis = ttl.as_millis().min(i64::MAX as u128) as i64;
    (Utc::now() + chrono::Duration::milliseconds(millis)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct RequestDedupKey {
    owner_session: String,
    account_id: String,
    auth_generation: u64,
    provider_id: String,
    profile_dir: Option<PathBuf>,
    request_id: String,
}

struct ReapWaitHandle {
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<bool>,
    has_watcher: bool,
    fallback_pgid: Option<u32>,
}

struct AttemptRecord {
    attempt_id: String,
    account_id: String,
    provider_id: String,
    profile_dir: Option<PathBuf>,
    owner_session: String,
    request_id: String,
    auth_generation: u64,
    state: ProviderLoginAttemptState,
    interaction: ProviderLoginInteraction,
    verification_state: ProviderLoginVerificationState,
    expires_at: String,
    deadline: Instant,
    device_user_code: Option<String>,
    device_verification_url: Option<String>,
    authorization_url: Option<String>,
    assigned_loopback_port: Option<u16>,
    assigned_loopback_path: Option<String>,
    expected_oauth_state: Option<String>,
    callback_relay_in_flight: bool,
    callback_relay_completed: bool,
    allow_device_code: bool,
    reason_code: Option<String>,
    message: Option<String>,
    recheck_required: Option<bool>,
    pgid: Option<u32>,
    has_watcher: bool,
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<bool>,
    generation_reader: Option<AuthGenerationReader>,
    completed_order: u64,
}

impl AttemptRecord {
    fn to_response(&self, deduplicated: Option<bool>) -> ProviderLoginSessionResponse {
        ProviderLoginSessionResponse {
            attempt_id: self.attempt_id.clone(),
            account_id: self.account_id.clone(),
            state: self.state,
            interaction: self.interaction,
            expires_at: self.expires_at.clone(),
            verification_state: self.verification_state,
            request_id: Some(self.request_id.clone()),
            auth_generation: Some(self.auth_generation),
            device_user_code: self.device_user_code.clone(),
            device_verification_url: self.device_verification_url.clone(),
            authorization_url: self.authorization_url.clone(),
            reason_code: self.reason_code.clone(),
            message: self.message.clone(),
            deduplicated,
            recheck_required: self.recheck_required,
        }
    }

    fn transition_to(&mut self, next: ProviderLoginAttemptState) -> bool {
        if self.state.can_transition_to(next) {
            self.state = next;
            true
        } else {
            false
        }
    }
}

struct DoneSignalGuard {
    done_tx: watch::Sender<bool>,
}

impl Drop for DoneSignalGuard {
    fn drop(&mut self) {
        self.done_tx.send_replace(true);
    }
}

struct ManagerInner {
    attempts: HashMap<String, AttemptRecord>,
    by_request_id: HashMap<RequestDedupKey, String>,
    active_by_account: HashMap<String, String>,
    terminal_order_seq: u64,
    shutting_down: bool,
}

impl ManagerInner {
    fn new() -> Self {
        Self {
            attempts: HashMap::new(),
            by_request_id: HashMap::new(),
            active_by_account: HashMap::new(),
            terminal_order_seq: 0,
            shutting_down: false,
        }
    }

    fn mark_terminal(
        &mut self,
        attempt_id: &str,
        next_state: ProviderLoginAttemptState,
        reason_code: Option<String>,
        message: Option<String>,
        recheck_required: Option<bool>,
    ) -> Option<ReapWaitHandle> {
        let record = self.attempts.get_mut(attempt_id)?;
        if !record.transition_to(next_state) {
            return None;
        }
        record.device_user_code = None;
        record.device_verification_url = None;
        record.authorization_url = None;
        record.expected_oauth_state = None;
        record.reason_code = reason_code;
        record.message = message;
        record.recheck_required = recheck_required;
        self.terminal_order_seq = self.terminal_order_seq.saturating_add(1);
        record.completed_order = self.terminal_order_seq;
        let account_id = record.account_id.clone();
        let has_watcher = record.has_watcher;
        let fallback_pgid = if has_watcher {
            None
        } else {
            record.pgid.take().filter(|&id| is_safe_child_pgid(id))
        };
        let cancel_tx = record.cancel_tx.clone();
        let done_rx = record.done_rx.clone();
        cancel_tx.send_replace(true);
        if self.active_by_account.get(&account_id).map(String::as_str) == Some(attempt_id) {
            self.active_by_account.remove(&account_id);
        }
        self.prune_terminal_records();
        Some(ReapWaitHandle {
            cancel_tx,
            done_rx,
            has_watcher,
            fallback_pgid,
        })
    }

    fn remove_failed_before_running(&mut self, attempt_id: &str, dedup_key: &RequestDedupKey) {
        if self
            .by_request_id
            .get(dedup_key)
            .is_some_and(|existing| existing == attempt_id)
        {
            self.by_request_id.remove(dedup_key);
        }
        if let Some(rec) = self.attempts.get(attempt_id) {
            let account_id = rec.account_id.clone();
            if self.active_by_account.get(&account_id).map(String::as_str) == Some(attempt_id) {
                self.active_by_account.remove(&account_id);
            }
        }
    }

    fn sweep_expired(&mut self, now: Instant) -> Vec<ReapWaitHandle> {
        let expired_ids: Vec<String> = self
            .active_by_account
            .values()
            .filter(|id| {
                self.attempts
                    .get(id.as_str())
                    .is_some_and(|rec| !rec.state.is_terminal() && now >= rec.deadline)
            })
            .cloned()
            .collect();
        let mut to_reap = Vec::with_capacity(expired_ids.len());
        for attempt_id in expired_ids {
            if let Some(handle) = self.mark_terminal(
                &attempt_id,
                ProviderLoginAttemptState::Expired,
                Some("login_expired".to_owned()),
                Some("Login session expired. Recheck account status before retrying.".to_owned()),
                Some(true),
            ) {
                to_reap.push(handle);
            }
        }
        to_reap
    }

    fn prune_terminal_records(&mut self) {
        let terminal_count = self
            .attempts
            .values()
            .filter(|rec| rec.state.is_terminal())
            .count();
        if terminal_count <= PROVIDER_LOGIN_MAX_TERMINAL_RECORDS {
            return;
        }
        let mut terminals: Vec<(u64, String)> = self
            .attempts
            .values()
            .filter(|rec| rec.state.is_terminal())
            .map(|rec| (rec.completed_order, rec.attempt_id.clone()))
            .collect();
        terminals.sort_by_key(|(order, _)| *order);
        let drop_count = terminal_count - PROVIDER_LOGIN_MAX_TERMINAL_RECORDS;
        let drop_ids: HashSet<String> = terminals
            .into_iter()
            .take(drop_count)
            .map(|(_, id)| id)
            .collect();
        for id in &drop_ids {
            self.attempts.remove(id);
        }
        self.by_request_id.retain(|_, id| !drop_ids.contains(id));
    }
}

async fn wait_for_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    if *cancel_rx.borrow() {
        return;
    }
    while cancel_rx.changed().await.is_ok() {
        if *cancel_rx.borrow() {
            return;
        }
    }
}

async fn wait_for_reap_done(done_rx: &mut watch::Receiver<bool>) {
    if *done_rx.borrow() {
        return;
    }
    while done_rx.changed().await.is_ok() {
        if *done_rx.borrow() {
            return;
        }
    }
}

async fn read_auth_generation(reader: &AuthGenerationReader) -> Option<u64> {
    let reader = Arc::clone(reader);
    tokio::task::spawn_blocking(move || reader())
        .await
        .ok()
        .flatten()
}

pub struct ProviderLoginSessionManager {
    inner: Arc<Mutex<ManagerInner>>,
    runner: Arc<dyn ProviderLoginRunner>,
    ttl: Duration,
    reap_grace: Duration,
    poll_interval_ms: u64,
}

impl Default for ProviderLoginSessionManager {
    fn default() -> Self {
        Self::new(
            Arc::new(ProcessLoginRunner),
            Duration::from_secs(PROVIDER_LOGIN_DEFAULT_TTL_SECS),
            PROVIDER_LOGIN_DEFAULT_REAP_GRACE,
            PROVIDER_LOGIN_DEFAULT_POLL_INTERVAL_MS,
        )
    }
}

impl ProviderLoginSessionManager {
    pub fn new(
        runner: Arc<dyn ProviderLoginRunner>,
        ttl: Duration,
        reap_grace: Duration,
        poll_interval_ms: u64,
    ) -> Self {
        let bounded_poll = poll_interval_ms.clamp(
            PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS,
            PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS,
        );
        Self {
            inner: Arc::new(Mutex::new(ManagerInner::new())),
            runner,
            ttl,
            reap_grace,
            poll_interval_ms: bounded_poll,
        }
    }

    pub const fn poll_interval_ms(&self) -> u64 {
        self.poll_interval_ms
    }

    pub fn begin_loopback_callback_relay(
        &self,
        attempt_id: &str,
        owner_session: &str,
    ) -> Result<ActiveLoopbackSession, ProviderLoginError> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let _ = inner.sweep_expired(now);
        let rec = inner
            .attempts
            .get_mut(attempt_id)
            .ok_or(ProviderLoginError::NotFound)?;
        if rec.owner_session != owner_session {
            return Err(ProviderLoginError::Forbidden);
        }
        if rec.state != ProviderLoginAttemptState::AwaitingUser {
            return Err(ProviderLoginError::Conflict("login_session_not_active"));
        }
        let assigned_port =
            rec.assigned_loopback_port
                .filter(|&p| p > 0)
                .ok_or(ProviderLoginError::Conflict(
                    "callback_listener_unavailable",
                ))?;
        let assigned_path = rec
            .assigned_loopback_path
            .as_deref()
            .filter(|p| is_safe_non_root_callback_path(p))
            .map(ToOwned::to_owned)
            .ok_or(ProviderLoginError::Conflict(
                "callback_listener_unavailable",
            ))?;
        if rec.callback_relay_in_flight {
            return Err(ProviderLoginError::Conflict("callback_relay_in_progress"));
        }
        if rec.callback_relay_completed {
            return Err(ProviderLoginError::Conflict("callback_already_relayed"));
        }
        rec.callback_relay_in_flight = true;
        Ok(ActiveLoopbackSession {
            attempt_id: rec.attempt_id.clone(),
            account_id: rec.account_id.clone(),
            provider_id: rec.provider_id.clone(),
            profile_dir: rec.profile_dir.clone(),
            owner_session: rec.owner_session.clone(),
            auth_generation: rec.auth_generation,
            assigned_port,
            assigned_path,
            expected_oauth_state: rec.expected_oauth_state.clone(),
        })
    }

    pub fn finish_loopback_callback_relay(&self, attempt_id: &str, accepted: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rec) = inner.attempts.get_mut(attempt_id) {
            rec.callback_relay_in_flight = false;
            if accepted {
                rec.callback_relay_completed = true;
            }
        }
    }

    pub fn is_awaiting_user_for_relay(
        &self,
        attempt_id: &str,
        owner_session: &str,
        expected_generation: u64,
    ) -> Result<(), ProviderLoginError> {
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let _ = inner.sweep_expired(now);
        let rec = inner
            .attempts
            .get(attempt_id)
            .ok_or(ProviderLoginError::NotFound)?;
        if rec.owner_session != owner_session {
            return Err(ProviderLoginError::Forbidden);
        }
        if rec.auth_generation != expected_generation {
            return Err(ProviderLoginError::StaleAttempt);
        }
        if rec.state != ProviderLoginAttemptState::AwaitingUser {
            return Err(ProviderLoginError::Conflict("login_session_not_active"));
        }
        Ok(())
    }

    pub async fn cancel_stale_for_relay(
        &self,
        attempt_id: &str,
        owner_session: &str,
        reason: &str,
        message: &str,
    ) {
        let reap_target = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            match inner.attempts.get(attempt_id) {
                Some(rec) if rec.owner_session == owner_session && !rec.state.is_terminal() => {
                    inner.mark_terminal(
                        attempt_id,
                        ProviderLoginAttemptState::Cancelled,
                        Some(reason.to_owned()),
                        Some(message.to_owned()),
                        Some(true),
                    )
                }
                _ => None,
            }
        };
        if let Some(handle) = reap_target {
            self.wait_single_reap(handle).await;
        }
    }

    pub async fn start(
        &self,
        ctx: ProviderLoginStartContext,
        request_id: String,
        generation_reader: Option<AuthGenerationReader>,
    ) -> Result<ProviderLoginSessionResponse, ProviderLoginError> {
        self.start_with_options(
            ctx,
            request_id,
            ProviderLoginStartOptions {
                generation_reader,
                before_new_spawn: None,
                verify_after_exit: None,
                allow_mobile_device_code: false,
            },
        )
        .await
    }

    pub async fn start_with_options(
        &self,
        mut ctx: ProviderLoginStartContext,
        request_id: String,
        options: ProviderLoginStartOptions,
    ) -> Result<ProviderLoginSessionResponse, ProviderLoginError> {
        let ProviderLoginStartOptions {
            generation_reader,
            before_new_spawn,
            verify_after_exit,
            allow_mobile_device_code,
        } = options;
        let now = Instant::now();
        let (expired_reaps, stale_reap, placeholder_or_done) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let expired = inner.sweep_expired(now);
            if inner.shutting_down {
                (expired, None, Err(ProviderLoginError::ShuttingDown))
            } else if !ctx.spec.official_login_enabled {
                (expired, None, Err(ProviderLoginError::Unsupported))
            } else {
                let dedup_key = RequestDedupKey {
                    owner_session: ctx.owner_session.clone(),
                    account_id: ctx.account_id.clone(),
                    auth_generation: ctx.auth_generation,
                    provider_id: ctx.spec.provider_id.clone(),
                    profile_dir: ctx.profile_dir.clone(),
                    request_id: request_id.clone(),
                };
                if let Some(existing_id) = inner.by_request_id.get(&dedup_key).cloned()
                    && let Some(existing) = inner.attempts.get(&existing_id)
                {
                    let resp = sanitize_response_for_actor_with_device_code(
                        existing.to_response(Some(true)),
                        &ctx.owner_session,
                        existing.allow_device_code,
                    );
                    (expired, None, Ok(Err(resp)))
                } else {
                    let mut stale_to_reap = None;
                    let mut early_done = None;
                    if let Some(active_id) = inner.active_by_account.get(&ctx.account_id).cloned()
                        && let Some(active) = inner.attempts.get(&active_id)
                        && !active.state.is_terminal()
                    {
                        if active.auth_generation != ctx.auth_generation
                            || active.provider_id != ctx.spec.provider_id
                            || active.profile_dir != ctx.profile_dir
                        {
                            let (reason, msg) = if active.auth_generation != ctx.auth_generation {
                                (
                                    "auth_generation_changed",
                                    "Previous login attempt was superseded by a new auth generation.",
                                )
                            } else {
                                (
                                    "profile_dir_changed",
                                    "Previous login attempt was superseded by an account binding change.",
                                )
                            };
                            stale_to_reap = inner.mark_terminal(
                                &active_id,
                                ProviderLoginAttemptState::Cancelled,
                                Some(reason.to_owned()),
                                Some(msg.to_owned()),
                                Some(true),
                            );
                        } else if active.owner_session != ctx.owner_session {
                            early_done = Some(Err(ProviderLoginError::Conflict(
                                "login_already_in_progress",
                            )));
                        } else {
                            let resp = sanitize_response_for_actor_with_device_code(
                                active.to_response(Some(true)),
                                &ctx.owner_session,
                                active.allow_device_code,
                            );
                            early_done = Some(Ok(Err(resp)));
                        }
                    }
                    if let Some(done) = early_done {
                        (expired, stale_to_reap, done)
                    } else {
                        let attempt_id = format!("att-{}", Uuid::new_v4().simple());
                        let (cancel_tx, cancel_rx) = watch::channel(false);
                        let (done_tx, done_rx) = watch::channel(false);
                        let record = AttemptRecord {
                            attempt_id: attempt_id.clone(),
                            account_id: ctx.account_id.clone(),
                            provider_id: ctx.spec.provider_id.clone(),
                            profile_dir: ctx.profile_dir.clone(),
                            owner_session: ctx.owner_session.clone(),
                            request_id: request_id.clone(),
                            auth_generation: ctx.auth_generation,
                            state: ProviderLoginAttemptState::Starting,
                            interaction: ctx.spec.interaction,
                            verification_state: ProviderLoginVerificationState::Unverified,
                            expires_at: format_expiry(self.ttl),
                            deadline: now + self.ttl,
                            device_user_code: None,
                            device_verification_url: None,
                            authorization_url: None,
                            assigned_loopback_port: None,
                            assigned_loopback_path: None,
                            expected_oauth_state: None,
                            callback_relay_in_flight: false,
                            callback_relay_completed: false,
                            allow_device_code: allow_mobile_device_code,
                            reason_code: None,
                            message: None,
                            recheck_required: None,
                            pgid: None,
                            has_watcher: false,
                            cancel_tx,
                            done_rx,
                            generation_reader,
                            completed_order: 0,
                        };
                        inner
                            .by_request_id
                            .insert(dedup_key.clone(), attempt_id.clone());
                        inner
                            .active_by_account
                            .insert(ctx.account_id.clone(), attempt_id.clone());
                        inner.attempts.insert(attempt_id.clone(), record);
                        (
                            expired,
                            stale_to_reap,
                            Ok(Ok((attempt_id, dedup_key, cancel_rx, done_tx))),
                        )
                    }
                }
            }
        };

        self.wait_reap_batch(expired_reaps).await;
        if let Some(handle) = stale_reap {
            self.wait_single_reap(handle).await;
        }

        let (attempt_id, mut dedup_key, cancel_rx, done_tx) = match placeholder_or_done {
            Ok(Ok(p)) => p,
            Ok(Err(resp)) => return Ok(resp),
            Err(err) => return Err(err),
        };

        if let Some(hook) = before_new_spawn {
            match hook().await {
                Ok(new_gen) => {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if inner.shutting_down
                        || inner
                            .attempts
                            .get(&attempt_id)
                            .is_none_or(|rec| rec.state.is_terminal())
                    {
                        inner.remove_failed_before_running(&attempt_id, &dedup_key);
                        done_tx.send_replace(true);
                        return Err(ProviderLoginError::ShuttingDown);
                    }
                    let old_key = dedup_key.clone();
                    dedup_key.auth_generation = new_gen;
                    ctx.auth_generation = new_gen;
                    if inner
                        .by_request_id
                        .get(&old_key)
                        .is_some_and(|existing| existing == &attempt_id)
                    {
                        inner.by_request_id.remove(&old_key);
                    }
                    inner
                        .by_request_id
                        .insert(dedup_key.clone(), attempt_id.clone());
                    if let Some(rec) = inner.attempts.get_mut(&attempt_id) {
                        rec.auth_generation = new_gen;
                    }
                }
                Err(err) => {
                    let (_, _, msg) = err.status_and_code();
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.remove_failed_before_running(&attempt_id, &dedup_key);
                    let _ = inner.mark_terminal(
                        &attempt_id,
                        ProviderLoginAttemptState::Failed,
                        Some("login_rebind_failed".to_owned()),
                        Some(msg.to_owned()),
                        Some(true),
                    );
                    done_tx.send_replace(true);
                    return Err(err);
                }
            }
        }

        let spawned = match self.runner.spawn_login(&ctx) {
            Ok(spawned) => spawned,
            Err(err) => {
                let (_, _, msg) = err.status_and_code();
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.remove_failed_before_running(&attempt_id, &dedup_key);
                let _ = inner.mark_terminal(
                    &attempt_id,
                    ProviderLoginAttemptState::Failed,
                    Some("login_spawn_failed".to_owned()),
                    Some(msg.to_owned()),
                    Some(true),
                );
                done_tx.send_replace(true);
                return Err(err);
            }
        };

        let safe_pgid = derive_safe_login_pgid(spawned.child.as_ref(), spawned.pgid);
        let mut child = spawned.child;
        let deadline;
        let early_reap;
        let response = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let should_abort = inner.shutting_down
                || inner
                    .attempts
                    .get(&attempt_id)
                    .is_none_or(|rec| rec.state.is_terminal());
            if should_abort {
                early_reap = true;
                deadline = Instant::now();
                inner.attempts.get(&attempt_id).map(|rec| {
                    sanitize_response_for_actor(rec.to_response(Some(false)), &ctx.owner_session)
                })
            } else {
                early_reap = false;
                let rec = inner
                    .attempts
                    .get_mut(&attempt_id)
                    .expect("attempt inserted");
                rec.interaction = spawned.interaction;
                rec.verification_state = spawned.verification_state;
                rec.device_user_code = spawned.device_user_code;
                rec.pgid = safe_pgid;
                rec.has_watcher = true;
                let _ = rec.transition_to(ProviderLoginAttemptState::AwaitingUser);
                deadline = rec.deadline;
                Some(sanitize_response_for_actor_with_device_code(
                    rec.to_response(Some(false)),
                    &ctx.owner_session,
                    rec.allow_device_code,
                ))
            }
        };

        if early_reap {
            if let (Some(mut c), Some(pgid)) = (child.take(), safe_pgid) {
                reap_held_process_group(&mut c, pgid, self.reap_grace).await;
            } else if let Some(mut c) = child.take() {
                let _ = c.kill().await;
                let _ = c.wait().await;
            } else if let Some(pgid) = safe_pgid {
                reap_child_process_group(Some(pgid), self.reap_grace).await;
            }
            done_tx.send_replace(true);
            return response.ok_or(ProviderLoginError::ShuttingDown);
        }

        let watch_args = WatchAttemptArgs {
            inner: Arc::clone(&self.inner),
            runner: Arc::clone(&self.runner),
            verify_after_exit,
            attempt_id,
            ctx,
            child,
            pgid: safe_pgid,
            deadline,
            cancel_rx,
            done_tx,
            reap_grace: self.reap_grace,
        };
        tokio::spawn(async move {
            Self::watch_attempt(watch_args).await;
        });

        response.ok_or(ProviderLoginError::ShuttingDown)
    }

    pub async fn status(
        &self,
        account_id: &str,
        attempt_id: &str,
        owner_session: &str,
        current_auth_generation: u64,
    ) -> Result<ProviderLoginSessionResponse, ProviderLoginError> {
        self.status_with_binding(
            account_id,
            attempt_id,
            owner_session,
            current_auth_generation,
            LoginAttemptBindingCheck::Unchecked,
        )
        .await
    }

    pub async fn status_with_binding(
        &self,
        account_id: &str,
        attempt_id: &str,
        owner_session: &str,
        current_auth_generation: u64,
        binding: LoginAttemptBindingCheck<'_>,
    ) -> Result<ProviderLoginSessionResponse, ProviderLoginError> {
        let now = Instant::now();
        let (expired, stale_reap, outcome) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let expired = inner.sweep_expired(now);
            let outcome_and_reap = match inner.attempts.get(attempt_id) {
                None => (None, Err(ProviderLoginError::NotFound)),
                Some(rec) if rec.account_id != account_id => {
                    (None, Err(ProviderLoginError::NotFound))
                }
                Some(rec) if rec.owner_session != owner_session => {
                    (None, Err(ProviderLoginError::Forbidden))
                }
                Some(rec)
                    if rec.auth_generation != current_auth_generation
                        || matches!(binding, LoginAttemptBindingCheck::Invalid)
                        || matches!(
                            binding,
                            LoginAttemptBindingCheck::Valid {
                                provider_id,
                                profile_dir,
                            } if rec.provider_id != provider_id
                                || rec.profile_dir.as_deref() != profile_dir
                        ) =>
                {
                    let (reason, message) = if rec.auth_generation != current_auth_generation {
                        (
                            "auth_generation_changed",
                            "Login attempt is stale because auth generation changed.",
                        )
                    } else {
                        (
                            "profile_dir_changed",
                            "Login attempt is stale because the account binding changed.",
                        )
                    };
                    let should_cancel = !rec.state.is_terminal();
                    let stale = if should_cancel {
                        inner.mark_terminal(
                            attempt_id,
                            ProviderLoginAttemptState::Cancelled,
                            Some(reason.to_owned()),
                            Some(message.to_owned()),
                            Some(true),
                        )
                    } else {
                        None
                    };
                    (stale, Err(ProviderLoginError::StaleAttempt))
                }
                Some(rec) => (
                    None,
                    Ok(sanitize_response_for_actor_with_device_code(
                        rec.to_response(None),
                        owner_session,
                        rec.allow_device_code,
                    )),
                ),
            };
            (expired, outcome_and_reap.0, outcome_and_reap.1)
        };
        self.wait_reap_batch(expired).await;
        if let Some(handle) = stale_reap {
            self.wait_single_reap(handle).await;
        }
        outcome
    }

    pub async fn cancel(
        &self,
        account_id: &str,
        attempt_id: &str,
        owner_session: &str,
        current_auth_generation: u64,
    ) -> Result<ProviderLoginSessionResponse, ProviderLoginError> {
        let now = Instant::now();
        let (expired, reap_target, outcome) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let expired = inner.sweep_expired(now);
            let outcome_and_reap = match inner.attempts.get(attempt_id) {
                None => (None, Err(ProviderLoginError::NotFound)),
                Some(rec) if rec.account_id != account_id => {
                    (None, Err(ProviderLoginError::NotFound))
                }
                Some(rec) if rec.owner_session != owner_session => {
                    (None, Err(ProviderLoginError::Forbidden))
                }
                Some(rec) => {
                    let generation_mismatch = rec.auth_generation != current_auth_generation;
                    let already_terminal = rec.state.is_terminal();
                    let reap_target = if already_terminal {
                        None
                    } else {
                        let reason = if generation_mismatch {
                            "auth_generation_changed"
                        } else {
                            "cancelled_by_owner"
                        };
                        let message = if generation_mismatch {
                            "Login attempt was cancelled because auth generation changed."
                        } else {
                            "Login attempt cancelled. Recheck account status before retrying."
                        };
                        inner.mark_terminal(
                            attempt_id,
                            ProviderLoginAttemptState::Cancelled,
                            Some(reason.to_owned()),
                            Some(message.to_owned()),
                            Some(true),
                        )
                    };
                    let outcome = if generation_mismatch {
                        Err(ProviderLoginError::StaleAttempt)
                    } else {
                        let rec = inner.attempts.get(attempt_id).expect("attempt present");
                        Ok(sanitize_response_for_actor_with_device_code(
                            rec.to_response(None),
                            owner_session,
                            rec.allow_device_code,
                        ))
                    };
                    (reap_target, outcome)
                }
            };
            (expired, outcome_and_reap.0, outcome_and_reap.1)
        };
        self.wait_reap_batch(expired).await;
        if let Some(handle) = reap_target {
            self.wait_single_reap(handle).await;
        }
        outcome
    }

    pub async fn shutdown_async(&self) {
        let targets = self.begin_shutdown();
        self.wait_reap_batch(targets).await;
    }

    pub fn shutdown(&self) {
        let targets = self.begin_shutdown();
        let has_runtime = tokio::runtime::Handle::try_current().is_ok();
        for handle in targets {
            handle.cancel_tx.send_replace(true);
            if handle.has_watcher && has_runtime {
                continue;
            }
            #[cfg(unix)]
            if let Some(pgid) = handle.fallback_pgid.filter(|&id| is_safe_child_pgid(id)) {
                let _ = signal_process_group(pgid, "TERM");
                if is_process_group_alive(pgid) {
                    let grace = self.reap_grace;
                    let _ = std::thread::Builder::new()
                        .name("af-login-pgid-reap".to_owned())
                        .spawn(move || {
                            let deadline = Instant::now() + grace;
                            while is_process_group_alive(pgid) {
                                if Instant::now() >= deadline {
                                    let _ = signal_process_group(pgid, "KILL");
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(20));
                            }
                        });
                }
            }
        }
    }

    fn begin_shutdown(&self) -> Vec<ReapWaitHandle> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.shutting_down = true;
        let active_ids: Vec<String> = inner.active_by_account.values().cloned().collect();
        let mut collected = Vec::with_capacity(active_ids.len());
        for attempt_id in active_ids {
            if let Some(handle) = inner.mark_terminal(
                &attempt_id,
                ProviderLoginAttemptState::Cancelled,
                Some("server_shutdown".to_owned()),
                Some(
                    "Login attempt ended during server shutdown. Recheck account status."
                        .to_owned(),
                ),
                Some(true),
            ) {
                collected.push(handle);
            }
        }
        collected
    }

    async fn wait_single_reap(&self, mut handle: ReapWaitHandle) {
        handle.cancel_tx.send_replace(true);
        if handle.has_watcher {
            wait_for_reap_done(&mut handle.done_rx).await;
        } else if let Some(pgid) = handle.fallback_pgid {
            reap_child_process_group(Some(pgid), self.reap_grace).await;
        }
    }

    async fn wait_reap_batch(&self, items: Vec<ReapWaitHandle>) {
        for handle in items {
            self.wait_single_reap(handle).await;
        }
    }

    async fn watch_attempt(args: WatchAttemptArgs) {
        let WatchAttemptArgs {
            inner,
            runner,
            verify_after_exit,
            attempt_id,
            ctx,
            mut child,
            pgid,
            deadline,
            mut cancel_rx,
            done_tx,
            reap_grace,
        } = args;
        let _done_guard = DoneSignalGuard { done_tx };

        let (untrusted_tx, mut untrusted_rx) = watch::channel(false);
        let allowed_origins = ctx.spec.allowed_oauth_origins.clone();
        let allowed_device_origins = ctx.spec.allowed_device_verification_origins.clone();
        let device_code_mode = ctx.spec.interaction == ProviderLoginInteraction::DeviceCode;
        let mut stdout_task = child.as_mut().and_then(|c| c.stdout.take()).map(|out| {
            spawn_bounded_output_reader(
                out,
                Arc::clone(&inner),
                attempt_id.clone(),
                untrusted_tx.clone(),
                allowed_origins.clone(),
                allowed_device_origins.clone(),
                device_code_mode,
            )
        });
        let mut stderr_task = child.as_mut().and_then(|c| c.stderr.take()).map(|err| {
            spawn_bounded_output_reader(
                err,
                Arc::clone(&inner),
                attempt_id.clone(),
                untrusted_tx.clone(),
                allowed_origins,
                allowed_device_origins,
                device_code_mode,
            )
        });
        drop(untrusted_tx);

        enum WaitOutcome {
            Exited(bool),
            UntrustedOutput,
            Cancelled,
            Expired,
        }

        let outcome = if let Some(ref mut c) = child {
            tokio::select! {
                status = c.wait() => {
                    WaitOutcome::Exited(status.is_ok_and(|s| s.success()))
                }
                () = wait_for_untrusted_output(&mut untrusted_rx) => WaitOutcome::UntrustedOutput,
                () = wait_for_cancel(&mut cancel_rx) => WaitOutcome::Cancelled,
                () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                    WaitOutcome::Expired
                }
            }
        } else {
            tokio::select! {
                () = wait_for_cancel(&mut cancel_rx) => WaitOutcome::Cancelled,
                () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                    WaitOutcome::Expired
                }
            }
        };

        match outcome {
            WaitOutcome::UntrustedOutput => {
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(rec) = guard.attempts.get_mut(&attempt_id)
                        && !rec.state.is_terminal()
                    {
                        rec.device_user_code = None;
                        rec.device_verification_url = None;
                        rec.authorization_url = None;
                        rec.expected_oauth_state = None;
                    }
                }
                reap_login_child(&mut child, pgid, reap_grace).await;
                abort_output_readers(&mut stdout_task, &mut stderr_task);
                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(rec) = guard.attempts.get_mut(&attempt_id) {
                    rec.pgid = None;
                }
                let _ = guard.mark_terminal(
                    &attempt_id,
                    ProviderLoginAttemptState::Failed,
                    Some("unrecognized_login_output".to_owned()),
                    Some(
                        "Official CLI emitted unrecognized output. Use the host terminal login command."
                            .to_owned(),
                    ),
                    Some(true),
                );
            }
            WaitOutcome::Cancelled => {
                reap_login_child(&mut child, pgid, reap_grace).await;
                abort_output_readers(&mut stdout_task, &mut stderr_task);
                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(rec) = guard.attempts.get_mut(&attempt_id) {
                    rec.pgid = None;
                }
            }
            WaitOutcome::Expired => {
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(rec) = guard.attempts.get_mut(&attempt_id)
                        && !rec.state.is_terminal()
                    {
                        rec.device_user_code = None;
                        rec.device_verification_url = None;
                        rec.authorization_url = None;
                        rec.expected_oauth_state = None;
                    }
                }
                reap_login_child(&mut child, pgid, reap_grace).await;
                abort_output_readers(&mut stdout_task, &mut stderr_task);
                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(rec) = guard.attempts.get_mut(&attempt_id) {
                    rec.pgid = None;
                }
                let _ = guard.mark_terminal(
                    &attempt_id,
                    ProviderLoginAttemptState::Expired,
                    Some("login_expired".to_owned()),
                    Some(
                        "Login session expired. Recheck account status before retrying.".to_owned(),
                    ),
                    Some(true),
                );
            }
            WaitOutcome::Exited(exit_ok) => {
                child = None;
                let (stdout_text, stderr_text) = collect_output_readers(
                    &mut stdout_task,
                    &mut stderr_task,
                    PROVIDER_LOGIN_OUTPUT_DRAIN_GRACE,
                )
                .await;
                if *untrusted_rx.borrow() {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(rec) = guard.attempts.get_mut(&attempt_id) {
                        rec.pgid = None;
                    }
                    let _ = guard.mark_terminal(
                        &attempt_id,
                        ProviderLoginAttemptState::Failed,
                        Some("unrecognized_login_output".to_owned()),
                        Some(
                            "Official CLI emitted unrecognized output. Use the host terminal login command."
                                .to_owned(),
                        ),
                        Some(true),
                    );
                    return;
                }
                let (expected_gen, generation_reader) = {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(rec) = guard.attempts.get_mut(&attempt_id) else {
                        return;
                    };
                    rec.pgid = None;
                    if rec.state.is_terminal() {
                        return;
                    }
                    (rec.auth_generation, rec.generation_reader.clone())
                };
                if let Some(ref reader) = generation_reader
                    && read_auth_generation(reader).await != Some(expected_gen)
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = guard.mark_terminal(
                        &attempt_id,
                        ProviderLoginAttemptState::Cancelled,
                        Some("auth_generation_changed".to_owned()),
                        Some(
                            "Login attempt completion discarded after auth generation change."
                                .to_owned(),
                        ),
                        Some(true),
                    );
                    return;
                }
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(rec) = guard.attempts.get_mut(&attempt_id) else {
                        return;
                    };
                    if rec.state.is_terminal() {
                        return;
                    }
                    if !exit_ok {
                        let diagnostic = if !stderr_text.trim().is_empty() {
                            sanitize_login_diagnostic_message(&stderr_text)
                        } else {
                            sanitize_login_diagnostic_message(&stdout_text)
                        }
                        .unwrap_or_else(|| "Official CLI login did not complete.".to_owned());
                        let _ = guard.mark_terminal(
                            &attempt_id,
                            ProviderLoginAttemptState::Failed,
                            Some("cli_exit_nonzero".to_owned()),
                            Some(diagnostic),
                            Some(true),
                        );
                        return;
                    }
                    if !rec.transition_to(ProviderLoginAttemptState::Verifying) {
                        return;
                    }
                    rec.device_user_code = None;
                    rec.device_verification_url = None;
                    rec.authorization_url = None;
                    rec.expected_oauth_state = None;
                }

                let verification_fut: Pin<
                    Box<dyn Future<Output = ProviderLoginVerificationResult> + Send + '_>,
                > = match verify_after_exit {
                    Some(hook) => Box::pin(hook()),
                    None => runner.verify_after_exit(&ctx),
                };

                let verification = tokio::select! {
                    result = verification_fut => Some(result),
                    () = wait_for_cancel(&mut cancel_rx) => None,
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = guard.mark_terminal(
                            &attempt_id,
                            ProviderLoginAttemptState::Expired,
                            Some("login_expired".to_owned()),
                            Some("Login session expired during verification. Recheck account status.".to_owned()),
                            Some(true),
                        );
                        None
                    }
                };

                let Some(result) = verification else {
                    return;
                };

                if let Some(ref reader) = generation_reader
                    && read_auth_generation(reader).await != Some(expected_gen)
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = guard.mark_terminal(
                        &attempt_id,
                        ProviderLoginAttemptState::Cancelled,
                        Some("auth_generation_changed".to_owned()),
                        Some(
                            "Login attempt completion discarded after auth generation change."
                                .to_owned(),
                        ),
                        Some(true),
                    );
                    return;
                }

                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                let Some(rec) = guard.attempts.get_mut(&attempt_id) else {
                    return;
                };
                if rec.state != ProviderLoginAttemptState::Verifying {
                    return;
                }
                if result.verified
                    && result.verification_state == ProviderLoginVerificationState::Verified
                {
                    rec.verification_state = ProviderLoginVerificationState::Verified;
                    let candidate = rec.to_response(None);
                    let mut check = candidate.clone();
                    check.state = ProviderLoginAttemptState::Succeeded;
                    if check.has_valid_verification_pair() {
                        let _ = guard.mark_terminal(
                            &attempt_id,
                            ProviderLoginAttemptState::Succeeded,
                            result.reason_code,
                            result
                                .message
                                .as_deref()
                                .and_then(sanitize_login_diagnostic_message),
                            Some(false),
                        );
                        return;
                    }
                }
                rec.verification_state = result.verification_state;
                let _ = guard.mark_terminal(
                    &attempt_id,
                    ProviderLoginAttemptState::Failed,
                    result
                        .reason_code
                        .or_else(|| Some("verification_required".to_owned())),
                    result
                        .message
                        .as_deref()
                        .and_then(sanitize_login_diagnostic_message)
                        .or_else(|| Some("Account verification did not confirm login.".to_owned())),
                    Some(true),
                );
            }
        }
        abort_output_readers(&mut stdout_task, &mut stderr_task);
        drop(child);
    }
}

impl Drop for ProviderLoginSessionManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WatchAttemptArgs {
    inner: Arc<Mutex<ManagerInner>>,
    runner: Arc<dyn ProviderLoginRunner>,
    verify_after_exit: Option<VerifyAfterExitHook>,
    attempt_id: String,
    ctx: ProviderLoginStartContext,
    child: Option<tokio::process::Child>,
    pgid: Option<u32>,
    deadline: Instant,
    cancel_rx: watch::Receiver<bool>,
    done_tx: watch::Sender<bool>,
    reap_grace: Duration,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    struct FakeRunner {
        spawn_count: AtomicUsize,
        verify_count: AtomicUsize,
        verified: bool,
        verification_state: ProviderLoginVerificationState,
        interaction: ProviderLoginInteraction,
        device_user_code: Option<String>,
        spawn_shell_sleep: Option<u64>,
        fail_spawn: bool,
        last_pgid: Mutex<Option<u32>>,
    }

    impl FakeRunner {
        fn new(verified: bool, verification_state: ProviderLoginVerificationState) -> Self {
            Self {
                spawn_count: AtomicUsize::new(0),
                verify_count: AtomicUsize::new(0),
                verified,
                verification_state,
                interaction: ProviderLoginInteraction::HostBrowser,
                device_user_code: None,
                spawn_shell_sleep: None,
                fail_spawn: false,
                last_pgid: Mutex::new(None),
            }
        }

        fn with_sleep(mut self, secs: u64) -> Self {
            self.spawn_shell_sleep = Some(secs);
            self
        }

        fn with_device_code(mut self, code: &str) -> Self {
            self.interaction = ProviderLoginInteraction::DeviceCode;
            self.device_user_code = Some(code.to_owned());
            self
        }

        fn with_fail_spawn(mut self) -> Self {
            self.fail_spawn = true;
            self
        }
    }

    impl ProviderLoginRunner for FakeRunner {
        fn spawn_login(
            &self,
            ctx: &ProviderLoginStartContext,
        ) -> Result<ProviderLoginSpawned, ProviderLoginError> {
            if !ctx.spec.official_login_enabled {
                return Err(ProviderLoginError::Unsupported);
            }
            self.spawn_count.fetch_add(1, Ordering::SeqCst);
            if self.fail_spawn {
                return Err(ProviderLoginError::SpawnFailed("fake spawn failure"));
            }
            let mut cmd = if let Some(secs) = self.spawn_shell_sleep {
                let mut c = tokio::process::Command::new("/bin/sh");
                c.args(["-c", &format!("sleep {secs} & wait")]);
                c
            } else {
                let mut c = tokio::process::Command::new("/bin/sh");
                c.args(["-c", "exit 0"]);
                c
            };
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(unix)]
            cmd.process_group(0);
            let child = cmd
                .spawn()
                .map_err(|_| ProviderLoginError::SpawnFailed("fake spawn failed"))?;
            let pgid = derive_safe_login_pgid(Some(&child), None);
            *self.last_pgid.lock().unwrap_or_else(|e| e.into_inner()) = pgid;
            Ok(ProviderLoginSpawned {
                interaction: self.interaction,
                verification_state: ProviderLoginVerificationState::NeedsLogin,
                device_user_code: self.device_user_code.clone(),
                pgid,
                child: Some(child),
            })
        }

        fn verify_after_exit(
            &self,
            _ctx: &ProviderLoginStartContext,
        ) -> Pin<Box<dyn Future<Output = ProviderLoginVerificationResult> + Send + '_>> {
            self.verify_count.fetch_add(1, Ordering::SeqCst);
            let verified = self.verified;
            let verification_state = self.verification_state;
            Box::pin(async move {
                ProviderLoginVerificationResult {
                    verified,
                    verification_state,
                    reason_code: if verified {
                        None
                    } else {
                        Some("unverified_exit".to_owned())
                    },
                    message: if verified {
                        None
                    } else {
                        Some("Verification did not confirm login.".to_owned())
                    },
                }
            })
        }
    }

    fn make_ctx(
        account_id: &str,
        owner: &str,
        auth_gen: u64,
        official_login_enabled: bool,
    ) -> ProviderLoginStartContext {
        ProviderLoginStartContext {
            account_id: account_id.to_owned(),
            owner_session: owner.to_owned(),
            auth_generation: auth_gen,
            profile_dir: None,
            spec: ProviderLoginSpec {
                provider_id: "provider-alpha".to_owned(),
                official_login_enabled,
                binary_name: "provider-cli".to_owned(),
                login_args: vec!["auth".to_owned(), "login".to_owned()],
                env: BTreeMap::new(),
                env_remove: Vec::new(),
                cwd: std::env::temp_dir(),
                interaction: ProviderLoginInteraction::HostBrowser,
                rebind: false,
                allowed_oauth_origins: Vec::new(),
                allowed_device_verification_origins: Vec::new(),
            },
        }
    }

    #[tokio::test]
    async fn start_rejects_when_official_login_capability_is_disabled() {
        let runner = Arc::new(FakeRunner::new(
            true,
            ProviderLoginVerificationState::Verified,
        ));
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let err = mgr
            .start(
                make_ctx("acc-01", "desktop_owner:local-human", 1, false),
                "req-1".to_owned(),
                None,
            )
            .await
            .expect_err("must fail closed");
        assert_eq!(err, ProviderLoginError::Unsupported);
        assert_eq!(err.status_and_code().0, http::StatusCode::CONFLICT);
        assert_eq!(err.status_and_code().1, "login_unsupported");
        assert_eq!(runner.spawn_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn start_deduplicates_by_request_id_and_active_attempt_without_respawn() {
        let runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            500,
        );
        assert_eq!(mgr.poll_interval_ms(), PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS);

        let first = mgr
            .start(
                make_ctx("acc-01", "desktop_owner:local-human", 2, true),
                "req-1".to_owned(),
                None,
            )
            .await
            .expect("first start");
        assert_eq!(first.deduplicated, Some(false));
        assert_eq!(first.state, ProviderLoginAttemptState::AwaitingUser);

        let dup_req = mgr
            .start(
                make_ctx("acc-01", "desktop_owner:local-human", 2, true),
                "req-1".to_owned(),
                None,
            )
            .await
            .expect("dedup by requestId");
        assert_eq!(dup_req.attempt_id, first.attempt_id);
        assert_eq!(dup_req.deduplicated, Some(true));

        let dup_active = mgr
            .start(
                make_ctx("acc-01", "desktop_owner:local-human", 2, true),
                "req-2".to_owned(),
                None,
            )
            .await
            .expect("dedup by active attempt");
        assert_eq!(dup_active.attempt_id, first.attempt_id);
        assert_eq!(dup_active.deduplicated, Some(true));
        assert_eq!(runner.spawn_count.load(Ordering::SeqCst), 1);

        let cancelled = mgr
            .cancel("acc-01", &first.attempt_id, "desktop_owner:local-human", 2)
            .await
            .expect("cancel");
        assert_eq!(cancelled.state, ProviderLoginAttemptState::Cancelled);
        assert_eq!(cancelled.recheck_required, Some(true));
    }

    #[tokio::test]
    async fn exit_zero_without_verification_never_marks_succeeded() {
        let runner = Arc::new(FakeRunner::new(
            false,
            ProviderLoginVerificationState::Unverified,
        ));
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let started = mgr
            .start(
                make_ctx("acc-02", "desktop_owner:local-human", 1, true),
                "req-unverified".to_owned(),
                None,
            )
            .await
            .expect("start");

        let deadline = Instant::now() + Duration::from_secs(3);
        let final_state = loop {
            let status = mgr
                .status(
                    "acc-02",
                    &started.attempt_id,
                    "desktop_owner:local-human",
                    1,
                )
                .await
                .expect("status");
            if status.state.is_terminal() {
                break status;
            }
            assert!(Instant::now() < deadline, "attempt did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(runner.verify_count.load(Ordering::SeqCst), 1);
        assert_eq!(final_state.state, ProviderLoginAttemptState::Failed);
        assert_eq!(
            final_state.verification_state,
            ProviderLoginVerificationState::Unverified
        );
        assert_eq!(final_state.recheck_required, Some(true));
        assert!(final_state.has_valid_verification_pair());
    }

    #[tokio::test]
    async fn exit_zero_with_verified_callback_marks_succeeded() {
        let runner = Arc::new(FakeRunner::new(
            true,
            ProviderLoginVerificationState::Verified,
        ));
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let started = mgr
            .start(
                make_ctx("acc-03", "desktop_owner:local-human", 5, true),
                "req-verified".to_owned(),
                None,
            )
            .await
            .expect("start");

        let deadline = Instant::now() + Duration::from_secs(3);
        let final_state = loop {
            let status = mgr
                .status(
                    "acc-03",
                    &started.attempt_id,
                    "desktop_owner:local-human",
                    5,
                )
                .await
                .expect("status");
            if status.state.is_terminal() {
                break status;
            }
            assert!(Instant::now() < deadline, "attempt did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(final_state.state, ProviderLoginAttemptState::Succeeded);
        assert_eq!(
            final_state.verification_state,
            ProviderLoginVerificationState::Verified
        );
        assert!(final_state.has_valid_verification_pair());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_and_ttl_expiry_reap_only_spawned_process_group_and_require_recheck() {
        let cancel_runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let cancel_mgr = ProviderLoginSessionManager::new(
            cancel_runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let started = cancel_mgr
            .start(
                make_ctx("acc-c", "desktop_owner:local-human", 1, true),
                "req-c".to_owned(),
                None,
            )
            .await
            .expect("start");
        let pgid = cancel_runner
            .last_pgid
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .expect("pgid");
        assert!(is_safe_child_pgid(pgid));
        assert!(is_process_group_alive(pgid));

        let cancelled = cancel_mgr
            .cancel("acc-c", &started.attempt_id, "desktop_owner:local-human", 1)
            .await
            .expect("cancel");
        assert_eq!(cancelled.state, ProviderLoginAttemptState::Cancelled);
        assert_eq!(cancelled.recheck_required, Some(true));
        assert!(!is_process_group_alive(pgid));

        let exp_runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let exp_mgr = ProviderLoginSessionManager::new(
            exp_runner.clone(),
            Duration::from_millis(120),
            Duration::from_millis(200),
            1_500,
        );
        let exp_started = exp_mgr
            .start(
                make_ctx("acc-e", "desktop_owner:local-human", 1, true),
                "req-e".to_owned(),
                None,
            )
            .await
            .expect("start expiring");
        let exp_pgid = exp_runner
            .last_pgid
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .expect("exp pgid");
        let exp_deadline = Instant::now() + Duration::from_secs(2);
        let expired = loop {
            let st = exp_mgr
                .status(
                    "acc-e",
                    &exp_started.attempt_id,
                    "desktop_owner:local-human",
                    1,
                )
                .await
                .expect("expired status");
            if st.state.is_terminal() && !is_process_group_alive(exp_pgid) {
                break st;
            }
            assert!(
                Instant::now() < exp_deadline,
                "expired login process group still alive"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(expired.state, ProviderLoginAttemptState::Expired);
        assert_eq!(expired.recheck_required, Some(true));
        assert!(!is_process_group_alive(exp_pgid));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn verifying_cancel_and_shutdown_never_signal_external_or_stale_pgid() {
        let mut bystander_cmd = tokio::process::Command::new("/bin/sh");
        bystander_cmd
            .args(["-c", "sleep 30 & wait"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut bystander = bystander_cmd.spawn().expect("bystander");
        let bystander_pgid = bystander.id().expect("bystander pgid");

        let (entered_tx, entered_rx) = watch::channel(false);
        let (release_tx, release_rx) = watch::channel(false);

        struct VerifyingRunner {
            entered_tx: watch::Sender<bool>,
            release_rx: watch::Receiver<bool>,
            bystander_pgid: u32,
        }

        impl ProviderLoginRunner for VerifyingRunner {
            fn spawn_login(
                &self,
                _ctx: &ProviderLoginStartContext,
            ) -> Result<ProviderLoginSpawned, ProviderLoginError> {
                let mut cmd = tokio::process::Command::new("/bin/sh");
                cmd.args(["-c", "exit 0"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0);
                let child = cmd.spawn().expect("spawn short child");
                Ok(ProviderLoginSpawned {
                    interaction: ProviderLoginInteraction::HostBrowser,
                    verification_state: ProviderLoginVerificationState::NeedsLogin,
                    device_user_code: None,
                    pgid: Some(self.bystander_pgid),
                    child: Some(child),
                })
            }

            fn verify_after_exit(
                &self,
                _ctx: &ProviderLoginStartContext,
            ) -> Pin<Box<dyn Future<Output = ProviderLoginVerificationResult> + Send + '_>>
            {
                self.entered_tx.send_replace(true);
                let mut rx = self.release_rx.clone();
                Box::pin(async move {
                    wait_for_cancel(&mut rx).await;
                    ProviderLoginVerificationResult {
                        verified: true,
                        verification_state: ProviderLoginVerificationState::Verified,
                        reason_code: None,
                        message: None,
                    }
                })
            }
        }

        let runner = Arc::new(VerifyingRunner {
            entered_tx,
            release_rx: release_rx.clone(),
            bystander_pgid,
        });
        let mgr = ProviderLoginSessionManager::new(
            runner,
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let started = mgr
            .start(
                make_ctx("acc-v", "desktop_owner:local-human", 1, true),
                "req-v".to_owned(),
                None,
            )
            .await
            .expect("start");
        let mut entered_rx = entered_rx;
        wait_for_cancel(&mut entered_rx).await;

        let verifying_pgid = mgr
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .attempts
            .get(&started.attempt_id)
            .and_then(|rec| rec.pgid);
        assert_eq!(verifying_pgid, None);
        assert!(is_process_group_alive(bystander_pgid));

        let cancelled = mgr
            .cancel("acc-v", &started.attempt_id, "desktop_owner:local-human", 1)
            .await
            .expect("cancel during verifying");
        assert_eq!(cancelled.state, ProviderLoginAttemptState::Cancelled);
        assert_eq!(cancelled.recheck_required, Some(true));
        assert!(is_process_group_alive(bystander_pgid));

        let (entered2_tx, mut entered2_rx) = watch::channel(false);
        let mgr2 = ProviderLoginSessionManager::new(
            Arc::new(VerifyingRunner {
                entered_tx: entered2_tx,
                release_rx,
                bystander_pgid,
            }),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let _s2 = mgr2
            .start(
                make_ctx("acc-v2", "desktop_owner:local-human", 1, true),
                "req-v2".to_owned(),
                None,
            )
            .await
            .expect("start 2");
        wait_for_cancel(&mut entered2_rx).await;
        mgr2.shutdown_async().await;
        release_tx.send_replace(true);
        assert!(is_process_group_alive(bystander_pgid));

        assert_eq!(
            derive_safe_login_pgid(Some(&bystander), Some(bystander_pgid + 1)),
            None
        );
        assert_eq!(
            derive_safe_login_pgid(Some(&bystander), Some(bystander_pgid)),
            Some(bystander_pgid)
        );
        reap_held_process_group(&mut bystander, bystander_pgid, Duration::from_millis(200)).await;
        assert!(!is_process_group_alive(bystander_pgid));
    }

    #[tokio::test]
    async fn rebind_hook_runs_only_for_new_attempt_and_spawn_failure_clears_dedup() {
        let runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let bumps = Arc::new(AtomicUsize::new(0));
        let make_hook = |bumps: Arc<AtomicUsize>, target_gen: u64| -> BeforeNewSpawnHook {
            Box::new(move || {
                Box::pin(async move {
                    bumps.fetch_add(1, Ordering::SeqCst);
                    Ok(target_gen)
                })
            })
        };

        let first = mgr
            .start_with_options(
                make_ctx("acc-rb", "desktop_owner:local-human", 1, true),
                "req-rb-1".to_owned(),
                ProviderLoginStartOptions {
                    generation_reader: None,
                    before_new_spawn: Some(make_hook(Arc::clone(&bumps), 2)),
                    verify_after_exit: None,
                    allow_mobile_device_code: false,
                },
            )
            .await
            .expect("first rebind start");
        assert_eq!(first.auth_generation, Some(2));
        assert_eq!(bumps.load(Ordering::SeqCst), 1);

        let retry = mgr
            .start_with_options(
                make_ctx("acc-rb", "desktop_owner:local-human", 2, true),
                "req-rb-1".to_owned(),
                ProviderLoginStartOptions {
                    generation_reader: None,
                    before_new_spawn: Some(make_hook(Arc::clone(&bumps), 3)),
                    verify_after_exit: None,
                    allow_mobile_device_code: false,
                },
            )
            .await
            .expect("retry dedup");
        assert_eq!(retry.attempt_id, first.attempt_id);
        assert_eq!(retry.deduplicated, Some(true));
        assert_eq!(retry.auth_generation, Some(2));
        assert_eq!(bumps.load(Ordering::SeqCst), 1);

        let conflict = mgr
            .start_with_options(
                make_ctx("acc-rb", "ssh_attach:other", 2, true),
                "req-rb-2".to_owned(),
                ProviderLoginStartOptions {
                    generation_reader: None,
                    before_new_spawn: Some(make_hook(Arc::clone(&bumps), 4)),
                    verify_after_exit: None,
                    allow_mobile_device_code: false,
                },
            )
            .await
            .expect_err("other owner conflict");
        assert_eq!(
            conflict,
            ProviderLoginError::Conflict("login_already_in_progress")
        );
        assert_eq!(bumps.load(Ordering::SeqCst), 1);
        assert_eq!(runner.spawn_count.load(Ordering::SeqCst), 1);

        let _ = mgr
            .cancel("acc-rb", &first.attempt_id, "desktop_owner:local-human", 2)
            .await;

        let fail_runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_fail_spawn(),
        );
        let fail_mgr = ProviderLoginSessionManager::new(
            fail_runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let err1 = fail_mgr
            .start(
                make_ctx("acc-sf", "desktop_owner:local-human", 1, true),
                "req-sf".to_owned(),
                None,
            )
            .await
            .expect_err("first spawn fails");
        assert_eq!(
            err1.status_and_code().0,
            http::StatusCode::INTERNAL_SERVER_ERROR
        );
        let err2 = fail_mgr
            .start(
                make_ctx("acc-sf", "desktop_owner:local-human", 1, true),
                "req-sf".to_owned(),
                None,
            )
            .await
            .expect_err("retry attempts spawn again");
        assert_eq!(
            err2.status_and_code().0,
            http::StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(fail_runner.spawn_count.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn auth_generation_fencing_discards_stale_completion_and_status() {
        let live_gen = Arc::new(AtomicU64::new(3));
        let reader_gen = Arc::clone(&live_gen);
        let reader: AuthGenerationReader =
            Arc::new(move || Some(reader_gen.load(Ordering::SeqCst)));

        let runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let started = mgr
            .start(
                make_ctx("acc-g", "desktop_owner:local-human", 3, true),
                "req-g".to_owned(),
                Some(reader),
            )
            .await
            .expect("start");
        live_gen.store(4, Ordering::SeqCst);

        let err = mgr
            .status("acc-g", &started.attempt_id, "desktop_owner:local-human", 4)
            .await
            .expect_err("stale generation must be rejected");
        assert_eq!(err, ProviderLoginError::StaleAttempt);
        assert_eq!(err.status_and_code().0, http::StatusCode::CONFLICT);
        assert_eq!(err.status_and_code().1, "login_attempt_stale");

        let other_acc = mgr
            .status(
                "acc-other",
                &started.attempt_id,
                "desktop_owner:local-human",
                3,
            )
            .await
            .expect_err("wrong account must not see attempt");
        assert_eq!(other_acc, ProviderLoginError::NotFound);
        assert_eq!(other_acc.status_and_code().0, http::StatusCode::NOT_FOUND);
        assert_eq!(other_acc.status_and_code().1, "login_attempt_not_found");

        let async_gen = Arc::new(AtomicU64::new(7));
        let async_reader_gen = Arc::clone(&async_gen);
        let async_reader: AuthGenerationReader =
            Arc::new(move || Some(async_reader_gen.load(Ordering::SeqCst)));
        struct FlipGenRunner {
            live_gen: Arc<AtomicU64>,
        }
        impl ProviderLoginRunner for FlipGenRunner {
            fn spawn_login(
                &self,
                _ctx: &ProviderLoginStartContext,
            ) -> Result<ProviderLoginSpawned, ProviderLoginError> {
                let mut cmd = tokio::process::Command::new("/bin/sh");
                cmd.args(["-c", "exit 0"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                #[cfg(unix)]
                cmd.process_group(0);
                let child = cmd
                    .spawn()
                    .map_err(|_| ProviderLoginError::SpawnFailed("spawn failed"))?;
                let pgid = derive_safe_login_pgid(Some(&child), None);
                Ok(ProviderLoginSpawned {
                    interaction: ProviderLoginInteraction::HostBrowser,
                    verification_state: ProviderLoginVerificationState::NeedsLogin,
                    device_user_code: None,
                    pgid,
                    child: Some(child),
                })
            }

            fn verify_after_exit(
                &self,
                _ctx: &ProviderLoginStartContext,
            ) -> Pin<Box<dyn Future<Output = ProviderLoginVerificationResult> + Send + '_>>
            {
                let live_gen = Arc::clone(&self.live_gen);
                Box::pin(async move {
                    live_gen.store(8, Ordering::SeqCst);
                    ProviderLoginVerificationResult {
                        verified: true,
                        verification_state: ProviderLoginVerificationState::Verified,
                        reason_code: None,
                        message: None,
                    }
                })
            }
        }
        let flip_mgr = ProviderLoginSessionManager::new(
            Arc::new(FlipGenRunner {
                live_gen: Arc::clone(&async_gen),
            }),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let flip_started = flip_mgr
            .start(
                make_ctx("acc-flip", "desktop_owner:local-human", 7, true),
                "req-flip".to_owned(),
                Some(async_reader),
            )
            .await
            .expect("flip start");
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = flip_mgr
                .status(
                    "acc-flip",
                    &flip_started.attempt_id,
                    "desktop_owner:local-human",
                    7,
                )
                .await
                .expect("status");
            if status.state.is_terminal() {
                assert_eq!(status.state, ProviderLoginAttemptState::Cancelled);
                assert_eq!(
                    status.reason_code.as_deref(),
                    Some("auth_generation_changed")
                );
                assert_eq!(status.recheck_required, Some(true));
                break;
            }
            assert!(Instant::now() < deadline, "flip attempt did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_reaps_active_child_process_group_and_blocks_new_starts() {
        let runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let _started = mgr
            .start(
                make_ctx("acc-s", "desktop_owner:local-human", 1, true),
                "req-s".to_owned(),
                None,
            )
            .await
            .expect("start");
        let pgid = runner
            .last_pgid
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .expect("pgid");
        assert!(is_process_group_alive(pgid));
        mgr.shutdown_async().await;
        assert!(!is_process_group_alive(pgid));
        let err = mgr
            .start(
                make_ctx("acc-s2", "desktop_owner:local-human", 1, true),
                "req-s2".to_owned(),
                None,
            )
            .await
            .expect_err("shutdown blocks start");
        assert_eq!(err, ProviderLoginError::ShuttingDown);
        assert!(!is_safe_child_pgid(0));
        assert!(!is_safe_child_pgid(1));
        assert!(!is_safe_child_pgid(std::process::id()));
    }

    #[tokio::test]
    async fn device_code_is_never_mirrored_to_non_local_owner_and_invalid_fields_rejected() {
        let runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified)
                .with_sleep(30)
                .with_device_code("ABCD-1234"),
        );
        let mgr = ProviderLoginSessionManager::new(
            runner,
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let local = mgr
            .start(
                make_ctx("acc-d1", "desktop_owner:local-human", 1, true),
                "req-d1".to_owned(),
                None,
            )
            .await
            .expect("local start");
        assert_eq!(local.device_user_code.as_deref(), Some("ABCD-1234"));

        let ssh = mgr
            .start(
                make_ctx("acc-d2", "ssh_attach:session-1", 1, true),
                "req-d2".to_owned(),
                None,
            )
            .await
            .expect("ssh start");
        assert_eq!(ssh.device_user_code.as_deref(), Some("ABCD-1234"));

        let cross_ssh = mgr
            .status("acc-d2", &ssh.attempt_id, "ssh_attach:session-2", 1)
            .await;
        assert_eq!(cross_ssh, Err(ProviderLoginError::Forbidden));

        let ro_mobile = mgr
            .status("acc-d2", &ssh.attempt_id, "mobile:readonly:dev-1", 1)
            .await;
        assert_eq!(ro_mobile, Err(ProviderLoginError::Forbidden));

        let stripped_ro = sanitize_response_for_actor_with_device_code(
            ssh.clone(),
            "mobile:readonly:dev-1",
            true,
        );
        assert_eq!(stripped_ro.device_user_code, None);
        assert_eq!(stripped_ro.device_verification_url, None);
        assert_eq!(stripped_ro.authorization_url, None);

        let stripped_mobile_default = sanitize_response_for_actor_with_device_code(
            ssh.clone(),
            "mobile:standard:dev-1",
            false,
        );
        assert_eq!(stripped_mobile_default.device_user_code, None);
        assert_eq!(stripped_mobile_default.device_verification_url, None);
        assert_eq!(stripped_mobile_default.authorization_url, None);

        let _ = mgr
            .cancel("acc-d1", &local.attempt_id, "desktop_owner:local-human", 1)
            .await;
        let _ = mgr
            .cancel("acc-d2", &ssh.attempt_id, "ssh_attach:session-1", 1)
            .await;

        assert!(parse_login_command_request(b"").is_ok());
        assert!(matches!(
            parse_login_command_request(br#"{"rebind":true}"#),
            Ok(ProviderLoginCommandRequest::CopyCommand { rebind: Some(true) })
        ));
        for bad in [
            br#"{"action":"start","requestId":"r1","oauthCode":"secret-code"}"#.as_slice(),
            br#"{"action":"start","requestId":"r2","autoSwitchOnLimit":true}"#.as_slice(),
            br#"{"action":"exchange","requestId":"r3"}"#.as_slice(),
        ] {
            let err = parse_login_command_request(bad).expect_err("must reject");
            assert!(!err.contains("secret-code"));
            assert!(!err.contains("oauthCode"));
        }
    }

    #[tokio::test]
    async fn allows_more_than_two_accounts_concurrently_without_cap() {
        let runner = Arc::new(
            FakeRunner::new(true, ProviderLoginVerificationState::Verified).with_sleep(30),
        );
        let mgr = ProviderLoginSessionManager::new(
            runner.clone(),
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let mut ids = Vec::new();
        for idx in 1..=4 {
            let acc = format!("provider-next-{idx:02}");
            let req = format!("req-n-{idx:02}");
            let resp = mgr
                .start(
                    make_ctx(&acc, "desktop_owner:local-human", 1, true),
                    req,
                    None,
                )
                .await
                .expect("start N accounts");
            ids.push((acc, resp.attempt_id));
        }
        assert_eq!(runner.spawn_count.load(Ordering::SeqCst), 4);
        for (acc, att) in ids {
            let cancelled = mgr
                .cancel(&acc, &att, "desktop_owner:local-human", 1)
                .await
                .expect("cancel");
            assert_eq!(cancelled.state, ProviderLoginAttemptState::Cancelled);
        }
    }

    #[test]
    fn diagnostic_sanitizer_strips_ansi_urls_and_redacts_secrets() {
        let raw = "\x1b[31mLogin error\x1b[0m at https://auth.example.test/authorize?code=SECRET-Q at token sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
        let cleaned = sanitize_login_diagnostic_message(raw).expect("sanitized");
        assert!(!cleaned.contains('\x1b'));
        assert!(!cleaned.contains("https://"));
        assert!(!cleaned.contains("SECRET-Q"));
        assert!(!cleaned.contains("sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789"));
        assert!(cleaned.contains("[url-omitted]"));
        for bad in [
            "Visit http://evil.example.test/login",
            "Visit http://evil.com\\@127.0.0.1/login",
            "Visit http://[::1]evil.com/login",
            "cb=http://127.0.0.1/ok,next=http://evil.com/login",
            "Visit http://127.0.0.1:8080@evil.com/login",
            "Visit http://user@127.0.0.1/login",
            "Visit http://127.0.0.1.evil.com/login",
            "Visit http://127.0.0.1/cb?next=http://evil.com/login",
        ] {
            assert!(detect_untrusted_http_url(bad), "should reject: {bad}");
        }
        for ok in [
            "Callback http://127.0.0.1:43210/cb",
            "Callback http://localhost:8080/cb",
            "Callback http://[::1]:43210/cb",
            "Open https://auth.example.test/device",
            "Callback (http://127.0.0.1:3000/callback).",
        ] {
            assert!(!detect_untrusted_http_url(ok), "should allow: {ok}");
        }
        let mut long_scan = OutputScanState::new(Vec::new(), Vec::new(), false);
        let long_payload = format!("{} http://evil.com/login", "a".repeat(1200));
        let scanned_during = long_scan.push_bytes(long_payload.as_bytes());
        let (scanned_after, _) = long_scan.finish();
        assert!(
            scanned_during.untrusted_url_detected || scanned_after.untrusted_url_detected,
            "long line bypass not caught"
        );

        let mut split_scan = OutputScanState::new(Vec::new(), Vec::new(), false);
        let split_payload = format!("{} http://evil.com/login\n", "b".repeat(1018));
        let split_scanned = split_scan.push_bytes(split_payload.as_bytes());
        assert!(
            split_scanned.untrusted_url_detected,
            "boundary-spanning untrusted URL not caught"
        );

        let allowed = vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())];
        let mut codex_scan = OutputScanState::new(allowed, Vec::new(), false);
        let bare = codex_scan.push_bytes(b"Starting local login server on http://localhost:1455\n");
        assert!(!bare.untrusted_url_detected);
        assert!(
            bare.oauth_redirect.is_none(),
            "bare localhost stdout must not bind callback listener"
        );
        let spoof = codex_scan.push_bytes(
            b"https://evil.example/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        );
        assert!(!spoof.untrusted_url_detected);
        assert!(
            spoof.oauth_redirect.is_none(),
            "non-allowlisted OAuth origin must be rejected"
        );
        let trav = codex_scan.push_bytes(
            b"https://auth.openai.com/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2F..%2Fauth%2Fcallback\n",
        );
        assert!(!trav.untrusted_url_detected);
        assert!(
            trav.oauth_redirect.is_none(),
            "traversal redirect_uri must be rejected before normalization"
        );
        let dup_state = codex_scan.push_bytes(
            b"https://auth.openai.com/oauth/authorize?client_id=test&state=a&state=b&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        );
        assert!(!dup_state.untrusted_url_detected);
        assert!(
            dup_state.oauth_redirect.is_none(),
            "duplicate state parameter must be rejected"
        );
        let official = codex_scan.push_bytes(
            b"https://auth.openai.com/oauth/authorize?client_id=test&state=state-xyz-9&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        );
        assert!(!official.untrusted_url_detected);
        let target = official
            .oauth_redirect
            .expect("official redirect_uri captured");
        assert!(
            target
                .authorization_url
                .starts_with("https://auth.openai.com/oauth/authorize")
        );
        assert_eq!(target.port, 1455);
        assert_eq!(target.path, "/auth/callback");
        assert_eq!(target.expected_oauth_state.as_deref(), Some("state-xyz-9"));

        let bad_port = codex_scan.push_bytes(
            b"https://auth.openai.com:8443/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        );
        assert!(!bad_port.untrusted_url_detected);
        assert!(
            bad_port.oauth_redirect.is_none(),
            "non-default OAuth port must be rejected"
        );
        let prefix_bypass = codex_scan.push_bytes(
            b"https://auth.openai.com/oauth/authorize-extra?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        );
        assert!(!prefix_bypass.untrusted_url_detected);
        assert!(
            prefix_bypass.oauth_redirect.is_none(),
            "prefix-bypass OAuth path must be rejected"
        );
        let mut multi_origin_scan = OutputScanState::new(
            vec![
                ("claude.com".to_owned(), "/cai/oauth/authorize".to_owned()),
                (
                    "platform.claude.com".to_owned(),
                    "/oauth/authorize".to_owned(),
                ),
                ("accounts.google.com".to_owned(), "/o/oauth2/".to_owned()),
            ],
            Vec::new(),
            false,
        );
        for accepted_line in [
            "https://claude.com/cai/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
            "https://platform.claude.com/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        ] {
            let scanned = multi_origin_scan.push_bytes(accepted_line.as_bytes());
            assert!(!scanned.untrusted_url_detected, "accepted={accepted_line}");
            assert!(scanned.oauth_redirect.is_some(), "accepted={accepted_line}");
        }
        for rejected_line in [
            "https://claude.com:8443/cai/oauth/authorize?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
            "https://platform.claude.com/oauth/authorize-extra?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
            "https://accounts.google.com/o/oauth2-extra?client_id=test&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback\n",
        ] {
            let scanned = multi_origin_scan.push_bytes(rejected_line.as_bytes());
            assert!(!scanned.untrusted_url_detected, "rejected={rejected_line}");
            assert!(scanned.oauth_redirect.is_none(), "rejected={rejected_line}");
        }

        assert_eq!(
            extract_device_user_code_from_line("User code: ABCD-1234"),
            Some("ABCD-1234".to_owned())
        );
        assert_eq!(
            extract_device_user_code_from_line("code: ABCD-1234"),
            Some("ABCD-1234".to_owned())
        );
        for diag in [
            "code: https://example.test/?code=ABCD",
            "code: sk-ant-api03-abcdefghijkl",
            "error code: E1234",
            "exit code: 1234",
            "status code: 4010",
            "reason code: auth_err",
            "return code: 2001",
            "opcode: ABCD-1234",
        ] {
            assert_eq!(
                extract_device_user_code_from_line(diag),
                None,
                "false positive on: {diag}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_runner_captures_device_code_redacts_failures_and_reaps_untrusted_url() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-login-proc-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let secret = "sk-ant-api03-unitsecretvalue0123456789012345";

        let script_ok = dir.join("fake-ok.sh");
        std::fs::write(
            &script_ok,
            format!(
                "#!/bin/sh\necho 'Open https://auth.example.test/device?tok={secret}'\necho 'User code: WXYZ-5678'\nsleep 0.3\nexit 0\n"
            ),
        )
        .expect("write ok");
        std::fs::set_permissions(&script_ok, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let mgr = ProviderLoginSessionManager::new(
            Arc::new(ProcessLoginRunner),
            Duration::from_secs(10),
            Duration::from_millis(200),
            1_000,
        );

        let mut ctx = make_ctx("acc-proc-ok", "desktop_owner:local-human", 1, true);
        ctx.spec.binary_name = script_ok.display().to_string();
        ctx.spec.login_args.clear();
        ctx.spec.cwd = dir.clone();

        let started = mgr
            .start_with_options(
                ctx,
                "req-proc-ok".to_owned(),
                ProviderLoginStartOptions {
                    generation_reader: None,
                    before_new_spawn: None,
                    verify_after_exit: Some(Box::new(|| {
                        Box::pin(async {
                            ProviderLoginVerificationResult {
                                verified: true,
                                verification_state: ProviderLoginVerificationState::Verified,
                                reason_code: None,
                                message: None,
                            }
                        })
                    })),
                    allow_mobile_device_code: false,
                },
            )
            .await
            .expect("start ok");

        let mut saw_code = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        let final_ok = loop {
            let st = mgr
                .status(
                    "acc-proc-ok",
                    &started.attempt_id,
                    "desktop_owner:local-human",
                    1,
                )
                .await
                .expect("status");
            if st.device_user_code.as_deref() == Some("WXYZ-5678") {
                saw_code = true;
            }
            let encoded = serde_json::to_string(&st).expect("encode");
            assert!(!encoded.contains(secret));
            assert!(!encoded.contains("https://auth.example.test"));
            if st.state.is_terminal() {
                break st;
            }
            assert!(Instant::now() < deadline, "timed out waiting for ok");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert!(saw_code);
        assert_eq!(final_ok.state, ProviderLoginAttemptState::Succeeded);
        assert_eq!(
            final_ok.verification_state,
            ProviderLoginVerificationState::Verified
        );

        let script_fail = dir.join("fake-fail.sh");
        std::fs::write(
            &script_fail,
            format!("#!/bin/sh\necho 'auth failed token={secret}' >&2\nexit 1\n"),
        )
        .expect("write fail");
        std::fs::set_permissions(&script_fail, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let mut fail_ctx = make_ctx("acc-proc-fail", "desktop_owner:local-human", 1, true);
        fail_ctx.spec.binary_name = script_fail.display().to_string();
        fail_ctx.spec.login_args.clear();
        fail_ctx.spec.cwd = dir.clone();

        let started_fail = mgr
            .start(fail_ctx, "req-proc-fail".to_owned(), None)
            .await
            .expect("start fail");
        let final_fail = loop {
            let st = mgr
                .status(
                    "acc-proc-fail",
                    &started_fail.attempt_id,
                    "desktop_owner:local-human",
                    1,
                )
                .await
                .expect("status");
            if st.state.is_terminal() {
                break st;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(final_fail.state, ProviderLoginAttemptState::Failed);
        assert_eq!(final_fail.reason_code.as_deref(), Some("cli_exit_nonzero"));
        let fail_msg = final_fail.message.unwrap_or_default();
        assert!(!fail_msg.contains(secret), "leaked secret: {fail_msg}");

        let pid_file = dir.join("bad.pid");
        let script_bad_url = dir.join("fake-bad-url.sh");
        std::fs::write(
            &script_bad_url,
            format!(
                "#!/bin/sh\nsleep 30 &\nprintf '%s %s\\n' \"$$\" \"$!\" > '{}'\necho 'Visit http://insecure.example.test/login'\nwait\n",
                pid_file.display()
            ),
        )
        .expect("write bad url");
        std::fs::set_permissions(&script_bad_url, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let mut bad_ctx = make_ctx("acc-proc-bad", "desktop_owner:local-human", 1, true);
        bad_ctx.spec.binary_name = script_bad_url.display().to_string();
        bad_ctx.spec.login_args.clear();
        bad_ctx.spec.cwd = dir.clone();

        let started_bad = mgr
            .start(bad_ctx, "req-proc-bad".to_owned(), None)
            .await
            .expect("start bad");
        let deadline = Instant::now() + Duration::from_secs(5);
        let final_bad = loop {
            let st = mgr
                .status(
                    "acc-proc-bad",
                    &started_bad.attempt_id,
                    "desktop_owner:local-human",
                    1,
                )
                .await
                .expect("status");
            if st.state.is_terminal() {
                break st;
            }
            assert!(Instant::now() < deadline, "timed out waiting for bad url");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(final_bad.state, ProviderLoginAttemptState::Failed);
        assert_eq!(
            final_bad.reason_code.as_deref(),
            Some("unrecognized_login_output")
        );
        if let Ok(raw_pid) = std::fs::read_to_string(&pid_file) {
            let mut parts = raw_pid.split_whitespace();
            if let (Some(pg), Some(sp)) = (
                parts.next().and_then(|s| s.parse::<u32>().ok()),
                parts.next().and_then(|s| s.parse::<u32>().ok()),
            ) {
                let reap_deadline = Instant::now() + Duration::from_secs(2);
                while (crate::process_group::is_process_group_alive(pg)
                    || crate::process_group::signal_process(sp, "0"))
                    && Instant::now() < reap_deadline
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                assert!(!crate::process_group::is_process_group_alive(pg));
                assert!(!crate::process_group::signal_process(sp, "0"));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multiline_device_code_and_device_verification_url_allowlist() {
        let mut scanner = OutputScanState::new(
            vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
            vec![
                ("auth.openai.com".to_owned(), "/codex/device".to_owned()),
                ("auth.openai.com".to_owned(), "/device".to_owned()),
            ],
            true,
        );
        let scanned = scanner.push_bytes(
            b"Follow these steps to sign in using device code authorization:\n\n1. Open this link in your browser\n   https://auth.openai.com/codex/device\n\n2. Enter this one-time code (expires in 15 minutes)\n\n   WXYZ-12345\n",
        );
        assert!(!scanned.untrusted_url_detected);
        assert_eq!(
            scanned.device_verification_url.as_deref(),
            Some("https://auth.openai.com/codex/device")
        );
        assert_eq!(scanned.device_code.as_deref(), Some("WXYZ-12345"));

        let mut trailing_slash_scan = OutputScanState::new(
            Vec::new(),
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
            true,
        );
        let trailing_res =
            trailing_slash_scan.push_bytes(b"https://auth.openai.com/codex/device/\n");
        assert!(!trailing_res.untrusted_url_detected);
        assert_eq!(
            trailing_res.device_verification_url.as_deref(),
            Some("https://auth.openai.com/codex/device/")
        );

        let mut mixed_scan = OutputScanState::new(
            vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
            true,
        );
        let mixed_res = mixed_scan.push_bytes(
            b"Open https://auth.openai.com/codex/device or https://evil.example/phish\n",
        );
        assert!(mixed_res.untrusted_url_detected);
        assert_eq!(mixed_res.device_verification_url, None);

        let mut non_device_scan = OutputScanState::new(
            vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
            false,
        );
        let warn_res = non_device_scan
            .push_bytes(b"Warning: check status at https://status.openai.com/incidents\n");
        assert!(!warn_res.untrusted_url_detected);
        assert_eq!(warn_res.device_verification_url, None);

        let mut overflow_scan = OutputScanState::new(
            vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
            true,
        );
        let overflow_line = format!(
            "{} https://evil.example/codex/device\n",
            "x".repeat(LOGIN_SCAN_LINE_CAP + 32)
        );
        let overflow_res = overflow_scan.push_bytes(overflow_line.as_bytes());
        assert!(overflow_res.untrusted_url_detected);
        assert_eq!(overflow_res.device_verification_url, None);

        let mut overflow_valid_scan = OutputScanState::new(
            vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
            true,
        );
        let overflow_valid = format!(
            "{} https://auth.openai.com/codex/device\n",
            "y".repeat(LOGIN_SCAN_LINE_CAP + 32)
        );
        let overflow_valid_res = overflow_valid_scan.push_bytes(overflow_valid.as_bytes());
        assert_eq!(overflow_valid_res.device_verification_url, None);

        let mut inline_cue_scan = OutputScanState::new(
            vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
            true,
        );
        let inline_cue_res = inline_cue_scan.push_bytes(
            b"Open https://auth.openai.com/codex/device and enter this one-time code:\nABCD-98765\n",
        );
        assert!(!inline_cue_res.untrusted_url_detected);
        assert_eq!(
            inline_cue_res.device_verification_url.as_deref(),
            Some("https://auth.openai.com/codex/device")
        );
        assert_eq!(inline_cue_res.device_code.as_deref(), Some("ABCD-98765"));

        for bad in [
            "Open https://evil.example/codex/device\n",
            "Open https://@auth.openai.com/codex/device\n",
            "Open https://user:pass@auth.openai.com/codex/device\n",
            "Open https://auth.openai.com/codex/device/%2e%2e/%2e%2e/logout\n",
            "Open https://auth.openai.com/evil/../codex/device\n",
            "Open https://auth.openai.com/codex/device/arbitrary\n",
            "Open https://auth.openai.com/codex/device?token=secret\n",
            "Open https://auth.openai.com/codex/device#frag\n",
            "Open https://auth.openai.com/codex/device-evil\n",
        ] {
            let mut bad_scan = OutputScanState::new(
                vec![("auth.openai.com".to_owned(), "/oauth/authorize".to_owned())],
                vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())],
                true,
            );
            let res = bad_scan.push_bytes(bad.as_bytes());
            assert!(res.untrusted_url_detected, "expected untrusted for: {bad}");
            assert!(res.device_verification_url.is_none());
        }

        assert_eq!(
            extract_standalone_device_user_code("ABCD-1234"),
            Some("ABCD-1234".to_owned())
        );
        assert_eq!(
            extract_standalone_device_user_code("ABCD-12345"),
            Some("ABCD-12345".to_owned())
        );
        for non_code in [
            "not-a-code",
            "sk-ant-api03-secret",
            "https://auth.openai.com/device",
            "550e8400-e29b-41d4-a716-446655440000",
            "ABC",
        ] {
            assert_eq!(extract_standalone_device_user_code(non_code), None);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ssh_attach_owner_receives_multiline_device_code_and_rejects_untrusted_device_url() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-login-dev-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("mkdir");

        let ok_script = dir.join("device-ok.sh");
        std::fs::write(
            &ok_script,
            "#!/bin/sh\necho '1. Open this link'\necho '   https://auth.openai.com/codex/device'\necho ''\necho '2. Enter this one-time code'\necho '   QWER-67890'\nsleep 0.3\nexit 0\n",
        )
        .expect("write ok");
        std::fs::set_permissions(&ok_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");

        let mgr = ProviderLoginSessionManager::new(
            Arc::new(ProcessLoginRunner),
            Duration::from_secs(10),
            Duration::from_millis(200),
            1_000,
        );

        let mut ctx = make_ctx("acc-ssh-dev", "ssh_attach:s-1", 1, true);
        ctx.spec.binary_name = ok_script.display().to_string();
        ctx.spec.login_args.clear();
        ctx.spec.cwd = dir.clone();
        ctx.spec.interaction = ProviderLoginInteraction::DeviceCode;
        ctx.spec.allowed_device_verification_origins =
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())];

        let started = mgr
            .start(ctx, "req-ssh-dev".to_owned(), None)
            .await
            .expect("start");
        let mut saw_url_and_code = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let st = mgr
                .status("acc-ssh-dev", &started.attempt_id, "ssh_attach:s-1", 1)
                .await
                .expect("status");
            if st.device_user_code.as_deref() == Some("QWER-67890")
                && st.device_verification_url.as_deref()
                    == Some("https://auth.openai.com/codex/device")
            {
                saw_url_and_code = true;
            }
            if st.state.is_terminal() {
                break;
            }
            assert!(Instant::now() < deadline, "timed out");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(saw_url_and_code);

        let bad_script = dir.join("device-bad.sh");
        std::fs::write(
            &bad_script,
            "#!/bin/sh\necho 'Open https://evil.example/codex/device'\nsleep 30\n",
        )
        .expect("write bad");
        std::fs::set_permissions(&bad_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        let mut bad_ctx = make_ctx("acc-ssh-bad", "ssh_attach:s-1", 1, true);
        bad_ctx.spec.binary_name = bad_script.display().to_string();
        bad_ctx.spec.login_args.clear();
        bad_ctx.spec.cwd = dir.clone();
        bad_ctx.spec.interaction = ProviderLoginInteraction::DeviceCode;
        bad_ctx.spec.allowed_device_verification_origins =
            vec![("auth.openai.com".to_owned(), "/codex/device".to_owned())];
        let started_bad = mgr
            .start(bad_ctx, "req-ssh-bad".to_owned(), None)
            .await
            .expect("start bad");
        let deadline = Instant::now() + Duration::from_secs(5);
        let final_bad = loop {
            let st = mgr
                .status("acc-ssh-bad", &started_bad.attempt_id, "ssh_attach:s-1", 1)
                .await
                .expect("status");
            if st.state.is_terminal() {
                break st;
            }
            assert!(Instant::now() < deadline, "timed out bad");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(final_bad.state, ProviderLoginAttemptState::Failed);
        assert_eq!(
            final_bad.reason_code.as_deref(),
            Some("unrecognized_login_output")
        );
        assert_eq!(final_bad.device_verification_url, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ssh_attach_callback_relay_binds_owner_and_redacts_expected_oauth_state() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-login-state-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let secret_state = "rfc9700-state-secret-42";
        let script = dir.join("oauth-state.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho 'https://claude.ai/oauth/authorize?client_id=test&state={secret_state}&redirect_uri=http%3A%2F%2F127.0.0.1%3A45678%2Fauth%2Fcallback'\nsleep 5\n"
            ),
        )
        .expect("write");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let mgr = ProviderLoginSessionManager::new(
            Arc::new(ProcessLoginRunner),
            Duration::from_secs(10),
            Duration::from_millis(200),
            1_000,
        );
        let mut ctx = make_ctx("acc-ssh-oauth", "ssh_attach:s-owner", 1, true);
        ctx.spec.binary_name = script.display().to_string();
        ctx.spec.login_args.clear();
        ctx.spec.cwd = dir.clone();
        ctx.spec.allowed_oauth_origins =
            vec![("claude.ai".to_owned(), "/oauth/authorize".to_owned())];

        let started = mgr
            .start(ctx, "req-ssh-oauth".to_owned(), None)
            .await
            .expect("start");
        let deadline = Instant::now() + Duration::from_secs(5);
        let active = loop {
            match mgr.begin_loopback_callback_relay(&started.attempt_id, "ssh_attach:s-owner") {
                Ok(sess) => break sess,
                Err(ProviderLoginError::Conflict("callback_listener_unavailable")) => {
                    assert!(Instant::now() < deadline, "timed out waiting for listener");
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(other) => panic!("unexpected relay begin error: {other:?}"),
            }
        };
        assert_eq!(active.assigned_port, 45678);
        assert_eq!(active.assigned_path, "/auth/callback");
        assert_eq!(active.expected_oauth_state.as_deref(), Some(secret_state));
        let debug_repr = format!("{active:?}");
        assert!(debug_repr.contains("[REDACTED]"));
        assert!(!debug_repr.contains(secret_state));
        mgr.finish_loopback_callback_relay(&started.attempt_id, false);

        assert_eq!(
            mgr.begin_loopback_callback_relay(&started.attempt_id, "ssh_attach:s-other"),
            Err(ProviderLoginError::Forbidden)
        );
        assert_eq!(
            mgr.begin_loopback_callback_relay(&started.attempt_id, "mobile:readonly:d-1"),
            Err(ProviderLoginError::Forbidden)
        );
        let st = mgr
            .status(
                "acc-ssh-oauth",
                &started.attempt_id,
                "ssh_attach:s-owner",
                1,
            )
            .await
            .expect("status");
        assert!(st.authorization_url.is_some());
        let serialized = serde_json::to_string(&st).expect("json");
        assert!(!serialized.contains("expectedOauthState"));
        assert!(!serialized.contains("expected_oauth_state"));

        let _ = mgr
            .cancel(
                "acc-ssh-oauth",
                &started.attempt_id,
                "ssh_attach:s-owner",
                1,
            )
            .await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn status_with_binding_cancels_attempt_as_stale_when_profile_dir_or_provider_changes() {
        let runner = Arc::new(FakeRunner::new(
            true,
            ProviderLoginVerificationState::Verified,
        ));
        let mgr = ProviderLoginSessionManager::new(
            runner,
            Duration::from_secs(30),
            Duration::from_millis(200),
            1_500,
        );
        let original_dir = PathBuf::from("/tmp/af-profile-a");
        let changed_dir = PathBuf::from("/tmp/af-profile-b");

        let mut ctx = make_ctx("acc-bind-1", "desktop_owner:local-human", 1, true);
        ctx.profile_dir = Some(original_dir.clone());
        let started = mgr
            .start(ctx, "req-bind-1".to_owned(), None)
            .await
            .expect("start");

        let ok = mgr
            .status_with_binding(
                "acc-bind-1",
                &started.attempt_id,
                "desktop_owner:local-human",
                1,
                LoginAttemptBindingCheck::Valid {
                    provider_id: "provider-alpha",
                    profile_dir: Some(original_dir.as_path()),
                },
            )
            .await
            .expect("matching binding stays active");
        assert_eq!(ok.state, ProviderLoginAttemptState::AwaitingUser);

        let err = mgr
            .status_with_binding(
                "acc-bind-1",
                &started.attempt_id,
                "desktop_owner:local-human",
                1,
                LoginAttemptBindingCheck::Valid {
                    provider_id: "provider-alpha",
                    profile_dir: Some(changed_dir.as_path()),
                },
            )
            .await
            .expect_err("changed profile_dir must be stale");
        assert_eq!(err, ProviderLoginError::StaleAttempt);

        let after = mgr
            .status(
                "acc-bind-1",
                &started.attempt_id,
                "desktop_owner:local-human",
                1,
            )
            .await
            .expect("cancelled terminal state remains readable");
        assert_eq!(after.state, ProviderLoginAttemptState::Cancelled);
        assert_eq!(after.reason_code.as_deref(), Some("profile_dir_changed"));

        let mut ctx2 = make_ctx("acc-bind-2", "desktop_owner:local-human", 1, true);
        ctx2.profile_dir = Some(original_dir.clone());
        let started2 = mgr
            .start(ctx2, "req-bind-2".to_owned(), None)
            .await
            .expect("start second");
        let err_provider = mgr
            .status_with_binding(
                "acc-bind-2",
                &started2.attempt_id,
                "desktop_owner:local-human",
                1,
                LoginAttemptBindingCheck::Valid {
                    provider_id: "provider-beta",
                    profile_dir: Some(original_dir.as_path()),
                },
            )
            .await
            .expect_err("changed provider_id must be stale");
        assert_eq!(err_provider, ProviderLoginError::StaleAttempt);

        let mut ctx3 = make_ctx("acc-bind-3", "desktop_owner:local-human", 1, true);
        ctx3.profile_dir = Some(original_dir.clone());
        let started3 = mgr
            .start(ctx3, "req-bind-3".to_owned(), None)
            .await
            .expect("start third");

        let mut ctx3_changed = make_ctx("acc-bind-3", "desktop_owner:local-human", 1, true);
        ctx3_changed.profile_dir = Some(changed_dir.clone());
        let superseded = mgr
            .start(ctx3_changed, "req-bind-3".to_owned(), None)
            .await
            .expect("changed binding starts fresh attempt instead of reusing stale");
        assert_ne!(superseded.attempt_id, started3.attempt_id);
        assert_eq!(superseded.deduplicated, Some(false));

        let old3 = mgr
            .status(
                "acc-bind-3",
                &started3.attempt_id,
                "desktop_owner:local-human",
                1,
            )
            .await
            .expect("old superseded attempt");
        assert_eq!(old3.state, ProviderLoginAttemptState::Cancelled);
        assert_eq!(old3.reason_code.as_deref(), Some("profile_dir_changed"));

        mgr.cancel_stale_for_relay(
            &superseded.attempt_id,
            "desktop_owner:local-human",
            "profile_dir_changed",
            "Cancelled on relay binding drift.",
        )
        .await;
        let relayed_cancelled = mgr
            .status(
                "acc-bind-3",
                &superseded.attempt_id,
                "desktop_owner:local-human",
                1,
            )
            .await
            .expect("relay cancelled attempt");
        assert_eq!(
            relayed_cancelled.state,
            ProviderLoginAttemptState::Cancelled
        );
    }
}
