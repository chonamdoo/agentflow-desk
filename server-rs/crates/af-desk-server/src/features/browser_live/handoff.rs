use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::personal_web_sessions::{NewPersonalWebSession, PersonalWebSessionRow};
use af_desk_db::write::{now_iso, now_millis};
use af_vault::VaultError;
use bytes::Bytes;
use http::{Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use crate::auth::IngressMode;
use crate::capability::{Capability, Reason};
use crate::features::browser_core::handoff::{
    HandoffState, HandoffStateMachine, SessionPersistenceMode, constant_time_eq,
    reject_forbidden_handoff_input,
};
use crate::features::browser_core::policy::PolicyError;
use crate::features::browser_core::public_read::{
    ExtractionOutcome, PublicReadAction, PublicReadPolicyError, PublicSitePolicy,
    WebHandoffSitePolicy, classify_extraction_outcome, detect_block_screen, matches_allowed_path,
    parse_public_read_action, parse_public_sites_from_scope_json, resolve_requested_fields,
    validate_public_site_policy,
};
use crate::features::browser_core::redaction::{
    apply_redaction_masks_rgba, has_active_sensitive_fields, has_sensitive_inputs_in_html,
    validate_screenshot_redaction,
};
use crate::features::browser_core::wall::WallKind;
use crate::qa_browser::png_diff::{decode_png, encode_rgba_png_bytes};
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

use super::bots_routes::detect_wall_from_inspection;
use super::cdp::LiveCdpClient;
use super::egress::{EgressMode, LiveChromeProcess};
use super::session_store::ProtectedWebSessionStore;
use super::workbench_routes::live_error_response;
use super::{LiveBrowserError, LiveBrowserManager, LiveBrowserResult, is_safe_browser_id};

const MAX_HANDOFF_BODY: usize = 16 * 1024;

pub(super) struct IsolatedChromeSession {
    pub(super) process: LiveChromeProcess,
    pub(super) cdp: Arc<LiveCdpClient>,
}

impl IsolatedChromeSession {
    pub(crate) async fn close_and_wipe(self) {
        self.cdp.close().await;
        self.process.stop().await;
    }
}

pub(crate) struct ActiveHandoff {
    pub(crate) handoff_id: String,
    pub(crate) owner: String,
    pub(crate) owner_binding: String,
    pub(crate) bot_id: String,
    pub(crate) site: PublicSitePolicy,
    pub(crate) handoff_policy: WebHandoffSitePolicy,
    pub(crate) canonical_origin: String,
    pub(crate) target_url: String,
    pub(crate) account_id: String,
    pub(crate) persistence_mode: SessionPersistenceMode,
    pub(crate) retention_ttl_secs: Option<u64>,
    pub(crate) bot_policy_epoch: i64,
    pub(crate) bot_binding_generation: i64,
    pub(crate) estop_epoch: i64,
    pub(crate) state_machine: HandoffStateMachine,
    pub(crate) control_lease_token: Option<String>,
    pub(crate) deadline: Instant,
    pub(crate) watchdog: Option<tokio::task::JoinHandle<()>>,
    pub(super) browser: Option<IsolatedChromeSession>,
    pub(crate) owner_inputs_dispatched: u64,
    pub(crate) non_owner_inputs_blocked: Arc<AtomicU64>,
    pub(crate) screenshots_recorded: AtomicU64,
    pub(crate) model_transmissions: AtomicU64,
}

impl ActiveHandoff {
    pub(crate) fn is_expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub(crate) async fn close_browser(&mut self) {
        if let Some(browser) = self.browser.take() {
            browser.close_and_wipe().await;
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffStartRequest {
    bot_id: String,
    site_id: String,
    account_id: String,
    url: String,
    #[serde(default)]
    persistence_mode: SessionPersistenceMode,
    #[serde(default)]
    ttl_secs: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffClaimRequest {
    handoff_id: String,
    #[serde(default)]
    login_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffInputRequest {
    handoff_id: String,
    control_lease_token: String,
    input: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffCompleteRequest {
    handoff_id: String,
    control_lease_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffCancelRequest {
    handoff_id: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffReadRequest {
    web_session_id: String,
    bot_id: String,
    site_id: String,
    account_id: String,
    action: String,
    url: String,
    #[serde(default)]
    requested_fields: Option<Vec<String>>,
    #[serde(default)]
    include_screenshot: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffEndTaskRequest {
    web_session_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffLogoutRequest {
    #[serde(default)]
    web_session_id: Option<String>,
    #[serde(default)]
    bot_id: Option<String>,
    #[serde(default)]
    site_id: Option<String>,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    attempt_remote_logout: bool,
}

fn structured_error(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    outcome: &'static str,
    message: &str,
    extra: Value,
) -> Response<Full<Bytes>> {
    let mut payload = json!({
        "ok": false,
        "outcome": outcome,
        "error": {
            "code": code,
            "message": message,
        },
        "observedAt": now_iso(),
    });
    if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
}

fn policy_error_response(
    ctx: &Batch3Context<'_>,
    err: PublicReadPolicyError,
) -> Response<Full<Bytes>> {
    let status = match &err {
        PublicReadPolicyError::Policy(PolicyError::CredentialFillForbidden { .. })
        | PublicReadPolicyError::Policy(PolicyError::BlockedSsrf { .. })
        | PublicReadPolicyError::Policy(PolicyError::OriginNotAllowed { .. })
        | PublicReadPolicyError::MutatingActionForbidden { .. }
        | PublicReadPolicyError::AutomationNotVerified { .. }
        | PublicReadPolicyError::ActionNotAllowed { .. }
        | PublicReadPolicyError::PathNotAllowed { .. } => StatusCode::FORBIDDEN,
        PublicReadPolicyError::Policy(_)
        | PublicReadPolicyError::UnknownAction { .. }
        | PublicReadPolicyError::InvalidSitePolicy { .. }
        | PublicReadPolicyError::InvalidRequestedFields { .. } => StatusCode::UNPROCESSABLE_ENTITY,
    };
    structured_error(
        ctx,
        status,
        err.code(),
        "policy_denied",
        &err.to_string(),
        json!({}),
    )
}

type BoxedResponse = Box<Response<Full<Bytes>>>;

fn ensure_local_owner(ctx: &Batch3Context<'_>) -> Result<(), BoxedResponse> {
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return Err(Box::new(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "owner_required",
            "owner_required",
            "Local owner required for direct web login handoff",
            json!({}),
        )));
    }
    Ok(())
}

async fn resolve_owner_identity(
    ctx: &Batch3Context<'_>,
) -> Result<(String, String), BoxedResponse> {
    let b1 = ctx.as_batch1();
    match run_db(ctx.db, |db| db.personal_install_owner(false)).await {
        Ok(Some(pair)) => Ok(pair),
        Ok(None) => Err(Box::new(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "owner_required",
            "owner_required",
            "Install owner is not registered",
            json!({}),
        ))),
        Err(err) => Err(Box::new(db_error_response(err, &b1))),
    }
}

fn parse_body<T: for<'de> Deserialize<'de>>(ctx: &Batch3Context<'_>) -> Result<T, BoxedResponse> {
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_HANDOFF_BODY {
        return Err(Box::new(structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid web handoff request",
            json!({}),
        )));
    }
    serde_json::from_slice(ctx.body).map_err(|_| {
        Box::new(structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid web handoff payload",
            json!({}),
        ))
    })
}

fn resolve_manager(ctx: &Batch3Context<'_>) -> Result<Arc<LiveBrowserManager>, BoxedResponse> {
    let Some(manager) = ctx.state.live_browser() else {
        return Err(Box::new(live_error_response(
            LiveBrowserError::unavailable(
                Capability::PersonalWebHandoff,
                Reason::MissingDependency,
                "Headless browser manager unavailable",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    if !manager.has_browser_binary() {
        return Err(Box::new(live_error_response(
            LiveBrowserError::unavailable(
                Capability::PersonalWebHandoff,
                Reason::MissingDependency,
                "Headless browser binary is unavailable",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(manager)
}

async fn verify_handoff_policy_unchanged(
    ctx: &Batch3Context<'_>,
    handoff: &ActiveHandoff,
) -> Result<(), BoxedResponse> {
    let b1 = ctx.as_batch1();
    let bid = handoff.bot_id.clone();
    let current = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return Err(Box::new(db_error_response(err, &b1))),
    };
    let site_still_valid = current.has_read_capability
        && parse_public_sites_from_scope_json(current.read_scope_json.as_deref())
            .into_iter()
            .any(|s| s == handoff.site);
    if current.estop
        || current.estop_epoch != handoff.estop_epoch
        || current.policy_epoch != handoff.bot_policy_epoch
        || current.binding_generation != handoff.bot_binding_generation
        || !site_still_valid
    {
        let code = if current.estop {
            "estop_active"
        } else {
            "permission_changed"
        };
        return Err(Box::new(structured_error(
            ctx,
            StatusCode::CONFLICT,
            code,
            code,
            "Bot permissions or emergency stop changed during handoff",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        )));
    }
    Ok(())
}

fn is_valid_account_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed == raw
        && trimmed.len() <= 128
        && !trimmed.chars().any(char::is_control)
}

fn matches_handoff_login_or_read_path(
    path: &str,
    site: &PublicSitePolicy,
    handoff: &WebHandoffSitePolicy,
) -> bool {
    matches_allowed_path(path, &site.allowed_path_patterns)
        || matches_allowed_path(path, &handoff.login_path_patterns)
}

fn make_control_lease_token() -> String {
    format!(
        "handoff-lease-{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

async fn launch_isolated_chrome(
    manager: &LiveBrowserManager,
    prepopulated_profile: Option<std::path::PathBuf>,
) -> LiveBrowserResult<IsolatedChromeSession> {
    let binary = manager
        .resolve_binary_for(Capability::PersonalWebHandoff)
        .await?;
    let profile_dir = match prepopulated_profile {
        Some(dir) => dir,
        None => manager.fresh_profile_dir(),
    };
    let mut process = LiveChromeProcess::launch(
        &binary,
        profile_dir,
        EgressMode::Bot {
            #[cfg(feature = "test-support")]
            allowed_test_ports: manager.allowed_test_bot_ports_arc(),
        },
    )
    .await?;
    let (port, path) = match process.wait_debugging_endpoint().await {
        Ok(ep) => ep,
        Err(err) => {
            process.stop().await;
            return Err(err);
        }
    };
    let cdp = match LiveCdpClient::connect(port, &path).await {
        Ok(client) => Arc::new(client),
        Err(err) => {
            process.stop().await;
            return Err(err);
        }
    };
    cdp.stop_screencast().await;
    Ok(IsolatedChromeSession { process, cdp })
}

pub async fn handle_handoff_start(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffStartRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.bot_id)
        || !is_safe_browser_id(&req.site_id)
        || !is_valid_account_id(&req.account_id)
    {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid bot, site, or account identifier",
            json!({}),
        );
    }
    let (owner, owner_binding) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };

    let b1 = ctx.as_batch1();
    let bid = req.bot_id.clone();
    let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };
    if policy.estop {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "estop_active",
            "estop_active",
            "Emergency stop is active; direct web login handoff is blocked",
            json!({}),
        );
    }
    if !policy.has_read_capability {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "browser_read_capability_required",
            "policy_denied",
            "Bot lacks browser.read capability",
            json!({}),
        );
    }

    let sites = parse_public_sites_from_scope_json(policy.read_scope_json.as_deref());
    let Some(site) = sites.into_iter().find(|s| s.site_id == req.site_id) else {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "site_not_allowlisted",
            "policy_denied",
            "Requested site is not in the bot allowlist",
            json!({ "siteId": req.site_id }),
        );
    };
    let allow_synthetic = manager.is_synthetic_test_origin(&site.origin);
    let canonical_origin = match validate_public_site_policy(&site, allow_synthetic) {
        Ok(o) => o,
        Err(err) => return policy_error_response(ctx, err),
    };
    let Some(handoff_policy) = site.handoff.clone().filter(|h| h.enabled) else {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "handoff_not_enabled",
            "policy_denied",
            "Direct web login handoff is not enabled for this site",
            json!({ "siteId": site.site_id }),
        );
    };

    let allowed_origins = vec![canonical_origin.clone()];
    let (validated_url, _) = match manager.validate_bot_url(&req.url, &allowed_origins) {
        Ok(v) => v,
        Err(err) => return live_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let target_path_ok = Url::parse(&validated_url)
        .ok()
        .is_some_and(|u| matches_handoff_login_or_read_path(u.path(), &site, &handoff_policy));
    if !target_path_ok {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "path_not_allowed",
            "policy_denied",
            "Target URL path is outside allowlisted site paths",
            json!({}),
        );
    }

    let retention_ttl_secs = match req.persistence_mode {
        SessionPersistenceMode::Ephemeral => {
            if req.ttl_secs.is_some() {
                return structured_error(
                    ctx,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "invalid_input",
                    "ttlSecs is only allowed when persistenceMode is retain",
                    json!({}),
                );
            }
            None
        }
        SessionPersistenceMode::Retain => {
            if !handoff_policy.allow_session_retention {
                return structured_error(
                    ctx,
                    StatusCode::FORBIDDEN,
                    "retention_not_allowed",
                    "policy_denied",
                    "This site only permits ephemeral sessions discarded on task end",
                    json!({ "requiresFreshLogin": true }),
                );
            }
            let ttl = req.ttl_secs.unwrap_or(handoff_policy.max_session_ttl_secs);
            if ttl == 0 || ttl > handoff_policy.max_session_ttl_secs {
                return structured_error(
                    ctx,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_session_ttl",
                    "invalid_input",
                    "Requested session TTL exceeds site policy limit",
                    json!({ "maxSessionTtlSecs": handoff_policy.max_session_ttl_secs }),
                );
            }
            let store = manager.web_session_store();
            if let Err(err) = store.probe_protection_available() {
                return protected_storage_unavailable_response(ctx, &err);
            }
            Some(ttl)
        }
    };

    let handoff_id = format!("handoff-{}", Uuid::new_v4().simple());
    let blocked_counter = Arc::new(AtomicU64::new(0));
    if !manager.try_acquire_handoff_locks(
        &policy.bot_id,
        &owner,
        &canonical_origin,
        &req.account_id,
        &handoff_id,
        Arc::clone(&blocked_counter),
    ) {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_already_active",
            "handoff_already_active",
            "Another direct login handoff is already active for this bot or account",
            json!({}),
        );
    }

    manager.close_bot_session(&policy.bot_id).await;

    let state_machine = HandoffStateMachine::start_pending();
    let trace = state_machine.trace_strings();
    let deadline = Instant::now() + Duration::from_secs(handoff_policy.handoff_timeout_secs);
    let active = ActiveHandoff {
        handoff_id: handoff_id.clone(),
        owner,
        owner_binding,
        bot_id: policy.bot_id.clone(),
        site: site.clone(),
        handoff_policy,
        canonical_origin: canonical_origin.clone(),
        target_url: validated_url.clone(),
        account_id: req.account_id.clone(),
        persistence_mode: req.persistence_mode,
        retention_ttl_secs,
        bot_policy_epoch: policy.policy_epoch,
        bot_binding_generation: policy.binding_generation,
        estop_epoch: policy.estop_epoch,
        state_machine,
        control_lease_token: None,
        deadline,
        watchdog: None,
        browser: None,
        owner_inputs_dispatched: 0,
        non_owner_inputs_blocked: blocked_counter,
        screenshots_recorded: AtomicU64::new(0),
        model_transmissions: AtomicU64::new(0),
    };
    let bot_locked = manager.has_active_handoff_for_bot(&policy.bot_id);
    manager.insert_active_handoff(active).await;

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "handoffId": handoff_id,
            "state": HandoffState::HandoffPending.as_str(),
            "stateTrace": trace,
            "botId": policy.bot_id,
            "siteId": site.site_id,
            "origin": canonical_origin,
            "targetUrl": validated_url,
            "accountId": req.account_id,
            "persistenceMode": req.persistence_mode.as_str(),
            "retentionTtlSecs": retention_ttl_secs,
            "controls": {
                "botInputDisabled": bot_locked,
                "botObservationDisabled": bot_locked,
                "recordingDisabled": bot_locked,
                "modelTransmissionDisabled": bot_locked,
                "concurrentControlDisabled": bot_locked,
            },
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_handoff_claim(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffClaimRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.handoff_id) {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid handoff identifier",
            json!({}),
        );
    }
    let (owner, owner_binding) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };

    let Some(slot) = manager.get_active_handoff(&req.handoff_id).await else {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "handoff_not_found",
            "handoff_not_found",
            "Handoff session not found",
            json!({}),
        );
    };
    let mut handoff = slot.lock().await;
    if handoff.owner != owner || handoff.owner_binding != owner_binding {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "handoff_not_found",
            "handoff_not_found",
            "Handoff session not found",
            json!({}),
        );
    }

    if handoff.is_expired() {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Timeout).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_timed_out",
            "handoff_timed_out",
            "Handoff timed out; start a new login handoff",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    if let Err(err) = handoff.state_machine.claim_owner_exclusive_control() {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            err.code(),
            err.code(),
            &err.to_string(),
            json!({ "state": handoff.state_machine.state().as_str() }),
        );
    }

    if let Err(resp) = verify_handoff_policy_unchanged(ctx, &handoff).await {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return *resp;
    }

    let raw_login_url = req
        .login_url
        .as_deref()
        .unwrap_or(handoff.target_url.as_str());
    let allowed_origins = vec![handoff.canonical_origin.clone()];
    let (login_url, _) = match manager.validate_bot_url(raw_login_url, &allowed_origins) {
        Ok(v) => v,
        Err(err) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return live_error_response(err, ctx.csp_host, ctx.skip_csp);
        }
    };
    let login_path_ok = Url::parse(&login_url).ok().is_some_and(|u| {
        matches_handoff_login_or_read_path(u.path(), &handoff.site, &handoff.handoff_policy)
    });
    if !login_path_ok {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "path_not_allowed",
            "policy_denied",
            "Login URL path is outside allowlisted site paths",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    let browser = match launch_isolated_chrome(&manager, None).await {
        Ok(b) => b,
        Err(err) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return live_error_response(err, ctx.csp_host, ctx.skip_csp);
        }
    };
    if let Err(err) = browser.cdp.navigate(None, &login_url).await {
        browser.close_and_wipe().await;
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return live_error_response(err, ctx.csp_host, ctx.skip_csp);
    }
    browser.cdp.stop_screencast().await;
    let screencast_disabled = !browser.cdp.is_screencast_active().await;
    let bot_locked = manager.has_active_handoff_for_bot(&handoff.bot_id);

    let lease_token = make_control_lease_token();
    handoff.control_lease_token = Some(lease_token.clone());
    handoff.browser = Some(browser);
    let expires_in_ms = handoff
        .deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u64;

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "handoffId": handoff.handoff_id,
            "state": handoff.state_machine.state().as_str(),
            "stateTrace": handoff.state_machine.trace_strings(),
            "controlLeaseToken": lease_token,
            "botId": handoff.bot_id,
            "siteId": handoff.site.site_id,
            "origin": handoff.canonical_origin,
            "accountId": handoff.account_id,
            "ownerExclusiveControl": handoff.state_machine.state() == HandoffState::OwnerExclusiveControl,
            "controls": {
                "botInputDisabled": bot_locked,
                "botObservationDisabled": bot_locked,
                "recordingDisabled": bot_locked && screencast_disabled,
                "modelTransmissionDisabled": bot_locked,
                "concurrentControlDisabled": bot_locked,
            },
            "expiresInMs": expires_in_ms,
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_handoff_input(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffInputRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.handoff_id) || req.control_lease_token.trim().is_empty() {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid handoff input request",
            json!({}),
        );
    }
    let Some(input_type) = req.input.get("type").and_then(Value::as_str) else {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "input.type is required",
            json!({}),
        );
    };
    if let Err(err) = reject_forbidden_handoff_input(input_type) {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            err.code(),
            "policy_denied",
            &err.to_string(),
            json!({}),
        );
    }

    let (owner, owner_binding) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };
    let Some(slot) = manager.get_active_handoff(&req.handoff_id).await else {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "invalid_control_lease",
            "invalid_control_lease",
            "Handoff control lease is invalid or expired",
            json!({ "autoResumed": false }),
        );
    };
    let mut handoff = slot.lock().await;
    if handoff.owner != owner || handoff.owner_binding != owner_binding {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "handoff_not_found",
            "handoff_not_found",
            "Handoff session not found",
            json!({}),
        );
    }
    if handoff.is_expired() {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Timeout).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_timed_out",
            "handoff_timed_out",
            "Handoff control lease timed out",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }
    if handoff.state_machine.state() != HandoffState::OwnerExclusiveControl {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "invalid_control_lease",
            "invalid_control_lease",
            "Handoff is not under active owner exclusive control",
            json!({
                "state": handoff.state_machine.state().as_str(),
                "autoResumed": false,
            }),
        );
    }
    let lease_matches = handoff
        .control_lease_token
        .as_deref()
        .is_some_and(|active| constant_time_eq(active, &req.control_lease_token));
    if !lease_matches {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "invalid_control_lease",
            "invalid_control_lease",
            "Control lease token is invalid or revoked",
            json!({ "autoResumed": false }),
        );
    }

    if let Err(resp) = verify_handoff_policy_unchanged(ctx, &handoff).await {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return *resp;
    }

    let Some(cdp) = handoff.browser.as_ref().map(|b| Arc::clone(&b.cdp)) else {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_browser_closed",
            "handoff_browser_closed",
            "Handoff browser is closed",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    };

    let dispatch_res = match input_type {
        "selector.click" => {
            let Some(selector) = req
                .input
                .get("selector")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return structured_error(
                    ctx,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "invalid_input",
                    "selector is required for selector.click",
                    json!({}),
                );
            };
            cdp.click_selector(selector).await.and_then(|clicked| {
                if clicked {
                    Ok(())
                } else {
                    Err(LiveBrowserError::not_found(
                        "element_not_found",
                        "Selector did not match a visible element",
                    ))
                }
            })
        }
        _ => cdp.dispatch_input(&req.input).await,
    };
    if let Err(err) = dispatch_res {
        return live_error_response(err, ctx.csp_host, ctx.skip_csp);
    }
    handoff.owner_inputs_dispatched = handoff.owner_inputs_dispatched.saturating_add(1);

    let mut combined_paths = handoff.site.allowed_path_patterns.clone();
    combined_paths.extend(handoff.handoff_policy.login_path_patterns.iter().cloned());
    match cdp
        .enforce_only_allowed_tabs(&handoff.canonical_origin, &combined_paths)
        .await
    {
        Ok(Some(_)) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return structured_error(
                ctx,
                StatusCode::CONFLICT,
                "origin_mismatch",
                "origin_mismatch",
                "Handoff opened a tab outside the target site origin",
                json!({ "autoResumed": false, "leaseInvalidated": true }),
            );
        }
        Ok(None) => {}
        Err(err) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return live_error_response(err, ctx.csp_host, ctx.skip_csp);
        }
    }

    let inspection = match cdp.inspect_page().await {
        Ok(v) => v,
        Err(err) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return live_error_response(err, ctx.csp_host, ctx.skip_csp);
        }
    };
    let allowed_origins = vec![handoff.canonical_origin.clone()];
    if manager
        .validate_bot_url(&inspection.url, &allowed_origins)
        .is_err()
    {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "origin_mismatch",
            "origin_mismatch",
            "Handoff navigated outside the target site origin",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "handoffId": handoff.handoff_id,
            "state": handoff.state_machine.state().as_str(),
            "ownerInputsDispatched": handoff.owner_inputs_dispatched,
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_handoff_complete(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffCompleteRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.handoff_id) || req.control_lease_token.trim().is_empty() {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid handoff completion request",
            json!({}),
        );
    }
    let (owner, owner_binding) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };
    let Some(slot) = manager.get_active_handoff(&req.handoff_id).await else {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "invalid_control_lease",
            "invalid_control_lease",
            "Handoff session is invalid or expired",
            json!({ "autoResumed": false }),
        );
    };
    let mut handoff = slot.lock().await;
    if handoff.owner != owner || handoff.owner_binding != owner_binding {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "handoff_not_found",
            "handoff_not_found",
            "Handoff session not found",
            json!({}),
        );
    }
    if handoff.is_expired() {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Timeout).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_timed_out",
            "handoff_timed_out",
            "Handoff timed out before completion; start a new login handoff",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }
    if handoff.state_machine.state() != HandoffState::OwnerExclusiveControl {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_invalid_state",
            "handoff_invalid_state",
            "Handoff must be claimed under owner exclusive control before completion",
            json!({
                "state": handoff.state_machine.state().as_str(),
                "autoResumed": false,
            }),
        );
    }
    let lease_matches = handoff
        .control_lease_token
        .as_deref()
        .is_some_and(|active| constant_time_eq(active, &req.control_lease_token));
    if !lease_matches {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "invalid_control_lease",
            "invalid_control_lease",
            "Control lease token is invalid or revoked",
            json!({ "autoResumed": false }),
        );
    }

    let b1 = ctx.as_batch1();
    if let Err(resp) = verify_handoff_policy_unchanged(ctx, &handoff).await {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return *resp;
    }

    let Some(cdp) = handoff.browser.as_ref().map(|b| Arc::clone(&b.cdp)) else {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_browser_closed",
            "handoff_browser_closed",
            "Handoff browser is no longer running",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    };

    if let Ok(Some(_)) = cdp
        .enforce_only_allowed_tabs(
            &handoff.canonical_origin,
            &handoff.site.allowed_path_patterns,
        )
        .await
    {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "origin_mismatch",
            "origin_mismatch",
            "Unexpected browser tab outside allowlisted origin or path was detected",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    let inspection = match cdp.inspect_page().await {
        Ok(v) => v,
        Err(err) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return live_error_response(err, ctx.csp_host, ctx.skip_csp);
        }
    };

    if let Some(wall) = detect_wall_from_inspection(&inspection) {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        let (code, outcome) = match wall.kind {
            WallKind::TwoFactor => ("mfa_required", "mfa_required"),
            WallKind::SignIn => ("auth_screen_still_open", "auth_screen_still_open"),
            WallKind::Captcha | WallKind::Interstitial => ("blocked_screen", "blocked_screen"),
        };
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            code,
            outcome,
            &wall.message,
            json!({
                "wallKind": wall.kind.as_str(),
                "signal": wall.signal,
                "autoResumed": false,
                "leaseInvalidated": true,
            }),
        );
    }

    if has_active_sensitive_fields(&inspection.sensitive_fields)
        || has_sensitive_inputs_in_html(&inspection.html)
    {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "auth_screen_still_open",
            "auth_screen_still_open",
            "Authentication input fields are still active on the page",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    let allowed_origins = vec![handoff.canonical_origin.clone()];
    let (final_url, final_origin) =
        match manager.validate_bot_url(&inspection.url, &allowed_origins) {
            Ok(v) => v,
            Err(_) => {
                terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "origin_mismatch",
                    "origin_mismatch",
                    "Authenticated page origin does not match the requested site origin",
                    json!({ "autoResumed": false, "leaseInvalidated": true }),
                );
            }
        };
    let final_path = Url::parse(&final_url)
        .ok()
        .map(|u| u.path().to_string())
        .unwrap_or_default();
    let still_on_login_path =
        matches_allowed_path(&final_path, &handoff.handoff_policy.login_path_patterns)
            && !matches_allowed_path(&final_path, &handoff.site.allowed_path_patterns);
    if still_on_login_path {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "auth_screen_still_open",
            "auth_screen_still_open",
            "Browser is still on a login path; complete sign-in before resuming",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }
    if !matches_allowed_path(&final_path, &handoff.site.allowed_path_patterns) {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "redirect_path_not_allowed",
            "redirect_path_not_allowed",
            "Post-login page path is outside allowlisted paths",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    if let Err(err) = handoff.state_machine.verify_auth_screen_closed() {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            err.code(),
            err.code(),
            &err.to_string(),
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    let observed_account = match cdp
        .read_account_identity(&handoff.handoff_policy.account_identity_selector)
        .await
    {
        Ok(v) => v,
        Err(err) => {
            terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
            return live_error_response(err, ctx.csp_host, ctx.skip_csp);
        }
    };
    if observed_account.as_deref() != Some(handoff.account_id.as_str()) {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "account_mismatch",
            "account_mismatch",
            "Authenticated account on the page does not match the requested account",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    if let Err(err) = handoff.state_machine.reverify_origin_and_account() {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            err.code(),
            err.code(),
            &err.to_string(),
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    handoff.control_lease_token = None;
    let web_session_id = format!("websess-{}", Uuid::new_v4().simple());
    let expires_at_ms = handoff.retention_ttl_secs.map(|ttl| {
        now_millis().saturating_add(i64::try_from(ttl).unwrap_or(i64::MAX).saturating_mul(1000))
    });
    let monotonic_deadline = handoff
        .retention_ttl_secs
        .map(|ttl| Instant::now() + Duration::from_secs(ttl));

    let Some(taken_browser) = handoff.browser.take() else {
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_browser_closed",
            "handoff_browser_closed",
            "Handoff browser disappeared before session creation",
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    };

    match handoff.persistence_mode {
        SessionPersistenceMode::Retain => {
            let store = manager.web_session_store();
            let aad = ProtectedWebSessionStore::build_aad(
                &handoff.owner,
                &handoff.owner_binding,
                &handoff.bot_id,
                &final_origin,
                &handoff.account_id,
                &web_session_id,
            );
            taken_browser.cdp.close_browser_gracefully().await;
            let snapshot_res = taken_browser
                .process
                .stop_gracefully_and_snapshot(|profile_dir| {
                    store.pack_and_encrypt_profile(profile_dir, &aad, &web_session_id)
                })
                .await;
            if let Err(err) = snapshot_res {
                let _ = store.delete_session_blob(&web_session_id);
                terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
                return protected_storage_unavailable_response(ctx, &err);
            }
            if let Some(dl) = monotonic_deadline {
                manager.record_session_monotonic_deadline(&web_session_id, dl);
            }
        }
        SessionPersistenceMode::Ephemeral => {
            manager
                .store_ephemeral_web_session(&web_session_id, taken_browser)
                .await;
        }
    }

    let db_spec = NewPersonalWebSession {
        session_id: web_session_id.clone(),
        owner: handoff.owner.clone(),
        bot_id: handoff.bot_id.clone(),
        site_id: handoff.site.site_id.clone(),
        origin: final_origin.clone(),
        account_id: handoff.account_id.clone(),
        persistence_mode: handoff.persistence_mode.as_str().to_string(),
        bot_policy_epoch: handoff.bot_policy_epoch,
        bot_binding_generation: handoff.bot_binding_generation,
        estop_epoch: handoff.estop_epoch,
        server_boot_id: manager.server_boot_id().to_string(),
        expires_at_ms,
    };
    let db_res = run_db(ctx.db, move |db| db.create_personal_web_session(&db_spec)).await;
    if let Err(err) = db_res {
        manager.wipe_web_session_runtime(&web_session_id).await;
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return db_error_response(err, &b1);
    }

    if let Err(err) = handoff.state_machine.resume_read() {
        manager.wipe_web_session_runtime(&web_session_id).await;
        let owner_c = handoff.owner.clone();
        let sid_c = web_session_id.clone();
        let _ = run_db(ctx.db, move |db| {
            db.mark_personal_web_session_status(&owner_c, &sid_c, "revoked")
        })
        .await;
        terminate_handoff(&manager, &mut handoff, TerminalReason::Fail).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            err.code(),
            err.code(),
            &err.to_string(),
            json!({ "autoResumed": false, "leaseInvalidated": true }),
        );
    }

    if let Some(wd) = handoff.watchdog.take() {
        wd.abort();
    }
    manager.release_handoff_locks(
        &handoff.bot_id,
        &handoff.owner,
        &handoff.canonical_origin,
        &handoff.account_id,
        &handoff.handoff_id,
    );
    let completed_handoff_id = handoff.handoff_id.clone();
    let payload = json!({
        "ok": true,
        "handoffId": completed_handoff_id,
        "webSessionId": web_session_id,
        "state": handoff.state_machine.state().as_str(),
        "stateTrace": handoff.state_machine.trace_strings(),
        "botId": handoff.bot_id,
        "siteId": handoff.site.site_id,
        "origin": final_origin,
        "accountId": handoff.account_id,
        "persistenceMode": handoff.persistence_mode.as_str(),
        "expiresAtMs": expires_at_ms,
        "leaseInvalidated": true,
        "audit": {
            "ownerInputsDispatched": handoff.owner_inputs_dispatched,
            "nonOwnerInputsBlocked": handoff.non_owner_inputs_blocked.load(Ordering::SeqCst),
            "screenshotsRecorded": handoff.screenshots_recorded.load(Ordering::SeqCst),
            "modelTransmissions": handoff.model_transmissions.load(Ordering::SeqCst),
        },
        "observedAt": now_iso(),
    });
    drop(handoff);
    manager.remove_active_handoff(&completed_handoff_id).await;

    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

pub async fn handle_handoff_cancel(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffCancelRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.handoff_id) {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid handoff identifier",
            json!({}),
        );
    }
    let (owner, owner_binding) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };
    let Some(slot) = manager.get_active_handoff(&req.handoff_id).await else {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "handoff_not_found",
            "handoff_not_found",
            "Handoff session not found",
            json!({}),
        );
    };
    let mut handoff = slot.lock().await;
    if handoff.owner != owner || handoff.owner_binding != owner_binding {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "handoff_not_found",
            "handoff_not_found",
            "Handoff session not found",
            json!({}),
        );
    }
    let term = if req.reason.as_deref() == Some("disconnect") {
        TerminalReason::Disconnect
    } else {
        TerminalReason::Cancel
    };
    terminate_handoff(&manager, &mut handoff, term).await;

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "handoffId": handoff.handoff_id,
            "state": handoff.state_machine.state().as_str(),
            "stateTrace": handoff.state_machine.trace_strings(),
            "autoResumed": false,
            "leaseInvalidated": true,
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_handoff_read(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffReadRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.web_session_id)
        || !is_safe_browser_id(&req.bot_id)
        || !is_safe_browser_id(&req.site_id)
        || !is_valid_account_id(&req.account_id)
    {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid authenticated read identifiers",
            json!({}),
        );
    }
    let action = match parse_public_read_action(&req.action) {
        Ok(a) => a,
        Err(err) => return policy_error_response(ctx, err),
    };
    let (owner, owner_binding) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };

    let b1 = ctx.as_batch1();
    let bid = req.bot_id.clone();
    let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };
    if manager.record_blocked_non_owner_input_if_handoff(&policy.bot_id) {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "handoff_active",
            "handoff_active",
            "Authenticated reads are blocked while owner login handoff is active",
            json!({}),
        );
    }
    if policy.estop {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "estop_active",
            "estop_active",
            "Emergency stop is active; authenticated browser read is blocked",
            json!({}),
        );
    }
    if !policy.has_read_capability {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "browser_read_capability_required",
            "policy_denied",
            "Bot lacks browser.read capability",
            json!({}),
        );
    }

    let sites = parse_public_sites_from_scope_json(policy.read_scope_json.as_deref());
    let Some(site) = sites.into_iter().find(|s| s.site_id == req.site_id) else {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "site_not_allowlisted",
            "policy_denied",
            "Requested site is not in the bot allowlist",
            json!({ "siteId": req.site_id }),
        );
    };
    let allow_synthetic = manager.is_synthetic_test_origin(&site.origin);
    let canonical_origin = match validate_public_site_policy(&site, allow_synthetic) {
        Ok(o) => o,
        Err(err) => return policy_error_response(ctx, err),
    };
    let Some(handoff_policy) = site.handoff.clone().filter(|h| h.enabled) else {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "handoff_not_enabled",
            "policy_denied",
            "Direct web login handoff is not enabled for this site",
            json!({}),
        );
    };
    if !site.allowed_read_actions.contains(&action) {
        return policy_error_response(
            ctx,
            PublicReadPolicyError::ActionNotAllowed {
                action: action.as_str().to_string(),
            },
        );
    }
    let selected_fields = match resolve_requested_fields(
        &site.extracted_field_schema,
        req.requested_fields.as_deref(),
    ) {
        Ok(f) => f,
        Err(err) => return policy_error_response(ctx, err),
    };
    let allowed_origins = vec![canonical_origin.clone()];
    let (validated_url, _) = match manager.validate_bot_url(&req.url, &allowed_origins) {
        Ok(v) => v,
        Err(err) => return live_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let parsed_target = match Url::parse(&validated_url) {
        Ok(u) => u,
        Err(_) => {
            return structured_error(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_browser_url",
                "policy_denied",
                "Target URL could not be parsed",
                json!({}),
            );
        }
    };
    if !matches_allowed_path(parsed_target.path(), &site.allowed_path_patterns) {
        return policy_error_response(
            ctx,
            PublicReadPolicyError::PathNotAllowed {
                path: parsed_target.path().to_string(),
            },
        );
    }

    let owner_c = owner.clone();
    let sid_c = req.web_session_id.clone();
    let session_row = match run_db(ctx.db, move |db| {
        db.get_personal_web_session(&owner_c, &sid_c)
    })
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            return structured_error(
                ctx,
                StatusCode::NOT_FOUND,
                "personal_web_session_not_found",
                "personal_web_session_not_found",
                "Web session not found",
                json!({ "requiresFreshLogin": true }),
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };

    if session_row.owner != owner || session_row.owner_binding != owner_binding {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "personal_web_session_not_found",
            "personal_web_session_not_found",
            "Web session not found",
            json!({ "requiresFreshLogin": true }),
        );
    }
    if session_row.bot_id != policy.bot_id {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "session_bot_mismatch",
            "policy_denied",
            "Web session belongs to a different bot",
            json!({ "requiresFreshLogin": true }),
        );
    }
    if session_row.account_id != req.account_id {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "session_account_mismatch",
            "policy_denied",
            "Web session belongs to a different account",
            json!({ "requiresFreshLogin": true }),
        );
    }
    if session_row.site_id != site.site_id || session_row.origin != canonical_origin {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "session_origin_mismatch",
            "policy_denied",
            "Web session does not match the requested site origin",
            json!({ "requiresFreshLogin": true }),
        );
    }
    if session_row.status == "revoked" {
        manager
            .wipe_web_session_runtime(&session_row.session_id)
            .await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "session_revoked",
            "session_revoked",
            "Web session has been logged out or revoked; fresh login is required",
            json!({ "requiresFreshLogin": true }),
        );
    }
    if session_row.status != "active" {
        manager
            .wipe_web_session_runtime(&session_row.session_id)
            .await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "session_expired",
            "session_expired",
            "Web session has ended or expired; fresh login is required",
            json!({ "requiresFreshLogin": true }),
        );
    }

    if session_row.persistence_mode == "ephemeral"
        && session_row.server_boot_id != manager.server_boot_id()
    {
        expire_and_wipe_session(ctx, &manager, &owner, &session_row.session_id).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "session_expired",
            "session_expired",
            "Ephemeral web session was discarded on server restart; fresh login is required",
            json!({ "requiresFreshLogin": true }),
        );
    }

    let wall_expired = session_row
        .expires_at_ms
        .is_some_and(|exp| now_millis() >= exp);
    let mono_expired = manager.is_session_monotonically_expired(&session_row.session_id);
    if wall_expired || mono_expired {
        expire_and_wipe_session(ctx, &manager, &owner, &session_row.session_id).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "session_expired",
            "session_expired",
            "Web session expired; fresh login is required",
            json!({ "requiresFreshLogin": true }),
        );
    }

    if policy.policy_epoch != session_row.bot_policy_epoch
        || policy.binding_generation != session_row.bot_binding_generation
        || policy.estop_epoch != session_row.estop_epoch
    {
        revoke_and_wipe_session(ctx, &manager, &owner, &session_row.session_id).await;
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "permission_changed",
            "permission_changed",
            "Bot permissions or emergency stop changed; fresh login is required",
            json!({ "requiresFreshLogin": true }),
        );
    }

    if let Err(err) =
        manager.check_and_record_public_read_call(&policy.bot_id, &site.site_id, &site.rate_limit)
    {
        return live_error_response(err, ctx.csp_host, ctx.skip_csp);
    }

    let read_exec = AuthenticatedReadExec {
        manager: &manager,
        owner: &owner,
        session_row: &session_row,
        site: &site,
        handoff_policy: &handoff_policy,
        canonical_origin: &canonical_origin,
        action,
        validated_url: &validated_url,
        selected_fields: &selected_fields,
        include_screenshot: req.include_screenshot,
        ctx,
    };
    let read_result = execute_authenticated_read(&read_exec).await;
    let should_reverify_before_return =
        matches!(&read_result, Ok(resp) if resp.status() == StatusCode::OK);
    if !should_reverify_before_return {
        return match read_result {
            Ok(resp) => resp,
            Err(err) => live_error_response(err, ctx.csp_host, ctx.skip_csp),
        };
    }

    let bid_after = policy.bot_id.clone();
    let owner_after = owner.clone();
    let sid_after = session_row.session_id.clone();
    let after_check = run_db(ctx.db, move |db| {
        let p = db.bot_browser_policy(&bid_after)?;
        let s = db.get_personal_web_session(&owner_after, &sid_after)?;
        Ok((p, s))
    })
    .await;
    match after_check {
        Ok((after_policy, Some(after_session))) => {
            if after_policy.estop || after_policy.estop_epoch != session_row.estop_epoch {
                manager
                    .wipe_web_session_runtime(&session_row.session_id)
                    .await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "estop_active",
                    "estop_active",
                    "Emergency stop became active during authenticated read",
                    json!({ "requiresFreshLogin": true }),
                );
            }
            let still_site_ok = after_policy.has_read_capability
                && parse_public_sites_from_scope_json(after_policy.read_scope_json.as_deref())
                    .into_iter()
                    .any(|s| s == site);
            if !still_site_ok
                || after_policy.policy_epoch != session_row.bot_policy_epoch
                || after_policy.binding_generation != session_row.bot_binding_generation
            {
                manager
                    .wipe_web_session_runtime(&session_row.session_id)
                    .await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "permission_changed",
                    "permission_changed",
                    "Bot web permission changed during authenticated read",
                    json!({ "requiresFreshLogin": true }),
                );
            }
            if after_session.status != "active" || after_session.version != session_row.version {
                manager
                    .wipe_web_session_runtime(&session_row.session_id)
                    .await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "session_revoked",
                    "session_revoked",
                    "Web session was revoked during read; results discarded",
                    json!({ "requiresFreshLogin": true }),
                );
            }
        }
        _ => {
            manager
                .wipe_web_session_runtime(&session_row.session_id)
                .await;
            return structured_error(
                ctx,
                StatusCode::CONFLICT,
                "permission_changed",
                "permission_changed",
                "Could not re-verify web session before returning results",
                json!({ "requiresFreshLogin": true }),
            );
        }
    }

    match read_result {
        Ok(resp) => resp,
        Err(err) => live_error_response(err, ctx.csp_host, ctx.skip_csp),
    }
}

