use std::collections::HashSet;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN, CONNECTION, COOKIE, HOST, ORIGIN, SET_COOKIE, TRANSFER_ENCODING,
    UPGRADE,
};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::Full;
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper_util::rt::TokioIo;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::watch;

use crate::auth::{is_valid_csp_host, strip_query_param, with_csp_header};
use crate::http1::{
    BoxBody, BoxBodyError, MAX_HEADERS, PreResponse1xx, boxed_response, empty_body,
    empty_status_response,
};
use crate::routes_wave0::json_error_opts;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const RESPONSE_HEADER_TIMEOUT: Duration = Duration::from_secs(300);
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_UPSTREAM_HEADER_BYTES: usize = 64 * 1024;
const MAX_PRE_RESPONSE_1XX_COUNT: usize = 16;
const MAX_PRE_RESPONSE_1XX_BYTES: usize = 64 * 1024;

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

struct UpstreamStreamBody<F> {
    body: Incoming,
    conn: Option<F>,
    peer_closed: Option<std::sync::Mutex<Pin<Box<dyn Future<Output = ()> + Send>>>>,
}

impl<F> Body for UpstreamStreamBody<F>
where
    F: Future<Output = hyper::Result<()>> + Unpin,
{
    type Data = Bytes;
    type Error = BoxBodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        if let Some(closed_mutex) = self.peer_closed.as_mut()
            && let Ok(closed_fut) = closed_mutex.get_mut()
            && closed_fut.as_mut().poll(cx).is_ready()
        {
            self.peer_closed = None;
            self.conn = None;
            return Poll::Ready(Some(Err(Box::new(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "client disconnected",
            )))));
        }
        if let Some(conn) = self.conn.as_mut() {
            match Pin::new(conn).poll(cx) {
                Poll::Ready(Ok(())) => {
                    self.conn = None;
                }
                Poll::Ready(Err(err)) => {
                    self.conn = None;
                    if let Poll::Ready(Some(Ok(frame))) = Pin::new(&mut self.body).poll_frame(cx) {
                        return Poll::Ready(Some(Ok(frame)));
                    }
                    return Poll::Ready(Some(Err(Box::new(err))));
                }
                Poll::Pending => {}
            }
        }
        match Pin::new(&mut self.body).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => Poll::Ready(Some(Ok(frame))),
            Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(Box::new(err)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => {
                if self.conn.is_none() {
                    Poll::Ready(None)
                } else {
                    Poll::Pending
                }
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

pub struct ProxyForwardOpts<'a> {
    pub rust_port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub strip_token: bool,
    pub dedup_set_cookie: bool,
    pub peer_closed: Option<watch::Receiver<bool>>,
}

pub struct WsUpgradeOpts<'a> {
    pub rust_port: u16,
    pub csp_host: Option<&'a str>,
    pub strip_token: bool,
    pub rust_set_cookie: Option<&'a str>,
    pub pre_response_1xx: Option<PreResponse1xx>,
}

pub struct WsTunnel {
    client_upgrade: hyper::upgrade::OnUpgrade,
    upstream_upgrade: hyper::upgrade::OnUpgrade,
    upgradeable_conn: Pin<Box<dyn Future<Output = hyper::Result<()>> + Send>>,
    conn_done: bool,
}

impl WsTunnel {
    pub async fn run(mut self) {
        let up_fut = async {
            let mut up_pin = std::pin::pin!(self.upstream_upgrade);
            loop {
                tokio::select! {
                    res = &mut up_pin => break res,
                    c_res = &mut self.upgradeable_conn, if !self.conn_done => {
                        self.conn_done = true;
                        c_res?;
                    }
                }
            }
        };
        let Ok((client_upgraded, upstream_upgraded)) =
            tokio::try_join!(self.client_upgrade, up_fut)
        else {
            return;
        };
        let mut client_io = TokioIo::new(client_upgraded);
        let mut upstream_io = TokioIo::new(upstream_upgraded);
        let _ = tokio::io::copy_bidirectional(&mut client_io, &mut upstream_io).await;
    }
}

