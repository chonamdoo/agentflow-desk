use std::convert::Infallible;
use std::fmt::Write as _;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::read_bots::SUBAGENT_MAX_SLOTS;
use bytes::Bytes;
use http::header::{ALLOW, AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body as _, Incoming};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};

use crate::auth::tokens_equal;

pub(crate) const ROUTING_SERVER_NAME: &str = "afdesk";
pub(crate) const DELEGATE_SUBAGENTS_TOOL: &str = "delegate_subagents";
pub(crate) const ROOM_ROUTE_TOOL: &str = "room_route";

const MCP_PATH: &str = "/mcp";
const MCP_PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";
const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 8;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(5);
const PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-11-25"];
const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const JSONRPC_PARSE_ERROR: i64 = -32700;
const JSONRPC_INVALID_REQUEST: i64 = -32600;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(10);
const ALREADY_RECORDED: &str =
    "This turn already has a recorded routing decision. Do not call this tool again.";
const TURN_ENDED: &str = "This turn has already ended. The call was not recorded.";
const TURN_NOT_STARTED: &str = "This turn has not started yet. The call was not recorded.";

/// Desk routing tool offered to one agy turn through a per-turn loopback MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutingToolset {
    Subagents { slot_count: usize },
    Room(RoomRouteSpec),
}

/// Room routing choices the `room_route` tool accepts in the current room mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRouteSpec {
    pub handoff_targets: Vec<String>,
    pub allow_complete: bool,
    pub allow_summary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RoutingCall {
    Subagents(Vec<Value>),
    Room(RoomRoute),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoomRoute {
    pub(crate) action: Option<RoomRouteAction>,
    pub(crate) summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RoomRouteAction {
    Handoff { to: String, brief: String },
    Complete,
    AskOwner { reason: String },
}

impl RoomRoute {
    pub(crate) fn display_text(&self) -> &str {
        if let Some(summary) = &self.summary {
            return summary;
        }
        match &self.action {
            Some(RoomRouteAction::Handoff { brief, .. }) => brief,
            Some(RoomRouteAction::AskOwner { reason }) => reason,
            Some(RoomRouteAction::Complete) | None => "",
        }
    }
}

impl RoutingToolset {
    pub(crate) fn tool_name(&self) -> &'static str {
        match self {
            Self::Subagents { .. } => DELEGATE_SUBAGENTS_TOOL,
            Self::Room(_) => ROOM_ROUTE_TOOL,
        }
    }

    fn tool_definition(&self) -> Value {
        match self {
            Self::Subagents { slot_count } => json!({
                "name": DELEGATE_SUBAGENTS_TOOL,
                "description": "Ask AgentFlow to run up to three of the listed sub-agents in parallel. AgentFlow runs them after this turn ends and sends their results back in a new message.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tasks": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": SUBAGENT_MAX_SLOTS,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "slot": {
                                        "type": "integer",
                                        "minimum": 0,
                                        "maximum": slot_count.saturating_sub(1),
                                        "description": "Slot number from the Available Sub-Agents list, written as a JSON integer literal such as 0 (not 0.0).",
                                    },
                                    "task": {
                                        "type": "string",
                                        "minLength": 1,
                                        "description": "Self-contained instruction for that sub-agent.",
                                    },
                                },
                                "required": ["slot", "task"],
                                "additionalProperties": false,
                            },
                        },
                    },
                    "required": ["tasks"],
                    "additionalProperties": false,
                },
            }),
            Self::Room(spec) => {
                let mut properties = Map::new();
                properties.insert(
                    "action".to_string(),
                    json!({ "type": "string", "enum": spec.allowed_actions() }),
                );
                if !spec.handoff_targets.is_empty() {
                    properties.insert(
                        "to".to_string(),
                        json!({
                            "type": "string",
                            "enum": spec.handoff_targets,
                            "description": "Bot id of the invited member to hand off to. Required for handoff.",
                        }),
                    );
                    properties.insert(
                        "brief".to_string(),
                        json!({
                            "type": "string",
                            "description": "Short instruction for that member. Required for handoff.",
                        }),
                    );
                }
                properties.insert(
                    "reason".to_string(),
                    json!({
                        "type": "string",
                        "description": "Why the owner must confirm. Required for ask_owner.",
                    }),
                );
                if spec.allow_summary {
                    properties.insert(
                        "summary".to_string(),
                        json!({
                            "type": "string",
                            "description": "One-line summary of your reply. Required for complete; may be sent alone without action.",
                        }),
                    );
                }
                let mut schema = json!({
                    "type": "object",
                    "properties": properties,
                    "additionalProperties": false,
                });
                if spec.allow_summary {
                    schema["minProperties"] = json!(1);
                } else {
                    schema["required"] = json!(["action"]);
                }
                json!({
                    "name": ROOM_ROUTE_TOOL,
                    "description": "Tell AgentFlow how this group room continues after your reply.",
                    "inputSchema": schema,
                })
            }
        }
    }

    fn validate(&self, arguments: &Value) -> Result<RoutingCall, String> {
        let args = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        match self {
            Self::Subagents { slot_count } => validate_subagent_tasks(args, *slot_count),
            Self::Room(spec) => spec.validate(args).map(RoutingCall::Room),
        }
    }

    fn acknowledgement(&self, call: &RoutingCall) -> String {
        match call {
            RoutingCall::Subagents(tasks) => format!(
                "Accepted {} sub-agent task(s). End your turn now without further output; AgentFlow runs the sub-agents and sends you their results in a new message.",
                tasks.len()
            ),
            RoutingCall::Room(_) => {
                "Recorded. Finish your reply to the room now and do not call this tool again."
                    .to_string()
            }
        }
    }
}

