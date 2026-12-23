use bytes::Bytes;
use http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_TYPE, REFERRER_POLICY,
};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;

pub fn is_valid_csp_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'[' | b']' | b':'))
}

pub fn ui_content_security_policy(host: Option<&str>) -> String {
    let sockets = match host {
        Some(h) if is_valid_csp_host(h) => format!(" ws://{h} wss://{h}"),
        _ => String::new(),
    };
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' data: blob:; connect-src 'self'{sockets}; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    )
}

pub fn is_wildcard_origin_value(raw: &str) -> bool {
    raw.split(',').any(|part| part.trim() == "*")
}

pub fn has_wildcard_cors_with_credentials(headers: &HeaderMap) -> bool {
    let has_wildcard_origin = headers
        .get_all(ACCESS_CONTROL_ALLOW_ORIGIN)
        .iter()
        .any(|val| val.to_str().ok().is_some_and(is_wildcard_origin_value));
    if !has_wildcard_origin {
        return false;
    }
    headers
        .get_all(ACCESS_CONTROL_ALLOW_CREDENTIALS)
        .iter()
        .any(|val| {
            val.to_str()
                .ok()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("true"))
        })
}

pub fn strip_invalid_cors_wildcard_credentials(headers: &mut HeaderMap) -> bool {
    if !has_wildcard_cors_with_credentials(headers) {
        return false;
    }
    headers.remove(ACCESS_CONTROL_ALLOW_CREDENTIALS);
    headers.remove(ACCESS_CONTROL_ALLOW_ORIGIN);
    true
}

pub fn enforce_cors_credentials_guard<B>(mut response: Response<B>) -> Response<B> {
    strip_invalid_cors_wildcard_credentials(response.headers_mut());
    response
}

pub fn with_csp_header<B>(mut response: Response<B>, raw_host: Option<&str>) -> Response<B> {
    strip_invalid_cors_wildcard_credentials(response.headers_mut());
    let csp_name = HeaderName::from_static("content-security-policy");
    if !response.headers().contains_key(&csp_name) {
        let csp = ui_content_security_policy(raw_host);
        if let Ok(val) = HeaderValue::from_str(&csp) {
            response.headers_mut().insert(csp_name, val);
        }
    }
    if !response.headers().contains_key(REFERRER_POLICY) {
        response
            .headers_mut()
            .insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    }
    response
}

#[derive(Debug, Serialize)]
pub struct ErrorBody<'a> {
    pub code: &'a str,
    pub message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'a str>,
    #[serde(rename = "botId", skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct ErrorEnvelope<'a> {
    pub error: ErrorBody<'a>,
}

pub fn json_response_opts<T: Serialize>(
    status: StatusCode,
    payload: &T,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let encoded = serde_json::to_vec(payload).unwrap_or_else(|_| {
        b"{\"error\":{\"code\":\"internal\",\"message\":\"Serialization error\"}}".to_vec()
    });
    let resp = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(encoded)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    if skip_csp {
        enforce_cors_credentials_guard(resp)
    } else {
        with_csp_header(resp, csp_host)
    }
}

pub fn json_error_opts(
    status: StatusCode,
    code: &str,
    message: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_response_opts(
        status,
        &ErrorEnvelope {
            error: ErrorBody {
                code,
                message,
                capability: None,
                reason: None,
                bot_id: None,
            },
        },
        csp_host,
        skip_csp,
    )
}

pub fn boot_hold_response(csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::CONFLICT,
        "host_boot_hold",
        "Host is in boot-hold mode; resume the host before starting new work.",
        csp_host,
        skip_csp,
    )
}
