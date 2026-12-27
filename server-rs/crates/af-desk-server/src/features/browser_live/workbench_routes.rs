use af_desk_db::DeskDb;
use bytes::Bytes;
use http::{Method, Response, StatusCode};
use http_body_util::Full;
use serde_json::{Value, json};

use crate::batch1_context::db_error_response;
use crate::capability::unavailable_response_with_message;
use crate::http_primitives::{parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::{LiveBrowserError, LiveBrowserManager, is_safe_browser_id};

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/browser/dev-servers" && *method == Method::GET {
        return Some(handle_dev_servers(ctx).await);
    }
    let rest = path.strip_prefix("/sessions/")?;
    let (session_id, tail) = rest.split_once("/browser")?;
    if session_id.is_empty() || session_id.contains('/') {
        return None;
    }
    let Some(manager) = ctx.state.live_browser() else {
        return Some(json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "browser_unavailable",
            "Live browser manager unavailable",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    };
    if !is_safe_browser_id(session_id) {
        return Some(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_session_id",
            "Invalid session identifier",
        ));
    }
    let b1 = ctx.as_batch1();
    let sid_check = session_id.to_string();
    if let Err(err) = run_db(ctx.db, move |db| ensure_session_exists(db, &sid_check)).await {
        return Some(db_error_response(err, &b1));
    }

    let result = dispatch_session_browser(method, tail, session_id, &manager, ctx).await?;
    Some(match result {
        Ok(value) => json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp),
        Err(err) => live_error_response(err, ctx.csp_host, ctx.skip_csp),
    })
}

fn ensure_session_exists(db: &DeskDb, session_id: &str) -> Result<(), af_desk_db::DbError> {
    let _ = db.get_session(session_id)?;
    Ok(())
}