/// Returns the canonical MCP server catalog entry for all per-turn routing tools.
pub fn routing_mcp_catalog_entry() -> Value {
    let subagents = RoutingToolset::Subagents { slot_count: 1 }.tool_definition();
    let room = RoutingToolset::Room(RoomRouteSpec {
        handoff_targets: vec!["member".to_string()],
        allow_complete: true,
        allow_summary: true,
    })
    .tool_definition();
    json!({
        "server": ROUTING_SERVER_NAME,
        "tools": [subagents, room],
    })
}

fn reject_unknown_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match args.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("unknown argument `{key}`")),
        None => Ok(()),
    }
}

fn optional_text(args: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.trim().to_string()).filter(|t| !t.is_empty())),
        Some(_) => Err(format!("`{key}` must be a string")),
    }
}

fn required_text(value: Option<String>, key: &str, action: &str) -> Result<String, String> {
    value.ok_or_else(|| format!("`{key}` is required for {action}"))
}

fn validate_subagent_tasks(
    args: &Map<String, Value>,
    slot_count: usize,
) -> Result<RoutingCall, String> {
    reject_unknown_keys(args, &["tasks"])?;
    let tasks = args
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or_else(|| "`tasks` must be an array".to_string())?;
    if tasks.is_empty() || tasks.len() > SUBAGENT_MAX_SLOTS {
        return Err(format!("`tasks` must hold 1 to {SUBAGENT_MAX_SLOTS} tasks"));
    }
    tasks
        .iter()
        .enumerate()
        .map(|(index, task)| {
            let entry = task
                .as_object()
                .ok_or_else(|| format!("tasks[{index}] must be an object"))?;
            reject_unknown_keys(entry, &["slot", "task"])?;
            let slot = entry
                .get("slot")
                .and_then(Value::as_u64)
                .and_then(|slot| usize::try_from(slot).ok())
                .filter(|slot| *slot < slot_count)
                .ok_or_else(|| {
                    format!(
                        "tasks[{index}].slot must be an integer literal such as 0, below {slot_count}"
                    )
                })?;
            let text = optional_text(entry, "task")?
                .ok_or_else(|| format!("tasks[{index}].task must not be empty"))?;
            Ok(json!({ "slot": slot, "task": text }))
        })
        .collect::<Result<Vec<_>, String>>()
        .map(RoutingCall::Subagents)
}

