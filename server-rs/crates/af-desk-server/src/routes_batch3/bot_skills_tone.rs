use af_desk_db::bot_skills_tone::MAX_TONE_FILE_BYTES;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::try_decode_uri_component;
use crate::qa_browser::policy::decode_base64;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

fn decode_b64_compact(raw: &str) -> Option<Vec<u8>> {
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    decode_base64(&cleaned)
}

fn api_err(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    message: impl Into<String>,
) -> Response<Full<Bytes>> {
    let msg = message.into();
    ctx.err(status, code, &msg)
}

fn require_owner_for_tone_mutation(ctx: &Batch3Context<'_>) -> Result<(), Response<Full<Bytes>>> {
    if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return Err(api_err(
            ctx,
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Only a desktop owner or ssh-attach session may modify bot tone files.",
        ));
    }
    Ok(())
}

async fn handle_tone_route(
    method: &Method,
    bot_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    match *method {
        Method::GET => {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid).to_string();
                let tone = db.get_bot_tone_file(&canonical)?;
                Ok(json!({ "botId": canonical, "tone": tone }))
            })
            .await;
            match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            }
        }
        Method::POST | Method::PUT => {
            if let Err(resp) = require_owner_for_tone_mutation(ctx) {
                return resp;
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return *r,
            };
            let file_name = body
                .get("fileName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("tone.md")
                .to_string();
            let content = if let Some(text) = body.get("content").and_then(Value::as_str) {
                text.to_string()
            } else if let Some(b64) = body.get("contentBase64").and_then(Value::as_str) {
                let Some(decoded) = decode_b64_compact(b64) else {
                    return api_err(
                        ctx,
                        StatusCode::BAD_REQUEST,
                        "invalid_tone_file",
                        "Invalid base64 in contentBase64",
                    );
                };
                if decoded.len() > MAX_TONE_FILE_BYTES {
                    return api_err(
                        ctx,
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "tone_file_too_large",
                        "Tone file exceeds 64 KiB limit",
                    );
                }
                match String::from_utf8(decoded) {
                    Ok(s) => s,
                    Err(_) => {
                        return api_err(
                            ctx,
                            StatusCode::BAD_REQUEST,
                            "invalid_tone_file",
                            "Tone file must be valid UTF-8 text",
                        );
                    }
                }
            } else {
                return api_err(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "empty_tone_file",
                    "content or contentBase64 is required",
                );
            };
            if content.len() > MAX_TONE_FILE_BYTES {
                return api_err(
                    ctx,
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "tone_file_too_large",
                    "Tone file exceeds 64 KiB limit",
                );
            }
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid).to_string();
                let saved = db.set_bot_tone_file(&canonical, &file_name, &content)?;
                Ok(json!({ "ok": true, "botId": canonical, "tone": saved }))
            })
            .await;
            match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            }
        }
        Method::DELETE => {
            if let Err(resp) = require_owner_for_tone_mutation(ctx) {
                return resp;
            }
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid).to_string();
                let removed = db.delete_bot_tone_file(&canonical)?;
                Ok(json!({ "ok": true, "botId": canonical, "removed": removed }))
            })
            .await;
            match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            }
        }
        _ => api_err(
            ctx,
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Method not allowed for /api/bots/:id/tone",
        ),
    }
}

/// Handles `Bot G-1` per-bot tone file routes.
pub async fn handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = trimmed.strip_prefix("/bots/")?;
    let (raw_bot_id, tail) = rest.split_once('/')?;
    if raw_bot_id.is_empty()
        || matches!(
            raw_bot_id,
            "status"
                | "estop"
                | "create-options"
                | "hosts"
                | "packs"
                | "templates"
                | "import"
                | "draft"
                | "board"
                | "workflows"
                | "library"
                | "approvals"
                | "tickets"
                | "provider-bindings"
                | "health-summary"
                | "hill-climb-runs"
                | "tool-output"
        )
    {
        return None;
    }

    if tail == "tone" {
        let bot_id = try_decode_uri_component(raw_bot_id);
        return Some(handle_tone_route(method, bot_id, ctx).await);
    }

    None
}
