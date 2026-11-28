use std::collections::HashSet;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN, CONNECTION, COOKIE, HOST, ORIGIN, SET_COOKIE, UPGRADE,
};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Uri};
use http_body_util::Full;
use hyper::Response;
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper_util::rt::TokioIo;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::auth::{is_valid_csp_host, strip_query_param, with_csp_header};
use crate::routes_wave0::json_error_opts;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const RESPONSE_HEADER_TIMEOUT: Duration = Duration::from_secs(300);
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_UPSTREAM_HEADER_BYTES: usize = 64 * 1024;

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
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

pub enum ProxyBody {
    Sized(Full<Bytes>),
    Chunked { data: Option<Bytes>, finished: bool },
}

impl ProxyBody {
    pub fn chunked(bytes: Bytes) -> Self {
        Self::Chunked {
            data: (!bytes.is_empty()).then_some(bytes),
            finished: false,
        }
    }
}

impl Body for ProxyBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        match &mut *self {
            Self::Sized(inner) => Pin::new(inner).poll_frame(cx),
            Self::Chunked { data, finished } => {
                if *finished {
                    return Poll::Ready(None);
                }
                match data.take() {
                    Some(bytes) if !bytes.is_empty() => Poll::Ready(Some(Ok(Frame::data(bytes)))),
                    _ => {
                        *finished = true;
                        Poll::Ready(None)
                    }
                }
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        match self {
            Self::Sized(inner) => inner.is_end_stream(),
            Self::Chunked { finished, .. } => *finished,
        }
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            Self::Sized(inner) => inner.size_hint(),
            Self::Chunked { .. } => SizeHint::default(),
        }
    }
}

pub type PinnedUpstreamConn =
    Pin<Box<hyper::client::conn::http1::Connection<TokioIo<TcpStream>, ProxyBody>>>;

pub enum ProxyOutcome {
    Streamed {
        response: Response<Incoming>,
        upstream_conn: Option<PinnedUpstreamConn>,
    },
    Buffered(Response<Full<Bytes>>),
    ClientDisconnected,
}

pub struct ProxyForwardOpts<'a> {
    pub rust_port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub strip_token: bool,
    pub dedup_set_cookie: bool,
    pub use_chunked: bool,
}

pub struct WsUpgradeOpts<'a> {
    pub rust_port: u16,
    pub csp_host: Option<&'a str>,
    pub strip_token: bool,
    pub rust_set_cookie: Option<&'a str>,
}

