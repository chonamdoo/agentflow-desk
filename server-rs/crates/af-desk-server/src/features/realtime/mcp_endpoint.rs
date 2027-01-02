use std::collections::BTreeMap;
use std::sync::Arc;

use af_desk_db::DbError;
use af_desk_db::bot_policy::{
    ActionClass, ActionTarget, AutonomyLevel, BotState, DecisionEffect, GENERAL_APPROVAL_TTL_SEC,
    PolicySnapshot, RegisteredTool, TargetKind, ToolEnvelopeV1, ToolRoute, decide,
};
use af_desk_db::rusqlite::OptionalExtension;
use af_desk_db::write_bots::{CreateBotApprovalBoundInput, QA_MOBILE_ACTION_ID_PREFIX};
use af_redact::{INVALID_IMAGE_MARKER, PngImageBlock, PngRejection, redact_sensitive_text};
use bytes::Bytes;
use http::header::{ALLOW, AUTHORIZATION};
use http::{HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::computer_use::protocol::ComputerActionRequest;
use crate::computer_use::{ComputerRouteError, compute_action_payload_sha256};
use crate::event_hub::sync_db_events_and_notify;
pub use crate::mcp_caller::{McpCaller, redact_mcp_output};
use crate::qa_browser::{QaError, mobile};
use crate::routes_batch1::run_db;
use crate::routes_batch4::Batch4HttpContext;
use crate::routes_wave0::json_response_opts;

pub const MCP_SERVER_NAME: &str = "agentflow-desk-mcp";
const MCP_VERSION_2025: &str = "2025-11-25";
const MCP_VERSION_2026: &str = "2026-07-28";
const SUPPORTED_MCP_VERSIONS: &[&str] = &[
    "2024-11-05",
    "2025-03-26",
    "2025-06-18",
    MCP_VERSION_2025,
    MCP_VERSION_2026,
];

fn computer_click_mcp_schema() -> Value {
    let mut schema = af_desk_db::tool_schema::computer_click_input_schema();
    schema["properties"]["botId"] = json!({ "type": "string" });
    schema["properties"]["approvalId"] = json!({ "type": "string" });
    schema["required"] = json!(["botId", "bundleId"]);
    schema
}

/// Returns the canonical `tools/list` payload exposed by `agentflow-desk-mcp`.
pub fn mcp_tools_list_payload() -> Value {
    let mut tools = vec![
        json!({
            "name": "desk_snapshot",
            "description": "Read desk head seq and summary",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "desk_projects_list",
            "description": "List active projects",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "desk_sessions_list",
            "description": "List active sessions",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "desk_bots_list",
            "description": "List bots",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "desk_bots_estop",
            "description": "Get or toggle emergency stop",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean" },
                    "active": { "type": "boolean" },
                    "estop": { "type": "boolean" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "desk_inbox_list",
            "description": "List inbox items",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
    ];
    if !crate::mcp_schema_compat::is_class_b_off() {
        tools.push(crate::self_improvement::harness_issue_descriptor());
    }
    tools.extend(crate::work_items::mcp_work_item_tool_descriptors());
    let extra = json!([
        {
            "name": "desk_bots_memory_pack",
            "description": "Build deterministic active memory pack for a bot",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "tokenCap": { "type": "integer", "minimum": 0 }
                },
                "required": ["botId"]
            }
        },
        {
            "name": "desk_bots_skills_list",
            "description": "List pinned skills metadata for a bot",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" }
                },
                "required": ["botId"]
            }
        },
        {
            "name": "computer_list_apps",
            "description": "List running desktop applications through bot policy gate",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId"]
            }
        },
        {
            "name": "computer_list_windows",
            "description": "List open desktop windows through bot policy gate",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId"]
            }
        },
        {
            "name": "computer_get_app_state",
            "description": "Inspect accessibility tree and optional window capture for an app",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                    "maxDepth": { "type": "integer", "minimum": 1 },
                    "includeScreenshot": { "type": "boolean" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId", "bundleId"]
            }
        },
        {
            "name": "computer_click",
            "description": "Click a refId or coordinates. For background control use only bundleId, windowId and backgroundButton (exact unique button title), plus botId and approvalId as needed. Never retry by coordinates if background input fails or is unverified.",
            "inputSchema": computer_click_mcp_schema()
        },
        {
            "name": "computer_set_value",
            "description": "Set an accessibility element value in a target app",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                    "refId": { "type": "string" },
                    "value": { "type": "string" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId", "bundleId", "refId", "value"]
            }
        },
        {
            "name": "computer_type_text",
            "description": "Type text into a target app",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                    "text": { "type": "string" },
                    "restorePreviousApp": { "type": "boolean" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId", "bundleId", "text"]
            }
        },
        {
            "name": "computer_press_key",
            "description": "Press a key or shortcut in a target app",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                    "key": { "type": "string" },
                    "modifiers": { "type": "array", "items": { "type": "string" } },
                    "allowSystemShortcut": { "type": "boolean" },
                    "restorePreviousApp": { "type": "boolean" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId", "bundleId", "key"]
            }
        },
        {
            "name": "computer_scroll",
            "description": "Scroll within a target app window",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "windowId": { "type": "integer", "minimum": 1, "maximum": 4294967295u64 },
                    "refId": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "deltaX": { "type": "number" },
                    "deltaY": { "type": "number" },
                    "restorePreviousApp": { "type": "boolean" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId", "bundleId", "deltaX", "deltaY"]
            }
        },
        {
            "name": "computer_activate_app",
            "description": "Activate a desktop application by bundle identifier",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "botId": { "type": "string" },
                    "bundleId": { "type": "string" },
                    "approvalId": { "type": "string" }
                },
                "required": ["botId", "bundleId"]
            }
        },
        {
            "name": "qa_mobile_devices",
            "description": "List available Android emulators and iOS simulators sorted with running devices first",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "qa_mobile_screenshot",
            "description": "Capture a PNG screenshot from a running Android emulator or iOS simulator",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "platform": { "type": "string", "enum": ["android", "ios"] },
                    "id": { "type": "string" },
                    "botId": { "type": "string" }
                },
                "required": ["platform", "id"]
            }
        },
        {
            "name": "qa_mobile_boot",
            "description": "Boot an Android AVD emulator or iOS simulator through bot policy gate",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "platform": { "type": "string", "enum": ["android", "ios"] },
                    "id": { "type": "string" },
                    "botId": { "type": "string" },
                    "approvalId": { "type": "string" }
                },
                "required": ["platform", "id"]
            }
        }
    ]);
    if let Value::Array(rest) = extra {
        tools.extend(rest);
    }
    json!({ "tools": tools })
}

fn jsonrpc_err(
    id: Value,
    status: StatusCode,
    code: i64,
    msg: &str,
    data: Option<Value>,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    let safe_msg = redact_sensitive_text(msg);
    let mut err_obj = Map::new();
    err_obj.insert("code".to_string(), json!(code));
    err_obj.insert("message".to_string(), json!(safe_msg));
    if let Some(d) = data {
        err_obj.insert("data".to_string(), redact_mcp_output(d));
    }
    json_response_opts(
        status,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": Value::Object(err_obj)
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn jsonrpc_ok(id: Value, result: Value, ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    json_response_opts(
        StatusCode::OK,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn empty_response(status: StatusCode, ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    let resp = Response::builder()
        .status(status)
        .body(Full::new(Bytes::new()))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    if ctx.skip_csp {
        crate::auth::enforce_cors_credentials_guard(resp)
    } else {
        crate::auth::with_csp_header(resp, ctx.csp_host)
    }
}

fn secret_request_session(caller: &McpCaller) -> Option<&str> {
    match caller {
        McpCaller::ScopedToken { role, session_id }
            if crate::work_items::SessionMcpScope::from_role(role)
                == Some(crate::work_items::SessionMcpScope::SecretRequest) =>
        {
            Some(session_id)
        }
        McpCaller::ScopedToken { .. } | McpCaller::HostInstallToken => None,
    }
}

fn is_valid_request_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn is_valid_client_response(obj: &Map<String, Value>) -> bool {
    match (obj.get("result"), obj.get("error")) {
        (Some(result), None) => {
            result.is_object() && obj.get("id").is_some_and(is_valid_request_id)
        }
        (None, Some(Value::Object(error))) => {
            error
                .get("code")
                .is_some_and(|code| code.is_i64() || code.is_u64())
                && error.get("message").is_some_and(Value::is_string)
                && obj
                    .get("id")
                    .is_some_and(|id| id.is_null() || is_valid_request_id(id))
        }
        _ => false,
    }
}

fn response_id_or_null(obj: &Map<String, Value>) -> Value {
    obj.get("id")
        .filter(|v| is_valid_request_id(v))
        .cloned()
        .unwrap_or(Value::Null)
}

fn is_tool_failure_status(val: &Value) -> bool {
    matches!(
        val.get("status").and_then(Value::as_str),
        Some("denied" | "outcome_unknown" | "unverified" | "invalid_image" | "error")
    )
}

#[derive(Debug, Clone)]
pub struct McpToolOutput {
    pub structured: Value,
    pub images: Vec<PngImageBlock>,
    invalid_image_count: usize,
    is_error: bool,
}

impl McpToolOutput {
    pub fn structured(structured: Value) -> Self {
        Self {
            structured,
            images: Vec::new(),
            invalid_image_count: 0,
            is_error: false,
        }
    }

    pub fn tool_error(structured: Value) -> Self {
        Self {
            structured,
            images: Vec::new(),
            invalid_image_count: 0,
            is_error: true,
        }
    }

    pub fn with_image(structured: Value, image: PngImageBlock) -> Self {
        Self {
            structured,
            images: vec![image],
            invalid_image_count: 0,
            is_error: false,
        }
    }

    pub fn invalid_image(structured: Value) -> Self {
        Self {
            structured,
            images: Vec::new(),
            invalid_image_count: 1,
            is_error: true,
        }
    }

    pub fn into_tool_call_result(self) -> Value {
        let safe_structured = redact_mcp_output(self.structured);
        let text = serde_json::to_string(&safe_structured).unwrap_or_else(|_| "{}".to_string());
        let mut content = Vec::with_capacity(1 + self.images.len() + self.invalid_image_count);
        content.push(json!({ "type": "text", "text": text }));
        for image in &self.images {
            content.push(image.to_content_block());
        }
        for _ in 0..self.invalid_image_count {
            content.push(json!({ "type": "text", "text": INVALID_IMAGE_MARKER }));
        }
        json!({
            "content": content,
            "structuredContent": safe_structured,
            "isError": self.is_error
        })
    }
}

fn bearer_token(headers: &http::HeaderMap) -> Option<String> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let raw = values.next()?.to_str().ok()?.trim();
    if values.next().is_some() {
        return None;
    }
    if raw.len() < 7 || !raw.as_bytes()[..7].eq_ignore_ascii_case(b"bearer ") {
        return None;
    }
    let tok = raw[7..].trim();
    (!tok.is_empty()).then(|| tok.to_string())
}

fn session_tool_scope(caller: &McpCaller) -> Option<crate::work_items::SessionMcpScope> {
    match caller {
        McpCaller::ScopedToken { role, .. } => crate::work_items::SessionMcpScope::from_role(role),
        McpCaller::HostInstallToken => None,
    }
}

fn is_full_desk_scope_tool(tool: &str) -> bool {
    matches!(
        tool,
        crate::self_improvement::REPORT_HARNESS_ISSUE
            | "desk_snapshot"
            | "desk_projects_list"
            | "desk_sessions_list"
            | "desk_bots_list"
            | "desk_inbox_list"
    )
}

fn require_full_desk_scope(caller: &McpCaller, tool: &str) -> Result<(), DbError> {
    if caller.has_full_desk_scope() {
        return Ok(());
    }
    Err(DbError::Forbidden {
        code: "mcp_tool_not_allowed_for_scope",
        message: format!("Scoped MCP token is not authorized to invoke tool '{tool}'"),
    })
}

pub fn side_chat_deliver_output_schema() -> Value {
    crate::mcp_contract::envelope_output_schema(
        crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
        json!({
            "type": "object",
            "properties": {
                "parentSessionId": { "type": "string", "minLength": 1 },
                "sideChatSessionId": { "type": "string", "minLength": 1 },
                "turnId": { "type": "string", "minLength": 1 },
                "itemId": { "type": "string", "minLength": 1 },
                "deliveryStatus": {
                    "type": "string",
                    "enum": ["started", "queued", "completed", "interrupted", "failed"]
                },
                "duplicate": { "type": "boolean" },
                "clientMessageId": { "type": "string", "minLength": 1 }
            },
            "required": [
                "parentSessionId",
                "sideChatSessionId",
                "turnId",
                "itemId",
                "deliveryStatus",
                "duplicate",
                "clientMessageId"
            ],
            "additionalProperties": false
        }),
    )
}

pub fn side_chat_deliver_tool_descriptors() -> Vec<Value> {
    vec![json!({
        "name": crate::mcp_contract::MCP_TOOL_DELIVER_TO_PARENT,
        "description": "Deliver a message from this read-only side chat to its parent conversation. Only the verified parent session in the same project can receive it. If the parent is busy, the message queues; if idle, a new turn starts immediately. Retries with the same message or idempotencyKey deliver at most once. Report the returned deliveryStatus to the user.",
        "annotations": crate::mcp_contract::ToolAnnotations::local_write(true).to_json(),
        "inputSchema": {
            "type": "object",
            "properties": {
                "message": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 16000,
                    "description": "Concise message to deliver to the parent conversation."
                },
                "idempotencyKey": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 128,
                    "description": "Optional key ensuring retries deliver this message at most once."
                }
            },
            "required": ["message"],
            "additionalProperties": false
        },
        "outputSchema": side_chat_deliver_output_schema()
    })]
}

/// Returns the `tools/list` payload filtered to the tools permitted for `caller`.
pub fn mcp_tools_list_payload_for_caller(caller: &McpCaller) -> Value {
    let mut payload = mcp_tools_list_payload();
    if let Some(scope) = session_tool_scope(caller) {
        let names = scope.tools();
        if let Some(tools) = payload["tools"].as_array_mut() {
            if scope == crate::work_items::SessionMcpScope::WorkTask {
                tools.extend(crate::orchestration::pm_work_tools::work_task_tool_descriptors());
            } else if scope == crate::work_items::SessionMcpScope::SideChatDeliver {
                tools.extend(side_chat_deliver_tool_descriptors());
            } else if scope.may_propose_schedule() {
                tools.push(crate::session_schedules::propose_tool_descriptor());
            } else if scope == crate::work_items::SessionMcpScope::SecretRequest {
                tools.push(crate::secret_requests::request_secret_tool_descriptor());
                tools.push(crate::secret_requests::materialize_secret_ref_tool_descriptor());
            }
            tools.retain(|entry| {
                entry["name"]
                    .as_str()
                    .is_some_and(|name| names.contains(&name))
            });
        }
        return payload;
    }
    if !caller.has_full_desk_scope()
        && let Some(tools) = payload.get_mut("tools").and_then(Value::as_array_mut)
    {
        tools.retain(|entry| {
            entry
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|name| !is_full_desk_scope_tool(name))
        });
    }
    payload
}

