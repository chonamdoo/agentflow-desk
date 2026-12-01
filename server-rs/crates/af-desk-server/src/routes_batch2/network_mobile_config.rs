use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use af_desk_db::write::{sha256_lower_hex, write_json_atomic};
use bytes::Bytes;
use chrono::{SecondsFormat, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use url::Url;

use crate::routes_batch1::system_fs::{
    is_forbidden_config_relative_path, is_forbidden_config_target, resolve_path_for_guard,
};
use crate::routes_batch1::{db_error_response, parse_query_map, resolve_contained_path, run_db};
use crate::routes_batch2::{
    Batch2Context, IssuedPairCode, PAIR_VERIFICATION_VERSION, PairExchangeError, PairExchangeInput,
    PairExchangeTxError, SCOPE_MOBILE_STANDARD, hosts_match, is_loopback_bound_host,
    is_valid_mobile_scope, pair_verification_code, parse_json_body, parse_json_body_or_empty_obj,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::static_web::resolve_environment_id;
use crate::tailscale_serve::{DEFAULT_TAILSCALE_SERVE_PORT, write_json_atomic_durable};

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/network" {
        return match *method {
            Method::GET => {
                let net = sanitize_network_response(read_network_json(ctx.data_dir, ctx.port));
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
                let Some(src) = body.as_object() else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_network_payload",
                        "Expected a JSON object for network settings.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                for k in src.keys() {
                    if !is_allowed_network_put_key(k) {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_network_field",
                            &format!("Field `{k}` cannot be updated via /network."),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
                let update_res = ctx.state.with_remote_access_lock(|| -> Result<Value, String> {
                    let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
                    if let Some(dst) = net.as_object_mut() {
                        for (k, v) in src {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                    persist_network_json(ctx.data_dir, &net)?;
                    Ok(net)
                });
                let net = match update_res {
                    Ok(net) => net,
                    Err(err) => {
                        return Some(json_error_opts(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "storage_write_failed",
                            &err,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let safe_net = sanitize_network_response(net);
                Some(json_response_opts(
                    StatusCode::OK,
                    &safe_net,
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
        let pw_hash = sha256_lower_hex(pw.as_bytes());
        let update_res = ctx.state.with_remote_access_lock(|| -> Result<(), String> {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            if let Some(obj) = net.as_object_mut() {
                obj.insert("hasPassword".to_string(), json!(true));
                obj.insert("passwordHash".to_string(), json!(pw_hash));
            }
            persist_network_json(ctx.data_dir, &net)
        });
        if let Err(err) = update_res {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "hasPassword": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/network/mobile-pair" {
        return handle_mobile_pair(method, ctx).await;
    }

    if path == "/network/tailscale" && *method == Method::GET {
        return Some(handle_tailscale_status(ctx).await);
    }
    if path == "/network/tailscale/probe" && *method == Method::GET {
        return Some(handle_tailscale_probe(ctx).await);
    }
    if path == "/network/tailscale/enable" && *method == Method::POST {
        return Some(handle_tailscale_enable(ctx).await);
    }
    if path == "/network/tailscale/disable" && *method == Method::POST {
        return Some(handle_tailscale_disable(ctx).await);
    }
    if path == "/network/tailscale/pair" && *method == Method::POST {
        return Some(handle_tailscale_pair(ctx).await);
    }

    if path == "/network/devices" && *method == Method::DELETE {
        let revoke_res = ctx.state.revoke_all_devices_with_persist(|| {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            if let Some(obj) = net.as_object_mut() {
                obj.insert("devices".to_string(), json!([]));
            }
            persist_network_json(ctx.data_dir, &net)
        });
        if let Err(err) = revoke_res {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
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
        return Some(revoke_single_device(did, ctx));
    }

    if path == "/auth/status" && *method == Method::GET {
        let payload = if ctx.tailscale_ingress_host.is_some() {
            json!({
                "authenticated": ctx.tailscale_authenticated,
                "signedIn": ctx.tailscale_authenticated,
                "remote": true,
                "mode": "tailscale",
                "networkEnabled": true,
            })
        } else {
            json!({ "authenticated": true, "mode": "loopback" })
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/auth/ws-ticket" && *method == Method::POST {
        let ticket = ctx.state.issue_ws_ticket();
        let expires_at = (Utc::now() + chrono::Duration::seconds(60))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ticket": ticket, "expiresInSec": 60, "expiresAt": expires_at }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/auth/pair/exchange" && *method == Method::POST {
        return Some(handle_pair_exchange(ctx).await);
    }
    if matches!(
        path,
        "/auth/sign-in" | "/auth/device/issue" | "/auth/device/exchange" | "/auth/sign-out"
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
        let net = sanitize_network_response(read_network_json(ctx.data_dir, ctx.port));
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
        return Some(revoke_single_device(did, ctx));
    }
    if path == "/mobile/biometric-key" && matches!(*method, Method::POST | Method::DELETE) {
        return Some(handle_mobile_biometric_key(method, ctx));
    }
    if path == "/mobile/push-token" && matches!(*method, Method::POST | Method::DELETE) {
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

    if path == "/mcp/preview" && *method == Method::GET {
        let q = parse_query_map(ctx.raw_query);
        let project_id = q
            .get("projectId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bot_id = q
            .get("botId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            db.preview_mcp_servers(&data_dir, project_id.as_deref(), bot_id.as_deref())
        })
        .await;
        return Some(match res {
            Ok(servers) => json_response_opts(
                StatusCode::OK,
                &json!({ "servers": servers }),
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
                let normalized_rel = rel.trim_start_matches(['/', '\\']).replace('\\', "/");
                if is_forbidden_config_relative_path(Path::new(&normalized_rel)) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential or daemon state files cannot be read",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let Some(base) = resolve_agent_config_root(root_name, &home, None, ctx).await
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid root",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                if is_forbidden_config_target(&base, &normalized_rel, ctx.data_dir, &home) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential or daemon state files cannot be read",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                match resolve_contained_path(&base, &normalized_rel) {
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
                let normalized_rel = rel.trim_start_matches(['/', '\\']).replace('\\', "/");
                if is_forbidden_config_relative_path(Path::new(&normalized_rel)) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential or daemon state files cannot be modified",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let content = body.get("content").and_then(Value::as_str).unwrap_or("");
                let body_project_id = body
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(base) =
                    resolve_agent_config_root(root_name, &home, body_project_id, ctx).await
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid root",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                if is_forbidden_config_target(&base, &normalized_rel, ctx.data_dir, &home) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential or daemon state files cannot be modified",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let _ = fs::create_dir_all(&base);
                let canon_base = resolve_path_for_guard(&base);
                let resolved_target = resolve_path_for_guard(&base.join(&normalized_rel));
                if !resolved_target.starts_with(&canon_base) {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Path escapes root directory",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let Ok(target) = resolve_contained_path(&base, &normalized_rel) else {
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
                let normalized_rel = rel.trim_start_matches(['/', '\\']).replace('\\', "/");
                if is_forbidden_config_relative_path(Path::new(&normalized_rel)) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential or daemon state files cannot be deleted",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let Some(base) = resolve_agent_config_root(root_name, &home, None, ctx).await
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid root",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                if is_forbidden_config_target(&base, &normalized_rel, ctx.data_dir, &home) {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        "Credential or daemon state files cannot be deleted",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if let Ok(target) = resolve_contained_path(&base, &normalized_rel)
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
    body_project_id: Option<&str>,
    ctx: &Batch2Context<'_>,
) -> Option<PathBuf> {
    match root_name {
        "claude" => Some(PathBuf::from(home).join(".claude")),
        "codex" => Some(PathBuf::from(home).join(".codex")),
        "project" => {
            let q = parse_query_map(ctx.raw_query);
            let pid = body_project_id
                .map(ToString::to_string)
                .or_else(|| q.get("projectId").cloned())?;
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
        let payload = build_mcp_marketplace_catalog_response();
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/mcp-marketplace/refresh-remote" && *method == Method::POST {
        let _ = parse_json_body_or_empty_obj(ctx.body, ctx);
        let payload = build_mcp_marketplace_catalog_response();
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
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
            Ok(install) => json_response_opts(
                StatusCode::CREATED,
                &json!({ "install": install }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if matches!(
        path,
        "/mcp-marketplace/preview" | "/mcp-marketplace/preview-test"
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
                Ok(install) => {
                    let srv_name = install
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("mcp-server")
                        .to_string();
                    let srv_ver = install
                        .get("pinnedVersion")
                        .and_then(Value::as_str)
                        .unwrap_or("1.0.0")
                        .to_string();
                    let srv_title = install.get("titleKo").cloned().unwrap_or(Value::Null);
                    json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "install": install,
                            "result": {
                                "ok": true,
                                "durationMs": 0,
                                "server": {
                                    "name": srv_name,
                                    "version": srv_ver,
                                    "title": srv_title,
                                },
                                "protocolVersion": "2025-03-26",
                                "toolCount": 0,
                                "morePages": false,
                                "tools": [],
                            }
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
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
                        Ok(updated) => json_response_opts(
                            StatusCode::OK,
                            &json!({ "install": updated }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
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

const PAIR_URI_VERSION: &str = "0.1.0";

struct PairLink {
    pair_uri: String,
    verification_code: String,
}

fn build_pair_link(base_url: &str, issued: &IssuedPairCode) -> Result<PairLink, ()> {
    let mut uri = Url::parse("agentflow://pair").map_err(|_| ())?;
    uri.query_pairs_mut()
        .append_pair("host", base_url)
        .append_pair("code", &issued.code)
        .append_pair("env", &issued.environment_id)
        .append_pair("version", PAIR_URI_VERSION)
        .append_pair("scope", &issued.scope)
        .append_pair("expiresAt", &issued.expires_at_ms.to_string());
    Ok(PairLink {
        pair_uri: uri.to_string(),
        verification_code: pair_verification_code(
            &issued.code,
            base_url,
            &issued.environment_id,
            &issued.scope,
        ),
    })
}

fn pair_issuance_body(base_url: &str, issued: &IssuedPairCode, extra: Value) -> Result<Value, ()> {
    let link = build_pair_link(base_url, issued)?;
    let mut body = serde_json::Map::new();
    body.insert("pairUri".to_string(), json!(link.pair_uri));
    body.insert("verificationCode".to_string(), json!(link.verification_code));
    body.insert("verificationVersion".to_string(), json!(PAIR_VERIFICATION_VERSION));
    body.insert("code".to_string(), json!(issued.code));
    body.insert("host".to_string(), json!(issued.bound_host));
    body.insert("scope".to_string(), json!(issued.scope));
    body.insert("expiresAt".to_string(), json!(issued.expires_at));
    body.insert("environmentId".to_string(), json!(issued.environment_id));
    if let Value::Object(fields) = extra {
        body.extend(fields);
    }
    Ok(Value::Object(body))
}

fn pair_issuance_response(
    base_url: &str,
    issued: &IssuedPairCode,
    extra: Value,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match pair_issuance_body(base_url, issued, extra) {
        Ok(body) => json_response_opts(StatusCode::OK, &body, ctx.csp_host, ctx.skip_csp),
        Err(()) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Failed to construct pairing URI",
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn build_afdesk_qr_uri(base_url: &str, code: &str, env_id: &str, scope: &str) -> Result<String, ()> {
    let mut uri = Url::parse("afdesk-pair://v1").map_err(|_| ())?;
    {
        let mut pairs = uri.query_pairs_mut();
        pairs
            .append_pair("url", base_url)
            .append_pair("code", code)
            .append_pair("env", env_id)
            .append_pair("scope", scope);
    }
    Ok(uri.to_string())
}

fn parse_scope_str(
    scope_opt: Option<String>,
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    match scope_opt {
        Some(s) if is_valid_mobile_scope(&s) => Ok(s),
        Some(_) => Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "Scope must be mobile:standard or mobile:readonly",
            ctx.csp_host,
            ctx.skip_csp,
        ))),
        None => Ok(SCOPE_MOBILE_STANDARD.to_string()),
    }
}

async fn handle_tailscale_status(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let paired_count = ctx.state.mobile_session_count();
    let has_active_pairing = ctx.state.active_pair_code_count() > 0;
    let status = manager.status(paired_count, has_active_pairing).await;
    if status
        .last_error
        .as_ref()
        .is_some_and(|e| e.code == "tailscale_funnel_enabled")
    {
        ctx.state.revoke_non_loopback_pair_codes();
    }
    json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
}

async fn handle_tailscale_probe(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let probe = manager.probe().await;
    json_response_opts(StatusCode::OK, &probe, ctx.csp_host, ctx.skip_csp)
}

async fn handle_tailscale_enable(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let (Some(manager), Some(server_state)) = (ctx.tailscale_serve, ctx.server_state.clone()) else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let serve_port = match body.get("servePort") {
        None | Some(Value::Null) => DEFAULT_TAILSCALE_SERVE_PORT,
        Some(val) => match val.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|&p| p > 0) {
            Some(p) => p,
            None => {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_serve_port",
                    "servePort must be an integer between 1 and 65535.",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        },
    };
    let paired_count = ctx.state.mobile_session_count();
    let prev_active = manager.verified_active_snapshot().await;
    match manager.enable(server_state, serve_port, paired_count).await {
        Ok(status) => {
            let switched_or_enabled = prev_active.as_ref().is_none_or(|prev| {
                prev.serve_port != status.serve_port
                    || Some(prev.ingress_port) != status.ts_ingress_port
            });
            if switched_or_enabled {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => {
            if err.code == "tailscale_funnel_enabled"
                || (prev_active.is_some() && !manager.is_enabled())
            {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}

async fn handle_tailscale_disable(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let paired_count = ctx.state.mobile_session_count();
    match manager.disable(paired_count).await {
        Ok(status) => {
            ctx.state.revoke_non_loopback_pair_codes();
            json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => {
            if err.code == "tailscale_funnel_enabled" || !manager.is_enabled() {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}

async fn handle_tailscale_pair(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let scope_opt = body
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let scope = match parse_scope_str(scope_opt, ctx) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };

    let Some(snap) = manager.verified_active_snapshot().await else {
        if manager.last_error_code().as_deref() == Some("tailscale_funnel_enabled") {
            ctx.state.revoke_non_loopback_pair_codes();
        }
        return json_error_opts(
            StatusCode::CONFLICT,
            "tailscale_not_enabled",
            "Enable Tailscale Serve before creating a pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let env_id = resolve_environment_id(Some(ctx.data_dir), "");
    let issued = ctx
        .state
        .issue_pair_code(snap.host.clone(), env_id.clone(), scope.clone());
    let pair_id = af_desk_db::write::new_uuid();

    let Ok(qr_uri) = build_afdesk_qr_uri(&snap.base_url, &issued.code, &env_id, &scope) else {
        return json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Failed to construct pairing QR URI",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    pair_issuance_response(
        &snap.base_url,
        &issued,
        json!({
            "pairId": pair_id,
            "baseUrl": snap.base_url,
            "qrUri": qr_uri,
            "ok": true,
            "enabled": true,
        }),
        ctx,
    )
}

struct MobilePairRequest {
    scope: Option<String>,
    allow_loopback: bool,
}

fn parse_mobile_pair_request(
    method: &Method,
    ctx: &Batch2Context<'_>,
) -> Result<MobilePairRequest, Box<Response<Full<Bytes>>>> {
    if *method == Method::POST {
        let body = parse_json_body_or_empty_obj(ctx.body, ctx)?;
        return Ok(MobilePairRequest {
            scope: body
                .get("scope")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            allow_loopback: body.get("allowLoopback").and_then(Value::as_bool) == Some(true),
        });
    }
    let query = parse_query_map(ctx.raw_query);
    Ok(MobilePairRequest {
        scope: query
            .get("scope")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        allow_loopback: query
            .get("allowLoopback")
            .is_some_and(|v| v.trim() == "true"),
    })
}

fn mobile_pair_remote_unverified_error(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if ctx.tailscale_serve.is_none() {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable. Pass allowLoopback to issue a local-only pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    json_error_opts(
        StatusCode::CONFLICT,
        "tailscale_not_enabled",
        "Tailscale Serve is not verified. Enable Tailscale Serve before pairing a phone, or pass allowLoopback to issue a local-only pairing code.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_mobile_pair(method: &Method, ctx: &Batch2Context<'_>) -> Option<Response<Full<Bytes>>> {
    if !matches!(*method, Method::GET | Method::POST) {
        return None;
    }
    let request = match parse_mobile_pair_request(method, ctx) {
        Ok(r) => r,
        Err(resp) => return Some(*resp),
    };
    let scope = match parse_scope_str(request.scope, ctx) {
        Ok(s) => s,
        Err(resp) => return Some(*resp),
    };

    let env_id = resolve_environment_id(Some(ctx.data_dir), "");
    let local_base_url = format!("http://127.0.0.1:{}", ctx.port);

    if let Some(manager) = ctx.tailscale_serve {
        if let Some(snap) = manager.verified_active_snapshot().await {
            let issued = ctx.state.issue_pair_code(snap.host, env_id, scope);
            return Some(pair_issuance_response(
                &snap.base_url,
                &issued,
                json!({
                    "recommendedBaseUrl": snap.base_url,
                    "loopbackOnly": false,
                    "tailscaleHttpsEnabled": true,
                    "tailscaleDnsName": snap.magic_dns_host,
                    "candidates": [
                        { "kind": "tailscale_serve", "baseUrl": snap.base_url },
                        { "kind": "local", "baseUrl": local_base_url },
                    ],
                }),
                ctx,
            ));
        }
        if manager.last_error_code().as_deref() == Some("tailscale_funnel_enabled") {
            ctx.state.revoke_non_loopback_pair_codes();
        }
    }

    if !request.allow_loopback {
        return Some(mobile_pair_remote_unverified_error(ctx));
    }

    let probe = match ctx.tailscale_serve {
        Some(manager) => Some(manager.probe().await),
        None => None,
    };
    let bound_host = format!("127.0.0.1:{}", ctx.port);
    let issued = ctx.state.issue_pair_code(bound_host, env_id, scope);

    Some(pair_issuance_response(
        &local_base_url,
        &issued,
        json!({
            "recommendedBaseUrl": local_base_url,
            "loopbackOnly": true,
            "tailscaleHttpsEnabled": probe.as_ref().map(|p| p.https_serve_enabled),
            "tailscaleDnsName": probe.as_ref().and_then(|p| p.dns_name.clone()),
            "candidates": [{ "kind": "local", "baseUrl": local_base_url }],
        }),
        ctx,
    ))
}

const MAX_BIOMETRIC_PUBLIC_KEY_LEN: usize = 4096;

struct PairingIdentity<'a> {
    device_id: Option<&'a str>,
    host_id: &'a str,
    bound_host: &'a str,
    device_name: &'a str,
    platform: Option<&'a str>,
}

fn device_matches_pairing_identity(record: &Value, id: &PairingIdentity<'_>) -> bool {
    if let Some(req_did) = id.device_id {
        return record.get("deviceId").and_then(Value::as_str) == Some(req_did)
            || record.get("id").and_then(Value::as_str) == Some(req_did);
    }
    if record
        .get("deviceId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    let Some(rec_label) = record
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    if !rec_label.eq_ignore_ascii_case(id.device_name.trim()) {
        return false;
    }
    if let (Some(rec_plat), Some(req_plat)) = (
        record
            .get("platform")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        id.platform.map(str::trim).filter(|s| !s.is_empty()),
    ) && !rec_plat.eq_ignore_ascii_case(req_plat)
    {
        return false;
    }
    let host_id_match = record
        .get("hostId")
        .and_then(Value::as_str)
        .is_some_and(|h| h == id.host_id);
    let bound_host_match = record
        .get("boundHost")
        .and_then(Value::as_str)
        .is_some_and(|bh| hosts_match(bh, id.bound_host));
    host_id_match || bound_host_match
}

fn find_conflicting_key_session_ids(
    net: &Value,
    id: &PairingIdentity<'_>,
    incoming_key: Option<&str>,
) -> Vec<String> {
    let Some(devices) = net.get("devices").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut conflicting = Vec::new();
    for record in devices {
        if !device_matches_pairing_identity(record, id) {
            continue;
        }
        let Some(existing_key) = record
            .get("biometricPublicKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if incoming_key != Some(existing_key)
            && let Some(sid) = record
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            conflicting.push(sid.to_string());
        }
    }
    conflicting
}

fn revoke_conflicting_sessions(
    session_ids: &[String],
    ctx: &Batch2Context<'_>,
) -> Result<Vec<String>, String> {
    let mut revoked = Vec::with_capacity(session_ids.len());
    for sid in session_ids {
        ctx.state.revoke_device_with_persist(sid, || {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
                arr.retain(|d| d.get("id").and_then(Value::as_str) != Some(sid.as_str()));
            }
            persist_network_json(ctx.data_dir, &net)
        })?;
        revoked.push(sid.clone());
    }
    Ok(revoked)
}

fn pairing_key_changed_response(
    revoked_ids: &[String],
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    json_response_opts(
        StatusCode::CONFLICT,
        &json!({
            "error": {
                "code": "pairing_key_changed",
                "warning": "host_key_changed",
                "message": "Registered public key changed for existing host or device; previous credentials were revoked. Re-pair explicitly to trust the new key.",
                "revokedSessionIds": revoked_ids,
            }
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn handle_mobile_biometric_key(method: &Method, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if *method == Method::DELETE {
        return json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let device_id = body
        .get("deviceId")
        .or_else(|| body.get("sessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let public_key = body
        .get("biometricPublicKey")
        .or_else(|| body.get("publicKey"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if let Some(ref key) = public_key
        && key.len() > MAX_BIOMETRIC_PUBLIC_KEY_LEN
    {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_biometric_key",
            "Biometric public key exceeds maximum length.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    if let (Some(did), Some(key)) = (device_id, public_key) {
        let check_res = ctx.state.with_remote_access_lock(|| -> Result<Vec<String>, String> {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            let mut conflicting = Vec::new();
            let mut updated = false;
            if let Some(devices) = net.get_mut("devices").and_then(Value::as_array_mut) {
                for record in devices.iter_mut() {
                    let matches = record.get("deviceId").and_then(Value::as_str)
                        == Some(did.as_str())
                        || record.get("id").and_then(Value::as_str) == Some(did.as_str());
                    if !matches {
                        continue;
                    }
                    let existing_key = record
                        .get("biometricPublicKey")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    match existing_key {
                        Some(existing) if existing != key.as_str() => {
                            if let Some(sid) = record.get("id").and_then(Value::as_str) {
                                conflicting.push(sid.to_string());
                            }
                        }
                        Some(_) => {}
                        None => {
                            if let Some(obj) = record.as_object_mut() {
                                obj.insert("biometricPublicKey".to_string(), json!(key));
                                obj.insert("biometricKeyRegistered".to_string(), json!(true));
                                updated = true;
                            }
                        }
                    }
                }
            }
            if updated && conflicting.is_empty() {
                persist_network_json(ctx.data_dir, &net)?;
            }
            Ok(conflicting)
        });
        let conflicting = match check_res {
            Ok(list) => list,
            Err(err) => {
                return json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage_write_failed",
                    &err,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        };
        if !conflicting.is_empty() {
            match revoke_conflicting_sessions(&conflicting, ctx) {
                Ok(revoked) => return pairing_key_changed_response(&revoked, ctx),
                Err(err) => {
                    return json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "storage_write_failed",
                        &err,
                        ctx.csp_host,
                        ctx.skip_csp,
                    );
                }
            }
        }
    }

    json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_pair_exchange(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(code) = body
        .get("code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let requested_scope = body
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref scope) = requested_scope
        && !is_valid_mobile_scope(scope)
    {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "Scope must be mobile:standard or mobile:readonly",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let device_id = body
        .get("deviceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let device_name = body
        .get("deviceName")
        .or_else(|| body.get("deviceLabel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mobile Device")
        .to_string();
    let platform = body
        .get("platform")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let env = body
        .get("env")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let requested_host_id = body
        .get("hostId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let body_host = body
        .get("host")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let host = match (ctx.tailscale_ingress_host, body_host) {
        (Some(ts_host), Some(ref req_host)) => {
            if !hosts_match(ts_host, req_host) {
                return json_error_opts(
                    StatusCode::UNAUTHORIZED,
                    "invalid_pair_code",
                    "Invalid or expired pairing code.",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            Some(ts_host.to_string())
        }
        (Some(ts_host), None) => Some(ts_host.to_string()),
        (None, other) => other,
    };
    let biometric_public_key = body
        .get("biometricPublicKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref key) = biometric_public_key
        && key.len() > MAX_BIOMETRIC_PUBLIC_KEY_LEN
    {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_biometric_key",
            "Biometric public key exceeds maximum length.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let grant_bound_host = ctx.state.peek_pair_code_bound_host(&code);
    let is_remote_grant = grant_bound_host
        .as_deref()
        .is_some_and(|h| !is_loopback_bound_host(h));

    if ctx.tailscale_ingress_host.is_some() || is_remote_grant {
        let Some(manager) = ctx.tailscale_serve else {
            return json_error_opts(
                StatusCode::SERVICE_UNAVAILABLE,
                "tailscale_unavailable",
                "Remote HTTPS Serve manager is unavailable.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        };
        if let Err(err) = manager
            .verify_pair_exchange_safe(ctx.tailscale_ingress_host.or(grant_bound_host.as_deref()))
            .await
        {
            if err.code == "tailscale_funnel_enabled" {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            return json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    }

    let Some(valid_grant_host) = grant_bound_host else {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let server_env_id = resolve_environment_id(Some(ctx.data_dir), "");
    if let Some(ref req_env) = env
        && req_env != &server_env_id
    {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Some(ref req_host) = host
        && !hosts_match(&valid_grant_host, req_host)
    {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let effective_host_id = requested_host_id
        .as_deref()
        .or(env.as_deref())
        .unwrap_or(server_env_id.as_str())
        .to_string();
    let conflicting_ids = ctx.state.with_remote_access_lock(|| {
        let net = read_network_json(ctx.data_dir, ctx.port);
        let identity = PairingIdentity {
            device_id: device_id.as_deref(),
            host_id: &effective_host_id,
            bound_host: &valid_grant_host,
            device_name: &device_name,
            platform: platform.as_deref(),
        };
        find_conflicting_key_session_ids(&net, &identity, biometric_public_key.as_deref())
    });
    if !conflicting_ids.is_empty() {
        return match revoke_conflicting_sessions(&conflicting_ids, ctx) {
            Ok(revoked) => pairing_key_changed_response(&revoked, ctx),
            Err(err) => json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            ),
        };
    }

    let device_id_for_persist = device_id.clone();
    let host_id_for_persist = effective_host_id.clone();
    let output = match ctx.state.exchange_pair_code_with_persist(
        PairExchangeInput {
            code,
            device_name,
            platform,
            requested_scope,
            env,
            host,
            biometric_public_key,
        },
        |device_record| {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            if !net.get("devices").is_some_and(Value::is_array)
                && let Some(obj) = net.as_object_mut()
            {
                obj.insert("devices".to_string(), json!([]));
            }
            let mut persisted_record = device_record.clone();
            if let Some(obj) = persisted_record.as_object_mut() {
                obj.insert("hostId".to_string(), json!(host_id_for_persist));
                if let Some(ref did) = device_id_for_persist {
                    obj.insert("deviceId".to_string(), json!(did));
                }
            }
            if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
                arr.push(persisted_record);
            }
            persist_network_json(ctx.data_dir, &net)
        },
    ) {
        Ok(out) => out,
        Err(PairExchangeTxError::Exchange(PairExchangeError::InvalidCode)) => {
            return json_error_opts(
                StatusCode::UNAUTHORIZED,
                "invalid_pair_code",
                "Invalid or expired pairing code.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(PairExchangeTxError::Exchange(PairExchangeError::ScopeDenied)) => {
            return json_error_opts(
                StatusCode::FORBIDDEN,
                "mobile_scope_denied",
                "Requested scope exceeds pairing grant.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(PairExchangeTxError::Persist(err)) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "sessionId": output.session_id,
            "sessionToken": output.session_token,
            "scope": output.scope,
            "boundHost": output.bound_host,
            "expiresAt": output.expires_at,
            "hostId": output.host_id,
            "serverVersion": output.server_version,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn revoke_single_device(did: &str, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if !is_valid_device_id(did) {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_device_id",
            "Device ID contains invalid characters.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let revoke_res = ctx.state.revoke_device_with_persist(did, || {
        let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
        if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
            arr.retain(|d| d.get("id").and_then(Value::as_str) != Some(did));
        }
        persist_network_json(ctx.data_dir, &net)
    });
    let revoked = match revoke_res {
        Ok(revoked) => revoked,
        Err(err) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true, "revoked": revoked, "id": did }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn is_allowed_network_put_key(key: &str) -> bool {
    matches!(key, "enabled" | "port" | "bindHost" | "mode" | "tailscale")
}

fn is_valid_device_id(did: &str) -> bool {
    !did.is_empty()
        && did != "."
        && did != ".."
        && did.len() <= 128
        && did
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn sanitize_network_response(mut net: Value) -> Value {
    if let Some(obj) = net.as_object_mut() {
        obj.remove("passwordHash");
    }
    if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
        for dev in arr {
            if let Some(obj) = dev.as_object_mut() {
                obj.remove("tokenHash");
                obj.entry("is_current").or_insert_with(|| json!(false));
            }
        }
    }
    net
}

fn persist_network_json(data_dir: &Path, net: &Value) -> Result<(), String> {
    let file = data_dir.join("remote-access.json");
    write_json_atomic_durable(&file, net, true)
        .map_err(|err| format!("Failed to persist remote access settings: {err}"))
}

fn default_network_json(port: u16) -> Value {
    json!({
        "enabled": false,
        "port": port,
        "hasPassword": false,
        "devices": [],
    })
}

fn read_network_json_for_update(data_dir: &Path, port: u16) -> Result<Value, String> {
    let file = data_dir.join("remote-access.json");
    match fs::read_to_string(&file) {
        Ok(raw) => {
            let val: Value = serde_json::from_str(&raw)
                .map_err(|err| format!("Failed to parse existing remote access state: {err}"))?;
            if val.is_object() {
                Ok(val)
            } else {
                Err("Existing remote access state is not a JSON object.".to_string())
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(default_network_json(port)),
        Err(err) => Err(format!("Failed to read existing remote access state: {err}")),
    }
}

fn read_network_json(data_dir: &Path, port: u16) -> Value {
    let file = data_dir.join("remote-access.json");
    if let Ok(raw) = fs::read_to_string(file)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    default_network_json(port)
}

fn detect_mcp_marketplace_host_kind() -> &'static str {
    if crate::routes_batch2::providers_secrets::detect_current_host_kind() == "cloud_vm" {
        "cloud_vm"
    } else {
        "local_mac"
    }
}

fn build_mcp_marketplace_catalog_response() -> Value {
    json!({
        "entries": builtin_mcp_marketplace_catalog(),
        "source": "builtin",
        "currentHostKind": detect_mcp_marketplace_host_kind(),
        "remoteUpdatedAt": Value::Null,
    })
}

fn builtin_mcp_marketplace_catalog() -> Vec<Value> {
    vec![
        json!({
            "id": "filesystem",
            "name": "filesystem",
            "titleKo": "파일시스템",
            "summaryKo": "지정한 로컬 작업 폴더의 파일을 안전하게 읽고 검색합니다.",
            "publisher": "Model Context Protocol",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "stdio",
            "hostCompat": "local_mac",
            "riskTier": "read_only",
            "defaultActionClasses": ["read_local"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@modelcontextprotocol/server-filesystem",
                "exactVersion": "2025.3.28",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "{{rootDir}}"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [],
            "configFields": [
                {
                    "key": "rootDir",
                    "labelKo": "허용 폴더 경로",
                    "placeholder": "/Users/me/workspace",
                    "defaultValue": Value::Null,
                    "required": true,
                    "kind": "path"
                }
            ],
            "expectedToolsPreview": ["read_file", "list_directory", "search_files"],
            "tags": ["files", "local", "official"]
        }),
        json!({
            "id": "github",
            "name": "github",
            "titleKo": "GitHub",
            "summaryKo": "GitHub 저장소, 이슈, Pull Request와 코드 검색을 연결합니다.",
            "publisher": "GitHub",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "streamable-http",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified", "write_external"],
            "pinnedPackage": {
                "registry": "remote",
                "name": "github-mcp",
                "exactVersion": "1.0.0",
                "integritySha256": Value::Null
            },
            "commandTemplate": Value::Null,
            "urlTemplate": "https://api.githubcopilot.com/mcp/",
            "requiredSecrets": [
                {
                    "envOrHeader": "Authorization",
                    "labelKo": "GitHub Personal Access Token",
                    "kind": "header",
                    "headerName": "Authorization",
                    "required": true,
                    "helpUrl": "https://github.com/settings/tokens"
                }
            ],
            "configFields": [],
            "expectedToolsPreview": ["list_issues", "get_pull_request", "search_code"],
            "tags": ["git", "pr", "issues", "official"]
        }),
        json!({
            "id": "notion",
            "name": "notion",
            "titleKo": "Notion",
            "summaryKo": "Notion 페이지와 데이터베이스를 검색하고 문서를 정리합니다.",
            "publisher": "Notion",
            "trustTier": "verified_official",
            "category": "docs_knowledge",
            "transport": "streamable-http",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified", "write_external"],
            "pinnedPackage": {
                "registry": "remote",
                "name": "notion-mcp",
                "exactVersion": "1.0.0",
                "integritySha256": Value::Null
            },
            "commandTemplate": Value::Null,
            "urlTemplate": "https://mcp.notion.com/mcp",
            "requiredSecrets": [
                {
                    "envOrHeader": "Authorization",
                    "labelKo": "Notion Integration Token",
                    "kind": "header",
                    "headerName": "Authorization",
                    "required": true,
                    "helpUrl": "https://www.notion.so/my-integrations"
                }
            ],
            "configFields": [],
            "expectedToolsPreview": ["search_pages", "get_page", "query_database"],
            "tags": ["docs", "wiki", "official"]
        }),
        json!({
            "id": "slack",
            "name": "slack",
            "titleKo": "Slack",
            "summaryKo": "Slack 채널 메시지를 조회하고 팀 알림을 안전하게 보냅니다.",
            "publisher": "Slack",
            "trustTier": "verified_partner",
            "category": "collab_messenger",
            "transport": "stdio",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified", "send_message"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@modelcontextprotocol/server-slack",
                "exactVersion": "2025.4.25",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-slack@2025.4.25"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [
                {
                    "envOrHeader": "SLACK_BOT_TOKEN",
                    "labelKo": "Slack Bot User OAuth Token",
                    "kind": "env",
                    "headerName": Value::Null,
                    "required": true,
                    "helpUrl": "https://api.slack.com/apps"
                }
            ],
            "configFields": [
                {
                    "key": "teamId",
                    "labelKo": "Slack Team ID",
                    "placeholder": "T01234567",
                    "defaultValue": Value::Null,
                    "required": true,
                    "kind": "text"
                }
            ],
            "expectedToolsPreview": ["list_channels", "get_channel_history", "post_message"],
            "tags": ["chat", "messenger", "alerts"]
        }),
        json!({
            "id": "postgres",
            "name": "postgres",
            "titleKo": "PostgreSQL",
            "summaryKo": "PostgreSQL 스키마 조회 및 읽기 전용 SQL 질의를 실행합니다.",
            "publisher": "Model Context Protocol",
            "trustTier": "verified_official",
            "category": "data_db",
            "transport": "stdio",
            "hostCompat": "both",
            "riskTier": "read_only",
            "defaultActionClasses": ["read_remote_verified"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@modelcontextprotocol/server-postgres",
                "exactVersion": "2025.1.14",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-postgres@2025.1.14", "{{connectionUrl}}"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [
                {
                    "envOrHeader": "DATABASE_URL",
                    "labelKo": "PostgreSQL 연결 문자열",
                    "kind": "env",
                    "headerName": Value::Null,
                    "required": true,
                    "helpUrl": Value::Null
                }
            ],
            "configFields": [],
            "expectedToolsPreview": ["query", "list_tables", "describe_table"],
            "tags": ["sql", "database", "readonly"]
        }),
        json!({
            "id": "playwright",
            "name": "playwright",
            "titleKo": "Playwright 브라우저 QA",
            "summaryKo": "실제 브라우저에서 화면을 탐색하고 UI 회귀를 검증합니다.",
            "publisher": "Microsoft",
            "trustTier": "verified_official",
            "category": "browser_qa",
            "transport": "stdio",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["browser_read", "browser_interact"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@playwright/mcp",
                "exactVersion": "0.0.28",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@playwright/mcp@0.0.28"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [],
            "configFields": [],
            "expectedToolsPreview": ["browser_navigate", "browser_snapshot", "browser_click"],
            "tags": ["browser", "qa", "e2e", "official"]
        }),
    ]
}
