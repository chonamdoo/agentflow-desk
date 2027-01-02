use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::header::LOCATION;
use http::{Method, Request, StatusCode};
use http_body_util::Full;
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use url::{Host, Url};

use crate::provider_login_sessions::{
    ProviderLoginError, ProviderLoginSessionManager, extract_raw_path_before_parse,
    is_safe_non_root_callback_path,
};
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

const RELAY_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CALLBACK_URL_LEN: usize = 4096;
const MAX_CODE_LEN: usize = 2048;
const MAX_STATE_LEN: usize = 1024;
const MAX_QUERY_LEN: usize = 4096;
const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove mobile_oauth_callback_relay.rs and its /login-sessions/:id/callback route arm once all supported providers support relay-free mobile and remote desktop (ssh-attach) login (e.g. Device Code).";

struct RelayFlightGuard {
    manager: Arc<ProviderLoginSessionManager>,
    attempt_id: String,
    accepted: bool,
}

impl Drop for RelayFlightGuard {
    fn drop(&mut self) {
        self.manager
            .finish_loopback_callback_relay(&self.attempt_id, self.accepted);
    }
}

fn is_class_b_disabled() -> bool {
    std::env::var(CLASS_B_OFF_ENV).is_ok_and(|v| v.trim() == "1")
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallbackRelayRequest {
    #[serde(default)]
    pub callback_url: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayValidationError {
    InvalidJson,
    MissingInput,
    ConflictingInput,
    ControlChar,
    InvalidUrl,
    InvalidScheme,
    UserInfoForbidden,
    HostForbidden,
    PortMismatch,
    InvalidPath,
    FragmentForbidden,
    InvalidQuery,
    InvalidCode,
    InvalidState,
    StateMismatch,
    TooLong,
}

impl RelayValidationError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::HostForbidden => "callback_host_forbidden",
            Self::PortMismatch => "callback_port_mismatch",
            Self::InvalidScheme => "callback_scheme_forbidden",
            _ => "invalid_callback_input",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::InvalidJson => "Invalid callback relay payload.",
            Self::MissingInput => "Provide callbackUrl, code, or query.",
            Self::ConflictingInput => "Provide only one of callbackUrl, code, or query.",
            Self::ControlChar => "Callback input must not contain control characters.",
            Self::InvalidUrl => "Callback URL could not be parsed.",
            Self::InvalidScheme => "Callback URL must use http scheme.",
            Self::UserInfoForbidden => "Callback URL must not contain userinfo.",
            Self::HostForbidden => "Callback URL host must be 127.0.0.1 or localhost.",
            Self::PortMismatch => "Callback URL port does not match the active login session.",
            Self::InvalidPath => "Callback URL path is invalid.",
            Self::FragmentForbidden => "Callback URL must not contain a fragment.",
            Self::InvalidQuery => "Callback query is invalid.",
            Self::InvalidCode => "OAuth code is invalid.",
            Self::InvalidState => "OAuth state is invalid.",
            Self::StateMismatch => "OAuth state did not match the active login session.",
            Self::TooLong => "Callback input exceeds maximum allowed length.",
        }
    }
}

pub fn parse_callback_relay_request(
    body: &[u8],
) -> Result<CallbackRelayRequest, RelayValidationError> {
    let trimmed = body.trim_ascii();
    if trimmed.is_empty() {
        return Err(RelayValidationError::MissingInput);
    }
    serde_json::from_slice::<CallbackRelayRequest>(trimmed)
        .map_err(|_| RelayValidationError::InvalidJson)
}

fn has_forbidden_char(value: &str) -> bool {
    value
        .chars()
        .any(|ch| ch.is_control() || ch == '\\' || ch == '\0')
}

fn is_allowed_loopback_host(parsed: &Url) -> bool {
    match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.octets() == [127, 0, 0, 1],
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        _ => false,
    }
}