impl UpstreamTarget {
    pub fn parse(raw: &str) -> Result<Self, ProxyConfigError> {
        let trimmed = raw.trim();
        let redacted = || af_redact::redact_url_value(trimmed);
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

struct OutboundHeaderRewrite {
    headers: HeaderMap,
    outbound_host: Option<String>,
    omit_port_80: bool,
}

fn rewrite_outbound_headers(
    inbound: &HeaderMap,
    upstream: &UpstreamTarget,
    rust_port: u16,
    preserve_upgrade_connection: bool,
) -> OutboundHeaderRewrite {
    let dynamic_hop_headers = parse_connection_headers(inbound);
    let mut out = HeaderMap::new();
    let mut has_host = false;
    let mut outbound_host = None;
    let mut omit_port_80 = false;

    for (name, value) in inbound {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host" {
            if preserve_upgrade_connection && has_host {
                continue;
            }
            has_host = true;
            if let Ok(host_str) = value.to_str() {
                let rewritten = rewrite_host_for_upstream(host_str, rust_port, upstream.port);
                if outbound_host.is_none() {
                    outbound_host = Some(rewritten.clone());
                }
                if let Ok(hdr_val) = HeaderValue::from_str(&rewritten) {
                    out.append(HOST, hdr_val);
                } else {
                    out.append(HOST, value.clone());
                }
            } else {
                out.append(name.clone(), value.clone());
            }
            continue;
        }
        if lower == "content-length" || lower == "transfer-encoding" {
            continue;
        }
        if !preserve_upgrade_connection
            && lower != "upgrade"
            && (HOP_BY_HOP_HEADERS.contains(&lower.as_str())
                || dynamic_hop_headers.contains(&lower))
        {
            continue;
        }
        if lower == "origin"
            && let Ok(origin_str) = value.to_str()
        {
            if rust_port == 80 && is_bare_http_loopback_origin(origin_str) {
                omit_port_80 = true;
            }
            let rewritten = rewrite_origin_for_upstream(origin_str, rust_port, upstream.port);
            if let Ok(hdr_val) = HeaderValue::from_str(&rewritten) {
                out.append(ORIGIN, hdr_val);
            } else {
                out.append(ORIGIN, value.clone());
            }
            continue;
        }
        if lower == "cookie" {
            let translated =
                translate_cookie_header_bytes(value.as_bytes(), rust_port, upstream.port);
            if !translated.is_empty()
                && let Ok(hdr_val) = HeaderValue::from_bytes(&translated)
            {
                out.append(COOKIE, hdr_val);
            }
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    if !has_host && let Ok(hdr_val) = HeaderValue::from_str(&upstream.authority) {
        out.insert(HOST, hdr_val);
    }
    OutboundHeaderRewrite {
        headers: out,
        outbound_host,
        omit_port_80,
    }
}

fn strip_hop_by_hop_response_headers(headers: &mut HeaderMap, preserve_upgrade: bool) {
    let hop_headers = parse_connection_headers(headers);
    let mut cleaned = HeaderMap::new();
    for (name, value) in headers.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "transfer-encoding" {
            continue;
        }
        if preserve_upgrade && (lower == "connection" || lower == "upgrade") {
            cleaned.append(name.clone(), value.clone());
            continue;
        }
        if lower == "connection"
            || lower == "upgrade"
            || HOP_BY_HOP_HEADERS.contains(&lower.as_str())
            || hop_headers.contains(&lower)
        {
            continue;
        }
        cleaned.append(name.clone(), value.clone());
    }
    *headers = cleaned;
}

async fn wait_for_peer_closed(peer_closed: &mut Option<watch::Receiver<bool>>) {
    match peer_closed {
        Some(rx) => {
            let _ = rx.wait_for(|&closed| closed).await;
        }
        None => std::future::pending::<()>().await,
    }
}

fn title_case_header_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper_next = true;
    for b in name.bytes() {
        if b == b'-' {
            out.push('-');
            upper_next = true;
        } else if upper_next {
            out.push((b as char).to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push((b as char).to_ascii_lowercase());
        }
    }
    out
}

fn format_informational_response(
    status: StatusCode,
    headers: &HeaderMap,
    opts: &ResponseHeaderOpts<'_>,
) -> Bytes {
    let mut cleaned = headers.clone();
    strip_hop_by_hop_response_headers(&mut cleaned, false);
    translate_response_headers(
        &mut cleaned,
        ResponseHeaderOpts {
            from_port: opts.from_port,
            to_port: opts.to_port,
            upstream_authority: opts.upstream_authority,
            extra_authority: opts.extra_authority,
            csp_host: opts.csp_host,
            dedup_set_cookie: false,
            omit_csp: true,
            omit_port_80: opts.omit_port_80,
        },
    );
    let reason = status.canonical_reason().unwrap_or("");
    let mut raw = format!("HTTP/1.1 {} {reason}\r\n", status.as_u16()).into_bytes();
    for (name, value) in &cleaned {
        raw.extend_from_slice(title_case_header_name(name.as_str()).as_bytes());
        raw.extend_from_slice(b": ");
        raw.extend_from_slice(value.as_bytes());
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(b"\r\n");
    Bytes::from(raw)
}

pub enum ForwardOutcome {
    Response(Response<BoxBody>),
    ClientDisconnected,
}

pub async fn forward_request(
    upstream: &UpstreamTarget,
    req: Request<Bytes>,
    opts: ProxyForwardOpts<'_>,
) -> Response<BoxBody> {
    match forward_request_outcome(upstream, req, opts).await {
        ForwardOutcome::Response(resp) => resp,
        ForwardOutcome::ClientDisconnected => empty_status_response(StatusCode::BAD_GATEWAY),
    }
}

pub async fn forward_request_outcome(
    upstream: &UpstreamTarget,
    req: Request<Bytes>,
    opts: ProxyForwardOpts<'_>,
) -> ForwardOutcome {
    if opts.peer_closed.as_ref().is_some_and(|rx| *rx.borrow()) {
        return ForwardOutcome::ClientDisconnected;
    }
    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let stream =
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&connect_addr)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                return ForwardOutcome::Response(boxed_response(json_error_opts(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Failed to connect to legacy upstream: {err}"),
                    opts.csp_host,
                    opts.skip_csp,
                )));
            }
            Err(_) => {
                return ForwardOutcome::Response(boxed_response(json_error_opts(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Timed out connecting to legacy upstream",
                    opts.csp_host,
                    opts.skip_csp,
                )));
            }
        };

