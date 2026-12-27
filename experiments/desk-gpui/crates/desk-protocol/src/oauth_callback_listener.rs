use std::fmt;
use std::future::Future;
use std::io::ErrorKind;
use std::net::{
    Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpListener as StdTcpListener,
    TcpStream as StdTcpStream,
};
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use url::{Host, Url};

const MAX_REQUEST_BYTES: usize = 8 * 1024;
const MAX_CONCURRENT_CONNECTIONS: usize = 8;
const PER_CONNECTION_READ_TIMEOUT: Duration = Duration::from_secs(2);
const PER_CONNECTION_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const SUCCESS_HTML_BODY: &str = "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta name=\"referrer\" content=\"no-referrer\"><title>Nara</title></head><body><p>로그인을 확인하고 있습니다. 이 창을 닫고 Nara로 돌아가 주세요.</p></body></html>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackHostKind {
    Ipv4Loopback,
    Localhost,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LoopbackTarget {
    pub host_kind: LoopbackHostKind,
    pub port: u16,
    pub path: String,
    pub expected_state: Option<String>,
}

impl fmt::Debug for LoopbackTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopbackTarget")
            .field("host_kind", &self.host_kind)
            .field("port", &self.port)
            .field("path", &self.path)
            .field(
                "expected_state",
                &if self.expected_state.is_some() {
                    "<redacted>"
                } else {
                    "<none>"
                },
            )
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CapturedLoopbackCallback {
    port: u16,
    path: String,
    has_query: bool,
    callback_url: String,
}

impl CapturedLoopbackCallback {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn has_query(&self) -> bool {
        self.has_query
    }

    pub fn as_str(&self) -> &str {
        &self.callback_url
    }

    pub fn into_callback_url(self) -> String {
        self.callback_url
    }
}

