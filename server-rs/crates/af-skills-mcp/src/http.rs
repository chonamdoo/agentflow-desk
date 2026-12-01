use std::env;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::beta_sep2640::{BETA_PROTOCOL_VERSION, requested_protocol_version};
use crate::wire::{CacheScope, ProtocolMode, SkillsWireState};

pub const TOKEN_ENV: &str = "DESK_SKILLS_TOKEN";
pub const MCP_PATH: &str = "/mcp";
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
pub const ALLOWED_METHODS: &[&str] = &[
    "server/discover",
    "skills/list",
    "skills/get",
    "resources/read",
    "resources/list",
    "ping",
];

const MAX_HEADER_COUNT: usize = 64;
const MAX_CONNECTIONS: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const HEAD_DEADLINE: Duration = Duration::from_secs(3);
const REQUEST_DEADLINE: Duration = Duration::from_secs(15);
const BUSY_WRITE_TIMEOUT: Duration = Duration::from_millis(100);
const DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const PARSE_ERROR: i64 = -32700;

/// Parses a `host:port` listen address and rejects anything that is not a loopback IP literal.
pub fn parse_loopback_addr(raw: &str) -> Result<SocketAddr, String> {
    let addr: SocketAddr = raw
        .parse()
        .map_err(|_| format!("Invalid listen address '{raw}': expected <loopback-ip>:<port>"))?;
    if !addr.ip().is_loopback() {
        return Err(format!(
            "Refusing non-loopback listen address '{}': only 127.0.0.0/8 and ::1 are allowed",
            addr.ip()
        ));
    }
    Ok(addr)
}

/// Reads the bearer token from `DESK_SKILLS_TOKEN`, refusing missing, empty, or non-header-safe values.
pub fn token_from_env() -> Result<String, String> {
    let token = env::var(TOKEN_ENV).unwrap_or_default();
    if token.is_empty() {
        return Err(format!(
            "{TOKEN_ENV} must be set to a non-empty token to use --listen-local"
        ));
    }
    if !token.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(format!(
            "{TOKEN_ENV} must contain only visible ASCII characters without spaces"
        ));
    }
    Ok(token)
}

/// Binds the listener, announces the bound address on stderr, and serves until the process exits.
pub fn run_local(wire: &SkillsWireState, addr: SocketAddr) -> Result<(), String> {
    let token = token_from_env()?;
    let server = LocalServer::bind(addr, token)?;
    eprintln!(
        "desk-skills listening on http://{}{MCP_PATH}",
        server.local_addr()
    );
    server
        .serve(wire)
        .map_err(|err| format!("http transport error: {err}"))
}

/// Loopback-only Streamable HTTP server exposing the read-only skills methods.
pub struct LocalServer {
    listener: TcpListener,
    token: Vec<u8>,
}

impl LocalServer {
    /// Binds a loopback listener protected by the given bearer token.
    pub fn bind(addr: SocketAddr, token: String) -> Result<Self, String> {
        if !addr.ip().is_loopback() {
            return Err(format!(
                "Refusing non-loopback listen address '{}'",
                addr.ip()
            ));
        }
        if token.is_empty() {
            return Err("Bearer token must not be empty".to_string());
        }
        let listener =
            TcpListener::bind(addr).map_err(|err| format!("Failed to bind {addr}: {err}"))?;
        Ok(Self {
            listener,
            token: token.into_bytes(),
        })
    }

    /// Returns the bound socket address.
    pub fn local_addr(&self) -> SocketAddr {
        self.listener
            .local_addr()
            .unwrap_or_else(|_| SocketAddr::new(IpAddr::from([127, 0, 0, 1]), 0))
    }

    /// Accepts connections forever, handling each on its own bounded thread.
    ///
    /// The wire dispatcher is forced into `Sep2640Only` mode so that tools and prompts are
    /// neither advertised nor reachable over HTTP.
    pub fn serve(&self, wire: &SkillsWireState) -> io::Result<()> {
        let wire = &wire
            .clone()
            .with_mode(ProtocolMode::Sep2640Only)
            .map_err(io::Error::other)?;
        let active = AtomicUsize::new(0);
        let token = self.token.as_slice();
        thread::scope(|scope| {
            for incoming in self.listener.incoming() {
                let Ok(stream) = incoming else {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    active.fetch_sub(1, Ordering::SeqCst);
                    reject_busy(stream);
                    continue;
                }
                let active = &active;
                scope.spawn(move || {
                    let _slot = ConnectionSlot(active);
                    handle_connection(wire, token, stream);
                });
            }
        });
        Ok(())
    }
}

struct ConnectionSlot<'a>(&'a AtomicUsize);

impl Drop for ConnectionSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Response {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Option<Vec<u8>>,
}