    let io = TokioIo::new(stream);
    let (mut sender, conn) = match hyper::client::conn::http1::Builder::new()
        .max_headers(MAX_HEADERS)
        .handshake(io)
        .await
    {
        Ok(pair) => pair,
        Err(err) => {
            return ForwardOutcome::Response(boxed_response(json_error_opts(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Upstream HTTP handshake failed: {err}"),
                opts.csp_host,
                opts.skip_csp,
            )));
        }
    };
    let mut pinned_conn = Box::pin(conn);

    let (parts, body) = req.into_parts();
    let allow_chunked = parts.headers.contains_key(TRANSFER_ENCODING)
        && !matches!(parts.method, Method::GET | Method::HEAD | Method::CONNECT);
    let target_uri = match upstream.target_uri(&parts.uri, opts.strip_token) {
        Ok(uri) => uri,
        Err(err) => {
            return ForwardOutcome::Response(boxed_response(json_error_opts(
                StatusCode::BAD_REQUEST,
                "bad_request",
                &format!("Invalid target URI: {err}"),
                opts.csp_host,
                opts.skip_csp,
            )));
        }
    };

    let rewritten = rewrite_outbound_headers(&parts.headers, upstream, opts.rust_port, false);
    let proxy_body = if allow_chunked {
        ProxyBody::chunked(body)
    } else {
        ProxyBody::Sized(Full::new(body))
    };

    let mut builder = Request::builder().method(parts.method).uri(target_uri);
    if let Some(hdrs) = builder.headers_mut() {
        *hdrs = rewritten.headers;
    }
    let outbound_req = match builder.body(proxy_body) {
        Ok(req) => req,
        Err(err) => {
            return ForwardOutcome::Response(boxed_response(json_error_opts(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Failed to build upstream request: {err}"),
                opts.csp_host,
                opts.skip_csp,
            )));
        }
    };

    let mut conn_done = false;
    let mut peer_closed_wait = opts.peer_closed.clone();
    let send_res = tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, async {
        let mut send_fut = std::pin::pin!(sender.send_request(outbound_req));
        loop {
            tokio::select! {
                res = &mut send_fut => break Some(res),
                conn_res = &mut pinned_conn, if !conn_done => {
                    conn_done = true;
                    if let Err(err) = conn_res {
                        break Some(Err(err));
                    }
                }
                _ = wait_for_peer_closed(&mut peer_closed_wait), if peer_closed_wait.is_some() => {
                    break None;
                }
            }
        }
    })
    .await;

    let upstream_res = match send_res {
        Ok(Some(Ok(res))) => res,
        Ok(None) => {
            return ForwardOutcome::ClientDisconnected;
        }
        Ok(Some(Err(err))) => {
            return ForwardOutcome::Response(boxed_response(json_error_opts(
                StatusCode::BAD_GATEWAY,
                "bad_gateway",
                &format!("Upstream request failed: {err}"),
                opts.csp_host,
                opts.skip_csp,
            )));
        }
        Err(_) => {
            return ForwardOutcome::Response(boxed_response(json_error_opts(
                StatusCode::GATEWAY_TIMEOUT,
                "gateway_timeout",
                "Upstream response timed out",
                opts.csp_host,
                opts.skip_csp,
            )));
        }
    };

    let (mut res_parts, res_body) = upstream_res.into_parts();
    let omit_csp = res_parts.status == StatusCode::SWITCHING_PROTOCOLS;
    strip_hop_by_hop_response_headers(&mut res_parts.headers, omit_csp);
    let extra_authority = rewritten
        .outbound_host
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
            omit_port_80: rewritten.omit_port_80,
        },
    );
    let peer_closed_fut = opts.peer_closed.map(|mut rx| {
        std::sync::Mutex::new(Box::pin(async move {
            let _ = rx.wait_for(|&closed| closed).await;
        }) as Pin<Box<dyn Future<Output = ()> + Send>>)
    });
    let stream_body = BoxBody::new(UpstreamStreamBody {
        body: res_body,
        conn: (!conn_done).then_some(pinned_conn),
        peer_closed: peer_closed_fut,
    });
    let rebuilt = Response::from_parts(res_parts, stream_body);
    ForwardOutcome::Response(if omit_csp || opts.skip_csp {
        crate::auth::enforce_cors_credentials_guard(rebuilt)
    } else {
        with_csp_header(rebuilt, opts.csp_host)
    })
}

