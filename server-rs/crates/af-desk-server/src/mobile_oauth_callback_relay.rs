use std::net::Ipv4Addr;
use std::time::Duration;

use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::Full;
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;
use url::{Host, Url};

use crate::provider_login_sessions::ProviderLoginError;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

const RELAY_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CALLBACK_URL_LEN: usize = 4096;
const MAX_CODE_LEN: usize = 2048;
const MAX_STATE_LEN: usize = 1024;
const MAX_QUERY_LEN: usize = 4096;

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

fn is_safe_callback_path(path: &str) -> bool {
    if !path.starts_with('/') || path.starts_with("//") || has_forbidden_char(path) {
        return false;
    }
    let decoded = url::form_urlencoded::parse(format!("p={path}").as_bytes())
        .find(|(k, _)| k == "p")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    if has_forbidden_char(&decoded) {
        return false;
    }
    for segment in path.split('/') {
        if segment == ".." || segment.eq_ignore_ascii_case("%2e%2e") {
            return false;
        }
    }
    for segment in decoded.split('/') {
        if segment == ".." {
            return false;
        }
    }
    true
}

fn is_allowed_loopback_host(parsed: &Url) -> bool {
    match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.octets() == [127, 0, 0, 1],
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        _ => false,
    }
}

fn normalize_expected_path(expected_path: Option<&str>) -> &str {
    match expected_path {
        Some(p) if is_safe_callback_path(p) => p,
        _ => "/",
    }
}

pub fn validate_and_build_forward_url(
    req: &CallbackRelayRequest,
    assigned_port: u16,
    assigned_path: Option<&str>,
) -> Result<String, RelayValidationError> {
    if assigned_port == 0 {
        return Err(RelayValidationError::PortMismatch);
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

    if let Some(raw_url) = req.callback_url.as_deref().filter(|s| !s.trim().is_empty()) {
        if raw_url.len() > MAX_CALLBACK_URL_LEN {
            return Err(RelayValidationError::TooLong);
        }
        if has_forbidden_char(raw_url) {
            return Err(RelayValidationError::ControlChar);
        }
        let parsed = Url::parse(raw_url.trim()).map_err(|_| RelayValidationError::InvalidUrl)?;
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
        let path = parsed.path();
        if !is_safe_callback_path(path) {
            return Err(RelayValidationError::InvalidPath);
        }
        if let Some(expected) = assigned_path
            && is_safe_callback_path(expected)
            && expected != "/"
            && path != expected
        {
            return Err(RelayValidationError::InvalidPath);
        }
        return Ok(match parsed.query() {
            Some(q) if !q.is_empty() => {
                if q.len() > MAX_QUERY_LEN {
                    return Err(RelayValidationError::TooLong);
                }
                if has_forbidden_char(q) {
                    return Err(RelayValidationError::ControlChar);
                }
                format!("http://127.0.0.1:{assigned_port}{path}?{q}")
            }
            _ => format!("http://127.0.0.1:{assigned_port}{path}"),
        });
    }

    let path = normalize_expected_path(assigned_path);

    if let Some(raw_code) = req.code.as_deref().filter(|s| !s.trim().is_empty()) {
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
        return Ok(format!("http://127.0.0.1:{assigned_port}{path}?{query}"));
    }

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
    Ok(format!("http://127.0.0.1:{assigned_port}{path}?{stripped}"))
}

async fn send_loopback_get(assigned_port: u16, target_uri: &str) -> Result<u16, ()> {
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
        Ok(resp.status().as_u16())
    })
    .await
    .map_err(|_| ())?
}