fn is_allowed_success_redirect_host(parsed: &Url) -> bool {
    match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.octets() == [127, 0, 0, 1],
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

pub fn validate_success_redirect_uri(location: &str, assigned_port: u16) -> Option<String> {
    if assigned_port == 0 {
        return None;
    }
    let trimmed = location.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_CALLBACK_URL_LEN
        || has_forbidden_char(trimmed)
        || trimmed.contains('#')
    {
        return None;
    }
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "http"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !is_allowed_success_redirect_host(&parsed)
        || parsed.port() != Some(assigned_port)
        || parsed.fragment().is_some()
    {
        return None;
    }
    let raw_path = extract_raw_path_before_parse(trimmed)?;
    if raw_path != "/success" || !is_safe_non_root_callback_path(raw_path) {
        return None;
    }
    if parsed.path() != "/success" {
        return None;
    }
    Some(match parsed.query() {
        Some(q) if !q.is_empty() && q.len() <= MAX_QUERY_LEN && !has_forbidden_char(q) => {
            format!("/success?{q}")
        }
        Some(q) if !q.is_empty() => return None,
        _ => "/success".to_owned(),
    })
}

pub fn validate_and_build_forward_url(
    req: &CallbackRelayRequest,
    assigned_port: u16,
    assigned_path: &str,
) -> Result<String, RelayValidationError> {
    validate_and_build_forward_url_with_state(req, assigned_port, assigned_path, None)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_single_state_from_query(query: &str) -> Result<Option<String>, RelayValidationError> {
    let mut found: Option<String> = None;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        if k == "state" {
            if found.is_some() {
                return Err(RelayValidationError::InvalidState);
            }
            let val = v.into_owned();
            if val.is_empty() || val.len() > MAX_STATE_LEN || has_forbidden_char(&val) {
                return Err(RelayValidationError::InvalidState);
            }
            found = Some(val);
        }
    }
    Ok(found)
}

fn verify_expected_oauth_state(
    forward_url: &str,
    expected_oauth_state: Option<&str>,
) -> Result<(), RelayValidationError> {
    let parsed = Url::parse(forward_url).map_err(|_| RelayValidationError::InvalidUrl)?;
    let query = parsed.query().unwrap_or("");
    let actual_state = extract_single_state_from_query(query)?;
    if let Some(expected) = expected_oauth_state {
        let Some(actual) = actual_state.as_deref() else {
            return Err(RelayValidationError::StateMismatch);
        };
        if !constant_time_eq(expected.as_bytes(), actual.as_bytes()) {
            return Err(RelayValidationError::StateMismatch);
        }
    }
    Ok(())
}

pub fn validate_and_build_forward_url_with_state(
    req: &CallbackRelayRequest,
    assigned_port: u16,
    assigned_path: &str,
    expected_oauth_state: Option<&str>,
) -> Result<String, RelayValidationError> {
    if assigned_port == 0 {
        return Err(RelayValidationError::PortMismatch);
    }
    if !is_safe_non_root_callback_path(assigned_path) {
        return Err(RelayValidationError::InvalidPath);
    }
    let has_url = req
        .callback_url
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_code = req.code.as_deref().is_some_and(|s| !s.trim().is_empty());
    let has_state = req.state.as_deref().is_some_and(|s| !s.trim().is_empty());
    let has_query = req.query.as_deref().is_some_and(|s| !s.trim().is_empty());

    let mode_count = u8::from(has_url) + u8::from(has_code) + u8::from(has_query);
    if mode_count == 0 {
        return Err(RelayValidationError::MissingInput);
    }
    if mode_count > 1 || (has_state && !has_code) {
        return Err(RelayValidationError::ConflictingInput);
    }

    let forward_url =
        if let Some(raw_url) = req.callback_url.as_deref().filter(|s| !s.trim().is_empty()) {
            let trimmed = raw_url.trim();
            if trimmed.len() > MAX_CALLBACK_URL_LEN {
                return Err(RelayValidationError::TooLong);
            }
            if has_forbidden_char(trimmed) {
                return Err(RelayValidationError::ControlChar);
            }
            let parsed = Url::parse(trimmed).map_err(|_| RelayValidationError::InvalidUrl)?;
            if parsed.scheme() != "http" {
                return Err(RelayValidationError::InvalidScheme);
            }
            if !parsed.username().is_empty() || parsed.password().is_some() {
                return Err(RelayValidationError::UserInfoForbidden);
            }
            if !is_allowed_loopback_host(&parsed) {
                return Err(RelayValidationError::HostForbidden);
            }
            if parsed.port() != Some(assigned_port) {
                return Err(RelayValidationError::PortMismatch);
            }
            if parsed.fragment().is_some() {
                return Err(RelayValidationError::FragmentForbidden);
            }
            let raw_path =
                extract_raw_path_before_parse(trimmed).ok_or(RelayValidationError::InvalidPath)?;
            if !is_safe_non_root_callback_path(raw_path) || raw_path != assigned_path {
                return Err(RelayValidationError::InvalidPath);
            }
            if parsed.path() != assigned_path {
                return Err(RelayValidationError::InvalidPath);
            }
            match parsed.query() {
                Some(q) if !q.is_empty() => {
                    if q.len() > MAX_QUERY_LEN {
                        return Err(RelayValidationError::TooLong);
                    }
                    if has_forbidden_char(q) {
                        return Err(RelayValidationError::ControlChar);
                    }
                    format!("http://127.0.0.1:{assigned_port}{assigned_path}?{q}")
                }
                _ => format!("http://127.0.0.1:{assigned_port}{assigned_path}"),
            }
        } else if let Some(raw_code) = req.code.as_deref().filter(|s| !s.trim().is_empty()) {
            if raw_code.len() > MAX_CODE_LEN {
                return Err(RelayValidationError::TooLong);
            }
            if has_forbidden_char(raw_code) {
                return Err(RelayValidationError::InvalidCode);
            }
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            ser.append_pair("code", raw_code.trim());
            if let Some(raw_state) = req.state.as_deref().filter(|s| !s.trim().is_empty()) {
                if raw_state.len() > MAX_STATE_LEN {
                    return Err(RelayValidationError::TooLong);
                }
                if has_forbidden_char(raw_state) {
                    return Err(RelayValidationError::InvalidState);
                }
                ser.append_pair("state", raw_state.trim());
            }
            let query = ser.finish();
            format!("http://127.0.0.1:{assigned_port}{assigned_path}?{query}")
        } else {
            let raw_query = req.query.as_deref().map(str::trim).unwrap_or_default();
            let stripped = raw_query.strip_prefix('?').unwrap_or(raw_query);
            if stripped.is_empty() {
                return Err(RelayValidationError::InvalidQuery);
            }
            if stripped.len() > MAX_QUERY_LEN {
                return Err(RelayValidationError::TooLong);
            }
            if has_forbidden_char(stripped) || stripped.contains('#') {
                return Err(RelayValidationError::InvalidQuery);
            }
            format!("http://127.0.0.1:{assigned_port}{assigned_path}?{stripped}")
        };
    verify_expected_oauth_state(&forward_url, expected_oauth_state)?;
    Ok(forward_url)
}

async fn send_loopback_get(
    assigned_port: u16,
    target_uri: &str,
) -> Result<(u16, Option<String>), ()> {
    tokio::time::timeout(RELAY_TIMEOUT, async move {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, assigned_port))
            .await
            .map_err(|_| ())?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| ())?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method(Method::GET)
            .uri(target_uri)
            .header(http::header::HOST, format!("127.0.0.1:{assigned_port}"))
            .header(http::header::CONNECTION, "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ())?;
        let resp = sender.send_request(req).await.map_err(|_| ())?;
        let status = resp.status().as_u16();
        let location = resp
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        Ok((status, location))
    })
    .await
    .map_err(|_| ())?
}