impl UpstreamTarget {
    pub fn parse(raw: &str) -> Result<Self, ProxyConfigError> {
        let trimmed = raw.trim();
        let redacted = || crate::shadow_log::redact_url_value(trimmed);
        let uri: Uri = trimmed
            .parse()
            .map_err(|_| ProxyConfigError::InvalidUrl(redacted()))?;
        let scheme = uri
            .scheme_str()
            .ok_or_else(|| ProxyConfigError::InvalidUrl(redacted()))?;
        if !scheme.eq_ignore_ascii_case("http") {
            return Err(ProxyConfigError::UnsupportedScheme(scheme.to_string()));
        }
        let authority = uri
            .authority()
            .ok_or_else(|| ProxyConfigError::InvalidUrl(redacted()))?;
        if authority.as_str().contains('@') {
            return Err(ProxyConfigError::InvalidUrl(redacted()));
        }
        let host = authority.host().to_string();
        if host.is_empty() {
            return Err(ProxyConfigError::InvalidUrl(redacted()));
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

    pub fn target_uri(
        &self,
        req_uri: &Uri,
        strip_token: bool,
    ) -> Result<Uri, http::uri::InvalidUri> {
        let raw_pq = if strip_token {
            strip_query_param(req_uri.path(), req_uri.query(), "token")
        } else {
            req_uri
                .path_and_query()
                .map_or("/", |value| value.as_str())
                .to_string()
        };
        let pq = if raw_pq.starts_with('/') {
            raw_pq
        } else {
            format!("/{raw_pq}")
        };
        let joined = if self.base_path.is_empty() {
            pq
        } else {
            format!("{}{}", self.base_path, pq)
        };
        joined.parse()
    }
}

fn has_upgrade_connection(headers: &HeaderMap) -> bool {
    headers.get_all(CONNECTION).iter().any(|val| {
        val.as_bytes()
            .split(|&b| b == b',')
            .any(|tok| crate::auth::trim_http_header_bytes(tok).eq_ignore_ascii_case(b"upgrade"))
    })
}

pub fn is_http_upgrade(headers: &HeaderMap) -> bool {
    has_upgrade_connection(headers)
        && crate::auth::has_upgrade_header_values(
            headers.get_all(UPGRADE).iter().map(HeaderValue::as_bytes),
        )
}

pub fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    if !has_upgrade_connection(headers) {
        return false;
    }
    let mut joined = String::new();
    let mut any = false;
    for val in headers.get_all(UPGRADE) {
        if any {
            joined.push_str(", ");
        }
        any = true;
        for &b in crate::auth::trim_http_header_bytes(val.as_bytes()) {
            joined.push(b as char);
        }
    }
    any && joined.eq_ignore_ascii_case("websocket")
}

pub async fn forward_request(
    upstream: &UpstreamTarget,
    req: Request<Bytes>,
    opts: ProxyForwardOpts<'_>,
) -> ProxyOutcome {
    forward_request_with_cancel(upstream, req, opts, std::future::pending::<()>()).await
}

pub async fn forward_request_with_cancel<F: Future<Output = ()>>(
    upstream: &UpstreamTarget,
    req: Request<Bytes>,
    opts: ProxyForwardOpts<'_>,
    cancel: F,
) -> ProxyOutcome {
    let mut cancel = std::pin::pin!(cancel);
    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let stream = tokio::select! {
        biased;
        () = &mut cancel => return ProxyOutcome::ClientDisconnected,
        res = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&connect_addr)) => match res {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                return ProxyOutcome::Buffered(json_error_opts(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Failed to connect to legacy upstream: {err}"),
                    opts.csp_host,
                    opts.skip_csp,
                ));
            }
            Err(_) => {
                return ProxyOutcome::Buffered(json_error_opts(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Timed out connecting to legacy upstream",
                    opts.csp_host,
                    opts.skip_csp,
                ));
            }
        }
    };

    let io = TokioIo::new(stream);
    let (mut sender, conn) = tokio::select! {
        biased;
        () = &mut cancel => return ProxyOutcome::ClientDisconnected,
        res = hyper::client::conn::http1::handshake(io) => match res {
            Ok(pair) => pair,
            Err(err) => {
                return ProxyOutcome::Buffered(json_error_opts(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Upstream HTTP handshake failed: {err}"),
                    opts.csp_host,
                    opts.skip_csp,
                ));
            }
        }
    };
    let mut pinned_conn = Box::pin(conn);

    let (parts, body) = req.into_parts();
    let allow_chunked =
        opts.use_chunked && !matches!(parts.method, Method::GET | Method::HEAD | Method::CONNECT);
    let target_uri = match upstream.target_uri(&parts.uri, opts.strip_token) {
        Ok(uri) => uri,
        Err(err) => {
            return ProxyOutcome::Buffered(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                &format!("Invalid target URI: {err}"),
                opts.csp_host,
                opts.skip_csp,
            ));
        }
    };

    let dynamic_hop_headers = parse_connection_headers(&parts.headers);
    let mut outbound = Request::builder().method(parts.method).uri(target_uri);
    let mut has_host = false;
    let mut outbound_host: Option<String> = None;
    let mut omit_port_80 = false;
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host" {
            has_host = true;
            if let Ok(host_str) = value.to_str() {
                let rewritten = rewrite_host_for_upstream(host_str, opts.rust_port, upstream.port);
                outbound_host = Some(rewritten.clone());
                outbound = outbound.header(HOST, rewritten);
            } else {
                outbound = outbound.header(name, value);
            }
            continue;
        }
        if lower == "content-length"
            || (lower != "upgrade"
                && (HOP_BY_HOP_HEADERS.contains(&lower.as_str())
                    || dynamic_hop_headers.contains(&lower)))
        {
            continue;
        }
        if lower == "origin"
            && let Ok(origin_str) = value.to_str()
        {
            if opts.rust_port == 80 && is_bare_http_loopback_origin(origin_str) {
                omit_port_80 = true;
            }
            let rewritten = rewrite_origin_for_upstream(origin_str, opts.rust_port, upstream.port);
            outbound = outbound.header(ORIGIN, rewritten);
            continue;
        }
        if lower == "cookie" {
            let translated =
                translate_cookie_header_bytes(value.as_bytes(), opts.rust_port, upstream.port);
            if !translated.is_empty()
                && let Ok(hdr_val) = HeaderValue::from_bytes(&translated)
            {
                outbound = outbound.header(COOKIE, hdr_val);
            }
            continue;
        }
        outbound = outbound.header(name, value);
    }
    if !has_host {
        outbound = outbound.header(HOST, &upstream.authority);
    }

    let proxy_body = if allow_chunked {
        ProxyBody::chunked(body)
    } else {
        ProxyBody::Sized(Full::new(body))
    };

    let outbound_req = match outbound.body(proxy_body) {
        Ok(req) => req,
        Err(err) => {
            return ProxyOutcome::Buffered(json_error_opts(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to build upstream request: {err}"),
                opts.csp_host,
                opts.skip_csp,
            ));
        }
    };

    let mut conn_done = false;
    let send_res = tokio::select! {
        biased;
        () = &mut cancel => return ProxyOutcome::ClientDisconnected,
        res = tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, async {
            let mut send_fut = std::pin::pin!(sender.send_request(outbound_req));
            loop {
                tokio::select! {
                    res = &mut send_fut => break res,
                    conn_res = &mut pinned_conn, if !conn_done => {
                        conn_done = true;
                        if let Err(err) = conn_res {
                            break Err(err);
                        }
                    }
                }
            }
        }) => res,
    };

    let upstream_res = match send_res {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => {
            return ProxyOutcome::Buffered(json_error_opts(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Upstream request failed: {err}"),
                opts.csp_host,
                opts.skip_csp,
            ));
        }
        Err(_) => {
            return ProxyOutcome::Buffered(json_error_opts(
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                "Upstream response timed out",
                opts.csp_host,
                opts.skip_csp,
            ));
        }
    };

    let (mut res_parts, res_body) = upstream_res.into_parts();
    let omit_csp = res_parts.status == StatusCode::SWITCHING_PROTOCOLS;
    let extra_authority = outbound_host
        .as_deref()
        .filter(|h| *h != upstream.authority);
    translate_response_headers(
        &mut res_parts.headers,
        ResponseHeaderOpts {
            from_port: upstream.port,
            to_port: opts.rust_port,
            upstream_authority: &upstream.authority,
            extra_authority,
            csp_host: opts.csp_host,
            dedup_set_cookie: opts.dedup_set_cookie,
            omit_csp,
            omit_port_80,
        },
    );
    let rebuilt = Response::from_parts(res_parts, res_body);
    let response = if omit_csp || opts.skip_csp {
        rebuilt
    } else {
        with_csp_header(rebuilt, opts.csp_host)
    };
    ProxyOutcome::Streamed {
        response,
        upstream_conn: if conn_done { None } else { Some(pinned_conn) },
    }
}

