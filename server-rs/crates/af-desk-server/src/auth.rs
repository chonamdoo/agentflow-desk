use std::collections::HashSet;

use bytes::Bytes;
use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, SET_COOKIE};
use http::request::Parts;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;

use crate::routes_wave0::json_error;

const FORBIDDEN_LOCAL_PROXY_HEADERS: &[&str] = &[
    "tailscale-user-login",
    "tailscale-user-name",
    "tailscale-user-profile-pic",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
];

const PUBLIC_PATHS: &[&str] = &["/api/health", "/mcp", "/.well-known/afdesk/environment"];

const PWA_FILES: &[&str] = &[
    "/manifest.webmanifest",
    "/favicon.svg",
    "/apple-touch-icon.png",
    "/icons/icon-192.png",
    "/icons/icon-512.png",
    "/icons/maskable-192.png",
    "/icons/maskable-512.png",
];

const AUTH_PATHS: &[&str] = &["/api/auth/status", "/api/auth/sign-in", "/api/auth/sign-out"];

const UNAUTHORIZED_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>AgentFlow</title>\n<style>body{font-family:system-ui,sans-serif;background:#0b0d10;color:#e6e8eb;display:grid;place-items:center;height:100vh;margin:0}\nmain{max-width:28rem;text-align:center}code{background:#1b1f24;padding:.15rem .4rem;border-radius:.3rem}</style></head>\n<body><main><h1>AgentFlow is locked</h1><p>Open AgentFlow from the desktop app or run <code>npx agentflow</code> to get an authenticated link.</p></main></body></html>";

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub token: String,
    pub port: u16,
    pub allowed_origins: HashSet<String>,
}

impl AuthConfig {
    pub fn new(token: String, port: u16) -> Self {
        let allowed_origins = [
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
            format!("http://[::1]:{port}"),
        ]
        .into_iter()
        .collect();
        Self {
            token,
            port,
            allowed_origins,
        }
    }

    pub fn cookie_name(&self) -> String {
        format!("codeden_token_{}", self.port)
    }
}

pub enum AuthDecision {
    Allow { set_cookie: Option<String> },
    Respond(Response<Full<Bytes>>),
}

pub fn authorize_request(parts: &Parts, config: &AuthConfig) -> AuthDecision {
    for name in FORBIDDEN_LOCAL_PROXY_HEADERS {
        if parts.headers.contains_key(*name) {
            return AuthDecision::Respond(text_response(
                StatusCode::FORBIDDEN,
                "Forbidden proxy header",
            ));
        }
    }

    let raw_host = parts
        .headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let normalized_host = normalize_host_header(raw_host);
    let host_name = hostname_of(&normalized_host);
    if normalized_host.is_empty() || !is_loopback_host(&host_name) {
        return AuthDecision::Respond(text_response(StatusCode::FORBIDDEN, "Forbidden host"));
    }

    if let Some(origin_val) = parts.headers.get(ORIGIN) {
        let origin = origin_val.to_str().unwrap_or("");
        if !origin.is_empty() && !config.allowed_origins.contains(origin) {
            return AuthDecision::Respond(text_response(StatusCode::FORBIDDEN, "Forbidden origin"));
        }
    }

    let path = parts.uri.path();
    if PUBLIC_PATHS.contains(&path) || PWA_FILES.contains(&path) || AUTH_PATHS.contains(&path) {
        return AuthDecision::Allow { set_cookie: None };
    }

    if let Some(query_token) = extract_query_token(parts.uri.query()) {
        if !tokens_equal(&query_token, &config.token) {
            return AuthDecision::Respond(text_response(StatusCode::UNAUTHORIZED, "Invalid token"));
        }
        let cookie_header = format!(
            "{}={}; Path=/; HttpOnly; SameSite=Strict",
            config.cookie_name(),
            config.token
        );
        if parts.method == Method::GET && !path.starts_with("/api/") && path != "/ws" {
            let location = strip_query_param(path, parts.uri.query(), "token");
            let builder = Response::builder()
                .status(StatusCode::FOUND)
                .header(LOCATION, location)
                .header(SET_COOKIE, cookie_header);
            if let Ok(resp) = builder.body(Full::new(Bytes::new())) {
                return AuthDecision::Respond(resp);
            }
            return AuthDecision::Respond(text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
            ));
        }
        return AuthDecision::Allow {
            set_cookie: Some(cookie_header),
        };
    }

    if let Some(bearer) = extract_bearer_token(parts) {
        if tokens_equal(bearer, &config.token) {
            return AuthDecision::Allow { set_cookie: None };
        }
    } else if let Some(cookie_token) = extract_cookie_token(parts, &config.cookie_name())
        && tokens_equal(cookie_token, &config.token)
    {
        return AuthDecision::Allow { set_cookie: None };
    }

    if parts
        .headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"))
    {
        return AuthDecision::Respond(html_response(StatusCode::UNAUTHORIZED, UNAUTHORIZED_PAGE));
    }

    AuthDecision::Respond(json_error(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Missing or invalid token",
    ))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host,
        "127.0.0.1" | "localhost" | "[::1]" | "::1" | "10.0.2.2"
    )
}

