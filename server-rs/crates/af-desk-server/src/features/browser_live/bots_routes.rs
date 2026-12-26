use af_desk_db::bot_browser_db::{BotBrowserDbPolicy, BotHumanWallDetails};
use af_desk_db::write::{new_uuid, now_iso};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_TYPE};
use http::{HeaderValue, Method, Response, StatusCode};
use http_body_util::Full;
use serde_json::{Value, json};

use crate::artifact_security::with_sandboxed_artifact_headers;
use crate::batch1_context::{Batch1Context, db_error_response};
use crate::event_hub::sync_db_events_and_notify;
use crate::features::browser_core::policy::{
    BotBrowserCapabilityConfig, BrowserTool, evaluate_tool_request, reject_credential_tool,
};
use crate::features::browser_core::redaction::{
    apply_redaction_masks_rgba, has_active_sensitive_fields, has_sensitive_inputs_in_html,
    validate_screenshot_redaction,
};
use crate::features::browser_core::sanitizer::wrap_untrusted_web_content;
use crate::features::browser_core::wall::{
    WallDetection, WallDetectionInput, WallDetector, WallResolveAction, guard_browser_interaction,
    resolve_human_wall,
};
use crate::http_primitives::run_db;
use crate::qa_browser::png_diff::{decode_png, encode_rgba_png_bytes};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::cdp::PageInspection;
use super::workbench_routes::live_error_response;
use super::{LiveBrowserError, LiveBrowserManager, LiveBrowserResult};

struct BotToolExecContext<'a> {
    bot_id: &'a str,
    run_id: Option<&'a str>,
    cap_cfg: &'a BotBrowserCapabilityConfig,
    body: &'a Value,
    manager: &'a LiveBrowserManager,
}

struct StepEmit<'a> {
    bot_id: &'a str,
    run_id: Option<&'a str>,
    kind: &'a str,
    url: &'a str,
    origin: &'a str,
    title: Option<&'a str>,
    status: &'a str,
    summary: Option<&'a str>,
    artifact_id: Option<&'a str>,
    wall_kind: Option<&'a str>,
}

struct ScreenshotEmit<'a> {
    bot_id: &'a str,
    run_id: Option<&'a str>,
    artifact_id: &'a str,
    url: &'a str,
    origin: &'a str,
    width: u32,
    height: u32,
    redacted: bool,
}

pub async fn handle(
    method: &Method,
    bot_id: &str,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = tail.strip_prefix("browser/")?;
    let Some(manager) = ctx.state.live_browser() else {
        return Some(json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "browser_unavailable",
            "Live browser manager unavailable",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    };
    let b1 = ctx.as_batch1();

    if *method == Method::GET
        && let Some(artifact_id) = sub.strip_prefix("screenshots/")
        && !artifact_id.is_empty()
        && !artifact_id.contains('/')
    {
        return Some(handle_get_screenshot(bot_id, artifact_id, &manager, ctx, &b1).await);
    }

    if *method == Method::POST && sub == "wall/resolve" {
        return Some(handle_resolve_wall(bot_id, &manager, ctx, &b1).await);
    }

    if *method == Method::GET && sub == "state" {
        return Some(handle_get_state(bot_id, &manager, ctx, &b1).await);
    }

    if *method == Method::POST && sub == "action" {
        return Some(handle_action(bot_id, &manager, ctx, &b1).await);
    }

    None
}

async fn handle_get_screenshot(
    bot_id: &str,
    artifact_id: &str,
    manager: &LiveBrowserManager,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let bid = bot_id.to_string();
    let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return db_error_response(err, b1),
    };
    let png = match manager.read_bot_screenshot_png(&policy.bot_id, artifact_id) {
        Ok(bytes) => bytes,
        Err(err) => return live_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, HeaderValue::from_static("image/png"))
        .header(CACHE_CONTROL, HeaderValue::from_static("private, no-store"))
        .body(Full::new(Bytes::from(png)))
        .unwrap_or_else(|_| {
            json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "response_error",
                "Failed to build PNG response",
                ctx.csp_host,
                ctx.skip_csp,
            )
        });
    with_sandboxed_artifact_headers(resp)
}