pub async fn forward_websocket_upgrade<S: AsyncRead + AsyncWrite + Unpin + Send>(
    upstream: &UpstreamTarget,
    parts: &http::request::Parts,
    mut client_stream: S,
    body_bytes: &[u8],
    client_leftover: &[u8],
    opts: WsUpgradeOpts<'_>,
) {
    let Some(ws_host) = parts
        .headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
    else {
        write_ws_error(
            &mut client_stream,
            StatusCode::BAD_REQUEST,
            "bad_request",
            "Missing or invalid Host header",
            &opts,
            parts.version,
        )
        .await;
        return;
    };

    let target_uri = match upstream.target_uri(&parts.uri, opts.strip_token) {
        Ok(uri) => uri,
        Err(err) => {
            write_ws_error(
                &mut client_stream,
                StatusCode::BAD_REQUEST,
                "bad_request",
                &format!("Invalid target URI: {err}"),
                &opts,
                parts.version,
            )
            .await;
            return;
        }
    };

    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let mut upstream_stream =
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&connect_addr)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                write_ws_error(
                    &mut client_stream,
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Failed to connect to legacy upstream for WebSocket: {err}"),
                    &opts,
                    parts.version,
                )
                .await;
                return;
            }
            Err(_) => {
                write_ws_error(
                    &mut client_stream,
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Timed out connecting to legacy upstream for WebSocket",
                    &opts,
                    parts.version,
                )
                .await;
                return;
            }
        };

    let rewritten_ws_host = rewrite_host_for_upstream(ws_host, opts.rust_port, upstream.port);
    let mut outbound_buf = format!(
        "{} {} HTTP/1.1\r\nhost: {}\r\n",
        parts.method.as_str(),
        target_uri,
        rewritten_ws_host
    )
    .into_bytes();
    let mut omit_port_80 = false;
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host" || lower == "content-length" || lower == "transfer-encoding" {
            continue;
        }
        if lower == "cookie" {
            let translated =
                translate_cookie_header_bytes(value.as_bytes(), opts.rust_port, upstream.port);
            if !translated.is_empty() {
                outbound_buf.extend_from_slice(name.as_str().as_bytes());
                outbound_buf.extend_from_slice(b": ");
                outbound_buf.extend_from_slice(&translated);
                outbound_buf.extend_from_slice(b"\r\n");
            }
            continue;
        }
        let mapped = if lower == "origin"
            && let Ok(val_str) = value.to_str()
        {
            if opts.rust_port == 80 && is_bare_http_loopback_origin(val_str) {
                omit_port_80 = true;
            }
            rewrite_origin_for_upstream(val_str, opts.rust_port, upstream.port).into_bytes()
        } else {
            value.as_bytes().to_vec()
        };
        outbound_buf.extend_from_slice(name.as_str().as_bytes());
        outbound_buf.extend_from_slice(b": ");
        outbound_buf.extend_from_slice(&mapped);
        outbound_buf.extend_from_slice(b"\r\n");
    }
    if !body_bytes.is_empty() {
        outbound_buf
            .extend_from_slice(format!("content-length: {}\r\n", body_bytes.len()).as_bytes());
    }
    outbound_buf.extend_from_slice(b"\r\n");
    if !body_bytes.is_empty() {
        outbound_buf.extend_from_slice(body_bytes);
    }
    if !client_leftover.is_empty() {
        outbound_buf.extend_from_slice(client_leftover);
    }

    if upstream_stream.write_all(&outbound_buf).await.is_err()
        || upstream_stream.flush().await.is_err()
    {
        return;
    }

    let mut up_buf = Vec::with_capacity(4096);
    let read_deadline = tokio::time::Instant::now() + WS_HANDSHAKE_TIMEOUT;
    let (head_len, code, reason, pairs) = loop {
        let read_res = tokio::time::timeout_at(read_deadline, async {
            loop {
                let mut headers = vec![httparse::EMPTY_HEADER; 2000];
                let mut resp = httparse::Response::new(&mut headers);
                match resp.parse(&up_buf) {
                    Ok(httparse::Status::Complete(head_len)) => {
                        let code = resp.code.unwrap_or(502);
                        let reason = resp.reason.unwrap_or("").to_string();
                        let pairs: Vec<(String, Vec<u8>)> = resp
                            .headers
                            .iter()
                            .map(|h| (h.name.to_string(), h.value.to_vec()))
                            .collect();
                        return Ok((head_len, code, reason, pairs));
                    }
                    Ok(httparse::Status::Partial) => {
                        if up_buf.len() >= MAX_UPSTREAM_HEADER_BYTES {
                            return Err("Upstream response headers exceed maximum size");
                        }
                        let mut chunk = [0u8; 4096];
                        match upstream_stream.read(&mut chunk).await {
                            Ok(0) => return Err("Upstream closed before completing handshake"),
                            Ok(n) => up_buf.extend_from_slice(&chunk[..n]),
                            Err(_) => return Err("Upstream socket read failed"),
                        }
                    }
                    Err(_) => return Err("Malformed upstream HTTP response"),
                }
            }
        })
        .await;

        let (head_len, code, reason, pairs) = match read_res {
            Ok(Ok(parsed)) => parsed,
            Ok(Err(msg)) => {
                let mut err_resp = json_error_opts(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    msg,
                    opts.csp_host,
                    true,
                );
                attach_rust_set_cookie(&mut err_resp, opts.rust_set_cookie);
                let _ = crate::http1::write_buffered_response(
                    &mut client_stream,
                    err_resp,
                    false,
                    false,
                    parts.version,
                )
                .await;
                return;
            }
            Err(_) => {
                let mut err_resp = json_error_opts(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Upstream WebSocket handshake timed out",
                    opts.csp_host,
                    true,
                );
                attach_rust_set_cookie(&mut err_resp, opts.rust_set_cookie);
                let _ = crate::http1::write_buffered_response(
                    &mut client_stream,
                    err_resp,
                    false,
                    false,
                    parts.version,
                )
                .await;
                return;
            }
        };

        if (100..=199).contains(&code) && code != 101 {
            up_buf.drain(..head_len);
            let head_bytes = format_ws_response_head(
                code,
                &reason,
                &pairs,
                WsHeadOpts {
                    rust_port: opts.rust_port,
                    upstream_port: upstream.port,
                    rust_set_cookie: None,
                    csp_host: opts.csp_host,
                    upstream_authority: &upstream.authority,
                    outbound_host: &rewritten_ws_host,
                    omit_port_80,
                },
            );
            if client_stream.write_all(&head_bytes).await.is_err()
                || client_stream.flush().await.is_err()
            {
                return;
            }
            continue;
        }

        break (head_len, code, reason, pairs);
    };

    let mut initial_out = format_ws_response_head(
        code,
        &reason,
        &pairs,
        WsHeadOpts {
            rust_port: opts.rust_port,
            upstream_port: upstream.port,
            rust_set_cookie: opts.rust_set_cookie,
            csp_host: opts.csp_host,
            upstream_authority: &upstream.authority,
            outbound_host: &rewritten_ws_host,
            omit_port_80,
        },
    );
    initial_out.extend_from_slice(&up_buf[head_len..]);

    if client_stream.write_all(&initial_out).await.is_err() {
        return;
    }
    if client_stream.flush().await.is_err() {
        return;
    }

    if code == 101 {
        let _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream_stream).await;
    } else {
        let _ = tokio::io::copy(&mut upstream_stream, &mut client_stream).await;
    }
}