impl RoomRouteSpec {
    fn allowed_actions(&self) -> Vec<&'static str> {
        let mut actions = Vec::with_capacity(3);
        if !self.handoff_targets.is_empty() {
            actions.push("handoff");
        }
        if self.allow_complete {
            actions.push("complete");
        }
        actions.push("ask_owner");
        actions
    }

    fn validate(&self, args: &Map<String, Value>) -> Result<RoomRoute, String> {
        let mut allowed = vec!["action", "reason"];
        if !self.handoff_targets.is_empty() {
            allowed.extend(["to", "brief"]);
        }
        if self.allow_summary {
            allowed.push("summary");
        }
        reject_unknown_keys(args, &allowed)?;
        let allowed_actions = self.allowed_actions();
        let unknown_target = || {
            format!(
                "`to` must be one of the invited bot ids: {}",
                self.handoff_targets.join(", ")
            )
        };
        let action = match args.get("action") {
            None => None,
            Some(Value::String(name)) if allowed_actions.contains(&name.as_str()) => {
                Some(name.as_str())
            }
            Some(_) => {
                return Err(format!(
                    "`action` must be one of: {}",
                    allowed_actions.join(", ")
                ));
            }
        };
        let to = match args.get("to") {
            None => None,
            Some(Value::String(target)) if self.handoff_targets.contains(target) => {
                Some(target.clone())
            }
            Some(_) => return Err(unknown_target()),
        };
        let brief = optional_text(args, "brief")?;
        let reason = optional_text(args, "reason")?;
        let summary = optional_text(args, "summary")?;
        let action = match action {
            None if summary.is_some() && args.len() == 1 => None,
            None if self.allow_summary => {
                return Err("provide `action`, or `summary` alone".to_string());
            }
            None => return Err("`action` is required".to_string()),
            Some("handoff") => Some(RoomRouteAction::Handoff {
                to: to.ok_or_else(unknown_target)?,
                brief: required_text(brief, "brief", "handoff")?,
            }),
            Some("complete") => {
                required_text(summary.clone(), "summary", "complete")?;
                Some(RoomRouteAction::Complete)
            }
            Some(_) => Some(RoomRouteAction::AskOwner {
                reason: required_text(reason, "reason", "ask_owner")?,
            }),
        };
        Ok(RoomRoute { action, summary })
    }
}

enum DecisionSlot {
    Pending,
    Open(Option<RoutingCall>),
    Closed,
}

#[derive(Clone)]
pub(crate) struct DecisionGate(Arc<RoutingShared>);

impl DecisionGate {
    pub(crate) fn open(&self) {
        let mut decision = self.0.decision.lock().expect("routing decision");
        if matches!(*decision, DecisionSlot::Pending) {
            *decision = DecisionSlot::Open(None);
        }
    }

    pub(crate) fn close_and_take(&self) -> Option<RoutingCall> {
        self.0.close_and_take()
    }
}

struct RoutingShared {
    toolset: RoutingToolset,
    token: String,
    port: u16,
    decision: Mutex<DecisionSlot>,
}

pub(crate) struct RoutingMcpServer {
    shared: Arc<RoutingShared>,
    accept_task: JoinHandle<()>,
}

impl Drop for RoutingMcpServer {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

impl RoutingMcpServer {
    pub(crate) async fn start(toolset: RoutingToolset) -> std::io::Result<Self> {
        let token = random_bearer_token()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(RoutingShared {
            toolset,
            token,
            port,
            decision: Mutex::new(DecisionSlot::Pending),
        });
        let accept_task = tokio::spawn(accept_connections(listener, Arc::clone(&shared)));
        Ok(Self {
            shared,
            accept_task,
        })
    }

    pub(crate) fn acp_server_entry(&self) -> Value {
        json!({
            "type": "http",
            "name": ROUTING_SERVER_NAME,
            "url": format!("http://127.0.0.1:{}{MCP_PATH}", self.shared.port),
            "headers": [
                { "name": "Authorization", "value": format!("Bearer {}", self.shared.token) }
            ],
        })
    }

    pub(crate) fn tool_name(&self) -> &'static str {
        self.shared.toolset.tool_name()
    }

    pub(crate) fn decision_gate(&self) -> DecisionGate {
        DecisionGate(Arc::clone(&self.shared))
    }

    pub(crate) fn close_and_take(&self) -> Option<RoutingCall> {
        self.shared.close_and_take()
    }
}

fn random_bearer_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

