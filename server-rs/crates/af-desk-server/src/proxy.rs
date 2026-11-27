use std::collections::HashSet;

use bytes::Bytes;
use http::header::{CONNECTION, HOST, HeaderName, HeaderValue};
use http::{Request, StatusCode, Uri};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper_util::rt::TokioIo;
use thiserror::Error;
use tokio::net::TcpStream;

use crate::routes_wave0::json_error;

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

#[derive(Debug, Clone)]
pub struct UpstreamTarget {
    pub host: String,
    pub port: u16,
    pub base_path: String,
    pub authority: String,
}

#[derive(Debug, Error)]
pub enum ProxyConfigError {
    #[error("invalid legacy upstream URL '{0}': expected http://<host>[:<port>][/<path>]")]
    InvalidUrl(String),
    #[error("unsupported legacy upstream scheme '{0}': only http is supported")]
    UnsupportedScheme(String),
}

impl UpstreamTarget {
    pub fn parse(raw: &str) -> Result<Self, ProxyConfigError> {
        let uri: Uri = raw
            .trim()
            .parse()
            .map_err(|_| ProxyConfigError::InvalidUrl(raw.to_string()))?;
        let scheme = uri
            .scheme_str()
            .ok_or_else(|| ProxyConfigError::InvalidUrl(raw.to_string()))?;
        if !scheme.eq_ignore_ascii_case("http") {
            return Err(ProxyConfigError::UnsupportedScheme(scheme.to_string()));
        }
        let authority = uri
            .authority()
            .ok_or_else(|| ProxyConfigError::InvalidUrl(raw.to_string()))?;
        let host = authority.host().to_string();
        if host.is_empty() {
            return Err(ProxyConfigError::InvalidUrl(raw.to_string()));
        }
        let port = authority.port_u16().unwrap_or(80);
        let base_path = uri.path().trim_end_matches('/').to_string();
        Ok(Self {
            host,
            port,
            base_path,
            authority: authority.as_str().to_string(),
        })
    }

    pub fn target_uri(&self, req_uri: &Uri) -> Result<Uri, http::uri::InvalidUri> {
        let pq = req_uri
            .path_and_query()
            .map_or("/", |value| value.as_str());
        let joined = if self.base_path.is_empty() {
            pq.to_string()
        } else {
            format!("{}{}", self.base_path, pq)
        };
        joined.parse()
    }
}

pub async fn forward_request(
    upstream: &UpstreamTarget,
    req: Request<Full<Bytes>>,
) -> Response<Full<Bytes>> {
    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let stream = match TcpStream::connect(&connect_addr).await {
        Ok(stream) => stream,
        Err(err) => {
            return json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to connect to legacy upstream: {err}"),
            );
        }
    };

    let io = TokioIo::new(stream);
    let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
        Ok(pair) => pair,
        Err(err) => {
            return json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Upstream HTTP handshake failed: {err}"),
            );
        }
    };
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let (parts, body) = req.into_parts();
    let target_uri = match upstream.target_uri(&parts.uri) {
        Ok(uri) => uri,
        Err(err) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "bad_request",
                &format!("Invalid target URI: {err}"),
            );
        }
    };

    let dynamic_hop_headers = parse_connection_headers(&parts.headers);
    let mut outbound = Request::builder().method(parts.method).uri(target_uri);
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host"
            || HOP_BY_HOP_HEADERS.contains(&lower.as_str())
            || dynamic_hop_headers.contains(&lower)
        {
            continue;
        }
        outbound = outbound.header(name, value);
    }
    outbound = outbound.header(HOST, &upstream.authority);

    let outbound_req = match outbound.body(body) {
        Ok(req) => req,
        Err(err) => {
            return json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to build upstream request: {err}"),
            );
        }
    };

    let upstream_res = match sender.send_request(outbound_req).await {
        Ok(res) => res,
        Err(err) => {
            return json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Upstream request failed: {err}"),
            );
        }
    };

    let (res_parts, res_body) = upstream_res.into_parts();
    let collected = match res_body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(err) => {
            return json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to read upstream response body: {err}"),
            );
        }
    };

    let res_hop_headers = parse_connection_headers(&res_parts.headers);
    let mut response = Response::builder().status(res_parts.status);
    for (name, value) in &res_parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if HOP_BY_HOP_HEADERS.contains(&lower.as_str())
            || res_hop_headers.contains(&lower)
            || lower == "content-length"
        {
            continue;
        }
        response = response.header(name, value);
    }

    response
        .body(Full::new(collected))
        .unwrap_or_else(|_| {
            json_error(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                "Failed to construct proxy response",
            )
        })
}

pub fn not_found_response() -> Response<Full<Bytes>> {
    json_error(StatusCode::NOT_FOUND, "not_found", "Not found")
}

fn parse_connection_headers(headers: &http::HeaderMap) -> HashSet<String> {
    let mut result = HashSet::new();
    for val in headers.get_all(CONNECTION) {
        if let Ok(raw) = val.to_str() {
            for token in raw.split(',') {
                let trimmed = token.trim().to_ascii_lowercase();
                if !trimmed.is_empty() {
                    result.insert(trimmed);
                }
            }
        }
    }
    result
}

pub fn is_valid_header(name: &HeaderName, value: &HeaderValue) -> bool {
    !name.as_str().is_empty() && value.to_str().is_ok()
}