fn attach_rust_set_cookie(resp: &mut Response<Full<Bytes>>, rust_set_cookie: Option<&str>) {
    if let Some(cookie) = rust_set_cookie
        && let Ok(val) = HeaderValue::from_str(cookie)
    {
        resp.headers_mut().append(SET_COOKIE, val);
    }
}

async fn write_ws_error<S: AsyncWrite + Unpin>(
    client_stream: &mut S,
    status: StatusCode,
    code: &str,
    message: &str,
    opts: &WsUpgradeOpts<'_>,
    version: http::Version,
) {
    let mut err_resp = json_error_opts(status, code, message, opts.csp_host, true);
    attach_rust_set_cookie(&mut err_resp, opts.rust_set_cookie);
    let _ =
        crate::http1::write_buffered_response(client_stream, err_resp, false, false, version).await;
}

struct WsHeadOpts<'a> {
    rust_port: u16,
    upstream_port: u16,
    rust_set_cookie: Option<&'a str>,
    csp_host: Option<&'a str>,
    upstream_authority: &'a str,
    outbound_host: &'a str,
    omit_port_80: bool,
}

fn collect_csp_authorities<'a>(
    upstream_authority: &'a str,
    extra: Option<&'a str>,
) -> Vec<&'a str> {
    let mut authorities = Vec::with_capacity(2);
    authorities.push(upstream_authority);
    if let Some(extra_auth) = extra
        && extra_auth != upstream_authority
    {
        authorities.push(extra_auth);
    }
    authorities
}

