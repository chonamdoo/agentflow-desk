use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value, json};
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, JoinSet};
use url::{Host, Url};

pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
pub const MAX_PENDING_REQUESTS: usize = 16;
pub const ENDPOINT_WAIT: Duration = Duration::from_secs(10);
pub const REPLY_WAIT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const LARGE_EVENT_TAIL_BYTES: usize = 1024;
const METHOD_NOT_FOUND: i64 = -32601;
const EXTRA_CA_ENV_VARS: [&str; 2] = ["SSL_CERT_FILE", "CURL_CA_BUNDLE"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseMcpError {
    HttpStatus(u16),
    Failed(String),
}

impl SseMcpError {
    fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    pub fn to_message(&self) -> String {
        match self {
            Self::HttpStatus(code) => format!("SSE MCP server returned HTTP status {code}"),
            Self::Failed(message) => message.clone(),
        }
    }
}

struct Link {
    client: reqwest::Client,
    headers: HeaderMap,
    post_url: Url,
}

impl Link {
    async fn post(&self, message: &Value) -> Result<(), SseMcpError> {
        let response = self
            .client
            .post(self.post_url.clone())
            .headers(self.headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .timeout(REPLY_WAIT)
            .body(message.to_string())
            .send()
            .await
            .map_err(|err| send_error(&err))?;
        require_success(response.status())
    }
}

#[derive(Default)]
struct Replies {
    closed: Option<String>,
    waiting: HashMap<String, oneshot::Sender<Result<Value, SseMcpError>>>,
}

#[derive(Default)]
struct ReplyBook(Mutex<Replies>);

impl ReplyBook {
    fn lock(&self) -> MutexGuard<'_, Replies> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn expect(self: &Arc<Self>, id: &Value) -> Result<Expected, SseMcpError> {
        let key = id.to_string();
        let mut replies = self.lock();
        if let Some(reason) = &replies.closed {
            return Err(SseMcpError::failed(reason));
        }
        if replies.waiting.contains_key(&key) {
            return Err(SseMcpError::failed(
                "A request with the same id is already waiting for the SSE MCP server",
            ));
        }
        if replies.waiting.len() >= MAX_PENDING_REQUESTS {
            return Err(SseMcpError::failed(format!(
                "SSE MCP server already has {MAX_PENDING_REQUESTS} requests waiting"
            )));
        }
        let (sender, receiver) = oneshot::channel();
        replies.waiting.insert(key.clone(), sender);
        Ok(Expected {
            book: Arc::clone(self),
            key,
            receiver,
        })
    }

    fn deliver(&self, reply: Value) {
        let Some(key) = reply.get("id").map(Value::to_string) else {
            return;
        };
        if let Some(sender) = self.lock().waiting.remove(&key) {
            let _ = sender.send(Ok(reply));
        }
    }

    fn refuse_large(&self, event: &LargeEvent) {
        let fields = event.outer_fields();
        if event.name() != "message" || fields.contains_key("method") {
            return;
        }
        let mut replies = self.lock();
        let refused: Vec<_> = match fields.get("id") {
            Some(id) => replies
                .waiting
                .remove(&id.to_string())
                .into_iter()
                .collect(),
            None => replies.waiting.drain().map(|(_, sender)| sender).collect(),
        };
        for sender in refused {
            let _ = sender.send(Err(SseMcpError::failed(format!(
                "SSE MCP server sent a message larger than {MAX_MESSAGE_BYTES} bytes"
            ))));
        }
    }

    fn close(&self, reason: String) {
        let mut replies = self.lock();
        replies.closed.get_or_insert(reason);
        replies.waiting.clear();
    }

    fn closed_reason(&self) -> String {
        self.lock()
            .closed
            .clone()
            .unwrap_or_else(|| "SSE MCP server dropped the request".to_string())
    }
}

struct Expected {
    book: Arc<ReplyBook>,
    key: String,
    receiver: oneshot::Receiver<Result<Value, SseMcpError>>,
}

impl Drop for Expected {
    fn drop(&mut self) {
        self.book.lock().waiting.remove(&self.key);
    }
}

pub struct SseMcpClient {
    link: Arc<Link>,
    replies: Arc<ReplyBook>,
    reader: JoinHandle<()>,
}

impl Drop for SseMcpClient {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl SseMcpClient {
    pub async fn connect(url: &Url, headers: &[(String, String)]) -> Result<Self, SseMcpError> {
        let client = build_client(url)?;
        let headers = header_map(headers)?;
        let opening = open_stream(&client, url, &headers);
        let (events, post_url) = tokio::time::timeout(ENDPOINT_WAIT, opening)
            .await
            .map_err(|_| {
                SseMcpError::failed(format!(
                    "SSE MCP server sent no endpoint within {}s",
                    ENDPOINT_WAIT.as_secs()
                ))
            })??;
        let link = Arc::new(Link {
            client,
            headers,
            post_url,
        });
        let replies = Arc::new(ReplyBook::default());
        let reader = tokio::spawn(read_messages(
            events,
            Arc::clone(&link),
            Arc::clone(&replies),
        ));
        Ok(Self {
            link,
            replies,
            reader,
        })
    }

    pub async fn request(&self, message: &Value) -> Result<Value, SseMcpError> {
        let id = message
            .get("id")
            .filter(|id| !id.is_null())
            .ok_or_else(|| SseMcpError::failed("MCP request has no id"))?;
        let mut expected = self.replies.expect(id)?;
        let answered = async {
            tokio::select! {
                biased;
                reply = &mut expected.receiver => return reply,
                posted = self.link.post(message) => {
                    if let Err(err) = posted {
                        return Ok(Err(err));
                    }
                }
            }
            (&mut expected.receiver).await
        };
        match tokio::time::timeout(REPLY_WAIT, answered).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err(SseMcpError::failed(self.replies.closed_reason())),
            Err(_) => Err(SseMcpError::failed(format!(
                "SSE MCP server did not answer within {}s",
                REPLY_WAIT.as_secs()
            ))),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.replies.lock().closed.is_some()
    }

    pub async fn notify(&self, message: &Value) -> Result<(), SseMcpError> {
        self.link.post(message).await
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

fn build_client(url: &Url) -> Result<reqwest::Client, SseMcpError> {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(CONNECT_TIMEOUT);
    if !is_loopback(url) {
        builder = builder
            .https_only(true)
            .dns_resolver(Arc::new(crate::transport::PublicDnsResolver));
    }
    for certificate in extra_root_certificates() {
        builder = builder.add_root_certificate(certificate);
    }
    builder
        .build()
        .map_err(|_| SseMcpError::failed("Failed to prepare the SSE MCP connection"))
}

fn extra_root_certificates() -> Vec<reqwest::Certificate> {
    EXTRA_CA_ENV_VARS
        .iter()
        .filter_map(std::env::var_os)
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok())
        .flatten()
        .collect()
}

fn header_map(headers: &[(String, String)]) -> Result<HeaderMap, SseMcpError> {
    let mut out = HeaderMap::new();
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| SseMcpError::failed("Invalid HTTP header name"))?;
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| SseMcpError::failed("Invalid HTTP header value"))?;
        value.set_sensitive(true);
        out.insert(name, value);
    }
    Ok(out)
}

