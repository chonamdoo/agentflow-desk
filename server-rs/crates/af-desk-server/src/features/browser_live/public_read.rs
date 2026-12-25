use af_desk_db::write::now_iso;
use bytes::Bytes;
use http::{Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::auth::IngressMode;
use crate::batch1_context::db_error_response;
use crate::capability::{Capability, Reason};
use crate::features::browser_core::policy::PolicyError;
use crate::features::browser_core::public_read::{
    ExtractionOutcome, PublicReadAction, PublicReadPolicyError, PublicSitePolicy,
    classify_extraction_outcome, detect_block_screen, matches_allowed_path,
    parse_public_read_action, parse_public_sites_from_scope_json, resolve_requested_fields,
    validate_public_site_policy,
};
use crate::features::browser_core::wall::{WallKind, guard_browser_interaction};
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

use super::bots_routes::{capture_and_save_redacted_screenshot, detect_wall_from_inspection};
use super::workbench_routes::live_error_response;
use super::{LiveBrowserError, LiveBrowserManager, LiveBrowserResult};

const MAX_PUBLIC_READ_BODY: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PublicWebReadRequest {
    bot_id: String,
    site_id: String,
    action: String,
    url: String,
    #[serde(default)]
    requested_fields: Option<Vec<String>>,
    #[serde(default)]
    include_screenshot: bool,
    #[serde(default)]
    run_id: Option<String>,
}

fn structured_error(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    outcome: &'static str,
    message: &str,
    extra: Value,
) -> Response<Full<Bytes>> {
    let mut payload = json!({
        "ok": false,
        "outcome": outcome,
        "error": {
            "code": code,
            "message": message,
        },
        "observedAt": now_iso(),
    });
    if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
}

fn policy_error_response(
    ctx: &Batch3Context<'_>,
    err: PublicReadPolicyError,
) -> Response<Full<Bytes>> {
    let status = match &err {
        PublicReadPolicyError::Policy(PolicyError::CredentialFillForbidden { .. })
        | PublicReadPolicyError::Policy(PolicyError::BlockedSsrf { .. })
        | PublicReadPolicyError::Policy(PolicyError::OriginNotAllowed { .. })
        | PublicReadPolicyError::MutatingActionForbidden { .. }
        | PublicReadPolicyError::AutomationNotVerified { .. }
        | PublicReadPolicyError::ActionNotAllowed { .. }
        | PublicReadPolicyError::PathNotAllowed { .. } => StatusCode::FORBIDDEN,
        PublicReadPolicyError::Policy(_)
        | PublicReadPolicyError::UnknownAction { .. }
        | PublicReadPolicyError::InvalidSitePolicy { .. }
        | PublicReadPolicyError::InvalidRequestedFields { .. } => StatusCode::UNPROCESSABLE_ENTITY,
    };
    structured_error(
        ctx,
        status,
        err.code(),
        "policy_denied",
        &err.to_string(),
        json!({}),
    )
}

pub async fn handle_public_web_read(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !matches!(ctx.ingress_mode, IngressMode::Local)
        || !crate::personal_access::is_install_owner(&ctx.as_batch2())
    {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "owner_required",
            "owner_required",
            "Local owner required",
            json!({}),
        );
    }
    if ctx.raw_query.is_some() || ctx.body.len() > MAX_PUBLIC_READ_BODY {
        return structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "invalid_input",
            "Invalid public web read request",
            json!({}),
        );
    }
    let req: PublicWebReadRequest = match serde_json::from_slice(ctx.body) {
        Ok(v) => v,
        Err(_) => {
            return structured_error(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_input",
                "invalid_input",
                "Invalid public web read payload",
                json!({}),
            );
        }
    };
    let action = match parse_public_read_action(&req.action) {
        Ok(a) => a,
        Err(err) => return policy_error_response(ctx, err),
    };

    let Some(manager) = ctx.state.live_browser() else {
        return live_error_response(
            LiveBrowserError::unavailable(
                Capability::PersonalWebRead,
                Reason::MissingDependency,
                "Headless browser manager unavailable",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let b1 = ctx.as_batch1();
    let bid = req.bot_id.clone();
    let policy = match run_db(ctx.db, move |db| db.bot_browser_policy(&bid)).await {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };
    if policy.estop {
        return structured_error(
            ctx,
            StatusCode::CONFLICT,
            "estop_active",
            "estop_active",
            "Emergency stop is active; public browser read is blocked",
            json!({}),
        );
    }
    if !policy.has_read_capability {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "browser_read_capability_required",
            "policy_denied",
            "Bot lacks browser.read capability",
            json!({}),
        );
    }

    let sites = parse_public_sites_from_scope_json(policy.read_scope_json.as_deref());
    let Some(site) = sites.into_iter().find(|s| s.site_id == req.site_id) else {
        return structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "site_not_allowlisted",
            "policy_denied",
            "Requested site is not in the bot public read allowlist",
            json!({ "siteId": req.site_id }),
        );
    };

    let allow_synthetic = manager.is_synthetic_test_origin(&site.origin);
    let canonical_origin = match validate_public_site_policy(&site, allow_synthetic) {
        Ok(o) => o,
        Err(err) => return policy_error_response(ctx, err),
    };
    if !site.allowed_read_actions.contains(&action) {
        return policy_error_response(
            ctx,
            PublicReadPolicyError::ActionNotAllowed {
                action: action.as_str().to_string(),
            },
        );
    }
    let selected_fields = match resolve_requested_fields(
        &site.extracted_field_schema,
        req.requested_fields.as_deref(),
    ) {
        Ok(f) => f,
        Err(err) => return policy_error_response(ctx, err),
    };

    let allowed_origins = vec![canonical_origin.clone()];
    let (validated_url, _) = match manager.validate_bot_url(&req.url, &allowed_origins) {
        Ok(v) => v,
        Err(err) => return live_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let parsed_target = match Url::parse(&validated_url) {
        Ok(u) => u,
        Err(_) => {
            return structured_error(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_browser_url",
                "policy_denied",
                "Target URL could not be parsed",
                json!({}),
            );
        }
    };
    if !matches_allowed_path(parsed_target.path(), &site.allowed_path_patterns) {
        return policy_error_response(
            ctx,
            PublicReadPolicyError::PathNotAllowed {
                path: parsed_target.path().to_string(),
            },
        );
    }

    if !manager.has_browser_binary() {
        return live_error_response(
            LiveBrowserError::unavailable(
                Capability::PersonalWebRead,
                Reason::MissingDependency,
                "Headless browser binary is unavailable",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let run_id = req
        .run_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref rid) = run_id {
        let b_clone = policy.bot_id.clone();
        let r_clone = rid.clone();
        let run_state = match run_db(ctx.db, move |db| {
            db.get_bot_browser_run_wall_state(&b_clone, &r_clone)
        })
        .await
        {
            Ok(row) => row.state,
            Err(err) => return db_error_response(err, &b1),
        };
        if let Err(err) = guard_browser_interaction(&run_state, None) {
            return structured_error(
                ctx,
                StatusCode::CONFLICT,
                "blocked_by_human_wall",
                "blocked_by_human_wall",
                &err.to_string(),
                json!({}),
            );
        }
    }

    if let Err(err) =
        manager.check_and_record_public_read_call(&policy.bot_id, &site.site_id, &site.rate_limit)
    {
        return live_error_response(err, ctx.csp_host, ctx.skip_csp);
    }

    let exec_ctx = PublicReadExec {
        manager: &manager,
        bot_id: &policy.bot_id,
        site: &site,
        canonical_origin: &canonical_origin,
        action,
        validated_url: &validated_url,
        selected_fields: &selected_fields,
        include_screenshot: req.include_screenshot,
        ctx,
    };
    let exec_result = execute_public_read(&exec_ctx).await;

    let bid_after = policy.bot_id.clone();
    let after_policy = run_db(ctx.db, move |db| db.bot_browser_policy(&bid_after)).await;
    match after_policy {
        Ok(current) => {
            if current.estop {
                manager.close_bot_session(&policy.bot_id).await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "estop_active",
                    "estop_active",
                    "Emergency stop became active during public browser read",
                    json!({}),
                );
            }
            let still_allowed = current.has_read_capability
                && parse_public_sites_from_scope_json(current.read_scope_json.as_deref())
                    .into_iter()
                    .any(|s| s == site);
            if !still_allowed {
                manager.close_bot_session(&policy.bot_id).await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "permission_changed",
                    "permission_changed",
                    "Bot public web read permission changed during read",
                    json!({}),
                );
            }
        }
        Err(_) => {
            manager.close_bot_session(&policy.bot_id).await;
            return structured_error(
                ctx,
                StatusCode::CONFLICT,
                "permission_changed",
                "permission_changed",
                "Could not re-verify bot public web read permission before returning",
                json!({}),
            );
        }
    }

    if let Some(ref rid) = run_id {
        let b_clone = policy.bot_id.clone();
        let r_clone = rid.clone();
        let after_run_state = run_db(ctx.db, move |db| {
            db.get_bot_browser_run_wall_state(&b_clone, &r_clone)
        })
        .await;
        match after_run_state {
            Ok(row) => {
                if let Err(err) = guard_browser_interaction(&row.state, None) {
                    manager.close_bot_session(&policy.bot_id).await;
                    return structured_error(
                        ctx,
                        StatusCode::CONFLICT,
                        "blocked_by_human_wall",
                        "blocked_by_human_wall",
                        &err.to_string(),
                        json!({}),
                    );
                }
            }
            Err(_) => {
                manager.close_bot_session(&policy.bot_id).await;
                return structured_error(
                    ctx,
                    StatusCode::CONFLICT,
                    "permission_changed",
                    "permission_changed",
                    "Could not re-verify bot run state before returning",
                    json!({}),
                );
            }
        }
    }

    match exec_result {
        Ok(resp) => resp,
        Err(err) => live_error_response(err, ctx.csp_host, ctx.skip_csp),
    }
}

struct PublicReadExec<'a> {
    manager: &'a LiveBrowserManager,
    bot_id: &'a str,
    site: &'a PublicSitePolicy,
    canonical_origin: &'a str,
    action: PublicReadAction,
    validated_url: &'a str,
    selected_fields: &'a [&'a crate::features::browser_core::public_read::ExtractedFieldSpec],
    include_screenshot: bool,
    ctx: &'a Batch3Context<'a>,
}

