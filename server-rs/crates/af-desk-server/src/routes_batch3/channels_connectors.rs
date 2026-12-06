use std::fmt::Write as _;

use af_desk_db::write::sha256_lower_hex;
use af_desk_db::{ConfirmChannelPairingInput, CreateChannelPairingRequestInput};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::IngressMode;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::{Batch3Context, check_opt_ssrf_url};
use crate::routes_wave0::json_response_opts;

const PAIRING_CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CHANNEL_TOKEN_PREFIX: &str = "cdc_";

fn generate_confirmation_code() -> Result<String, &'static str> {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).map_err(|_| "os_rng_unavailable")?;
    let mut out = String::with_capacity(8);
    for b in raw {
        out.push(PAIRING_CODE_ALPHABET[(b & 31) as usize] as char);
    }
    Ok(out)
}

fn generate_channel_token() -> Result<String, &'static str> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|_| "os_rng_unavailable")?;
    let mut out = String::with_capacity(CHANNEL_TOKEN_PREFIX.len() + 64);
    out.push_str(CHANNEL_TOKEN_PREFIX);
    for b in raw {
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn parse_required_string(body: &Value, field: &str) -> Result<String, String> {
    body.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{field} must be a non-empty string"))
}

fn parse_required_string_vec(body: &Value, field: &str) -> Result<Vec<String>, String> {
    let arr = body
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{field} must be an array of strings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str() else {
            return Err(format!("{field} entries must be strings"));
        };
        out.push(s.to_string());
    }
    Ok(out)
}

fn parse_opt_string_vec(body: &Value, field: &str) -> Result<Option<Vec<String>>, String> {
    match body.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(format!("{field} entries must be strings"));
                };
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("{field} must be an array of strings")),
    }
}

fn parse_opt_i64(body: &Value, field: &str) -> Result<Option<i64>, String> {
    match body.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("{field} must be an integer")),
    }
}