async fn authorize_mcp(ctx: &Batch4HttpContext<'_>) -> Option<McpCaller> {
    let tok = bearer_token(ctx.headers)?;
    if tok.len() == ctx.install_token.len()
        && bool::from(tok.as_bytes().ct_eq(ctx.install_token.as_bytes()))
    {
        return Some(McpCaller::HostInstallToken);
    }
    let tok_owned = tok;
    run_db(ctx.db, move |db| db.verify_mcp_token(&tok_owned))
        .await
        .ok()
        .flatten()
        .map(|(role, session_id)| McpCaller::ScopedToken { role, session_id })
}

async fn resolve_authorized_bot_id(
    caller: &McpCaller,
    requested_bot_id: Option<String>,
    require_bot: bool,
    ctx: &Batch4HttpContext<'_>,
) -> Result<Option<String>, DbError> {
    if caller.has_full_desk_scope() {
        return match requested_bot_id {
            Some(bid) => Ok(Some(bid)),
            None if require_bot => Err(DbError::InvalidInput {
                code: "missing_bot_id",
                message: "botId must be a non-empty string".to_string(),
            }),
            None => Ok(None),
        };
    }
    let McpCaller::ScopedToken { session_id, .. } = caller else {
        return Err(DbError::Forbidden {
            code: "mcp_bot_scope_required",
            message: "MCP token is not bound to an authorized bot".to_string(),
        });
    };
    let sid = session_id.clone();
    let req_bid = requested_bot_id;
    run_db(ctx.db, move |db| {
        let bound_bot = resolve_bound_bot_for_session(db, &sid)?;
        let Some(bound) = bound_bot else {
            return Err(DbError::Forbidden {
                code: "mcp_bot_scope_required",
                message: "MCP token is not bound to an authorized bot".to_string(),
            });
        };
        if let Some(requested) = req_bid {
            let canonical_req = match resolve_canonical_bot_id(db, &requested) {
                Ok(id) => id,
                Err(DbError::NotFound { .. }) => {
                    return Err(DbError::Forbidden {
                        code: "mcp_bot_scope_mismatch",
                        message: "MCP token cannot impersonate a different bot".to_string(),
                    });
                }
                Err(err) => return Err(err),
            };
            if canonical_req != bound {
                return Err(DbError::Forbidden {
                    code: "mcp_bot_scope_mismatch",
                    message: "MCP token cannot impersonate a different bot".to_string(),
                });
            }
        }
        Ok(Some(bound))
    })
    .await
}

fn resolve_bound_bot_for_session(
    db: &af_desk_db::DeskDb,
    session_id: &str,
) -> Result<Option<String>, DbError> {
    let trimmed = session_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let candidate = trimmed.strip_prefix("bot:").unwrap_or(trimmed);
    if let Ok(bot) = db.get_bot(candidate)
        && let Some(canonical) = bot.get("botId").and_then(Value::as_str)
    {
        return Ok(Some(canonical.to_string()));
    }
    db.with_conn(|conn| {
        let from_run: Option<String> = conn
            .query_row(
                "SELECT bot_id FROM bot_runs WHERE run_id = ?1 LIMIT 1",
                [trimmed],
                |r| r.get(0),
            )
            .optional()?;
        Ok(from_run)
    })
}

/// Handles HTTP requests to `/mcp` using JSON-RPC 2.0.
pub async fn handle(method: &Method, ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    let Some(caller) = authorize_mcp(ctx).await else {
        return jsonrpc_err(
            Value::Null,
            StatusCode::UNAUTHORIZED,
            -32001,
            "Missing or invalid MCP bearer token",
            None,
            ctx,
        );
    };

    if *method != Method::POST {
        let mut resp = empty_response(StatusCode::METHOD_NOT_ALLOWED, ctx);
        resp.headers_mut()
            .insert(ALLOW, HeaderValue::from_static("POST"));
        return resp;
    }

    let req: Value = match serde_json::from_slice(ctx.body) {
        Ok(v) => v,
        Err(err) => {
            return jsonrpc_err(
                Value::Null,
                StatusCode::OK,
                -32700,
                &format!("Parse error: {err}"),
                None,
                ctx,
            );
        }
    };

    let Some(obj) = req.as_object() else {
        return jsonrpc_err(
            Value::Null,
            StatusCode::OK,
            -32600,
            "Invalid Request: expected JSON-RPC 2.0 object",
            None,
            ctx,
        );
    };

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return jsonrpc_err(
            response_id_or_null(obj),
            StatusCode::OK,
            -32600,
            "Invalid Request: jsonrpc must be \"2.0\"",
            None,
            ctx,
        );
    }

    let Some(method_val) = obj.get("method") else {
        if is_valid_client_response(obj) {
            return empty_response(StatusCode::ACCEPTED, ctx);
        }
        return jsonrpc_err(
            response_id_or_null(obj),
            StatusCode::OK,
            -32600,
            "Invalid Request: missing method",
            None,
            ctx,
        );
    };
    let Some(rpc_method) = method_val.as_str().filter(|m| !m.is_empty()) else {
        return jsonrpc_err(
            response_id_or_null(obj),
            StatusCode::OK,
            -32600,
            "Invalid Request: method must be a non-empty string",
            None,
            ctx,
        );
    };

    let Some(raw_id) = obj.get("id") else {
        let invalid_params = obj
            .get("params")
            .is_some_and(|p| !p.is_null() && !p.is_object());
        if invalid_params {
            return jsonrpc_err(
                Value::Null,
                StatusCode::OK,
                -32600,
                "Invalid Request: params must be an object",
                None,
                ctx,
            );
        }
        if rpc_method == "notifications/cancelled"
            && let Some(session_id) = secret_request_session(&caller)
            && let Some(request_id) = obj.get("params").and_then(|p| p.get("requestId"))
        {
            ctx.batch3
                .session
                .secret_requests
                .cancel_call(session_id, request_id);
        }
        return empty_response(StatusCode::ACCEPTED, ctx);
    };

    if !is_valid_request_id(raw_id) {
        return jsonrpc_err(
            Value::Null,
            StatusCode::OK,
            -32600,
            "Invalid Request: id must be a string or integer",
            None,
            ctx,
        );
    }
    let id = raw_id.clone();

    let params = match obj.get("params") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return jsonrpc_err(
                id,
                StatusCode::OK,
                -32602,
                "Invalid params: params must be an object",
                None,
                ctx,
            );
        }
    };

    match rpc_method {
        "initialize" => {
            let negotiated = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| SUPPORTED_MCP_VERSIONS.contains(v))
                .unwrap_or(MCP_VERSION_2025);
            jsonrpc_ok(
                id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": MCP_SERVER_NAME,
                        "version": ctx.version
                    }
                }),
                ctx,
            )
        }
        "ping" => jsonrpc_ok(id, json!({}), ctx),
        "tools/list" => {
            if crate::session_todos_fallback::is_fallback_todo_caller(&caller) {
                let raw_tok = bearer_token(ctx.headers).unwrap_or_default();
                let payload =
                    crate::session_todos_fallback::tools_list_payload_for_fallback_caller(
                        ctx.db,
                        ctx.data_dir,
                        &raw_tok,
                        &caller,
                    )
                    .await;
                jsonrpc_ok(id, payload, ctx)
            } else {
                jsonrpc_ok(id, mcp_tools_list_payload_for_caller(&caller), ctx)
            }
        }
        "tools/call" => handle_tool_call(id, &params, &caller, ctx).await,
        _ => jsonrpc_err(
            id,
            StatusCode::OK,
            -32601,
            &format!("Method not found: {rpc_method}"),
            None,
            ctx,
        ),
    }
}

fn resolve_canonical_bot_id(db: &af_desk_db::DeskDb, bot_id: &str) -> Result<String, DbError> {
    let bot = db.get_bot(bot_id)?;
    Ok(bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string())
}

fn parse_optional_bot_id(args: &Value) -> Result<Option<String>, DbError> {
    match args.get("botId") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Err(DbError::InvalidInput {
                    code: "missing_bot_id",
                    message: "botId must be a non-empty string".to_string(),
                })
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "missing_bot_id",
            message: "botId must be a non-empty string".to_string(),
        }),
    }
}

async fn resolve_required_bot_id(
    caller: &McpCaller,
    args: &Value,
    ctx: &Batch4HttpContext<'_>,
) -> Result<String, DbError> {
    let requested_bot = parse_optional_bot_id(args)?;
    resolve_authorized_bot_id(caller, requested_bot, true, ctx)
        .await?
        .ok_or_else(|| DbError::InvalidInput {
            code: "missing_bot_id",
            message: "botId must be a non-empty string".to_string(),
        })
}

fn parse_optional_non_negative_cap(args: &Value) -> Result<Option<i64>, DbError> {
    let Some(raw) = args.get("tokenCap") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    raw.as_i64()
        .filter(|&v| v >= 0)
        .map(Some)
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_token_cap",
            message: "tokenCap must be a non-negative integer".to_string(),
        })
}

fn parse_optional_estop_flag(args: &Value) -> Result<Option<bool>, DbError> {
    let mut found: Option<(&str, &Value)> = None;
    for key in ["enabled", "active", "estop"] {
        if let Some(val) = args.get(key) {
            if let Some((prev_key, prev_val)) = found
                && prev_val != val
            {
                return Err(DbError::InvalidInput {
                    code: "conflicting_estop_flags",
                    message: format!("Conflicting values for {prev_key} and {key}"),
                });
            }
            found = Some((key, val));
        }
    }
    let Some((key, val)) = found else {
        return Ok(None);
    };
    val.as_bool()
        .map(Some)
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_estop_flag",
            message: format!("{key} must be a boolean"),
        })
}

fn map_computer_mcp_tool(tool: &str) -> Option<&'static str> {
    match tool {
        "computer_list_apps" => Some("list_apps"),
        "computer_list_windows" => Some("list_windows"),
        "computer_get_app_state" => Some("get_app_state"),
        "computer_click" => Some("click"),
        "computer_set_value" => Some("set_value"),
        "computer_type_text" => Some("type_text"),
        "computer_press_key" => Some("press_key"),
        "computer_scroll" => Some("scroll"),
        "computer_activate_app" => Some("activate_app"),
        _ => None,
    }
}

async fn execute_computer_mcp_tool(
    method: &str,
    args: &Value,
    caller: &McpCaller,
    ctx: &Batch4HttpContext<'_>,
) -> Result<McpToolOutput, DbError> {
    let bot_id = resolve_required_bot_id(caller, args, ctx).await?;
    let approval_id = args
        .get("approvalId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut params_map = args.as_object().cloned().unwrap_or_default();
    params_map.remove("botId");
    params_map.remove("approvalId");

    let req = ComputerActionRequest {
        method: method.to_string(),
        params: Value::Object(params_map),
        approval_id,
    };

    match ctx
        .computer_use
        .execute_action(ctx.db, ctx.realtime, &bot_id, req)
        .await
    {
        Ok(resp) => {
            let val = serde_json::to_value(resp).map_err(|err| DbError::InvalidInput {
                code: "computer_serialize_error",
                message: err.to_string(),
            })?;
            if is_tool_failure_status(&val) {
                Ok(McpToolOutput::tool_error(val))
            } else {
                Ok(McpToolOutput::structured(val))
            }
        }
        Err(ComputerRouteError::BadRequest { code, message }) => {
            Err(DbError::InvalidInput { code, message })
        }
        Err(ComputerRouteError::NotFound { code, message }) => {
            Err(DbError::NotFound { code, message })
        }
        Err(ComputerRouteError::Conflict { code, message }) => {
            Err(DbError::Conflict { code, message })
        }
        Err(ComputerRouteError::Internal { code, message }) => {
            Ok(McpToolOutput::tool_error(json!({
                "status": "error",
                "code": code,
                "message": message
            })))
        }
    }
}

fn qa_error_to_db_error(err: QaError) -> DbError {
    match err.status {
        StatusCode::BAD_REQUEST => DbError::InvalidInput {
            code: err.code,
            message: err.message,
        },
        StatusCode::FORBIDDEN => DbError::Forbidden {
            code: err.code,
            message: err.message,
        },
        StatusCode::NOT_FOUND => DbError::NotFound {
            code: err.code,
            message: err.message,
        },
        _ => DbError::Conflict {
            code: err.code,
            message: err.message,
        },
    }
}

fn require_qa_platform_and_id(args: &Value) -> Result<(mobile::Platform, String), DbError> {
    let raw_platform = args
        .get("platform")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_qa_platform",
            message: "platform must be 'android' or 'ios'".to_string(),
        })?;
    let platform = mobile::Platform::parse(raw_platform).map_err(|_| DbError::InvalidInput {
        code: "invalid_qa_platform",
        message: format!("Unknown mobile platform: {raw_platform}"),
    })?;
    let id = args
        .get("id")
        .or_else(|| args.get("deviceId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_qa_device_id",
            message: "id must be a non-empty device identifier".to_string(),
        })?;
    Ok((platform, id))
}

