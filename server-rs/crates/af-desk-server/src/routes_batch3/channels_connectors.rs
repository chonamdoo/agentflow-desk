use af_desk_db::write::new_uuid;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::{Batch3Context, check_opt_ssrf_url};
use crate::routes_wave0::json_response_opts;

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path.starts_with("/channels") {
        return handle_channels(method, path, ctx).await;
    }
    if path == "/connectors" || path.starts_with("/connectors/") {
        return handle_connectors(method, path, ctx).await;
    }
    None
}

async fn handle_channels(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/channels").unwrap_or("");
    let b1 = ctx.as_batch1();

    match (method, sub) {
        (&Method::GET, "/connectors") => {
            let res = run_db(ctx.db, |db| db.list_connectors()).await;
            return Some(match res {
                Ok(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "connectors": list }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/pairings") => {
            let list: Vec<Value> = ctx
                .state
                .pairings
                .lock()
                .map(|m| m.values().cloned().collect())
                .unwrap_or_default();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "pairings": list }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/pairings/request") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let pid = new_uuid();
            let entry = json!({ "id": pid, "status": "pending", "payload": body });
            if let Ok(mut m) = ctx.state.pairings.lock() {
                m.insert(pid, entry.clone());
            }
            return Some(json_response_opts(
                StatusCode::CREATED,
                &entry,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/pairings/confirm") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Some(pid) = body.get("id").and_then(Value::as_str)
                && let Ok(mut m) = ctx.state.pairings.lock()
                && let Some(entry) = m.get_mut(pid)
                && let Some(obj) = entry.as_object_mut()
            {
                obj.insert("status".to_string(), Value::String("confirmed".to_string()));
                return Some(json_response_opts(
                    StatusCode::OK,
                    entry,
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
        _ => {}
    }

    if let Some(pid) = sub.strip_prefix("/pairings/")
        && !pid.is_empty()
        && !pid.contains('/')
        && *method == Method::DELETE
    {
        let removed = ctx
            .state
            .pairings
            .lock()
            .ok()
            .and_then(|mut m| m.remove(pid));
        return Some(match removed {
            Some(_) => json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "id": pid }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            None => ctx.err(
                StatusCode::NOT_FOUND,
                "pairing_not_found",
                "Channel pairing not found",
            ),
        });
    }

    if let Some(rest) = sub.strip_prefix("/connectors/") {
        let mut parts = rest.splitn(2, '/');
        let provider = parts.next()?.to_string();
        let action = parts.next();
        if action.is_none() && *method == Method::PUT {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Err(msg) =
                check_opt_ssrf_url(&body, &["webhookUrl", "endpoint", "url", "baseUrl"])
            {
                return Some(ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg));
            }
            if let Some(obj) = body.as_object_mut() {
                obj.entry("id")
                    .or_insert_with(|| Value::String(provider.clone()));
                obj.entry("kind").or_insert_with(|| Value::String(provider));
            }
            let res = run_db(ctx.db, move |db| db.upsert_connector(&body)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if action.is_none() && *method == Method::DELETE {
            let res = run_db(ctx.db, move |db| db.delete_connector(&provider)).await;
            return Some(match res {
                Ok(deleted) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": deleted }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    None
}

async fn handle_connectors(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/connectors").unwrap_or("");
    let b1 = ctx.as_batch1();

    if sub.is_empty() || sub == "/" {
        if *method == Method::GET {
            let res = run_db(ctx.db, |db| db.list_connectors()).await;
            return Some(match res {
                Ok(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "connectors": list }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Err(msg) =
                check_opt_ssrf_url(&body, &["webhookUrl", "endpoint", "url", "baseUrl"])
            {
                return Some(ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg));
            }
            if let Some(cfg) = body.get("config")
                && let Err(msg) =
                    check_opt_ssrf_url(cfg, &["webhookUrl", "endpoint", "url", "baseUrl"])
            {
                return Some(ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg));
            }
            let res = run_db(ctx.db, move |db| db.upsert_connector(&body)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = sub.strip_prefix("/bots/") {
        let segs: Vec<&str> = rest.split('/').collect();
        if segs.len() == 2 && segs[1] == "bindings" && *method == Method::GET {
            let bid = segs[0].to_string();
            let bid_resp = bid.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_channel_bindings(&bid)).await;
            return Some(match res {
                Ok(bindings) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bid_resp, "bindings": bindings }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if segs.len() == 3 && segs[1] == "bindings" && *method == Method::PUT {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let bid = segs[0].to_string();
            let cid = segs[2].to_string();
            let mode = body
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("read_only")
                .to_string();
            let explicit_owner_only = match body.get("ownerOnlyChat") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(v)) => Some(*v),
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_owner_only_chat",
                        "ownerOnlyChat must be a boolean",
                    ));
                }
            };
            let allowlist = match body.get("allowlist") {
                None | Some(Value::Null) => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_allowlist",
                        "allowlist must be a JSON object",
                    ));
                }
            };
            let allowlist_owner_only = match allowlist.get("ownerOnlyChat") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(v)) => Some(*v),
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_allowlist",
                        "allowlist.ownerOnlyChat must be a boolean",
                    ));
                }
            };
            let owner_only = explicit_owner_only.or(allowlist_owner_only).unwrap_or(true);
            let res = run_db(ctx.db, move |db| {
                db.upsert_bot_channel_binding(&bid, &cid, &mode, owner_only, &allowlist)
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if segs.len() == 3 && segs[1] == "bindings" && *method == Method::DELETE {
            let bid = segs[0].to_string();
            let cid = segs[2].to_string();
            let res = run_db(ctx.db, move |db| db.delete_bot_channel_binding(&bid, &cid)).await;
            return Some(match res {
                Ok(true) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Ok(false) => ctx.err(
                    StatusCode::NOT_FOUND,
                    "binding_not_found",
                    "Bot channel binding not found",
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = sub.strip_prefix('/') {
        let mut parts = rest.splitn(2, '/');
        let cid = parts.next()?.to_string();
        let action = parts.next();
        if action.is_none() && *method == Method::DELETE {
            let res = run_db(ctx.db, move |db| db.delete_connector(&cid)).await;
            return Some(match res {
                Ok(deleted) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": deleted }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use http::Method;

    use crate::auth::IngressMode;
    use crate::capability::{ProbeCtx, State, match_route};
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch2::Batch2State;
    use crate::routes_batch3::{Batch3Context, Batch3State};
    use crate::routes_wave0::HostRuntimeState;

    #[tokio::test]
    async fn gated_stub_routes_are_claimed_by_capability_and_not_handled_here() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let data_dir = std::env::temp_dir();
        let probe = ProbeCtx::default();

        let gated_cases: &[(Method, &str, &str)] = &[
            (Method::POST, "/webhooks/slack", "channels.delivery"),
            (Method::GET, "/webhooks/slack", "channels.delivery"),
            (Method::POST, "/webhooksx", "channels.delivery"),
            (Method::GET, "/channels/ingress", "channels.delivery"),
            (Method::GET, "/channels/status", "channels.delivery"),
            (
                Method::POST,
                "/channels/inbound/email/preview",
                "channels.delivery",
            ),
            (Method::POST, "/channels/inbound", "channels.delivery"),
            (Method::POST, "/channels/inbound/test", "channels.delivery"),
            (Method::GET, "/channels/tickets", "bots.action_tickets"),
            (Method::POST, "/channels/tickets", "bots.action_tickets"),
            (
                Method::POST,
                "/channels/connectors/slack/send",
                "channels.delivery",
            ),
            (
                Method::GET,
                "/channels/connectors/slack/test",
                "channels.delivery",
            ),
            (
                Method::POST,
                "/channels/connectors/slack/webhook",
                "channels.delivery",
            ),
            (
                Method::PUT,
                "/channels/connectors/slack/send",
                "channels.delivery",
            ),
            (
                Method::POST,
                "/channels/connectors//send",
                "channels.delivery",
            ),
            (Method::POST, "/connectors/c-1/test", "connectors.runtime"),
            (Method::POST, "/connectors//test", "connectors.runtime"),
            (
                Method::POST,
                "/connectors/c-1/oauth/start",
                "connectors.runtime",
            ),
            (
                Method::POST,
                "/connectors/c-1/oauth/complete",
                "connectors.runtime",
            ),
            (Method::POST, "/connectors/c-1/sync", "connectors.runtime"),
            (
                Method::POST,
                "/connectors/c-1/send-request",
                "connectors.runtime",
            ),
            (
                Method::POST,
                "/connectors/c-1/send-execute",
                "connectors.runtime",
            ),
        ];

        for (method, trimmed_path, expected_cap) in gated_cases {
            let api_path = format!("/api{trimmed_path}");
            let row = match_route(method, &api_path)
                .unwrap_or_else(|| panic!("capability table missing {method} {api_path}"));
            assert_eq!(row.capability.id(), *expected_cap, "{method} {api_path}");
            assert!(
                matches!((row.state)(&probe), State::Unavailable(_)),
                "{method} {api_path} must be unavailable in capability table"
            );

            let ctx = Batch3Context {
                model_discovery: &model_discovery,
                db: &db,
                b2: &b2,
                state: &b3,
                realtime: &b4,
                data_dir: &data_dir,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor: "owner",
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                raw_query: None,
                body: b"{}",
            };
            let resp = super::handle(method, trimmed_path, &ctx).await;
            assert!(
                resp.is_none(),
                "dead stub arm still responded for {method} {trimmed_path}"
            );
        }
    }
}
