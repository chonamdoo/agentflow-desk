use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::write::{new_uuid, sha256_lower_hex, write_json_atomic};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, parse_query_map, resolve_contained_path, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/network" {
        return match *method {
            Method::GET => {
                let net = read_network_json(ctx.data_dir, ctx.port);
                Some(json_response_opts(
                    StatusCode::OK,
                    &net,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let mut net = read_network_json(ctx.data_dir, ctx.port);
                if let (Some(dst), Some(src)) = (net.as_object_mut(), body.as_object()) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                let _ = write_json_atomic(&ctx.data_dir.join("remote-access.json"), &net);
                Some(json_response_opts(
                    StatusCode::OK,
                    &net,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/network/password" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let pw = body.get("password").and_then(Value::as_str).unwrap_or("");
        if pw.len() < 8 {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_password",
                "Password must be at least 8 characters",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let mut net = read_network_json(ctx.data_dir, ctx.port);
        if let Some(obj) = net.as_object_mut() {
            obj.insert("hasPassword".to_string(), json!(true));
            obj.insert(
                "passwordHash".to_string(),
                json!(sha256_lower_hex(pw.as_bytes())),
            );
        }
        let _ = write_json_atomic(&ctx.data_dir.join("remote-access.json"), &net);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "hasPassword": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/network/mobile-pair" {
        let base_url = format!("http://127.0.0.1:{}", ctx.port);
        return match *method {
            Method::GET | Method::POST => Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "recommendedBaseUrl": base_url,
                    "pairUri": format!("{base_url}/pair?code={}", &new_uuid()[..8]),
                    "candidates": [{ "kind": "local", "baseUrl": base_url }],
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )),
            _ => None,
        };
    }

    if path == "/network/tailscale" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "enabled": false, "available": false }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/network/tailscale/probe" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "available": false, "host": Value::Null }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if matches!(
        path,
        "/network/tailscale/enable" | "/network/tailscale/disable" | "/network/tailscale/pair"
    ) && *method == Method::POST
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "enabled": false }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/network/devices" && *method == Method::DELETE {
        let mut net = read_network_json(ctx.data_dir, ctx.port);
        if let Some(obj) = net.as_object_mut() {
            obj.insert("devices".to_string(), json!([]));
        }
        let _ = write_json_atomic(&ctx.data_dir.join("remote-access.json"), &net);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(did) = path.strip_prefix("/network/devices/")
        && *method == Method::DELETE
    {
        let mut net = read_network_json(ctx.data_dir, ctx.port);
        if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
            arr.retain(|d| d.get("id").and_then(Value::as_str) != Some(did));
        }
        let _ = write_json_atomic(&ctx.data_dir.join("remote-access.json"), &net);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/auth/status" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "authenticated": true, "mode": "loopback" }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/auth/ws-ticket" && *method == Method::POST {
        let ticket = ctx.state.issue_ws_ticket();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ticket": ticket, "expiresInSec": 60 }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if matches!(
        path,
        "/auth/sign-in"
            | "/auth/pair/exchange"
            | "/auth/device/issue"
            | "/auth/device/exchange"
            | "/auth/sign-out"
    ) && *method == Method::POST
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/mobile/devices" && *method == Method::GET {
        let net = read_network_json(ctx.data_dir, ctx.port);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "devices": net["devices"] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if let Some(did) = path.strip_prefix("/mobile/devices/")
        && *method == Method::DELETE
    {
        let mut net = read_network_json(ctx.data_dir, ctx.port);
        if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
            arr.retain(|d| d.get("id").and_then(Value::as_str) != Some(did));
        }
        let _ = write_json_atomic(&ctx.data_dir.join("remote-access.json"), &net);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if matches!(path, "/mobile/biometric-key" | "/mobile/push-token")
        && matches!(*method, Method::POST | Method::DELETE)
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path.starts_with("/agent-config") {
        return handle_agent_config(method, path, ctx).await;
    }

    if let Some(sid) = path
        .strip_prefix("/sessions/")
        .and_then(|r| r.strip_suffix("/agent-config/loaded"))
        && *method == Method::GET
    {
        let id = sid.to_string();
        let res = run_db(ctx.db, move |db| db.get_session(&id)).await;
        return Some(match res {
            Ok(s) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": s.id,
                    "provider": s.provider,
                    "mcpServers": s.mcp_servers.unwrap_or(json!([])),
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path.starts_with("/mcp-marketplace") {
        return handle_mcp_marketplace(method, path, ctx).await;
    }

    None
}

async fn handle_agent_config(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ctx.data_dir.display().to_string());
    let q = parse_query_map(ctx.raw_query);

    if path == "/agent-config/files" && *method == Method::GET {
        let mut files = Vec::new();
        for (root_name, rel) in [("claude", "CLAUDE.md"), ("codex", "AGENTS.md")] {
            let base = PathBuf::from(&home).join(format!(".{root_name}"));
            let p = base.join(rel);
            files.push(json!({
                "root": root_name,
                "path": rel,
                "exists": p.exists(),
            }));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "files": files }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/agent-config/file" {
        return match *method {
            Method::GET => {
                let root_name = q.get("root").map(String::as_str).unwrap_or("claude");
                let rel = q.get("path").map(String::as_str).unwrap_or("CLAUDE.md");
                if matches!(
                    Path::new(rel).file_name().and_then(|s| s.to_str()),
                    Some(".credentials.json" | "auth.json")
                ) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential files cannot be read",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let Some(base) = resolve_agent_config_root(root_name, &home, ctx).await else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid root",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                match resolve_contained_path(&base, rel) {
                    Ok(target) => {
                        let exists = target.is_file();
                        let content = fs::read_to_string(&target).unwrap_or_default();
                        let sha = sha256_lower_hex(content.as_bytes());
                        Some(json_response_opts(
                            StatusCode::OK,
                            &json!({
                                "root": root_name,
                                "path": rel,
                                "exists": exists,
                                "content": content,
                                "sha256": sha,
                            }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ))
                    }
                    Err((code, msg)) => Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    )),
                }
            }
            Method::PUT | Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let root_name = body.get("root").and_then(Value::as_str).unwrap_or("claude");
                let rel = body
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("CLAUDE.md");
                if matches!(
                    Path::new(rel).file_name().and_then(|s| s.to_str()),
                    Some(".credentials.json" | "auth.json")
                ) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential files cannot be modified",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let content = body.get("content").and_then(Value::as_str).unwrap_or("");
                let Some(base) = resolve_agent_config_root(root_name, &home, ctx).await else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid root",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let _ = fs::create_dir_all(&base);
                let Ok(target) = resolve_contained_path(&base, rel) else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid path",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                if let Some(p) = target.parent() {
                    let _ = fs::create_dir_all(p);
                }
                let _ = fs::write(&target, content.as_bytes());
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "sha256": sha256_lower_hex(content.as_bytes()),
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let root_name = q.get("root").map(String::as_str).unwrap_or("claude");
                let rel = q.get("path").map(String::as_str).unwrap_or("");
                let Some(base) = resolve_agent_config_root(root_name, &home, ctx).await else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid root",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                if let Ok(target) = resolve_contained_path(&base, rel)
                    && target.is_file()
                {
                    let _ = fs::remove_file(&target);
                }
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/agent-config/mcp" {
        let store_path = ctx.data_dir.join("agent-config-mcp.json");
        return match *method {
            Method::GET => {
                let raw = fs::read_to_string(&store_path).ok();
                let val: Value = raw
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or(json!({ "servers": {} }));
                Some(json_response_opts(
                    StatusCode::OK,
                    &val,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let _ = write_json_atomic(&store_path, &body);
                Some(json_response_opts(
                    StatusCode::OK,
                    &body,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let _ = fs::remove_file(&store_path);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if matches!(
        path,
        "/agent-config/diff"
            | "/agent-config/mcp/diff"
            | "/agent-config/mcp/test"
            | "/agent-config/hooks/diff"
            | "/agent-config/hooks"
            | "/agent-config/skills/diff"
            | "/agent-config/skills"
    ) {
        if *method == Method::GET {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "items": [] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            let body = parse_json_body_or_empty_obj(ctx.body, ctx).ok()?;
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "diff": "", "result": body }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }

    None
}

async fn resolve_agent_config_root(
    root_name: &str,
    home: &str,
    ctx: &Batch2Context<'_>,
) -> Option<PathBuf> {
    match root_name {
        "claude" => Some(PathBuf::from(home).join(".claude")),
        "codex" => Some(PathBuf::from(home).join(".codex")),
        "project" => {
            let q = parse_query_map(ctx.raw_query);
            let pid = q.get("projectId").cloned()?;
            let proj = run_db(ctx.db, move |db| db.get_project(&pid)).await.ok()?;
            Some(PathBuf::from(proj.path))
        }
        _ => None,
    }
}

async fn handle_mcp_marketplace(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/mcp-marketplace/catalog" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "catalog": [
                    {
                        "catalogId": "filesystem",
                        "name": "filesystem",
                        "titleKo": "파일시스템",
                        "publisher": "modelcontextprotocol",
                        "trustTier": "verified_official",
                        "category": "dev_code",
                        "transport": "stdio",
                        "riskTier": "read_only",
                        "pinnedVersion": "1.0.0"
                    }
                ]
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/mcp-marketplace/installs" && *method == Method::GET {
        let res = run_db(ctx.db, |db| db.list_mcp_installs()).await;
        return Some(match res {
            Ok(installs) => json_response_opts(
                StatusCode::OK,
                &json!({ "installs": installs }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/mcp-marketplace/install" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| db.upsert_mcp_install(&body)).await;
        return Some(match res {
            Ok(install) => {
                json_response_opts(StatusCode::CREATED, &install, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if matches!(
        path,
        "/mcp-marketplace/preview"
            | "/mcp-marketplace/preview-test"
            | "/mcp-marketplace/refresh-remote"
    ) && *method == Method::POST
    {
        let _ = parse_json_body_or_empty_obj(ctx.body, ctx);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "tools": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(rest) = path.strip_prefix("/mcp-marketplace/installs/") {
        if let Some(id) = rest.strip_suffix("/test")
            && *method == Method::POST
        {
            let iid = id.to_string();
            let res = run_db(ctx.db, move |db| db.get_mcp_install(&iid)).await;
            return Some(match res {
                Ok(_) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "tools": [] }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !rest.is_empty() && !rest.contains('/') {
            let iid = rest.to_string();
            return match *method {
                Method::PATCH => {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let res = run_db(ctx.db, move |db| db.update_mcp_install(&iid, &body)).await;
                    Some(match res {
                        Ok(updated) => {
                            json_response_opts(StatusCode::OK, &updated, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    })
                }
                Method::DELETE => {
                    let res = run_db(ctx.db, move |db| db.delete_mcp_install(&iid)).await;
                    Some(match res {
                        Ok(()) => json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                        Err(err) => db_error_response(err, &b1),
                    })
                }
                _ => None,
            };
        }
    }

    None
}

fn read_network_json(data_dir: &Path, port: u16) -> Value {
    let file = data_dir.join("remote-access.json");
    if let Ok(raw) = fs::read_to_string(file)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    json!({
        "enabled": false,
        "port": port,
        "hasPassword": false,
        "devices": [],
    })
}