impl Response {
    fn status_only(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: None,
        }
    }

    fn with_header(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }

    fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", "application/json".to_string())],
            body: Some(body.to_string().into_bytes()),
        }
    }

    fn rpc_error(status: u16, id: Option<&Value>, code: i64, message: &str) -> Self {
        Self::rpc_error_with_data(status, id, code, message, None)
    }

    fn rpc_error_with_data(
        status: u16,
        id: Option<&Value>,
        code: i64,
        message: &str,
        data: Option<Value>,
    ) -> Self {
        let mut error = json!({ "code": code, "message": message });
        if let Some(data) = data {
            error["data"] = data;
        }
        let mut body = json!({ "jsonrpc": "2.0", "error": error });
        if let Some(id) = id {
            body["id"] = id.clone();
        }
        Self::json(status, &body)
    }

    fn encode(&self) -> Vec<u8> {
        let body = self.body.as_deref().unwrap_or_default();
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
            self.status,
            reason_phrase(self.status),
            body.len()
        );
        for (name, value) in &self.headers {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(body);
        out
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Internal Server Error",
    }
}

struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect()
    }

    fn unique(&self, name: &str) -> Result<Option<&str>, ()> {
        match self.values(name).as_slice() {
            [] => Ok(None),
            [single] => Ok(Some(single)),
            _ => Err(()),
        }
    }
}

fn handle_connection(wire: &SkillsWireState, token: &[u8], mut stream: TcpStream) {
    let started = Instant::now();
    let deadlines = Deadlines {
        head: started + HEAD_DEADLINE,
        request: started + REQUEST_DEADLINE,
    };
    if stream.set_write_timeout(Some(IO_TIMEOUT)).is_err() {
        return;
    }
    let response = match serve_one(wire, token, &mut stream, deadlines) {
        Ok(response) | Err(response) => response,
    };
    respond_and_close(stream, &response);
}

#[derive(Clone, Copy)]
struct Deadlines {
    head: Instant,
    request: Instant,
}

fn reject_busy(mut stream: TcpStream) {
    let _ = stream.set_write_timeout(Some(BUSY_WRITE_TIMEOUT));
    let _ = stream.write_all(&Response::status_only(503).encode());
}

fn respond_and_close(mut stream: TcpStream, response: &Response) {
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    if stream.write_all(&response.encode()).is_err() || stream.flush().is_err() {
        return;
    }
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(DRAIN_TIMEOUT));
    let drain_deadline = Instant::now() + DRAIN_TIMEOUT;
    let mut sink = [0u8; 4096];
    let mut drained = 0usize;
    while drained < MAX_BODY_BYTES + MAX_HEADER_BYTES && Instant::now() < drain_deadline {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
}

fn serve_one(
    wire: &SkillsWireState,
    token: &[u8],
    stream: &mut TcpStream,
    deadlines: Deadlines,
) -> Result<Response, Response> {
    let (head, leftover) = read_head(stream, deadlines.head)?;
    authorize_and_route(&head, token)?;
    let body = read_body(stream, &head, leftover, deadlines.request)?;
    let message: Value = serde_json::from_slice(&body).map_err(|_| {
        Response::rpc_error(
            400,
            None,
            PARSE_ERROR,
            "Parse error: body is not valid JSON",
        )
    })?;
    process_message(wire, &head, &message)
}

fn authorize_and_route(head: &Head, token: &[u8]) -> Result<(), Response> {
    if head.target != MCP_PATH {
        return Err(Response::status_only(404));
    }
    if head.method != "POST" {
        return Err(Response::status_only(405).with_header("Allow", "POST"));
    }
    check_host(head)?;
    if !head.values("Origin").is_empty() {
        return Err(Response::rpc_error(
            403,
            None,
            INVALID_REQUEST,
            "Origin header is not allowed on this server",
        ));
    }
    check_bearer(head, token)?;
    check_media_types(head)
}

fn check_host(head: &Head) -> Result<(), Response> {
    let host = match head.unique("Host") {
        Ok(Some(value)) => value,
        Ok(None) | Err(()) => return Err(Response::status_only(400)),
    };
    if is_loopback_host(host) {
        Ok(())
    } else {
        Err(Response::rpc_error(
            403,
            None,
            INVALID_REQUEST,
            "Host header must name a loopback address",
        ))
    }
}

fn is_loopback_host(value: &str) -> bool {
    let (host, port) = match value.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((host, tail)) => (host, tail),
            None => return false,
        },
        None => match value.find(':') {
            Some(colon) => (&value[..colon], &value[colon..]),
            None => (value, ""),
        },
    };
    let port_ok = port.is_empty()
        || port.strip_prefix(':').is_some_and(|digits| {
            (1..=5).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
        });
    let bracketed = value.starts_with('[');
    let host_ok = if bracketed {
        host.parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback())
    } else {
        host.eq_ignore_ascii_case("localhost")
            || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
    };
    port_ok && host_ok
}

