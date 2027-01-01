use std::collections::HashMap;
use std::convert::Infallible;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use http::header::ALLOW;
use http::{HeaderValue, Method, Request, StatusCode};
use hyper::body::Incoming;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use url::Url;
use uuid::Uuid;

use crate::direct_api::sse_mcp::{MAX_MESSAGE_BYTES, SseMcpClient, SseMcpError};
use crate::mcp_http::{
    MCP_PATH, McpResponse, accept_connections, admit_loopback_caller, read_request_body,
    status_response,
};
use crate::providers::{ExternalMcpHttpKind, ExternalMcpServer, ExternalMcpTransport};
use crate::readonly_brief_mcp::{json_response, random_bearer_token, rpc_error};

pub const UNSHIP_TRIGGER: &str = "Remove mcp_sse_relay.rs, its relay_sse_servers call in mcp_marketplace_runtime.rs and McpSseSupport::ServerRelay once every provider CLI connects to SSE MCP servers natively. Behavior after removal must equal AFDESK_B_OFF=1.";
pub const MAX_RELAY_SESSIONS: usize = 4;
const SESSION_HEADER: &str = "mcp-session-id";
const UPSTREAM_FAILED: i64 = -32000;
const INVALID_REQUEST: i64 = -32600;

struct Session {
    upstream: SseMcpClient,
    _slot: OwnedSemaphorePermit,
}

struct RelayShared {
    port: u16,
    token: String,
    upstream_url: Url,
    upstream_headers: Vec<(String, String)>,
    secrets: Vec<String>,
    slots: Arc<Semaphore>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}

pub struct SseMcpRelay {
    shared: Arc<RelayShared>,
    accept_task: JoinHandle<()>,
}

impl std::fmt::Debug for SseMcpRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseMcpRelay")
            .field("port", &self.shared.port)
            .finish_non_exhaustive()
    }
}

impl Drop for SseMcpRelay {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

impl SseMcpRelay {
    async fn start(
        upstream_url: Url,
        upstream_headers: Vec<(String, String)>,
        secrets: Vec<String>,
    ) -> std::io::Result<Self> {
        let token = random_bearer_token()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let shared = Arc::new(RelayShared {
            port: listener.local_addr()?.port(),
            token,
            upstream_url,
            upstream_headers,
            secrets,
            slots: Arc::new(Semaphore::new(MAX_RELAY_SESSIONS)),
            sessions: Mutex::new(HashMap::new()),
        });
        let accept_task = tokio::spawn(accept_connections(
            listener,
            Arc::clone(&shared),
            handle_request,
        ));
        Ok(Self {
            shared,
            accept_task,
        })
    }

    fn local_transport(&self) -> ExternalMcpTransport {
        ExternalMcpTransport::Http {
            transport_kind: ExternalMcpHttpKind::StreamableHttp,
            url: format!("http://127.0.0.1:{}{MCP_PATH}", self.shared.port),
            headers: [(
                "Authorization".to_string(),
                format!("Bearer {}", self.shared.token),
            )]
            .into(),
            secret_header_keys: vec!["Authorization".to_string()],
        }
    }
}

pub async fn relay_sse_servers(servers: &mut [ExternalMcpServer]) -> Vec<SseMcpRelay> {
    let mut relays = Vec::new();
    for server in servers {
        let ExternalMcpTransport::Http {
            transport_kind: ExternalMcpHttpKind::Sse,
            url,
            headers,
            ..
        } = &server.transport
        else {
            continue;
        };
        let Ok(upstream_url) = Url::parse(url) else {
            continue;
        };
        let upstream_headers = headers.clone().into_iter().collect();
        let secrets = crate::mcp_marketplace_runtime::collect_external_mcp_secret_values(
            std::slice::from_ref(server),
        );
        match SseMcpRelay::start(upstream_url, upstream_headers, secrets).await {
            Ok(relay) => {
                server.transport = relay.local_transport();
                relays.push(relay);
            }
            Err(err) => eprintln!("SSE MCP relay for {} failed: {err}", server.install_id),
        }
    }
    relays
}

async fn handle_request(
    request: Request<Incoming>,
    shared: Arc<RelayShared>,
) -> Result<McpResponse, Infallible> {
    if let Err(status) = admit_loopback_caller(&request, shared.port, &shared.token) {
        return Ok(status_response(status));
    }
    let session_id = request
        .headers()
        .get(SESSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string);
    if request.method() == Method::DELETE {
        return Ok(shared.end_session(session_id.as_deref()));
    }
    if request.method() != Method::POST {
        let mut response = status_response(StatusCode::METHOD_NOT_ALLOWED);
        response
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("POST, DELETE"));
        return Ok(response);
    }
    Ok(match read_request_body(request, MAX_MESSAGE_BYTES).await {
        Ok(body) => shared.respond(session_id.as_deref(), &body).await,
        Err(status) => status_response(status),
    })
}