async fn handle_dev_servers(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.state.live_browser() else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "browser_unavailable",
            "Live browser manager unavailable",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let query = parse_query_map(ctx.raw_query);
    let mut ports = Vec::new();
    if let Some(raw_probe) = query.get("probe")
        && !raw_probe.trim().is_empty()
    {
        for part in raw_probe.split(',') {
            let trimmed = part.trim();
            let Ok(port) = trimmed.parse::<u16>() else {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_probe_ports",
                    "probe must be comma-separated ports 1..=65535",
                );
            };
            if port == 0 {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_probe_ports",
                    "probe port must be >= 1",
                );
            }
            ports.push(port);
        }
    }
    let servers = manager.probe_dev_servers(&ports).await;
    json_response_opts(
        StatusCode::OK,
        &json!({ "servers": servers }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn dispatch_session_browser(
    method: &Method,
    tail: &str,
    session_id: &str,
    manager: &LiveBrowserManager,
    ctx: &Batch3Context<'_>,
) -> Option<Result<Value, LiveBrowserError>> {
    let parse_body = || -> Result<Value, LiveBrowserError> {
        if ctx.body.is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_slice::<Value>(ctx.body)
            .map_err(|_| LiveBrowserError::bad_request("invalid_json", "Invalid JSON body"))
    };

    match (method, tail) {
        (&Method::POST, "/open") => Some(
            async {
                let session_lock = ctx.state.session_lock(session_id);
                let _guard = session_lock.lock().await;
                let scope = crate::routes_batch3::request_read_scope(ctx);
                if let Err((code, message)) =
                    super::session_allows_browser_open(ctx.db, session_id, &scope).await
                {
                    return Err(match code {
                        "session_not_found" => LiveBrowserError::not_found(code, message),
                        "session_archived" | "project_archived" => {
                            LiveBrowserError::conflict(code, message)
                        }
                        _ => LiveBrowserError::gateway(message),
                    });
                }
                let body = parse_body()?;
                let url = body
                    .get("url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let tabs = manager.open_workbench_session(session_id, url).await?;
                Ok(json!({
                    "cdpUrl": null,
                    "tabs": tabs,
                    "engine": "runner",
                }))
            }
            .await,
        ),
        (&Method::POST, "/close") => Some(
            async {
                manager.close_workbench_session(session_id).await?;
                Ok(json!({ "ok": true }))
            }
            .await,
        ),
        (&Method::GET, "/tabs") => Some(
            async {
                let slot = manager.workbench_slot(session_id).await;
                let Some(cdp) = slot.active_cdp().await else {
                    return Ok(json!({
                        "open": false,
                        "tabs": [],
                    }));
                };
                let tabs = cdp.list_tabs().await;
                let dialogs = cdp.list_dialogs().await;
                let mut resp = json!({
                    "open": true,
                    "tabs": tabs,
                    "engine": "runner",
                });
                if !dialogs.is_empty() {
                    resp["dialogs"] = json!(dialogs);
                }
                Ok(resp)
            }
            .await,
        ),
        (&Method::POST, "/tabs") => Some(
            async {
                let body = parse_body()?;
                let url = body
                    .get("url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|u| manager.validate_workbench_url(u))
                    .transpose()?;
                let cdp = manager.workbench_cdp(session_id).await?;
                let tab = cdp.open_tab(url.as_deref()).await?;
                Ok(json!({ "tab": tab }))
            }
            .await,
        ),
        (&Method::POST, "/navigate") => Some(
            async {
                let body = parse_body()?;
                let raw_url = body
                    .get("url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        LiveBrowserError::bad_request("missing_url", "url is required")
                    })?;
                let tab_id = body
                    .get("tabId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let validated = manager.validate_workbench_url(raw_url)?;
                let cdp = manager.workbench_cdp(session_id).await?;
                let (final_url, status) = cdp.navigate(tab_id, &validated).await?;
                Ok(json!({
                    "url": final_url,
                    "status": status,
                }))
            }
            .await,
        ),
        (&Method::POST, "/history") => Some(
            async {
                let body = parse_body()?;
                let action = body.get("action").and_then(Value::as_str).ok_or_else(|| {
                    LiveBrowserError::bad_request("missing_action", "action is required")
                })?;
                let tab_id = body
                    .get("tabId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let cdp = manager.workbench_cdp(session_id).await?;
                let url = cdp.history(tab_id, action).await?;
                Ok(json!({ "url": url }))
            }
            .await,
        ),
        (&Method::POST, "/viewport") => Some(
            async {
                let body = parse_body()?;
                let width = body
                    .get("width")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&w| (200..=7680).contains(&w))
                    .ok_or_else(|| {
                        LiveBrowserError::bad_request(
                            "invalid_viewport",
                            "width must be 200..=7680",
                        )
                    })?;
                let height = body
                    .get("height")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&h| (200..=4320).contains(&h))
                    .ok_or_else(|| {
                        LiveBrowserError::bad_request(
                            "invalid_viewport",
                            "height must be 200..=4320",
                        )
                    })?;
                let dpr = body
                    .get("deviceScaleFactor")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                if !dpr.is_finite() || !(0.25..=8.0).contains(&dpr) {
                    return Err(LiveBrowserError::bad_request(
                        "invalid_viewport",
                        "deviceScaleFactor must be 0.25..=8",
                    ));
                }
                let cdp = manager.workbench_cdp(session_id).await?;
                let applied = cdp.set_viewport(width, height, dpr).await?;
                manager
                    .workbench_slot(session_id)
                    .await
                    .publish_viewport(applied)
                    .await;
                Ok(json!({ "ok": true }))
            }
            .await,
        ),
        (&Method::POST, "/dev-server") => Some(
            async {
                let body = parse_body()?;
                let port = body
                    .get("port")
                    .and_then(Value::as_u64)
                    .and_then(|v| u16::try_from(v).ok())
                    .filter(|&p| p >= 1)
                    .ok_or_else(|| {
                        LiveBrowserError::bad_request("invalid_port", "port must be 1..=65535")
                    })?;
                if manager.is_protected_port(port) {
                    return Err(LiveBrowserError::forbidden(
                        "ssrf_blocked",
                        "Reserved local port is blocked",
                    ));
                }
                let req_path = body.get("path").and_then(Value::as_str).unwrap_or("/");
                if !req_path.starts_with('/') || req_path.len() > 2_000 {
                    return Err(LiveBrowserError::bad_request(
                        "invalid_path",
                        "path must start with '/' and be <= 2000 chars",
                    ));
                }
                let target_url = format!("http://localhost:{port}{req_path}");
                let validated = manager.validate_workbench_url(&target_url)?;
                let cdp = manager.workbench_cdp(session_id).await?;
                let tab = cdp.open_tab(Some(&validated)).await?;
                Ok(json!({ "tab": tab }))
            }
            .await,
        ),
        _ => {
            if let Some(tab_rest) = tail.strip_prefix("/tabs/") {
                if *method == Method::DELETE && !tab_rest.is_empty() && !tab_rest.contains('/') {
                    let tab_id = tab_rest.to_string();
                    return Some(
                        async move {
                            let cdp = manager.workbench_cdp(session_id).await?;
                            let closed_all = cdp.close_tab(&tab_id).await?;
                            if closed_all {
                                manager.close_workbench_session(session_id).await?;
                            }
                            Ok(json!({ "ok": true }))
                        }
                        .await,
                    );
                }
                if *method == Method::POST
                    && let Some(tab_id) = tab_rest.strip_suffix("/activate")
                    && !tab_id.is_empty()
                    && !tab_id.contains('/')
                {
                    let tab_id = tab_id.to_string();
                    return Some(
                        async move {
                            let cdp = manager.workbench_cdp(session_id).await?;
                            cdp.activate_tab(&tab_id).await?;
                            Ok(json!({ "ok": true }))
                        }
                        .await,
                    );
                }
            }
            None
        }
    }
}

pub(crate) fn live_error_response(
    err: LiveBrowserError,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    if let Some((cap, reason)) = err.capability {
        return unavailable_response_with_message(cap, reason, &err.message, csp_host, skip_csp);
    }
    json_error_opts(err.status, err.code, &err.message, csp_host, skip_csp)
}