fn png_rejection_code(err: &PngRejection) -> &'static str {
    match err {
        PngRejection::Base64 => "invalid_base64",
        PngRejection::TooLarge => "png_too_large",
        PngRejection::Signature => "invalid_png_signature",
        PngRejection::ChunkLayout => "invalid_png_chunk_layout",
        PngRejection::IhdrInvalid => "invalid_png_ihdr",
        PngRejection::ForbiddenChunk(_) => "forbidden_png_chunk",
        PngRejection::CrcMismatch => "png_crc_mismatch",
        PngRejection::MissingIdat => "png_missing_idat",
        PngRejection::MissingIend => "png_missing_iend",
        PngRejection::TrailingBytes => "png_trailing_bytes",
    }
}

pub fn build_qa_mobile_screenshot_output(
    platform: &str,
    id: &str,
    raw_png: &[u8],
) -> McpToolOutput {
    match PngImageBlock::from_capture(raw_png) {
        Ok(block) => McpToolOutput::with_image(
            json!({
                "status": "executed",
                "platform": platform,
                "id": id,
                "mimeType": "image/png",
                "byteLength": block.byte_len(),
                "width": block.width(),
                "height": block.height(),
                "untrusted": true
            }),
            block,
        ),
        Err(err) => McpToolOutput::invalid_image(json!({
            "status": "invalid_image",
            "platform": platform,
            "id": id,
            "mimeType": "image/png",
            "reason": png_rejection_code(&err),
            "untrusted": true
        })),
    }
}

struct QaPolicyResult {
    canonical_bot_id: Option<String>,
    policy_epoch: i64,
    payload_sha256: String,
    decision: af_desk_db::bot_policy::PolicyDecision,
}