struct AuthenticatedReadExec<'a> {
    manager: &'a LiveBrowserManager,
    owner: &'a str,
    session_row: &'a PersonalWebSessionRow,
    site: &'a PublicSitePolicy,
    handoff_policy: &'a WebHandoffSitePolicy,
    canonical_origin: &'a str,
    action: PublicReadAction,
    validated_url: &'a str,
    selected_fields: &'a [&'a crate::features::browser_core::public_read::ExtractedFieldSpec],
    include_screenshot: bool,
    ctx: &'a Batch3Context<'a>,
}

enum SessionInvalidation {
    None,
    Expire,
    Revoke,
}

async fn execute_authenticated_read(
    exec: &AuthenticatedReadExec<'_>,
) -> LiveBrowserResult<Response<Full<Bytes>>> {
    let (outcome, invalidation) = {
        let slot = exec
            .manager
            .web_session_slot(&exec.session_row.session_id)
            .await;
        let guard = slot.lock().await;

        let is_retain = exec.session_row.persistence_mode == "retain";
        let mut restored_ephemeral: Option<IsolatedChromeSession> = None;

        let cdp = if is_retain {
            let store = exec.manager.web_session_store();
            let aad = ProtectedWebSessionStore::build_aad(
                &exec.session_row.owner,
                &exec.session_row.owner_binding,
                &exec.session_row.bot_id,
                &exec.session_row.origin,
                &exec.session_row.account_id,
                &exec.session_row.session_id,
            );
            let temp_profile = exec.manager.fresh_profile_dir();
            if let Err(err) =
                store.decrypt_and_unpack_profile(&aad, &exec.session_row.session_id, &temp_profile)
            {
                let _ = std::fs::remove_dir_all(&temp_profile);
                return Ok(protected_storage_unavailable_response(exec.ctx, &err));
            }
            let launched =
                match launch_isolated_chrome(exec.manager, Some(temp_profile.clone())).await {
                    Ok(b) => b,
                    Err(err) => {
                        let _ = std::fs::remove_dir_all(&temp_profile);
                        return Err(err);
                    }
                };
            let cdp_arc = Arc::clone(&launched.cdp);
            restored_ephemeral = Some(launched);
            cdp_arc
        } else {
            let Some(sess) = guard.as_ref() else {
                drop(guard);
                expire_and_wipe_session(
                    exec.ctx,
                    exec.manager,
                    exec.owner,
                    &exec.session_row.session_id,
                )
                .await;
                return Ok(structured_error(
                    exec.ctx,
                    StatusCode::CONFLICT,
                    "session_expired",
                    "session_expired",
                    "Ephemeral web session is no longer active; fresh login is required",
                    json!({ "requiresFreshLogin": true }),
                ));
            };
            Arc::clone(&sess.cdp)
        };

        cdp.enable_read_only_guard(
            exec.canonical_origin.to_string(),
            exec.site.allowed_path_patterns.clone(),
        )
        .await?;

        let (outcome, invalidation) = execute_guarded_authenticated_read(exec, &cdp).await;

        cdp.stop_and_blank().await;
        cdp.disable_read_only_guard().await;

        if let Some(browser) = restored_ephemeral {
            browser.close_and_wipe().await;
        }
        (outcome, invalidation)
    };

    match invalidation {
        SessionInvalidation::None => {}
        SessionInvalidation::Expire => {
            expire_and_wipe_session(
                exec.ctx,
                exec.manager,
                exec.owner,
                &exec.session_row.session_id,
            )
            .await;
        }
        SessionInvalidation::Revoke => {
            revoke_and_wipe_session(
                exec.ctx,
                exec.manager,
                exec.owner,
                &exec.session_row.session_id,
            )
            .await;
        }
    }

    outcome
}