pub async fn forward_websocket_upgrade(
    upstream: &UpstreamTarget,
    parts: &http::request::Parts,
    body_bytes: Bytes,
    on_upgrade: Option<hyper::upgrade::OnUpgrade>,
    opts: WsUpgradeOpts<'_>,
) -> (Response<BoxBody>, Option<WsTunnel>) {
    let Some(ws_host) = parts
        .headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n')))
        .filter(|s| !s.is_empty())
    else {
        return (
            ws_error_response(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "Missing or invalid Host header",
                &opts,
            ),
            None,
        );
    };

    let target_uri = match upstream.target_uri(&parts.uri, opts.strip_token) {
        Ok(uri) => uri,
        Err(err) => {
            return (
                ws_error_response(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    &format!("Invalid target URI: {err}"),
                    &opts,
                ),
                None,
            );
        }
    };

    let connect_addr = format!("{}:{}", upstream.host, upstream.port);
    let upstream_stream =
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&connect_addr)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                return (
                    ws_error_response(
                        StatusCode::BAD_GATEWAY,
                        "bad_gateway",
                        &format!("Failed to connect to legacy upstream for WebSocket: {err}"),
                        &opts,
                    ),
                    None,
                );
            }
            Err(_) => {
                return (
                    ws_error_response(
                        StatusCode::GATEWAY_TIMEOUT,
                        "gateway_timeout",
                        "Timed out connecting to legacy upstream for WebSocket",
                        &opts,
                    ),
                    None,
                );
            }
        };

    let io = TokioIo::new(upstream_stream);
    let (mut sender, conn) = match hyper::client::conn::http1::Builder::new()
        .max_buf_size(MAX_UPSTREAM_HEADER_BYTES)
        .max_headers(MAX_HEADERS)
        .handshake(io)
        .await
    {
        Ok(pair) => pair,
        Err(err) => {
            return (
                ws_error_response(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Upstream WebSocket HTTP handshake failed: {err}"),
                    &opts,
                ),
                None,
            );
        }
    };
    let mut upgradeable_conn = Box::pin(conn.with_upgrades());

    let rewritten = rewrite_outbound_headers(&parts.headers, upstream, opts.rust_port, true);
    let rewritten_ws_host = rewrite_host_for_upstream(ws_host, opts.rust_port, upstream.port);
    let mut builder = Request::builder()
        .method(parts.method.clone())
        .uri(target_uri);
    if let Some(hdrs) = builder.headers_mut() {
        *hdrs = rewritten.headers;
    }
    let mut outbound_req = match builder.body(ProxyBody::Sized(Full::new(body_bytes))) {
        Ok(req) => req,
        Err(err) => {
            return (
                ws_error_response(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Failed to build upstream WebSocket request: {err}"),
                    &opts,
                ),
                None,
            );
        }
    };

    if let Some(queue) = opts.pre_response_1xx.clone() {
        let info_from_port = upstream.port;
        let info_to_port = opts.rust_port;
        let info_upstream_authority = upstream.authority.clone();
        let info_extra_authority =
            (rewritten_ws_host != upstream.authority).then(|| rewritten_ws_host.clone());
        let info_csp_host = opts.csp_host.map(str::to_string);
        let info_omit_port_80 = rewritten.omit_port_80;
        hyper::ext::on_informational(&mut outbound_req, move |res| {
            let status = res.status();
            if !status.is_informational()
                || matches!(
                    status,
                    StatusCode::CONTINUE | StatusCode::SWITCHING_PROTOCOLS
                )
            {
                return;
            }
            let raw = format_informational_response(
                status,
                res.headers(),
                &ResponseHeaderOpts {
                    from_port: info_from_port,
                    to_port: info_to_port,
                    upstream_authority: &info_upstream_authority,
                    extra_authority: info_extra_authority.as_deref(),
                    csp_host: info_csp_host.as_deref(),
                    dedup_set_cookie: false,
                    omit_csp: true,
                    omit_port_80: info_omit_port_80,
                },
            );
            if let Ok(mut guard) = queue.lock() {
                let queued_bytes: usize = guard.iter().map(Bytes::len).sum();
                if guard.len() < MAX_PRE_RESPONSE_1XX_COUNT
                    && queued_bytes.saturating_add(raw.len()) <= MAX_PRE_RESPONSE_1XX_BYTES
                {
                    guard.push_back(raw);
                }
            }
        });
    }

    let mut conn_done = false;
    let send_res = tokio::time::timeout(WS_HANDSHAKE_TIMEOUT, async {
        let mut send_fut = std::pin::pin!(sender.send_request(outbound_req));
        loop {
            tokio::select! {
                res = &mut send_fut => break res,
                conn_res = &mut upgradeable_conn, if !conn_done => {
                    conn_done = true;
                    if let Err(err) = conn_res {
                        break Err(err);
                    }
                }
            }
        }
    })
    .await;

    let mut upstream_res = match send_res {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => {
            return (
                ws_error_response(
                    StatusCode::BAD_GATEWAY,
                    "bad_gateway",
                    &format!("Upstream WebSocket handshake failed: {err}"),
                    &opts,
                ),
                None,
            );
        }
        Err(_) => {
            return (
                ws_error_response(
                    StatusCode::GATEWAY_TIMEOUT,
                    "gateway_timeout",
                    "Upstream WebSocket handshake timed out",
                    &opts,
                ),
                None,
            );
        }
    };

    let is_101 = upstream_res.status() == StatusCode::SWITCHING_PROTOCOLS;
    let upstream_upgrade = is_101.then(|| hyper::upgrade::on(&mut upstream_res));
    let (mut res_parts, res_body) = upstream_res.into_parts();
    strip_hop_by_hop_response_headers(&mut res_parts.headers, is_101);
    if is_101 {
        res_parts.headers.remove(http::header::CONTENT_LENGTH);
    }

    let extra_authority =
        (rewritten_ws_host != upstream.authority).then_some(rewritten_ws_host.as_str());
    translate_response_headers(
        &mut res_parts.headers,
        ResponseHeaderOpts {
            from_port: upstream.port,
            to_port: opts.rust_port,
            upstream_authority: &upstream.authority,
            extra_authority,
            csp_host: opts.csp_host,
            dedup_set_cookie: opts.rust_set_cookie.is_some(),
            omit_csp: is_101,
            omit_port_80: rewritten.omit_port_80,
        },
    );
    attach_rust_set_cookie(&mut res_parts.headers, opts.rust_set_cookie);

    if is_101 {
        let tunnel = match (on_upgrade, upstream_upgrade) {
            (Some(client_upgrade), Some(upstream_upgrade)) => Some(WsTunnel {
                client_upgrade,
                upstream_upgrade,
                upgradeable_conn,
                conn_done,
            }),
            _ => None,
        };
        return (Response::from_parts(res_parts, empty_body()), tunnel);
    }

    res_parts
        .headers
        .insert(CONNECTION, HeaderValue::from_static("close"));
    let stream_body = BoxBody::new(UpstreamStreamBody {
        body: res_body,
        conn: (!conn_done).then_some(upgradeable_conn),
        peer_closed: None,
    });
    (Response::from_parts(res_parts, stream_body), None)
}

fn attach_rust_set_cookie(headers: &mut HeaderMap, rust_set_cookie: Option<&str>) {
    if let Some(cookie) = rust_set_cookie
        && let Ok(val) = HeaderValue::from_str(cookie)
    {
        headers.append(SET_COOKIE, val);
    }
}

fn ws_error_response(
    status: StatusCode,
    code: &str,
    message: &str,
    opts: &WsUpgradeOpts<'_>,
) -> Response<BoxBody> {
    let mut err_resp = boxed_response(json_error_opts(status, code, message, opts.csp_host, true));
    err_resp
        .headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    attach_rust_set_cookie(err_resp.headers_mut(), opts.rust_set_cookie);
    err_resp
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
    crate::auth::strip_invalid_cors_wildcard_credentials(headers);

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