fn send_error(err: &reqwest::Error) -> SseMcpError {
    SseMcpError::failed(if err.is_timeout() {
        "SSE MCP server connection timed out"
    } else if err.is_connect() {
        "SSE MCP server connection failed"
    } else {
        "SSE MCP server request failed"
    })
}

fn require_success(status: reqwest::StatusCode) -> Result<(), SseMcpError> {
    if status.is_redirection() {
        return Err(SseMcpError::failed(
            "SSE MCP server tried to redirect to another address",
        ));
    }
    if !status.is_success() {
        return Err(SseMcpError::HttpStatus(status.as_u16()));
    }
    Ok(())
}

async fn open_stream(
    client: &reqwest::Client,
    url: &Url,
    headers: &HeaderMap,
) -> Result<(EventStream, Url), SseMcpError> {
    let response = client
        .get(url.clone())
        .headers(headers.clone())
        .header(ACCEPT, "text/event-stream")
        .send()
        .await
        .map_err(|err| send_error(&err))?;
    require_success(response.status())?;
    let is_event_stream = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/event-stream"));
    if !is_event_stream {
        return Err(SseMcpError::failed("MCP server did not answer with SSE"));
    }
    let mut events = EventStream::new(response);
    loop {
        let Incoming::Event(event) = events.next().await? else {
            continue;
        };
        if event.name == "endpoint" {
            let post_url = resolve_endpoint(url, &event.data)?;
            return Ok((events, post_url));
        }
    }
}

fn resolve_endpoint(registered: &Url, raw: &str) -> Result<Url, SseMcpError> {
    let endpoint = registered
        .join(raw.trim())
        .map_err(|_| SseMcpError::failed("SSE MCP server sent an invalid endpoint"))?;
    let has_credentials = !endpoint.username().is_empty() || endpoint.password().is_some();
    if endpoint.origin() != registered.origin() || has_credentials {
        return Err(SseMcpError::failed(
            "SSE MCP server pointed to an address outside the registered one",
        ));
    }
    Ok(endpoint)
}