fn require_local_pairing_ingress(
    ingress_mode: &IngressMode,
    actor: &str,
    message: &str,
) -> Result<(), (StatusCode, &'static str, String)> {
    if matches!(ingress_mode, IngressMode::Local) && actor.starts_with("desktop_owner:") {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "local_confirmation_required",
            message.to_string(),
        ))
    }
}

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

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
            let res = run_db(ctx.db, |db| db.list_channel_pairings()).await;
            return Some(match res {
                Ok(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "pairings": list.pairings, "pending": list.pending }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/pairings/request") => {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel pairing request must be initiated via a local Desk owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let provider = match parse_required_string(&body, "provider") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_provider", &msg));
                }
            };
            let sender_id = match parse_required_string(&body, "senderId") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_sender_id", &msg));
                }
            };
            let display_name = match parse_required_string(&body, "displayName") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_display_name", &msg));
                }
            };
            let requested_scopes = match parse_required_string_vec(&body, "requestedScopes") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "empty_channel_scopes", &msg));
                }
            };
            let allowed_projects = match parse_opt_string_vec(&body, "allowedProjects") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_project_id", &msg));
                }
            };
            let ttl_ms = match parse_opt_i64(&body, "ttlMs") {
                Ok(v) => v,
                Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_ttl", &msg)),
            };
            let confirmation_code = match generate_confirmation_code() {
                Ok(code) => code,
                Err(code) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        code,
                        "Failed to generate pairing confirmation code",
                    ));
                }
            };
            let confirmation_code_hash = sha256_lower_hex(confirmation_code.as_bytes());
            let input = CreateChannelPairingRequestInput {
                provider,
                sender_id,
                display_name,
                requested_scopes,
                allowed_projects,
                confirmation_code_hash,
                ttl_ms,
            };
            let res = run_db(ctx.db, move |db| db.create_channel_pairing_request(&input)).await;
            return Some(match res {
                Ok(pending) => with_no_store(json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "id": pending.pairing_id,
                        "pairingId": pending.pairing_id,
                        "status": "pending",
                        "confirmationCode": confirmation_code,
                        "pending": pending
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/pairings/confirm") => {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel pairing must be confirmed interactively via a local Desk session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if body.get("confirmedHuman") != Some(&Value::Bool(true)) {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "human_confirmation_required",
                    "Explicit confirmedHuman: true is required to confirm channel pairing",
                ));
            }
            let raw_pairing_id = body
                .get("pairingId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let raw_id = body
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let pairing_id = match (raw_pairing_id, raw_id) {
                (Some(a), Some(b)) if a != b => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_pairing_id",
                        "pairingId and id must match when both are provided",
                    ));
                }
                (Some(a), _) => a.to_string(),
                (None, Some(b)) => b.to_string(),
                (None, None) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_pairing_id",
                        "pairingId must be a non-empty string",
                    ));
                }
            };
            let confirmation_code = match parse_required_string(&body, "confirmationCode") {
                Ok(v) if v.len() <= 64 => v,
                _ => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_confirmation_code",
                        "confirmationCode must be a non-empty string up to 64 characters",
                    ));
                }
            };
            let granted_scopes = match parse_opt_string_vec(&body, "grantedScopes") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "empty_channel_scopes", &msg));
                }
            };
            let granted_projects = match parse_opt_string_vec(&body, "grantedProjects") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_project_id", &msg));
                }
            };
            let is_owner = match body.get("isOwner") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(v)) => *v,
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_is_owner",
                        "isOwner must be a boolean",
                    ));
                }
            };
            let ttl_ms = match parse_opt_i64(&body, "ttlMs") {
                Ok(v) => v,
                Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_ttl", &msg)),
            };
            let candidate_code_hash =
                sha256_lower_hex(confirmation_code.to_ascii_uppercase().as_bytes());
            let token = match generate_channel_token() {
                Ok(t) => t,
                Err(code) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        code,
                        "Failed to mint channel pairing token",
                    ));
                }
            };
            let token_hash = sha256_lower_hex(token.as_bytes());
            let input = ConfirmChannelPairingInput {
                pairing_id,
                candidate_code_hash,
                granted_scopes,
                granted_projects,
                is_owner,
                token_hash,
                ttl_ms,
            };
            let res = run_db(ctx.db, move |db| db.confirm_channel_pairing(&input)).await;
            return Some(match res {
                Ok(record) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "id": record.id,
                        "status": "confirmed",
                        "token": token,
                        "record": record
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            });
        }
        _ => {}
    }

    if let Some(pid) = sub.strip_prefix("/pairings/")
        && !pid.is_empty()
        && !pid.contains('/')
        && *method == Method::DELETE
    {
        if let Err((st, code, msg)) = require_local_pairing_ingress(
            ctx.ingress_mode,
            ctx.actor,
            "Channel pairing revocation requires a local Desk session",
        ) {
            return Some(ctx.err(st, code, &msg));
        }
        let pid_owned = pid.to_string();
        let res = run_db(ctx.db, move |db| db.revoke_channel_pairing(&pid_owned)).await;
        return Some(match res {
            Ok(true) => json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "id": pid }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(false) => ctx.err(
                StatusCode::NOT_FOUND,
                "pairing_not_found",
                "Channel pairing not found",
            ),
            Err(err) => db_error_response(err, &b1),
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
    use super::*;

    #[test]
    fn non_local_ingress_or_non_owner_actor_rejects_pairing_mutations() {
        assert!(
            require_local_pairing_ingress(
                &IngressMode::Local,
                "desktop_owner:local-human",
                "local"
            )
            .is_ok()
        );
        let remote = IngressMode::TailscaleServe {
            host: "desk.example.ts.net".to_string(),
        };
        let (st, code, _) =
            require_local_pairing_ingress(&remote, "desktop_owner:local-human", "local only")
                .expect_err("must reject remote tailscale");
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(code, "local_confirmation_required");

        let ssh = IngressMode::SshAttach { attach_port: 7777 };
        for actor in ["desktop_owner:local-human", "ssh_attach:sess-1"] {
            let (st, code, _) = require_local_pairing_ingress(&ssh, actor, "local only")
                .expect_err("must reject ssh attach");
            assert_eq!(st, StatusCode::FORBIDDEN);
            assert_eq!(code, "local_confirmation_required");
        }

        for actor in ["mobile:standard", "mobile:readonly", "qa:node", "anonymous"] {
            let (st, code, _) =
                require_local_pairing_ingress(&IngressMode::Local, actor, "owner only")
                    .expect_err("must reject non-owner actor on local ingress");
            assert_eq!(st, StatusCode::FORBIDDEN);
            assert_eq!(code, "local_confirmation_required");
        }
    }
}
