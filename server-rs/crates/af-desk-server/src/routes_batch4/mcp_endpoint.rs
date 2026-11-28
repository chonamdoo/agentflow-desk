use af_desk_db::DbError;
use af_redact::{
    SecretVerdict, inspect_text_for_persistence, redact_sensitive_text,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use bytes::Bytes;
use http::header::AUTHORIZATION;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;

use crate::routes_batch1::run_db;
use crate::routes_batch4::{Batch4HttpContext, sync_db_events_and_notify};
use crate::routes_wave0::json_response_opts;

const MCP_VERSION_2025: &str = "2025-11-25";
const MCP_VERSION_2026: &str = "2026-07-28";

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

fn is_mcp_sensitive_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "id" | "botid"
            | "bot_id"
            | "noteid"
            | "note_id"
            | "skillid"
            | "skill_id"
            | "projectid"
            | "project_id"
            | "sessionid"
            | "session_id"
            | "runid"
            | "run_id"
            | "estimatedtokens"
            | "estimated_tokens"
            | "memorytokencap"
            | "memory_token_cap"
            | "tokenbudget"
            | "token_budget"
            | "tokensused"
            | "tokens_used"
            | "tokencount"
            | "token_count"
            | "code"
            | "statuscode"
            | "status_code"
            | "reasoncode"
            | "reason_code"
    ) {
        return false;
    }
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("private_key")
        || lower.contains("privatekey")
        || lower.contains("private-key")
        || lower.contains("authorization")
        || lower.contains("cookie")
        || lower.contains("credential")
        || lower.contains("ticket")
        || matches!(
            lower.as_str(),
            "apikey"
                | "api_key"
                | "api-key"
                | "accesskey"
                | "access_key"
                | "secretkey"
                | "secret_key"
                | "signingkey"
                | "signing_key"
                | "authkey"
                | "auth_key"
                | "vaultref"
                | "vault_ref"
                | "passphrase"
        )
}

fn redact_mcp_output(val: Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if is_mcp_sensitive_key(&k) {
                    let has_secret_val = match &v {
                        Value::Null | Value::Bool(_) => false,
                        Value::String(s) => !s.trim().is_empty(),
                        Value::Number(_) => true,
                        Value::Array(arr) => !arr.is_empty(),
                        Value::Object(obj) => !obj.is_empty(),
                    };
                    if has_secret_val {
                        let serialized = serde_json::to_string(&v).unwrap_or_default();
                        out.insert(k, Value::String(redacted_marker(&serialized)));
                    } else {
                        out.insert(k, v);
                    }
                } else {
                    out.insert(k, redact_mcp_output(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_mcp_output).collect()),
        Value::String(s) => {
            let scrubbed = redact_text_secrets_untruncated_json(&s);
            if inspect_text_for_persistence(&scrubbed) == SecretVerdict::Clean {
                Value::String(scrubbed)
            } else {
                Value::String(redacted_marker(&s))
            }
        }
        other => other,
    }
}

fn bearer_token(headers: &http::HeaderMap) -> Option<String> {
    let raw = headers.get(AUTHORIZATION)?.to_str().ok()?.trim();
    if raw.len() < 7 || !raw.as_bytes()[..7].eq_ignore_ascii_case(b"bearer ") {
        return None;
    }
    let tok = raw[7..].trim();
    (!tok.is_empty()).then(|| tok.to_string())
}

async fn authorize_mcp(ctx: &Batch4HttpContext<'_>) -> bool {
    let Some(tok) = bearer_token(ctx.headers) else {
        return false;
    };
    if tok.len() == ctx.install_token.len()
        && bool::from(tok.as_bytes().ct_eq(ctx.install_token.as_bytes()))
    {
        return true;
    }
    let tok_owned = tok;
    run_db(ctx.db, move |db| db.verify_mcp_token(&tok_owned))
        .await
        .ok()
        .flatten()
        .is_some()
}