fn format_ws_response_head(
    code: u16,
    reason: &str,
    pairs: &[(String, Vec<u8>)],
    opts: WsHeadOpts<'_>,
) -> Vec<u8> {
    let dedup_cookie = opts.rust_set_cookie.is_some();
    let authorities = collect_csp_authorities(opts.upstream_authority, Some(opts.outbound_host));
    let mut out = format!("HTTP/1.1 {code} {reason}\r\n").into_bytes();
    for (name, val) in pairs {
        if name.eq_ignore_ascii_case("content-security-policy") {
            if code == 101 {
                continue;
            }
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            if let Ok(existing) = std::str::from_utf8(val) {
                let rewritten = rewrite_csp_hosts(existing, &authorities, opts.csp_host);
                out.extend_from_slice(rewritten.as_bytes());
            } else {
                out.extend_from_slice(val);
            }
            out.extend_from_slice(b"\r\n");
            continue;
        }
        if name.eq_ignore_ascii_case("access-control-allow-origin") {
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            if let Ok(existing) = std::str::from_utf8(val) {
                let rewritten = rewrite_acao_for_client(
                    existing,
                    opts.upstream_port,
                    opts.rust_port,
                    opts.omit_port_80,
                );
                out.extend_from_slice(rewritten.as_bytes());
            } else {
                out.extend_from_slice(val);
            }
            out.extend_from_slice(b"\r\n");
            continue;
        }
        if name.eq_ignore_ascii_case("set-cookie") {
            if dedup_cookie && is_exact_auth_set_cookie(val, opts.rust_port, opts.upstream_port) {
                continue;
            }
            let translated = translate_set_cookie_bytes(val, opts.upstream_port, opts.rust_port);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(&translated);
            out.extend_from_slice(b"\r\n");
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(val);
        out.extend_from_slice(b"\r\n");
    }
    if let Some(cookie) = opts.rust_set_cookie {
        out.extend_from_slice(format!("set-cookie: {cookie}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out
}

pub fn not_found_response(csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::NOT_FOUND,
        "not_found",
        "Not found",
        csp_host,
        skip_csp,
    )
}

fn is_loopback_host_name(name: &str) -> bool {
    name == "127.0.0.1"
        || name == "[::1]"
        || name == "10.0.2.2"
        || name.eq_ignore_ascii_case("localhost")
}

pub fn rewrite_host_for_upstream(host: &str, from_port: u16, to_port: u16) -> String {
    let from_suffix = format!(":{from_port}");
    if let Some(name) = host.strip_suffix(&from_suffix)
        && is_loopback_host_name(name)
    {
        return format!("{name}:{to_port}");
    }
    if from_port == 80 && is_loopback_host_name(host) {
        return if to_port == 80 {
            host.to_string()
        } else {
            format!("{host}:{to_port}")
        };
    }
    host.to_string()
}

fn is_bare_http_loopback_origin(origin: &str) -> bool {
    origin
        .strip_prefix("http://")
        .is_some_and(is_loopback_host_name)
}

pub fn rewrite_acao_for_client(
    acao: &str,
    upstream_port: u16,
    rust_port: u16,
    omit_port_80: bool,
) -> String {
    if omit_port_80
        && rust_port == 80
        && let Some(rest) = acao.strip_prefix("http://")
    {
        for suffix_port in [upstream_port, 80] {
            let suffix = format!(":{suffix_port}");
            if let Some(host) = rest.strip_suffix(&suffix)
                && is_loopback_host_name(host)
            {
                return format!("http://{host}");
            }
        }
    }
    rewrite_origin_for_upstream(acao, upstream_port, rust_port)
}

pub fn rewrite_origin_for_upstream(origin: &str, from_port: u16, to_port: u16) -> String {
    let from_suffix = format!(":{from_port}");
    if let Some(rest) = origin.strip_prefix("http://") {
        if let Some(host) = rest.strip_suffix(&from_suffix)
            && is_loopback_host_name(host)
        {
            return format!("http://{host}:{to_port}");
        }
        if from_port == 80 && is_loopback_host_name(rest) {
            return if to_port == 80 {
                origin.to_string()
            } else {
                format!("http://{rest}:{to_port}")
            };
        }
    }
    origin.to_string()
}

const PORT_SCOPED_COOKIE_PREFIXES: &[&str] = &["codeden_token_", "codeden_session_"];

pub fn translate_cookie_header_bytes(raw: &[u8], from_port: u16, to_port: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut first = true;
    for part in raw.split(|&b| b == b';') {
        let trimmed = crate::auth::trim_ascii_cookie_bytes(part);
        if trimmed.is_empty() {
            continue;
        }
        let mut translated: Option<Vec<u8>> = None;
        if let Some(eq_idx) = trimmed.iter().position(|&b| b == b'=') {
            let key = crate::auth::trim_ascii_cookie_bytes(&trimmed[..eq_idx]);
            let val = crate::auth::trim_ascii_cookie_bytes(&trimmed[eq_idx + 1..]);
            let mut drop_entry = false;
            for prefix in PORT_SCOPED_COOKIE_PREFIXES {
                if from_port != to_port && key == format!("{prefix}{to_port}").as_bytes() {
                    drop_entry = true;
                    break;
                }
                if key == format!("{prefix}{from_port}").as_bytes() {
                    let mut entry = format!("{prefix}{to_port}=").into_bytes();
                    entry.extend_from_slice(val);
                    translated = Some(entry);
                    break;
                }
            }
            if drop_entry {
                continue;
            }
        }
        if !first {
            out.extend_from_slice(b"; ");
        }
        first = false;
        match translated {
            Some(entry) => out.extend_from_slice(&entry),
            None => out.extend_from_slice(trimmed),
        }
    }
    out
}

fn is_exact_auth_set_cookie(raw: &[u8], rust_port: u16, upstream_port: u16) -> bool {
    let rust_prefix = format!("codeden_token_{rust_port}=");
    let upstream_prefix = format!("codeden_token_{upstream_port}=");
    raw.starts_with(rust_prefix.as_bytes()) || raw.starts_with(upstream_prefix.as_bytes())
}

pub fn translate_set_cookie_bytes(raw: &[u8], from_port: u16, to_port: u16) -> Vec<u8> {
    for prefix in PORT_SCOPED_COOKIE_PREFIXES {
        let from_prefix = format!("{prefix}{from_port}=");
        if let Some(rest) = raw.strip_prefix(from_prefix.as_bytes()) {
            let mut out = format!("{prefix}{to_port}=").into_bytes();
            out.extend_from_slice(rest);
            return out;
        }
    }
    raw.to_vec()
}

fn is_csp_left_boundary(byte: u8) -> bool {
    matches!(
        byte,
        b' ' | b'\t' | b';' | b',' | b'\'' | b'"' | b'\r' | b'\n'
    )
}

fn is_csp_right_boundary(byte: u8) -> bool {
    byte == b'/' || is_csp_left_boundary(byte)
}

fn replace_authority_bounded(input: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel) = input[cursor..].find(from) {
        let start = cursor + rel;
        let end = start + from.len();
        let left_ok = start == 0 || is_csp_left_boundary(bytes[start - 1]);
        let right_ok = bytes.get(end).is_none_or(|b| is_csp_right_boundary(*b));
        out.push_str(&input[cursor..start]);
        if left_ok && right_ok {
            out.push_str(to);
        } else {
            out.push_str(from);
        }
        cursor = end;
    }
    out.push_str(&input[cursor..]);
    out
}

pub fn rewrite_csp_host(
    raw_csp: &str,
    upstream_authority: &str,
    rust_host: Option<&str>,
) -> String {
    rewrite_csp_hosts(raw_csp, &[upstream_authority], rust_host)
}

pub fn rewrite_csp_hosts(
    raw_csp: &str,
    upstream_authorities: &[&str],
    rust_host: Option<&str>,
) -> String {
    let Some(target) = rust_host.filter(|h| is_valid_csp_host(h)) else {
        return raw_csp.to_string();
    };
    let mut updated = raw_csp.to_string();
    for authority in upstream_authorities {
        for scheme in ["ws://", "wss://"] {
            let from = format!("{scheme}{authority}");
            let to = format!("{scheme}{target}");
            updated = replace_authority_bounded(&updated, &from, &to);
        }
    }
    updated
}

struct ResponseHeaderOpts<'a> {
    from_port: u16,
    to_port: u16,
    upstream_authority: &'a str,
    extra_authority: Option<&'a str>,
    csp_host: Option<&'a str>,
    dedup_set_cookie: bool,
    omit_csp: bool,
    omit_port_80: bool,
}

fn translate_response_headers(headers: &mut HeaderMap, opts: ResponseHeaderOpts<'_>) {
    let mut updated_cookies = Vec::new();
    for value in headers.get_all(SET_COOKIE) {
        let bytes = value.as_bytes();
        if opts.dedup_set_cookie && is_exact_auth_set_cookie(bytes, opts.to_port, opts.from_port) {
            continue;
        }
        updated_cookies.push(translate_set_cookie_bytes(
            bytes,
            opts.from_port,
            opts.to_port,
        ));
    }
    headers.remove(SET_COOKIE);
    for cookie_bytes in updated_cookies {
        if let Ok(val) = HeaderValue::from_bytes(&cookie_bytes) {
            headers.append(SET_COOKIE, val);
        }
    }

    let mut rewritten_acaos: Vec<HeaderValue> = Vec::new();
    for val in headers.get_all(&ACCESS_CONTROL_ALLOW_ORIGIN) {
        if let Ok(existing) = val.to_str() {
            let rewritten =
                rewrite_acao_for_client(existing, opts.from_port, opts.to_port, opts.omit_port_80);
            if let Ok(new_val) = HeaderValue::from_str(&rewritten) {
                rewritten_acaos.push(new_val);
            } else {
                rewritten_acaos.push(val.clone());
            }
        } else {
            rewritten_acaos.push(val.clone());
        }
    }
    if !rewritten_acaos.is_empty() {
        headers.remove(&ACCESS_CONTROL_ALLOW_ORIGIN);
        for val in rewritten_acaos {
            headers.append(&ACCESS_CONTROL_ALLOW_ORIGIN, val);
        }
    }

    let csp_name = HeaderName::from_static("content-security-policy");
    if opts.omit_csp {
        headers.remove(&csp_name);
        return;
    }

    let authorities = collect_csp_authorities(opts.upstream_authority, opts.extra_authority);

    let mut rewritten_csps: Vec<HeaderValue> = Vec::new();
    for val in headers.get_all(&csp_name) {
        if let Ok(existing) = val.to_str() {
            let rewritten = rewrite_csp_hosts(existing, &authorities, opts.csp_host);
            if let Ok(new_val) = HeaderValue::from_str(&rewritten) {
                rewritten_csps.push(new_val);
            } else {
                rewritten_csps.push(val.clone());
            }
        } else {
            rewritten_csps.push(val.clone());
        }
    }
    if !rewritten_csps.is_empty() {
        headers.remove(&csp_name);
        for val in rewritten_csps {
            headers.append(&csp_name, val);
        }
    }
}

pub fn parse_connection_headers(headers: &HeaderMap) -> HashSet<String> {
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