async fn execute_public_read(
    exec: &PublicReadExec<'_>,
) -> LiveBrowserResult<Response<Full<Bytes>>> {
    let slot = exec.manager.bot_slot(exec.bot_id).await;
    let mut guard = slot.lock().await;
    if exec
        .manager
        .record_blocked_non_owner_input_if_handoff(exec.bot_id)
    {
        return Ok(structured_error(
            exec.ctx,
            StatusCode::CONFLICT,
            "handoff_active",
            "handoff_active",
            "Public browser read is blocked while owner direct login handoff is active",
            json!({}),
        ));
    }
    let sess = exec.manager.ensure_bot_session(&mut guard).await?;
    if let Err(err) = guard_browser_interaction("RUNNING", sess.active_wall.as_ref()) {
        return Ok(structured_error(
            exec.ctx,
            StatusCode::CONFLICT,
            "blocked_by_human_wall",
            "blocked_by_human_wall",
            &err.to_string(),
            json!({}),
        ));
    }

    sess.cdp
        .enable_read_only_guard(
            exec.canonical_origin.to_string(),
            exec.site.allowed_path_patterns.clone(),
        )
        .await?;

    let outcome = execute_guarded_read(exec, sess).await;

    sess.cdp.stop_and_blank().await;
    sess.cdp.disable_read_only_guard().await;
    outcome
}