async fn handle_resolve_wall(
    bot_id: &str,
    manager: &LiveBrowserManager,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(raw_action) = body.get("action").and_then(Value::as_str) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_wall_resolution",
            "Expected action 'finish' or 'abort'",
        );
    };
    let parsed_action = match WallResolveAction::parse(raw_action) {
        Ok(action) => action,
        Err(err) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_wall_resolution",
                &err.to_string(),
            );
        }
    };
    let resolution = match resolve_human_wall("WAITING_HUMAN_WALL", parsed_action) {
        Ok(res) => res,
        Err(err) => {
            return ctx.err(
                StatusCode::CONFLICT,
                "run_state_not_waiting_human_wall",
                &err.to_string(),
            );
        }
    };
    let run_id = body
        .get("runId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let action_str = match parsed_action {
        WallResolveAction::Finish => "finish",
        WallResolveAction::Abort => "abort",
    };
    let bid = bot_id.to_string();
    let target_state = resolution.terminal_state.as_run_state().to_string();
    let res = run_db(ctx.db, move |db| {
        db.resolve_bot_run_human_wall(&bid, run_id.as_deref(), &target_state, action_str)
    })
    .await;
    match res {
        Ok(value) => {
            let canonical_bot_id = value["botId"].as_str().unwrap_or(bot_id);
            manager.close_bot_session(canonical_bot_id).await;
            let resolved_run_id = value["runId"].as_str().map(ToString::to_string);
            let reason = format!("human_wall_{action_str}");
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: canonical_bot_id,
                    run_id: resolved_run_id.as_deref(),
                    kind: "close",
                    url: "about:blank",
                    origin: "",
                    title: None,
                    status: "succeeded",
                    summary: Some(&reason),
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, b1),
    }
}