async fn read_messages(mut events: EventStream, link: Arc<Link>, replies: Arc<ReplyBook>) {
    let mut answers = JoinSet::new();
    loop {
        let event = match events.next().await {
            Ok(Incoming::Event(event)) => event,
            Ok(Incoming::TooLarge(event)) => {
                replies.refuse_large(&event);
                continue;
            }
            Err(err) => return replies.close(err.to_message()),
        };
        if event.name != "message" {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
            continue;
        };
        if message.get("method").is_none() {
            replies.deliver(message);
        } else if let Some(answer) = answer_server_request(&message) {
            while answers.try_join_next().is_some() {}
            if answers.len() < MAX_PENDING_REQUESTS {
                let link = Arc::clone(&link);
                answers.spawn(async move { link.post(&answer).await });
            }
        }
    }
}

fn answer_server_request(message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    if message["method"] == "ping" {
        return Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
    }
    Some(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": METHOD_NOT_FOUND, "message": "Not supported by this client" }
    }))
}

struct SseEvent {
    name: String,
    data: String,
}

struct LargeEvent {
    head: String,
    tail: String,
}

impl LargeEvent {
    fn name(&self) -> String {
        parse_event(&self.head).map_or_else(String::new, |event| event.name)
    }

    fn outer_fields(&self) -> Map<String, Value> {
        let data = parse_event(&self.head).map_or_else(String::new, |event| event.data);
        let before_payload = ["\"result\"", "\"error\"", "\"params\""]
            .iter()
            .filter_map(|key| data.find(key))
            .min()
            .map(|end| format!("{}}}", data[..end].trim_end().trim_end_matches(',')));
        let tail = self.tail.trim_end();
        let after_payload = ["\"jsonrpc\"", "\"id\"", "\"method\""]
            .iter()
            .filter_map(|key| tail.rfind(key))
            .map(|start| format!("{{{}", &tail[start..]));
        before_payload
            .into_iter()
            .chain(after_payload)
            .filter_map(|object| serde_json::from_str::<Map<String, Value>>(&object).ok())
            .flatten()
            .collect()
    }
}

enum Incoming {
    Event(SseEvent),
    TooLarge(LargeEvent),
}

struct EventStream {
    response: reqwest::Response,
    buffer: Vec<u8>,
    scanned: usize,
    large_head: Option<String>,
}

impl EventStream {
    fn new(response: reqwest::Response) -> Self {
        Self {
            response,
            buffer: Vec::new(),
            scanned: 0,
            large_head: None,
        }
    }

    async fn next(&mut self) -> Result<Incoming, SseMcpError> {
        loop {
            while let Some(block) = self.take_block() {
                if let Some(head) = self.large_head.take() {
                    return Ok(Incoming::TooLarge(LargeEvent { head, tail: block }));
                }
                if block.len() > MAX_MESSAGE_BYTES {
                    return Ok(Incoming::TooLarge(LargeEvent {
                        head: block.clone(),
                        tail: block,
                    }));
                }
                if let Some(event) = parse_event(&block) {
                    return Ok(Incoming::Event(event));
                }
            }
            self.forget_large_event();
            let chunk = self
                .response
                .chunk()
                .await
                .ok()
                .flatten()
                .ok_or_else(|| SseMcpError::failed("SSE MCP server closed the connection"))?;
            self.buffer
                .extend(chunk.iter().copied().filter(|byte| *byte != b'\r'));
        }
    }

    fn forget_large_event(&mut self) {
        if self.large_head.is_none() {
            if self.buffer.len() <= MAX_MESSAGE_BYTES {
                return;
            }
            self.large_head = Some(String::from_utf8_lossy(&self.buffer).into_owned());
        }
        let dropped = self.buffer.len().saturating_sub(LARGE_EVENT_TAIL_BYTES);
        self.buffer.drain(..dropped);
        self.scanned = self.buffer.len().saturating_sub(1);
    }

    fn take_block(&mut self) -> Option<String> {
        let found = self.buffer[self.scanned..]
            .windows(2)
            .position(|pair| pair == b"\n\n");
        let Some(offset) = found else {
            self.scanned = self.buffer.len().saturating_sub(1);
            return None;
        };
        let end = self.scanned + offset + 2;
        self.scanned = 0;
        let block: Vec<u8> = self.buffer.drain(..end).collect();
        Some(String::from_utf8_lossy(&block).into_owned())
    }
}

fn parse_event(block: &str) -> Option<SseEvent> {
    let mut name = "message";
    let mut data = Vec::new();
    for line in block.lines() {
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" if value.is_empty() => name = "message",
            "event" => name = value,
            "data" => data.push(value),
            _ => {}
        }
    }
    (!data.is_empty()).then(|| SseEvent {
        name: name.to_string(),
        data: data.join("\n"),
    })
}
