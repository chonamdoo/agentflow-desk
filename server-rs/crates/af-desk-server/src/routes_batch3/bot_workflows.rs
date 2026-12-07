use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use af_desk_db::migrate::DbError;

use crate::config::HostMode;
use crate::event_hub::sync_db_events_and_notify;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;
use crate::schedule::ParsedCron;

fn decode_wf_id(raw: &str) -> Result<String, &'static str> {
    let dec =
        crate::auth::decode_uri_component_strict(raw.as_bytes()).map_err(|()| "Bad encoding")?;
    let t = dec.trim();
    if t.is_empty() || matches!(t, "." | "..") || t.contains(['/', '\\', '\0']) {
        return Err("Invalid workflow id");
    }
    Ok(t.to_string())
}

fn ro_err(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    ctx.actor.starts_with("mobile:readonly").then(|| {
        ctx.err(
            StatusCode::FORBIDDEN,
            "mobile_scope_denied",
            "Read-only session cannot mutate.",
        )
    })
}

async fn reply(
    ctx: &Batch3Context<'_>,
    st: StatusCode,
    notify: bool,
    res: Result<Value, DbError>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(p) => {
            if notify {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            json_response_opts(st, &p, ctx.csp_host, ctx.skip_csp)
        }
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

fn parse_def(ctx: &Batch3Context<'_>) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let body = ctx.parse_json()?;
    if let Some(tr) = body.get("trigger").and_then(Value::as_object)
        && tr.get("type").and_then(Value::as_str) == Some("schedule")
    {
        let cron = tr
            .get("cron")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if cron.is_empty() {
            return Err(Box::new(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_definition",
                "trigger.cron required",
            )));
        }
        if let Err(m) = ParsedCron::parse(cron) {
            return Err(Box::new(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_definition",
                &m,
            )));
        }
    }
    Ok(body)
}

fn wf_wrap(r: Result<Value, DbError>) -> Result<Value, DbError> {
    r.map(|w| json!({ "workflow": w }))
}

pub async fn handle_bot_workflows_subroute(
    method: &Method,
    bot_id: &str,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = tail.strip_prefix("workflows")?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    if *method != Method::GET
        && let Some(r) = ro_err(ctx)
    {
        return Some(r);
    }
    let bid = bot_id.to_string();
    if rest.is_empty() {
        return match *method {
            Method::GET => {
                let r = run_db(ctx.db, move |db| db.list_bot_workflow_definitions(&bid)).await;
                Some(
                    reply(
                        ctx,
                        StatusCode::OK,
                        false,
                        r.map(|w| json!({ "botId": bot_id, "workflows": w, "items": w })),
                    )
                    .await,
                )
            }
            Method::POST => {
                let b = match parse_def(ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let r = run_db(ctx.db, move |db| {
                    db.create_bot_workflow_definition(&bid, &b)
                })
                .await;
                Some(reply(ctx, StatusCode::CREATED, true, wf_wrap(r)).await)
            }
            _ => None,
        };
    }
    let sub = &rest[1..];
    let is_run = sub.ends_with("/run") && *method == Method::POST;
    let raw_id = if is_run {
        sub.strip_suffix("/run")?
    } else {
        sub
    };
    if raw_id.is_empty() || raw_id.contains('/') {
        return None;
    }
    let wf_id = match decode_wf_id(raw_id) {
        Ok(id) => id,
        Err(m) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_id", m)),
    };
    if is_run {
        let mode = ctx.host_state.current_mode();
        if mode != HostMode::Normal {
            let code = if mode == HostMode::BootHold {
                "host_boot_hold"
            } else {
                "host_mode_blocked"
            };
            return Some(ctx.err(StatusCode::CONFLICT, code, &format!("Blocked in {mode:?}")));
        }
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if body["dryRun"] == Value::Bool(true) {
            if matches!(run_db(ctx.db, |db| db.is_estop_active()).await, Ok(true)) {
                return Some(ctx.err(StatusCode::FORBIDDEN, "estop_active", "Desk E-STOP active"));
            }
            let r = run_db(ctx.db, move |db| {
                db.dry_run_bot_workflow_definition(&bid, &wf_id)
            })
            .await;
            return Some(reply(ctx, StatusCode::OK, false, r).await);
        }
        let r = run_db(ctx.db, move |db| {
            db.start_bot_workflow_run(&bid, &wf_id, &body)
        })
        .await;
        return Some(reply(ctx, StatusCode::CREATED, true, r).await);
    }
    let (notify, res) = match *method {
        Method::GET => (
            false,
            wf_wrap(
                run_db(ctx.db, move |db| {
                    db.get_bot_workflow_definition(&bid, &wf_id)
                })
                .await,
            ),
        ),
        Method::PATCH => {
            let b = match parse_def(ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            (
                true,
                wf_wrap(
                    run_db(ctx.db, move |db| {
                        db.update_bot_workflow_definition(&bid, &wf_id, &b)
                    })
                    .await,
                ),
            )
        }
        Method::DELETE => (
            true,
            run_db(ctx.db, move |db| {
                db.delete_bot_workflow_definition(&bid, &wf_id)
            })
            .await,
        ),
        _ => return None,
    };
    Some(reply(ctx, StatusCode::OK, notify, res).await)
}

pub async fn handle_workflow_handoff_complete(
    run_id: &str,
    handoff_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(r) = ro_err(ctx) {
        return r;
    }
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let (out, rid, hid) = (
        body.get("output").cloned().unwrap_or(body),
        run_id.to_string(),
        handoff_id.to_string(),
    );
    let r = run_db(ctx.db, move |db| {
        db.complete_workflow_handoff_and_advance(&rid, &hid, &out)
    })
    .await;
    reply(ctx, StatusCode::OK, true, r).await
}