impl fmt::Debug for CapturedLoopbackCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CapturedLoopbackCallback")
            .field("port", &self.port)
            .field("path", &self.path)
            .field(
                "query",
                &if self.has_query {
                    "<redacted>"
                } else {
                    "<none>"
                },
            )
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum LoopbackListenerError {
    #[error("invalid authorization url: {0}")]
    InvalidAuthorizationUrl(&'static str),
    #[error("missing redirect uri")]
    MissingRedirectUri,
    #[error("duplicate redirect uri")]
    DuplicateRedirectUri,
    #[error("invalid redirect uri: {0}")]
    InvalidRedirectUri(&'static str),
    #[error("loopback port {0} is already in use")]
    PortInUse(u16),
    #[error("failed to bind loopback port {port}: {source}")]
    BindFailed {
        port: u16,
        #[source]
        source: std::io::Error,
    },
    #[error("callback listener timed out")]
    TimedOut,
    #[error("callback listener cancelled")]
    Cancelled,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

fn has_forbidden_control_or_backslash(raw: &str) -> bool {
    raw.chars()
        .any(|c| c.is_control() || c == '\\' || c == '\0')
}

fn extract_raw_path_before_parse(raw_url: &str) -> Option<&str> {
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
    if !path.starts_with('/') || path == "/" || path.contains("//") {
        return false;
    }
    if has_forbidden_control_or_backslash(path) {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%5c") || lower.contains("%2f%2f") {
        return false;
    }
    !path.split('/').any(|seg| seg == "..")
}

fn parse_redirect_uri_target(
    raw_redirect: &str,
    expected_state: Option<String>,
) -> Result<LoopbackTarget, LoopbackListenerError> {
    let trimmed = raw_redirect.trim();
    if trimmed.is_empty() {
        return Err(LoopbackListenerError::InvalidRedirectUri("empty"));
    }
    if has_forbidden_control_or_backslash(trimmed) {
        return Err(LoopbackListenerError::InvalidRedirectUri(
            "forbidden character",
        ));
    }
    if trimmed.contains('#') {
        return Err(LoopbackListenerError::InvalidRedirectUri(
            "fragment forbidden",
        ));
    }
    let raw_path = extract_raw_path_before_parse(trimmed)
        .ok_or(LoopbackListenerError::InvalidRedirectUri("missing path"))?;
    if !is_safe_non_root_callback_path(raw_path) {
        return Err(LoopbackListenerError::InvalidRedirectUri("unsafe path"));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|_| LoopbackListenerError::InvalidRedirectUri("parse failed"))?;
    if parsed.scheme() != "http" {
        return Err(LoopbackListenerError::InvalidRedirectUri(
            "scheme must be http",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LoopbackListenerError::InvalidRedirectUri(
            "userinfo forbidden",
        ));
    }
    if parsed.fragment().is_some() {
        return Err(LoopbackListenerError::InvalidRedirectUri(
            "fragment forbidden",
        ));
    }
    let host_kind = match parsed.host() {
        Some(Host::Ipv4(ip)) if ip.octets() == [127, 0, 0, 1] => LoopbackHostKind::Ipv4Loopback,
        Some(Host::Domain(domain)) if domain.eq_ignore_ascii_case("localhost") => {
            LoopbackHostKind::Localhost
        }
        _ => {
            return Err(LoopbackListenerError::InvalidRedirectUri(
                "host must be 127.0.0.1 or localhost",
            ));
        }
    };
    let port =
        parsed
            .port()
            .filter(|&p| p > 0)
            .ok_or(LoopbackListenerError::InvalidRedirectUri(
                "explicit non-zero port required",
            ))?;
    if parsed.path() != raw_path || !is_safe_non_root_callback_path(parsed.path()) {
        return Err(LoopbackListenerError::InvalidRedirectUri("unsafe path"));
    }
    Ok(LoopbackTarget {
        host_kind,
        port,
        path: raw_path.to_owned(),
        expected_state,
    })
}

pub fn parse_expected_loopback_target(
    authorization_url: &str,
) -> Result<LoopbackTarget, LoopbackListenerError> {
    let trimmed = authorization_url.trim();
    if trimmed.is_empty() {
        return Err(LoopbackListenerError::InvalidAuthorizationUrl("empty"));
    }
    if has_forbidden_control_or_backslash(trimmed) {
        return Err(LoopbackListenerError::InvalidAuthorizationUrl(
            "forbidden character",
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|_| LoopbackListenerError::InvalidAuthorizationUrl("parse failed"))?;
    if parsed.scheme() != "https" {
        return Err(LoopbackListenerError::InvalidAuthorizationUrl(
            "scheme must be https",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LoopbackListenerError::InvalidAuthorizationUrl(
            "userinfo forbidden",
        ));
    }
    if parsed.host().is_none() {
        return Err(LoopbackListenerError::InvalidAuthorizationUrl(
            "missing host",
        ));
    }
    let mut redirect_value: Option<String> = None;
    let mut expected_state: Option<String> = None;
    for (key, value) in parsed.query_pairs() {
        if key == "redirect_uri" || key == "callback_url" {
            if redirect_value.is_some() {
                return Err(LoopbackListenerError::DuplicateRedirectUri);
            }
            redirect_value = Some(value.into_owned());
        } else if key == "state" {
            if expected_state.is_some() {
                return Err(LoopbackListenerError::InvalidAuthorizationUrl(
                    "duplicate state",
                ));
            }
            let trimmed_state = value.trim();
            if !trimmed_state.is_empty() {
                expected_state = Some(trimmed_state.to_owned());
            }
        }
    }
    let candidate = redirect_value.ok_or(LoopbackListenerError::MissingRedirectUri)?;
    parse_redirect_uri_target(&candidate, expected_state)
}

fn is_ipv6_unavailable(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::AddrNotAvailable | ErrorKind::Unsupported
    ) || matches!(err.raw_os_error(), Some(47 | 49 | 97 | 99))
}

fn bind_loopback_socket_with_reuse(
    addr: SocketAddr,
    port: u16,
    reuse_addr: bool,
) -> Result<StdTcpListener, LoopbackListenerError> {
    let domain = match addr {
        SocketAddr::V4(_) => Domain::IPV4,
        SocketAddr::V6(_) => Domain::IPV6,
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))
        .map_err(|source| LoopbackListenerError::BindFailed { port, source })?;
    #[cfg(unix)]
    socket
        .set_cloexec(true)
        .map_err(|source| LoopbackListenerError::BindFailed { port, source })?;
    socket
        .set_reuse_address(reuse_addr)
        .map_err(|source| LoopbackListenerError::BindFailed { port, source })?;
    if addr.is_ipv6() {
        socket
            .set_only_v6(true)
            .map_err(|source| LoopbackListenerError::BindFailed { port, source })?;
    }
    socket.bind(&addr.into()).map_err(|err| {
        if err.kind() == ErrorKind::AddrInUse {
            LoopbackListenerError::PortInUse(port)
        } else {
            LoopbackListenerError::BindFailed { port, source: err }
        }
    })?;
    socket
        .listen(16)
        .map_err(|source| LoopbackListenerError::BindFailed { port, source })?;
    socket
        .set_nonblocking(true)
        .map_err(|source| LoopbackListenerError::BindFailed { port, source })?;
    Ok(socket.into())
}

fn probe_has_live_listener_once(addr: SocketAddr) -> bool {
    match StdTcpStream::connect_timeout(&addr, Duration::from_millis(50)) {
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::ConnectionRefused | ErrorKind::ConnectionAborted
            ) =>
        {
            false
        }
        Ok(stream) => stream.peer_addr().is_ok(),
        Err(_) => true,
    }
}

fn probe_has_live_listener(addr: SocketAddr) -> bool {
    if !probe_has_live_listener_once(addr) {
        return false;
    }
    std::thread::sleep(Duration::from_millis(25));
    probe_has_live_listener_once(addr)
}

fn bind_loopback_socket(
    addr: SocketAddr,
    port: u16,
) -> Result<StdTcpListener, LoopbackListenerError> {
    match bind_loopback_socket_with_reuse(addr, port, false) {
        Ok(listener) => Ok(listener),
        Err(LoopbackListenerError::PortInUse(_)) => {
            if !probe_has_live_listener(addr) {
                bind_loopback_socket_with_reuse(addr, port, true)
            } else {
                Err(LoopbackListenerError::PortInUse(port))
            }
        }
        Err(err) => Err(err),
    }
}

pub struct LoopbackCallbackListener {
    ipv4_listener: StdTcpListener,
    ipv6_listener: Option<StdTcpListener>,
    target: LoopbackTarget,
}

impl LoopbackCallbackListener {
    pub fn bind(target: LoopbackTarget) -> Result<Self, LoopbackListenerError> {
        if target.port == 0 {
            return Err(LoopbackListenerError::InvalidRedirectUri(
                "explicit non-zero port required",
            ));
        }
        if !is_safe_non_root_callback_path(&target.path) {
            return Err(LoopbackListenerError::InvalidRedirectUri("unsafe path"));
        }
        let ipv4_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, target.port));
        let ipv4_listener = bind_loopback_socket(ipv4_addr, target.port)?;
        let ipv6_listener = if target.host_kind == LoopbackHostKind::Localhost {
            let ipv6_addr =
                SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, target.port, 0, 0));
            match bind_loopback_socket(ipv6_addr, target.port) {
                Ok(listener) => Some(listener),
                Err(LoopbackListenerError::PortInUse(p)) => {
                    drop(ipv4_listener);
                    return Err(LoopbackListenerError::PortInUse(p));
                }
                Err(LoopbackListenerError::BindFailed { source, .. })
                    if is_ipv6_unavailable(&source) =>
                {
                    None
                }
                Err(err) => {
                    drop(ipv4_listener);
                    return Err(err);
                }
            }
        } else {
            None
        };
        Ok(Self {
            ipv4_listener,
            ipv6_listener,
            target,
        })
    }

    pub fn target(&self) -> &LoopbackTarget {
        &self.target
    }

    pub async fn wait_for_callback(
        self,
        timeout: Duration,
        cancel: impl Future<Output = ()>,
    ) -> Result<CapturedLoopbackCallback, LoopbackListenerError> {
        let ipv4_listener = TcpListener::from_std(self.ipv4_listener)?;
        let ipv6_listener = match self.ipv6_listener {
            Some(std_v6) => Some(TcpListener::from_std(std_v6)?),
            None => None,
        };
        let target = Arc::new(self.target);
        let (done_tx, done_rx) = watch::channel(false);
        let (hit_tx, mut hit_rx) = mpsc::channel::<CapturedLoopbackCallback>(1);
        let mut workers = JoinSet::new();

        tokio::pin!(cancel);
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);

        let result = loop {
            while workers.try_join_next().is_some() {}

            let accept_next = async {
                match &ipv6_listener {
                    Some(v6) => tokio::select! {
                        res = ipv4_listener.accept() => res,
                        res = v6.accept() => res,
                    },
                    None => ipv4_listener.accept().await,
                }
            };

            tokio::select! {
                biased;
                () = &mut cancel => break Err(LoopbackListenerError::Cancelled),
                () = &mut deadline => break Err(LoopbackListenerError::TimedOut),
                maybe_hit = hit_rx.recv() => {
                    if let Some(captured) = maybe_hit {
                        break Ok(captured);
                    }
                    break Err(LoopbackListenerError::Cancelled);
                }
                accepted = accept_next => {
                    let (mut stream, _) = accepted?;
                    if workers.len() >= MAX_CONCURRENT_CONNECTIONS {
                        let _ = write_response_bounded(
                            &mut stream,
                            "503 Service Unavailable",
                            "",
                            &[],
                            &mut done_rx.clone(),
                        )
                        .await;
                        continue;
                    }
                    let task_target = Arc::clone(&target);
                    let task_hit_tx = hit_tx.clone();
                    let mut task_done_rx = done_rx.clone();
                    workers.spawn(async move {
                        if let Some(captured) = handle_connection(
                            stream,
                            &task_target,
                            &mut task_done_rx,
                        )
                        .await
                        {
                            let _ = task_hit_tx.try_send(captured);
                        }
                    });
                }
            }
        };

        let _ = done_tx.send(true);
        drop(ipv4_listener);
        drop(ipv6_listener);
        workers.abort_all();
        while workers.join_next().await.is_some() {}
        result
    }
}