fn check_bearer(head: &Head, token: &[u8]) -> Result<(), Response> {
    let unauthorized = || Response::status_only(401).with_header("WWW-Authenticate", "Bearer");
    let presented = match head.unique("Authorization") {
        Ok(Some(value)) => value,
        Ok(None) => return Err(unauthorized()),
        Err(()) => return Err(Response::status_only(400)),
    };
    let Some((scheme, credentials)) = presented.split_once(' ') else {
        return Err(unauthorized());
    };
    let scheme_ok = scheme.eq_ignore_ascii_case("bearer");
    let token_ok = constant_time_eq(credentials.trim_start().as_bytes(), token);
    if scheme_ok && token_ok {
        Ok(())
    } else {
        Err(unauthorized())
    }
}

fn check_media_types(head: &Head) -> Result<(), Response> {
    let content_type = head
        .unique("Content-Type")
        .map_err(|()| Response::status_only(400))?;
    let is_json = content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(Response::rpc_error(
            415,
            None,
            INVALID_REQUEST,
            "Content-Type must be application/json",
        ));
    }
    let accepted: Vec<String> = head
        .values("Accept")
        .iter()
        .flat_map(|value| value.split(','))
        .filter_map(|range| range.split(';').next())
        .map(|media| media.trim().to_ascii_lowercase())
        .collect();
    let lists = |wanted: &str| accepted.iter().any(|media| media == wanted);
    if !(lists("application/json") && lists("text/event-stream")) {
        return Err(Response::rpc_error(
            406,
            None,
            INVALID_REQUEST,
            "Accept must list both application/json and text/event-stream",
        ));
    }
    Ok(())
}

fn read_head(stream: &mut TcpStream, deadline: Instant) -> Result<(Head, Vec<u8>), Response> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 2048];
    let end = loop {
        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(Response::status_only(431));
        }
        let n = read_some(stream, &mut chunk, deadline)?;
        if n == 0 {
            return Err(Response::status_only(400));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    if end > MAX_HEADER_BYTES {
        return Err(Response::status_only(431));
    }
    let head = parse_head(&buf[..end])?;
    Ok((head, buf[end + 4..].to_vec()))
}

fn parse_head(raw: &[u8]) -> Result<Head, Response> {
    let bad = || Response::status_only(400);
    let text = std::str::from_utf8(raw).map_err(|_| bad())?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().ok_or_else(bad)?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad());
    };
    if method.is_empty() || target.is_empty() || !version.starts_with("HTTP/") {
        return Err(bad());
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(Response::status_only(505));
    }
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() >= MAX_HEADER_COUNT {
            return Err(Response::status_only(431));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(bad());
        };
        let valid_name = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?={}".contains(&b));
        if !valid_name {
            return Err(bad());
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }
    Ok(Head {
        method: method.to_string(),
        target: target.to_string(),
        headers,
    })
}

fn read_body(
    stream: &mut TcpStream,
    head: &Head,
    leftover: Vec<u8>,
    deadline: Instant,
) -> Result<Vec<u8>, Response> {
    if !head.values("Transfer-Encoding").is_empty() {
        return Err(Response::status_only(411));
    }
    let length = match head.unique("Content-Length") {
        Ok(Some(raw)) if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) => raw
            .parse::<usize>()
            .map_err(|_| Response::status_only(413))?,
        Ok(Some(_)) | Err(()) => return Err(Response::status_only(400)),
        Ok(None) => return Err(Response::status_only(411)),
    };
    if length > MAX_BODY_BYTES {
        return Err(Response::status_only(413));
    }
    let mut body = leftover;
    body.truncate(length);
    let mut chunk = [0u8; 8192];
    while body.len() < length {
        let want = (length - body.len()).min(chunk.len());
        let n = read_some(stream, &mut chunk[..want], deadline)?;
        if n == 0 {
            return Err(Response::status_only(400));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Ok(body)
}

fn read_some(stream: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> Result<usize, Response> {
    if Instant::now() >= deadline {
        return Err(Response::status_only(408));
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if stream
        .set_read_timeout(Some(remaining.min(IO_TIMEOUT)))
        .is_err()
    {
        return Err(Response::status_only(400));
    }
    match stream.read(buf) {
        Ok(n) => Ok(n),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            Err(Response::status_only(408))
        }
        Err(_) => Err(Response::status_only(400)),
    }
}

fn process_message(
    wire: &SkillsWireState,
    head: &Head,
    message: &Value,
) -> Result<Response, Response> {
    let invalid = |reason: &str| Response::rpc_error(400, None, INVALID_REQUEST, reason);
    let obj = message
        .as_object()
        .ok_or_else(|| invalid("Body must be a single JSON-RPC request or notification"))?;
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(invalid("jsonrpc must be \"2.0\""));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Err(invalid(
            "Clients must not send responses; method is required",
        ));
    };
    let Some(id) = obj.get("id") else {
        return Ok(Response::status_only(202));
    };
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Err(invalid("id must be a string or integer"));
    }
    let params = obj.get("params").unwrap_or(&Value::Null);
    validate_protocol_headers(head, id, method, params)?;
    if !ALLOWED_METHODS.contains(&method) {
        return Err(Response::rpc_error(
            404,
            Some(id),
            METHOD_NOT_FOUND,
            &format!("Method not found: {method}"),
        ));
    }
    if method == "resources/read" {
        validate_name_header(head, id, params)?;
    }
    let Some(reply) = wire.dispatch_request_scoped(message, CacheScope::Private) else {
        return Err(Response::rpc_error(
            500,
            Some(id),
            -32603,
            "Internal error: no response produced",
        ));
    };
    Ok(Response::json(200, &reply))
}