pub async fn handle_callback_relay(
    ctx: &Batch2Context<'_>,
    attempt_id: &str,
) -> Response<Full<Bytes>> {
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
        .active_loopback_session(attempt_id)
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
                "Login session does not have an active loopback callback listener.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => {
            let (status, code, msg) = err.status_and_code();
            return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
        }
    };

    if session.owner_session != ctx.actor {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only the caller that started this login session can relay its callback.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let lookup_id = session.account_id.clone();
    let current_gen =
        crate::http_primitives::run_db(ctx.db, move |db| db.get_provider_account(&lookup_id))
            .await
            .ok()
            .and_then(|acc| {
                acc.get("authGeneration")
                    .and_then(serde_json::Value::as_i64)
                    .and_then(|g| u64::try_from(g).ok())
            });
    if let Some(live_gen) = current_gen
        && live_gen != session.auth_generation
    {
        return json_error_opts(
            StatusCode::CONFLICT,
            "login_attempt_stale",
            "Login attempt is stale because the account auth generation changed.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let forward_url = match validate_and_build_forward_url(
        &parsed_req,
        session.assigned_port,
        session.assigned_path.as_deref(),
    ) {
        Ok(url) => url,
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

    match send_loopback_get(session.assigned_port, target_uri).await {
        Ok(code_num) if (200..300).contains(&code_num) => json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "attemptId": session.attempt_id,
                "forwardedStatus": code_num,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(code_num) => json_response_opts(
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn validates_allowed_loopback_urls_and_code_payloads() {
        let req_ip = CallbackRelayRequest {
            callback_url: Some("http://127.0.0.1:41234/callback?code=abc&state=xyz".to_owned()),
            code: None,
            state: None,
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&req_ip, 41234, Some("/callback")),
            Ok("http://127.0.0.1:41234/callback?code=abc&state=xyz".to_owned())
        );

        let req_lh = CallbackRelayRequest {
            callback_url: Some("http://localhost:41234/callback?code=abc".to_owned()),
            code: None,
            state: None,
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&req_lh, 41234, Some("/callback")),
            Ok("http://127.0.0.1:41234/callback?code=abc".to_owned())
        );

        let req_code = CallbackRelayRequest {
            callback_url: None,
            code: Some("secret-code".to_owned()),
            state: Some("secret-state".to_owned()),
            query: None,
        };
        assert_eq!(
            validate_and_build_forward_url(&req_code, 41234, Some("/oauth/cb")),
            Ok("http://127.0.0.1:41234/oauth/cb?code=secret-code&state=secret-state".to_owned())
        );

        let req_query = CallbackRelayRequest {
            callback_url: None,
            code: None,
            state: None,
            query: Some("?code=q1&state=s1".to_owned()),
        };
        assert_eq!(
            validate_and_build_forward_url(&req_query, 41234, Some("/callback")),
            Ok("http://127.0.0.1:41234/callback?code=q1&state=s1".to_owned())
        );
    }

    #[test]
    fn rejects_ssrf_port_mismatch_scheme_traversal_and_control_chars() {
        let cases = [
            (
                "http://169.254.169.254:41234/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://evil.example:41234/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://127.0.0.2:41234/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://localhost.evil.com:41234/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://[::1]:41234/callback?code=x",
                RelayValidationError::HostForbidden,
            ),
            (
                "http://127.0.0.1:50000/callback?code=x",
                RelayValidationError::PortMismatch,
            ),
            (
                "http://127.0.0.1/callback?code=x",
                RelayValidationError::PortMismatch,
            ),
            (
                "https://127.0.0.1:41234/callback?code=x",
                RelayValidationError::InvalidScheme,
            ),
            ("file:///etc/passwd", RelayValidationError::InvalidScheme),
            (
                "http://user:pass@127.0.0.1:41234/callback?code=x",
                RelayValidationError::UserInfoForbidden,
            ),
            (
                "http://127.0.0.1:41234/../secret?code=x",
                RelayValidationError::InvalidPath,
            ),
            (
                "http://127.0.0.1:41234/other?code=x",
                RelayValidationError::InvalidPath,
            ),
            (
                "http://127.0.0.1:41234/callback?code=x#frag",
                RelayValidationError::FragmentForbidden,
            ),
            (
                "http://127.0.0.1:41234/callback?code=x\r\nX:1",
                RelayValidationError::ControlChar,
            ),
            (
                "http://127.0.0.1:41234\\@evil.com/callback?code=x",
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
                validate_and_build_forward_url(&req, 41234, Some("/callback")),
                Err(expected),
                "url={url}"
            );
            assert!(!expected.message().contains("code=x"));
        }
        assert_eq!(
            RelayValidationError::MissingInput.code(),
            "invalid_callback_input"
        );
        assert_eq!(
            parse_callback_relay_request(b"{}").map(|r| validate_and_build_forward_url(
                &r,
                41234,
                Some("/callback")
            )),
            Ok(Err(RelayValidationError::MissingInput))
        );
    }

    #[tokio::test]
    async fn relay_client_forwards_to_loopback_and_does_not_follow_redirects() {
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

        let status = send_loopback_get(port, "/callback?code=c1&state=s1")
            .await
            .expect("send");
        assert_eq!(status, 302);
        let req_line = server.await.expect("join");
        assert!(req_line.starts_with("GET /callback?code=c1&state=s1 HTTP/1.1"));
    }
}