enum HeaderReadOutcome {
    Complete(String),
    TooLarge,
    IncompleteOrTimedOut,
}

async fn read_request_headers(
    stream: &mut TcpStream,
    done_rx: &mut watch::Receiver<bool>,
) -> HeaderReadOutcome {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let read_deadline = tokio::time::sleep(PER_CONNECTION_READ_TIMEOUT);
    tokio::pin!(read_deadline);

    loop {
        tokio::select! {
            biased;
            _ = done_rx.changed() => return HeaderReadOutcome::IncompleteOrTimedOut,
            () = &mut read_deadline => return HeaderReadOutcome::IncompleteOrTimedOut,
            res = stream.read(&mut chunk) => {
                let Ok(n) = res else {
                    return HeaderReadOutcome::IncompleteOrTimedOut;
                };
                if n == 0 {
                    return HeaderReadOutcome::IncompleteOrTimedOut;
                }
                if buf.len() + n > MAX_REQUEST_BYTES {
                    return HeaderReadOutcome::TooLarge;
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(end) = find_header_end(&buf) {
                    let head = &buf[..end];
                    let Some(first_line_end) = head.iter().position(|&b| b == b'\n') else {
                        return HeaderReadOutcome::IncompleteOrTimedOut;
                    };
                    let line_bytes = &head[..first_line_end];
                    let trimmed = line_bytes.strip_suffix(b"\r").unwrap_or(line_bytes);
                    let Ok(text) = std::str::from_utf8(trimmed) else {
                        return HeaderReadOutcome::IncompleteOrTimedOut;
                    };
                    return HeaderReadOutcome::Complete(text.to_owned());
                }
            }
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some(pos + 4);
    }
    buf.windows(2).position(|w| w == b"\n\n").map(|pos| pos + 2)
}

fn query_matches_expected_state(query: Option<&str>, expected_state: Option<&str>) -> bool {
    let Some(expected) = expected_state else {
        return true;
    };
    let Some(raw_query) = query else {
        return false;
    };
    let mut matched_state: Option<String> = None;
    for (k, v) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if k == "state" {
            if matched_state.is_some() {
                return false;
            }
            matched_state = Some(v.into_owned());
        }
    }
    matched_state.as_deref() == Some(expected)
}

async fn handle_connection(
    mut stream: TcpStream,
    target: &LoopbackTarget,
    done_rx: &mut watch::Receiver<bool>,
) -> Option<CapturedLoopbackCallback> {
    let line = match read_request_headers(&mut stream, done_rx).await {
        HeaderReadOutcome::Complete(line) => line,
        HeaderReadOutcome::TooLarge => {
            let _ = write_response_bounded(&mut stream, "400 Bad Request", "", &[], done_rx).await;
            return None;
        }
        HeaderReadOutcome::IncompleteOrTimedOut => return None,
    };

    let mut parts = line.split(' ');
    let Some(method) = parts.next() else {
        let _ = write_response_bounded(&mut stream, "400 Bad Request", "", &[], done_rx).await;
        return None;
    };
    let Some(raw_target) = parts.next() else {
        let _ = write_response_bounded(&mut stream, "400 Bad Request", "", &[], done_rx).await;
        return None;
    };
    let Some(version) = parts.next() else {
        let _ = write_response_bounded(&mut stream, "400 Bad Request", "", &[], done_rx).await;
        return None;
    };
    if parts.next().is_some()
        || !version.starts_with("HTTP/1.")
        || has_forbidden_control_or_backslash(raw_target)
        || raw_target.contains('#')
    {
        let _ = write_response_bounded(&mut stream, "400 Bad Request", "", &[], done_rx).await;
        return None;
    }

    if method != "GET" {
        let _ = write_response_bounded(
            &mut stream,
            "405 Method Not Allowed",
            "Allow: GET\r\n",
            &[],
            done_rx,
        )
        .await;
        return None;
    }

    let (req_path, req_query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (raw_target, None),
    };

    if req_path != target.path {
        let _ = write_response_bounded(&mut stream, "404 Not Found", "", &[], done_rx).await;
        return None;
    }

    if !query_matches_expected_state(req_query, target.expected_state.as_deref()) {
        let _ = write_response_bounded(&mut stream, "400 Bad Request", "", &[], done_rx).await;
        return None;
    }

    let has_query = req_query.is_some_and(|q| !q.is_empty());
    let callback_url = if has_query {
        format!(
            "http://127.0.0.1:{}{}?{}",
            target.port,
            target.path,
            req_query.unwrap_or("")
        )
    } else {
        format!("http://127.0.0.1:{}{}", target.port, target.path)
    };

    let _ = write_response_bounded(
        &mut stream,
        "200 OK",
        "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n",
        SUCCESS_HTML_BODY.as_bytes(),
        done_rx,
    )
    .await;

    Some(CapturedLoopbackCallback {
        port: target.port,
        path: target.path.clone(),
        has_query,
        callback_url,
    })
}

async fn write_response_bounded(
    stream: &mut TcpStream,
    status: &str,
    extra_headers: &str,
    body: &[u8],
    done_rx: &mut watch::Receiver<bool>,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let write_future = async {
        stream.write_all(header.as_bytes()).await?;
        if !body.is_empty() {
            stream.write_all(body).await?;
        }
        let _ = stream.flush().await;
        let _ = stream.shutdown().await;
        Ok(())
    };
    tokio::select! {
        biased;
        _ = done_rx.changed() => Ok(()),
        res = tokio::time::timeout(PER_CONNECTION_WRITE_TIMEOUT, write_future) => {
            res.unwrap_or(Ok(()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn reserve_free_dual_stack_port() -> u16 {
        use std::sync::atomic::{AtomicU16, Ordering};
        static NEXT_PORT: AtomicU16 = AtomicU16::new(0);
        let seed = ((std::process::id() as u16) % 10000).saturating_add(32000);
        for step in 0..512u16 {
            let offset = NEXT_PORT.fetch_add(1, Ordering::Relaxed);
            let candidate = 32000 + ((seed.wrapping_add(offset).wrapping_add(step)) % 16000);
            if let Ok(listener) = StdTcpListener::bind((Ipv4Addr::LOCALHOST, candidate)) {
                return listener.local_addr().expect("addr").port();
            }
        }
        let listener = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral");
        listener.local_addr().expect("addr").port()
    }

    async fn assert_no_live_listener(port: u16, label: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
        loop {
            let no_live_listener = match TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
                Ok(stream) => stream.peer_addr().is_err(),
                Err(_) => true,
            };
            if no_live_listener {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("listening socket must be closed immediately after {label}");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn send_raw_http(port: u16, raw: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("connect loopback");
        stream.write_all(raw.as_bytes()).await.expect("write");
        let mut out = String::new();
        stream.read_to_string(&mut out).await.expect("read");
        out
    }

    #[test]
    fn parse_expected_loopback_target_accepts_valid_and_rejects_unsafe() {
        let ok_ip = parse_expected_loopback_target(
            "https://auth.example.com/oauth/authorize?client_id=abc&redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fauth%2Fcallback&state=s1",
        )
        .expect("valid ip");
        assert_eq!(ok_ip.host_kind, LoopbackHostKind::Ipv4Loopback);
        assert_eq!(ok_ip.port, 41234);
        assert_eq!(ok_ip.path, "/auth/callback");
        assert_eq!(ok_ip.expected_state.as_deref(), Some("s1"));
        assert!(!format!("{ok_ip:?}").contains("s1"));

        let ok_lh = parse_expected_loopback_target(
            "https://auth.example.com/authorize?callback_url=http%3A%2F%2Flocalhost%3A51234%2Foauth%2Fcb",
        )
        .expect("valid localhost");
        assert_eq!(ok_lh.host_kind, LoopbackHostKind::Localhost);
        assert_eq!(ok_lh.port, 51234);
        assert_eq!(ok_lh.path, "/oauth/cb");
        assert_eq!(ok_lh.expected_state, None);

        assert!(!is_safe_non_root_callback_path("/auth//callback"));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fauth%2F%2Fcb"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "http://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fcb"
            ),
            Err(LoopbackListenerError::InvalidAuthorizationUrl(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2Fevil.example%3A41234%2Fcb"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2F"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fauth%2F..%2Fcb"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fauth%2F%252e%252e%2Fcb"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fcb&redirect_uri=http%3A%2F%2F127.0.0.1%3A41235%2Fcb"
            ),
            Err(LoopbackListenerError::DuplicateRedirectUri)
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fcb&callback_url=http%3A%2F%2F127.0.0.1%3A41234%2Fcb"
            ),
            Err(LoopbackListenerError::DuplicateRedirectUri)
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2Fuser%3Apass%40127.0.0.1%3A41234%2Fcb"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
        assert!(matches!(
            parse_expected_loopback_target(
                "https://auth.example.com/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Fcb%23frag"
            ),
            Err(LoopbackListenerError::InvalidRedirectUri(_))
        ));
    }

    #[tokio::test]
    async fn listener_handles_state_check_3kb_headers_idle_preconnect_and_releases_port() {
        let port = reserve_free_dual_stack_port();
        let target = LoopbackTarget {
            host_kind: LoopbackHostKind::Ipv4Loopback,
            port,
            path: "/auth/callback".to_owned(),
            expected_state: Some("EXPECTED_STATE_42".to_owned()),
        };
        let listener = LoopbackCallbackListener::bind(target).expect("bind listener");
        let task = tokio::spawn(
            listener.wait_for_callback(Duration::from_secs(5), std::future::pending::<()>()),
        );

        let _idle_preconnect = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("open idle preconnect");

        let fav_resp = send_raw_http(
            port,
            &format!(
                "GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(fav_resp.starts_with("HTTP/1.1 404 Not Found"));

        let post_resp = send_raw_http(
            port,
            &format!("POST /auth/callback?code=ignored HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(post_resp.starts_with("HTTP/1.1 405 Method Not Allowed"));

        let wrong_state_resp = send_raw_http(
            port,
            &format!("GET /auth/callback?code=c1&state=WRONG HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(wrong_state_resp.starts_with("HTTP/1.1 400 Bad Request"));

        let big_cookie = "x".repeat(3072);
        let ok_resp = send_raw_http(
            port,
            &format!(
                "GET /auth/callback?code=SECRET_CODE_99&state=EXPECTED_STATE_42 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {big_cookie}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert!(ok_resp.starts_with("HTTP/1.1 200 OK"));
        assert!(ok_resp.contains("Content-Type: text/html; charset=utf-8"));
        assert!(ok_resp.contains("Cache-Control: no-store"));
        assert!(ok_resp.contains("Referrer-Policy: no-referrer"));
        assert!(ok_resp.contains("로그인을 확인하고 있습니다. 이 창을 닫고 Nara로 돌아가 주세요."));

        let captured = task.await.expect("join").expect("captured callback");
        assert_eq!(captured.port(), port);
        assert_eq!(captured.path(), "/auth/callback");
        assert!(captured.has_query());
        assert_eq!(
            captured.as_str(),
            format!(
                "http://127.0.0.1:{port}/auth/callback?code=SECRET_CODE_99&state=EXPECTED_STATE_42"
            )
        );

        let debug_text = format!("{captured:?}");
        assert!(!debug_text.contains("SECRET_CODE_99"));
        assert!(!debug_text.contains("EXPECTED_STATE_42"));
        assert!(debug_text.contains("<redacted>"));

        assert_no_live_listener(port, "return").await;
    }

    #[tokio::test]
    async fn listener_returns_port_in_use_for_ipv4_and_ipv6_conflicts() {
        let occupied = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind occupied");
        let port = occupied.local_addr().expect("addr").port();
        let res = LoopbackCallbackListener::bind(LoopbackTarget {
            host_kind: LoopbackHostKind::Ipv4Loopback,
            port,
            path: "/auth/callback".to_owned(),
            expected_state: None,
        });
        assert!(matches!(res, Err(LoopbackListenerError::PortInUse(p)) if p == port));
        drop(occupied);

        if let Ok(occupied_v6) = bind_loopback_socket(
            SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 0, 0, 0)),
            0,
        ) {
            let v6_port = occupied_v6.local_addr().expect("v6 addr").port();
            let v6_res = LoopbackCallbackListener::bind(LoopbackTarget {
                host_kind: LoopbackHostKind::Localhost,
                port: v6_port,
                path: "/auth/callback".to_owned(),
                expected_state: None,
            });
            assert!(matches!(v6_res, Err(LoopbackListenerError::PortInUse(p)) if p == v6_port));
            drop(occupied_v6);
        }
    }

    #[tokio::test]
    async fn capture_then_immediate_rebind_succeeds_while_live_listener_returns_port_in_use() {
        let port = reserve_free_dual_stack_port();
        let target = LoopbackTarget {
            host_kind: LoopbackHostKind::Ipv4Loopback,
            port,
            path: "/auth/callback".to_owned(),
            expected_state: Some("STATE_REBIND".to_owned()),
        };
        let listener = LoopbackCallbackListener::bind(target.clone()).expect("first bind");
        let task = tokio::spawn(
            listener.wait_for_callback(Duration::from_secs(5), std::future::pending::<()>()),
        );
        let resp = send_raw_http(
            port,
            &format!("GET /auth/callback?code=c1&state=STATE_REBIND HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        let _captured = task.await.expect("join").expect("captured");

        let rebound = LoopbackCallbackListener::bind(target.clone())
            .expect("immediate rebind over TIME_WAIT must succeed");
        drop(rebound);

        let wildcard_v4 = StdTcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).expect("bind wildcard");
        let wc_port = wildcard_v4.local_addr().expect("wc addr").port();
        let wc_res = LoopbackCallbackListener::bind(LoopbackTarget {
            host_kind: LoopbackHostKind::Ipv4Loopback,
            port: wc_port,
            path: "/auth/callback".to_owned(),
            expected_state: None,
        });
        assert!(matches!(wc_res, Err(LoopbackListenerError::PortInUse(p)) if p == wc_port));
        drop(wildcard_v4);
    }

    #[tokio::test]
    async fn listener_releases_port_immediately_on_cancel() {
        let port = reserve_free_dual_stack_port();
        let listener = LoopbackCallbackListener::bind(LoopbackTarget {
            host_kind: LoopbackHostKind::Ipv4Loopback,
            port,
            path: "/auth/callback".to_owned(),
            expected_state: None,
        })
        .expect("bind listener");
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(
            listener.wait_for_callback(Duration::from_secs(10), async move {
                let _ = rx.await;
            }),
        );
        tx.send(()).expect("signal cancel");
        let err = task.await.expect("join").expect_err("expected cancelled");
        assert!(matches!(err, LoopbackListenerError::Cancelled));

        assert_no_live_listener(port, "cancel").await;
    }
}
