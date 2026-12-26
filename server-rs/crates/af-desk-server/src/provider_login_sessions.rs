use std::collections::BTreeMap;
use std::collections::HashMap;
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
use tokio::sync::Notify;
use uuid::Uuid;

use crate::process_group::{
    is_process_group_alive, is_safe_child_pgid, reap_child_process_group, signal_process_group,
};

pub const PROVIDER_LOGIN_DEFAULT_POLL_INTERVAL_MS: u64 = 1_500;
pub const PROVIDER_LOGIN_DEFAULT_REAP_GRACE: Duration = Duration::from_millis(500);
pub const PROVIDER_LOGIN_MAX_DEVICE_CODE_LEN: usize = 64;
pub const PROVIDER_LOGIN_MAX_MESSAGE_LEN: usize = 240;
pub const PROVIDER_LOGIN_MAX_TERMINAL_RECORDS: usize = 256;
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
}

#[derive(Debug, Clone)]
pub struct ProviderLoginStartContext {
    pub account_id: String,
    pub owner_session: String,
    pub auth_generation: u64,
    pub spec: ProviderLoginSpec,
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
            .stdout(Stdio::null())
            .stderr(Stdio::null());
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
        let pgid = child.id().filter(|&id| is_safe_child_pgid(id));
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
    mut resp: ProviderLoginSessionResponse,
    actor: &str,
) -> ProviderLoginSessionResponse {
    if !actor.starts_with("desktop_owner:")
        || resp.interaction != ProviderLoginInteraction::DeviceCode
    {
        resp.device_user_code = None;
    } else {
        resp.device_user_code = resp
            .device_user_code
            .as_deref()
            .and_then(sanitize_device_user_code);
    }
    resp.message = resp.message.as_deref().and_then(sanitize_message);
    resp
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

fn format_expiry(ttl: Duration) -> String {
    let millis = ttl.as_millis().min(i64::MAX as u128) as i64;
    (Utc::now() + chrono::Duration::milliseconds(millis)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct RequestDedupKey {
    owner_session: String,
    account_id: String,
    auth_generation: u64,
    request_id: String,
}

struct AttemptRecord {
    attempt_id: String,
    account_id: String,
    owner_session: String,
    request_id: String,
    auth_generation: u64,
    state: ProviderLoginAttemptState,
    interaction: ProviderLoginInteraction,
    verification_state: ProviderLoginVerificationState,
    expires_at: String,
    deadline: Instant,
    device_user_code: Option<String>,
    reason_code: Option<String>,
    message: Option<String>,
    recheck_required: Option<bool>,
    pgid: Option<u32>,
    cancel_notify: Arc<Notify>,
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
    ) -> Option<(Option<u32>, Arc<Notify>)> {
        let record = self.attempts.get_mut(attempt_id)?;
        if !record.transition_to(next_state) {
            return None;
        }
        record.device_user_code = None;
        record.reason_code = reason_code;
        record.message = message;
        record.recheck_required = recheck_required;
        self.terminal_order_seq = self.terminal_order_seq.saturating_add(1);
        record.completed_order = self.terminal_order_seq;
        let account_id = record.account_id.clone();
        let pgid = record.pgid.take().filter(|&id| is_safe_child_pgid(id));
        let notify = Arc::clone(&record.cancel_notify);
        if self.active_by_account.get(&account_id).map(String::as_str) == Some(attempt_id) {
            self.active_by_account.remove(&account_id);
        }
        self.prune_terminal_records();
        Some((pgid, notify))
    }

    fn sweep_expired(&mut self, now: Instant) -> Vec<(Option<u32>, Arc<Notify>)> {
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
            if let Some(reap_item) = self.mark_terminal(
                &attempt_id,
                ProviderLoginAttemptState::Expired,
                Some("login_expired".to_owned()),
                Some("Login session expired. Recheck account status before retrying.".to_owned()),
                Some(true),
            ) {
                to_reap.push(reap_item);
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
        let drop_ids: std::collections::HashSet<String> = terminals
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

    pub async fn start(
        &self,
        ctx: ProviderLoginStartContext,
        request_id: String,
        generation_reader: Option<AuthGenerationReader>,
    ) -> Result<ProviderLoginSessionResponse, ProviderLoginError> {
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
                    request_id: request_id.clone(),
                };
                if let Some(existing_id) = inner.by_request_id.get(&dedup_key).cloned()
                    && let Some(existing) = inner.attempts.get(&existing_id)
                {
                    let resp = sanitize_response_for_actor(
                        existing.to_response(Some(true)),
                        &ctx.owner_session,
                    );
                    (expired, None, Ok(Err(resp)))
                } else {
                    let mut stale_to_reap = None;
                    let mut early_done = None;
                    if let Some(active_id) = inner.active_by_account.get(&ctx.account_id).cloned()
                        && let Some(active) = inner.attempts.get(&active_id)
                        && !active.state.is_terminal()
                    {
                        if active.auth_generation != ctx.auth_generation {
                            stale_to_reap = inner.mark_terminal(
                                &active_id,
                                ProviderLoginAttemptState::Cancelled,
                                Some("auth_generation_changed".to_owned()),
                                Some(
                                    "Previous login attempt was superseded by a new auth generation."
                                        .to_owned(),
                                ),
                                Some(true),
                            );
                        } else if active.owner_session != ctx.owner_session {
                            early_done = Some(Err(ProviderLoginError::Conflict(
                                "login_already_in_progress",
                            )));
                        } else {
                            let resp = sanitize_response_for_actor(
                                active.to_response(Some(true)),
                                &ctx.owner_session,
                            );
                            early_done = Some(Ok(Err(resp)));
                        }
                    }
                    if let Some(done) = early_done {
                        (expired, stale_to_reap, done)
                    } else {
                        let attempt_id = format!("att-{}", Uuid::new_v4().simple());
                        let cancel_notify = Arc::new(Notify::new());
                        let record = AttemptRecord {
                            attempt_id: attempt_id.clone(),
                            account_id: ctx.account_id.clone(),
                            owner_session: ctx.owner_session.clone(),
                            request_id: request_id.clone(),
                            auth_generation: ctx.auth_generation,
                            state: ProviderLoginAttemptState::Starting,
                            interaction: ctx.spec.interaction,
                            verification_state: ProviderLoginVerificationState::Unverified,
                            expires_at: format_expiry(self.ttl),
                            deadline: now + self.ttl,
                            device_user_code: None,
                            reason_code: None,
                            message: None,
                            recheck_required: None,
                            pgid: None,
                            cancel_notify: Arc::clone(&cancel_notify),
                            generation_reader,
                            completed_order: 0,
                        };
                        inner.by_request_id.insert(dedup_key, attempt_id.clone());
                        inner
                            .active_by_account
                            .insert(ctx.account_id.clone(), attempt_id.clone());
                        inner.attempts.insert(attempt_id.clone(), record);
                        (expired, stale_to_reap, Ok(Ok((attempt_id, cancel_notify))))
                    }
                }
            }
        };

        self.reap_batch(expired_reaps).await;
        if let Some((pgid, notify)) = stale_reap {
            notify.notify_waiters();
            reap_child_process_group(pgid, self.reap_grace).await;
        }

        let (attempt_id, cancel_notify) = match placeholder_or_done {
            Ok(Ok(p)) => p,
            Ok(Err(resp)) => return Ok(resp),
            Err(err) => return Err(err),
        };
        let spawned = match self.runner.spawn_login(&ctx) {
            Ok(spawned) => spawned,
            Err(err) => {
                let (_, _, msg) = err.status_and_code();
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let _ = inner.mark_terminal(
                    &attempt_id,
                    ProviderLoginAttemptState::Failed,
                    Some("login_spawn_failed".to_owned()),
                    Some(msg.to_owned()),
                    Some(true),
                );
                return Err(err);
            }
        };

        let safe_pgid = spawned.pgid.filter(|&id| is_safe_child_pgid(id));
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
                early_reap = Some(safe_pgid);
                deadline = Instant::now();
                inner.attempts.get(&attempt_id).map(|rec| {
                    sanitize_response_for_actor(rec.to_response(Some(false)), &ctx.owner_session)
                })
            } else {
                early_reap = None;
                let rec = inner
                    .attempts
                    .get_mut(&attempt_id)
                    .expect("attempt inserted");
                rec.interaction = spawned.interaction;
                rec.verification_state = spawned.verification_state;
                rec.device_user_code = spawned.device_user_code;
                rec.pgid = safe_pgid;
                let _ = rec.transition_to(ProviderLoginAttemptState::AwaitingUser);
                deadline = rec.deadline;
                Some(sanitize_response_for_actor(
                    rec.to_response(Some(false)),
                    &ctx.owner_session,
                ))
            }
        };

        if let Some(pgid_to_reap) = early_reap {
            reap_child_process_group(pgid_to_reap, self.reap_grace).await;
            if let Some(mut c) = child.take() {
                let _ = c.wait().await;
            }
            return response.ok_or(ProviderLoginError::ShuttingDown);
        }

        let inner_arc = Arc::clone(&self.inner);
        let runner_arc = Arc::clone(&self.runner);
        let watch_args = WatchAttemptArgs {
            inner: inner_arc,
            runner: runner_arc,
            attempt_id: attempt_id.clone(),
            ctx,
            child,
            pgid: safe_pgid,
            deadline,
            cancel_notify,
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
                Some(rec) if rec.auth_generation != current_auth_generation => {
                    let should_cancel = !rec.state.is_terminal();
                    let stale = if should_cancel {
                        inner.mark_terminal(
                            attempt_id,
                            ProviderLoginAttemptState::Cancelled,
                            Some("auth_generation_changed".to_owned()),
                            Some(
                                "Login attempt is stale because auth generation changed."
                                    .to_owned(),
                            ),
                            Some(true),
                        )
                    } else {
                        None
                    };
                    (stale, Err(ProviderLoginError::StaleAttempt))
                }
                Some(rec) => (
                    None,
                    Ok(sanitize_response_for_actor(
                        rec.to_response(None),
                        owner_session,
                    )),
                ),
            };
            (expired, outcome_and_reap.0, outcome_and_reap.1)
        };
        self.reap_batch(expired).await;
        if let Some((pgid, notify)) = stale_reap {
            notify.notify_waiters();
            reap_child_process_group(pgid, self.reap_grace).await;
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
                        Ok(sanitize_response_for_actor(
                            rec.to_response(None),
                            owner_session,
                        ))
                    };
                    (reap_target, outcome)
                }
            };
            (expired, outcome_and_reap.0, outcome_and_reap.1)
        };
        self.reap_batch(expired).await;
        if let Some((pgid, notify)) = reap_target {
            notify.notify_waiters();
            reap_child_process_group(pgid, self.reap_grace).await;
        }
        outcome
    }

    pub fn shutdown(&self) {
        let targets = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.shutting_down = true;
            let active_ids: Vec<String> = inner.active_by_account.values().cloned().collect();
            let mut collected = Vec::with_capacity(active_ids.len());
            for attempt_id in active_ids {
                if let Some(target) = inner.mark_terminal(
                    &attempt_id,
                    ProviderLoginAttemptState::Cancelled,
                    Some("server_shutdown".to_owned()),
                    Some(
                        "Login attempt ended during server shutdown. Recheck account status."
                            .to_owned(),
                    ),
                    Some(true),
                ) {
                    collected.push(target);
                }
            }
            collected
        };
        for (pgid, notify) in targets {
            notify.notify_waiters();
            #[cfg(unix)]
            if let Some(pgid) = pgid.filter(|&id| is_safe_child_pgid(id)) {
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
            #[cfg(not(unix))]
            let _ = pgid;
        }
    }

    async fn reap_batch(&self, items: Vec<(Option<u32>, Arc<Notify>)>) {
        for (pgid, notify) in items {
            notify.notify_waiters();
            reap_child_process_group(pgid, self.reap_grace).await;
        }
    }

    async fn watch_attempt(args: WatchAttemptArgs) {
        let WatchAttemptArgs {
            inner,
            runner,
            attempt_id,
            ctx,
            mut child,
            pgid,
            deadline,
            cancel_notify,
            reap_grace,
        } = args;
        enum WaitOutcome {
            Exited(bool),
            Cancelled,
            Expired,
        }

        let outcome = if let Some(ref mut c) = child {
            tokio::select! {
                status = c.wait() => {
                    WaitOutcome::Exited(status.is_ok_and(|s| s.success()))
                }
                () = cancel_notify.notified() => WaitOutcome::Cancelled,
                () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                    WaitOutcome::Expired
                }
            }
        } else {
            tokio::select! {
                () = cancel_notify.notified() => WaitOutcome::Cancelled,
                () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                    WaitOutcome::Expired
                }
            }
        };

        match outcome {
            WaitOutcome::Cancelled => {
                reap_child_process_group(pgid, reap_grace).await;
                if let Some(mut c) = child.take() {
                    let _ = c.wait().await;
                }
            }
            WaitOutcome::Expired => {
                let target = {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    guard.mark_terminal(
                        &attempt_id,
                        ProviderLoginAttemptState::Expired,
                        Some("login_expired".to_owned()),
                        Some(
                            "Login session expired. Recheck account status before retrying."
                                .to_owned(),
                        ),
                        Some(true),
                    )
                };
                if let Some((to_reap, notify)) = target {
                    notify.notify_waiters();
                    reap_child_process_group(to_reap.or(pgid), reap_grace).await;
                } else {
                    reap_child_process_group(pgid, reap_grace).await;
                }
                if let Some(mut c) = child.take() {
                    let _ = c.wait().await;
                }
            }
            WaitOutcome::Exited(exit_ok) => {
                let generation_reader = {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(rec) = guard.attempts.get_mut(&attempt_id) else {
                        return;
                    };
                    if rec.state.is_terminal() {
                        return;
                    }
                    if let Some(ref reader) = rec.generation_reader
                        && reader() != Some(rec.auth_generation)
                    {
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
                    if !exit_ok {
                        let _ = guard.mark_terminal(
                            &attempt_id,
                            ProviderLoginAttemptState::Failed,
                            Some("cli_exit_nonzero".to_owned()),
                            Some("Official CLI login did not complete.".to_owned()),
                            Some(true),
                        );
                        return;
                    }
                    if !rec.transition_to(ProviderLoginAttemptState::Verifying) {
                        return;
                    }
                    rec.device_user_code = None;
                    rec.generation_reader.clone()
                };

                let verification = tokio::select! {
                    result = runner.verify_after_exit(&ctx) => Some(result),
                    () = cancel_notify.notified() => None,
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

                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                let Some(rec) = guard.attempts.get_mut(&attempt_id) else {
                    return;
                };
                if rec.state != ProviderLoginAttemptState::Verifying {
                    return;
                }
                if let Some(ref reader) = generation_reader
                    && reader() != Some(rec.auth_generation)
                {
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
                            result.message.as_deref().and_then(sanitize_message),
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
                        .and_then(sanitize_message)
                        .or_else(|| Some("Account verification did not confirm login.".to_owned())),
                    Some(true),
                );
            }
        }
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
    attempt_id: String,
    ctx: ProviderLoginStartContext,
    child: Option<tokio::process::Child>,
    pgid: Option<u32>,
    deadline: Instant,
    cancel_notify: Arc<Notify>,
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
            let pgid = child.id().filter(|&id| is_safe_child_pgid(id));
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
        let cancel_deadline = Instant::now() + Duration::from_secs(2);
        while is_process_group_alive(pgid) {
            assert!(
                Instant::now() < cancel_deadline,
                "cancelled login process group still alive"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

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
        tokio::time::sleep(Duration::from_millis(250)).await;
        let expired = exp_mgr
            .status(
                "acc-e",
                &exp_started.attempt_id,
                "desktop_owner:local-human",
                1,
            )
            .await
            .expect("expired status");
        assert_eq!(expired.state, ProviderLoginAttemptState::Expired);
        assert_eq!(expired.recheck_required, Some(true));
        let exp_deadline = Instant::now() + Duration::from_secs(2);
        while is_process_group_alive(exp_pgid) {
            assert!(
                Instant::now() < exp_deadline,
                "expired login process group still alive"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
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
                let pgid = child.id().filter(|&id| is_safe_child_pgid(id));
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
        mgr.shutdown();
        let shutdown_deadline = Instant::now() + Duration::from_secs(2);
        while is_process_group_alive(pgid) {
            assert!(
                Instant::now() < shutdown_deadline,
                "shutdown login process group still alive"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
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
        assert_eq!(ssh.device_user_code, None);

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
}