fn normalize_host_header(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }

    let (host_part, mut port_part) = if trimmed.starts_with('[') {
        let Some(close) = trimmed.find(']') else {
            return trimmed;
        };
        let host = &trimmed[..=close];
        let rest = &trimmed[close + 1..];
        if let Some(port) = rest.strip_prefix(':') {
            (host.to_string(), port.to_string())
        } else if !rest.is_empty() {
            return trimmed;
        } else {
            (host.to_string(), String::new())
        }
    } else {
        match (trimmed.find(':'), trimmed.rfind(':')) {
            (None, _) => (trimmed, String::new()),
            (Some(first), Some(last)) if first != last => (format!("[{trimmed}]"), String::new()),
            (Some(colon), _) => (trimmed[..colon].to_string(), trimmed[colon + 1..].to_string()),
        }
    };

    if port_part == "80" {
        port_part.clear();
    }

    if port_part.is_empty() {
        host_part
    } else {
        format!("{host_part}:{port_part}")
    }
}

fn hostname_of(host: &str) -> String {
    if host.starts_with('[') {
        return match host.find(']') {
            Some(close) => host[..=close].to_string(),
            None => host.to_string(),
        };
    }
    match (host.find(':'), host.rfind(':')) {
        (None, _) => host.to_string(),
        (Some(first), Some(last)) if first != last => format!("[{host}]"),
        (Some(_), Some(last)) => host[..last].to_string(),
        _ => host.to_string(),
    }
}

fn extract_bearer_token(parts: &Parts) -> Option<&str> {
    let auth = parts.headers.get(AUTHORIZATION)?.to_str().ok()?;
    let prefix = auth.get(..7)?;
    if prefix.eq_ignore_ascii_case("bearer ") {
        Some(auth[7..].trim())
    } else {
        None
    }
}

fn extract_cookie_token<'a>(parts: &'a Parts, cookie_name: &str) -> Option<&'a str> {
    for value in parts.headers.get_all(COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if let Some((name, val)) = trimmed.split_once('=')
                && name.trim() == cookie_name
            {
                return Some(val.trim());
            }
        }
    }
    None
}

fn extract_query_token(query: Option<&str>) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
        if key == "token" {
            return Some(percent_decode(val));
        }
    }
    None
}

fn strip_query_param(path: &str, query: Option<&str>, target_key: &str) -> String {
    let Some(query) = query else {
        return path.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let key = pair.split_once('=').map_or(*pair, |(k, _)| k);
            key != target_key
        })
        .collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2]))
        {
            out.push((hi << 4) | lo);
            idx += 3;
            continue;
        }
        if bytes[idx] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[idx]);
        }
        idx += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn tokens_equal(candidate: &str, expected: &str) -> bool {
    let a = candidate.as_bytes();
    let b = expected.as_bytes();
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn text_response(status: StatusCode, body: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=UTF-8")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from(body.to_string()))))
}

fn html_response(status: StatusCode, body: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/html; charset=UTF-8")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from(body.to_string()))))
}