fn header_mismatch(id: &Value, reason: &str) -> Response {
    Response::rpc_error(
        400,
        Some(id),
        HEADER_MISMATCH,
        &format!("Header mismatch: {reason}"),
    )
}

fn unique_header<'a>(head: &'a Head, id: &Value, name: &str) -> Result<&'a str, Response> {
    match head.unique(name) {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(header_mismatch(id, &format!("{name} header is missing"))),
        Err(()) => Err(header_mismatch(id, &format!("duplicate {name} header"))),
    }
}

fn validate_protocol_headers(
    head: &Head,
    id: &Value,
    method: &str,
    params: &Value,
) -> Result<(), Response> {
    let header_version = unique_header(head, id, "MCP-Protocol-Version")?;
    if header_version != BETA_PROTOCOL_VERSION {
        return Err(Response::rpc_error_with_data(
            400,
            Some(id),
            UNSUPPORTED_PROTOCOL_VERSION,
            "Unsupported protocol version",
            Some(json!({ "supported": [BETA_PROTOCOL_VERSION], "requested": header_version })),
        ));
    }
    let meta_version = requested_protocol_version(params)
        .ok_or_else(|| header_mismatch(id, "params._meta protocolVersion is missing"))?;
    if header_version != meta_version {
        return Err(header_mismatch(
            id,
            &format!(
                "MCP-Protocol-Version header '{header_version}' does not match body '{meta_version}'"
            ),
        ));
    }
    let header_method = unique_header(head, id, "Mcp-Method")?;
    if header_method != method {
        return Err(header_mismatch(
            id,
            &format!("Mcp-Method header '{header_method}' does not match body '{method}'"),
        ));
    }
    Ok(())
}

fn validate_name_header(head: &Head, id: &Value, params: &Value) -> Result<(), Response> {
    let raw = unique_header(head, id, "Mcp-Name")?;
    let decoded = decode_header_value(raw)
        .ok_or_else(|| header_mismatch(id, "Mcp-Name header is malformed"))?;
    let body_uri = params.get("uri").and_then(Value::as_str);
    if body_uri != Some(decoded.as_str()) {
        return Err(header_mismatch(
            id,
            "Mcp-Name header does not match params.uri",
        ));
    }
    Ok(())
}

fn decode_header_value(raw: &str) -> Option<String> {
    match raw
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="))
    {
        Some(encoded) => String::from_utf8(base64_decode(encoded)?).ok(),
        None => raw
            .bytes()
            .all(|b| (0x20..=0x7e).contains(&b))
            .then(|| raw.to_string()),
    }
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let chunk_count = bytes.len() / 4;
    let mut out = Vec::with_capacity(chunk_count * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let padding = chunk.iter().rev().take_while(|&&b| b == b'=').count();
        if padding > 2 || (padding > 0 && index + 1 != chunk_count) {
            return None;
        }
        let mut acc = 0u32;
        for &b in &chunk[..4 - padding] {
            let value = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            acc = (acc << 6) | u32::from(value);
        }
        acc <<= 6 * padding as u32;
        let triple = acc.to_be_bytes();
        out.extend_from_slice(&triple[1..4 - padding]);
    }
    Some(out)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    for index in 0..left.len().max(right.len()) {
        let l = left.get(index).copied().unwrap_or(0);
        let r = right.get(index).copied().unwrap_or(0);
        diff |= usize::from(l ^ r);
    }
    diff == 0
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
