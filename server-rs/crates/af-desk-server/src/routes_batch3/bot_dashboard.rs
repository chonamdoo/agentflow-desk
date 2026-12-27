use af_desk_db::bot_dashboard::apply_starter_question_to_draft;
use af_desk_db::write::now_millis;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

fn actor_kind_for_request(actor: &str, body: &Value) -> &'static str {
    if !crate::triangulation::is_triangulation_owner_actor(actor) {
        return "non_owner";
    }
    if let Some(explicit) = body.get("actorKind").and_then(Value::as_str).map(str::trim)
        && !explicit.is_empty()
        && !explicit.eq_ignore_ascii_case("owner")
    {
        return "agent";
    }
    "owner"
}

fn resolve_actor_kind(ctx: &Batch3Context<'_>, body: &Value) -> &'static str {
    actor_kind_for_request(ctx.actor, body)
}

fn is_readonly_actor(actor: &str) -> bool {
    actor.starts_with("mobile:readonly")
}

fn readonly_denied(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    if is_readonly_actor(ctx.actor) {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only session cannot mutate bot dashboard",
        ));
    }
    None
}

fn owner_mutation_denied(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    if let Some(resp) = readonly_denied(ctx) {
        return Some(resp);
    }
    if !crate::triangulation::is_triangulation_owner_actor(ctx.actor) {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_confirmation_required",
            "Only a human owner actor can delete, restore, or revoke bot dashboards",
        ));
    }
    None
}

pub async fn handle_bot_dashboard_route(
    bot_id: String,
    tail: &str,
    method: &Method,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if tail == "dashboard" && *method == Method::GET {
        let now = now_millis();
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.get_bot_dashboard_at(&bid, now)).await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/starter-draft" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let now = now_millis();
        let bid = bot_id.clone();
        let dashboard = match run_db(ctx.db, move |db| db.get_bot_dashboard_at(&bid, now)).await {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let prompt = body
            .get("prompt")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                let qid = body.get("questionId").and_then(Value::as_str)?;
                dashboard
                    .get("starterQuestions")
                    .and_then(Value::as_array)?
                    .iter()
                    .find(|q| q.get("questionId").and_then(Value::as_str) == Some(qid))
                    .and_then(|q| q.get("prompt"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .unwrap_or_default();
        let current_draft = body
            .get("currentDraft")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mode = body.get("mode").and_then(Value::as_str).unwrap_or("append");
        let explicit_replace = body
            .get("explicitReplace")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return Some(
            match apply_starter_question_to_draft(current_draft, &prompt, mode, explicit_replace) {
                Ok(result) => {
                    json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            },
        );
    }

    if tail == "dashboard/preview" && *method == Method::POST {
        if let Some(resp) = readonly_denied(ctx) {
            return Some(resp);
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.preview_bot_dashboard_layout(&bid, &body)
        })
        .await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/confirm" && *method == Method::POST {
        if let Some(resp) = readonly_denied(ctx) {
            return Some(resp);
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let actor_kind = resolve_actor_kind(ctx, &body);
        let actor_label = ctx.actor.to_string();
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.confirm_bot_dashboard_layout(&bid, &body, actor_kind, &actor_label)
        })
        .await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/metrics" && *method == Method::POST {
        if let Some(resp) = readonly_denied(ctx) {
            return Some(resp);
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let now = now_millis();
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.record_bot_dashboard_metrics(&bid, &body, now)
        })
        .await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/decisions" && *method == Method::POST {
        if let Some(resp) = readonly_denied(ctx) {
            return Some(resp);
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let actor_kind = resolve_actor_kind(ctx, &body);
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.upsert_bot_dashboard_decisions(&bid, &body, actor_kind)
        })
        .await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/delete" && *method == Method::POST {
        if let Some(resp) = owner_mutation_denied(ctx) {
            return Some(resp);
        }
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.delete_bot_dashboard(&bid)).await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/restore" && *method == Method::POST {
        if let Some(resp) = owner_mutation_denied(ctx) {
            return Some(resp);
        }
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.restore_bot_dashboard(&bid)).await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/revoke" && *method == Method::POST {
        if let Some(resp) = owner_mutation_denied(ctx) {
            return Some(resp);
        }
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.revoke_bot_dashboard(&bid)).await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard" && *method == Method::DELETE {
        if let Some(resp) = owner_mutation_denied(ctx) {
            return Some(resp);
        }
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.delete_bot_dashboard(&bid)).await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "dashboard/diagnostics" && *method == Method::GET {
        let now = now_millis();
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.get_bot_dashboard_at(&bid, now)).await;
        return Some(match res {
            Ok(v) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "botId": v["botId"],
                    "state": v["state"],
                    "confirmedVersion": v["confirmedVersion"],
                    "freshness": v["freshness"],
                    "stale": v["stale"],
                    "codingComplete": false,
                    "secretsRedacted": true,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{actor_kind_for_request, is_readonly_actor};

    #[test]
    fn actor_classification_separates_readonly_non_owner_agent_and_owner() {
        assert!(is_readonly_actor("mobile:readonly:dev-1"));
        assert!(!is_readonly_actor("mobile:standard:dev-1"));
        assert!(!is_readonly_actor("desktop_owner:local-human"));
        assert_eq!(
            actor_kind_for_request("mobile:readonly", &json!({})),
            "non_owner"
        );
        assert_eq!(
            actor_kind_for_request("agent:bot-1", &json!({})),
            "non_owner"
        );
        assert_eq!(
            actor_kind_for_request("mobile:standard", &json!({})),
            "owner"
        );
        assert_eq!(
            actor_kind_for_request(
                "desktop_owner:local-human",
                &json!({ "actorKind": "agent" })
            ),
            "agent"
        );
        assert_eq!(
            actor_kind_for_request("desktop_owner:local-human", &json!({})),
            "owner"
        );
    }
}