async fn handle_get_state(
    bot_id: &str,
    manager: &LiveBrowserManager,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let bid = bot_id.to_string();
    let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return db_error_response(err, b1),
    };
    if manager.has_active_handoff_for_bot(&policy.bot_id) {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "botId": policy.bot_id,
                "open": false,
                "handoffActive": true,
                "url": "",
                "origin": "",
                "activeWall": null,
                "latestArtifactId": null,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let slot = manager.bot_slot(&policy.bot_id).await;
    let guard = slot.lock().await;
    let payload = match guard.as_ref() {
        Some(sess) => json!({
            "ok": true,
            "botId": policy.bot_id,
            "open": true,
            "url": sess.last_url,
            "origin": sess.last_origin,
            "activeWall": sess.active_wall,
            "latestArtifactId": sess.latest_artifact_id,
        }),
        None => json!({
            "ok": true,
            "botId": policy.bot_id,
            "open": false,
            "url": "",
            "origin": "",
            "activeWall": null,
            "latestArtifactId": null,
        }),
    };
    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

async fn handle_action(
    bot_id: &str,
    manager: &LiveBrowserManager,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(tool_name) = body
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ctx.err(StatusCode::BAD_REQUEST, "missing_tool", "tool is required");
    };
    if let Err(err) = reject_credential_tool(tool_name) {
        return live_error_response(
            LiveBrowserError::from_policy(err),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let bid = bot_id.to_string();
    let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return db_error_response(err, b1),
    };
    if policy.estop {
        return ctx.err(
            StatusCode::CONFLICT,
            "estop_active",
            "Emergency stop is active; bot browser actions are blocked",
        );
    }

    let cap_cfg = build_capability_config(&policy);
    let decision = match evaluate_tool_request(
        tool_name,
        &cap_cfg,
        policy.has_read_capability,
        policy.has_interact_capability,
    ) {
        Ok(d) => d,
        Err(err) => {
            return live_error_response(
                LiveBrowserError::from_policy(err),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let run_id = body
        .get("runId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let slot = manager.bot_slot(&policy.bot_id).await;
    let mut guard = slot.lock().await;
    if manager.record_blocked_non_owner_input_if_handoff(&policy.bot_id) {
        return ctx.err(
            StatusCode::CONFLICT,
            "handoff_active",
            "Bot browser actions are blocked while owner direct login handoff is active",
        );
    }
    let run_state = if let Some(ref rid) = run_id {
        let b_clone = policy.bot_id.clone();
        let r_clone = rid.clone();
        match run_db(ctx.db, move |db| {
            db.get_bot_browser_run_wall_state(&b_clone, &r_clone)
        })
        .await
        {
            Ok(row) => Some(row.state),
            Err(err) => return db_error_response(err, b1),
        }
    } else {
        None
    };

    let current_wall = guard.as_ref().and_then(|s| s.active_wall.as_ref());
    let wall_belongs_to_run = guard
        .as_ref()
        .is_some_and(|s| s.active_wall_run_id.is_some());
    let effective_state = run_state.as_deref().unwrap_or("RUNNING");
    let allow_runless_close =
        decision.tool == BrowserTool::BrowserClose && run_id.is_none() && !wall_belongs_to_run;
    if !allow_runless_close
        && let Err(err) = guard_browser_interaction(effective_state, current_wall)
    {
        return ctx.err(
            StatusCode::CONFLICT,
            "blocked_by_human_wall",
            &err.to_string(),
        );
    }

    let exec = BotToolExecContext {
        bot_id: &policy.bot_id,
        run_id: run_id.as_deref(),
        cap_cfg: &cap_cfg,
        body: &body,
        manager,
    };
    let result = execute_bot_tool(decision.tool, &exec, &mut guard, ctx).await;

    match result {
        Ok(value) => json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp),
        Err(err) => live_error_response(err, ctx.csp_host, ctx.skip_csp),
    }
}

fn build_capability_config(policy: &BotBrowserDbPolicy) -> BotBrowserCapabilityConfig {
    let mut cfg = BotBrowserCapabilityConfig {
        enabled: policy.has_read_capability,
        allow_interact: policy.has_interact_capability,
        dedicated_profile: true,
        headed: false,
        allowed_origins: Vec::new(),
    };
    for scope_opt in [&policy.read_scope_json, &policy.interact_scope_json] {
        if let Some(raw) = scope_opt
            && let Ok(val) = serde_json::from_str::<Value>(raw)
        {
            if let Some(enabled) = val.get("enabled").and_then(Value::as_bool) {
                cfg.enabled = cfg.enabled && enabled;
            }
            if let Some(allow_interact) = val.get("allowInteract").and_then(Value::as_bool) {
                cfg.allow_interact = cfg.allow_interact && allow_interact;
            }
            if let Some(origins) = val.get("allowedOrigins").and_then(Value::as_array) {
                for origin in origins.iter().filter_map(Value::as_str) {
                    let trimmed = origin.trim();
                    if !trimmed.is_empty() && !cfg.allowed_origins.iter().any(|o| o == trimmed) {
                        cfg.allowed_origins.push(trimmed.to_string());
                    }
                }
            }
        }
    }
    cfg
}

async fn execute_bot_tool(
    tool: BrowserTool,
    exec: &BotToolExecContext<'_>,
    guard: &mut Option<super::BotBrowserSession>,
    ctx: &Batch3Context<'_>,
) -> LiveBrowserResult<Value> {
    match tool {
        BrowserTool::BrowserClose => {
            if let Some(sess) = guard.take() {
                sess.cdp.close().await;
                sess.process.stop().await;
            }
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "close",
                    url: "about:blank",
                    origin: "",
                    title: None,
                    status: "succeeded",
                    summary: None,
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            Ok(json!({ "ok": true, "closed": true }))
        }
        BrowserTool::BrowserOpen => {
            let raw_url = exec
                .body
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LiveBrowserError::bad_request("missing_url", "url is required for browser_open")
                })?;
            let (validated_url, _) = exec
                .manager
                .validate_bot_url(raw_url, &exec.cap_cfg.allowed_origins)?;
            let sess = exec.manager.ensure_bot_session(guard).await?;
            let _ = sess.cdp.navigate(None, &validated_url).await?;
            let inspection = sess.cdp.inspect_page().await?;
            let effective_origin = enforce_allowed_page_origin(exec, sess, &inspection).await?;
            if let Some(wall_resp) =
                handle_detected_wall(exec, sess, &inspection, &effective_origin, "open", ctx).await
            {
                return Ok(wall_resp);
            }

            sess.active_wall = None;
            sess.active_wall_run_id = None;
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "open",
                    url: &inspection.url,
                    origin: &effective_origin,
                    title: Some(&inspection.title),
                    status: "succeeded",
                    summary: None,
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            Ok(json!({
                "ok": true,
                "url": inspection.url,
                "origin": effective_origin,
                "title": inspection.title,
            }))
        }
        BrowserTool::BrowserSnapshot => {
            let sess = guard.as_mut().ok_or_else(|| {
                LiveBrowserError::conflict("browser_not_open", "Bot browser is not open")
            })?;
            let inspection = sess.cdp.inspect_page().await?;
            let origin = enforce_allowed_page_origin(exec, sess, &inspection).await?;
            let wrapped = wrap_untrusted_web_content(&inspection.text, &origin)
                .map_err(|e| LiveBrowserError::gateway(e.to_string()))?;
            let summary = truncate_summary(&wrapped.wrapped);
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "snapshot",
                    url: &inspection.url,
                    origin: &origin,
                    title: Some(&inspection.title),
                    status: "succeeded",
                    summary: Some(&summary),
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            Ok(json!({
                "ok": true,
                "url": inspection.url,
                "origin": origin,
                "title": inspection.title,
                "untrusted": wrapped,
            }))
        }
        BrowserTool::BrowserExtract => {
            let sess = guard.as_mut().ok_or_else(|| {
                LiveBrowserError::conflict("browser_not_open", "Bot browser is not open")
            })?;
            let mode = exec
                .body
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("text");
            if !matches!(mode, "text" | "links" | "table") {
                return Err(LiveBrowserError::bad_request(
                    "invalid_extract_mode",
                    "mode must be text, links, or table",
                ));
            }
            let inspection = sess.cdp.inspect_page().await?;
            let origin = enforce_allowed_page_origin(exec, sess, &inspection).await?;
            let raw_text = sess.cdp.extract_content(mode).await?;
            let wrapped = wrap_untrusted_web_content(&raw_text, &origin)
                .map_err(|e| LiveBrowserError::gateway(e.to_string()))?;
            let summary = truncate_summary(&wrapped.wrapped);
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "extract",
                    url: &inspection.url,
                    origin: &origin,
                    title: Some(&inspection.title),
                    status: "succeeded",
                    summary: Some(&summary),
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            Ok(json!({
                "ok": true,
                "url": inspection.url,
                "origin": origin,
                "mode": mode,
                "untrusted": wrapped,
            }))
        }
        BrowserTool::BrowserScreenshot => {
            let sess = guard.as_mut().ok_or_else(|| {
                LiveBrowserError::conflict("browser_not_open", "Bot browser is not open")
            })?;
            let inspection = sess.cdp.inspect_page().await?;
            let origin = enforce_allowed_page_origin(exec, sess, &inspection).await?;
            let (artifact_id, width, height, redacted) =
                capture_and_save_redacted_screenshot(exec.manager, exec.bot_id, sess, &inspection)
                    .await?;
            sess.latest_artifact_id = Some(artifact_id.clone());
            emit_browser_screenshot(
                ctx,
                ScreenshotEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    artifact_id: &artifact_id,
                    url: &inspection.url,
                    origin: &origin,
                    width,
                    height,
                    redacted,
                },
            );
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "screenshot",
                    url: &inspection.url,
                    origin: &origin,
                    title: Some(&inspection.title),
                    status: "succeeded",
                    summary: None,
                    artifact_id: Some(&artifact_id),
                    wall_kind: None,
                },
            );
            Ok(json!({
                "ok": true,
                "artifactId": artifact_id,
                "url": inspection.url,
                "origin": origin,
                "width": width,
                "height": height,
                "redacted": redacted,
            }))
        }
        BrowserTool::BrowserClick => {
            let selector = exec
                .body
                .get("selector")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LiveBrowserError::bad_request(
                        "missing_selector",
                        "selector is required for browser_click",
                    )
                })?;
            let sess = guard.as_mut().ok_or_else(|| {
                LiveBrowserError::conflict("browser_not_open", "Bot browser is not open")
            })?;
            let before_inspection = sess.cdp.inspect_page().await?;
            enforce_allowed_page_origin(exec, sess, &before_inspection).await?;
            let clicked = sess.cdp.click_selector(selector).await?;
            if !clicked {
                return Err(LiveBrowserError::not_found(
                    "element_not_found",
                    "Selector did not match a visible element",
                ));
            }
            let inspection = sess.cdp.inspect_page().await?;
            let origin = enforce_allowed_page_origin(exec, sess, &inspection).await?;
            if let Some(wall_resp) =
                handle_detected_wall(exec, sess, &inspection, &origin, "click", ctx).await
            {
                return Ok(wall_resp);
            }
            sess.active_wall = None;
            sess.active_wall_run_id = None;
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "click",
                    url: &inspection.url,
                    origin: &origin,
                    title: Some(&inspection.title),
                    status: "succeeded",
                    summary: Some(selector),
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            Ok(json!({
                "ok": true,
                "url": inspection.url,
                "origin": origin,
            }))
        }
        BrowserTool::BrowserType => {
            let selector = exec
                .body
                .get("selector")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LiveBrowserError::bad_request(
                        "missing_selector",
                        "selector is required for browser_type",
                    )
                })?;
            let text = exec
                .body
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    LiveBrowserError::bad_request(
                        "missing_text",
                        "text is required for browser_type",
                    )
                })?;
            let sess = guard.as_mut().ok_or_else(|| {
                LiveBrowserError::conflict("browser_not_open", "Bot browser is not open")
            })?;
            let before_inspection = sess.cdp.inspect_page().await?;
            enforce_allowed_page_origin(exec, sess, &before_inspection).await?;
            let typed = sess.cdp.type_selector(selector, text).await?;
            if !typed {
                return Err(LiveBrowserError::not_found(
                    "element_not_found",
                    "Selector did not match an input element",
                ));
            }
            let inspection = sess.cdp.inspect_page().await?;
            let origin = enforce_allowed_page_origin(exec, sess, &inspection).await?;
            if let Some(wall_resp) =
                handle_detected_wall(exec, sess, &inspection, &origin, "type", ctx).await
            {
                return Ok(wall_resp);
            }
            sess.active_wall = None;
            sess.active_wall_run_id = None;
            emit_browser_step(
                ctx,
                StepEmit {
                    bot_id: exec.bot_id,
                    run_id: exec.run_id,
                    kind: "type",
                    url: &inspection.url,
                    origin: &origin,
                    title: Some(&inspection.title),
                    status: "succeeded",
                    summary: Some(selector),
                    artifact_id: None,
                    wall_kind: None,
                },
            );
            Ok(json!({
                "ok": true,
                "url": inspection.url,
                "origin": origin,
            }))
        }
    }
}