async fn record_relay_audit(
    ctx: &Batch2Context<'_>,
    provider: &str,
    account_id: &str,
    device_id: Option<&str>,
    outcome: &'static str,
    reason_code: Option<&'static str>,
    auth_generation: i64,
) {
    let actor = ctx.actor.to_string();
    let dev = device_id.map(ToOwned::to_owned);
    let prov = provider.to_string();
    let aid = account_id.to_string();
    let _ = crate::http_primitives::run_db(ctx.db, move |db| {
        let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
            actor_kind: &actor,
            device_id: dev.as_deref(),
            provider: &prov,
            account_id: Some(&aid),
            project_id: None,
            session_id: None,
            action: "login_callback_relay",
            outcome,
            reason_code,
            auth_generation: Some(auth_generation),
        });
        Ok(())
    })
    .await;
}

pub async fn handle_callback_relay(
    ctx: &Batch2Context<'_>,
    attempt_id: &str,
    owner_session: &str,
    device_id: Option<&str>,
) -> Response<Full<Bytes>> {
    if is_class_b_disabled() {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "feature_disabled",
            "Loopback OAuth callback relay is disabled.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let parsed_req = match parse_callback_relay_request(ctx.body) {
        Ok(req) => req,
        Err(err) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                err.code(),
                err.message(),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let session = match ctx
        .state
        .provider_login_sessions
        .begin_loopback_callback_relay(attempt_id, owner_session)
    {
        Ok(session) => session,
        Err(ProviderLoginError::NotFound) => {
            return json_error_opts(
                StatusCode::NOT_FOUND,
                "login_attempt_not_found",
                "Login session was not found.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(ProviderLoginError::Conflict("callback_listener_unavailable")) => {
            return json_error_opts(
                StatusCode::CONFLICT,
                "callback_listener_unavailable",
                "Login session does not have a verified loopback callback listener.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(ProviderLoginError::Conflict("callback_relay_in_progress")) => {
            return json_error_opts(
                StatusCode::CONFLICT,
                "callback_relay_in_progress",
                "A callback relay is already in progress for this login session.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(ProviderLoginError::Conflict("callback_already_relayed")) => {
            return json_error_opts(
                StatusCode::CONFLICT,
                "callback_already_relayed",
                "A callback has already been accepted for this login session.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => {
            let (status, code, msg) = err.status_and_code();
            return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
        }
    };

    let mut flight_guard = RelayFlightGuard {
        manager: Arc::clone(&ctx.state.provider_login_sessions),
        attempt_id: session.attempt_id.clone(),
        accepted: false,
    };

    let lookup_id = session.account_id.clone();
    let acc =
        match crate::http_primitives::run_db(ctx.db, move |db| db.get_provider_account(&lookup_id))
            .await
        {
            Ok(acc) => acc,
            Err(_) => {
                return json_error_opts(
                    StatusCode::CONFLICT,
                    "account_unavailable",
                    "Provider account is unavailable for callback relay.",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        };

    let provider_kind = acc
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let enabled = acc.get("enabled").and_then(Value::as_bool) == Some(true);
    let archived = acc.get("archivedAt").is_some_and(|v| !v.is_null());
    if !enabled || archived {
        record_relay_audit(
            ctx,
            &provider_kind,
            &session.account_id,
            device_id,
            "denied",
            Some("account_unavailable"),
            session.auth_generation as i64,
        )
        .await;
        return json_error_opts(
            StatusCode::CONFLICT,
            "account_unavailable",
            "Provider account is disabled or archived.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let is_subscription_cli =
        acc.get("authMode").and_then(Value::as_str) == Some("subscription_cli");
    if !is_subscription_cli {
        record_relay_audit(
            ctx,
            &provider_kind,
            &session.account_id,
            device_id,
            "denied",
            Some("owner_required"),
            session.auth_generation as i64,
        )
        .await;
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only subscription CLI accounts support loopback callback relay.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let live_gen = acc
        .get("authGeneration")
        .and_then(Value::as_i64)
        .and_then(|g| u64::try_from(g).ok());
    if live_gen != Some(session.auth_generation) {
        drop(flight_guard);
        ctx.state
            .provider_login_sessions
            .cancel_stale_for_relay(
                &session.attempt_id,
                owner_session,
                "auth_generation_changed",
                "Login attempt is stale because the account auth generation changed.",
            )
            .await;
        record_relay_audit(
            ctx,
            &provider_kind,
            &session.account_id,
            device_id,
            "denied",
            Some("login_attempt_stale"),
            session.auth_generation as i64,
        )
        .await;
        return json_error_opts(
            StatusCode::CONFLICT,
            "login_attempt_stale",
            "Login attempt is stale because the account auth generation changed.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let live_profile_dir =
        crate::routes_batch2::providers_secrets::normalized_profile_dir_for_binding(
            ctx.data_dir,
            &acc,
        );
    if !callback_session_binding_matches(
        &session.provider_id,
        session.profile_dir.as_deref(),
        &provider_kind,
        live_profile_dir.as_ref().ok().map(Option::as_deref),
    ) {
        drop(flight_guard);
        ctx.state
            .provider_login_sessions
            .cancel_stale_for_relay(
                &session.attempt_id,
                owner_session,
                "profile_dir_changed",
                "Login attempt is stale because the account provider or profile directory changed.",
            )
            .await;
        record_relay_audit(
            ctx,
            &provider_kind,
            &session.account_id,
            device_id,
            "denied",
            Some("login_attempt_stale"),
            session.auth_generation as i64,
        )
        .await;
        return json_error_opts(
            StatusCode::CONFLICT,
            "login_attempt_stale",
            "Login attempt is stale because the account provider or profile directory changed.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    if let Err(err) = ctx
        .state
        .provider_login_sessions
        .is_awaiting_user_for_relay(&session.attempt_id, owner_session, session.auth_generation)
    {
        let (status, code, msg) = err.status_and_code();
        return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
    }

    let forward_url = match validate_and_build_forward_url_with_state(
        &parsed_req,
        session.assigned_port,
        &session.assigned_path,
        session.expected_oauth_state.as_deref(),
    ) {
        Ok(url) => url,
        Err(err) => {
            record_relay_audit(
                ctx,
                &provider_kind,
                &session.account_id,
                device_id,
                "denied",
                Some(err.code()),
                session.auth_generation as i64,
            )
            .await;
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                err.code(),
                err.message(),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let target_prefix = format!("http://127.0.0.1:{}", session.assigned_port);
    let Some(target_uri) = forward_url.strip_prefix(&target_prefix) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_callback_input",
            "Callback URL does not match the active login session.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    if let Err(err) = ctx
        .state
        .provider_login_sessions
        .is_awaiting_user_for_relay(&session.attempt_id, owner_session, session.auth_generation)
    {
        let (status, code, msg) = err.status_and_code();
        return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
    }

    match send_loopback_get(session.assigned_port, target_uri).await {
        Ok((code_num, _)) if (200..300).contains(&code_num) => {
            record_relay_audit(
                ctx,
                &provider_kind,
                &session.account_id,
                device_id,
                "allowed",
                Some("forwarded"),
                session.auth_generation as i64,
            )
            .await;
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "attemptId": session.attempt_id,
                    "outcome": "forwarded",
                    "forwardedStatus": code_num,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Ok((code_num, Some(location))) if is_redirect_status(code_num) => {
            let Some(success_uri) = validate_success_redirect_uri(&location, session.assigned_port)
            else {
                record_relay_audit(
                    ctx,
                    &provider_kind,
                    &session.account_id,
                    device_id,
                    "denied",
                    Some("callback_relay_failed"),
                    session.auth_generation as i64,
                )
                .await;
                return json_response_opts(
                    StatusCode::BAD_GATEWAY,
                    &json!({
                        "error": {
                            "code": "callback_relay_failed",
                            "message": "Loopback callback listener returned a disallowed redirect.",
                        },
                        "attemptId": session.attempt_id,
                        "forwardedStatus": code_num,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            if let Err(err) = ctx
                .state
                .provider_login_sessions
                .is_awaiting_user_for_relay(
                    &session.attempt_id,
                    owner_session,
                    session.auth_generation,
                )
            {
                let (status, code, msg) = err.status_and_code();
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            }
            match send_loopback_get(session.assigned_port, &success_uri).await {
                Ok((success_status, _)) if (200..300).contains(&success_status) => {
                    flight_guard.accepted = true;
                    record_relay_audit(
                        ctx,
                        &provider_kind,
                        &session.account_id,
                        device_id,
                        "allowed",
                        Some("relayed"),
                        session.auth_generation as i64,
                    )
                    .await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "ok": true,
                            "attemptId": session.attempt_id,
                            "outcome": "relayed",
                            "forwardedStatus": success_status,
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Ok((success_status, _)) => json_response_opts(
                    StatusCode::BAD_GATEWAY,
                    &json!({
                        "error": {
                            "code": "callback_relay_failed",
                            "message": "Loopback success completion ping was not accepted.",
                        },
                        "attemptId": session.attempt_id,
                        "forwardedStatus": success_status,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(()) => json_error_opts(
                    StatusCode::BAD_GATEWAY,
                    "callback_relay_failed",
                    "Failed to complete loopback success ping.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            }
        }
        Ok((code_num, _)) => json_response_opts(
            StatusCode::BAD_GATEWAY,
            &json!({
                "error": {
                    "code": "callback_relay_failed",
                    "message": "Loopback callback listener did not accept the callback.",
                },
                "attemptId": session.attempt_id,
                "forwardedStatus": code_num,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(()) => json_error_opts(
            StatusCode::BAD_GATEWAY,
            "callback_relay_failed",
            "Failed to reach the active loopback callback listener.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn canonical_provider_binding_id(raw: &str) -> Option<&'static str> {
    crate::providers::SupportedProvider::from_id(raw)
        .ok()
        .map(crate::providers::SupportedProvider::id)
}

fn callback_session_binding_matches(
    session_provider_id: &str,
    session_profile_dir: Option<&std::path::Path>,
    live_provider_kind: &str,
    live_profile_dir: Option<Option<&std::path::Path>>,
) -> bool {
    let provider_matches = match (
        canonical_provider_binding_id(session_provider_id),
        canonical_provider_binding_id(live_provider_kind),
    ) {
        (Some(expected), Some(actual)) => expected == actual,
        _ => false,
    };
    provider_matches && live_profile_dir.is_some_and(|dir| dir == session_profile_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn validates_allowed_loopback_urls_and_code_payloads() {
        let req_ip = CallbackRelayRequest {
            callback_url: Some(
                "http://127.0.0.1:41234/auth/callback?code=abc&state=xyz".to_owned(),
            ),
            code: None,
            state: None,
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&req_ip, 41234, "/auth/callback"),
            Ok("http://127.0.0.1:41234/auth/callback?code=abc&state=xyz".to_owned())
        );

        let req_lh = CallbackRelayRequest {
            callback_url: Some("http://localhost:41234/auth/callback?code=abc".to_owned()),
            code: None,
            state: None,
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&req_lh, 41234, "/auth/callback"),
            Ok("http://127.0.0.1:41234/auth/callback?code=abc".to_owned())
        );

        let req_code = CallbackRelayRequest {
            callback_url: None,
            code: Some("secret-code".to_owned()),
            state: Some("secret-state".to_owned()),
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&req_code, 41234, "/oauth/cb"),
            Ok("http://127.0.0.1:41234/oauth/cb?code=secret-code&state=secret-state".to_owned())
        );

        let req_query = CallbackRelayRequest {
            callback_url: None,
            code: None,
            state: None,
            query: Some("?code=q1&state=s1".to_owned()),
        };
        assert_eq!(
            validate_and_build_forward_url(&req_query, 41234, "/auth/callback"),
            Ok("http://127.0.0.1:41234/auth/callback?code=q1&state=s1".to_owned())
        );
    }

    #[test]
    fn validates_single_hop_success_redirect_strictly() {
        assert_eq!(
            validate_success_redirect_uri("http://localhost:41234/success?id_token=jwt", 41234),
            Some("/success?id_token=jwt".to_owned())
        );
        assert_eq!(
            validate_success_redirect_uri("http://127.0.0.1:41234/success", 41234),
            Some("/success".to_owned())
        );
        assert_eq!(
            validate_success_redirect_uri("http://[::1]:41234/success", 41234),
            Some("/success".to_owned())
        );
        for bad in [
            "/success?ok=1",
            "/success",
            "http://169.254.169.254:41234/success",
            "http://localhost:9999/success",
            "http://localhost:41234/other",
            "http://localhost:41234/success/extra",
            "http://localhost:41234/auth/../success",
            "http://localhost:41234/%2e%2e/success",
            "https://localhost:41234/success",
            "http://localhost:41234/success#frag",
            "//evil.example/success",
        ] {
            assert_eq!(validate_success_redirect_uri(bad, 41234), None, "bad={bad}");
        }
    }

    #[test]
    fn rejects_ssrf_port_mismatch_scheme_traversal_root_path_and_control_chars() {
        let cases = [
            (
                "http://169.254.169.254:41234/auth/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://evil.example:41234/auth/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://127.0.0.2:41234/auth/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://localhost.evil.com:41234/auth/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://[::1]:41234/auth/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://127.0.0.1:50000/auth/callback?code=x",
                RelayValidationError::PortMismatch,
            ),
            (
                "http://127.0.0.1/auth/callback?code=x",
                RelayValidationError::PortMismatch,
            ),
            (
                "https://127.0.0.1:41234/auth/callback?code=x",
                RelayValidationError::InvalidScheme,
            ),
            ("file:///etc/passwd", RelayValidationError::InvalidScheme),
            (
                "http://user:pass@127.0.0.1:41234/auth/callback?code=x",
                RelayValidationError::UserInfoForbidden,
            ),
            (
                "http://127.0.0.1:41234/auth/../auth/callback?code=x",
                RelayValidationError::InvalidPath,
            ),
            (
                "http://127.0.0.1:41234/auth/%2e%2e/auth/callback?code=x",
                RelayValidationError::InvalidPath,
            ),
            (
                "http://127.0.0.1:41234/other?code=x",
                RelayValidationError::InvalidPath,
            ),
            (
                "http://127.0.0.1:41234/?code=x",
                RelayValidationError::InvalidPath,
            ),
            (
                "http://127.0.0.1:41234/auth/callback?code=x#frag",
                RelayValidationError::FragmentForbidden,
            ),
            (
                "http://127.0.0.1:41234/auth/callback?code=x\r\nX:1",
                RelayValidationError::ControlChar,
            ),
            (
                "http://127.0.0.1:41234\\@evil.com/auth/callback?code=x",
                RelayValidationError::ControlChar,
            ),
        ];
        for (url, expected) in cases {
            let req = CallbackRelayRequest {
                callback_url: Some(url.to_owned()),
                code: None,
                state: None,
                query: None,
            };
            assert_eq!(
                validate_and_build_forward_url(&req, 41234, "/auth/callback"),
                Err(expected),
                "url={url}"
            );
            assert!(!expected.message().contains("code=x"));
        }
        let root_req = CallbackRelayRequest {
            callback_url: None,
            code: Some("c1".to_owned()),
            state: None,
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&root_req, 41234, "/"),
            Err(RelayValidationError::InvalidPath)
        );
        assert_eq!(
            RelayValidationError::MissingInput.code(),
            "invalid_callback_input"
        );
        assert_eq!(
            parse_callback_relay_request(b"{}").map(|r| validate_and_build_forward_url(
                &r,
                41234,
                "/auth/callback"
            )),
            Ok(Err(RelayValidationError::MissingInput))
        );
        assert_eq!(
            ProviderLoginError::Conflict("callback_relay_in_progress")
                .status_and_code()
                .1,
            "callback_relay_in_progress"
        );
    }

    #[tokio::test]
    async fn relay_client_forwards_to_loopback_and_returns_redirect_without_following() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0_u8; 1024];
            let n = sock.read(&mut buf).await.expect("read");
            let req_line = String::from_utf8_lossy(&buf[..n]).into_owned();
            sock.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("write");
            req_line
        });

        let (status, location) = send_loopback_get(port, "/auth/callback?code=c1&state=s1")
            .await
            .expect("send");
        assert_eq!(status, 302);
        assert_eq!(
            location.as_deref(),
            Some("http://169.254.169.254/latest/meta-data/")
        );
        let req_line = server.await.expect("join");
        assert!(req_line.starts_with("GET /auth/callback?code=c1&state=s1 HTTP/1.1"));
    }

    #[test]
    fn enforces_rfc9700_exact_oauth_state_binding_without_leaking_state() {
        let expected = "expected-opaque-state-123";
        let ok_url = CallbackRelayRequest {
            callback_url: Some(format!(
                "http://127.0.0.1:41234/auth/callback?code=abc&state={expected}"
            )),
            code: None,
            state: None,
            query: None,
        };
        assert!(
            validate_and_build_forward_url_with_state(
                &ok_url,
                41234,
                "/auth/callback",
                Some(expected)
            )
            .is_ok()
        );

        let ok_code = CallbackRelayRequest {
            callback_url: None,
            code: Some("abc".to_owned()),
            state: Some(expected.to_owned()),
            query: None,
        };
        assert!(
            validate_and_build_forward_url_with_state(
                &ok_code,
                41234,
                "/auth/callback",
                Some(expected)
            )
            .is_ok()
        );

        let ok_query = CallbackRelayRequest {
            callback_url: None,
            code: None,
            state: None,
            query: Some(format!("code=abc&state={expected}")),
        };
        assert!(
            validate_and_build_forward_url_with_state(
                &ok_query,
                41234,
                "/auth/callback",
                Some(expected)
            )
            .is_ok()
        );

        for (bad_req, expected_err) in [
            (
                CallbackRelayRequest {
                    callback_url: Some("http://127.0.0.1:41234/auth/callback?code=abc".to_owned()),
                    code: None,
                    state: None,
                    query: None,
                },
                RelayValidationError::StateMismatch,
            ),
            (
                CallbackRelayRequest {
                    callback_url: None,
                    code: Some("abc".to_owned()),
                    state: None,
                    query: None,
                },
                RelayValidationError::StateMismatch,
            ),
            (
                CallbackRelayRequest {
                    callback_url: None,
                    code: Some("abc".to_owned()),
                    state: Some("wrong-state-secret".to_owned()),
                    query: None,
                },
                RelayValidationError::StateMismatch,
            ),
            (
                CallbackRelayRequest {
                    callback_url: Some(format!(
                        "http://127.0.0.1:41234/auth/callback?code=abc&state={expected}&state={expected}"
                    )),
                    code: None,
                    state: None,
                    query: None,
                },
                RelayValidationError::InvalidState,
            ),
            (
                CallbackRelayRequest {
                    callback_url: None,
                    code: None,
                    state: None,
                    query: Some(format!("code=abc&state=wrong&state={expected}")),
                },
                RelayValidationError::InvalidState,
            ),
        ] {
            let err = validate_and_build_forward_url_with_state(
                &bad_req,
                41234,
                "/auth/callback",
                Some(expected),
            )
            .expect_err("must reject state violation");
            assert_eq!(err, expected_err);
            assert_eq!(err.code(), "invalid_callback_input");
            assert!(!err.message().contains(expected));
            assert!(!err.message().contains("wrong-state-secret"));
        }
    }

    #[test]
    fn callback_session_binding_rejects_provider_or_profile_dir_drift() {
        let dir_a = std::path::Path::new("/data/profiles/acc-a");
        let dir_b = std::path::Path::new("/data/profiles/acc-b");
        let claude_id = crate::providers::SupportedProvider::Claude.id();
        let codex_id = crate::providers::SupportedProvider::Codex.id();
        let claude_alias = crate::providers::SupportedProvider::Claude
            .descriptor()
            .aliases[0];
        assert!(callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            claude_id,
            Some(Some(dir_a)),
        ));
        assert!(callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            claude_alias,
            Some(Some(dir_a)),
        ));
        assert!(callback_session_binding_matches(
            claude_id,
            None,
            claude_id,
            Some(None),
        ));
        assert!(!callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            codex_id,
            Some(Some(dir_a)),
        ));
        assert!(!callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            "unknown-provider",
            Some(Some(dir_a)),
        ));
        assert!(!callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            claude_id,
            Some(Some(dir_b)),
        ));
        assert!(!callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            claude_id,
            Some(None),
        ));
        assert!(!callback_session_binding_matches(
            claude_id,
            Some(dir_a),
            claude_id,
            None,
        ));
    }
}
