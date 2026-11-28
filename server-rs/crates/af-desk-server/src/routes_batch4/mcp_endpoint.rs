use bytes::Bytes;
use http::header::AUTHORIZATION;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::routes_batch1::run_db;
use crate::routes_batch4::Batch4HttpContext;
use crate::routes_wave0::json_response_opts;

const MCP_VERSION_2025: &str = "2025-11-25";
const MCP_VERSION_2026: &str = "2026-07-28";

fn jsonrpc_err(
    id: Value,
    status: StatusCode,
    code: i64,
    msg: &str,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    json_response_opts(
        status,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": msg }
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

pub async fn handle(method: &Method, ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    if !authorize_mcp(ctx).await {
        return jsonrpc_err(
            Value::Null,
            StatusCode::UNAUTHORIZED,
            -32001,
            "Missing or invalid MCP bearer token",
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
                ctx,
            );
        }
    };

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(rpc_method) = req.get("method").and_then(Value::as_str) else {
        return jsonrpc_err(id, StatusCode::BAD_REQUEST, -32600, "Missing method", ctx);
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
                    { "name": "desk.inbox.list", "description": "List inbox items" }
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
            ctx,
        ),
    }
}

async fn handle_tool_call(
    id: Value,
    params: &Value,
    ctx: &Batch4HttpContext<'_>,
) -> Response<Full<Bytes>> {
    let tool = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let result: Result<Value, af_desk_db::DbError> =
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
            "desk.bots.estop" => {
                let enabled = args.get("enabled").and_then(Value::as_bool);
                run_db(ctx.db, move |db| match enabled {
                    Some(flag) => db.set_estop(flag),
                    None => {
                        let (estop, updated_at) = db.get_estop()?;
                        Ok(json!({ "estop": estop, "updatedAt": updated_at }))
                    }
                })
                .await
            }
            "desk.inbox.list" => {
                run_db(ctx.db, |db| {
                    Ok(json!({ "items": db.list_inbox(None, None, 100)? }))
                })
                .await
            }
            _ => {
                return jsonrpc_err(
                    id,
                    StatusCode::BAD_REQUEST,
                    -32602,
                    &format!("Unknown tool: {tool}"),
                    ctx,
                );
            }
        };

    match result {
        Ok(data) => {
            let text = serde_json::to_string(&data).unwrap_or_else(|_| "{}".to_string());
            jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": data,
                    "isError": false
                }),
                ctx,
            )
        }
        Err(err) => jsonrpc_err(
            id,
            StatusCode::INTERNAL_SERVER_ERROR,
            -32000,
            &err.to_string(),
            ctx,
        ),
    }
}