impl RelayShared {
    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn end_session(&self, session_id: Option<&str>) -> McpResponse {
        let ended = session_id.and_then(|id| self.sessions().remove(id));
        status_response(if ended.is_some() {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::NOT_FOUND
        })
    }

    async fn respond(&self, session_id: Option<&str>, body: &[u8]) -> McpResponse {
        let Some(message) = serde_json::from_slice::<Value>(body)
            .ok()
            .filter(|message| message["jsonrpc"] == "2.0")
        else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(
                    Value::Null,
                    INVALID_REQUEST,
                    "Expected one JSON-RPC 2.0 message",
                ),
            );
        };
        let id = message.get("id").filter(|id| !id.is_null());
        if message["method"] == "initialize"
            && let Some(id) = id
        {
            return self
                .open_session(&message)
                .await
                .unwrap_or_else(|err| upstream_error(id, &err));
        }
        let Some(session_id) = session_id else {
            return status_response(StatusCode::BAD_REQUEST);
        };
        self.forget_closed_sessions();
        let Some(session) = self.sessions().get(session_id).cloned() else {
            return status_response(StatusCode::NOT_FOUND);
        };
        match id.filter(|_| message.get("method").is_some()) {
            Some(id) => match session.upstream.request(&message).await {
                Ok(reply) => json_response(StatusCode::OK, &self.without_secrets(reply)),
                Err(err) => upstream_error(id, &err),
            },
            None => match session.upstream.notify(&message).await {
                Ok(()) => status_response(StatusCode::ACCEPTED),
                Err(_) => status_response(StatusCode::BAD_GATEWAY),
            },
        }
    }

    fn forget_closed_sessions(&self) {
        self.sessions()
            .retain(|_, session| !session.upstream.is_closed());
    }

    async fn open_session(&self, initialize: &Value) -> Result<McpResponse, SseMcpError> {
        self.forget_closed_sessions();
        let slot = Arc::clone(&self.slots).try_acquire_owned().map_err(|_| {
            SseMcpError::Failed(format!(
                "This turn already has {MAX_RELAY_SESSIONS} connections to the SSE MCP server"
            ))
        })?;
        let upstream = SseMcpClient::connect(&self.upstream_url, &self.upstream_headers).await?;
        let reply = upstream
            .request(&without_client_capabilities(initialize))
            .await?;
        let mut response = json_response(StatusCode::OK, &self.without_secrets(reply));
        let session_id = Uuid::new_v4().simple().to_string();
        if let Ok(value) = HeaderValue::from_str(&session_id) {
            response.headers_mut().insert(SESSION_HEADER, value);
        }
        let session = Session {
            upstream,
            _slot: slot,
        };
        self.sessions().insert(session_id, Arc::new(session));
        Ok(response)
    }

    fn without_secrets(&self, mut reply: Value) -> Value {
        let Some(fields) = reply.as_object_mut() else {
            return reply;
        };
        let envelope = ["jsonrpc", "id"].map(|name| fields.remove_entry(name));
        mask_secrets(&mut reply, &self.secrets);
        if let Some(fields) = reply.as_object_mut() {
            fields.extend(envelope.into_iter().flatten());
        }
        reply
    }
}

fn upstream_error(id: &Value, err: &SseMcpError) -> McpResponse {
    json_response(
        StatusCode::OK,
        &rpc_error(id.clone(), UPSTREAM_FAILED, &err.to_message()),
    )
}

fn without_client_capabilities(initialize: &Value) -> Value {
    let mut message = initialize.clone();
    if let Some(params) = message.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("capabilities".to_string(), json!({}));
    }
    message
}

fn mask_secrets(value: &mut Value, secrets: &[String]) {
    match value {
        Value::String(text) => {
            *text = crate::mcp_marketplace_runtime::redact_exact_secrets(text, secrets);
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| mask_secrets(item, secrets)),
        Value::Object(fields) => {
            *fields = std::mem::take(fields)
                .into_iter()
                .map(|(name, mut field)| {
                    mask_secrets(&mut field, secrets);
                    let name = crate::mcp_marketplace_runtime::redact_exact_secrets(&name, secrets);
                    (name, field)
                })
                .collect();
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}