/// Handles HTTP requests to `/mcp` using JSON-RPC 2.0.
pub async fn handle(method: &Method, ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    if !authorize_mcp(ctx).await {
        return jsonrpc_err(
            Value::Null,
            StatusCode::UNAUTHORIZED,
            -32001,
            "Missing or invalid MCP bearer token",
            None,
            ctx,
        );
    }

    if *method == Method::DELETE {
        return json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if *method == Method::GET {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "name": "agentflow-desk-mcp",
                "versions": [MCP_VERSION_2025, MCP_VERSION_2026]
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if *method != Method::POST {
        return jsonrpc_err(
            Value::Null,
            StatusCode::METHOD_NOT_ALLOWED,
            -32601,
            "Method not allowed",
            None,
            ctx,
        );
    }

    let req: Value = match serde_json::from_slice(ctx.body) {
        Ok(v) => v,
        Err(err) => {
            return jsonrpc_err(
                Value::Null,
                StatusCode::BAD_REQUEST,
                -32700,
                &format!("Parse error: {err}"),
                None,
                ctx,
            );
        }
    };

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(rpc_method) = req.get("method").and_then(Value::as_str) else {
        return jsonrpc_err(
            id,
            StatusCode::BAD_REQUEST,
            -32600,
            "Missing method",
            None,
            ctx,
        );
    };
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match rpc_method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(MCP_VERSION_2025);
            let negotiated = if requested == MCP_VERSION_2026 {
                MCP_VERSION_2026
            } else {
                MCP_VERSION_2025
            };
            jsonrpc_ok(
                id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": {}
                    },
                    "serverInfo": {
                        "name": "agentflow-desk-mcp",
                        "version": ctx.version
                    }
                }),
                ctx,
            )
        }
        "notifications/initialized" | "ping" => jsonrpc_ok(id, json!({}), ctx),
        "tools/list" => jsonrpc_ok(
            id,
            json!({
                "tools": [
                    { "name": "desk.snapshot", "description": "Read desk head seq and summary" },
                    { "name": "desk.projects.list", "description": "List active projects" },
                    { "name": "desk.sessions.list", "description": "List active sessions" },
                    { "name": "desk.bots.list", "description": "List bots" },
                    { "name": "desk.bots.estop", "description": "Get or toggle emergency stop" },
                    { "name": "desk.inbox.list", "description": "List inbox items" },
                    {
                        "name": "desk.bots.memory.pack",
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
                        "name": "desk.bots.skills.list",
                        "description": "List pinned skills metadata for a bot",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "botId": { "type": "string" }
                            },
                            "required": ["botId"]
                        }
                    }
                ]
            }),
            ctx,
        ),
        "tools/call" => handle_tool_call(id, &params, ctx).await,
        _ => jsonrpc_err(
            id,
            StatusCode::BAD_REQUEST,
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

fn require_bot_id(args: &Value) -> Result<String, DbError> {
    args.get("botId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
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

fn db_error_to_jsonrpc(
    id: Value,
    err: DbError,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    match err {
        DbError::InvalidInput { code, message } => jsonrpc_err(
            id,
            StatusCode::BAD_REQUEST,
            -32602,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::NotFound { code, message } => jsonrpc_err(
            id,
            StatusCode::NOT_FOUND,
            -32004,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::Conflict { code, message } => jsonrpc_err(
            id,
            StatusCode::CONFLICT,
            -32009,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        DbError::Forbidden { code, message } => jsonrpc_err(
            id,
            StatusCode::FORBIDDEN,
            -32003,
            &message,
            Some(json!({ "code": code })),
            ctx,
        ),
        other => jsonrpc_err(
            id,
            StatusCode::INTERNAL_SERVER_ERROR,
            -32000,
            &other.to_string(),
            None,
            ctx,
        ),
    }
}

async fn handle_tool_call(
    id: Value,
    params: &Value,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    let Some(tool) = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return jsonrpc_err(
            id,
            StatusCode::BAD_REQUEST,
            -32602,
            "Missing or invalid tool name",
            None,
            ctx,
        );
    };

    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return jsonrpc_err(
                id,
                StatusCode::BAD_REQUEST,
                -32602,
                "Tool arguments must be an object",
                None,
                ctx,
            );
        }
    };

    let mut mutated = false;
    let result: Result<Value, DbError> =
        match tool {
            "desk.snapshot" => run_db(ctx.db, |db| {
                let seq = db.head_seq()?;
                let projects = db.list_projects(false)?;
                let bots = db.list_bots()?;
                Ok(json!({ "seq": seq, "projectCount": projects.len(), "botCount": bots.len() }))
            })
            .await,
            "desk.projects.list" => {
                run_db(ctx.db, |db| {
                    Ok(json!({ "projects": db.list_projects(false)? }))
                })
                .await
            }
            "desk.sessions.list" => {
                run_db(ctx.db, |db| {
                    Ok(json!({ "sessions": db.list_sessions(None, None, None, false)? }))
                })
                .await
            }
            "desk.bots.list" => run_db(ctx.db, |db| Ok(json!({ "bots": db.list_bots()? }))).await,
            "desk.bots.estop" => match parse_optional_estop_flag(&args) {
                Ok(Some(flag)) => {
                    mutated = true;
                    run_db(ctx.db, move |db| db.set_estop(flag)).await
                }
                Ok(None) => {
                    run_db(ctx.db, |db| {
                        let (estop, updated_at) = db.get_estop()?;
                        Ok(json!({ "estop": estop, "updatedAt": updated_at }))
                    })
                    .await
                }
                Err(err) => Err(err),
            },
            "desk.inbox.list" => {
                run_db(ctx.db, |db| {
                    Ok(json!({ "items": db.list_inbox(None, None, 100)? }))
                })
                .await
            }
            "desk.bots.memory.pack" => match (
                require_bot_id(&args),
                parse_optional_non_negative_cap(&args),
            ) {
                (Ok(bot_id), Ok(token_cap)) => {
                    run_db(ctx.db, move |db| {
                        let canonical_bot_id = resolve_canonical_bot_id(db, &bot_id)?;
                        db.build_bot_memory_pack(&canonical_bot_id, None, token_cap)
                    })
                    .await
                }
                (Err(err), _) | (_, Err(err)) => Err(err),
            },
            "desk.bots.skills.list" => match require_bot_id(&args) {
                Ok(bot_id) => {
                    run_db(ctx.db, move |db| {
                        let canonical_bot_id = resolve_canonical_bot_id(db, &bot_id)?;
                        let skills = db.list_bot_skills(&canonical_bot_id)?;
                        Ok(json!({ "botId": canonical_bot_id, "skills": skills }))
                    })
                    .await
                }
                Err(err) => Err(err),
            },
            _ => {
                return jsonrpc_err(
                    id,
                    StatusCode::BAD_REQUEST,
                    -32602,
                    &format!("Unknown tool: {tool}"),
                    None,
                    ctx,
                );
            }
        };

    match result {
        Ok(data) => {
            if mutated {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            let safe_data = redact_mcp_output(data);
            let text = serde_json::to_string(&safe_data).unwrap_or_else(|_| "{}".to_string());
            jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": safe_data,
                    "isError": false
                }),
                ctx,
            )
        }
        Err(err) => db_error_to_jsonrpc(id, err, ctx),
    }
}