async fn execute_guarded_authenticated_read(
    exec: &AuthenticatedReadExec<'_>,
    cdp: &Arc<LiveCdpClient>,
) -> (
    LiveBrowserResult<Response<Full<Bytes>>>,
    SessionInvalidation,
) {
    let nav_res = cdp.navigate(None, exec.validated_url).await;
    let stats = cdp.read_only_guard_stats().await;

    if let Some(blocked_tab) = stats.blocked_new_tab {
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::FORBIDDEN,
                "tab_navigation_blocked",
                "blocked_tab",
                "New tab opened during authenticated read was blocked",
                json!({ "blockedUrl": blocked_tab }),
            )),
            SessionInvalidation::None,
        );
    }
    if let Some(blocked_url) = stats.blocked_document_cross_origin {
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::FORBIDDEN,
                "redirect_origin_not_allowed",
                "blocked_redirect",
                "Navigation redirected outside allowlisted origin",
                json!({ "blockedUrl": blocked_url }),
            )),
            SessionInvalidation::None,
        );
    }
    if let Some(blocked_url) = stats.blocked_document_path {
        let auth_redirect = Url::parse(&blocked_url).ok().is_some_and(|u| {
            matches_allowed_path(u.path(), &exec.handoff_policy.login_path_patterns)
        });
        if auth_redirect {
            return (
                Ok(structured_error(
                    exec.ctx,
                    StatusCode::CONFLICT,
                    "reauth_required",
                    "reauth_required",
                    "Site redirected to authentication screen; fresh owner login is required",
                    json!({ "requiresFreshLogin": true, "autoResumed": false }),
                )),
                SessionInvalidation::Expire,
            );
        }
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::FORBIDDEN,
                "redirect_path_not_allowed",
                "blocked_redirect",
                "Navigation redirected outside allowlisted path patterns",
                json!({ "blockedUrl": blocked_url }),
            )),
            SessionInvalidation::None,
        );
    }
    if let Err(err) = nav_res {
        return (Err(err), SessionInvalidation::None);
    }

    match cdp
        .enforce_only_allowed_tabs(exec.canonical_origin, &exec.site.allowed_path_patterns)
        .await
    {
        Ok(Some(disallowed_tab)) => {
            return (
                Ok(structured_error(
                    exec.ctx,
                    StatusCode::FORBIDDEN,
                    "tab_navigation_blocked",
                    "blocked_tab",
                    "Unexpected tab outside allowlisted origin or path was closed",
                    json!({ "blockedUrl": disallowed_tab }),
                )),
                SessionInvalidation::None,
            );
        }
        Ok(None) => {}
        Err(err) => return (Err(err), SessionInvalidation::None),
    }

    let inspection = match cdp.inspect_page().await {
        Ok(v) => v,
        Err(err) => return (Err(err), SessionInvalidation::None),
    };
    let allowed_origins = vec![exec.canonical_origin.to_string()];
    let (final_url, final_origin) = match exec
        .manager
        .validate_bot_url(&inspection.url, &allowed_origins)
    {
        Ok(v) => v,
        Err(_) => {
            return (
                Ok(structured_error(
                    exec.ctx,
                    StatusCode::FORBIDDEN,
                    "redirect_origin_not_allowed",
                    "blocked_redirect",
                    "Loaded page origin is outside allowlisted origin",
                    json!({}),
                )),
                SessionInvalidation::None,
            );
        }
    };
    let final_path_ok = Url::parse(&final_url)
        .ok()
        .is_some_and(|u| matches_allowed_path(u.path(), &exec.site.allowed_path_patterns));
    if !final_path_ok {
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::FORBIDDEN,
                "redirect_path_not_allowed",
                "blocked_redirect",
                "Loaded page path is outside allowlisted path patterns",
                json!({}),
            )),
            SessionInvalidation::None,
        );
    }

    if let Some(wall) = detect_wall_from_inspection(&inspection) {
        let (code, outcome) = match wall.kind {
            WallKind::TwoFactor => ("mfa_required", "mfa_required"),
            WallKind::SignIn => ("reauth_required", "reauth_required"),
            WallKind::Captcha | WallKind::Interstitial => ("blocked_screen", "blocked_screen"),
        };
        let inv = if matches!(wall.kind, WallKind::SignIn | WallKind::TwoFactor) {
            SessionInvalidation::Expire
        } else {
            SessionInvalidation::None
        };
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::CONFLICT,
                code,
                outcome,
                &wall.message,
                json!({
                    "wallKind": wall.kind.as_str(),
                    "signal": wall.signal,
                    "requiresFreshLogin": true,
                    "autoResumed": false,
                }),
            )),
            inv,
        );
    }

    let post_stats = cdp.read_only_guard_stats().await;
    if let Some(block_sig) = detect_block_screen(
        post_stats.last_document_status,
        &inspection.title,
        &inspection.text,
    ) {
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::CONFLICT,
                "blocked_screen",
                "blocked_screen",
                "Target site returned a block or rate-limit screen",
                json!({
                    "signal": block_sig,
                    "httpStatus": post_stats.last_document_status,
                }),
            )),
            SessionInvalidation::None,
        );
    }

    let observed_account = match cdp
        .read_account_identity(&exec.handoff_policy.account_identity_selector)
        .await
    {
        Ok(v) => v,
        Err(err) => return (Err(err), SessionInvalidation::None),
    };
    if observed_account.as_deref() != Some(exec.session_row.account_id.as_str()) {
        return (
            Ok(structured_error(
                exec.ctx,
                StatusCode::CONFLICT,
                "account_mismatch",
                "account_mismatch",
                "Authenticated account on the page no longer matches the session account",
                json!({ "requiresFreshLogin": true, "autoResumed": false }),
            )),
            SessionInvalidation::Revoke,
        );
    }

    let screenshot_meta = if exec.include_screenshot {
        let sensitive_active = has_active_sensitive_fields(&inspection.sensitive_fields)
            || has_sensitive_inputs_in_html(&inspection.html);
        let plan = match validate_screenshot_redaction(
            sensitive_active,
            Some(&inspection.live_boxes),
            Some(inspection.dpr),
        ) {
            Ok(p) => p,
            Err(err) => {
                return (
                    Err(LiveBrowserError::conflict(
                        "screenshot_redaction_failed",
                        err.to_string(),
                    )),
                    SessionInvalidation::None,
                );
            }
        };
        let raw_png = match cdp.capture_raw_png_bytes().await {
            Ok(b) => b,
            Err(err) => return (Err(err), SessionInvalidation::None),
        };
        let mut decoded = match decode_png(&raw_png) {
            Ok(d) => d,
            Err(err) => {
                return (
                    Err(LiveBrowserError::gateway(err.message)),
                    SessionInvalidation::None,
                );
            }
        };
        let (final_png, redacted) = if plan.redacted {
            let masked = match apply_redaction_masks_rgba(
                &mut decoded.rgba,
                decoded.width,
                decoded.height,
                &plan,
            ) {
                Ok(m) => m,
                Err(err) => {
                    return (
                        Err(LiveBrowserError::conflict(
                            "screenshot_redaction_failed",
                            err.to_string(),
                        )),
                        SessionInvalidation::None,
                    );
                }
            };
            let encoded = match encode_rgba_png_bytes(decoded.width, decoded.height, &decoded.rgba)
            {
                Ok(e) => e,
                Err(err) => {
                    return (
                        Err(LiveBrowserError::gateway(err.message)),
                        SessionInvalidation::None,
                    );
                }
            };
            (encoded, masked)
        } else {
            (raw_png, false)
        };
        let artifact_id = match exec
            .manager
            .save_web_session_screenshot_png(&exec.session_row.session_id, &final_png)
        {
            Ok(id) => id,
            Err(err) => return (Err(err), SessionInvalidation::None),
        };
        Some(json!({
            "artifactId": artifact_id,
            "width": decoded.width,
            "height": decoded.height,
            "redacted": redacted,
            "sessionIsolated": true,
        }))
    } else {
        None
    };

    let raw_extraction = match cdp
        .extract_public_fields(
            exec.action,
            &exec.site.extracted_field_schema,
            exec.selected_fields,
        )
        .await
    {
        Ok(r) => r,
        Err(err) => return (Err(err), SessionInvalidation::None),
    };
    let observed_at = now_iso();

    let resp = match classify_extraction_outcome(
        exec.action,
        &exec.site.extracted_field_schema,
        exec.selected_fields,
        raw_extraction,
    ) {
        ExtractionOutcome::SchemaDrift {
            reason,
            missing_fields,
        } => Ok(structured_error(
            exec.ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "schema_drift",
            "schema_drift",
            "Page DOM no longer matches the allowlisted extraction schema",
            json!({
                "reason": reason,
                "missingFields": missing_fields,
                "sourceUrl": final_url,
                "origin": final_origin,
            }),
        )),
        ExtractionOutcome::Empty => {
            let mut payload = json!({
                "ok": true,
                "status": "ok",
                "outcome": "empty",
                "webSessionId": exec.session_row.session_id,
                "botId": exec.session_row.bot_id,
                "siteId": exec.site.site_id,
                "accountId": exec.session_row.account_id,
                "action": exec.action.as_str(),
                "sourceUrl": final_url,
                "origin": final_origin,
                "observedAt": observed_at,
                "items": [],
            });
            if let Some(shot) = screenshot_meta {
                payload["screenshot"] = shot;
            }
            Ok(json_response_opts(
                StatusCode::OK,
                &payload,
                exec.ctx.csp_host,
                exec.ctx.skip_csp,
            ))
        }
        ExtractionOutcome::Ok(items) => {
            let mut payload = json!({
                "ok": true,
                "status": "ok",
                "outcome": "ok",
                "webSessionId": exec.session_row.session_id,
                "botId": exec.session_row.bot_id,
                "siteId": exec.site.site_id,
                "accountId": exec.session_row.account_id,
                "action": exec.action.as_str(),
                "sourceUrl": final_url,
                "origin": final_origin,
                "observedAt": observed_at,
                "items": items,
            });
            if let Some(shot) = screenshot_meta {
                payload["screenshot"] = shot;
            }
            Ok(json_response_opts(
                StatusCode::OK,
                &payload,
                exec.ctx.csp_host,
                exec.ctx.skip_csp,
            ))
        }
    };
    (resp, SessionInvalidation::None)
}