async fn execute_guarded_read(
    exec: &PublicReadExec<'_>,
    sess: &mut super::BotBrowserSession,
) -> LiveBrowserResult<Response<Full<Bytes>>> {
    let manager = exec.manager;
    let bot_id = exec.bot_id;
    let site = exec.site;
    let canonical_origin = exec.canonical_origin;
    let action = exec.action;
    let validated_url = exec.validated_url;
    let selected_fields = exec.selected_fields;
    let include_screenshot = exec.include_screenshot;
    let ctx = exec.ctx;
    let nav_res = sess.cdp.navigate(None, validated_url).await;
    let stats = sess.cdp.read_only_guard_stats().await;

    if let Some(blocked_tab) = stats.blocked_new_tab {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Ok(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "tab_navigation_blocked",
            "blocked_tab",
            "New tab opened during public browser read was blocked before loading",
            json!({ "blockedUrl": blocked_tab }),
        ));
    }
    if let Some(blocked_url) = stats.blocked_document_cross_origin {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Ok(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "redirect_origin_not_allowed",
            "blocked_redirect",
            "Navigation redirected outside the allowlisted origin",
            json!({ "blockedUrl": blocked_url }),
        ));
    }
    if let Some(blocked_url) = stats.blocked_document_path {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Ok(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "redirect_path_not_allowed",
            "blocked_redirect",
            "Navigation redirected outside the allowlisted path patterns",
            json!({ "blockedUrl": blocked_url }),
        ));
    }
    if let Err(err) = nav_res {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Err(err);
    }

    if let Some(disallowed_tab) = sess
        .cdp
        .enforce_only_allowed_tabs(canonical_origin, &site.allowed_path_patterns)
        .await?
    {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Ok(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "tab_navigation_blocked",
            "blocked_tab",
            "Unexpected tab outside allowlisted origin or path was closed",
            json!({ "blockedUrl": disallowed_tab }),
        ));
    }

    let inspection = sess.cdp.inspect_page().await?;
    let allowed_origins = vec![canonical_origin.to_string()];
    let (final_url, final_origin) =
        match manager.validate_bot_url(&inspection.url, &allowed_origins) {
            Ok(v) => v,
            Err(_) => {
                let _ = sess.cdp.navigate(None, "about:blank").await;
                return Ok(structured_error(
                    ctx,
                    StatusCode::FORBIDDEN,
                    "redirect_origin_not_allowed",
                    "blocked_redirect",
                    "Loaded page origin is outside the allowlisted origin",
                    json!({}),
                ));
            }
        };
    let final_path_ok = Url::parse(&final_url)
        .ok()
        .is_some_and(|u| matches_allowed_path(u.path(), &site.allowed_path_patterns));
    if !final_path_ok {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Ok(structured_error(
            ctx,
            StatusCode::FORBIDDEN,
            "redirect_path_not_allowed",
            "blocked_redirect",
            "Loaded page path is outside the allowlisted path patterns",
            json!({}),
        ));
    }

    sess.last_url = final_url.clone();
    sess.last_origin = final_origin.clone();

    if let Some(wall) = detect_wall_from_inspection(&inspection) {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        let (code, outcome) = match wall.kind {
            WallKind::SignIn => ("auth_required", "auth_required"),
            WallKind::TwoFactor => ("mfa_required", "mfa_required"),
            WallKind::Captcha | WallKind::Interstitial => ("blocked_screen", "blocked_screen"),
        };
        return Ok(structured_error(
            ctx,
            StatusCode::CONFLICT,
            code,
            outcome,
            &wall.message,
            json!({
                "wallKind": wall.kind.as_str(),
                "signal": wall.signal,
                "sourceUrl": final_url,
                "origin": final_origin,
            }),
        ));
    }

    let post_stats = sess.cdp.read_only_guard_stats().await;
    if let Some(block_sig) = detect_block_screen(
        post_stats.last_document_status,
        &inspection.title,
        &inspection.text,
    ) {
        let _ = sess.cdp.navigate(None, "about:blank").await;
        return Ok(structured_error(
            ctx,
            StatusCode::CONFLICT,
            "blocked_screen",
            "blocked_screen",
            "Target site returned a block or rate-limit screen",
            json!({
                "signal": block_sig,
                "httpStatus": post_stats.last_document_status,
                "sourceUrl": final_url,
                "origin": final_origin,
            }),
        ));
    }

    let screenshot_meta = if include_screenshot {
        let (artifact_id, width, height, redacted) =
            capture_and_save_redacted_screenshot(manager, bot_id, sess, &inspection).await?;
        sess.latest_artifact_id = Some(artifact_id.clone());
        Some(json!({
            "artifactId": artifact_id,
            "width": width,
            "height": height,
            "redacted": redacted,
        }))
    } else {
        None
    };

    let raw_extraction = sess
        .cdp
        .extract_public_fields(action, &site.extracted_field_schema, selected_fields)
        .await?;
    let observed_at = now_iso();

    match classify_extraction_outcome(
        action,
        &site.extracted_field_schema,
        selected_fields,
        raw_extraction,
    ) {
        ExtractionOutcome::SchemaDrift {
            reason,
            missing_fields,
        } => Ok(structured_error(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "schema_drift",
            "schema_drift",
            "Page DOM no longer matches the allowlisted extraction schema",
            json!({
                "reason": reason,
                "missingFields": missing_fields,
                "sourceUrl": final_url,
                "origin": final_origin,
            }),
        )),
        ExtractionOutcome::Empty => {
            let mut payload = json!({
                "ok": true,
                "status": "ok",
                "outcome": "empty",
                "siteId": site.site_id,
                "action": action.as_str(),
                "sourceUrl": final_url,
                "origin": final_origin,
                "observedAt": observed_at,
                "items": [],
            });
            if let Some(shot) = screenshot_meta {
                payload["screenshot"] = shot;
            }
            Ok(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        ExtractionOutcome::Ok(items) => {
            let mut payload = json!({
                "ok": true,
                "status": "ok",
                "outcome": "ok",
                "siteId": site.site_id,
                "action": action.as_str(),
                "sourceUrl": final_url,
                "origin": final_origin,
                "observedAt": observed_at,
                "items": items,
            });
            if let Some(shot) = screenshot_meta {
                payload["screenshot"] = shot;
            }
            Ok(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
    }
}
