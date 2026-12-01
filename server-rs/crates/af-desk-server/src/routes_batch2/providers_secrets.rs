use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use af_desk_db::write::{new_uuid, now_iso, write_json_atomic};
use af_desk_db::{
    DbError, KNOWN_PROVIDER_IDS, is_known_provider_id, is_provider_disabled, is_setup_completed,
    normalize_provider_id, read_disabled_providers, read_settings_json,
};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::agy_account::{
    is_legacy_agy_alias, resolve_agy_account_env, resolve_user_home_dir,
};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/provider-accounts" {
        return match *method {
            Method::GET => {
                let res = run_db(ctx.db, |db| db.list_provider_accounts()).await;
                Some(match res {
                    Ok(list) => {
                        let secrets = read_secrets_map(ctx.data_dir);
                        let payload = build_provider_accounts_list_response(list, &secrets);
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let res = run_db(ctx.db, move |db| db.create_provider_account(&body)).await;
                Some(match res {
                    Ok(acc) => {
                        let secrets = read_secrets_map(ctx.data_dir);
                        let wrapped = wrap_provider_account_with_status(acc, &secrets);
                        json_response_opts(
                            StatusCode::CREATED,
                            &wrapped,
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => None,
        };
    }

    if path == "/provider-accounts/reorder" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let ids: Vec<String> = body
            .get("orderedIds")
            .or_else(|| body.get("accountIds"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let res = run_db(ctx.db, move |db| db.reorder_provider_accounts(&ids)).await;
        return Some(match res {
            Ok(list) => {
                let secrets = read_secrets_map(ctx.data_dir);
                let payload = build_provider_accounts_list_response(list, &secrets);
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/provider-accounts/active-env" && *method == Method::GET {
        let q = parse_query_map(ctx.raw_query);
        let raw_provider = q
            .get("provider")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "agy".to_string());
        let provider = normalize_account_provider_kind(&raw_provider).to_string();
        let requested_account_id = q
            .get("accountId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let accounts = run_db(ctx.db, |db| db.list_provider_accounts())
            .await
            .unwrap_or_default();
        let matched = select_active_account_for_provider(
            &accounts,
            &provider,
            requested_account_id.as_deref(),
        );
        let resolved_id = matched
            .as_ref()
            .and_then(|a| a.get("id").and_then(Value::as_str))
            .map(ToString::to_string);
        if provider == "agy" {
            let home_dir = resolve_user_home_dir(ctx.data_dir);
            let env_agy_home = std::env::var("AGY_HOME").ok();
            let resolved = resolve_agy_account_env(
                ctx.data_dir,
                &home_dir,
                env_agy_home.as_deref(),
                matched.as_ref(),
            );
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "provider": "agy",
                    "accountId": resolved_id,
                    "agyHome": resolved.agy_home,
                    "env": resolved.env,
                    "legacyFallbackUsed": resolved.legacy_fallback_used,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "provider": provider,
                "accountId": resolved_id,
                "agyHome": Value::Null,
                "env": json!({}),
                "legacyFallbackUsed": false,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/provider-accounts/probe-all" && *method == Method::POST {
        let res = run_db(ctx.db, |db| db.list_provider_accounts()).await;
        return Some(match res {
            Ok(list) => {
                let secrets = read_secrets_map(ctx.data_dir);
                let include_host = ctx.model_discovery.is_some_and(|cache| cache.has_verified_host_codex())
                    && !list.iter().any(is_host_codex_subscription);
                let candidates = list.iter().filter(|a| eligible_codex_subscription(a))
                    .filter_map(|a| Some((a["id"].as_str()?, Some(a))))
                    .chain(include_host.then_some(("default:codex", None)));
                let mut pending = stream::FuturesUnordered::new();
                let mut results = Vec::new();
                for (id, account) in candidates {
                    pending.push(async move {
                        batch_quota_probe_result(id, probe_codex_quota(id, account, ctx).await)
                    });
                    if pending.len() == 4 && let Some(Some(result)) = pending.next().await {
                        results.push(result);
                    }
                }
                while let Some(result) = pending.next().await {
                    results.extend(result);
                }
                drop(pending);
                let mut payload = build_provider_accounts_list_response(list, &secrets);
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("results".to_string(), Value::Array(results));
                }
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = path.strip_prefix("/provider-accounts/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or_default().to_string();
        if !id.is_empty() {
            match (method, parts.next()) {
                (&Method::PATCH, None) => {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let res =
                        run_db(ctx.db, move |db| db.update_provider_account(&id, &body)).await;
                    return Some(match res {
                        Ok(acc) => {
                            let secrets = read_secrets_map(ctx.data_dir);
                            let wrapped = wrap_provider_account_with_status(acc, &secrets);
                            json_response_opts(StatusCode::OK, &wrapped, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::DELETE, None) => {
                    let res = run_db(ctx.db, move |db| db.delete_provider_account(&id)).await;
                    return Some(match res {
                        Ok(()) => json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("probe")) => {
                    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let manual_refresh = has_explicit_manual_refresh(ctx.raw_query, &body);
                    if is_legacy_agy_alias(&id) {
                        if !manual_refresh {
                            return Some(manual_refresh_required_response(ctx));
                        }
                        let secrets = read_secrets_map(ctx.data_dir);
                        let wrapped = wrap_provider_account_with_status(
                            build_default_agy_probe_account(&id),
                            &secrets,
                        );
                        return Some(json_response_opts(
                            StatusCode::OK,
                            &wrapped,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let res = run_db(ctx.db, move |db| db.get_provider_account(&id)).await;
                    return Some(match res {
                        Ok(acc) => {
                            let is_agy = acc
                                .get("providerKind")
                                .and_then(Value::as_str)
                                .is_some_and(is_agy_provider_kind);
                            if is_agy && !manual_refresh {
                                return Some(manual_refresh_required_response(ctx));
                            }
                            let fresh = if is_agy {
                                None
                            } else {
                                match refresh_account_quota(&acc, ctx).await {
                                    Ok(fresh) => fresh,
                                    Err(err) => return Some(db_error_response(err, &b1)),
                                }
                            };
                            let secrets = read_secrets_map(ctx.data_dir);
                            let mut wrapped = wrap_provider_account_with_status(acc, &secrets);
                            if let (Some(obj), Some(fresh)) = (wrapped.as_object_mut(), fresh) {
                                obj.insert("ok".to_string(), Value::Bool(fresh));
                            }
                            json_response_opts(StatusCode::OK, &wrapped, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("login-command")) => {
                    if is_legacy_agy_alias(&id) {
                        let payload = build_login_command_payload(
                            &id,
                            "agy",
                            None,
                            ctx.data_dir,
                        );
                        return Some(json_response_opts(
                            StatusCode::OK,
                            &payload,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let res = run_db(ctx.db, move |db| db.get_provider_account(&id)).await;
                    return Some(match res {
                        Ok(acc) => {
                            let acc_id = acc["id"].as_str().unwrap_or("").to_string();
                            let kind = acc["providerKind"].as_str().unwrap_or("claude");
                            let payload = build_login_command_payload(
                                &acc_id,
                                kind,
                                Some(&acc),
                                ctx.data_dir,
                            );
                            json_response_opts(
                                StatusCode::OK,
                                &payload,
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                _ => {}
            }
        }
    }

    if path == "/providers" && *method == Method::GET {
        let disabled_list = read_disabled_providers(ctx.data_dir);
        let providers: Vec<Value> = KNOWN_PROVIDER_IDS
            .iter()
            .map(|id| {
                let is_disabled = is_provider_disabled(id, &disabled_list);
                json!({
                    "id": id,
                    "enabled": !is_disabled,
                    "disabled": is_disabled,
                })
            })
            .collect();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "providers": providers, "disabled": disabled_list }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(rest) = path.strip_prefix("/providers/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or_default().to_string();
        if !is_known_provider_id(&id) {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_provider",
                "Unknown provider",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        match (method, parts.next()) {
            (&Method::GET, None) => {
                let disabled_list = read_disabled_providers(ctx.data_dir);
                let is_disabled = is_provider_disabled(&id, &disabled_list);
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "id": id,
                        "enabled": !is_disabled,
                        "disabled": is_disabled,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            (&Method::PATCH, None) => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let Some(enabled) = body.get("enabled").and_then(Value::as_bool) else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Boolean field 'enabled' is required",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let data_dir = ctx.data_dir.to_path_buf();
                let pid = id.clone();
                let res = run_db(ctx.db, move |db| {
                    let disabled = db.toggle_provider_disabled(&data_dir, &pid, enabled)?;
                    Ok((pid, enabled, disabled))
                })
                .await;
                return Some(match res {
                    Ok((pid, en, dis)) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "id": pid, "enabled": en, "disabled": dis }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::POST, Some("refresh-models")) => {
                let accounts = run_db(ctx.db, |db| db.list_provider_accounts())
                    .await
                    .unwrap_or_default();
                let payload = if let Some(cache) = ctx.model_discovery {
                    let res = cache.refresh_provider(ctx.data_dir, &id, &accounts).await;
                    serde_json::to_value(res).unwrap_or_else(|_| {
                        json!({
                            "id": id,
                            "models": [],
                            "status": "failed",
                            "error": "Serialization error",
                            "fetchedAt": Value::Null,
                        })
                    })
                } else {
                    json!({
                        "id": id,
                        "models": [],
                        "status": "failed",
                        "error": "Model discovery cache unavailable",
                        "fetchedAt": Value::Null,
                    })
                };
                return Some(json_response_opts(
                    StatusCode::OK,
                    &payload,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            (&Method::GET, Some("history")) => {
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "provider": id, "entries": [] }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            (&Method::POST, Some("history/hide")) => {
                let _ = parse_json_body_or_empty_obj(ctx.body, ctx);
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "hidden": 0 }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            _ => {}
        }
    }

    if path == "/setup/status" && *method == Method::GET {
        let query = parse_query_map(ctx.raw_query);
        let refresh = matches!(
            query.get("refresh").map(String::as_str),
            Some("1" | "true")
        );
        let settings = read_settings_json(ctx.data_dir);
        let setup_completed = is_setup_completed(&settings);
        let status = ctx
            .state
            .setup_status_cache
            .get_status(ctx.data_dir, setup_completed, refresh)
            .await;
        return Some(json_response_opts(
            StatusCode::OK,
            &status,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(tool) = path.strip_prefix("/setup/login/")
        && *method == Method::POST
    {
        let Some((command, args)) = crate::setup_status::login_command_spec(tool) else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_tool",
                "Unknown tool",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "tool": tool, "command": command, "args": args }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/claude-sdk" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "installed": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/claude-sdk/install" && *method == Method::POST {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "installed": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/complete" && *method == Method::POST {
        let data_dir = ctx.data_dir.to_path_buf();
        let completed_at = now_iso();
        let patch = json!({
            "setupCompleted": true,
            "setup": {
                "completed": true,
                "completedAt": completed_at,
            }
        });
        let res = run_db(ctx.db, move |db| db.patch_settings_json(&data_dir, &patch)).await;
        return Some(match res {
            Ok(updated) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "setupCompleted": is_setup_completed(&updated),
                    "setup": updated["setup"],
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/secrets" && *method == Method::GET {
        let map = read_secrets_map(ctx.data_dir);
        let keys: Vec<Value> = map
            .keys()
            .map(|k| json!({ "key": k, "configured": true }))
            .collect();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "secrets": keys }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(key) = path.strip_prefix("/secrets/") {
        if key.is_empty()
            || key.contains('/')
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_secret_key",
                "Invalid secret key",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return match *method {
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let Some(val) = body
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Secret value is required",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let mut map = read_secrets_map(ctx.data_dir);
                map.insert(key.to_string(), val.to_string());
                if write_secrets_map(ctx.data_dir, &map).is_err() {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "write_failed",
                        "Failed to store secret",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "key": key, "configured": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let mut map = read_secrets_map(ctx.data_dir);
                map.remove(key);
                let _ = write_secrets_map(ctx.data_dir, &map);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "key": key }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/updates" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "currentVersion": ctx.version, "available": false }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/updates/notes" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "notes": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if matches!(
        path,
        "/updates/install" | "/updates/restart" | "/updates/rollback"
    ) && *method == Method::POST
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}

/// Detects the current host deployment kind matching `desk-protocol` `HostDeploymentKind`.
pub(crate) fn detect_current_host_kind() -> &'static str {
    if let Ok(raw) = std::env::var("AFDESK_HOST_KIND") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cloud_vm" => return "cloud_vm",
            "local_mac" => return "local_mac",
            "local_other" => return "local_other",
            _ => {}
        }
    }
    if cfg!(target_os = "macos") {
        "local_mac"
    } else {
        "local_other"
    }
}

fn infer_account_auth_state(account: &Value, secrets_map: &BTreeMap<String, String>) -> &'static str {
    let enabled = account
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auth_mode = account
        .get("authMode")
        .and_then(Value::as_str)
        .unwrap_or("subscription_cli");
    if auth_mode == "api_key" {
        let secret_key = account
            .get("vaultSecretRef")
            .and_then(Value::as_str)
            .map(|s| s.strip_prefix("vault:").unwrap_or(s));
        let has_key = secret_key.is_some_and(|k| secrets_map.contains_key(k));
        return if has_key { "ready" } else { "missing_key" };
    }
    if !enabled {
        return "not_connected";
    }
    "ready"
}

fn infer_account_host_compatibility(account: &Value) -> &'static str {
    let kind = account
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or("");
    if matches!(kind, "ollama" | "lmstudio") {
        "local_only"
    } else {
        "local_and_cloud"
    }
}

fn is_host_codex_subscription(account: &Value) -> bool {
    account["providerKind"] == "codex" && account["authMode"] == "subscription_cli"
        && (account["profileIsolation"] == "host_default" || account["id"] == "host:codex" || account["id"] == "default:codex")
}

fn eligible_codex_subscription(account: &Value) -> bool {
    account["providerKind"] == "codex" && account["authMode"] == "subscription_cli"
        && account["enabled"] == true && account["archivedAt"].is_null()
}

fn batch_quota_probe_result(id: &str, outcome: Result<Option<bool>, DbError>) -> Option<Value> {
    match outcome {
        Ok(Some(ok)) => Some(json!({ "id": id, "ok": ok })),
        Ok(None) => None,
        Err(err) => Some(json!({ "id": id, "ok": false, "error": err.to_string() })),
    }
}

async fn refresh_account_quota(account: &Value, ctx: &Batch2Context<'_>) -> Result<Option<bool>, DbError> {
    let Some(id) = account["id"].as_str().filter(|_| eligible_codex_subscription(account)) else {
        return Ok(None);
    };
    probe_codex_quota(id, Some(account), ctx).await
}

async fn probe_codex_quota(id: &str, account: Option<&Value>, ctx: &Batch2Context<'_>) -> Result<Option<bool>, DbError> {
    if is_provider_disabled("codex", &read_disabled_providers(ctx.data_dir)) {
        return Ok(None);
    }
    let Some(cache) = ctx.model_discovery else { return Ok(None); };
    let account_id = id.to_owned();
    let started = now_iso();
    let key = account_id.clone();
    let generation = run_db(ctx.db, move |db| db.begin_codex_quota_probe(&key)).await?;
    let observed = cache.codex_account_quota(ctx.data_dir, account).await;
    let fresh = observed.is_some();
    let windows = observed.unwrap_or_default().into_iter().map(|w| af_desk_db::RecordRateLimitWindowInput {
        account_id: account_id.clone(), provider: "codex".into(), window_id: w.window_id, status: w.status,
        used_percent: w.used_percent, resets_at: w.resets_at, observed_at: Some(started.clone()), session_id: None,
    }).collect();
    let applied = run_db(ctx.db, move |db| db.apply_codex_quota_probe(&account_id, generation, &started, windows)).await?;
    Ok(Some(applied && fresh))
}

fn wrap_provider_account_with_status(
    account: Value,
    secrets_map: &BTreeMap<String, String>,
) -> Value {
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let auth_state = infer_account_auth_state(&account, secrets_map);
    let host_compat = infer_account_host_compatibility(&account);
    let checked_at = now_iso();
    json!({
        "id": account_id,
        "account": account,
        "status": {
            "accountId": account_id,
            "authState": auth_state,
            "accountEmail": Value::Null,
            "loginExpiresAt": Value::Null,
            "quotaSnapshot": {
                "windows": [],
                "worstRemainingPercent": Value::Null,
                "status": "unknown",
                "resetsAt": Value::Null,
            },
            "cooldownUntil": Value::Null,
            "lastCheckedAt": checked_at,
            "hostCompatibility": host_compat,
            "errorMessage": Value::Null,
        }
    })
}

fn build_provider_accounts_list_response(
    accounts: Vec<Value>,
    secrets_map: &BTreeMap<String, String>,
) -> Value {
    let wrapped: Vec<Value> = accounts
        .into_iter()
        .map(|acc| wrap_provider_account_with_status(acc, secrets_map))
        .collect();
    json!({
        "accounts": wrapped,
        "hostKind": detect_current_host_kind(),
        "isBOff": false,
    })
}

fn is_agy_provider_kind(raw: &str) -> bool {
    normalize_account_provider_kind(raw) == "agy"
}

fn has_explicit_manual_refresh(raw_query: Option<&str>, body: &Value) -> bool {
    let q = parse_query_map(raw_query);
    let query_refresh = q.get("refresh").map(|s| s.trim());
    if query_refresh.is_some_and(|v| !v.eq_ignore_ascii_case("manual")) {
        return false;
    }
    let body_refresh = match body.get("refresh") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if !trimmed.eq_ignore_ascii_case("manual") {
                return false;
            }
            Some(trimmed)
        }
        Some(_) => return false,
    };
    query_refresh.is_some_and(|v| v.eq_ignore_ascii_case("manual"))
        || body_refresh.is_some_and(|v| v.eq_ignore_ascii_case("manual"))
}

fn manual_refresh_required_response(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        "manual_refresh_required",
        "Antigravity usage quota can only be refreshed manually with refresh=manual",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn build_default_agy_probe_account(id: &str) -> Value {
    json!({
        "id": id,
        "providerKind": "agy",
        "label": "AGY Default",
        "authMode": "subscription_cli",
        "profileIsolation": "host_default",
        "enabled": true,
    })
}

fn normalize_account_provider_kind(raw: &str) -> &str {
    let normalized = normalize_provider_id(raw);
    if normalized.eq_ignore_ascii_case("antigravity") || normalized.eq_ignore_ascii_case("agy") {
        "agy"
    } else {
        normalized
    }
}

fn account_matches_enabled_provider(account: &Value, norm_provider: &str) -> bool {
    account.get("enabled").and_then(Value::as_bool) == Some(true)
        && account
            .get("providerKind")
            .and_then(Value::as_str)
            .is_some_and(|kind| normalize_account_provider_kind(kind) == norm_provider)
}

pub(crate) fn select_active_account_for_provider(
    accounts: &[Value],
    provider: &str,
    requested_account_id: Option<&str>,
) -> Option<Value> {
    let norm_provider = normalize_account_provider_kind(provider);
    if let Some(req_id) = requested_account_id {
        if norm_provider == "agy" && is_legacy_agy_alias(req_id) {
            return None;
        }
        if let Some(exact) = accounts.iter().find(|a| {
            a.get("id").and_then(Value::as_str) == Some(req_id)
                && account_matches_enabled_provider(a, norm_provider)
        }) {
            return Some(exact.clone());
        }
    }
    accounts
        .iter()
        .find(|a| account_matches_enabled_provider(a, norm_provider))
        .cloned()
}

fn build_login_command_payload(
    account_id: &str,
    provider_kind: &str,
    account: Option<&Value>,
    data_dir: &Path,
) -> Value {
    let home_dir = resolve_user_home_dir(data_dir);
    let profile_dir_opt = account
        .and_then(|acc| acc.get("profileDir").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let p = std::path::PathBuf::from(s);
            if p.is_absolute() {
                p.display().to_string()
            } else {
                data_dir.join(p).display().to_string()
            }
        });

    match normalize_account_provider_kind(provider_kind) {
        "agy" => {
            let env_agy_home = std::env::var("AGY_HOME").ok();
            let resolved = resolve_agy_account_env(
                data_dir,
                &home_dir,
                env_agy_home.as_deref(),
                account,
            );
            json!({
                "accountId": account_id,
                "command": "agy acp --login",
                "argv": ["agy", "acp", "--login"],
                "envKeys": ["AGY_HOME"],
                "env": resolved.env,
                "cwd": resolved.agy_home,
                "profileDir": resolved.agy_home,
            })
        }
        "codex" => {
            let mut env = BTreeMap::new();
            let mut env_keys = Vec::new();
            if let Some(ref pdir) = profile_dir_opt {
                env.insert("CODEX_HOME".to_string(), pdir.clone());
                env_keys.push("CODEX_HOME".to_string());
            }
            let dir = profile_dir_opt.unwrap_or_else(|| home_dir.display().to_string());
            json!({
                "accountId": account_id,
                "command": "codex login",
                "argv": ["codex", "login"],
                "envKeys": env_keys,
                "env": env,
                "cwd": dir,
                "profileDir": dir,
            })
        }
        _ => {
            let mut env = BTreeMap::new();
            let mut env_keys = Vec::new();
            if let Some(ref pdir) = profile_dir_opt {
                env.insert("CLAUDE_CONFIG_DIR".to_string(), pdir.clone());
                env_keys.push("CLAUDE_CONFIG_DIR".to_string());
            }
            let dir = profile_dir_opt.unwrap_or_else(|| home_dir.display().to_string());
            json!({
                "accountId": account_id,
                "command": "claude login",
                "argv": ["claude", "login"],
                "envKeys": env_keys,
                "env": env,
                "cwd": dir,
                "profileDir": dir,
            })
        }
    }
}

fn read_secrets_map(data_dir: &Path) -> BTreeMap<String, String> {
    let file = data_dir.join("secrets.json");
    let Ok(raw) = fs::read_to_string(file) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, String>>(&raw).unwrap_or_default()
}

fn write_secrets_map(data_dir: &Path, map: &BTreeMap<String, String>) -> Result<(), ()> {
    let file = data_dir.join("secrets.json");
    let tmp = file.with_extension(format!("{}.tmp", new_uuid()));
    let encoded = serde_json::to_vec_pretty(map).map_err(|_| ())?;
    fs::write(&tmp, encoded).map_err(|_| ())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if fs::rename(&tmp, &file).is_err() {
        let _ = fs::remove_file(&tmp);
        let val = serde_json::to_value(map).map_err(|_| ())?;
        return write_json_atomic(&file, &val).map_err(|_| ());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::select_active_account_for_provider;
    use serde_json::json;

    #[test]
    fn batch_quota_probe_keeps_account_errors_alongside_other_results() {
        let results: Vec<_> = [
            ("skipped", Ok(None)),
            ("reservation-failed", Err(af_desk_db::DbError::Io(std::io::Error::other("reservation failed")))),
            ("fresh", Ok(Some(true))),
        ].into_iter().filter_map(|(id, outcome)| super::batch_quota_probe_result(id, outcome)).collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["id"], "reservation-failed");
        assert_eq!(results[0]["ok"], false);
        assert!(results[0]["error"].as_str().unwrap().contains("reservation failed"));
        assert_eq!(results[1], json!({ "id": "fresh", "ok": true }));
    }

    #[test]
    fn host_api_key_does_not_shadow_a_verified_codex_subscription() {
        let mut account = json!({ "id":"work", "providerKind":"codex", "authMode":"api_key", "profileIsolation":"host_default" });
        assert!(!super::is_host_codex_subscription(&account));
        account["authMode"] = json!("subscription_cli");
        assert!(super::is_host_codex_subscription(&account));
        account["profileIsolation"] = json!("isolated_dir");
        assert!(!super::is_host_codex_subscription(&account));
    }

    #[test]
    fn select_active_account_matches_antigravity_alias_for_agy() {
        let accounts = vec![
            json!({
                "id": "acc-disabled",
                "providerKind": "antigravity",
                "enabled": false,
            }),
            json!({
                "id": "acc-antigravity",
                "providerKind": "antigravity",
                "enabled": true,
            }),
            json!({
                "id": "acc-claude",
                "providerKind": "claude-code",
                "enabled": true,
            }),
        ];

        let matched_agy = select_active_account_for_provider(&accounts, "agy", None)
            .expect("should match enabled antigravity account for agy");
        assert_eq!(matched_agy["id"], "acc-antigravity");

        let matched_explicit =
            select_active_account_for_provider(&accounts, "agy", Some("acc-antigravity"))
                .expect("should match requested antigravity account for agy");
        assert_eq!(matched_explicit["id"], "acc-antigravity");

        let legacy_fallback =
            select_active_account_for_provider(&accounts, "agy", Some("default:agy"));
        assert!(legacy_fallback.is_none());

        let matched_claude = select_active_account_for_provider(&accounts, "claude", None)
            .expect("should match claude-code alias for claude");
        assert_eq!(matched_claude["id"], "acc-claude");
    }

    #[test]
    fn agy_manual_refresh_contract_and_probe_all_exclusion() {
        assert!(super::is_agy_provider_kind("agy"));
        assert!(super::is_agy_provider_kind("antigravity"));
        assert!(!super::is_agy_provider_kind("codex"));

        assert!(!super::has_explicit_manual_refresh(None, &json!({})));
        assert!(!super::has_explicit_manual_refresh(
            Some("refresh=auto"),
            &json!({})
        ));
        assert!(!super::has_explicit_manual_refresh(
            None,
            &json!({ "refresh": "auto" })
        ));
        assert!(!super::has_explicit_manual_refresh(
            Some("refresh=manual"),
            &json!({ "refresh": "auto" })
        ));
        assert!(!super::has_explicit_manual_refresh(
            None,
            &json!({ "refresh": true })
        ));
        assert!(super::has_explicit_manual_refresh(
            Some("refresh=manual"),
            &json!({})
        ));
        assert!(super::has_explicit_manual_refresh(
            None,
            &json!({ "refresh": "manual" })
        ));

        let agy_acc = json!({
            "id": "acc-agy",
            "providerKind": "antigravity",
            "authMode": "subscription_cli",
            "enabled": true,
            "archivedAt": null,
        });
        assert!(!super::eligible_codex_subscription(&agy_acc));
    }
}
