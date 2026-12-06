use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{
    DbError, KNOWN_PROVIDER_IDS, is_known_provider_id, is_provider_disabled, is_setup_completed,
    normalize_provider_id, read_disabled_providers, read_settings_json,
};
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::agy_account::{resolve_agy_account_env, resolve_user_home_dir};
use crate::providers::{ProfileDirEnv, QuotaRefreshPolicy, SupportedProvider};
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
                let mut body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let api_key = extract_non_empty_api_key(&mut body);
                let requested_auth_mode = body
                    .get("authMode")
                    .and_then(Value::as_str)
                    .unwrap_or("subscription_cli");
                if requested_auth_mode == "api_key"
                    && let Some(raw_ref) = body
                        .get("vaultSecretRef")
                        .and_then(Value::as_str)
                        .filter(|s| s.starts_with("vault:"))
                {
                    let stripped = raw_ref.strip_prefix("vault:").unwrap_or(raw_ref);
                    if !is_valid_secret_key(stripped) {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_secret_key",
                            "Invalid secret key",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
                if let Err(err) =
                    validate_create_provider_account_profile_input(ctx.data_dir, &body)
                {
                    return Some(profile_dir_error_response(err, ctx));
                }
                let res = run_db(ctx.db, move |db| db.create_provider_account(&body)).await;
                Some(match res {
                    Ok(acc) => {
                        if let Err(err) = ensure_isolated_profile_dir(ctx.data_dir, &acc) {
                            if let Some(acc_id) = acc
                                .get("id")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                            {
                                let _ =
                                    run_db(ctx.db, move |db| db.delete_provider_account(&acc_id))
                                        .await;
                            }
                            return Some(profile_dir_error_response(err, ctx));
                        }
                        let secrets = if acc.get("authMode").and_then(Value::as_str)
                            == Some("api_key")
                            && let Some(ref key_value) = api_key
                        {
                            let Some(secret_key) =
                                account_vault_secret_key(&acc).filter(|k| is_valid_secret_key(k))
                            else {
                                if let Some(acc_id) = acc.get("id").and_then(Value::as_str) {
                                    let rollback_id = acc_id.to_string();
                                    let _ = run_db(ctx.db, move |db| {
                                        db.delete_provider_account(&rollback_id)
                                    })
                                    .await;
                                }
                                return Some(json_error_opts(
                                    StatusCode::BAD_REQUEST,
                                    "invalid_secret_key",
                                    "Invalid secret key",
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            };
                            match persist_secret_entry(ctx, secret_key, key_value) {
                                Ok(updated) => updated,
                                Err(()) => {
                                    if let Some(acc_id) = acc.get("id").and_then(Value::as_str) {
                                        let rollback_id = acc_id.to_string();
                                        let _ = run_db(ctx.db, move |db| {
                                            db.delete_provider_account(&rollback_id)
                                        })
                                        .await;
                                    }
                                    return Some(json_error_opts(
                                        StatusCode::INTERNAL_SERVER_ERROR,
                                        "write_failed",
                                        "Failed to store secret",
                                        ctx.csp_host,
                                        ctx.skip_csp,
                                    ));
                                }
                            }
                        } else {
                            read_secrets_map(ctx.data_dir)
                        };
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
            .unwrap_or_else(|| SupportedProvider::Agy.id().to_string());
        let resolved_provider = SupportedProvider::from_id(&raw_provider).ok();
        let provider = resolved_provider
            .map(|p| p.id().to_string())
            .unwrap_or_else(|| normalize_account_provider_kind(&raw_provider).to_string());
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
        if resolved_provider == Some(SupportedProvider::Agy) {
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
                    "provider": provider,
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
                let mut candidates: Vec<(SupportedProvider, String, Option<&Value>)> = Vec::new();
                for provider in SupportedProvider::ALL
                    .into_iter()
                    .filter(|p| p.descriptor().quota_refresh == QuotaRefreshPolicy::AutomaticProbe)
                {
                    let include_host = ctx
                        .model_discovery
                        .is_some_and(|cache| cache.has_verified_host_quota_provider(provider))
                        && !list
                            .iter()
                            .any(|a| is_host_quota_subscription_for(a, provider));
                    for acc in &list {
                        if eligible_quota_subscription_for(acc, provider)
                            && let Some(id) = acc["id"].as_str()
                        {
                            candidates.push((provider, id.to_owned(), Some(acc)));
                        }
                    }
                    if include_host {
                        candidates.push((provider, format!("default:{}", provider.id()), None));
                    }
                }
                let mut pending = stream::FuturesUnordered::new();
                let mut results = Vec::new();
                for (provider, id, account) in candidates {
                    pending.push(async move {
                        let outcome = probe_account_quota(provider, &id, account, ctx).await;
                        batch_quota_probe_result(&id, outcome)
                    });
                    if pending.len() == 4
                        && let Some(Some(result)) = pending.next().await
                    {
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
                    let mut body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let api_key = match take_patch_api_key(&mut body) {
                        Ok(PatchApiKey::Omitted) => None,
                        Ok(PatchApiKey::Provided(v)) => Some(v),
                        Err(msg) => {
                            return Some(json_error_opts(
                                StatusCode::BAD_REQUEST,
                                "invalid_request",
                                msg,
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                    };
                    if let Some(ref key_value) = api_key {
                        let lookup_id = id.clone();
                        let existing =
                            match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id))
                                .await
                            {
                                Ok(acc) => acc,
                                Err(err) => return Some(db_error_response(err, &b1)),
                            };
                        if existing.get("authMode").and_then(Value::as_str) == Some("api_key") {
                            let Some(secret_key) = account_vault_secret_key(&existing)
                                .filter(|k| is_valid_secret_key(k))
                                .map(ToString::to_string)
                            else {
                                return Some(json_error_opts(
                                    StatusCode::BAD_REQUEST,
                                    "invalid_secret_key",
                                    "Invalid secret key",
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            };
                            let (updated_secrets, previous_secret) =
                                match persist_secret_entry_with_previous(
                                    ctx,
                                    &secret_key,
                                    key_value,
                                ) {
                                    Ok(pair) => pair,
                                    Err(()) => {
                                        return Some(json_error_opts(
                                            StatusCode::INTERNAL_SERVER_ERROR,
                                            "write_failed",
                                            "Failed to store secret",
                                            ctx.csp_host,
                                            ctx.skip_csp,
                                        ));
                                    }
                                };
                            let res =
                                run_db(ctx.db, move |db| db.update_provider_account(&id, &body))
                                    .await;
                            return Some(match res {
                                Ok(acc) => {
                                    let wrapped =
                                        wrap_provider_account_with_status(acc, &updated_secrets);
                                    json_response_opts(
                                        StatusCode::OK,
                                        &wrapped,
                                        ctx.csp_host,
                                        ctx.skip_csp,
                                    )
                                }
                                Err(err) => {
                                    restore_secret_entry(
                                        ctx,
                                        &secret_key,
                                        key_value,
                                        previous_secret,
                                    );
                                    db_error_response(err, &b1)
                                }
                            });
                        }
                    }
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
                    let res = run_db(ctx.db, move |db| {
                        let existing = db.get_provider_account(&id)?;
                        db.delete_provider_account(&id)?;
                        let secret_key = if existing.get("authMode").and_then(Value::as_str)
                            == Some("api_key")
                        {
                            account_vault_secret_key(&existing)
                                .filter(|k| is_valid_secret_key(k))
                                .map(ToString::to_string)
                        } else {
                            None
                        };
                        let remaining_has_ref = if let Some(ref key) = secret_key {
                            db.list_provider_accounts()?
                                .iter()
                                .any(|acc| account_vault_secret_key(acc) == Some(key.as_str()))
                        } else {
                            false
                        };
                        Ok(secret_key.filter(|_| !remaining_has_ref))
                    })
                    .await;
                    return Some(match res {
                        Ok(Some(secret_key)) => {
                            if remove_secret_entry(ctx, &secret_key).is_err() {
                                return Some(json_error_opts(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "write_failed",
                                    "Failed to remove secret",
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            }
                            json_response_opts(
                                StatusCode::OK,
                                &json!({ "ok": true }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Ok(None) => json_response_opts(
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
                    if let Some(legacy_provider) = SupportedProvider::ALL
                        .into_iter()
                        .find(|p| p.descriptor().setup.matches_legacy_account_alias(&id))
                    {
                        let desc = legacy_provider.descriptor();
                        if !manual_refresh {
                            return Some(manual_refresh_required_response(ctx, desc.display_name));
                        }
                        let secrets = read_secrets_map(ctx.data_dir);
                        let wrapped = wrap_provider_account_with_status(
                            build_default_legacy_probe_account(&id, legacy_provider),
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
                            let resolved = acc
                                .get("providerKind")
                                .and_then(Value::as_str)
                                .and_then(|raw| SupportedProvider::from_id(raw).ok());
                            let fresh = match resolved.map(|p| (p, p.descriptor().quota_refresh)) {
                                Some((provider, QuotaRefreshPolicy::ManualOnly)) => {
                                    if !manual_refresh {
                                        return Some(manual_refresh_required_response(
                                            ctx,
                                            provider.descriptor().display_name,
                                        ));
                                    }
                                    None
                                }
                                Some((provider, QuotaRefreshPolicy::AutomaticProbe)) => {
                                    match refresh_account_quota(provider, &acc, ctx).await {
                                        Ok(fresh) => fresh,
                                        Err(err) => return Some(db_error_response(err, &b1)),
                                    }
                                }
                                Some((_, QuotaRefreshPolicy::NotTracked)) | None => None,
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
                    if let Some(legacy_provider) = SupportedProvider::ALL
                        .into_iter()
                        .find(|p| p.descriptor().setup.matches_legacy_account_alias(&id))
                    {
                        let Some(payload) = build_login_command_payload(
                            &id,
                            legacy_provider.id(),
                            ctx.data_dir,
                            None,
                        ) else {
                            return Some(json_error_opts(
                                StatusCode::BAD_REQUEST,
                                "unknown_provider",
                                "Unsupported provider for login command",
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        };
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
                            let validated_profile_dir =
                                match ensure_isolated_profile_dir(ctx.data_dir, &acc) {
                                    Ok(dir) => dir,
                                    Err(err) => return Some(profile_dir_error_response(err, ctx)),
                                };
                            let acc_id = acc["id"].as_str().unwrap_or("").to_string();
                            let kind = acc["providerKind"].as_str().unwrap_or("");
                            let Some(payload) = build_login_command_payload(
                                &acc_id,
                                kind,
                                ctx.data_dir,
                                validated_profile_dir.as_deref(),
                            ) else {
                                return Some(json_error_opts(
                                    StatusCode::BAD_REQUEST,
                                    "unknown_provider",
                                    "Unsupported provider for login command",
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            };
                            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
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
            _ => {}
        }
    }

    if path == "/setup/status" && *method == Method::GET {
        let query = parse_query_map(ctx.raw_query);
        let refresh = matches!(query.get("refresh").map(String::as_str), Some("1" | "true"));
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
        if !is_valid_secret_key(key) {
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
                    .map(str::trim)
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
                if persist_secret_entry(ctx, key, val).is_err() {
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
                if remove_secret_entry(ctx, key).is_err() {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "write_failed",
                        "Failed to remove secret",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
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

    None
}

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

fn infer_account_auth_state(
    account: &Value,
    secrets_map: &BTreeMap<String, String>,
) -> &'static str {
    let enabled = account
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auth_mode = account
        .get("authMode")
        .and_then(Value::as_str)
        .unwrap_or("subscription_cli");
    if auth_mode == "api_key" {
        let has_key = account_vault_secret_key(account)
            .and_then(|k| secrets_map.get(k))
            .is_some_and(|v| !v.trim().is_empty());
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

fn is_host_quota_subscription_for(account: &Value, provider: SupportedProvider) -> bool {
    let matches_provider = account["providerKind"]
        .as_str()
        .is_some_and(|raw| SupportedProvider::from_id(raw) == Ok(provider));
    let host_alias = format!("host:{}", provider.id());
    let default_alias = format!("default:{}", provider.id());
    matches_provider
        && account["authMode"] == "subscription_cli"
        && (account["profileIsolation"] == "host_default"
            || account["id"] == host_alias.as_str()
            || account["id"] == default_alias.as_str())
}

fn eligible_quota_subscription_for(account: &Value, provider: SupportedProvider) -> bool {
    let matches_provider = provider.descriptor().quota_refresh
        == QuotaRefreshPolicy::AutomaticProbe
        && account["providerKind"]
            .as_str()
            .is_some_and(|raw| SupportedProvider::from_id(raw) == Ok(provider));
    matches_provider
        && account["authMode"] == "subscription_cli"
        && account["enabled"] == true
        && account["archivedAt"].is_null()
}

#[cfg(test)]
fn eligible_quota_subscription(account: &Value) -> Option<SupportedProvider> {
    SupportedProvider::ALL
        .into_iter()
        .find(|&provider| eligible_quota_subscription_for(account, provider))
}

fn batch_quota_probe_result(id: &str, outcome: Result<Option<bool>, DbError>) -> Option<Value> {
    match outcome {
        Ok(Some(ok)) => Some(json!({ "id": id, "ok": ok })),
        Ok(None) => None,
        Err(err) => Some(json!({ "id": id, "ok": false, "error": err.to_string() })),
    }
}

async fn refresh_account_quota(
    provider: SupportedProvider,
    account: &Value,
    ctx: &Batch2Context<'_>,
) -> Result<Option<bool>, DbError> {
    let Some(id) = account["id"]
        .as_str()
        .filter(|_| eligible_quota_subscription_for(account, provider))
    else {
        return Ok(None);
    };
    probe_account_quota(provider, id, Some(account), ctx).await
}

async fn probe_account_quota(
    provider: SupportedProvider,
    id: &str,
    account: Option<&Value>,
    ctx: &Batch2Context<'_>,
) -> Result<Option<bool>, DbError> {
    if provider.descriptor().quota_refresh != QuotaRefreshPolicy::AutomaticProbe
        || is_provider_disabled(provider.id(), &read_disabled_providers(ctx.data_dir))
    {
        return Ok(None);
    }
    let Some(cache) = ctx.model_discovery else {
        return Ok(None);
    };
    let account_id = id.to_owned();
    let provider_id = provider.id().to_owned();
    let started = now_iso();
    let key = account_id.clone();
    let generation = run_db(ctx.db, move |db| db.begin_codex_quota_probe(&key)).await?;
    let observed = cache
        .probe_account_quota(provider, ctx.data_dir, account)
        .await;
    let fresh = observed.is_some();
    let windows = observed
        .unwrap_or_default()
        .into_iter()
        .map(|w| af_desk_db::RecordRateLimitWindowInput {
            account_id: account_id.clone(),
            provider: provider_id.clone(),
            window_id: w.window_id,
            status: w.status,
            used_percent: w.used_percent,
            resets_at: w.resets_at,
            observed_at: Some(started.clone()),
            session_id: None,
        })
        .collect();
    let applied = run_db(ctx.db, move |db| {
        db.apply_codex_quota_probe(&account_id, generation, &started, windows)
    })
    .await?;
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

fn manual_refresh_required_response(
    ctx: &Batch2Context<'_>,
    display_name: &str,
) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        "manual_refresh_required",
        &format!("{display_name} usage quota can only be refreshed manually with refresh=manual"),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn build_default_legacy_probe_account(id: &str, legacy_provider: SupportedProvider) -> Value {
    let desc = legacy_provider.descriptor();
    json!({
        "id": id,
        "providerKind": legacy_provider.id(),
        "label": format!("{} Default", desc.display_name),
        "authMode": "subscription_cli",
        "profileIsolation": "host_default",
        "enabled": true,
    })
}

fn normalize_account_provider_kind(raw: &str) -> &str {
    match SupportedProvider::from_id(raw) {
        Ok(provider) => provider.id(),
        Err(_) => normalize_provider_id(raw),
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
        if SupportedProvider::from_id(norm_provider)
            .is_ok_and(|p| p.descriptor().setup.matches_legacy_account_alias(req_id))
        {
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

#[derive(Debug, PartialEq, Eq)]
enum ProfileDirError {
    Invalid(String),
    Io(String),
}

fn profile_dir_error_response(
    err: ProfileDirError,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        ProfileDirError::Invalid(msg) => json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_profile_dir",
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        ProfileDirError::Io(msg) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "profile_dir_io_error",
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn canonicalize_data_dir(data_dir: &Path) -> Result<PathBuf, ProfileDirError> {
    let meta = fs::symlink_metadata(data_dir)
        .map_err(|err| ProfileDirError::Io(format!("Failed to inspect data_dir: {err}")))?;
    if meta.file_type().is_symlink() {
        return Err(ProfileDirError::Invalid(
            "data_dir must not be a symlink".to_string(),
        ));
    }
    if !meta.is_dir() {
        return Err(ProfileDirError::Invalid(
            "data_dir must be a directory".to_string(),
        ));
    }
    fs::canonicalize(data_dir)
        .map_err(|err| ProfileDirError::Io(format!("Failed to canonicalize data_dir: {err}")))
}

fn validate_account_id_segment(raw_id: &str) -> Result<(), ProfileDirError> {
    if raw_id.trim().is_empty() || raw_id != raw_id.trim() || raw_id.contains('\0') {
        return Err(ProfileDirError::Invalid(
            "Account id must not be empty, whitespace-padded, or contain NUL".to_string(),
        ));
    }
    if raw_id.contains('/') || raw_id.contains('\\') {
        return Err(ProfileDirError::Invalid(
            "Account id must not contain path separators".to_string(),
        ));
    }
    let mut comps = Path::new(raw_id).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(ProfileDirError::Invalid(
            "Account id must be a single normal path segment".to_string(),
        )),
    }
}

fn resolve_isolated_profile_components(
    data_dir: &Path,
    raw: &str,
) -> Result<(PathBuf, Vec<OsString>), ProfileDirError> {
    if raw.trim().is_empty() || raw != raw.trim() || raw.contains('\0') || raw.contains('\\') {
        return Err(ProfileDirError::Invalid(
            "profileDir must be a non-empty path without whitespace padding, NUL, or backslashes"
                .to_string(),
        ));
    }
    let path = Path::new(raw);
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::Prefix(_) | Component::CurDir
        ) {
            return Err(ProfileDirError::Invalid(
                "profileDir contains disallowed path component".to_string(),
            ));
        }
    }
    let canonical_data_dir = canonicalize_data_dir(data_dir)?;
    let rel_path = if path.is_absolute() {
        path.strip_prefix(data_dir)
            .or_else(|_| path.strip_prefix(&canonical_data_dir))
            .map_err(|_| {
                ProfileDirError::Invalid(
                    "Absolute profileDir must be strictly beneath data_dir".to_string(),
                )
            })?
    } else {
        if path.components().any(|c| matches!(c, Component::RootDir)) {
            return Err(ProfileDirError::Invalid(
                "Relative profileDir must not contain root component".to_string(),
            ));
        }
        path
    };

    let mut rel_components = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => rel_components.push(seg.to_os_string()),
            _ => {
                return Err(ProfileDirError::Invalid(
                    "profileDir contains invalid relative component".to_string(),
                ));
            }
        }
    }
    if rel_components.is_empty() {
        return Err(ProfileDirError::Invalid(
            "profileDir must be strictly beneath data_dir".to_string(),
        ));
    }
    Ok((canonical_data_dir, rel_components))
}

fn verify_existing_profile_components(
    data_dir: &Path,
    rel_components: &[OsString],
) -> Result<(), ProfileDirError> {
    let mut cursor = data_dir.to_path_buf();
    for seg in rel_components {
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ProfileDirError::Invalid(
                        "profileDir must not traverse or target a symlink".to_string(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(ProfileDirError::Invalid(
                        "profileDir component is not a directory".to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => break,
            Err(err) => {
                return Err(ProfileDirError::Io(format!(
                    "Failed to inspect profileDir component: {err}"
                )));
            }
        }
    }
    Ok(())
}

fn validate_create_provider_account_profile_input(
    data_dir: &Path,
    body: &Value,
) -> Result<(), ProfileDirError> {
    let explicit_id = if let Some(id_val) = body.get("id")
        && !id_val.is_null()
    {
        let Some(raw_id) = id_val.as_str() else {
            return Err(ProfileDirError::Invalid(
                "Account id must be a string".to_string(),
            ));
        };
        if !raw_id.is_empty() {
            validate_account_id_segment(raw_id)?;
            Some(raw_id)
        } else {
            None
        }
    } else {
        None
    };

    if body.get("profileIsolation").and_then(Value::as_str) != Some("isolated_dir") {
        return Ok(());
    }

    let effective_raw = match body.get("profileDir") {
        Some(v) if !v.is_null() => {
            let Some(s) = v.as_str() else {
                return Err(ProfileDirError::Invalid(
                    "profileDir must be a string".to_string(),
                ));
            };
            s.to_string()
        }
        _ => format!("profiles/{}", explicit_id.unwrap_or("pending-account")),
    };
    let (_, rel_components) = resolve_isolated_profile_components(data_dir, &effective_raw)?;
    verify_existing_profile_components(data_dir, &rel_components)
}

fn ensure_isolated_profile_dir(
    data_dir: &Path,
    account: &Value,
) -> Result<Option<PathBuf>, ProfileDirError> {
    if account.get("profileIsolation").and_then(Value::as_str) != Some("isolated_dir") {
        return Ok(None);
    }
    if let Some(raw_id) = account.get("id").and_then(Value::as_str) {
        validate_account_id_segment(raw_id)?;
    }
    let Some(raw) = account.get("profileDir").and_then(Value::as_str) else {
        return Err(ProfileDirError::Invalid(
            "isolated_dir account is missing profileDir".to_string(),
        ));
    };
    let (canonical_data_dir, rel_components) = resolve_isolated_profile_components(data_dir, raw)?;

    let mut cursor = data_dir.to_path_buf();
    for seg in &rel_components {
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ProfileDirError::Invalid(
                        "profileDir must not traverse or target a symlink".to_string(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(ProfileDirError::Invalid(
                        "profileDir component is not a directory".to_string(),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                match fs::create_dir(&cursor) {
                    Ok(()) => {}
                    Err(create_err) if create_err.kind() == ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(&cursor).map_err(|e| {
                            ProfileDirError::Io(format!("Failed to inspect profileDir: {e}"))
                        })?;
                        if meta.file_type().is_symlink() || !meta.is_dir() {
                            return Err(ProfileDirError::Invalid(
                                "profileDir component is a symlink or non-directory".to_string(),
                            ));
                        }
                    }
                    Err(create_err) => {
                        return Err(ProfileDirError::Io(format!(
                            "Failed to create profileDir: {create_err}"
                        )));
                    }
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&cursor, fs::Permissions::from_mode(0o700)).map_err(
                        |err| {
                            ProfileDirError::Io(format!(
                                "Failed to set permissions on profileDir: {err}"
                            ))
                        },
                    )?;
                }
            }
            Err(err) => {
                return Err(ProfileDirError::Io(format!(
                    "Failed to inspect profileDir component: {err}"
                )));
            }
        }
    }

    let final_meta = fs::symlink_metadata(&cursor)
        .map_err(|err| ProfileDirError::Io(format!("Failed to verify profileDir: {err}")))?;
    if final_meta.file_type().is_symlink() || !final_meta.is_dir() {
        return Err(ProfileDirError::Invalid(
            "profileDir must resolve to a non-symlink directory".to_string(),
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cursor, fs::Permissions::from_mode(0o700)).map_err(|err| {
            ProfileDirError::Io(format!("Failed to enforce 0o700 on profileDir: {err}"))
        })?;
    }

    let canonical_target = fs::canonicalize(&cursor)
        .map_err(|err| ProfileDirError::Io(format!("Failed to canonicalize profileDir: {err}")))?;
    if canonical_target == canonical_data_dir || !canonical_target.starts_with(&canonical_data_dir)
    {
        return Err(ProfileDirError::Invalid(
            "profileDir must resolve strictly beneath canonical data_dir".to_string(),
        ));
    }
    Ok(Some(cursor))
}

fn build_login_command_payload(
    account_id: &str,
    provider_kind: &str,
    data_dir: &Path,
    validated_profile_dir: Option<&Path>,
) -> Option<Value> {
    let provider = SupportedProvider::from_id(provider_kind).ok()?;
    let desc = provider.descriptor();
    let mut argv = Vec::with_capacity(1 + desc.setup.login_args.len());
    argv.push(desc.binary_name);
    argv.extend_from_slice(desc.setup.login_args);

    match desc.account_env.profile_dir {
        ProfileDirEnv::AgyHome => {
            if let Some(pdir) = validated_profile_dir {
                let dir = pdir.display().to_string();
                let env_key = desc.account_env.profile_dir.env_var_name();
                let mut env = BTreeMap::new();
                env.insert(env_key.to_string(), dir.clone());
                env.insert(
                    crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV.to_string(),
                    "1".to_string(),
                );
                return Some(json!({
                    "accountId": account_id,
                    "command": desc.setup.login_command,
                    "argv": argv,
                    "envKeys": [env_key],
                    "env": env,
                    "cwd": dir,
                    "profileDir": dir,
                }));
            }
            let home_dir = resolve_user_home_dir(data_dir);
            let env_agy_home = std::env::var("AGY_HOME").ok();
            let resolved =
                resolve_agy_account_env(data_dir, &home_dir, env_agy_home.as_deref(), None);
            Some(json!({
                "accountId": account_id,
                "command": desc.setup.login_command,
                "argv": argv,
                "envKeys": [desc.account_env.profile_dir.env_var_name()],
                "env": resolved.env,
                "cwd": resolved.agy_home,
                "profileDir": resolved.agy_home,
            }))
        }
        ProfileDirEnv::ClaudeConfigDir | ProfileDirEnv::CodexHome => {
            let env_key = desc.account_env.profile_dir.env_var_name();
            let mut env = BTreeMap::new();
            let mut env_keys = Vec::new();
            let dir = if let Some(pdir) = validated_profile_dir {
                let s = pdir.display().to_string();
                env.insert(env_key.to_string(), s.clone());
                env_keys.push(env_key.to_string());
                s
            } else {
                resolve_user_home_dir(data_dir).display().to_string()
            };
            Some(json!({
                "accountId": account_id,
                "command": desc.setup.login_command,
                "argv": argv,
                "envKeys": env_keys,
                "env": env,
                "cwd": dir,
                "profileDir": dir,
            }))
        }
    }
}

fn is_valid_secret_key(key: &str) -> bool {
    !key.is_empty()
        && !key.contains('/')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

enum PatchApiKey {
    Omitted,
    Provided(String),
}

fn take_patch_api_key(body: &mut Value) -> Result<PatchApiKey, &'static str> {
    let Some(obj) = body.as_object_mut() else {
        return Ok(PatchApiKey::Omitted);
    };
    let Some(raw) = obj.remove("apiKey") else {
        return Ok(PatchApiKey::Omitted);
    };
    match raw {
        Value::Null => Ok(PatchApiKey::Omitted),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Err("API key cannot be empty")
            } else {
                Ok(PatchApiKey::Provided(trimmed.to_string()))
            }
        }
        _ => Err("API key must be a string"),
    }
}

fn extract_non_empty_api_key(body: &mut Value) -> Option<String> {
    body.as_object_mut()
        .and_then(|obj| obj.remove("apiKey"))
        .and_then(|v| v.as_str().map(str::trim).map(ToString::to_string))
        .filter(|s| !s.is_empty())
}

fn account_vault_secret_key(account: &Value) -> Option<&str> {
    account
        .get("vaultSecretRef")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(|s| s.strip_prefix("vault:").unwrap_or(s))
        .filter(|s| !s.is_empty())
}

fn persist_secret_entry(
    ctx: &Batch2Context<'_>,
    key: &str,
    value: &str,
) -> Result<BTreeMap<String, String>, ()> {
    let (map, _) = persist_secret_entry_with_previous(ctx, key, value)?;
    Ok(map)
}

fn persist_secret_entry_with_previous(
    ctx: &Batch2Context<'_>,
    key: &str,
    value: &str,
) -> Result<(BTreeMap<String, String>, Option<String>), ()> {
    let _guard = ctx
        .state
        .secrets_lock
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_secrets_map_strict(ctx.data_dir)?;
    let previous = map.insert(key.to_string(), value.to_string());
    write_secrets_map(ctx.data_dir, &map)?;
    Ok((map, previous))
}

fn restore_secret_entry(
    ctx: &Batch2Context<'_>,
    key: &str,
    expected_current: &str,
    previous: Option<String>,
) {
    restore_secret_entry_with_lock(
        &ctx.state.secrets_lock,
        ctx.data_dir,
        key,
        expected_current,
        previous,
    );
}

fn restore_secret_entry_with_lock(
    lock: &std::sync::Mutex<()>,
    data_dir: &Path,
    key: &str,
    expected_current: &str,
    previous: Option<String>,
) {
    let _guard = lock.lock().unwrap_or_else(|err| err.into_inner());
    let Ok(mut map) = read_secrets_map_strict(data_dir) else {
        return;
    };
    if map.get(key).map(String::as_str) != Some(expected_current) {
        return;
    }
    if previous.as_deref() == Some(expected_current) {
        return;
    }
    match previous {
        Some(prev) => {
            map.insert(key.to_string(), prev);
        }
        None => {
            map.remove(key);
        }
    }
    let _ = write_secrets_map(data_dir, &map);
}

fn remove_secret_entry(ctx: &Batch2Context<'_>, key: &str) -> Result<(), ()> {
    let _guard = ctx
        .state
        .secrets_lock
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_secrets_map_strict(ctx.data_dir)?;
    if map.remove(key).is_none() {
        return Ok(());
    }
    write_secrets_map(ctx.data_dir, &map)
}

fn read_secrets_map_strict(data_dir: &Path) -> Result<BTreeMap<String, String>, ()> {
    let file = data_dir.join("secrets.json");
    match fs::read_to_string(&file) {
        Ok(raw) => serde_json::from_str::<BTreeMap<String, String>>(&raw).map_err(|_| ()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(_) => Err(()),
    }
}

fn read_secrets_map(data_dir: &Path) -> BTreeMap<String, String> {
    read_secrets_map_strict(data_dir).unwrap_or_default()
}

fn write_secrets_map(data_dir: &Path, map: &BTreeMap<String, String>) -> Result<(), ()> {
    fs::create_dir_all(data_dir).map_err(|_| ())?;
    let file = data_dir.join("secrets.json");
    let tmp = file.with_extension(format!("{}.tmp", new_uuid()));
    let encoded = serde_json::to_vec_pretty(map).map_err(|_| ())?;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = opts.open(&tmp)?;
        f.write_all(&encoded)?;
        f.flush()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        drop(f);
        fs::rename(&tmp, &file)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(());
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
            (
                "reservation-failed",
                Err(af_desk_db::DbError::Io(std::io::Error::other(
                    "reservation failed",
                ))),
            ),
            ("fresh", Ok(Some(true))),
        ]
        .into_iter()
        .filter_map(|(id, outcome)| super::batch_quota_probe_result(id, outcome))
        .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["id"], "reservation-failed");
        assert_eq!(results[0]["ok"], false);
        assert!(
            results[0]["error"]
                .as_str()
                .unwrap()
                .contains("reservation failed")
        );
        assert_eq!(results[1], json!({ "id": "fresh", "ok": true }));
    }

    #[test]
    fn host_api_key_does_not_shadow_a_verified_codex_subscription() {
        let mut account = json!({ "id":"work", "providerKind":"codex", "authMode":"api_key", "profileIsolation":"host_default" });
        assert!(!super::is_host_quota_subscription_for(
            &account,
            crate::providers::SupportedProvider::Codex
        ));
        account["authMode"] = json!("subscription_cli");
        assert!(super::is_host_quota_subscription_for(
            &account,
            crate::providers::SupportedProvider::Codex
        ));
        account["profileIsolation"] = json!("isolated_dir");
        assert!(!super::is_host_quota_subscription_for(
            &account,
            crate::providers::SupportedProvider::Codex
        ));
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
        let is_manual = |id: &str| {
            crate::providers::SupportedProvider::from_id(id).is_ok_and(|p| {
                p.descriptor().quota_refresh == crate::providers::QuotaRefreshPolicy::ManualOnly
            })
        };
        assert!(is_manual("agy"));
        assert!(is_manual("antigravity"));
        assert!(!is_manual("codex"));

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
        assert!(super::eligible_quota_subscription(&agy_acc).is_none());
    }

    #[test]
    fn restore_secret_entry_cas_guards_concurrent_rotation() {
        let dir = std::env::temp_dir().join(format!(
            "af-desk-cas-restore-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let lock = std::sync::Mutex::new(());

        let mut initial = std::collections::BTreeMap::new();
        initial.insert("k1".to_string(), "sk-concurrent".to_string());
        super::write_secrets_map(&dir, &initial).expect("write initial");

        super::restore_secret_entry_with_lock(
            &lock,
            &dir,
            "k1",
            "sk-new-failed",
            Some("sk-old".to_string()),
        );
        let after_mismatch = super::read_secrets_map_strict(&dir).expect("read after mismatch");
        assert_eq!(
            after_mismatch.get("k1").map(String::as_str),
            Some("sk-concurrent")
        );

        let mut matching = std::collections::BTreeMap::new();
        matching.insert("k1".to_string(), "sk-new-failed".to_string());
        super::write_secrets_map(&dir, &matching).expect("write matching");

        super::restore_secret_entry_with_lock(
            &lock,
            &dir,
            "k1",
            "sk-new-failed",
            Some("sk-old".to_string()),
        );
        let after_match = super::read_secrets_map_strict(&dir).expect("read after match");
        assert_eq!(after_match.get("k1").map(String::as_str), Some("sk-old"));

        super::restore_secret_entry_with_lock(&lock, &dir, "k1", "sk-old", None);
        let after_remove = super::read_secrets_map_strict(&dir).expect("read after remove");
        assert!(!after_remove.contains_key("k1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_secrets_map_strict_fails_closed_on_malformed_or_unreadable() {
        let dir = std::env::temp_dir().join(format!(
            "af-desk-strict-secrets-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");

        assert_eq!(super::read_secrets_map_strict(&dir), Ok(Default::default()));

        std::fs::write(dir.join("secrets.json"), "{broken").expect("write malformed");
        assert!(super::read_secrets_map_strict(&dir).is_err());

        std::fs::remove_file(dir.join("secrets.json")).expect("rm malformed");
        std::fs::create_dir_all(dir.join("secrets.json")).expect("mkdir blocking");
        assert!(super::read_secrets_map_strict(&dir).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_isolated_profile_dir_rejects_traversal_empty_self_and_outside() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-g17-ps-unit-{nanos}"));
        let data_dir = root.join("data");
        let outside = root.join("outside");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let abs_traversal = format!("{}/../../outside", data_dir.display());
        let data_self = data_dir.display().to_string();
        let outside_str = outside.display().to_string();
        let invalid_dirs = [
            "",
            "   ",
            ".",
            "./profiles/a",
            "../outside",
            "profiles/../outside",
            "profiles\\..\\outside",
            &abs_traversal,
            &data_self,
            &outside_str,
        ];
        for raw in invalid_dirs {
            let acc = json!({
                "id": "acc-1",
                "profileIsolation": "isolated_dir",
                "profileDir": raw,
            });
            assert!(
                matches!(
                    super::ensure_isolated_profile_dir(&data_dir, &acc),
                    Err(super::ProfileDirError::Invalid(_))
                ),
                "expected Invalid for profileDir={raw:?}"
            );
            let body = json!({
                "providerKind": "claude",
                "profileIsolation": "isolated_dir",
                "profileDir": raw,
            });
            assert!(
                matches!(
                    super::validate_create_provider_account_profile_input(&data_dir, &body),
                    Err(super::ProfileDirError::Invalid(_))
                ),
                "expected pre-validate Invalid for profileDir={raw:?}"
            );
        }

        let missing_dir_acc = json!({
            "id": "acc-1",
            "profileIsolation": "isolated_dir",
        });
        assert!(matches!(
            super::ensure_isolated_profile_dir(&data_dir, &missing_dir_acc),
            Err(super::ProfileDirError::Invalid(_))
        ));

        let bad_id_body = json!({
            "id": "../escape",
            "providerKind": "claude",
            "profileIsolation": "isolated_dir",
        });
        assert!(matches!(
            super::validate_create_provider_account_profile_input(&data_dir, &bad_id_body),
            Err(super::ProfileDirError::Invalid(_))
        ));

        let host_acc = json!({
            "id": "acc-host",
            "profileIsolation": "host_default",
        });
        assert_eq!(
            super::ensure_isolated_profile_dir(&data_dir, &host_acc),
            Ok(None)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn ensure_isolated_profile_dir_rejects_symlinks_and_enforces_0700() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-g17-ps-sym-{nanos}"));
        let data_dir = root.join("data");
        let outside = root.join("outside");
        std::fs::create_dir_all(data_dir.join("profiles")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let sym_leaf = data_dir.join("profiles").join("sym-leaf");
        symlink(&outside, &sym_leaf).unwrap();
        let sym_acc = json!({
            "id": "sym-leaf",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/sym-leaf",
        });
        assert!(matches!(
            super::ensure_isolated_profile_dir(&data_dir, &sym_acc),
            Err(super::ProfileDirError::Invalid(_))
        ));
        let nested_under_sym = json!({
            "id": "sym-nested",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/sym-leaf/sub",
        });
        assert!(matches!(
            super::ensure_isolated_profile_dir(&data_dir, &nested_under_sym),
            Err(super::ProfileDirError::Invalid(_))
        ));

        let file_comp = data_dir.join("profiles").join("not-a-dir");
        std::fs::write(&file_comp, b"x").unwrap();
        let file_acc = json!({
            "id": "not-a-dir",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/not-a-dir",
        });
        assert!(matches!(
            super::ensure_isolated_profile_dir(&data_dir, &file_acc),
            Err(super::ProfileDirError::Invalid(_))
        ));

        let valid_acc = json!({
            "id": "valid-acc",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/valid-acc",
        });
        let created = super::ensure_isolated_profile_dir(&data_dir, &valid_acc)
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::metadata(&created).unwrap().permissions().mode() & 0o777,
            0o700
        );

        let payload =
            super::build_login_command_payload("valid-acc", "claude", &data_dir, Some(&created))
                .unwrap();
        assert_eq!(payload["profileDir"], created.display().to_string());
        assert_eq!(payload["cwd"], created.display().to_string());
        assert_eq!(
            payload["env"]["CLAUDE_CONFIG_DIR"],
            created.display().to_string()
        );

        let agy_payload =
            super::build_login_command_payload("valid-acc", "agy", &data_dir, Some(&created))
                .unwrap();
        assert_eq!(agy_payload["profileDir"], created.display().to_string());
        assert_eq!(
            agy_payload["env"]["AGY_HOME"],
            created.display().to_string()
        );
        assert_eq!(agy_payload["env"]["AGY_CLI_FORCE_FILE_TOKEN_STORAGE"], "1");

        let _ = std::fs::remove_dir_all(&root);
    }
}