async fn accept_connections(listener: TcpListener, shared: Arc<RoutingShared>) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    continue;
                };
                if connections.len() >= MAX_CONNECTIONS {
                    continue;
                }
                let shared = Arc::clone(&shared);
                connections.spawn(async move {
                    let service = hyper::service::service_fn(move |request| {
                        handle_request(request, Arc::clone(&shared))
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEADER_READ_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

pub(crate) fn is_routing_tool_call(tool_call: &Value, tool_name: &str) -> bool {
    let Some(meta) = tool_call.get("_meta") else {
        return false;
    };
    meta.get("is_mcp_tool_call").and_then(Value::as_bool) == Some(true)
        && meta.pointer("/mcp/server").and_then(Value::as_str) == Some(ROUTING_SERVER_NAME)
        && meta.pointer("/mcp/tool").and_then(Value::as_str) == Some(tool_name)
}

type RoutingResponse = Response<Full<Bytes>>;

async fn handle_request(
    request: Request<Incoming>,
    shared: Arc<RoutingShared>,
) -> Result<RoutingResponse, Infallible> {
    if let Err(status) = admit_request(&request, &shared) {
        if status != StatusCode::PAYLOAD_TOO_LARGE {
            discard_body(request.into_body()).await;
        }
        let mut rejection = status_response(status);
        if status == StatusCode::METHOD_NOT_ALLOWED {
            rejection
                .headers_mut()
                .insert(ALLOW, http::HeaderValue::from_static("POST"));
        }
        return Ok(rejection);
    }
    let limited = Limited::new(request.into_body(), MAX_REQUEST_BODY_BYTES).collect();
    let body = match tokio::time::timeout(BODY_READ_TIMEOUT, limited).await {
        Err(_) => return Ok(status_response(StatusCode::REQUEST_TIMEOUT)),
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(err)) if err.downcast_ref::<LengthLimitError>().is_some() => {
            return Ok(status_response(StatusCode::PAYLOAD_TOO_LARGE));
        }
        Ok(Err(_)) => return Ok(status_response(StatusCode::BAD_REQUEST)),
    };
    Ok(shared.respond(&body))
}

async fn discard_body(body: Incoming) {
    let mut limited = Limited::new(body, MAX_REQUEST_BODY_BYTES);
    let drain = async { while let Some(Ok(_)) = limited.frame().await {} };
    let _ = tokio::time::timeout(BODY_READ_TIMEOUT, drain).await;
}

fn is_loopback_host(host: &str, port: u16) -> bool {
    let Some((name, host_port)) = host.rsplit_once(':') else {
        return false;
    };
    host_port.parse::<u16>() == Ok(port)
        && (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
}

fn admit_request(request: &Request<Incoming>, shared: &RoutingShared) -> Result<(), StatusCode> {
    if request.uri().path() != MCP_PATH {
        return Err(StatusCode::NOT_FOUND);
    }
    let headers = request.headers();
    let mut hosts = headers.get_all(HOST).iter();
    let host = hosts.next().and_then(|value| value.to_str().ok());
    let single_loopback_host =
        hosts.next().is_none() && host.is_some_and(|host| is_loopback_host(host, shared.port));
    if !single_loopback_host || headers.contains_key(ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if !bearer.is_some_and(|candidate| tokens_equal(candidate, &shared.token)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if request.method() != Method::POST {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    let unsupported_version = headers
        .get(MCP_PROTOCOL_VERSION_HEADER)
        .is_some_and(|value| {
            !value
                .to_str()
                .is_ok_and(|version| PROTOCOL_VERSIONS.contains(&version))
        });
    if unsupported_version {
        return Err(StatusCode::BAD_REQUEST);
    }
    if request.body().size_hint().lower() > MAX_REQUEST_BODY_BYTES as u64 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(())
}

fn status_response(status: StatusCode) -> RoutingResponse {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = status;
    response
}

fn json_response(status: StatusCode, body: &Value) -> RoutingResponse {
    let mut response = Response::new(Full::new(Bytes::from(body.to_string())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    response
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn invalid_request() -> RoutingResponse {
    json_response(
        StatusCode::BAD_REQUEST,
        &rpc_error(
            Value::Null,
            JSONRPC_INVALID_REQUEST,
            "Expected one JSON-RPC 2.0 message",
        ),
    )
}

fn tool_result(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn is_request_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn is_valid_response(message: &Map<String, Value>) -> bool {
    match (message.get("result"), message.get("error")) {
        (Some(result), None) => result.is_object() && message.get("id").is_some_and(is_request_id),
        (None, Some(Value::Object(error))) => {
            error
                .get("code")
                .is_some_and(|code| code.is_i64() || code.is_u64())
                && error.get("message").is_some_and(Value::is_string)
                && message
                    .get("id")
                    .is_none_or(|id| id.is_null() || is_request_id(id))
        }
        _ => false,
    }
}

impl RoutingShared {
    fn close_and_take(&self) -> Option<RoutingCall> {
        let mut decision = self.decision.lock().expect("routing decision");
        match std::mem::replace(&mut *decision, DecisionSlot::Closed) {
            DecisionSlot::Open(call) => call,
            DecisionSlot::Pending | DecisionSlot::Closed => None,
        }
    }

    fn respond(&self, body: &[u8]) -> RoutingResponse {
        let Ok(message) = serde_json::from_slice::<Value>(body) else {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(Value::Null, JSONRPC_PARSE_ERROR, "Parse error"),
            );
        };
        let Some(message) = message
            .as_object()
            .filter(|object| object.get("jsonrpc").and_then(Value::as_str) == Some("2.0"))
        else {
            return invalid_request();
        };
        let Some(method) = message.get("method") else {
            return if is_valid_response(message) {
                status_response(StatusCode::ACCEPTED)
            } else {
                invalid_request()
            };
        };
        let Some(method) = method.as_str() else {
            return invalid_request();
        };
        let params = message.get("params");
        if params.is_some_and(|params| !params.is_object()) {
            return invalid_request();
        }
        let Some(id) = message.get("id") else {
            return status_response(StatusCode::ACCEPTED);
        };
        if !is_request_id(id) {
            return invalid_request();
        }
        let params = params.unwrap_or(&Value::Null);
        let reply = match self.dispatch(method, params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, text)) => rpc_error(id.clone(), code, &text),
        };
        json_response(StatusCode::OK, &reply)
    }

    fn dispatch(&self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.initialize_result(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": [self.toolset.tool_definition()] })),
            "tools/call" => self.call_tool(params),
            other => Err((
                JSONRPC_METHOD_NOT_FOUND,
                format!("Method not found: {other}"),
            )),
        }
    }

    fn initialize_result(&self, params: &Value) -> Value {
        let requested = params.get("protocolVersion").and_then(Value::as_str);
        let version = requested
            .filter(|version| PROTOCOL_VERSIONS.contains(version))
            .unwrap_or(LATEST_PROTOCOL_VERSION);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": {
                "name": ROUTING_SERVER_NAME,
                "title": "AgentFlow Desk routing",
                "version": env!("CARGO_PKG_VERSION"),
            },
        })
    }

    fn call_tool(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name != self.toolset.tool_name() {
            return Err((JSONRPC_INVALID_PARAMS, format!("Unknown tool: {name}")));
        }
        let call = match self
            .toolset
            .validate(params.get("arguments").unwrap_or(&Value::Null))
        {
            Ok(call) => call,
            Err(problem) => return Ok(tool_result(&problem, true)),
        };
        let mut decision = self.decision.lock().expect("routing decision");
        match &mut *decision {
            DecisionSlot::Pending => Ok(tool_result(TURN_NOT_STARTED, true)),
            DecisionSlot::Closed => Ok(tool_result(TURN_ENDED, true)),
            DecisionSlot::Open(Some(_)) => Ok(tool_result(ALREADY_RECORDED, true)),
            DecisionSlot::Open(slot) => {
                let acknowledgement = self.toolset.acknowledgement(&call);
                *slot = Some(call);
                Ok(tool_result(&acknowledgement, false))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    const READ_DEADLINE: Duration = Duration::from_secs(2);

    fn room_spec(pipeline: bool) -> RoutingToolset {
        RoutingToolset::Room(RoomRouteSpec {
            handoff_targets: vec!["bot-b".to_string()],
            allow_complete: pipeline,
            allow_summary: pipeline,
        })
    }

    async fn send(
        server: &RoutingMcpServer,
        headers: &[(&str, String)],
        method: &str,
        content_length: usize,
        body: &str,
    ) -> (u16, Value) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, server.shared.port))
            .await
            .expect("connect");
        let mut head = format!(
            "{method} {MCP_PATH} HTTP/1.1\r\nConnection: close\r\nContent-Length: {content_length}\r\n"
        );
        for (name, value) in headers {
            let _ = write!(head, "{name}: {value}\r\n");
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).await.expect("write head");
        stream.write_all(body.as_bytes()).await.expect("write body");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.expect("read response");
        let text = String::from_utf8_lossy(&raw);
        let status = text
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        let payload = text
            .split_once("\r\n\r\n")
            .and_then(|(_, rest)| serde_json::from_str(rest).ok())
            .unwrap_or(Value::Null);
        (status, payload)
    }

    async fn post(
        server: &RoutingMcpServer,
        headers: &[(&str, String)],
        method: &str,
        body: &str,
    ) -> (u16, Value) {
        send(server, headers, method, body.len(), body).await
    }

    fn valid_headers(server: &RoutingMcpServer) -> Vec<(&'static str, String)> {
        vec![
            ("Host", format!("127.0.0.1:{}", server.shared.port)),
            ("Authorization", format!("Bearer {}", server.shared.token)),
            ("Content-Type", "application/json".to_string()),
        ]
    }

    fn call_body(name: &str, arguments: &Value) -> String {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        })
        .to_string()
    }

    async fn call(server: &RoutingMcpServer, arguments: &Value) -> Value {
        let body = call_body(server.tool_name(), arguments);
        let (status, reply) = post(server, &valid_headers(server), "POST", &body).await;
        assert_eq!(status, 200, "{reply}");
        reply
    }

    async fn closed_by_server(stream: &mut TcpStream) -> bool {
        let mut buf = [0u8; 64];
        matches!(
            tokio::time::timeout(READ_DEADLINE, stream.read(&mut buf)).await,
            Ok(Ok(0) | Err(_))
        )
    }

    #[tokio::test]
    async fn rejects_requests_without_the_turn_token_or_from_a_foreign_origin() {
        let server = RoutingMcpServer::start(RoutingToolset::Subagents { slot_count: 2 })
            .await
            .expect("start");
        let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let good = valid_headers(&server);

        let mut no_token = good.clone();
        no_token.retain(|(name, _)| *name != "Authorization");
        assert_eq!(post(&server, &no_token, "POST", list).await.0, 401);

        let mut wrong_token = good.clone();
        wrong_token[1].1 = "Bearer not-the-token".to_string();
        assert_eq!(post(&server, &wrong_token, "POST", list).await.0, 401);

        let mut foreign_host = good.clone();
        foreign_host[0].1 = format!("attacker.example:{}", server.shared.port);
        assert_eq!(post(&server, &foreign_host, "POST", list).await.0, 403);

        let mut second_host = good.clone();
        second_host.push(("Host", "attacker.example".to_string()));
        assert_eq!(post(&server, &second_host, "POST", list).await.0, 403);

        let mut with_origin = good.clone();
        with_origin.push(("Origin", "http://attacker.example".to_string()));
        assert_eq!(post(&server, &with_origin, "POST", list).await.0, 403);

        let mut old_protocol = good.clone();
        old_protocol.push(("MCP-Protocol-Version", "2024-11-05".to_string()));
        assert_eq!(post(&server, &old_protocol, "POST", list).await.0, 400);

        assert_eq!(post(&server, &good, "GET", "").await.0, 405);
        let declared_oversize = MAX_REQUEST_BODY_BYTES + 1;
        assert_eq!(
            send(&server, &good, "POST", declared_oversize, "").await.0,
            413
        );
        assert_eq!(server.close_and_take(), None);

        let mut current_protocol = good.clone();
        current_protocol.push(("MCP-Protocol-Version", "2025-06-18".to_string()));
        let (status, listed) = post(&server, &current_protocol, "POST", list).await;
        assert_eq!(status, 200);
        assert_eq!(
            listed["result"]["tools"][0]["name"],
            DELEGATE_SUBAGENTS_TOOL
        );
    }

    #[tokio::test]
    async fn handshake_negotiates_versions_and_validates_jsonrpc_shape() {
        let server = RoutingMcpServer::start(room_spec(true))
            .await
            .expect("start");
        let headers = valid_headers(&server);
        let init = |version: &str| {
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":version,"capabilities":{},"clientInfo":{"name":"agy","version":"1"}}}).to_string()
        };
        let (status, known) = post(&server, &headers, "POST", &init("2025-06-18")).await;
        assert_eq!(status, 200);
        assert_eq!(known["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(known["result"]["serverInfo"]["name"], ROUTING_SERVER_NAME);
        for unsupported in ["2025-03-26", "2024-11-05", "2099-01-01"] {
            let (_, reply) = post(&server, &headers, "POST", &init(unsupported)).await;
            assert_eq!(
                reply["result"]["protocolVersion"], LATEST_PROTOCOL_VERSION,
                "{unsupported}"
            );
        }
        let notification = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(post(&server, &headers, "POST", notification).await.0, 202);
        for response in [
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
            r#"{"jsonrpc":"2.0","error":{"code":-32700,"message":"Parse error"}}"#,
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#,
        ] {
            assert_eq!(
                post(&server, &headers, "POST", response).await.0,
                202,
                "{response}"
            );
        }
        let (_, missing) = post(
            &server,
            &headers,
            "POST",
            r#"{"jsonrpc":"2.0","id":9,"method":"resources/list"}"#,
        )
        .await;
        assert_eq!(missing["error"]["code"], JSONRPC_METHOD_NOT_FOUND);
        let route = json!({ "summary": "s" });
        for malformed in [
            "[]".to_string(),
            r#"{"id":1,"method":"tools/list"}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":true,"method":"tools/list"}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":1.5,"method":"tools/list"}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":3,"method":"ping","params":5}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":true,"result":{}}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":4,"result":{},"error":{"code":1,"message":"x"}}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":4,"error":{}}"#.to_string(),
            r#"{"jsonrpc":"2.0","result":{}}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":5,"result":7}"#.to_string(),
            json!({ "id": 2, "method": "tools/call", "params": { "name": ROOM_ROUTE_TOOL, "arguments": route } })
                .to_string(),
        ] {
            let (status, reply) = post(&server, &headers, "POST", &malformed).await;
            assert_eq!(status, 400, "{malformed}");
            assert_eq!(reply["error"]["code"], JSONRPC_INVALID_REQUEST, "{malformed}");
        }
        assert_eq!(server.close_and_take(), None);
    }

    #[tokio::test]
    async fn delegation_records_the_first_valid_call_until_the_turn_closes() {
        let server = RoutingMcpServer::start(RoutingToolset::Subagents { slot_count: 2 })
            .await
            .expect("start");
        let first = json!({ "tasks": [{ "slot": 1, "task": " 로그 조사 " }, { "slot": 0, "task": "검증" }] });
        let early = call(&server, &first).await;
        assert_eq!(early["result"]["isError"], true, "{early}");
        server.decision_gate().open();

        for bad in [
            json!({ "tasks": [] }),
            json!({ "tasks": [{ "slot": 2, "task": "out of range" }] }),
            json!({ "tasks": [{ "slot": 0, "task": "   " }] }),
            json!({ "tasks": [{ "slot": 0, "task": "a" }, { "slot": 1, "task": "b" }, { "slot": 0, "task": "c" }, { "slot": 1, "task": "d" }] }),
            json!({ "tasks": [{ "slot": 0, "task": "a" }], "extra": true }),
            json!({ "tasks": [{ "slot": 1.0, "task": "decimal notation" }] }),
            json!({ "tasks": [{ "slot": 0.5, "task": "fraction" }] }),
            json!({ "tasks": [{ "slot": "0", "task": "string slot" }] }),
            json!({ "tasks": [{ "slot": -1, "task": "negative" }] }),
        ] {
            let reply = call(&server, &bad).await;
            assert_eq!(reply["result"]["isError"], true, "{bad} -> {reply}");
        }

        let body = call_body("other_tool", &json!({}));
        let (_, unknown) = post(&server, &valid_headers(&server), "POST", &body).await;
        assert_eq!(unknown["error"]["code"], JSONRPC_INVALID_PARAMS);

        let accepted = call(&server, &first).await;
        assert_eq!(accepted["result"]["isError"], false, "{accepted}");
        let second = json!({ "tasks": [{ "slot": 0, "task": "다시" }] });
        let repeated = call(&server, &second).await;
        assert_eq!(repeated["result"]["isError"], true);
        assert_eq!(
            server.close_and_take(),
            Some(RoutingCall::Subagents(vec![
                json!({ "slot": 1, "task": "로그 조사" }),
                json!({ "slot": 0, "task": "검증" }),
            ]))
        );

        let late = call(&server, &second).await;
        assert_eq!(late["result"]["isError"], true, "{late}");
        assert_eq!(server.close_and_take(), None);
    }

    #[tokio::test]
    async fn room_route_requires_the_fields_each_action_needs() {
        let coordinator = RoutingMcpServer::start(room_spec(false))
            .await
            .expect("start");
        coordinator.decision_gate().open();
        for bad in [
            json!({ "action": "complete", "summary": "x" }),
            json!({ "summary": "only a summary" }),
            json!({ "action": "handoff", "to": "bot-self", "brief": "b" }),
            json!({ "action": "handoff", "to": "bot-b" }),
            json!({ "action": "ask_owner" }),
            json!({ "action": "ask_owner", "reason": "r", "brief": 5 }),
            json!({ "action": "ask_owner", "reason": "r", "to": "bot-x" }),
            json!({ "action": "ask_owner", "reason": "r", "to": " " }),
            json!({ "action": " handoff", "to": "bot-b", "brief": "b" }),
            json!({ "action": null, "reason": "r" }),
            json!({}),
        ] {
            let reply = call(&coordinator, &bad).await;
            assert_eq!(reply["result"]["isError"], true, "{bad} -> {reply}");
        }
        let handoff = json!({ "action": "handoff", "to": "bot-b", "brief": "검토 부탁" });
        let ok = call(&coordinator, &handoff).await;
        assert_eq!(ok["result"]["isError"], false, "{ok}");
        assert_eq!(
            coordinator.close_and_take(),
            Some(RoutingCall::Room(RoomRoute {
                action: Some(RoomRouteAction::Handoff {
                    to: "bot-b".to_string(),
                    brief: "검토 부탁".to_string(),
                }),
                summary: None,
            }))
        );

        let cases = [
            (
                json!({ "summary": "한 줄 요약" }),
                RoomRoute {
                    action: None,
                    summary: Some("한 줄 요약".to_string()),
                },
            ),
            (
                json!({ "action": "complete", "summary": "마무리" }),
                RoomRoute {
                    action: Some(RoomRouteAction::Complete),
                    summary: Some("마무리".to_string()),
                },
            ),
            (
                json!({ "action": "ask_owner", "reason": "배포 승인 필요" }),
                RoomRoute {
                    action: Some(RoomRouteAction::AskOwner {
                        reason: "배포 승인 필요".to_string(),
                    }),
                    summary: None,
                },
            ),
        ];
        for (arguments, expected) in cases {
            let pipeline = RoutingMcpServer::start(room_spec(true))
                .await
                .expect("start");
            pipeline.decision_gate().open();
            for bad in [
                json!({}),
                json!({ "action": "complete" }),
                json!({ "action": null, "summary": "s" }),
                json!({ "action": "", "summary": "s" }),
                json!({ "to": "bot-b", "brief": "b", "summary": "s" }),
                json!({ "reason": "r", "summary": "s" }),
            ] {
                let reply = call(&pipeline, &bad).await;
                assert_eq!(reply["result"]["isError"], true, "{bad} -> {reply}");
            }
            let ok = call(&pipeline, &arguments).await;
            assert_eq!(ok["result"]["isError"], false, "{ok}");
            let recorded = pipeline.close_and_take();
            assert_eq!(recorded, Some(RoutingCall::Room(expected.clone())));
            assert!(!expected.display_text().is_empty(), "{expected:?}");
        }
    }

    #[tokio::test]
    async fn caps_connections_and_closes_them_with_the_turn() {
        let server = RoutingMcpServer::start(RoutingToolset::Subagents { slot_count: 1 })
            .await
            .expect("start");
        let other = RoutingMcpServer::start(RoutingToolset::Subagents { slot_count: 1 })
            .await
            .expect("start");
        let port = server.shared.port;
        let mut idle = Vec::with_capacity(MAX_CONNECTIONS);
        for _ in 0..MAX_CONNECTIONS {
            idle.push(
                TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                    .await
                    .expect("connect"),
            );
        }
        let mut overflow = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("connect");
        assert!(closed_by_server(&mut overflow).await);

        drop(server);
        for stream in &mut idle {
            assert!(closed_by_server(stream).await);
        }
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
        let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        assert_eq!(
            post(&other, &valid_headers(&other), "POST", list).await.0,
            200
        );
    }
}