async fn evaluate_qa_mobile_policy(
    ctx: &Batch4HttpContext<'_>,
    tool_name: &str,
    action_class: ActionClass,
    target_value: &str,
    bot_id_opt: Option<String>,
    params: &Value,
) -> Result<QaPolicyResult, DbError> {
    let tool = tool_name.to_string();
    let target = target_value.to_string();
    let params_cloned = params.clone();

    run_db(ctx.db, move |db| {
        let estop = db.is_estop_active()?;
        let (bot_id, bot_state, autonomy_level, policy_epoch, binding_generation, canonical_bot_id) =
            if let Some(ref raw_bid) = bot_id_opt {
                let canonical = resolve_canonical_bot_id(db, raw_bid)?;
                let row: Option<(String, i64, i64, i64)> = db.with_conn(|conn| {
                    conn.query_row(
                        "SELECT state, autonomy_level, policy_epoch, binding_generation \
                         FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&canonical],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()
                    .map_err(DbError::from)
                })?;
                let Some((state_str, autonomy_raw, epoch, bind_gen)) = row else {
                    return Err(DbError::NotFound {
                        code: "bot_not_found",
                        message: format!("Bot {canonical} not found"),
                    });
                };
                let state = match state_str.as_str() {
                    "active" => BotState::Active,
                    "paused" => BotState::Paused,
                    "estopped" => BotState::Estopped,
                    _ => BotState::Archived,
                };
                let level = AutonomyLevel::from_u8(autonomy_raw.clamp(0, 3) as u8)
                    .unwrap_or(AutonomyLevel::L0);
                (canonical.clone(), state, level, epoch, bind_gen, Some(canonical))
            } else {
                (
                    "mcp-host".to_string(),
                    BotState::Active,
                    AutonomyLevel::L0,
                    1,
                    1,
                    None,
                )
            };

        let payload_sha256 = compute_action_payload_sha256(&bot_id, &tool, &params_cloned);
        let policy_epoch_u64 = u64::try_from(policy_epoch.max(1)).unwrap_or(1);
        let binding_gen_u64 = u64::try_from(binding_generation.max(1)).unwrap_or(1);

        let snapshot = PolicySnapshot {
            bot_id: bot_id.clone(),
            bot_state,
            autonomy_level,
            policy_epoch: policy_epoch_u64,
            binding_generation: Some(binding_gen_u64),
            estop,
            chain_authority_ceiling: AutonomyLevel::L3,
            capabilities: Vec::new(),
            connections: Vec::new(),
            guards: Vec::new(),
            guard_remaining_by_key: BTreeMap::new(),
            known_recipients: Vec::new(),
            scoped_write_external_targets: Vec::new(),
            allowed_repos: Vec::new(),
            credential_grants: Vec::new(),
            registered_tools: vec![RegisteredTool {
                tool: tool.clone(),
                class: action_class,
                reversible: true,
                route: Some(ToolRoute::Host),
                schema_sha256: None,
                connector_id: None,
                guard_key: None,
            }],
        };

        let envelope = ToolEnvelopeV1 {
            action_id: format!("qa-{}", Uuid::new_v4().simple()),
            bot_id,
            run_id: format!("qa-run-{}", Uuid::new_v4().simple()),
            chain_id: format!("qa-chain-{}", Uuid::new_v4().simple()),
            tool,
            class: action_class,
            route: ToolRoute::Host,
            reversible: Some(true),
            target: ActionTarget {
                kind: TargetKind::Origin,
                value: target,
                url_sha256: None,
                element_sha256: None,
            },
            amount: None,
            payload_sha256: payload_sha256.clone(),
            taint: false,
            policy_epoch: policy_epoch_u64,
            binding_generation: Some(binding_gen_u64),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            in_room_handoff: None,
        };

        Ok(QaPolicyResult {
            canonical_bot_id,
            policy_epoch,
            payload_sha256,
            decision: decide(&envelope, &snapshot),
        })
    })
    .await
}

async fn execute_qa_mobile_devices(
    caller: &McpCaller,
    ctx: &Batch4HttpContext<'_>,
) -> Result<Value, DbError> {
    let _ = resolve_authorized_bot_id(caller, None, false, ctx).await?;
    let raw = mobile::devices().await;
    let devices: Vec<Value> = raw
        .get("devices")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|entry| {
                    let id = entry
                        .get("deviceId")
                        .or_else(|| entry.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    json!({
                        "platform": entry.get("platform").cloned().unwrap_or(Value::Null),
                        "id": id,
                        "deviceId": id,
                        "name": entry.get("name").cloned().unwrap_or(Value::Null),
                        "state": entry.get("state").cloned().unwrap_or(Value::Null),
                        "canTouch": entry.get("canTouch").cloned().unwrap_or(Value::Bool(false)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({ "devices": devices }))
}

async fn authorize_optional_qa_bot(
    args: &Value,
    caller: &McpCaller,
    ctx: &Batch4HttpContext<'_>,
) -> Result<Option<String>, DbError> {
    let requested_bot = parse_optional_bot_id(args)?;
    resolve_authorized_bot_id(caller, requested_bot, false, ctx).await
}

async fn execute_qa_mobile_screenshot(
    args: &Value,
    caller: &McpCaller,
    ctx: &Batch4HttpContext<'_>,
) -> Result<McpToolOutput, DbError> {
    let bot_id_opt = authorize_optional_qa_bot(args, caller, ctx).await?;
    let (platform, id) = require_qa_platform_and_id(args)?;
    mobile::check_id(platform, &id).map_err(qa_error_to_db_error)?;
    let target = format!("qa.mobile:{}:{id}", platform.name());
    let canonical_params = json!({
        "platform": platform.name(),
        "id": id
    });
    let policy = evaluate_qa_mobile_policy(
        ctx,
        "qa_mobile_screenshot",
        ActionClass::ReadLocal,
        &target,
        bot_id_opt,
        &canonical_params,
    )
    .await?;

    if policy.decision.effect != DecisionEffect::Allow {
        return Ok(McpToolOutput::tool_error(json!({
            "status": "denied",
            "reason": policy.decision.reason_code
        })));
    }

    let png = match mobile::screenshot(platform, &id).await {
        Ok(png) => png,
        Err(err) => {
            return Ok(McpToolOutput::tool_error(json!({
                "status": "error",
                "code": err.code,
                "message": err.message,
                "platform": platform.name(),
                "id": id
            })));
        }
    };
    ctx.realtime.publish_event(
        0,
        "qa.mobile.activity",
        None,
        None,
        json!({
            "platform": platform.name(),
            "deviceId": id,
            "action": "screenshot",
        }),
    );
    Ok(build_qa_mobile_screenshot_output(
        platform.name(),
        &id,
        &png,
    ))
}

async fn execute_qa_mobile_boot(
    args: &Value,
    caller: &McpCaller,
    ctx: &Batch4HttpContext<'_>,
) -> Result<McpToolOutput, DbError> {
    let bot_id_opt = authorize_optional_qa_bot(args, caller, ctx).await?;
    let (platform, id) = require_qa_platform_and_id(args)?;
    match platform {
        mobile::Platform::Android => {
            if !id.starts_with("avd:") || id.len() <= 4 {
                return Err(DbError::InvalidInput {
                    code: "invalid_qa_device_id",
                    message: "Android boot requires an 'avd:<name>' identifier".to_string(),
                });
            }
        }
        mobile::Platform::Ios => {
            mobile::check_id(platform, &id).map_err(qa_error_to_db_error)?;
        }
    }

    let approval_id_opt = args
        .get("approvalId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let target = format!("qa.mobile:{}:{id}", platform.name());
    let canonical_params = json!({
        "platform": platform.name(),
        "id": id
    });
    let policy = evaluate_qa_mobile_policy(
        ctx,
        "qa_mobile_boot",
        ActionClass::WriteExternal,
        &target,
        bot_id_opt,
        &canonical_params,
    )
    .await?;

    match policy.decision.effect {
        DecisionEffect::Deny => {
            return Ok(McpToolOutput::tool_error(json!({
                "status": "denied",
                "reason": policy.decision.reason_code
            })));
        }
        DecisionEffect::Ask => {
            let Some(canonical_bot_id) = policy.canonical_bot_id else {
                return Ok(McpToolOutput::structured(json!({
                    "status": "approval_required",
                    "reason": policy.decision.reason_code
                })));
            };
            if let Some(aid) = approval_id_opt {
                let bid = canonical_bot_id.clone();
                let sha = policy.payload_sha256.clone();
                let epoch = policy.policy_epoch;
                let cas_res = run_db(ctx.db, move |db| {
                    db.consume_approved_bot_approval_once(
                        &bid,
                        &aid,
                        ActionClass::WriteExternal.as_str(),
                        &sha,
                        epoch,
                        "local-human",
                    )
                })
                .await;
                if let Err(err) = cas_res {
                    let reason = match err {
                        DbError::Conflict { code, .. }
                        | DbError::NotFound { code, .. }
                        | DbError::Forbidden { code, .. }
                        | DbError::InvalidInput { code, .. } => code.to_string(),
                        other => other.to_string(),
                    };
                    return Ok(McpToolOutput::tool_error(json!({
                        "status": "denied",
                        "reason": reason
                    })));
                }
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            } else {
                let bid = canonical_bot_id.clone();
                let run_id = format!("qa-run-{}", Uuid::new_v4().simple());
                let action_id = format!("{QA_MOBILE_ACTION_ID_PREFIX}{}", Uuid::new_v4().simple());
                let sha = policy.payload_sha256.clone();
                let ttl_sec = policy
                    .decision
                    .approval_ttl_sec
                    .unwrap_or(GENERAL_APPROVAL_TTL_SEC);
                let created = run_db(ctx.db, move |db| {
                    db.create_bot_approval_bound(CreateBotApprovalBoundInput {
                        bot_id: &bid,
                        run_id: &run_id,
                        action_id: &action_id,
                        action_class: ActionClass::WriteExternal.as_str(),
                        reversible: true,
                        tainted: false,
                        payload_sha256: &sha,
                        ttl_sec,
                        channel: Some("qa_mobile"),
                    })
                })
                .await?;
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                return Ok(McpToolOutput::structured(json!({
                    "status": "approval_required",
                    "approvalId": created.get("approvalId").cloned().unwrap_or(Value::Null),
                    "reason": policy.decision.reason_code
                })));
            }
        }
        DecisionEffect::Allow => {}
    }

    if let Err(err) = mobile::boot(platform, &id).await {
        return Ok(McpToolOutput::tool_error(json!({
            "status": "error",
            "code": err.code,
            "message": err.message,
            "platform": platform.name(),
            "id": id
        })));
    }
    ctx.realtime.publish_event(
        0,
        "qa.mobile.activity",
        None,
        None,
        json!({
            "platform": platform.name(),
            "deviceId": id,
            "action": "boot",
        }),
    );
    Ok(McpToolOutput::structured(json!({
        "status": "executed",
        "ok": true,
        "platform": platform.name(),
        "id": id
    })))
}

fn db_error_to_jsonrpc(
    id: Value,
    err: DbError,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    match err {
        DbError::InvalidInput { code, message } => jsonrpc_err(
            id,
            StatusCode::OK,
            -32602,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::NotFound { code, message } => jsonrpc_err(
            id,
            StatusCode::OK,
            -32004,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::Conflict { code, message } => jsonrpc_err(
            id,
            StatusCode::OK,
            -32009,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::Forbidden { code, message } => jsonrpc_err(
            id,
            StatusCode::OK,
            -32003,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::ForbiddenForBot {
            code,
            message,
            bot_id,
        } => jsonrpc_err(
            id,
            StatusCode::OK,
            -32003,
            &message,
            Some(json!({ "code": code, "botId": bot_id })),
            ctx,
        ),
        other => jsonrpc_err(id, StatusCode::OK, -32000, &other.to_string(), None, ctx),
    }
}

async fn handle_tool_call(
    id: Value,
    params: &Value,
    caller: &McpCaller,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    let Some(tool) = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(crate::mcp_contract::current_mcp_tool_name)
    else {
        return jsonrpc_err(
            id,
            StatusCode::OK,
            -32602,
            "Missing or invalid tool name",
            None,
            ctx,
        );
    };
    let tool = tool.as_ref();

    let is_fallback_caller = crate::session_todos_fallback::is_fallback_todo_caller(caller);
    if is_fallback_caller && tool != af_protocol::session_todos::SESSION_TODO_FALLBACK_TOOL_NAME {
        return db_error_to_jsonrpc(
            id,
            DbError::Forbidden {
                code: crate::session_todos_fallback::ERR_TODO_FALLBACK_SCOPE_MISMATCH,
                message: format!(
                    "Fallback todo MCP token is not authorized to invoke tool '{tool}'"
                ),
            },
            ctx,
        );
    }
    if !is_fallback_caller && tool == af_protocol::session_todos::SESSION_TODO_FALLBACK_TOOL_NAME {
        return db_error_to_jsonrpc(
            id,
            DbError::Forbidden {
                code: crate::session_todos_fallback::ERR_TODO_FALLBACK_SCOPE_MISMATCH,
                message: format!("MCP token scope is not authorized to invoke tool '{tool}'"),
            },
            ctx,
        );
    }

    if !is_fallback_caller
        && session_tool_scope(caller).is_some_and(|scope| !scope.tools().contains(&tool))
    {
        return db_error_to_jsonrpc(
            id,
            DbError::Forbidden {
                code: "mcp_tool_not_allowed_for_scope",
                message: format!(
                    "Session-scoped MCP token is not authorized to invoke tool '{tool}'"
                ),
            },
            ctx,
        );
    }

    if session_tool_scope(caller).is_none()
        && is_full_desk_scope_tool(tool)
        && let Err(err) = require_full_desk_scope(caller, tool)
    {
        return db_error_to_jsonrpc(id, err, ctx);
    }

    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return jsonrpc_err(
                id,
                StatusCode::OK,
                -32602,
                "Tool arguments must be an object",
                None,
                ctx,
            );
        }
    };

    let mut mutated = false;
    let result: Result<McpToolOutput, DbError> = match tool {
        crate::self_improvement::REPORT_HARNESS_ISSUE
            if !crate::mcp_schema_compat::is_class_b_off() =>
        {
            mutated = true;
            let caller_token = bearer_token(ctx.headers).unwrap_or_default();
            let bound_session = match caller {
                McpCaller::ScopedToken { session_id, .. }
                    if session_tool_scope(caller).is_some() =>
                {
                    Some(session_id.clone())
                }
                _ => None,
            };
            crate::self_improvement::record_harness_issue(
                ctx.db,
                bound_session,
                &args,
                ctx.install_token,
                &caller_token,
            )
            .await
            .map(McpToolOutput::structured)
        }
        "desk_snapshot" => run_db(ctx.db, |db| {
            let seq = db.head_seq()?;
            let projects = db.list_projects(false)?;
            let bots = db.list_bots()?;
            Ok(json!({ "seq": seq, "projectCount": projects.len(), "botCount": bots.len() }))
        })
        .await
        .map(McpToolOutput::structured),
        "desk_projects_list" => run_db(ctx.db, |db| {
            Ok(json!({ "projects": db.list_projects(false)? }))
        })
        .await
        .map(McpToolOutput::structured),
        "desk_sessions_list" => {
            let data_dir = ctx.batch3.sandbox_host().data_dir;
            run_db(ctx.db, move |db| {
                let mut sessions = db.list_visible_sessions(None, None, None, false)?;
                match data_dir.as_deref() {
                    Some(dir) => {
                        crate::policy_shadow::populate_sessions_effective_autonomy_on_db(
                            db,
                            dir,
                            &mut sessions,
                        );
                    }
                    None => {
                        for session in &mut sessions {
                            session.effective_autonomy = Some(
                                af_protocol::policy::AutonomyLevel::ReadOnly
                                    .as_str()
                                    .to_string(),
                            );
                        }
                    }
                }
                Ok(json!({ "sessions": sessions }))
            })
            .await
            .map(McpToolOutput::structured)
        }
        "desk_bots_list" => {
            let direct_api = Arc::clone(&ctx.batch3.bot.direct_api);
            run_db(ctx.db, move |db| {
                let bots = crate::bot_write_scope::with_effective_write_scopes(
                    db,
                    &direct_api,
                    db.list_bots()?,
                )?;
                Ok(json!({ "bots": bots }))
            })
            .await
            .map(McpToolOutput::structured)
        }
        "desk_bots_estop" => match parse_optional_estop_flag(&args) {
            Ok(Some(false)) if !matches!(caller, McpCaller::HostInstallToken) => {
                Err(DbError::Forbidden {
                    code: "desktop_owner_required",
                    message: "Only the host install token can release the E-STOP over MCP."
                        .to_string(),
                })
            }
            Ok(Some(flag)) => {
                mutated = true;
                let res = if flag {
                    let r = crate::policy_shadow::activate_estop_and_sweep(
                        ctx.db,
                        &ctx.batch3.session,
                        ctx.realtime,
                    )
                    .await;
                    if r.is_ok()
                        && let Some(data_dir) = ctx.data_dir.or_else(|| ctx.db.data_dir())
                    {
                        crate::project_materials::doc_draft_sweep::sweep_stale_doc_draft_artifacts_best_effort(
                            ctx.db,
                            data_dir,
                        )
                        .await;
                    }
                    r
                } else {
                    let r = run_db(ctx.db, move |db| db.set_estop(false)).await;
                    if r.is_ok() {
                        crate::orchestration::fleet_runtime::sync_global_hold_with_estop(
                            ctx.db,
                            &ctx.batch3.orchestration().fleet,
                        )
                        .await;
                        ctx.computer_use.clear_estop_state();
                    }
                    r
                };
                res.map(McpToolOutput::structured)
            }
            Ok(None) => run_db(ctx.db, |db| {
                let (estop, updated_at) = db.get_estop()?;
                Ok(json!({ "estop": estop, "updatedAt": updated_at }))
            })
            .await
            .map(McpToolOutput::structured),
            Err(err) => Err(err),
        },
        "desk_inbox_list" => run_db(ctx.db, |db| {
            Ok(json!({ "items": db.list_inbox(None, None, 100)? }))
        })
        .await
        .map(McpToolOutput::structured),
        "desk_bots_memory_pack" => match resolve_required_bot_id(caller, &args, ctx).await {
            Ok(bot_id) => match parse_optional_non_negative_cap(&args) {
                Ok(token_cap) => run_db(ctx.db, move |db| {
                    let canonical_bot_id = resolve_canonical_bot_id(db, &bot_id)?;
                    db.build_bot_memory_pack(&canonical_bot_id, None, token_cap)
                })
                .await
                .map(McpToolOutput::structured),
                Err(err) => Err(err),
            },
            Err(err) => Err(err),
        },
        "desk_bots_skills_list" => match resolve_required_bot_id(caller, &args, ctx).await {
            Ok(bot_id) => run_db(ctx.db, move |db| {
                let canonical_bot_id = resolve_canonical_bot_id(db, &bot_id)?;
                let skills = db.list_bot_skills(&canonical_bot_id)?;
                Ok(json!({ "botId": canonical_bot_id, "skills": skills }))
            })
            .await
            .map(McpToolOutput::structured),
            Err(err) => Err(err),
        },
        "qa_mobile_devices" => execute_qa_mobile_devices(caller, ctx)
            .await
            .map(McpToolOutput::structured),
        "qa_mobile_screenshot" => execute_qa_mobile_screenshot(&args, caller, ctx).await,
        "qa_mobile_boot" => execute_qa_mobile_boot(&args, caller, ctx).await,
        _ => {
            if tool == crate::mcp_contract::MCP_TOOL_REQUEST_SECRET {
                let Some((role, session_id)) = (match caller {
                    McpCaller::ScopedToken { role, session_id } => Some((role, session_id)),
                    McpCaller::HostInstallToken => None,
                }) else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SECRET_REQUEST_SCHEMA_ID,
                            "forbidden",
                            "Only a session-scoped secret request MCP token can call request_secret",
                        ),
                        ctx,
                    );
                };
                if crate::work_items::SessionMcpScope::from_role(role)
                    != Some(crate::work_items::SessionMcpScope::SecretRequest)
                {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SECRET_REQUEST_SCHEMA_ID,
                            "forbidden",
                            "Only a session-scoped secret request MCP token can call request_secret",
                        ),
                        ctx,
                    );
                }
                let turn_id = ctx
                    .batch3
                    .session
                    .active_turns
                    .lock()
                    .ok()
                    .and_then(|guard| guard.get(session_id).map(|h| h.turn_id.clone()))
                    .unwrap_or_else(|| format!("mcp-turn-{}", uuid::Uuid::new_v4().simple()));
                let broker = &ctx.batch3.session.secret_requests;
                let call = broker.track_call(session_id, &id);
                let deadline = crate::secret_requests::session_call_deadline(
                    ctx.db,
                    session_id,
                    crate::providers::mcp_call_deadline::CallDeadlineFitting::from_env(),
                )
                .await;
                let wait = crate::secret_requests::execute_request_secret_mcp_tool(
                    crate::secret_requests::CreateAndWaitSecretRequestParams {
                        db: ctx.db,
                        realtime: ctx.realtime,
                        broker,
                        session_id,
                        turn_id: &turn_id,
                        deadline,
                        args: &args,
                    },
                );
                return tokio::select! {
                    tool_result = wait => jsonrpc_ok(id, tool_result, ctx),
                    () = call.cancelled() => jsonrpc_err(
                        id.clone(),
                        StatusCode::OK,
                        -32800,
                        "Request cancelled",
                        None,
                        ctx,
                    ),
                };
            } else if tool == crate::mcp_contract::MCP_TOOL_MATERIALIZE_SECRET_REF {
                let Some((role, session_id)) = (match caller {
                    McpCaller::ScopedToken { role, session_id } => Some((role, session_id)),
                    McpCaller::HostInstallToken => None,
                }) else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SECRET_REQUEST_SCHEMA_ID,
                            "forbidden",
                            "Only a session-scoped secret request MCP token can call materialize_secret_ref",
                        ),
                        ctx,
                    );
                };
                if crate::work_items::SessionMcpScope::from_role(role)
                    != Some(crate::work_items::SessionMcpScope::SecretRequest)
                {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SECRET_REQUEST_SCHEMA_ID,
                            "forbidden",
                            "Only a session-scoped secret request MCP token can call materialize_secret_ref",
                        ),
                        ctx,
                    );
                }
                let Some(data_dir) = ctx.data_dir else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SECRET_REQUEST_SCHEMA_ID,
                            "store_failed",
                            "Server data directory is unavailable",
                        ),
                        ctx,
                    );
                };
                let vault = ctx.batch3.vault();
                let tool_result = crate::secret_requests::execute_materialize_secret_ref_mcp_tool(
                    ctx.db,
                    vault.as_ref(),
                    &ctx.batch3.env,
                    data_dir,
                    session_id,
                    &args,
                )
                .await;
                return jsonrpc_ok(id, tool_result, ctx);
            } else if tool == crate::mcp_contract::MCP_TOOL_PROPOSE_SCHEDULE
                && let McpCaller::ScopedToken { session_id, .. } = caller
                && session_tool_scope(caller)
                    .is_some_and(crate::work_items::SessionMcpScope::may_propose_schedule)
            {
                return jsonrpc_ok(
                    id,
                    crate::session_schedules::call_propose_tool(
                        ctx.db,
                        &ctx.batch3.session,
                        ctx.realtime,
                        session_id,
                        args,
                    )
                    .await,
                    ctx,
                );
            } else if tool == crate::mcp_contract::MCP_TOOL_DELIVER_TO_PARENT {
                let Some((role, session_id)) = (match caller {
                    McpCaller::ScopedToken { role, session_id } => Some((role, session_id)),
                    McpCaller::HostInstallToken => None,
                }) else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                            "mcp_tool_not_allowed_for_scope",
                            "Only a side chat scoped MCP token can call deliver_to_parent",
                        ),
                        ctx,
                    );
                };
                if crate::work_items::SessionMcpScope::from_role(role)
                    != Some(crate::work_items::SessionMcpScope::SideChatDeliver)
                {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                            "mcp_tool_not_allowed_for_scope",
                            "Only a side chat scoped MCP token can call deliver_to_parent",
                        ),
                        ctx,
                    );
                }
                let Some(data_dir) = ctx.data_dir else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                            "server_unavailable",
                            "Server data directory is unavailable",
                        ),
                        ctx,
                    );
                };
                let Some(args_obj) = args.as_object() else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                            "invalid_params",
                            "Arguments must be a JSON object",
                        ),
                        ctx,
                    );
                };
                if let Some(unknown) = args_obj
                    .keys()
                    .find(|k| !matches!(k.as_str(), "message" | "idempotencyKey"))
                {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                            "invalid_params",
                            &format!("Unknown argument `{unknown}`"),
                        ),
                        ctx,
                    );
                }
                let Some(message) = args_obj.get("message").and_then(Value::as_str) else {
                    return jsonrpc_ok(
                        id,
                        crate::mcp_contract::err_tool_call_result(
                            crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                            "invalid_params",
                            "`message` must be a non-empty string",
                        ),
                        ctx,
                    );
                };
                let idempotency_key = match args_obj.get("idempotencyKey") {
                    None => None,
                    Some(Value::String(s)) => Some(s.as_str()),
                    Some(_) => {
                        return jsonrpc_ok(
                            id,
                            crate::mcp_contract::err_tool_call_result(
                                crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                                "invalid_params",
                                "`idempotencyKey` must be a string",
                            ),
                            ctx,
                        );
                    }
                };
                let res = match ctx.batch3.session.side_chat_parent_deliverer.get() {
                    Some(deliver) => {
                        deliver(
                            ctx.db,
                            &ctx.batch3.session,
                            ctx.realtime,
                            data_dir,
                            session_id,
                            message,
                            idempotency_key,
                        )
                        .await
                    }
                    None => Err((
                        "server_unavailable".to_string(),
                        "Side chat delivery is unavailable".to_string(),
                    )),
                };
                let tool_result = match res {
                    Ok(data) => crate::mcp_contract::ok_tool_call_result(
                        crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                        data,
                    ),
                    Err((code, msg)) => crate::mcp_contract::err_tool_call_result(
                        crate::mcp_contract::SIDE_CHAT_DELIVER_SCHEMA_ID,
                        &code,
                        &msg,
                    ),
                };
                return jsonrpc_ok(id, tool_result, ctx);
            } else if let McpCaller::ScopedToken { session_id, .. } = caller
                && session_tool_scope(caller) == Some(crate::work_items::SessionMcpScope::WorkTask)
                && crate::orchestration::pm_work_tools::WORK_TASK_TOOLS.contains(&tool)
            {
                mutated = true;
                match bearer_token(ctx.headers) {
                    Some(raw_tok) => {
                        let token_hash = af_desk_db::write::sha256_lower_hex(raw_tok.as_bytes());
                        crate::orchestration::pm_work_tools::execute_work_task_tool_with_token_hash(
                            tool,
                            &args,
                            session_id,
                            &token_hash,
                            ctx.db,
                        )
                        .await
                        .map(McpToolOutput::structured)
                    }
                    None => Err(DbError::Forbidden {
                        code: "mcp_token_revoked",
                        message: "The work task token is no longer active".to_string(),
                    }),
                }
            } else if is_fallback_caller
                && tool == af_protocol::session_todos::SESSION_TODO_FALLBACK_TOOL_NAME
            {
                let raw_tok = bearer_token(ctx.headers).unwrap_or_default();
                match crate::session_todos_fallback::execute_fallback_todo_tool(
                    &args,
                    &raw_tok,
                    caller,
                    ctx.db,
                    ctx.data_dir,
                )
                .await
                {
                    Ok((val, did_mutate)) => {
                        if did_mutate {
                            mutated = true;
                        }
                        Ok(McpToolOutput::structured(val))
                    }
                    Err(err) => Err(err),
                }
            } else if let Some(work_item_res) =
                crate::work_items::execute_mcp_work_items_tool(tool, &args, caller, ctx.db).await
            {
                match work_item_res {
                    Ok((val, did_mutate)) => {
                        if did_mutate {
                            mutated = true;
                        }
                        Ok(McpToolOutput::structured(val))
                    }
                    Err(err) => Err(err),
                }
            } else if let Some(computer_method) = map_computer_mcp_tool(tool) {
                execute_computer_mcp_tool(computer_method, &args, caller, ctx).await
            } else {
                return jsonrpc_err(
                    id,
                    StatusCode::OK,
                    -32602,
                    &format!("Unknown tool: {tool}"),
                    None,
                    ctx,
                );
            }
        }
    };

    match result {
        Ok(output) => {
            if mutated {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            jsonrpc_ok(id, output.into_tool_call_result(), ctx)
        }
        Err(err) => db_error_to_jsonrpc(id, err, ctx),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::DeskDb;
    use http::{HeaderMap, Method, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    use af_redact::encode_base64;

    use super::{handle, mcp_tools_list_payload};
    use crate::computer_use::ComputerUseManager;
    use crate::event_hub::Batch4State;
    use crate::routes_batch4::Batch4HttpContext;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("af-mcp-qa-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn migrations_dir() -> PathBuf {
        af_desk_db::test_support::migrations_dir()
    }

    async fn call_mcp_with_token(
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        computer_use: &Arc<ComputerUseManager>,
        bearer: &str,
        payload: Value,
    ) -> (StatusCode, Value) {
        let install_token = "mcp-qa-test-token";
        let mut headers = HeaderMap::new();
        headers.insert(
            http::header::AUTHORIZATION,
            format!("Bearer {bearer}").parse().expect("auth header"),
        );
        let body = serde_json::to_vec(&payload).expect("encode body");
        let batch3 = crate::routes_batch3::Batch3State::default();
        let ctx = Batch4HttpContext {
            db,
            realtime,
            computer_use,
            batch3: &batch3,
            data_dir: None,
            install_token,
            version: "0.2.0-test",
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            headers: &headers,
            body: &body,
        };
        let resp = handle(&Method::POST, &ctx).await;
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let parsed: Value = serde_json::from_slice(&bytes).expect("parse json");
        (status, parsed)
    }

    async fn call_mcp(
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        computer_use: &Arc<ComputerUseManager>,
        payload: Value,
    ) -> (StatusCode, Value) {
        call_mcp_with_token(db, realtime, computer_use, "mcp-qa-test-token", payload).await
    }

    #[test]
    fn mcp_catalog_exposes_qa_mobile_tools_and_base64_encodes_correctly() {
        let catalog = mcp_tools_list_payload();
        let names: Vec<&str> = catalog["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|item| item["name"].as_str())
            .collect();
        for tool in [
            "qa_mobile_devices",
            "qa_mobile_screenshot",
            "qa_mobile_boot",
        ] {
            assert!(names.contains(&tool), "missing MCP QA tool {tool}");
        }
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
    }

    #[tokio::test]
    async fn mcp_qa_mobile_tools_validate_inputs_and_enforce_policy() {
        let temp = unique_temp_dir("tools");
        let db = Arc::new(
            DeskDb::open(&temp.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let realtime = Arc::new(Batch4State::default());
        let computer_use = Arc::new(ComputerUseManager::new());

        let created = db
            .create_bot(&json!({
                "name": "QA Mobile Bot",
                "kind": "specialist",
                "autonomyLevel": 1
            }))
            .expect("create bot");
        let bot_id = created["botId"].as_str().expect("botId").to_string();

        let (st, bad_platform) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_screenshot",
                    "arguments": { "platform": "windows", "id": "emulator-5554" }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(bad_platform.get("result").is_none());
        assert_eq!(bad_platform["error"]["code"], -32602);
        assert_eq!(bad_platform["error"]["data"]["code"], "invalid_qa_platform");

        let (st, missing_id) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": { "platform": "android", "id": "   " }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(missing_id.get("result").is_none());
        assert_eq!(missing_id["error"]["code"], -32602);
        assert_eq!(missing_id["error"]["data"]["code"], "invalid_qa_device_id");

        let (st, bad_android_boot) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": { "platform": "android", "id": "emulator-5554" }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(bad_android_boot.get("result").is_none());
        assert_eq!(bad_android_boot["error"]["code"], -32602);
        assert_eq!(
            bad_android_boot["error"]["data"]["code"],
            "invalid_qa_device_id"
        );

        let (st, bad_ios_id) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_screenshot",
                    "arguments": { "platform": "ios", "id": "../bad-id" }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(bad_ios_id.get("result").is_none());
        assert_eq!(bad_ios_id["error"]["code"], -32602);

        let (st, boot_needs_approval) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": {
                        "platform": "android",
                        "id": "avd:Pixel_Test",
                        "botId": bot_id
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(boot_needs_approval["result"]["isError"], false);
        assert_eq!(
            boot_needs_approval["result"]["structuredContent"]["status"],
            "approval_required"
        );
        assert!(
            boot_needs_approval["result"]["structuredContent"]["approvalId"]
                .as_str()
                .is_some()
        );

        let (st, devices_resp) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_devices",
                    "arguments": {}
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            devices_resp["result"]["structuredContent"]["devices"]
                .as_array()
                .is_some()
        );

        let approval_id = boot_needs_approval["result"]["structuredContent"]["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string();

        let (st, pending_retry) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": {
                        "platform": "android",
                        "id": "avd:Pixel_Test",
                        "botId": bot_id,
                        "approvalId": approval_id
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(pending_retry["result"]["isError"], true);
        assert_eq!(
            pending_retry["result"]["structuredContent"]["status"],
            "denied"
        );
        assert_eq!(
            pending_retry["result"]["structuredContent"]["reason"],
            "approval_not_approved"
        );

        db.approve_bot_approval_only(&bot_id, &approval_id, "local-human")
            .expect("human approves qa boot");

        let (_, approved_call) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": {
                        "platform": "android",
                        "deviceId": "avd:Pixel_Test",
                        "botId": bot_id,
                        "approvalId": approval_id
                    }
                }
            }),
        )
        .await;
        let denied_reason = approved_call["result"]["structuredContent"]["reason"]
            .as_str()
            .unwrap_or_default();
        assert_ne!(denied_reason, "approval_payload_mismatch");
        assert_ne!(denied_reason, "approval_already_consumed_or_mismatched");
        assert_ne!(denied_reason, "approval_not_approved");

        let consumed_status: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )
                .map_err(af_desk_db::DbError::from)
            })
            .expect("query approval status");
        assert_eq!(consumed_status, "consumed");

        let (st, second_reuse) = call_mcp(
            &db,
            &realtime,
            &computer_use,
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": {
                        "platform": "android",
                        "id": "avd:Pixel_Test",
                        "botId": bot_id,
                        "approvalId": approval_id
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(second_reuse["result"]["isError"], true);
        assert_eq!(
            second_reuse["result"]["structuredContent"]["status"],
            "denied"
        );

        let bot_b = db
            .create_bot(&json!({
                "name": "Higher Autonomy Bot",
                "kind": "specialist",
                "autonomyLevel": 3
            }))
            .expect("create bot b")["botId"]
            .as_str()
            .expect("bot b id")
            .to_string();
        db.issue_mcp_token("scoped-bot-a-token", "bot", &bot_id, None)
            .expect("issue scoped token");
        db.issue_mcp_token(
            "unbound-session-token",
            "session",
            "nonexistent-session",
            None,
        )
        .expect("issue unbound token");

        let (st, impersonate_cu) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-bot-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "computer_list_apps",
                    "arguments": { "botId": bot_b }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(impersonate_cu.get("result").is_none());
        assert_eq!(impersonate_cu["error"]["code"], -32003);
        assert_eq!(
            impersonate_cu["error"]["data"]["code"],
            "mcp_bot_scope_mismatch"
        );

        let (st, impersonate_qa) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-bot-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": {
                        "platform": "android",
                        "id": "avd:Pixel_Test",
                        "botId": bot_b
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(impersonate_qa.get("result").is_none());
        assert_eq!(impersonate_qa["error"]["code"], -32003);
        assert_eq!(
            impersonate_qa["error"]["data"]["code"],
            "mcp_bot_scope_mismatch"
        );

        let (st, unbound_err) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "unbound-session-token",
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "computer_list_apps",
                    "arguments": { "botId": bot_b }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(unbound_err.get("result").is_none());
        assert_eq!(unbound_err["error"]["code"], -32003);
        assert_eq!(
            unbound_err["error"]["data"]["code"],
            "mcp_bot_scope_required"
        );

        let (st, own_bot_boot) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-bot-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "qa_mobile_boot",
                    "arguments": {
                        "platform": "android",
                        "id": "avd:Pixel_Test"
                    }
                }
            }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            own_bot_boot["result"]["structuredContent"]["status"],
            "approval_required"
        );

        let _ = fs::remove_dir_all(&temp);
    }

    #[tokio::test]
    async fn mcp_work_items_enforces_session_scope_and_agent_privileges() {
        let temp = unique_temp_dir("work-items-scope");
        let db = Arc::new(
            DeskDb::open(&temp.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let realtime = Arc::new(Batch4State::default());
        let computer_use = Arc::new(ComputerUseManager::new());

        let (sess_a, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create sess b");

        db.upsert_session_work_item(
            &sess_b.id,
            af_desk_db::UpsertSessionWorkItemInput {
                id: Some("wi-secret".to_string()),
                title: "Session B private task".to_string(),
                verbatim_constraint: Some("Keep private".to_string()),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("seed sess b item");

        db.issue_mcp_token("scoped-sess-a-token", "session", &sess_a.id, None)
            .expect("issue sess a token");
        db.issue_mcp_token("empty-scope-token", "session", "", None)
            .expect("issue empty scope token");

        for (req_id, tool_name, arguments) in [
            (
                101,
                "desk_session_work_items_list",
                json!({ "sessionId": sess_b.id }),
            ),
            (
                102,
                "desk_session_work_items_upsert",
                json!({
                    "sessionId": sess_b.id,
                    "id": "wi-injected",
                    "title": "Injected cross-session task"
                }),
            ),
            (
                103,
                "desk_session_work_items_transition",
                json!({
                    "sessionId": sess_b.id,
                    "itemId": "wi-secret",
                    "status": "in_progress"
                }),
            ),
        ] {
            let (st, resp) = call_mcp_with_token(
                &db,
                &realtime,
                &computer_use,
                "scoped-sess-a-token",
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "method": "tools/call",
                    "params": {
                        "name": tool_name,
                        "arguments": arguments
                    }
                }),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "tool={tool_name} resp={resp}");
            assert!(resp.get("result").is_none(), "tool={tool_name} resp={resp}");
            assert_eq!(
                resp["error"]["code"], -32003,
                "tool={tool_name} resp={resp}"
            );
            assert_eq!(
                resp["error"]["data"]["code"], "mcp_session_scope_mismatch",
                "tool={tool_name} resp={resp}"
            );
        }

        let (st_empty, empty_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "empty-scope-token",
            json!({
                "jsonrpc": "2.0",
                "id": 104,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_list",
                    "arguments": { "sessionId": sess_a.id }
                }
            }),
        )
        .await;
        assert_eq!(st_empty, StatusCode::OK);
        assert!(empty_resp.get("result").is_none());
        assert_eq!(empty_resp["error"]["code"], -32003);
        assert_eq!(
            empty_resp["error"]["data"]["code"],
            "mcp_session_scope_mismatch"
        );

        let (st_own_upsert, own_upsert) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 105,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "id": "wi-own",
                        "title": "Own session task",
                        "verbatimConstraint": "Original constraint",
                        "expectedRevision": 0
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_own_upsert, StatusCode::OK, "resp={own_upsert}");

        let (st_own_list, own_list) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 106,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_list",
                    "arguments": { "sessionId": sess_a.id }
                }
            }),
        )
        .await;
        assert_eq!(st_own_list, StatusCode::OK);
        assert_eq!(
            own_list["result"]["structuredContent"]["workItems"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );

        let (st_spoof, spoof_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 107,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "itemId": "wi-own",
                        "status": "verified_done",
                        "evidenceRef": "user_confirmed",
                        "expectedRevision": 1
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_spoof, StatusCode::OK);
        assert!(spoof_resp.get("result").is_none());
        assert_eq!(spoof_resp["error"]["code"], -32003);
        assert_eq!(
            spoof_resp["error"]["data"]["code"],
            "mcp_user_confirmed_forbidden"
        );

        let (st_drop, drop_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 108,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "itemId": "wi-own",
                        "status": "dropped_by_user",
                        "expectedRevision": 1
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_drop, StatusCode::OK);
        assert!(drop_resp.get("result").is_none());
        assert_eq!(drop_resp["error"]["code"], -32003);
        assert_eq!(drop_resp["error"]["data"]["code"], "mcp_user_only_status");

        let (st_mut_c, mut_c_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 109,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "id": "wi-own",
                        "title": "Own session task",
                        "verbatimConstraint": "Tampered constraint",
                        "expectedRevision": 1
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_mut_c, StatusCode::OK);
        assert!(mut_c_resp.get("result").is_none());
        assert_eq!(mut_c_resp["error"]["code"], -32003);
        assert_eq!(
            mut_c_resp["error"]["data"]["code"],
            "mcp_constraint_immutable"
        );

        let (st_self_done, self_done_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 110,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "itemId": "wi-own",
                        "status": "verified_done",
                        "evidenceRef": "cargo test -p af-desk-db PASS",
                        "expectedRevision": 1
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_self_done, StatusCode::OK, "resp={self_done_resp}");
        assert!(self_done_resp.get("result").is_none());
        assert_eq!(self_done_resp["error"]["code"], -32003);
        assert_eq!(
            self_done_resp["error"]["data"]["code"],
            "mcp_user_only_status"
        );

        let (st_create_done, create_done_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 1101,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "id": "wi-self-done",
                        "title": "Self completed via MCP",
                        "status": "verified_done",
                        "evidenceRef": "cargo test -p af-desk-db PASS",
                        "expectedRevision": 0
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_create_done, StatusCode::OK, "resp={create_done_resp}");
        assert!(create_done_resp.get("result").is_none());
        assert_eq!(create_done_resp["error"]["code"], -32003);
        assert_eq!(
            create_done_resp["error"]["data"]["code"],
            "mcp_user_only_status"
        );

        let (done_by_host, _) = db
            .transition_session_work_item(
                &sess_a.id,
                "wi-own",
                af_desk_db::TransitionSessionWorkItemInput {
                    status: Some(af_desk_db::WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                    evidence_ref: Some(Some("user_confirmed".to_string())),
                    expected_revision: Some(1),
                    actor: af_desk_db::WorkItemActor::UserHost,
                    ..Default::default()
                },
            )
            .expect("user host confirms verified_done");
        assert_eq!(
            done_by_host.status,
            af_desk_db::WORK_ITEM_STATUS_VERIFIED_DONE
        );

        let (st_terminal_mut, terminal_mut_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 1102,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "id": "wi-own",
                        "title": "Tampered after verified_done",
                        "expectedRevision": 2
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_terminal_mut, StatusCode::OK, "resp={terminal_mut_resp}");
        assert!(terminal_mut_resp.get("result").is_none());
        assert_eq!(terminal_mut_resp["error"]["code"], -32003);
        assert_eq!(
            terminal_mut_resp["error"]["data"]["code"],
            "mcp_terminal_status_locked"
        );

        let (st_reopen, reopen_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 111,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "itemId": "wi-own",
                        "status": "open",
                        "expectedRevision": 2
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_reopen, StatusCode::OK);
        assert!(reopen_resp.get("result").is_none());
        assert_eq!(reopen_resp["error"]["code"], -32003);
        assert_eq!(
            reopen_resp["error"]["data"]["code"],
            "mcp_terminal_status_locked"
        );

        let (st_same_trans, same_trans_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 1111,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "itemId": "wi-own",
                        "status": "verified_done",
                        "title": "Tampered title",
                        "evidenceRef": "tampered",
                        "expectedRevision": 2
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_same_trans, StatusCode::OK, "resp={same_trans_resp}");
        assert!(same_trans_resp.get("result").is_none());
        assert_eq!(same_trans_resp["error"]["code"], -32003);
        assert_eq!(
            same_trans_resp["error"]["data"]["code"],
            "mcp_terminal_status_locked"
        );

        let (st_same_upsert, same_upsert_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 1112,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "id": "wi-own",
                        "title": "Tampered upsert title",
                        "evidenceRef": "tampered",
                        "expectedRevision": 2
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_same_upsert, StatusCode::OK, "resp={same_upsert_resp}");
        assert!(same_upsert_resp.get("result").is_none());
        assert_eq!(same_upsert_resp["error"]["code"], -32003);
        assert_eq!(
            same_upsert_resp["error"]["data"]["code"],
            "mcp_terminal_status_locked"
        );

        let a_items = db.list_session_work_items(&sess_a.id).expect("list a");
        assert_eq!(a_items.len(), 1);
        assert_eq!(a_items[0].title, "Own session task");
        assert_eq!(a_items[0].evidence_ref.as_deref(), Some("user_confirmed"));

        let b_items = db.list_session_work_items(&sess_b.id).expect("list b");
        assert_eq!(b_items.len(), 1);
        assert_eq!(b_items[0].id, "wi-secret");
        assert_eq!(b_items[0].status, "open");

        db.set_session_archived(&sess_a.id, true)
            .expect("archive sess a");
        let (st_arch_list, arch_list) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 112,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_list",
                    "arguments": { "sessionId": sess_a.id }
                }
            }),
        )
        .await;
        assert_eq!(st_arch_list, StatusCode::OK, "resp={arch_list}");

        let (st_arch_upsert, arch_upsert) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 113,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "id": "wi-after-archive",
                        "title": "Should be blocked"
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_arch_upsert, StatusCode::OK, "resp={arch_upsert}");
        assert!(arch_upsert.get("result").is_none());
        assert_eq!(arch_upsert["error"]["code"], -32009);
        assert_eq!(arch_upsert["error"]["data"]["code"], "session_archived");

        let (st_arch_trans, arch_trans) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "scoped-sess-a-token",
            json!({
                "jsonrpc": "2.0",
                "id": 114,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "sessionId": sess_a.id,
                        "itemId": "wi-own",
                        "status": "in_progress"
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_arch_trans, StatusCode::OK, "resp={arch_trans}");
        assert!(arch_trans.get("result").is_none());
        assert_eq!(arch_trans["error"]["code"], -32009);
        assert_eq!(arch_trans["error"]["data"]["code"], "session_archived");

        let _ = fs::remove_dir_all(&temp);
    }

    #[tokio::test]
    async fn mcp_session_scoped_token_restricts_tools_autobinds_session_id_and_batches_atomically()
    {
        let temp = unique_temp_dir("work-items-session-scoped");
        let db = Arc::new(
            DeskDb::open(&temp.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let realtime = Arc::new(Batch4State::default());
        let computer_use = Arc::new(ComputerUseManager::new());

        let (sess_a, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create sess a");
        let (sess_b, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create sess b");

        db.issue_mcp_token(
            "session-scope-a",
            crate::work_items::MCP_ROLE_SESSION_WORK_ITEMS,
            &sess_a.id,
            None,
        )
        .expect("issue session token");

        let (st_list, list_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "session-scope-a",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        )
        .await;
        assert_eq!(st_list, StatusCode::OK, "resp={list_resp}");
        let tool_names: Vec<&str> = list_resp["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(
            tool_names,
            vec![
                "desk_session_work_items_list",
                "desk_session_work_items_upsert",
                "desk_session_work_items_transition",
            ]
        );

        for (req_id, forbidden_tool) in [
            (2, "desk_bots_estop"),
            (3, "desk.snapshot"),
            (4, "desk_sessions_list"),
        ] {
            let (st_deny, deny_resp) = call_mcp_with_token(
                &db,
                &realtime,
                &computer_use,
                "session-scope-a",
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "method": "tools/call",
                    "params": { "name": forbidden_tool, "arguments": {} }
                }),
            )
            .await;
            assert_eq!(
                st_deny,
                StatusCode::OK,
                "tool={forbidden_tool} resp={deny_resp}"
            );
            assert!(
                deny_resp.get("result").is_none(),
                "tool={forbidden_tool} resp={deny_resp}"
            );
            assert_eq!(
                deny_resp["error"]["code"], -32003,
                "tool={forbidden_tool} resp={deny_resp}"
            );
            assert_eq!(
                deny_resp["error"]["data"]["code"],
                "mcp_tool_not_allowed_for_scope"
            );
        }

        let (st_batch_ok, batch_ok) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "session-scope-a",
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "items": [
                            { "id": "wi-1", "originTurnSeq": 1, "title": "Task 1", "verbatimConstraint": "Rule 1", "expectedRevision": 0 },
                            { "id": "wi-2", "originTurnSeq": 1, "title": "Task 2", "expectedRevision": 0 },
                            { "id": "wi-3", "originTurnSeq": 2, "title": "Task 3", "status": "blocked", "expectedRevision": 0 },
                            { "id": "wi-4", "originTurnSeq": 2, "title": "Task 4", "expectedRevision": 0 },
                            { "id": "wi-5", "originTurnSeq": 3, "title": "Task 5", "expectedRevision": 0 }
                        ]
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_batch_ok, StatusCode::OK, "resp={batch_ok}");
        assert_eq!(
            batch_ok["result"]["structuredContent"]["sessionId"],
            sess_a.id
        );
        assert_eq!(batch_ok["result"]["structuredContent"]["createdCount"], 5);

        let (st_batch_fail, batch_fail) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "session-scope-a",
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": {
                        "items": [
                            { "id": "wi-rollback-1", "title": "Should roll back", "expectedRevision": 0 },
                            { "id": "wi-rollback-2", "title": "   ", "expectedRevision": 0 }
                        ]
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_batch_fail, StatusCode::OK, "resp={batch_fail}");
        assert!(batch_fail.get("result").is_none(), "resp={batch_fail}");
        assert_eq!(batch_fail["error"]["code"], -32602, "resp={batch_fail}");
        assert_eq!(
            db.list_session_work_items(&sess_a.id)
                .expect("list after rollback")
                .len(),
            5
        );

        let (st_trans, trans_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "session-scope-a",
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "itemId": "wi-5",
                        "status": "in_progress",
                        "expectedRevision": 1
                    }
                }
            }),
        )
        .await;
        assert_eq!(st_trans, StatusCode::OK, "resp={trans_resp}");

        let (st_omitted_list, omitted_list) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "session-scope-a",
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "desk.session.work_items.list",
                    "arguments": {}
                }
            }),
        )
        .await;
        assert_eq!(st_omitted_list, StatusCode::OK, "resp={omitted_list}");
        let ids: Vec<&str> = omitted_list["result"]["structuredContent"]["workItems"]
            .as_array()
            .expect("workItems array")
            .iter()
            .filter_map(|i| i["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["wi-5", "wi-3", "wi-1", "wi-2", "wi-4"]);

        let (st_cross, cross_resp) = call_mcp_with_token(
            &db,
            &realtime,
            &computer_use,
            "session-scope-a",
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_list",
                    "arguments": { "sessionId": sess_b.id }
                }
            }),
        )
        .await;
        assert_eq!(st_cross, StatusCode::OK, "resp={cross_resp}");
        assert!(cross_resp.get("result").is_none(), "resp={cross_resp}");
        assert_eq!(cross_resp["error"]["code"], -32003, "resp={cross_resp}");
        assert_eq!(
            cross_resp["error"]["data"]["code"],
            "mcp_session_scope_mismatch"
        );

        let _ = fs::remove_dir_all(&temp);
    }

    async fn call_mcp_with_data_dir(
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        computer_use: &Arc<ComputerUseManager>,
        batch3: &crate::routes_batch3::Batch3State,
        data_dir: &std::path::Path,
        bearer: &str,
        payload: Value,
    ) -> (StatusCode, Value) {
        let install_token = "mcp-qa-test-token";
        let mut headers = HeaderMap::new();
        headers.insert(
            http::header::AUTHORIZATION,
            format!("Bearer {bearer}").parse().expect("auth header"),
        );
        let body = serde_json::to_vec(&payload).expect("encode body");
        let ctx = Batch4HttpContext {
            db,
            realtime,
            computer_use,
            batch3,
            data_dir: Some(data_dir),
            install_token,
            version: "0.2.0-test",
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            headers: &headers,
            body: &body,
        };
        let resp = handle(&Method::POST, &ctx).await;
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let parsed: Value = serde_json::from_slice(&bytes).expect("parse json");
        (status, parsed)
    }

    #[tokio::test]
    async fn side_chat_deliver_to_parent_enforces_scope_idempotency_queue_and_policy() {
        let temp = unique_temp_dir("side-chat-deliver");
        let db = Arc::new(
            DeskDb::open(&temp.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let realtime = Arc::new(Batch4State::default());
        let computer_use = Arc::new(ComputerUseManager::new());
        let batch3 = crate::routes_batch3::Batch3State::default();
        let noop_cli = temp.join("noop-provider-cli.sh");
        fs::write(&noop_cli, "#!/bin/sh\nexit 0\n").expect("write noop cli");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&noop_cli).expect("stat noop").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&noop_cli, perms).expect("chmod noop");
        }
        *batch3.env.test_provider_bin.lock().expect("lock") = Some(noop_cli);
        batch3.env.set_host_mode(Some(
            crate::routes_wave0::HostRuntimeState::new(af_protocol::host_mode::HostMode::Normal)
                .mode_handle(),
        ));
        let schema = super::side_chat_deliver_output_schema();
        for desc in super::side_chat_deliver_tool_descriptors() {
            crate::mcp_contract::validate_codemode_tool_descriptor(&desc, "deliver_to_parent")
                .expect("valid codemode descriptor");
        }
        assert!(af_desk_db::write_sessions::is_reserved_client_message_id(
            "side-chat-deliver:abc"
        ));

        let (proj_a, _) = db
            .create_project(
                &json!({ "name": "ProjA", "path": temp.join("proj-a").to_string_lossy() }),
            )
            .expect("proj a");
        let (proj_b, _) = db
            .create_project(
                &json!({ "name": "ProjB", "path": temp.join("proj-b").to_string_lossy() }),
            )
            .expect("proj b");
        fs::create_dir_all(temp.join("proj-a")).expect("mkdir a");
        fs::create_dir_all(temp.join("proj-b")).expect("mkdir b");

        let (parent, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a.id,
                    "provider": "claude",
                    "role": "agent",
                    "autonomy": "full",
                    "cwd": temp.join("proj-a").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("parent");
        let (side_chat, _) = db
            .create_side_chat_session(
                &parent.id,
                &json!({ "question": "Check the fix plan" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("side chat");
        db.set_policy_flag(
            &crate::policy_shadow::last_turn_provenance_key(&parent.id),
            &crate::policy_shadow::TurnProvenance::for_actor("owner").encode(),
        )
        .expect("parent owner provenance");
        db.set_policy_flag(
            &crate::policy_shadow::last_turn_provenance_key(&side_chat.id),
            &crate::policy_shadow::TurnProvenance::for_actor("owner").encode(),
        )
        .expect("side chat owner provenance");

        db.issue_mcp_token(
            "tok-side-chat",
            "session_side_chat_deliver",
            &side_chat.id,
            Some(&proj_a.id),
        )
        .expect("issue side chat token");
        db.issue_mcp_token(
            "tok-work-items",
            "session_work_items",
            &parent.id,
            Some(&proj_a.id),
        )
        .expect("issue wi token");
        db.issue_mcp_token(
            "tok-forged-non-side-chat",
            "session_side_chat_deliver",
            &parent.id,
            Some(&proj_a.id),
        )
        .expect("issue forged token");

        let (_, list_side) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        )
        .await;
        let side_names: Vec<&str> = list_side["result"]["tools"]
            .as_array()
            .expect("side tools")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(side_names, vec!["deliver_to_parent"]);

        let (_, list_host) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "mcp-qa-test-token",
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        )
        .await;
        assert!(
            !list_host["result"]["tools"]
                .as_array()
                .expect("host tools")
                .iter()
                .any(|t| t["name"] == "deliver_to_parent")
        );

        let (_, host_call_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "mcp-qa-test-token",
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "should fail" }
                }
            }),
        )
        .await;
        crate::mcp_contract::validate_tool_call_result_envelope(
            &host_call_resp["result"],
            &schema,
            "install token",
        )
        .expect("valid error envelope");
        assert_eq!(
            host_call_resp["result"]["structuredContent"]["error"]["code"],
            "mcp_tool_not_allowed_for_scope",
            "install token: {host_call_resp}"
        );

        let (_, wi_call_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-work-items",
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "should fail" }
                }
            }),
        )
        .await;
        assert_eq!(wi_call_resp["error"]["code"], -32003, "{wi_call_resp}");
        assert_eq!(
            wi_call_resp["error"]["data"]["code"], "mcp_tool_not_allowed_for_scope",
            "{wi_call_resp}"
        );

        let (_, spoof_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "hello", "sessionId": proj_b.id }
                }
            }),
        )
        .await;
        assert_eq!(
            spoof_resp["result"]["structuredContent"]["error"]["code"],
            "invalid_params"
        );

        let (_, secret_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "use sk-proj-abcdefghijklmnopqrstuvwxyz123456" }
                }
            }),
        )
        .await;
        assert_eq!(
            secret_resp["result"]["structuredContent"]["error"]["code"],
            "secret_in_content"
        );

        let (_, non_side_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-forged-non-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "forged caller" }
                }
            }),
        )
        .await;
        assert_eq!(
            non_side_resp["result"]["structuredContent"]["error"]["code"],
            "not_side_chat"
        );

        let (cross_parent, _) = db
            .create_session(
                &json!({
                    "projectId": proj_b.id,
                    "provider": "claude",
                    "role": "agent",
                    "cwd": temp.join("proj-b").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("cross parent");
        let (cross_side, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a.id,
                    "provider": "claude",
                    "role": "agent",
                    "autonomy": "read_only",
                    "parentSessionId": cross_parent.id,
                    "forkedFrom": { "sessionId": cross_parent.id, "kind": "side_chat" },
                    "cwd": temp.join("proj-a").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("cross side");
        db.issue_mcp_token(
            "tok-cross-side",
            "session_side_chat_deliver",
            &cross_side.id,
            Some(&proj_a.id),
        )
        .expect("issue cross token");
        let (_, cross_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-cross-side",
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "cross project" }
                }
            }),
        )
        .await;
        assert_eq!(
            cross_resp["result"]["structuredContent"]["error"]["code"],
            "cross_project_parent_forbidden"
        );

        let active_parent_turn = db
            .append_session_turn_guarded(
                &parent.id,
                "messages",
                &json!({ "input": { "text": "parent active work" } }),
                (
                    None,
                    &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                ),
                None,
                af_desk_db::write_sessions::TurnOrigin::Owner,
            )
            .expect("active parent turn");
        let (parent_cancel_tx, _parent_cancel_rx) = tokio::sync::oneshot::channel();
        batch3
            .session
            .active_turns
            .lock()
            .expect("active_turns lock")
            .insert(
                parent.id.clone(),
                crate::runtime_state::ActiveTurnHandle {
                    turn_id: active_parent_turn["turnId"]
                        .as_str()
                        .expect("turn id")
                        .to_string(),
                    cancel_tx: parent_cancel_tx,
                    done_rx: None,
                    cli_settled_rx: None,
                    af_bound: false,
                },
            );

        let (_, queued_first) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": {
                        "message": "Approved, proceed with the fix",
                        "idempotencyKey": "k-1"
                    }
                }
            }),
        )
        .await;
        crate::mcp_contract::validate_tool_call_result_envelope(
            &queued_first["result"],
            &schema,
            "queued_first",
        )
        .expect("valid ok envelope");
        let first_data = &queued_first["result"]["structuredContent"]["data"];
        assert_eq!(first_data["deliveryStatus"], "queued");
        assert_eq!(first_data["duplicate"], false);
        assert_eq!(first_data["parentSessionId"], parent.id);
        assert_eq!(first_data["sideChatSessionId"], side_chat.id);
        assert!(
            first_data["clientMessageId"]
                .as_str()
                .is_some_and(|s| s.starts_with("side-chat-deliver:"))
        );

        let (_, queued_dup) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": {
                        "message": "Approved, proceed with the fix",
                        "idempotencyKey": "k-1"
                    }
                }
            }),
        )
        .await;
        crate::mcp_contract::validate_tool_call_result_envelope(
            &queued_dup["result"],
            &schema,
            "queued_dup",
        )
        .expect("valid dup envelope");
        let dup_data = &queued_dup["result"]["structuredContent"]["data"];
        assert_eq!(dup_data["duplicate"], true);
        assert_eq!(dup_data["turnId"], first_data["turnId"]);
        assert_eq!(dup_data["itemId"], first_data["itemId"]);

        let parent_turns = db.list_turns(&parent.id).expect("parent turns");
        assert_eq!(parent_turns.len(), 2, "must not duplicate queued turn");
        let parent_items = db.list_items(&parent.id).expect("parent items");
        let delivered_item = parent_items
            .iter()
            .find(|i| i.item["id"] == first_data["itemId"].as_str().expect("item id"))
            .expect("delivered item");
        assert_eq!(
            delivered_item.item["sideChatDelivery"]["sessionId"],
            side_chat.id
        );
        let delivered_text = delivered_item.item["input"]["text"]
            .as_str()
            .expect("delivered text");
        let short_id: String = side_chat.id.chars().take(8).collect();
        assert!(delivered_text.starts_with(&format!("[From side chat {short_id}]")));

        let (_, conflict_key) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": {
                        "message": "Different payload same key",
                        "idempotencyKey": "k-1"
                    }
                }
            }),
        )
        .await;
        assert_eq!(
            conflict_key["result"]["structuredContent"]["error"]["code"],
            "idempotency_key_conflict"
        );

        db.set_estop(true).expect("enable estop");
        let (_, estop_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "blocked by estop" }
                }
            }),
        )
        .await;
        assert_eq!(
            estop_resp["result"]["structuredContent"]["error"]["code"],
            "estop_active"
        );
        db.set_estop(false).expect("disable estop");

        let (arch_parent, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a.id,
                    "provider": "claude",
                    "role": "agent",
                    "cwd": temp.join("proj-a").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("arch parent");
        let (arch_side, _) = db
            .create_side_chat_session(
                &arch_parent.id,
                &json!({ "question": "Check archive" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("arch side");
        db.issue_mcp_token(
            "tok-arch-side",
            "session_side_chat_deliver",
            &arch_side.id,
            Some(&proj_a.id),
        )
        .expect("issue arch side token");
        db.set_session_archived(&arch_parent.id, true)
            .expect("archive parent");
        let (_, arch_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-arch-side",
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "to archived parent" }
                }
            }),
        )
        .await;
        assert_eq!(
            arch_resp["result"]["structuredContent"]["error"]["code"],
            "session_archived"
        );

        let (idle_parent, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a.id,
                    "provider": "claude",
                    "role": "agent",
                    "autonomy": "full",
                    "cwd": temp.join("proj-a").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("idle parent");
        let (idle_side, _) = db
            .create_side_chat_session(
                &idle_parent.id,
                &json!({ "question": "Ready to send" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("idle side");
        db.set_policy_flag(
            &crate::policy_shadow::last_turn_provenance_key(&idle_parent.id),
            &crate::policy_shadow::TurnProvenance::for_actor("owner").encode(),
        )
        .expect("idle parent owner prov");
        db.set_policy_flag(
            &crate::policy_shadow::last_turn_provenance_key(&idle_side.id),
            &crate::policy_shadow::TurnProvenance::for_actor("owner").encode(),
        )
        .expect("idle side owner prov");
        db.issue_mcp_token(
            "tok-idle-side",
            "session_side_chat_deliver",
            &idle_side.id,
            Some(&proj_a.id),
        )
        .expect("issue idle side token");
        let (_, started_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-idle-side",
            json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "Start now" }
                }
            }),
        )
        .await;
        crate::mcp_contract::validate_tool_call_result_envelope(
            &started_resp["result"],
            &schema,
            "started",
        )
        .expect("valid started envelope");
        assert_eq!(
            started_resp["result"]["structuredContent"]["data"]["deliveryStatus"],
            "started"
        );
        let narrowed_prov = crate::policy_shadow::get_last_turn_provenance_db(&db, &idle_parent.id)
            .expect("narrowed provenance");
        assert!(!narrowed_prov.attended);
        assert_ne!(
            narrowed_prov.grant,
            af_protocol::policy::ElevationGrant::Owner
        );
        let _ = crate::session_runner::cancel_active_turn(&batch3.session, &idle_parent.id);

        let (_, null_key_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-side-chat",
            json!({
                "jsonrpc": "2.0",
                "id": 14,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "null key test", "idempotencyKey": null }
                }
            }),
        )
        .await;
        assert_eq!(
            null_key_resp["result"]["structuredContent"]["error"]["code"],
            "invalid_params"
        );

        let reserved_err = db
            .append_session_turn_guarded(
                &parent.id,
                "messages",
                &json!({
                    "input": { "text": "spoofed" },
                    "clientMessageId": "side-chat-deliver:spoof"
                }),
                (
                    None,
                    &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                ),
                None,
                af_desk_db::write_sessions::TurnOrigin::Owner,
            )
            .expect_err("reserved prefix must fail");
        assert!(matches!(
            reserved_err,
            af_desk_db::DbError::InvalidInput { code, .. } if code == "invalid_client_message_id"
        ));

        let (rec_parent, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a.id,
                    "provider": "claude",
                    "role": "agent",
                    "cwd": temp.join("proj-a").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("rec parent");
        let (rec_side, _) = db
            .create_side_chat_session(
                &rec_parent.id,
                &json!({ "question": "Recovery retry test" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("rec side");
        let orig_side_turn = db
            .append_session_turn_guarded(
                &rec_side.id,
                "messages",
                &json!({ "input": { "text": "Original request" } }),
                (
                    None,
                    &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                ),
                None,
                af_desk_db::write_sessions::TurnOrigin::Owner,
            )
            .expect("orig side turn");
        let orig_side_turn_id = orig_side_turn["turnId"]
            .as_str()
            .expect("orig turn id")
            .to_string();
        db.issue_mcp_token(
            "tok-rec-side",
            "session_side_chat_deliver",
            &rec_side.id,
            Some(&proj_a.id),
        )
        .expect("issue rec token");
        let (rec_cancel_tx, _rec_cancel_rx) = tokio::sync::oneshot::channel();
        let rec_busy = db
            .append_session_turn_guarded(
                &rec_parent.id,
                "messages",
                &json!({ "input": { "text": "keep rec parent busy" } }),
                (
                    None,
                    &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                ),
                None,
                af_desk_db::write_sessions::TurnOrigin::Owner,
            )
            .expect("rec busy");
        batch3
            .session
            .active_turns
            .lock()
            .expect("active_turns lock")
            .insert(
                rec_parent.id.clone(),
                crate::runtime_state::ActiveTurnHandle {
                    turn_id: rec_busy["turnId"].as_str().expect("turn id").to_string(),
                    cancel_tx: rec_cancel_tx,
                    done_rx: None,
                    cli_settled_rx: None,
                    af_bound: false,
                },
            );
        let (_, rec_first) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-rec-side",
            json!({
                "jsonrpc": "2.0",
                "id": 15,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "Approve after recovery" }
                }
            }),
        )
        .await;
        assert_eq!(
            rec_first["result"]["structuredContent"]["data"]["duplicate"],
            false
        );
        db.fail_session_turn(
            &rec_side.id,
            orig_side_turn["threadId"].as_str().expect("thread id"),
            &orig_side_turn_id,
            "interrupted",
            "simulated crash",
            None,
        )
        .expect("fail orig side turn");
        db.resume_session_recovery_for_turn(&rec_side.id, Some(&orig_side_turn_id))
            .expect("queue resume recovery");
        let (_, rec_retry) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            "tok-rec-side",
            json!({
                "jsonrpc": "2.0",
                "id": 16,
                "method": "tools/call",
                "params": {
                    "name": "deliver_to_parent",
                    "arguments": { "message": "Approve after recovery" }
                }
            }),
        )
        .await;
        let rec_first_data = &rec_first["result"]["structuredContent"]["data"];
        let rec_retry_data = &rec_retry["result"]["structuredContent"]["data"];
        assert_eq!(rec_retry_data["duplicate"], true, "{rec_retry}");
        assert_eq!(rec_retry_data["turnId"], rec_first_data["turnId"]);
        assert_eq!(rec_retry_data["itemId"], rec_first_data["itemId"]);
        assert_eq!(db.list_turns(&rec_parent.id).expect("rec turns").len(), 2);

        let (arch_proj, _) = db
            .create_project(&json!({
                "name": "ArchProj",
                "path": temp.join("proj-arch").to_string_lossy()
            }))
            .expect("arch proj");
        let (arch_proj_parent, _) = db
            .create_session(
                &json!({
                    "projectId": arch_proj.id,
                    "provider": "claude",
                    "role": "agent",
                    "cwd": temp.join("proj-arch").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("arch proj parent");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET archived_at = '2026-12-27T00:00:00Z' WHERE id = ?1",
                [&arch_proj.id],
            )?;
            Ok(())
        })
        .expect("archive project");
        let arch_proj_narrow = |prev: &str| Some(prev.to_string());
        let arch_proj_prior = af_desk_db::write_sessions::PriorFlagNarrow {
            key: "last_turn_prov:arch-proj-test",
            narrow: &arch_proj_narrow,
        };
        let arch_proj_err = db
            .append_session_turn_from_side_chat(
                &arch_proj_parent.id,
                &json!({ "input": { "text": "must fail" } }),
                None,
                &arch_proj_prior,
                &json!({ "sessionId": "sc-arch", "title": "t", "turnId": null }),
            )
            .expect_err("archived project must fail inside write tx");
        assert!(matches!(
            arch_proj_err,
            af_desk_db::DbError::Conflict { code, .. } if code == "project_archived"
        ));

        let (pm_parent, _) = db
            .create_session(
                &json!({
                    "projectId": proj_a.id,
                    "provider": "claude",
                    "role": "pm",
                    "cwd": temp.join("proj-a").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("pm parent");
        db.set_session_archived(&pm_parent.id, true)
            .expect("archive pm");
        let pm_arch_err = db
            .append_session_turn_from_side_chat(
                &pm_parent.id,
                &json!({ "input": { "text": "must fail" } }),
                None,
                &arch_proj_prior,
                &json!({ "sessionId": "sc-pm", "title": "t", "turnId": null }),
            )
            .expect_err("archived pm parent must fail inside write tx");
        assert!(matches!(
            pm_arch_err,
            af_desk_db::DbError::Conflict { code, .. } if code == "role_session_archived"
        ));

        let _ = db.revoke_all_session_work_items_tokens().expect("revoke");
        assert_eq!(db.verify_mcp_token("tok-side-chat").expect("verify"), None);

        let _ = fs::remove_dir_all(&temp);
    }

    #[tokio::test]
    async fn mcp_fallback_todo_enforces_scope_isolation_guards_and_six_op_lifecycle() {
        let temp = unique_temp_dir("fallback-todo-mcp");
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db"));
        let realtime = Arc::new(Batch4State::default());
        let computer_use = Arc::new(ComputerUseManager::new());
        let batch3 = crate::routes_batch3::Batch3State::default();
        batch3
            .session
            .set_local_mcp_endpoint(Some("http://127.0.0.1:49998/mcp".to_string()));

        let (proj, _) = db
            .create_project(&json!({
                "name": "FbTodoProj",
                "path": temp.join("proj").to_string_lossy()
            }))
            .expect("proj");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "worker",
                    "autonomy": "full",
                    "cwd": temp.join("proj").to_string_lossy(),
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("session");
        let thread_id = format!("thr-{}", session.id);
        let turn_id = "turn-fb-http-1";
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?2, '2026-12-27T00:00:00Z')",
                [&session.id, &thread_id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, kind, status, started_at)
                 VALUES (?1, ?2, ?3, 'messages', 'running', '2026-12-27T00:00:00Z')",
                [&session.id, turn_id, &thread_id],
            )?;
            Ok(())
        })
        .expect("seed turn");

        let wi_tok = "tok-wi-cross-check";
        db.issue_mcp_token(wi_tok, "session_work_items", &session.id, Some(&proj.id))
            .expect("issue wi token");
        let rep_tok = "tok-report-cross-check";
        db.issue_mcp_token(
            rep_tok,
            "session_harness_report",
            &session.id,
            Some(&proj.id),
        )
        .expect("issue report token");

        let fallback_cap = af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Unavailable,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let epoch = db.get_estop_epoch().expect("epoch");
        let active =
            crate::session_todos_fallback::maybe_prepare_fallback_todo_mcp_with_capability(
                crate::session_todos_fallback::PrepareFallbackTodoMcpInput {
                    db: &db,
                    data_dir: &temp,
                    state: &batch3.session,
                    session: &session,
                    root_thread_id: &thread_id,
                    turn_id,
                    attempt_id: "att-http-1",
                    authorized_estop_epoch: epoch,
                    provider: crate::providers::SupportedProvider::Claude,
                    actor: crate::session_todos::LIVE_SESSION_TODO_ACTOR,
                },
                fallback_cap,
            )
            .await;
        if crate::session_todos_fallback::is_class_b_off() {
            assert!(active.is_none());
            let (_, deny) = call_mcp_with_data_dir(
                &db,
                &realtime,
                &computer_use,
                &batch3,
                &temp,
                wi_tok,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": "afdesk_todo",
                        "arguments": { "op": "read", "operationId": "r1", "baseRevision": 0 }
                    }
                }),
            )
            .await;
            assert_eq!(
                deny["error"]["data"]["code"],
                "mcp_tool_not_allowed_for_scope"
            );
            let _ = fs::remove_dir_all(&temp);
            return;
        }
        let active = active.expect("fallback todo mcp must issue");
        let fb_tok = active.attachment.token.clone();

        for (label, tok) in [
            ("host", "mcp-qa-test-token"),
            ("work_items", wi_tok),
            ("report", rep_tok),
        ] {
            let (_, list_resp) = call_mcp_with_data_dir(
                &db,
                &realtime,
                &computer_use,
                &batch3,
                &temp,
                tok,
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            )
            .await;
            let names: Vec<&str> = list_resp["result"]["tools"]
                .as_array()
                .expect("tools array")
                .iter()
                .filter_map(|t| t["name"].as_str())
                .collect();
            assert!(
                !names.contains(&"afdesk_todo"),
                "{label} leaked afdesk_todo: {names:?}"
            );

            let (_, call_resp) = call_mcp_with_data_dir(
                &db,
                &realtime,
                &computer_use,
                &batch3,
                &temp,
                tok,
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "afdesk_todo",
                        "arguments": { "op": "read", "operationId": "op-x", "baseRevision": 0 }
                    }
                }),
            )
            .await;
            assert_eq!(
                call_resp["error"]["data"]["code"], "mcp_tool_not_allowed_for_scope",
                "{label}: {call_resp}"
            );
        }

        let (_, fb_list) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            &fb_tok,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        )
        .await;
        let fb_names: Vec<&str> = fb_list["result"]["tools"]
            .as_array()
            .expect("fb tools")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(fb_names, vec!["afdesk_todo"]);

        for forbidden_tool in [
            "desk_snapshot",
            "desk_session_work_items_list",
            "report_harness_issue",
        ] {
            let (_, denied) = call_mcp_with_data_dir(
                &db,
                &realtime,
                &computer_use,
                &batch3,
                &temp,
                &fb_tok,
                json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": { "name": forbidden_tool, "arguments": {} }
                }),
            )
            .await;
            assert_eq!(
                denied["error"]["data"]["code"], "mcp_tool_not_allowed_for_scope",
                "fb token must not call {forbidden_tool}: {denied}"
            );
        }

        let (_, rep_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            &fb_tok,
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "afdesk_todo",
                    "arguments": {
                        "op": "replace",
                        "operationId": "op-http-1",
                        "baseRevision": 0,
                        "entries": [{ "entryId": "a", "text": "Step A", "status": "in_progress" }],
                        "completeInput": true
                    }
                }
            }),
        )
        .await;
        assert_eq!(rep_resp["result"]["isError"], false, "{rep_resp}");
        assert_eq!(rep_resp["result"]["structuredContent"]["planRevision"], 1);
        assert_eq!(rep_resp["result"]["structuredContent"]["activeCount"], 1);

        let (_, conflict_resp) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            &fb_tok,
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "afdesk_todo",
                    "arguments": {
                        "op": "patch",
                        "operationId": "op-http-stale",
                        "baseRevision": 0,
                        "entries": [{ "entryId": "a", "text": "Step A", "status": "completed" }]
                    }
                }
            }),
        )
        .await;
        assert_eq!(
            conflict_resp["error"]["data"]["code"],
            "todo_revision_conflict"
        );

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
                [&session.id, turn_id],
            )?;
            Ok(())
        })
        .expect("close turn");

        let (_, closed_list) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            &fb_tok,
            json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list" }),
        )
        .await;
        assert_eq!(closed_list["result"]["tools"], json!([]));

        let (_, closed_call) = call_mcp_with_data_dir(
            &db,
            &realtime,
            &computer_use,
            &batch3,
            &temp,
            &fb_tok,
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "afdesk_todo",
                    "arguments": { "op": "read", "operationId": "op-closed", "baseRevision": 1 }
                }
            }),
        )
        .await;
        assert_eq!(
            closed_call["error"]["data"]["code"],
            "todo_permission_changed"
        );

        active.close().await;
        let _ = fs::remove_dir_all(&temp);
    }
}