pub async fn handle_handoff_end_task(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffEndTaskRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if !is_safe_browser_id(&req.web_session_id) {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid web session identifier",
            json!({}),
        );
    }
    let (owner, _) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };
    let b1 = ctx.as_batch1();
    let owner_c = owner.clone();
    let sid_c = req.web_session_id.clone();
    let Some(row) = (match run_db(ctx.db, move |db| {
        db.get_personal_web_session(&owner_c, &sid_c)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    }) else {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "personal_web_session_not_found",
            "personal_web_session_not_found",
            "Web session not found",
            json!({}),
        );
    };

    let discarded = row.persistence_mode == "ephemeral";
    if discarded {
        let owner_c = owner.clone();
        let sid_c = row.session_id.clone();
        let _ = run_db(ctx.db, move |db| {
            db.mark_personal_web_session_status(&owner_c, &sid_c, "ended")
        })
        .await;
        manager.wipe_web_session_runtime(&row.session_id).await;
    } else {
        manager.close_ephemeral_web_session(&row.session_id).await;
    }

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "webSessionId": row.session_id,
            "persistenceMode": row.persistence_mode,
            "discarded": discarded,
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_handoff_logout(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    let req: HandoffLogoutRequest = match parse_body(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (owner, _) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let manager = match resolve_manager(ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };
    let b1 = ctx.as_batch1();

    let (wiped_rows, remote_logout_supported) = if let Some(sid) = req.web_session_id {
        if !is_safe_browser_id(&sid) {
            return structured_error(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_input",
                "invalid_input",
                "Invalid web session identifier",
                json!({}),
            );
        }
        let owner_c = owner.clone();
        let sid_c = sid.clone();
        let Some(updated) = (match run_db(ctx.db, move |db| {
            db.mark_personal_web_session_status(&owner_c, &sid_c, "revoked")
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        }) else {
            return structured_error(
                ctx,
                StatusCode::NOT_FOUND,
                "personal_web_session_not_found",
                "personal_web_session_not_found",
                "Web session not found",
                json!({}),
            );
        };
        let remote_supported =
            check_site_remote_logout_supported(ctx, &updated.bot_id, &updated.site_id).await;
        (vec![updated], remote_supported)
    } else if let (Some(bot_id), Some(site_id), Some(account_id)) =
        (req.bot_id, req.site_id, req.account_id)
    {
        if !is_safe_browser_id(&bot_id)
            || !is_safe_browser_id(&site_id)
            || !is_valid_account_id(&account_id)
        {
            return structured_error(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_input",
                "invalid_input",
                "Invalid logout target identifiers",
                json!({}),
            );
        }
        let bid = bot_id.clone();
        let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
            Ok(p) => p,
            Err(err) => return db_error_response(err, &b1),
        };
        let sites = parse_public_sites_from_scope_json(policy.read_scope_json.as_deref());
        let Some(site) = sites.into_iter().find(|s| s.site_id == site_id) else {
            return structured_error(
                ctx,
                StatusCode::NOT_FOUND,
                "site_not_allowlisted",
                "site_not_allowlisted",
                "Site not found",
                json!({}),
            );
        };
        let allow_synthetic = manager.is_synthetic_test_origin(&site.origin);
        let canonical_origin = match validate_public_site_policy(&site, allow_synthetic) {
            Ok(o) => o,
            Err(err) => return policy_error_response(ctx, err),
        };
        let remote_supported = site
            .handoff
            .as_ref()
            .is_some_and(|h| h.remote_logout_path.is_some());
        let owner_c = owner.clone();
        let orig_c = canonical_origin.clone();
        let acct_c = account_id.clone();
        let rows = match run_db(ctx.db, move |db| {
            db.revoke_personal_web_sessions_for_account(&owner_c, &orig_c, &acct_c)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        };
        manager
            .invalidate_active_handoffs_for_account(&owner, &canonical_origin, &account_id)
            .await;
        (rows, remote_supported)
    } else {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Provide webSessionId or (botId, siteId, accountId)",
            json!({}),
        );
    };

    let mut wiped_ids = Vec::with_capacity(wiped_rows.len());
    for row in &wiped_rows {
        manager
            .invalidate_active_handoffs_for_account(&row.owner, &row.origin, &row.account_id)
            .await;
        manager.wipe_web_session_runtime(&row.session_id).await;
        wiped_ids.push(row.session_id.clone());
    }

    let remote_logged_out = false;
    let guidance = if !remote_logout_supported {
        "Local session and encrypted profile were wiped. Remote provider logout is not supported for this site; sign out directly on the site to end remote sessions."
    } else if req.attempt_remote_logout {
        "Local session and encrypted profile were wiped. Remote provider logout was not confirmed; verify sign-out directly on the site."
    } else {
        "Local session and encrypted profile were wiped. Remote provider logout was not requested; sign out directly on the site if needed."
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "wipedSessionIds": wiped_ids,
            "localSessionWiped": true,
            "profileDeleted": true,
            "remoteLogoutSupported": remote_logout_supported,
            "remoteLoggedOut": remote_logged_out,
            "guidance": guidance,
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle_handoff_session_status(
    session_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let has_handoff_site = run_db(ctx.db, |db| db.has_verified_web_handoff_site())
        .await
        .unwrap_or(false);
    if !has_handoff_site {
        return live_error_response(
            LiveBrowserError::unavailable(
                Capability::PersonalWebHandoff,
                Reason::Disabled,
                "This feature is turned off.",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if ctx
        .state
        .live_browser()
        .is_none_or(|m| !m.has_browser_binary())
    {
        return live_error_response(
            LiveBrowserError::unavailable(
                Capability::PersonalWebHandoff,
                Reason::MissingDependency,
                "A component this feature needs is not installed.",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Err(resp) = ensure_local_owner(ctx) {
        return *resp;
    }
    if ctx.raw_query.is_some() || !ctx.body.is_empty() || !is_safe_browser_id(session_id) {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid session status request",
            json!({}),
        );
    }
    let (owner, _) = match resolve_owner_identity(ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let b1 = ctx.as_batch1();
    let sid = session_id.to_string();
    let owner_c = owner.clone();
    let Some(row) = (match run_db(ctx.db, move |db| {
        db.get_personal_web_session(&owner_c, &sid)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    }) else {
        return structured_error(
            ctx,
            StatusCode::NOT_FOUND,
            "personal_web_session_not_found",
            "personal_web_session_not_found",
            "Web session not found",
            json!({}),
        );
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "webSessionId": row.session_id,
            "botId": row.bot_id,
            "siteId": row.site_id,
            "origin": row.origin,
            "accountId": row.account_id,
            "persistenceMode": row.persistence_mode,
            "status": row.status,
            "expiresAtMs": row.expires_at_ms,
            "version": row.version,
            "observedAt": now_iso(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn check_site_remote_logout_supported(
    ctx: &Batch3Context<'_>,
    bot_id: &str,
    site_id: &str,
) -> bool {
    let bid = bot_id.to_string();
    let Ok(policy) = run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await else {
        return false;
    };
    parse_public_sites_from_scope_json(policy.read_scope_json.as_deref())
        .into_iter()
        .find(|s| s.site_id == site_id)
        .and_then(|s| s.handoff)
        .is_some_and(|h| h.remote_logout_path.is_some())
}

#[derive(Clone, Copy)]
enum TerminalReason {
    Cancel,
    Disconnect,
    Timeout,
    Fail,
}

async fn terminate_handoff(
    manager: &LiveBrowserManager,
    handoff: &mut ActiveHandoff,
    reason: TerminalReason,
) {
    if let Some(wd) = handoff.watchdog.take() {
        wd.abort();
    }
    handoff.control_lease_token = None;
    handoff.close_browser().await;
    match reason {
        TerminalReason::Cancel => handoff.state_machine.cancel(),
        TerminalReason::Disconnect => handoff.state_machine.disconnect(),
        TerminalReason::Timeout => handoff.state_machine.timeout(),
        TerminalReason::Fail => handoff.state_machine.fail(),
    }
    manager.release_handoff_locks(
        &handoff.bot_id,
        &handoff.owner,
        &handoff.canonical_origin,
        &handoff.account_id,
        &handoff.handoff_id,
    );
    manager.remove_active_handoff(&handoff.handoff_id).await;
}

async fn expire_and_wipe_session(
    ctx: &Batch3Context<'_>,
    manager: &LiveBrowserManager,
    owner: &str,
    session_id: &str,
) {
    let owner_c = owner.to_string();
    let sid_c = session_id.to_string();
    let _ = run_db(ctx.db, move |db| {
        db.mark_personal_web_session_status(&owner_c, &sid_c, "expired")
    })
    .await;
    manager.wipe_web_session_runtime(session_id).await;
}

async fn revoke_and_wipe_session(
    ctx: &Batch3Context<'_>,
    manager: &LiveBrowserManager,
    owner: &str,
    session_id: &str,
) {
    let owner_c = owner.to_string();
    let sid_c = session_id.to_string();
    let _ = run_db(ctx.db, move |db| {
        db.mark_personal_web_session_status(&owner_c, &sid_c, "revoked")
    })
    .await;
    manager.wipe_web_session_runtime(session_id).await;
}

fn protected_storage_unavailable_response(
    ctx: &Batch3Context<'_>,
    err: &VaultError,
) -> Response<Full<Bytes>> {
    structured_error(
        ctx,
        StatusCode::SERVICE_UNAVAILABLE,
        "protected_storage_unavailable",
        "protected_storage_unavailable",
        &format!(
            "Protected OS keystore is unavailable ({err}); session retention is refused and fresh login is required"
        ),
        json!({
            "requiresFreshLogin": true,
            "retentionRefused": true,
            "guidance": "Protected storage is unavailable or locked. Unlock OS keystore or sign in with an ephemeral session.",
        }),
    )
}

pub(crate) fn handoff_lock_account_key(owner: &str, origin: &str, account_id: &str) -> String {
    format!("{owner}\0{origin}\0{account_id}")
}

pub(crate) fn collect_handoff_map_ids(
    map: &BTreeMap<String, String>,
    target_id: &str,
) -> Vec<String> {
    map.iter()
        .filter(|(_, v)| v.as_str() == target_id)
        .map(|(k, _)| k.clone())
        .collect()
}