async fn enforce_allowed_page_origin(
    exec: &BotToolExecContext<'_>,
    sess: &mut super::BotBrowserSession,
    inspection: &PageInspection,
) -> LiveBrowserResult<String> {
    match exec
        .manager
        .validate_bot_url(&inspection.url, &exec.cap_cfg.allowed_origins)
    {
        Ok((validated_url, origin)) => {
            sess.last_url = validated_url;
            sess.last_origin = origin.clone();
            Ok(origin)
        }
        Err(err) => {
            let _ = sess.cdp.navigate(None, "about:blank").await;
            sess.last_url = "about:blank".to_string();
            sess.last_origin.clear();
            sess.active_wall = None;
            sess.active_wall_run_id = None;
            Err(err)
        }
    }
}

async fn handle_detected_wall(
    exec: &BotToolExecContext<'_>,
    sess: &mut super::BotBrowserSession,
    inspection: &PageInspection,
    effective_origin: &str,
    step_kind: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Value> {
    let wall = detect_wall_from_inspection(inspection)?;
    let artifact_id =
        capture_and_save_redacted_screenshot(exec.manager, exec.bot_id, sess, inspection)
            .await
            .ok()
            .map(|(id, w, h, redacted)| {
                emit_browser_screenshot(
                    ctx,
                    ScreenshotEmit {
                        bot_id: exec.bot_id,
                        run_id: exec.run_id,
                        artifact_id: &id,
                        url: &inspection.url,
                        origin: effective_origin,
                        width: w,
                        height: h,
                        redacted,
                    },
                );
                id
            });
    sess.active_wall = Some(wall.clone());
    sess.active_wall_run_id = exec.run_id.map(ToString::to_string);
    sess.latest_artifact_id = artifact_id.clone();
    let run_state = pause_run_on_wall(
        ctx,
        exec.bot_id,
        exec.run_id,
        &wall,
        &inspection.url,
        effective_origin,
    )
    .await;
    emit_browser_wall(
        ctx,
        exec.bot_id,
        exec.run_id,
        &wall,
        &inspection.url,
        effective_origin,
        artifact_id.as_deref(),
    );
    emit_browser_step(
        ctx,
        StepEmit {
            bot_id: exec.bot_id,
            run_id: exec.run_id,
            kind: step_kind,
            url: &inspection.url,
            origin: effective_origin,
            title: Some(&inspection.title),
            status: "blocked_wall",
            summary: Some(&wall.message),
            artifact_id: artifact_id.as_deref(),
            wall_kind: Some(wall.kind.as_str()),
        },
    );
    Some(json!({
        "ok": false,
        "blockedByWall": true,
        "wall": wall,
        "url": inspection.url,
        "origin": effective_origin,
        "artifactId": artifact_id,
        "runState": run_state,
    }))
}

pub(super) fn detect_wall_from_inspection(inspection: &PageInspection) -> Option<WallDetection> {
    let has_password_field = inspection
        .sensitive_fields
        .iter()
        .any(|f| f.active && f.input_type.eq_ignore_ascii_case("password"));
    let has_otp_field = inspection.sensitive_fields.iter().any(|f| {
        f.active
            && f.autocomplete.as_deref().is_some_and(|a| {
                a.split_whitespace()
                    .any(|t| t.eq_ignore_ascii_case("one-time-code"))
            })
    });
    WallDetector::detect(&WallDetectionInput {
        url: &inspection.url,
        title: &inspection.title,
        text: &inspection.text,
        html: &inspection.html,
        has_password_field,
        has_otp_field,
    })
}

pub(super) async fn capture_and_save_redacted_screenshot(
    manager: &LiveBrowserManager,
    bot_id: &str,
    sess: &super::BotBrowserSession,
    inspection: &PageInspection,
) -> LiveBrowserResult<(String, u32, u32, bool)> {
    let sensitive_active = has_active_sensitive_fields(&inspection.sensitive_fields)
        || has_sensitive_inputs_in_html(&inspection.html);
    let plan = validate_screenshot_redaction(
        sensitive_active,
        Some(&inspection.live_boxes),
        Some(inspection.dpr),
    )
    .map_err(|err| LiveBrowserError::conflict("screenshot_redaction_failed", err.to_string()))?;
    let raw_png = sess.cdp.capture_raw_png_bytes().await?;
    let mut decoded = decode_png(&raw_png).map_err(|err| LiveBrowserError::gateway(err.message))?;
    let (final_png, redacted) = if plan.redacted {
        let masked =
            apply_redaction_masks_rgba(&mut decoded.rgba, decoded.width, decoded.height, &plan)
                .map_err(|err| {
                    LiveBrowserError::conflict("screenshot_redaction_failed", err.to_string())
                })?;
        let encoded = encode_rgba_png_bytes(decoded.width, decoded.height, &decoded.rgba)
            .map_err(|err| LiveBrowserError::gateway(err.message))?;
        (encoded, masked)
    } else {
        (raw_png, false)
    };
    let artifact_id = manager.save_bot_screenshot_png(bot_id, &final_png)?;
    Ok((artifact_id, decoded.width, decoded.height, redacted))
}

async fn pause_run_on_wall(
    ctx: &Batch3Context<'_>,
    bot_id: &str,
    run_id: Option<&str>,
    wall: &WallDetection,
    url: &str,
    origin: &str,
) -> Option<String> {
    let rid = run_id?.to_string();
    let bid = bot_id.to_string();
    let kind = wall.kind.as_str().to_string();
    let signal = wall.signal.clone();
    let url_owned = url.to_string();
    let origin_owned = origin.to_string();
    let site_etld1 = wall.site_etld1.clone();
    let message = wall.message.clone();
    let ok = run_db(ctx.db, move |db| {
        db.pause_bot_run_for_human_wall(
            &bid,
            &rid,
            BotHumanWallDetails {
                wall_kind: &kind,
                signal: &signal,
                url: &url_owned,
                origin: &origin_owned,
                site_etld1: &site_etld1,
                message: &message,
            },
        )
    })
    .await
    .is_ok();
    if ok {
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        Some("WAITING_HUMAN_WALL".to_string())
    } else {
        None
    }
}

fn truncate_summary(raw: &str) -> String {
    raw.chars().take(500).collect()
}

fn emit_browser_step(ctx: &Batch3Context<'_>, step: StepEmit<'_>) {
    let mut payload = json!({
        "botId": step.bot_id,
        "stepId": new_uuid(),
        "kind": step.kind,
        "url": step.url,
        "origin": step.origin,
        "status": step.status,
        "at": now_iso(),
    });
    if let Some(rid) = step.run_id {
        payload["runId"] = json!(rid);
    }
    if let Some(t) = step.title.filter(|s| !s.is_empty()) {
        payload["title"] = json!(t.chars().take(240).collect::<String>());
    }
    if let Some(s) = step.summary.filter(|s| !s.is_empty()) {
        payload["summary"] = json!(s.chars().take(512).collect::<String>());
    }
    if let Some(aid) = step.artifact_id {
        payload["artifactId"] = json!(aid);
    }
    if let Some(wk) = step.wall_kind {
        payload["wallKind"] = json!(wk);
    }
    ctx.realtime.publish_ephemeral_event(
        "bot.browser.step",
        Some(step.bot_id.to_string()),
        None,
        payload,
    );
}

fn emit_browser_screenshot(ctx: &Batch3Context<'_>, ev: ScreenshotEmit<'_>) {
    let mut payload = json!({
        "botId": ev.bot_id,
        "artifactId": ev.artifact_id,
        "url": ev.url,
        "origin": ev.origin,
        "width": ev.width,
        "height": ev.height,
        "redacted": ev.redacted,
        "capturedAt": now_iso(),
    });
    if let Some(rid) = ev.run_id {
        payload["runId"] = json!(rid);
    }
    ctx.realtime.publish_ephemeral_event(
        "bot.browser.screenshot",
        Some(ev.bot_id.to_string()),
        None,
        payload,
    );
}

fn emit_browser_wall(
    ctx: &Batch3Context<'_>,
    bot_id: &str,
    run_id: Option<&str>,
    wall: &WallDetection,
    url: &str,
    origin: &str,
    artifact_id: Option<&str>,
) {
    let mut payload = json!({
        "botId": bot_id,
        "wallKind": wall.kind.as_str(),
        "url": url,
        "origin": origin,
        "siteEtld1": wall.site_etld1,
        "signal": wall.signal,
        "message": wall.message,
        "at": now_iso(),
    });
    if let Some(rid) = run_id {
        payload["runId"] = json!(rid);
    }
    if let Some(aid) = artifact_id {
        payload["artifactId"] = json!(aid);
    }
    ctx.realtime.publish_ephemeral_event(
        "bot.browser.wall",
        Some(bot_id.to_string()),
        None,
        payload,
    );
}
