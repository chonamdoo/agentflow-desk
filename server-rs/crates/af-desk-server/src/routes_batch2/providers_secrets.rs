use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{
    DbError, KNOWN_PROVIDER_IDS, RateLimitWindowRecord, is_known_provider_id, is_provider_disabled,
    is_setup_completed, read_disabled_providers, read_settings_json,
};
use af_redact::redact_sensitive_text;
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::header::{AUTHORIZATION, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use url::Url;

use crate::account_selection::{
    AccountLookup, PROBE_CACHE_LOCK, lookup_requested_account_for_provider,
    normalize_account_provider_kind, write_private_json_file,
};
pub use crate::account_selection::{
    account_matches_enabled_provider, persist_probe_entry, select_active_account_for_provider,
};
use crate::agy_account::{resolve_user_home_dir, valid_isolated_agy_profile};
use crate::provider_secrets_store::{
    AccountProbeSnapshot, PROBE_CACHE_FILE_NAME, account_vault_secret_key, read_probes_map,
    read_secrets_map_strict,
};
pub use crate::provider_secrets_store::{has_configured_secret, read_secrets_map};
pub use crate::providers::drivers::isolated_bin_dir_from_env;
use crate::providers::{QuotaRefreshPolicy, SupportedProvider};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};
pub use crate::setup_status::{SetupProbeEnv, find_executable};

fn is_mobile_standard_actor(actor: &str) -> bool {
    actor == crate::http_primitives::SCOPE_MOBILE_STANDARD || actor.starts_with("mobile:standard:")
}

fn is_mobile_standard_account_management_enabled(ctx: &Batch2Context<'_>) -> bool {
    is_mobile_standard_actor(ctx.actor)
        && af_desk_db::read_mobile_allow_account_management_from_dir(ctx.data_dir)
}

fn can_manage_provider_accounts(ctx: &Batch2Context<'_>) -> bool {
    crate::oncall_repro::is_owner_approval_actor(ctx.actor)
        || is_mobile_standard_account_management_enabled(ctx)
}

fn is_any_mobile_actor(actor: &str) -> bool {
    actor == crate::http_primitives::SCOPE_MOBILE_STANDARD
        || actor.starts_with("mobile:standard:")
        || actor == crate::http_primitives::SCOPE_MOBILE_READONLY
        || actor.starts_with("mobile:readonly:")
}

fn resolve_mobile_device_session_id(ctx: &Batch2Context<'_>) -> Option<String> {
    if !is_any_mobile_actor(ctx.actor) {
        return None;
    }
    if let Some(rest) = ctx.actor.strip_prefix("mobile:standard:")
        && !rest.trim().is_empty()
    {
        return Some(rest.trim().to_string());
    }
    if let Some(rest) = ctx.actor.strip_prefix("mobile:readonly:")
        && !rest.trim().is_empty()
    {
        return Some(rest.trim().to_string());
    }
    crate::auth::verified_mobile_device_for_ingress(
        ctx.ingress_mode,
        ctx.actor,
        ctx.bearer_token,
        |token| ctx.state.verify_cds_token(token),
    )
    .ok()
    .flatten()
    .map(|device| device.session_id)
}

fn resolve_login_owner_session(
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    if is_mobile_standard_actor(ctx.actor) {
        let Some(session_id) = resolve_mobile_device_session_id(ctx) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid mobile session token.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        return Ok(format!("mobile:standard:{session_id}"));
    }
    Ok(ctx.actor.to_string())
}

fn body_requests_secret_or_api_key(body: &Value) -> bool {
    if body
        .get("authMode")
        .and_then(Value::as_str)
        .is_some_and(|mode| !mode.trim().eq_ignore_ascii_case("subscription_cli"))
    {
        return true;
    }
    body.get("apiKey").is_some_and(|v| !v.is_null())
        || body.get("api_key").is_some_and(|v| !v.is_null())
        || body.get("vaultSecretRef").is_some_and(|v| !v.is_null())
        || body.get("vault_secret_ref").is_some_and(|v| !v.is_null())
}

fn account_uses_api_key_or_vault(acc: &Value) -> bool {
    if acc
        .get("authMode")
        .and_then(Value::as_str)
        .is_some_and(|mode| !mode.trim().eq_ignore_ascii_case("subscription_cli"))
    {
        return true;
    }
    acc.get("vaultSecretRef")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

fn mobile_secret_account_forbidden(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Only the Nara owner can manage API key or secret-backed accounts.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn extract_automation_project_id(auto: &af_desk_db::AutomationRecord) -> Option<String> {
    let target = auto
        .target
        .get("projectId")
        .or_else(|| auto.target.get("project_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let action = auto
        .action
        .get("projectId")
        .or_else(|| auto.action.get("project_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    target.or(action).map(ToString::to_string)
}

fn filter_impact_for_project_scope(
    db: &af_desk_db::DeskDb,
    scope: &crate::approved_recall::RecallProjectScope,
    aliases: &crate::features::read_api::registry::Registry,
    impact: &mut af_desk_db::AccountImpactSummary,
) {
    impact
        .affected_projects
        .retain(|p| scope.allows(Some(&p.project_id), aliases));
    let mut allowed_routine_ids = std::collections::HashSet::new();
    impact.affected_scheduled_jobs.retain(|job| {
        if let Some(ref bot_id) = job.bot_id {
            let pid = db.get_bot(bot_id).ok().and_then(|bot| {
                bot.get("projectId")
                    .or_else(|| bot.get("project_id"))
                    .or_else(|| bot.pointer("/config/projectId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            });
            let allowed = pid.is_some_and(|p| scope.allows(Some(&p), aliases));
            if allowed {
                allowed_routine_ids.insert(job.id.clone());
            }
            return allowed;
        }
        let pid = db
            .get_automation(&job.id)
            .ok()
            .and_then(|auto| extract_automation_project_id(&auto));
        pid.is_some_and(|p| scope.allows(Some(&p), aliases))
    });
    impact
        .affected_automations
        .retain(|item| match item.kind.as_str() {
            "automation" => db
                .get_automation(&item.id)
                .ok()
                .and_then(|auto| extract_automation_project_id(&auto))
                .is_some_and(|p| scope.allows(Some(&p), aliases)),
            "routine" => allowed_routine_ids.contains(&item.id),
            _ => false,
        });
}

fn provider_account_management_forbidden(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::FORBIDDEN,
        "forbidden",
        "Mobile provider account management is not enabled.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn direct_api_account_rejection(
    kind: Option<&Value>,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let raw = kind?.as_str()?;
    crate::capability::Capability::for_direct_api_runtime(raw)?;
    if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return Some(json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the Nara owner can manage direct API provider accounts.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    None
}

async fn direct_api_account_capability_rejection(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    crate::capability::Capability::for_direct_api_runtime(raw)?;
    if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return Some(json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the Nara owner can manage direct API provider accounts.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let direct_api = std::sync::Arc::clone(&ctx.state.direct_api);
    let data_dir = ctx.data_dir.to_path_buf();
    let raw_owned = raw.to_string();
    let unavail = run_db(ctx.db, move |db| {
        Ok(direct_api.runtime_unavailable(
            &raw_owned,
            Some(db),
            Some(&data_dir),
            Some(direct_api.keystore()),
        ))
    })
    .await
    .ok()
    .flatten()?;
    Some(crate::capability::unavailable_response(
        unavail.0,
        unavail.1,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

async fn direct_api_account_probe_rejection(
    account: &Value,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let kind = account["providerKind"].as_str()?.to_string();
    let direct_api = std::sync::Arc::clone(&ctx.state.direct_api);
    let data_dir = ctx.data_dir.to_path_buf();
    let unavail = run_db(ctx.db, move |db| {
        Ok(direct_api.runtime_unavailable(
            &kind,
            Some(db),
            Some(&data_dir),
            Some(direct_api.keystore()),
        ))
    })
    .await
    .ok()
    .flatten()?;
    Some(crate::capability::unavailable_response(
        unavail.0,
        unavail.1,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn is_direct_api_account(account: &Value) -> bool {
    account["providerKind"]
        .as_str()
        .is_some_and(|kind| crate::capability::Capability::for_direct_api_runtime(kind).is_some())
}

pub mod direct_api;
pub mod runtime_settings;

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
                        let status_ctx = load_account_status_context(ctx).await;
                        let mut payload = build_provider_accounts_list_response(list, &status_ctx);
                        if let Some(obj) = payload.as_object_mut() {
                            obj.insert(
                                "mobileAllowAccountManagement".to_string(),
                                Value::Bool(
                                    af_desk_db::read_mobile_allow_account_management_from_dir(
                                        ctx.data_dir,
                                    ),
                                ),
                            );
                            obj.insert(
                                "loginSessionSupported".to_string(),
                                Value::Bool(can_manage_provider_accounts(ctx)),
                            );
                        }
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::POST => {
                if !can_manage_provider_accounts(ctx) {
                    return Some(provider_account_management_forbidden(ctx));
                }
                let mut body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                if is_any_mobile_actor(ctx.actor) && body_requests_secret_or_api_key(&body) {
                    return Some(mobile_secret_account_forbidden(ctx));
                }
                if let Some(rejection) = direct_api_account_rejection(body.get("providerKind"), ctx)
                {
                    return Some(rejection);
                }
                if let Some(raw_kind) = body
                    .get("providerKind")
                    .and_then(Value::as_str)
                    .filter(|raw| {
                        crate::capability::Capability::for_direct_api_runtime(raw).is_some()
                    })
                    .map(ToString::to_string)
                {
                    return Some(direct_api::create(ctx, body, &raw_kind).await);
                }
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
                if body.get("profileDir").is_some_and(|v| !v.is_null())
                    && !crate::oncall_repro::is_owner_approval_actor(ctx.actor)
                {
                    return Some(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "owner_required",
                        "Only the Nara owner can specify account profile directories.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if let Err(resp) = runtime_settings::validate_optional_host_body(&body, ctx) {
                    return Some(resp);
                }
                if let Some(rejection) = reserved_account_id_rejection(&body, ctx) {
                    return Some(rejection);
                }
                if let Err(err) =
                    validate_create_provider_account_profile_input(ctx.data_dir, &body)
                {
                    return Some(profile_dir_error_response(err, ctx));
                }
                let _mutation_guard = if body.get("profileIsolation").and_then(Value::as_str)
                    == Some("isolated_dir")
                {
                    Some(runtime_settings::mutation_lock().lock().await)
                } else {
                    None
                };
                if body.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir") {
                    let candidate_raw = body
                        .get("profileDir")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                        .unwrap_or_else(|| {
                            let id = body
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("pending-account");
                            crate::providers::runtime_settings::default_profile_dir_for_account(id)
                        });
                    let provider_kind = body
                        .get("providerKind")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await
                    {
                        Ok(list) => list,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    };
                    let existing =
                        crate::providers::runtime_settings::snapshot_accounts_from_values(
                            &accounts_raw,
                        );
                    let rt_file =
                        match crate::providers::runtime_settings::load_runtime_settings_file_strict(
                            ctx.data_dir,
                        ) {
                            Ok(file) => file,
                            Err(err) => {
                                return Some(json_error_opts(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "read_failed",
                                    &err,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            }
                        };
                    let mut extra_cfg = BTreeMap::new();
                    for (pid, cfg) in &rt_file.global {
                        if let Some(ref dir) = cfg.config_dir {
                            extra_cfg.insert(pid.clone(), dir.clone());
                        }
                    }
                    for (project_id, proj_map) in &rt_file.projects {
                        for (pid, cfg) in proj_map {
                            if let Some(ref dir) = cfg.config_dir {
                                extra_cfg.insert(format!("{project_id}:{pid}"), dir.clone());
                            }
                        }
                    }
                    let issues = crate::providers::runtime_settings::validate_profile_dir_conflicts(
                        ctx.data_dir,
                        &resolve_user_home_dir(ctx.data_dir),
                        body.get("id").and_then(Value::as_str),
                        &provider_kind,
                        &candidate_raw,
                        &existing,
                        &extra_cfg,
                    );
                    if let Some(first) = issues.first() {
                        return Some(profile_dir_conflict_response(first, ctx));
                    }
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
                        if crate::oncall_repro::is_owner_approval_actor(ctx.actor)
                            && let (Some(acc_id), Some(prov_kind)) = (
                                acc.get("id")
                                    .and_then(Value::as_str)
                                    .map(ToString::to_string),
                                acc.get("providerKind")
                                    .and_then(Value::as_str)
                                    .map(ToString::to_string),
                            )
                        {
                            let acc_default_model = acc
                                .get("defaultModel")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let allowlist_data_dir = ctx.data_dir.to_path_buf();
                            match run_db(ctx.db, move |db| {
                                db.append_account_to_provider_allowlist(
                                    &allowlist_data_dir,
                                    &prov_kind,
                                    &acc_id,
                                    acc_default_model.as_deref(),
                                )
                            })
                            .await
                            {
                                Ok(truncated) => {
                                    crate::policy_shadow::log_provider_allowlist_truncation(
                                        "provider_account_create",
                                        &truncated,
                                    );
                                }
                                Err(err) => eprintln!(
                                    "policy_shadow: provider allowlist account append failed at site=provider_account_create: {err}"
                                ),
                            }
                        }
                        let status_ctx =
                            AccountStatusContext::with_secrets_and_probes(ctx.data_dir, secrets);
                        let wrapped = wrap_provider_account_with_status(acc, &status_ctx);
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
        if !can_manage_provider_accounts(ctx) {
            return Some(provider_account_management_forbidden(ctx));
        }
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
        let is_owner = crate::oncall_repro::is_owner_approval_actor(ctx.actor);
        if is_any_mobile_actor(ctx.actor) {
            let check_ids = ids.clone();
            let touches_secret_account = run_db(ctx.db, move |db| {
                for aid in &check_ids {
                    if let Ok(acc) = db.get_provider_account(aid)
                        && account_uses_api_key_or_vault(&acc)
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
            .await
            .unwrap_or(true);
            if touches_secret_account {
                return Some(mobile_secret_account_forbidden(ctx));
            }
        }
        let res = run_db(ctx.db, move |db| {
            db.reorder_provider_accounts_for_actor(&ids, is_owner)
        })
        .await;
        return Some(match res {
            Ok(list) => {
                let status_ctx = load_account_status_context(ctx).await;
                let payload = build_provider_accounts_list_response(list, &status_ctx);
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
            .unwrap_or_else(|| af_protocol::providers::DEFAULT_ACTIVE_ENV_PROVIDER_ID.to_string());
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
        let matched = match lookup_requested_account_for_provider(
            &accounts,
            &provider,
            requested_account_id.as_deref(),
        ) {
            AccountLookup::Registered(acc) => Some(acc),
            AccountLookup::RegisteredUnavailable(unavail_id) => {
                return Some(json_error_opts(
                    StatusCode::CONFLICT,
                    "account_unavailable",
                    &format!("선택한 계정({unavail_id})을 사용할 수 없습니다."),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            AccountLookup::HostOrDefault => select_active_account_for_provider(
                &accounts,
                &provider,
                requested_account_id.as_deref(),
            ),
        };
        let resolved_id = matched
            .as_ref()
            .and_then(|a| a.get("id").and_then(Value::as_str))
            .map(ToString::to_string);
        let home_dir = resolve_user_home_dir(ctx.data_dir);
        if let Some(resolved) = resolved_provider
            .and_then(|p| p.resolve_manual_home_env(ctx.data_dir, &home_dir, matched.as_ref()))
        {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "provider": provider,
                    "accountId": resolved_id,
                    "agyHome": resolved.home_dir,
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
        if !can_manage_provider_accounts(ctx) {
            return Some(provider_account_management_forbidden(ctx));
        }
        let res = run_db(ctx.db, |db| db.list_provider_accounts()).await;
        return Some(match res {
            Ok(list) => {
                let list = if is_any_mobile_actor(ctx.actor) {
                    list.into_iter()
                        .filter(|acc| !account_uses_api_key_or_vault(acc))
                        .collect()
                } else {
                    list
                };
                let secrets = read_secrets_map(ctx.data_dir);
                let probe_env = ctx.state.setup_status_cache.probe_env(ctx.data_dir);
                let disabled = read_disabled_providers(ctx.data_dir);
                let candidates = build_probe_all_candidates(&list, &disabled, |provider| {
                    ctx.state
                        .setup_status_cache
                        .cached_host_provider_ready(provider)
                        != Some(false)
                        && ctx
                            .model_discovery
                            .is_some_and(|cache| cache.has_verified_host_quota_provider(provider))
                });
                let list_ref = &list;
                let mut pending = stream::FuturesUnordered::new();
                let mut results = Vec::new();
                for (provider, id, account) in candidates {
                    let env_ref = &probe_env;
                    pending.push(async move {
                        let _auth_flow_guard = ctx.state.provider_update.begin_auth_flow(provider);
                        let probe_epoch = ctx
                            .state
                            .provider_update
                            .begin_verification_probe_epoch(provider);
                        if let Some(acc) = account {
                            let acc_gen = acc
                                .get("authGeneration")
                                .and_then(Value::as_i64)
                                .unwrap_or(1);
                            ctx.state.auth_checks.sync_generation(&id, acc_gen);
                            pin_persisted_identity_if_present(ctx, &id);
                            if ctx.state.auth_checks.can_auto_recheck_now(&id) {
                                let profile_dir_str = acc
                                    .get("profileDir")
                                    .and_then(Value::as_str)
                                    .unwrap_or("host_default")
                                    .to_string();
                                let key = crate::account_auth_runtime::AuthCheckKey {
                                    host_id: ctx.data_dir.display().to_string(),
                                    owner_id: ctx.actor.to_string(),
                                    provider: provider.id().to_string(),
                                    account_id: id.clone(),
                                    profile_dir: profile_dir_str,
                                    auth_generation: acc_gen,
                                };
                                let snap_cell: std::sync::Arc<
                                    std::sync::Mutex<Option<(AccountProbeSnapshot, bool)>>,
                                > = std::sync::Arc::new(std::sync::Mutex::new(None));
                                let snap_cell_run = std::sync::Arc::clone(&snap_cell);
                                let acc_is_isolated =
                                    acc.get("profileIsolation").and_then(Value::as_str)
                                        == Some("isolated_dir");
                                let commit_out = ctx
                                    .state
                                    .auth_checks
                                    .coalesce_check_with_guard(
                                        key,
                                        provider.min_usage_fetch_interval_secs(),
                                        || async {
                                            let (mut snap, should_persist) =
                                                if let Some(probe_res) =
                                                    try_probe_provider_subscription_account(
                                                        provider,
                                                        acc,
                                                        ctx.data_dir,
                                                        env_ref,
                                                        None,
                                                        false,
                                                    )
                                                    .await
                                                {
                                                    (probe_res.snapshot, probe_res.should_persist)
                                                } else {
                                                    let snap = probe_subscription_cli_account(
                                                        provider,
                                                        acc,
                                                        ctx.data_dir,
                                                        env_ref,
                                                    )
                                                    .await;
                                                    (snap, true)
                                                };
                                            snap.auth_generation = Some(acc_gen);
                                            let res =
                                                snapshot_to_auth_check_result(&id, acc_gen, &snap);
                                            if let Ok(mut g) = snap_cell_run.lock() {
                                                *g = Some((snap, should_persist));
                                            }
                                            res
                                        },
                                        |res| {
                                            if !acc_is_isolated {
                                                return None;
                                            }
                                            find_duplicate_isolated_identity_in_probes(
                                                ctx.data_dir,
                                                list_ref,
                                                &id,
                                                provider.id(),
                                                res.identity_subject.as_deref(),
                                                res.identity_org.as_deref(),
                                            )
                                        },
                                    )
                                    .await;
                                let captured = snap_cell.lock().ok().and_then(|mut g| g.take());
                                let should_persist = captured.as_ref().is_none_or(|(_, p)| *p);
                                if should_persist
                                    && ctx
                                        .state
                                        .provider_update
                                        .is_verification_epoch_current(provider, probe_epoch)
                                {
                                    let persist_out = persist_checked_probe_outcome_parts(
                                        ctx.db,
                                        ctx.state,
                                        ctx.data_dir,
                                        &id,
                                        acc_gen,
                                        commit_out,
                                        captured.map(|(s, _)| s),
                                    )
                                    .await;
                                    if persist_out == ProbePersistOutcome::DuplicateIdentity {
                                        provider.clear_account_state(ctx.data_dir, &id);
                                    }
                                }
                            }
                        }
                        let outcome = probe_account_quota(provider, &id, account, ctx, false).await;
                        if let Some(acc) = account
                            && matches!(outcome, Ok(Some(true)))
                        {
                            let _ = crate::account_selection::update_probe_quota_status_if_ready(
                                ctx.data_dir,
                                &id,
                                acc["authGeneration"].as_i64().unwrap_or(1),
                                "ok",
                            );
                        }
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

                let mut other_pending = stream::FuturesUnordered::new();
                for acc in &list {
                    let Some(acc_id) = acc.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    if is_direct_api_account(acc) {
                        continue;
                    }
                    if acc.get("enabled").and_then(Value::as_bool) != Some(true)
                        || !acc["archivedAt"].is_null()
                    {
                        continue;
                    }
                    let resolved = acc
                        .get("providerKind")
                        .and_then(Value::as_str)
                        .and_then(|raw| SupportedProvider::from_id(raw).ok());
                    if let Some(provider) = resolved {
                        match provider.descriptor().quota_refresh {
                            QuotaRefreshPolicy::ManualOnly if !provider.manual_account_quota() => {
                                continue;
                            }
                            QuotaRefreshPolicy::AutomaticProbe
                                if eligible_quota_subscription_for(acc, provider) =>
                            {
                                continue;
                            }
                            _ => {}
                        }
                    }
                    let acc_id_owned = acc_id.to_owned();
                    let acc_gen = acc
                        .get("authGeneration")
                        .and_then(Value::as_i64)
                        .unwrap_or(1);
                    let prov_str = acc
                        .get("providerKind")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let prof_str = acc
                        .get("profileDir")
                        .and_then(Value::as_str)
                        .unwrap_or("host_default")
                        .to_string();
                    let floor = resolved
                        .map(|p| p.min_usage_fetch_interval_secs())
                        .unwrap_or(crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS);
                    let secrets_ref = &secrets;
                    let env_ref = &probe_env;
                    other_pending.push(async move {
                        let _auth_flow_guard =
                            resolved.map(|p| ctx.state.provider_update.begin_auth_flow(p));
                        let probe_epoch = resolved.map(|p| {
                            (
                                p,
                                ctx.state.provider_update.begin_verification_probe_epoch(p),
                            )
                        });
                        ctx.state
                            .auth_checks
                            .sync_generation(&acc_id_owned, acc_gen);
                        pin_persisted_identity_if_present(ctx, &acc_id_owned);
                        if !ctx.state.auth_checks.can_auto_recheck_now(&acc_id_owned) {
                            return;
                        }
                        let prov_for_dup = prov_str.clone();
                        let key = crate::account_auth_runtime::AuthCheckKey {
                            host_id: ctx.data_dir.display().to_string(),
                            owner_id: ctx.actor.to_string(),
                            provider: prov_str,
                            account_id: acc_id_owned.clone(),
                            profile_dir: prof_str,
                            auth_generation: acc_gen,
                        };
                        let snap_cell: std::sync::Arc<
                            std::sync::Mutex<Option<AccountProbeSnapshot>>,
                        > = std::sync::Arc::new(std::sync::Mutex::new(None));
                        let snap_cell_run = std::sync::Arc::clone(&snap_cell);
                        let acc_is_isolated = acc.get("profileIsolation").and_then(Value::as_str)
                            == Some("isolated_dir");
                        let commit_out = ctx
                            .state
                            .auth_checks
                            .coalesce_check_with_guard(
                                key,
                                floor,
                                || async {
                                    let (mut snapshot, _) = probe_non_quota_account(
                                        acc,
                                        ctx.data_dir,
                                        secrets_ref,
                                        env_ref,
                                    )
                                    .await;
                                    snapshot.auth_generation = Some(acc_gen);
                                    let res = snapshot_to_auth_check_result(
                                        &acc_id_owned,
                                        acc_gen,
                                        &snapshot,
                                    );
                                    if let Ok(mut g) = snap_cell_run.lock() {
                                        *g = Some(snapshot);
                                    }
                                    res
                                },
                                |res| {
                                    if !acc_is_isolated {
                                        return None;
                                    }
                                    find_duplicate_isolated_identity_in_probes(
                                        ctx.data_dir,
                                        list_ref,
                                        &acc_id_owned,
                                        &prov_for_dup,
                                        res.identity_subject.as_deref(),
                                        res.identity_org.as_deref(),
                                    )
                                },
                            )
                            .await;
                        let epoch_current = probe_epoch.is_none_or(|(p, ep)| {
                            ctx.state
                                .provider_update
                                .is_verification_epoch_current(p, ep)
                        });
                        if epoch_current {
                            let persist_out = persist_checked_probe_outcome_parts(
                                ctx.db,
                                ctx.state,
                                ctx.data_dir,
                                &acc_id_owned,
                                acc_gen,
                                commit_out,
                                snap_cell.lock().ok().and_then(|mut g| g.take()),
                            )
                            .await;
                            if persist_out == ProbePersistOutcome::DuplicateIdentity
                                && let Some(provider) = resolved
                            {
                                provider.clear_account_state(ctx.data_dir, &acc_id_owned);
                            }
                        }
                    });
                    if other_pending.len() == 4 {
                        let _ = other_pending.next().await;
                    }
                }
                while other_pending.next().await.is_some() {}
                drop(other_pending);

                let status_ctx = load_account_status_context_with_secrets(ctx, secrets).await;
                let mut payload = build_provider_accounts_list_response(list, &status_ctx);
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("results".to_string(), Value::Array(results));
                }
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(attempt_id) = path
        .strip_prefix("/provider-accounts/login-sessions/")
        .and_then(|tail| tail.strip_suffix("/callback"))
        && !attempt_id.is_empty()
        && !attempt_id.contains('/')
        && *method == Method::POST
    {
        if !can_manage_provider_accounts(ctx) {
            return Some(provider_account_management_forbidden(ctx));
        }
        let owner_session = match resolve_login_owner_session(ctx) {
            Ok(s) => s,
            Err(resp) => return Some(*resp),
        };
        let device_id = resolve_mobile_device_session_id(ctx);
        return Some(
            crate::mobile_oauth_callback_relay::handle_callback_relay(
                ctx,
                attempt_id,
                &owner_session,
                device_id.as_deref(),
            )
            .await,
        );
    }

    if let Some(rest) = path.strip_prefix("/provider-accounts/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or_default().to_string();
        if !id.is_empty() {
            match (method, parts.next()) {
                (&Method::PATCH, None) => {
                    if !can_manage_provider_accounts(ctx) {
                        return Some(provider_account_management_forbidden(ctx));
                    }
                    let mut body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let serial = direct_api::acquire(ctx).await;
                    let existing = {
                        let lookup_id = id.clone();
                        match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await {
                            Ok(acc) => acc,
                            Err(err) => return Some(db_error_response(err, &b1)),
                        }
                    };
                    if is_any_mobile_actor(ctx.actor)
                        && (body_requests_secret_or_api_key(&body)
                            || account_uses_api_key_or_vault(&existing))
                    {
                        return Some(mobile_secret_account_forbidden(ctx));
                    }
                    if let Some(rejection) =
                        direct_api_account_rejection(body.get("providerKind"), ctx).or_else(|| {
                            direct_api_account_rejection(Some(&existing["providerKind"]), ctx)
                        })
                    {
                        return Some(rejection);
                    }
                    if body
                        .get("providerKind")
                        .and_then(Value::as_str)
                        .is_some_and(|raw| {
                            crate::capability::Capability::for_direct_api_runtime(raw).is_some()
                        })
                        && !is_direct_api_account(&existing)
                    {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "providerKind cannot be changed",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    if is_direct_api_account(&existing) {
                        return Some(direct_api::patch(ctx, serial, id, existing, body).await);
                    }
                    let _mutation_guard = if body.get("profileDir").is_some() {
                        Some(runtime_settings::mutation_lock().lock().await)
                    } else {
                        None
                    };
                    let mut profile_dir_updated = false;
                    let prev_profile_dir = existing
                        .get("profileDir")
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    if let Some(raw_val) = body.get("profileDir") {
                        if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
                            return Some(json_error_opts(
                                StatusCode::FORBIDDEN,
                                "owner_required",
                                "Only the Nara owner can modify account profile directories.",
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        if let Err(resp) = runtime_settings::validate_optional_host_body(&body, ctx)
                        {
                            return Some(resp);
                        }
                        if runtime_settings::account_has_running_turn(ctx.state, &id) {
                            return Some(json_error_opts(
                                StatusCode::CONFLICT,
                                "turn_running",
                                "Cannot change account profile directory while a turn is running.",
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        let candidate_for_conflict = match raw_val {
                            Value::Null => {
                                crate::providers::runtime_settings::default_profile_dir_for_account(
                                    &id,
                                )
                            }
                            Value::String(s) => {
                                let trimmed = s.trim();
                                if trimmed.is_empty() {
                                    crate::providers::runtime_settings::default_profile_dir_for_account(&id)
                                } else {
                                    trimmed.to_string()
                                }
                            }
                            _ => {
                                return Some(profile_dir_error_response(
                                    ProfileDirError::Invalid(
                                        "profileDir must be a string or null".to_string(),
                                    ),
                                    ctx,
                                ));
                            }
                        };
                        let (_, rel_components) = match resolve_isolated_profile_components(
                            ctx.data_dir,
                            &candidate_for_conflict,
                        ) {
                            Ok(pair) => pair,
                            Err(err) => return Some(profile_dir_error_response(err, ctx)),
                        };
                        if detect_current_host_kind() == "cloud_vm"
                            && (rel_components.len() < 2 || rel_components[0] != "profiles")
                        {
                            return Some(profile_dir_error_response(
                                ProfileDirError::Invalid(
                                    "On cloud_vm hosts, profileDir must be strictly beneath data_dir/profiles/".to_string(),
                                ),
                                ctx,
                            ));
                        }
                        let provider_kind = existing
                            .get("providerKind")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if SupportedProvider::from_id(provider_kind)
                            .is_ok_and(SupportedProvider::requires_exact_profile_dir)
                            && (rel_components.len() != 2
                                || rel_components[0] != "profiles"
                                || id != rel_components[1].to_string_lossy().as_ref())
                        {
                            return Some(profile_dir_error_response(
                                ProfileDirError::Invalid(
                                    "Expected profiles/<account-id>".to_string(),
                                ),
                                ctx,
                            ));
                        }
                        if let Err(err) =
                            verify_existing_profile_components(ctx.data_dir, &rel_components)
                        {
                            return Some(profile_dir_error_response(err, ctx));
                        }
                        let accounts_raw =
                            match run_db(ctx.db, |db| db.list_provider_accounts()).await {
                                Ok(list) => list,
                                Err(err) => return Some(db_error_response(err, &b1)),
                            };
                        let existing_accounts =
                            crate::providers::runtime_settings::snapshot_accounts_from_values(
                                &accounts_raw,
                            );
                        let rt_file =
                            match crate::providers::runtime_settings::load_runtime_settings_file_strict(
                                ctx.data_dir,
                            ) {
                                Ok(file) => file,
                                Err(err) => {
                                    return Some(json_error_opts(
                                        StatusCode::INTERNAL_SERVER_ERROR,
                                        "read_failed",
                                        &err,
                                        ctx.csp_host,
                                        ctx.skip_csp,
                                    ));
                                }
                            };
                        let mut extra_cfg = BTreeMap::new();
                        for (pid, cfg) in &rt_file.global {
                            if let Some(ref dir) = cfg.config_dir {
                                extra_cfg.insert(pid.clone(), dir.clone());
                            }
                        }
                        for (project_id, proj_map) in &rt_file.projects {
                            for (pid, cfg) in proj_map {
                                if let Some(ref dir) = cfg.config_dir {
                                    extra_cfg.insert(format!("{project_id}:{pid}"), dir.clone());
                                }
                            }
                        }
                        let issues =
                            crate::providers::runtime_settings::validate_profile_dir_conflicts(
                                ctx.data_dir,
                                &resolve_user_home_dir(ctx.data_dir),
                                Some(&id),
                                provider_kind,
                                &candidate_for_conflict,
                                &existing_accounts,
                                &extra_cfg,
                            );
                        if let Some(first) = issues.first() {
                            return Some(profile_dir_conflict_response(first, ctx));
                        }
                        profile_dir_updated =
                            prev_profile_dir.as_deref() != Some(candidate_for_conflict.as_str());
                    }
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
                    let patch_id = id.clone();
                    let owner_data_dir = crate::oncall_repro::is_owner_approval_actor(ctx.actor)
                        .then(|| ctx.data_dir.to_path_buf());
                    let invalidate_probe = api_key.is_some()
                        || body.get("enabled").is_some()
                        || body.get("endpointUrl").is_some()
                        || profile_dir_updated;
                    if let Some(ref key_value) = api_key
                        && existing.get("authMode").and_then(Value::as_str) == Some("api_key")
                    {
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
                            match persist_secret_entry_with_previous(ctx, &secret_key, key_value) {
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
                        let res = run_db(ctx.db, move |db| {
                            db.update_provider_account_for_actor(
                                &id,
                                &body,
                                owner_data_dir.as_deref(),
                            )
                        })
                        .await;
                        return Some(match res {
                            Ok(acc) => {
                                if invalidate_probe {
                                    remove_probe_entry(ctx.data_dir, &patch_id);
                                }
                                let status_ctx =
                                    load_account_status_context_with_secrets(ctx, updated_secrets)
                                        .await;
                                let wrapped = wrap_provider_account_with_status(acc, &status_ctx);
                                json_response_opts(
                                    StatusCode::OK,
                                    &wrapped,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            }
                            Err(err) => {
                                restore_secret_entry(ctx, &secret_key, key_value, previous_secret);
                                db_error_response(err, &b1)
                            }
                        });
                    }
                    let res = run_db(ctx.db, move |db| {
                        db.update_provider_account_for_actor(&id, &body, owner_data_dir.as_deref())
                    })
                    .await;
                    return Some(match res {
                        Ok(acc) => {
                            if invalidate_probe {
                                remove_probe_entry(ctx.data_dir, &patch_id);
                            }
                            if (profile_dir_updated
                                || acc["enabled"] == false
                                || !acc["archivedAt"].is_null())
                                && let Some(cache) = ctx.model_discovery
                            {
                                cache.remove_account(ctx.data_dir, &patch_id);
                            }
                            if profile_dir_updated {
                                let pkind = acc
                                    .get("providerKind")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                let new_gen = acc
                                    .get("authGeneration")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(1);
                                if let Ok(provider) = SupportedProvider::from_id(pkind) {
                                    provider.clear_account_state(ctx.data_dir, &patch_id);
                                    provider.reset_bound_identity_for_rebind(
                                        ctx.data_dir,
                                        &patch_id,
                                        new_gen,
                                    );
                                }
                            }
                            let status_ctx = load_account_status_context(ctx).await;
                            let wrapped = wrap_provider_account_with_status(acc, &status_ctx);
                            json_response_opts(StatusCode::OK, &wrapped, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::GET, Some("impact")) => {
                    if !can_manage_provider_accounts(ctx) {
                        if is_any_mobile_actor(ctx.actor) {
                            return Some(provider_account_management_forbidden(ctx));
                        }
                        return Some(json_error_opts(
                            StatusCode::FORBIDDEN,
                            "owner_required",
                            "Only the Nara owner can inspect provider account impact.",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let lookup_id = id.clone();
                    let active_in_memory = ctx
                        .state
                        .active_account_turns
                        .lock()
                        .ok()
                        .map(|guard| {
                            guard
                                .values()
                                .flat_map(|sessions| sessions.values())
                                .filter(|aid| aid.as_str() == lookup_id.as_str())
                                .count() as u64
                        })
                        .unwrap_or(0);
                    let impact_scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                    let caller_is_mobile = is_any_mobile_actor(ctx.actor);
                    let res = run_db(ctx.db, move |db| {
                        let existing = db.get_provider_account(&lookup_id)?;
                        if caller_is_mobile && account_uses_api_key_or_vault(&existing) {
                            return Err(DbError::Forbidden {
                                code: "owner_required",
                                message: "Only the Nara owner can inspect API key or secret-backed accounts.".to_string(),
                            });
                        }
                        let individual_logout =
                            existing.get("profileIsolation").and_then(Value::as_str)
                                == Some("isolated_dir")
                                && existing
                                    .get("providerKind")
                                    .and_then(Value::as_str)
                                    .and_then(|raw| SupportedProvider::from_id(raw).ok())
                                    .is_some_and(SupportedProvider::supports_individual_logout);
                        let mut impact =
                            db.get_provider_account_impact(&lookup_id, individual_logout)?;
                        if impact_scope.is_restricted() {
                            let aliases = impact_scope.aliases_in(db)?;
                            filter_impact_for_project_scope(db, &impact_scope, &aliases, &mut impact);
                        }
                        impact.blocking_work.running_turns =
                            impact.blocking_work.running_turns.max(active_in_memory);
                        Ok(impact)
                    })
                    .await;
                    return Some(match res {
                        Ok(impact) => {
                            json_response_opts(StatusCode::OK, &impact, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("logout")) => {
                    return Some(handle_provider_account_logout(ctx, &b1, id).await);
                }
                (&Method::DELETE, None) => {
                    if !can_manage_provider_accounts(ctx) {
                        return Some(provider_account_management_forbidden(ctx));
                    }
                    let serial = direct_api::acquire(ctx).await;
                    let op_lock = ctx.state.account_op_lock(&id);
                    let _op_guard = op_lock.lock().await;
                    let lookup_id = id.clone();
                    let existing =
                        match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await {
                            Ok(acc) => acc,
                            Err(err) => return Some(db_error_response(err, &b1)),
                        };
                    if is_any_mobile_actor(ctx.actor) && account_uses_api_key_or_vault(&existing) {
                        return Some(mobile_secret_account_forbidden(ctx));
                    }
                    if is_direct_api_account(&existing) {
                        if let Some(rejection) =
                            direct_api_account_rejection(Some(&existing["providerKind"]), ctx)
                        {
                            return Some(rejection);
                        }
                        if direct_api::uses_key_file(&existing)
                            && let Some(capability) = existing["providerKind"]
                                .as_str()
                                .and_then(crate::capability::Capability::for_direct_api_runtime)
                        {
                            return Some(direct_api::delete(ctx, serial, id, capability).await);
                        }
                    }
                    let check_id = id.clone();
                    let _logout_in_progress_guard = ctx.state.begin_account_logout(&id);
                    let active_in_memory = ctx
                        .state
                        .active_account_turns
                        .lock()
                        .ok()
                        .map(|guard| {
                            guard
                                .values()
                                .flat_map(|sessions| sessions.values())
                                .filter(|aid| aid.as_str() == check_id.as_str())
                                .count() as u64
                        })
                        .unwrap_or(0);
                    if active_in_memory > 0 {
                        return Some(json_response_opts(
                            StatusCode::CONFLICT,
                            &json!({
                                "error": {
                                    "code": "account_switch_blocked",
                                    "message": "Cannot disconnect account while turns are running",
                                    "blockReason": "turn_running",
                                }
                            }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let delete_id = id.clone();
                    let next_gen = existing
                        .get("authGeneration")
                        .and_then(Value::as_i64)
                        .unwrap_or(1)
                        .saturating_add(1);
                    let prov_kind = existing
                        .get("providerKind")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let delete_provider = SupportedProvider::from_id(&prov_kind).ok();
                    let audit_actor = ctx.actor.to_string();
                    let audit_device_id = resolve_mobile_device_session_id(ctx);
                    let res = run_db(ctx.db, move |db| {
                        let existing = db.get_provider_account(&id)?;
                        db.delete_provider_account_if_idle(&id)?;
                        let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                            actor_kind: &audit_actor,
                            device_id: audit_device_id.as_deref(),
                            provider: &prov_kind,
                            account_id: Some(&id),
                            project_id: None,
                            session_id: None,
                            action: "account_disconnect",
                            outcome: "allowed",
                            reason_code: None,
                            auth_generation: Some(next_gen),
                        });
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
                            db.list_provider_accounts()?.iter().any(|acc| {
                                !direct_api::uses_key_file(acc)
                                    && account_vault_secret_key(acc) == Some(key.as_str())
                            })
                        } else {
                            false
                        };
                        Ok(secret_key.filter(|_| !remaining_has_ref))
                    })
                    .await;
                    return Some(match res {
                        Err(DbError::Conflict {
                            code: "account_switch_blocked",
                            message,
                        }) => {
                            let block_reason = if message == "approval_pending" {
                                "approval_pending"
                            } else {
                                "turn_running"
                            };
                            json_response_opts(
                                StatusCode::CONFLICT,
                                &json!({
                                    "error": {
                                        "code": "account_switch_blocked",
                                        "message": "Cannot disconnect account while work is active",
                                        "blockReason": block_reason,
                                    }
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Ok(secret_key) => {
                            if let Some(cache) = ctx.model_discovery {
                                cache.remove_account(ctx.data_dir, &delete_id);
                            }
                            if let Some(key) = secret_key
                                && remove_secret_entry(ctx, &key).is_err()
                            {
                                return Some(json_error_opts(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "write_failed",
                                    "Failed to remove secret",
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            }
                            ctx.state
                                .auth_checks
                                .invalidate_account(&delete_id, next_gen);
                            ctx.state.usage_cache.invalidate_account(&delete_id);
                            remove_probe_entry_for_provider(
                                ctx.data_dir,
                                &delete_id,
                                delete_provider,
                            );
                            json_response_opts(
                                StatusCode::OK,
                                &json!({ "ok": true }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("probe")) => {
                    if !can_manage_provider_accounts(ctx) {
                        return Some(provider_account_management_forbidden(ctx));
                    }
                    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let refresh_token = body
                        .get("refreshToken")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let manual_refresh =
                        has_explicit_manual_refresh(ctx.raw_query, &body) || refresh_token;
                    let lookup_id = id.clone();
                    let stored_account =
                        run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await;
                    if matches!(stored_account, Err(DbError::NotFound { .. }))
                        && let Some(legacy_provider) =
                            SupportedProvider::ALL.into_iter().find(|p| {
                                p.descriptor().setup.matches_legacy_account_alias(&id)
                                    || (p.manual_account_quota()
                                        && id.strip_prefix("default:") == Some(p.id()))
                            })
                    {
                        let desc = legacy_provider.descriptor();
                        if !manual_refresh && !legacy_provider.manual_account_quota() {
                            return Some(manual_refresh_required_response(ctx, desc.display_name));
                        }
                        let op_lock = ctx.state.account_op_lock(&id);
                        let _op_guard = op_lock.lock().await;
                        let legacy_account =
                            build_default_legacy_probe_account(&id, legacy_provider);
                        let probe_env = ctx.state.setup_status_cache.probe_env(ctx.data_dir);
                        let _auth_flow_guard =
                            ctx.state.provider_update.begin_auth_flow(legacy_provider);
                        let probe_epoch = ctx
                            .state
                            .provider_update
                            .begin_verification_probe_epoch(legacy_provider);
                        let started_at = chrono::Utc::now();
                        let mut snapshot = probe_subscription_cli_account(
                            legacy_provider,
                            &legacy_account,
                            ctx.data_dir,
                            &probe_env,
                        )
                        .await;
                        if ctx
                            .state
                            .provider_update
                            .is_verification_epoch_current(legacy_provider, probe_epoch)
                        {
                            if legacy_provider.manual_account_quota() {
                                snapshot.auth_generation = Some(0);
                                let previous = read_probes_map(ctx.data_dir).remove(&id);
                                if snapshot.probe_ok() {
                                    snapshot.bound_subject = snapshot.identity_subject.clone();
                                    snapshot.bound_org = snapshot.identity_org.clone();
                                } else if let Some(old) = &previous {
                                    snapshot.bound_subject = old.bound_subject.clone();
                                    snapshot.bound_org = old.bound_org.clone();
                                }
                                let changed = snapshot.probe_ok()
                                    && previous.as_ref().is_none_or(|old| {
                                        old.bound_subject != snapshot.bound_subject
                                            || old.bound_org != snapshot.bound_org
                                    });
                                if changed {
                                    ctx.state.usage_cache.invalidate_account(&id);
                                }
                                if (changed || !snapshot.probe_ok())
                                    && let Err(err) = discard_quota(ctx, &id, 0).await
                                {
                                    return Some(db_error_response(err, &b1));
                                }
                            }
                            persist_probe_entry(ctx.data_dir, &id, &snapshot);
                            if legacy_provider.manual_account_quota()
                                && snapshot.probe_ok()
                                && has_explicit_manual_refresh(ctx.raw_query, &body)
                                && ctx
                                    .state
                                    .setup_status_cache
                                    .confirm_manual_host_login(
                                        legacy_provider,
                                        &probe_env,
                                        ctx.data_dir,
                                        started_at,
                                    )
                                    .await
                                && let Err(err) = refresh_account_quota(
                                    legacy_provider,
                                    &legacy_account,
                                    ctx,
                                    true,
                                )
                                .await
                            {
                                return Some(db_error_response(err, &b1));
                            }
                        }
                        let ok = snapshot.probe_ok();
                        if ok && snapshot.auth_state == "ready" {
                            ctx.state
                                .provider_update
                                .clear_auth_flow_window(legacy_provider, &id);
                            ctx.state.provider_update.clear_auth_flow_window(
                                legacy_provider,
                                &format!("setup:{}", legacy_provider.id()),
                            );
                        }
                        let status_ctx = load_account_status_context(ctx).await;
                        let mut wrapped =
                            wrap_provider_account_with_status(legacy_account, &status_ctx);
                        if let Some(obj) = wrapped.as_object_mut() {
                            obj.insert("ok".to_string(), Value::Bool(ok));
                        }
                        return Some(json_response_opts(
                            StatusCode::OK,
                            &wrapped,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let res = stored_account;
                    return Some(match res {
                        Ok(acc) => {
                            if is_any_mobile_actor(ctx.actor) && account_uses_api_key_or_vault(&acc)
                            {
                                return Some(mobile_secret_account_forbidden(ctx));
                            }
                            if let Some(rejection) =
                                direct_api_account_probe_rejection(&acc, ctx).await
                            {
                                return Some(rejection);
                            }
                            if is_direct_api_account(&acc) {
                                let ready_ids = direct_api::ready_account_ids(ctx).await;
                                let ok = direct_api::key_ready(&acc, &ready_ids).unwrap_or(false);
                                let status_ctx =
                                    load_account_status_context_with_ready(ctx, ready_ids).await;
                                let mut wrapped =
                                    wrap_provider_account_with_status(acc, &status_ctx);
                                if let Some(obj) = wrapped.as_object_mut() {
                                    obj.insert("ok".to_string(), Value::Bool(ok));
                                }
                                return Some(json_response_opts(
                                    StatusCode::OK,
                                    &wrapped,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            }
                            let acc_id = acc
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let acc_gen = acc
                                .get("authGeneration")
                                .and_then(Value::as_i64)
                                .unwrap_or(1);
                            let provider_kind_str = acc
                                .get("providerKind")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let profile_dir_str = acc
                                .get("profileDir")
                                .and_then(Value::as_str)
                                .unwrap_or("host_default")
                                .to_string();
                            if !acc_id.is_empty() {
                                ctx.state.auth_checks.sync_generation(&acc_id, acc_gen);
                                pin_persisted_identity_if_present(ctx, &acc_id);
                                if manual_refresh {
                                    ctx.state.auth_checks.set_offline(&acc_id, false);
                                    ctx.state
                                        .auth_checks
                                        .reset_backoff_for_manual_recheck(&acc_id);
                                } else if !ctx.state.auth_checks.can_auto_recheck_now(&acc_id) {
                                    let status_ctx = load_account_status_context(ctx).await;
                                    let mut wrapped =
                                        wrap_provider_account_with_status(acc, &status_ctx);
                                    let cached_ok = wrapped
                                        .pointer("/status/verificationState")
                                        .and_then(Value::as_str)
                                        == Some("verified");
                                    if let Some(obj) = wrapped.as_object_mut() {
                                        obj.insert("ok".to_string(), Value::Bool(cached_ok));
                                        obj.insert("throttled".to_string(), Value::Bool(true));
                                    }
                                    return Some(json_response_opts(
                                        StatusCode::OK,
                                        &wrapped,
                                        ctx.csp_host,
                                        ctx.skip_csp,
                                    ));
                                }
                            }
                            let resolved = acc
                                .get("providerKind")
                                .and_then(Value::as_str)
                                .and_then(|raw| SupportedProvider::from_id(raw).ok());
                            if let Some(provider) = resolved
                                && provider.descriptor().quota_refresh
                                    == QuotaRefreshPolicy::ManualOnly
                                && !provider.manual_account_quota()
                                && !manual_refresh
                            {
                                return Some(manual_refresh_required_response(
                                    ctx,
                                    provider.descriptor().display_name,
                                ));
                            }
                            let _auth_flow_guard =
                                resolved.map(|p| ctx.state.provider_update.begin_auth_flow(p));
                            let probe_epoch = resolved.map(|p| {
                                (
                                    p,
                                    ctx.state.provider_update.begin_verification_probe_epoch(p),
                                )
                            });
                            let secrets = read_secrets_map(ctx.data_dir);
                            let probe_env = ctx.state.setup_status_cache.probe_env(ctx.data_dir);
                            let check_key = crate::account_auth_runtime::AuthCheckKey {
                                host_id: ctx.data_dir.display().to_string(),
                                owner_id: ctx.actor.to_string(),
                                provider: provider_kind_str.clone(),
                                account_id: acc_id.clone(),
                                profile_dir: profile_dir_str,
                                auth_generation: acc_gen,
                            };
                            let provider_floor = resolved
                                .map(|p| p.min_usage_fetch_interval_secs())
                                .unwrap_or(
                                    crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
                                );
                            let probe_result_cell: std::sync::Arc<
                                std::sync::Mutex<Option<(AccountProbeSnapshot, bool, bool)>>,
                            > = std::sync::Arc::new(std::sync::Mutex::new(None));
                            let probe_result_cell_run = std::sync::Arc::clone(&probe_result_cell);
                            let defer_quota_refresh_cell =
                                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                            let defer_quota_refresh_run =
                                std::sync::Arc::clone(&defer_quota_refresh_cell);
                            let acc_for_probe = acc.clone();
                            let secrets_for_probe = secrets.clone();
                            let probe_started = now_iso();
                            let acc_is_isolated =
                                acc.get("profileIsolation").and_then(Value::as_str)
                                    == Some("isolated_dir");
                            let all_accounts_for_dup = if acc_is_isolated {
                                match run_db(ctx.db, |db| db.list_provider_accounts()).await {
                                    Ok(list) => Some(list),
                                    Err(err) => return Some(db_error_response(err, &b1)),
                                }
                            } else {
                                None
                            };
                            let outcome = ctx
                                .state
                                .auth_checks
                                .coalesce_check_with_guard(
                                    check_key,
                                    provider_floor,
                                    || async {
                                        let (mut snapshot, ok, should_persist) = match resolved
                                            .map(|p| (p, p.descriptor().quota_refresh))
                                        {
                                            Some((provider, QuotaRefreshPolicy::ManualOnly)) => {
                                                let snap = if acc_for_probe
                                                    .get("enabled")
                                                    .and_then(Value::as_bool)
                                                    != Some(true)
                                                    || !acc_for_probe["archivedAt"].is_null()
                                                {
                                                    AccountProbeSnapshot::not_connected(None)
                                                } else if acc_for_probe
                                                    .get("authMode")
                                                    .and_then(Value::as_str)
                                                    == Some("api_key")
                                                {
                                                    probe_api_key_account(
                                                        &acc_for_probe,
                                                        &secrets_for_probe,
                                                    )
                                                    .await
                                                } else {
                                                    probe_subscription_cli_account(
                                                        provider,
                                                        &acc_for_probe,
                                                        ctx.data_dir,
                                                        &probe_env,
                                                    )
                                                    .await
                                                };
                                                let ok = snap.probe_ok();
                                                if ok
                                                    && has_explicit_manual_refresh(
                                                        ctx.raw_query,
                                                        &body,
                                                    )
                                                    && provider
                                                        .account_capabilities()
                                                        .per_account_usage_source
                                                {
                                                    defer_quota_refresh_run.store(
                                                        true,
                                                        std::sync::atomic::Ordering::Release,
                                                    );
                                                }
                                                (snap, ok, true)
                                            }
                                            Some((
                                                provider,
                                                QuotaRefreshPolicy::AutomaticProbe,
                                            )) => {
                                                if acc_for_probe
                                                    .get("enabled")
                                                    .and_then(Value::as_bool)
                                                    != Some(true)
                                                    || !acc_for_probe["archivedAt"].is_null()
                                                {
                                                    (
                                                        AccountProbeSnapshot::not_connected(None),
                                                        false,
                                                        true,
                                                    )
                                                } else if acc_for_probe
                                                    .get("authMode")
                                                    .and_then(Value::as_str)
                                                    == Some("api_key")
                                                {
                                                    let snap = probe_api_key_account(
                                                        &acc_for_probe,
                                                        &secrets_for_probe,
                                                    )
                                                    .await;
                                                    let ok = snap.probe_ok();
                                                    (snap, ok, true)
                                                } else if let Some(route_out) =
                                                    try_probe_provider_subscription_account(
                                                        provider,
                                                        &acc_for_probe,
                                                        ctx.data_dir,
                                                        &probe_env,
                                                        None,
                                                        refresh_token,
                                                    )
                                                    .await
                                                {
                                                    let ok = route_out.snapshot.probe_ok();
                                                    defer_quota_refresh_run.store(
                                                        ok,
                                                        std::sync::atomic::Ordering::Release,
                                                    );
                                                    (
                                                        route_out.snapshot,
                                                        ok,
                                                        route_out.should_persist,
                                                    )
                                                } else {
                                                    let snap = probe_subscription_cli_account(
                                                        provider,
                                                        &acc_for_probe,
                                                        ctx.data_dir,
                                                        &probe_env,
                                                    )
                                                    .await;
                                                    let ok = snap.probe_ok();
                                                    defer_quota_refresh_run.store(
                                                        ok,
                                                        std::sync::atomic::Ordering::Release,
                                                    );
                                                    (snap, ok, true)
                                                }
                                            }
                                            Some((
                                                _,
                                                QuotaRefreshPolicy::NotTracked
                                                | QuotaRefreshPolicy::LastTurnObserved,
                                            ))
                                            | None => {
                                                let (snap, ok) = probe_non_quota_account(
                                                    &acc_for_probe,
                                                    ctx.data_dir,
                                                    &secrets_for_probe,
                                                    &probe_env,
                                                )
                                                .await;
                                                (snap, ok, true)
                                            }
                                        };
                                        snapshot.auth_generation = Some(
                                            snapshot
                                                .auth_generation
                                                .unwrap_or(acc_gen)
                                                .max(acc_gen),
                                        );
                                        let auth_check_result = snapshot_to_auth_check_result(
                                            &acc_id, acc_gen, &snapshot,
                                        );
                                        if let Ok(mut guard) = probe_result_cell_run.lock() {
                                            *guard = Some((snapshot, ok, should_persist));
                                        }
                                        auth_check_result
                                    },
                                    |res| {
                                        let all_accounts = all_accounts_for_dup.as_deref()?;
                                        find_duplicate_isolated_identity_in_probes(
                                            ctx.data_dir,
                                            all_accounts,
                                            &acc_id,
                                            &provider_kind_str,
                                            res.identity_subject.as_deref(),
                                            res.identity_org.as_deref(),
                                        )
                                    },
                                )
                                .await;
                            let captured = probe_result_cell.lock().ok().and_then(|mut g| g.take());
                            let epoch_current = probe_epoch.is_none_or(|(p, ep)| {
                                ctx.state
                                    .provider_update
                                    .is_verification_epoch_current(p, ep)
                            });
                            let is_ready = captured
                                .as_ref()
                                .is_some_and(|(s, _, _)| s.auth_state == "ready");
                            let mut effective_acc_gen = acc_gen;
                            let mut acc = acc;
                            let mut committed_verified = false;
                            let mut final_ok = match captured {
                                Some((_, ok, false)) => ok,
                                other if !epoch_current => other.is_some_and(|(_, ok, _)| ok),
                                other => {
                                    if let Some((ref snap, _, _)) = other
                                        && snap.effective_verification_state() == "verified"
                                        && let Some(target_gen) = snap.auth_generation
                                        && target_gen > acc_gen
                                        && matches!(
                                            outcome,
                                            crate::account_auth_runtime::AuthCommitOutcome::Committed(_)
                                        )
                                    {
                                        let gid = acc_id.clone();
                                        if let Ok(Some(next_gen)) = run_db(ctx.db, move |db| {
                                            db.bump_provider_account_auth_generation_if_eq(
                                                &gid,
                                                acc_gen,
                                                target_gen,
                                            )
                                        })
                                        .await
                                        {
                                            effective_acc_gen = next_gen;
                                            ctx.state.auth_checks.sync_generation(&acc_id, next_gen);
                                            if let Some(p) = resolved {
                                                p.sync_account_auth_generation(
                                                    ctx.data_dir,
                                                    &acc_id,
                                                    next_gen,
                                                );
                                            }
                                            if let Some(obj) = acc.as_object_mut() {
                                                obj.insert(
                                                    "authGeneration".to_string(),
                                                    json!(next_gen),
                                                );
                                            }
                                        }
                                    }
                                    let can_mark_codex_stale = resolved.is_some_and(|p| {
                                        p.marks_stale_on_probe_failure()
                                            && eligible_quota_subscription_for(&acc, p)
                                            && !is_provider_disabled(
                                                p.id(),
                                                &read_disabled_providers(ctx.data_dir),
                                            )
                                    });
                                    let pre_stale = can_mark_codex_stale
                                        && (other.as_ref().is_some_and(|(s, _, _)| {
                                            s.effective_verification_state() != "verified"
                                        }) || matches!(
                                            outcome,
                                            crate::account_auth_runtime::AuthCommitOutcome::RejectedDuplicateIdentity { .. }
                                        ))
                                        && matches!(
                                            outcome,
                                            crate::account_auth_runtime::AuthCommitOutcome::Committed(_)
                                                | crate::account_auth_runtime::AuthCommitOutcome::RejectedOrgMismatch { .. }
                                                | crate::account_auth_runtime::AuthCommitOutcome::RejectedAccountMismatch { .. }
                                                | crate::account_auth_runtime::AuthCommitOutcome::RejectedDuplicateIdentity { .. }
                                        );
                                    let persist_outcome = persist_checked_probe_outcome_parts(
                                        ctx.db,
                                        ctx.state,
                                        ctx.data_dir,
                                        &acc_id,
                                        effective_acc_gen,
                                        outcome,
                                        other.map(|(s, _, _)| s),
                                    )
                                    .await;
                                    if persist_outcome == ProbePersistOutcome::DuplicateIdentity
                                        && let Some(dup_provider) = resolved
                                    {
                                        dup_provider.clear_account_state(ctx.data_dir, &acc_id);
                                    }
                                    let should_mark_codex_stale = pre_stale
                                        || (can_mark_codex_stale
                                            && persist_outcome
                                                == ProbePersistOutcome::DuplicateIdentity);
                                    let ok = persist_outcome == ProbePersistOutcome::Verified;
                                    committed_verified = ok;
                                    if should_mark_codex_stale
                                        && let Some(stale_provider) = resolved
                                    {
                                        let gid = acc_id.clone();
                                        let gen_matches =
                                            run_db(ctx.db, move |db| db.get_provider_account(&gid))
                                                .await
                                                .ok()
                                                .and_then(|latest| {
                                                    latest
                                                        .get("authGeneration")
                                                        .and_then(Value::as_i64)
                                                })
                                                == Some(effective_acc_gen);
                                        if gen_matches {
                                            ctx.state.usage_cache.invalidate_account(&acc_id);
                                            let stale_provider_id = stale_provider.id();
                                            let begin_key = acc_id.clone();
                                            match run_db(ctx.db, move |db| {
                                                db.begin_quota_probe(stale_provider_id, &begin_key)
                                            })
                                            .await
                                            {
                                                Ok(generation) => {
                                                    let apply_key = acc_id.clone();
                                                    let stale_scope =
                                                        af_desk_db::RateLimitWriteScope {
                                                            provider: stale_provider_id.to_string(),
                                                            account_id: apply_key,
                                                            auth_generation: effective_acc_gen,
                                                        };
                                                    let started = probe_started.clone();
                                                    if let Err(err) = run_db(ctx.db, move |db| {
                                                        db.apply_quota_probe_scoped(
                                                            stale_provider_id,
                                                            &stale_scope,
                                                            generation,
                                                            &started,
                                                            Vec::new(),
                                                        )
                                                    })
                                                    .await
                                                    {
                                                        eprintln!(
                                                            "[af-desk] failed to mark {stale_provider_id} quota windows stale for {acc_id}: {err}"
                                                        );
                                                    }
                                                }
                                                Err(err) => {
                                                    eprintln!(
                                                        "[af-desk] failed to begin {stale_provider_id} quota probe for {acc_id}: {err}"
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    ok
                                }
                            };
                            if should_run_deferred_quota_refresh(
                                committed_verified,
                                defer_quota_refresh_cell.load(std::sync::atomic::Ordering::Acquire),
                            ) && let Some(provider) = resolved
                            {
                                let deferred_fresh =
                                    refresh_account_quota(provider, &acc, ctx, manual_refresh)
                                        .await
                                        .ok()
                                        .flatten();
                                let current_id = acc_id.clone();
                                final_ok &=
                                    run_db(ctx.db, move |db| db.get_provider_account(&current_id))
                                        .await
                                        .is_ok_and(|latest| {
                                            latest["authGeneration"].as_i64()
                                                == Some(effective_acc_gen)
                                        });
                                if final_ok && deferred_fresh == Some(true) && is_ready {
                                    let op_lock = ctx.state.account_op_lock(&acc_id);
                                    let _op_guard = op_lock.lock().await;
                                    let _ = crate::account_selection::update_probe_quota_status_if_ready(
                                        ctx.data_dir,
                                        &acc_id,
                                        effective_acc_gen,
                                        "ok",
                                    );
                                }
                            }
                            if final_ok
                                && is_ready
                                && let Some(provider) = resolved
                            {
                                ctx.state
                                    .provider_update
                                    .clear_auth_flow_window(provider, &acc_id);
                                if acc.get("profileIsolation").and_then(Value::as_str)
                                    != Some("isolated_dir")
                                {
                                    ctx.state.provider_update.clear_auth_flow_window(
                                        provider,
                                        &format!("setup:{}", provider.id()),
                                    );
                                }
                            }
                            let status_ctx =
                                load_account_status_context_with_secrets(ctx, secrets).await;
                            let mut wrapped = wrap_provider_account_with_status(acc, &status_ctx);
                            if let Some(obj) = wrapped.as_object_mut() {
                                obj.insert("ok".to_string(), Value::Bool(final_ok));
                            }
                            json_response_opts(StatusCode::OK, &wrapped, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("login-command")) => {
                    if !can_manage_provider_accounts(ctx) {
                        return Some(json_error_opts(
                            StatusCode::FORBIDDEN,
                            "forbidden",
                            crate::provider_login_sessions::PROVIDER_LOGIN_FORBIDDEN_MESSAGE,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let parsed_req =
                        match crate::provider_login_sessions::parse_login_command_request(ctx.body)
                        {
                            Ok(req) => req,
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
                    let rebind = match parsed_req {
                        af_protocol::provider_login::ProviderLoginCommandRequest::CopyCommand {
                            rebind,
                        } => rebind.unwrap_or(false),
                        session_req => {
                            return Some(
                                handle_provider_login_session(ctx, &b1, id, session_req).await,
                            );
                        }
                    };
                    let lookup_id = id.clone();
                    let stored_account =
                        run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await;
                    if matches!(stored_account, Err(DbError::NotFound { .. }))
                        && let Some(legacy_provider) = SupportedProvider::ALL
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
                        ctx.state.provider_update.mark_auth_flow_window(
                            legacy_provider,
                            &id,
                            crate::provider_update_auto::DEFAULT_AUTH_FLOW_LEASE_SECS,
                        );
                        return Some(json_response_opts(
                            StatusCode::OK,
                            &payload,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let res = stored_account;
                    return Some(match res {
                        Ok(acc) => {
                            if is_any_mobile_actor(ctx.actor) && account_uses_api_key_or_vault(&acc)
                            {
                                return Some(mobile_secret_account_forbidden(ctx));
                            }
                            if let Some(raw) = acc["providerKind"].as_str()
                                && let Some(rejection) =
                                    direct_api_account_capability_rejection(raw, ctx).await
                            {
                                return Some(rejection);
                            }
                            let validated_profile_dir =
                                match ensure_isolated_profile_dir(ctx.data_dir, &acc) {
                                    Ok(dir) => dir,
                                    Err(err) => return Some(profile_dir_error_response(err, ctx)),
                                };
                            let acc_id = acc["id"].as_str().unwrap_or("").to_string();
                            let kind = acc["providerKind"].as_str().unwrap_or("");
                            if rebind
                                && let Ok(provider) = SupportedProvider::from_id(kind)
                                && provider.resets_bound_identity_on_rebind()
                                && crate::oncall_repro::is_owner_approval_actor(ctx.actor)
                            {
                                let rebind_id = acc_id.clone();
                                let db_gen = match run_db(ctx.db, move |db| {
                                    db.bump_provider_account_auth_generation(&rebind_id)
                                })
                                .await
                                {
                                    Ok(g) => g,
                                    Err(err) => return Some(db_error_response(err, &b1)),
                                };
                                provider.reset_bound_identity_for_rebind(
                                    ctx.data_dir,
                                    &acc_id,
                                    db_gen,
                                );
                                ctx.state.auth_checks.invalidate_account(&acc_id, db_gen);
                                ctx.state.usage_cache.invalidate_account(&acc_id);
                                if let Some(cache) = ctx.model_discovery {
                                    cache.remove_account(ctx.data_dir, &acc_id);
                                }
                                clear_probe_bound_identity(ctx.data_dir, &acc_id, db_gen);
                            }
                            let Some(payload) = build_login_command_payload(
                                &acc_id,
                                kind,
                                ctx.data_dir,
                                validated_profile_dir.as_deref(),
                            ) else {
                                return Some(json_error_opts(
                                    StatusCode::BAD_REQUEST,
                                    "unknown_provider",
                                    &crate::setup_status::login_command_refusal(
                                        kind,
                                        "Unsupported provider for login command",
                                    ),
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            };
                            if let Ok(provider) = SupportedProvider::from_id(kind) {
                                ctx.state.provider_update.mark_auth_flow_window(
                                    provider,
                                    &acc_id,
                                    crate::provider_update_auto::DEFAULT_AUTH_FLOW_LEASE_SECS,
                                );
                            }
                            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                _ => {}
            }
        }
    }

    if path == "/providers/contracts" && *method == Method::GET {
        let disabled_list = read_disabled_providers(ctx.data_dir);
        let contracts: Vec<Value> = crate::providers::contract::all_registered_provider_contracts()
            .into_iter()
            .map(|spec| {
                let disabled = is_provider_disabled(spec.id, &disabled_list);
                let class_str = match spec.class {
                    crate::providers::contract::ProviderClass::OfficialCli => "official_cli",
                    crate::providers::contract::ProviderClass::LocalHttp => "local_http",
                    crate::providers::contract::ProviderClass::ExternalHttp => "external_http",
                    crate::providers::contract::ProviderClass::ExternalBridge => "external_bridge",
                };
                let invariants_valid = crate::providers::contract::contract_invariants_valid(&spec);
                let chat_turn_allowed =
                    crate::providers::contract::evaluate_provider_contract_action(
                        Some(ctx.data_dir),
                        &disabled_list,
                        &crate::providers::contract::ProviderContractAction {
                            provider_id: spec.id,
                            feature: crate::providers::contract::ContractFeature::ChatTurn,
                            requested_owner_id: None,
                            actual_parent_owner_id: None,
                            forwards_credentials: false,
                            claims_coding_done_from_provider_signal: false,
                        },
                    )
                    .is_ok();
                let read_only_ok = crate::providers::contract::evaluate_provider_contract_action(
                    Some(ctx.data_dir),
                    &disabled_list,
                    &crate::providers::contract::ProviderContractAction {
                        provider_id: spec.id,
                        feature: crate::providers::contract::ContractFeature::ReadOnlyPermission,
                        requested_owner_id: None,
                        actual_parent_owner_id: None,
                        forwards_credentials: false,
                        claims_coding_done_from_provider_signal: false,
                    },
                )
                .is_ok();
                let skill_delivery_ok =
                    crate::providers::contract::evaluate_provider_contract_action(
                        Some(ctx.data_dir),
                        &disabled_list,
                        &crate::providers::contract::ProviderContractAction {
                            provider_id: spec.id,
                            feature: crate::providers::contract::ContractFeature::SkillDelivery,
                            requested_owner_id: None,
                            actual_parent_owner_id: None,
                            forwards_credentials: false,
                            claims_coding_done_from_provider_signal: false,
                        },
                    )
                    .is_ok();
                json!({
                    "id": spec.id,
                    "aliases": spec.aliases,
                    "class": class_str,
                    "enabled": !disabled,
                    "disabled": disabled,
                    "invariantsValid": invariants_valid,
                    "chatTurnAllowed": chat_turn_allowed,
                    "supportsChatTurns": spec.supports_chat_turns,
                    "readOnlySupported": read_only_ok,
                    "accountCapabilities": crate::providers::account_capabilities_for_provider_id(
                        spec.id,
                    ),
                    "auth": {
                        "allowsCliLogin": spec.auth.allows_cli_login,
                        "allowsApiKey": spec.auth.allows_api_key,
                        "allowsUnauthenticatedLocal": spec.auth.allows_unauthenticated_local,
                        "allowsCredentialForwarding": spec.auth.allows_credential_forwarding,
                        "requiresTlsForRemoteCredentials": spec.auth.requires_tls_for_remote_credentials,
                        "forbidsTcpOnlyProbe": spec.auth.forbids_tcp_only_probe,
                    },
                    "modelEffort": {
                        "supportsReasoningEffort": spec.model_effort.supports_reasoning_effort,
                        "forbidsImplicitSubstitution": spec.model_effort.forbids_implicit_substitution,
                    },
                    "context": {
                        "supportsCompactionReporting": spec.context.supports_compaction_reporting,
                        "supportsResponseStylePresets": spec.context.supports_response_style_presets,
                        "unknownUsageDistinctFromZero": spec.context.unknown_usage_distinct_from_zero,
                    },
                    "events": {
                        "supportsTurnStream": spec.events.supports_turn_stream,
                        "forbidsCompletionSpoofing": spec.events.forbids_completion_spoofing,
                    },
                    "checklist": {
                        "liveTodoStream": spec.checklist.live_todo_stream.is_supported(),
                        "checklistIsCompletionTruth": spec.checklist.checklist_is_completion_truth,
                    },
                    "delegation": {
                        "afCodingDelegation": spec.delegation.af_coding_delegation,
                        "liveSubagentStream": spec.delegation.live_subagent_stream.is_supported(),
                        "parentOwnershipEnforced": spec.delegation.parent_ownership_enforced,
                        "childCannotEscalateParent": spec.delegation.child_cannot_escalate_parent,
                    },
                    "cancelRecovery": {
                        "supportsTurnCancel": spec.cancel_recovery.supports_turn_cancel,
                        "supportsIsolatedResume": spec.cancel_recovery.supports_isolated_resume,
                        "disabledProviderForbidsResume": spec.cancel_recovery.disabled_provider_forbids_resume,
                    },
                    "usage": {
                        "unknownDistinctFromZero": spec.usage.unknown_distinct_from_zero,
                        "deduplicatesReplayedEvents": spec.usage.deduplicates_replayed_events,
                    },
                    "skillDelivery": {
                        "transport": crate::providers::contract::skill_transport_name(
                            spec.skill_delivery.transport,
                        ),
                        "hostBodyAndEventVerified": spec.skill_delivery.host_body_and_event_verified,
                        "supported": skill_delivery_ok,
                    },
                })
            })
            .collect();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "contracts": contracts,
                "knownProviderIds": KNOWN_PROVIDER_IDS,
                "defaultSkillTransport": crate::providers::contract::skill_transport_name(
                    crate::providers::SkillTransport::Host,
                ),
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/providers/models" && *method == Method::GET {
        let query = parse_query_map(ctx.raw_query);
        let refresh = matches!(query.get("refresh").map(String::as_str), Some("1" | "true"));
        let accounts = run_db(ctx.db, |db| db.list_provider_accounts())
            .await
            .unwrap_or_default();
        let providers = if let Some(cache) = ctx.model_discovery {
            if !cache.is_live_discovery_disabled() {
                if refresh {
                    cache.refresh_all_providers(ctx.data_dir, &accounts).await;
                } else if tokio::runtime::Handle::try_current().is_ok() {
                    cache.trigger_background_refresh_if_needed(ctx.data_dir, &accounts);
                }
            }
            cache.snapshot_providers(ctx.data_dir, &accounts)
        } else {
            Vec::new()
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "providers": providers }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/providers" && *method == Method::GET {
        let disabled_list = read_disabled_providers(ctx.data_dir);
        let accounts = run_db(ctx.db, |db| db.list_provider_accounts())
            .await
            .unwrap_or_default();
        let cached_snapshots = ctx.model_discovery.map(|cache| {
            if !cache.is_live_discovery_disabled() && tokio::runtime::Handle::try_current().is_ok()
            {
                cache.trigger_background_refresh_if_needed(ctx.data_dir, &accounts);
            }
            cache.snapshot_providers(ctx.data_dir, &accounts)
        });
        let providers: Vec<Value> = KNOWN_PROVIDER_IDS
            .iter()
            .map(|id| {
                let is_disabled = is_provider_disabled(id, &disabled_list);
                let contract = crate::providers::contract::lookup_provider_contract(id);
                let contract_class = contract.map(|spec| match spec.class {
                    crate::providers::contract::ProviderClass::OfficialCli => "official_cli",
                    crate::providers::contract::ProviderClass::LocalHttp => "local_http",
                    crate::providers::contract::ProviderClass::ExternalHttp => "external_http",
                    crate::providers::contract::ProviderClass::ExternalBridge => "external_bridge",
                });
                let supported = SupportedProvider::from_id(id).ok();
                let bot_binding_harness = supported
                    .map(|p| p.provider_id().registration().bot_binding_harness)
                    .unwrap_or(id);
                let skills_dir = supported.and_then(|p| p.descriptor().skills.user_dir);
                let project_skills_dir = supported.and_then(|p| p.descriptor().skills.project_dir);
                let subagent_dir = supported.and_then(|p| p.descriptor().skills.subagent_dir);
                let subagent_format = supported
                    .map(|p| p.descriptor().skills.subagent_format)
                    .unwrap_or(crate::providers::SubagentFormat::None);
                let mcp_sse =
                    supported.is_some_and(|p| p.descriptor().capabilities.mcp_sse.is_native());
                let models = cached_snapshots
                    .as_ref()
                    .and_then(|items| items.iter().find(|entry| entry["id"].as_str() == Some(id)))
                    .and_then(|entry| entry.get("models"))
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                json!({
                    "id": id,
                    "botBindingHarness": bot_binding_harness,
                    "skillsDir": skills_dir,
                    "projectSkillsDir": project_skills_dir,
                    "subagentDir": subagent_dir,
                    "subagentFormat": subagent_format,
                    "mcpSse": mcp_sse,
                    "enabled": !is_disabled,
                    "disabled": is_disabled,
                    "contractRegistered": contract.is_some(),
                    "contractClass": contract_class,
                    "models": models,
                    "accountCapabilities": crate::providers::account_capabilities_for_provider_id(
                        id,
                    ),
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
        let raw_id = parts.next().unwrap_or_default().to_string();
        let subpath = parts.next();
        if raw_id == "runtime-settings" {
            return Some(runtime_settings::handle(method, subpath, ctx).await);
        }
        if subpath == Some("update") && matches!(*method, Method::GET | Method::POST) {
            let Ok(provider) = SupportedProvider::from_id(&raw_id) else {
                return Some(json_error_opts(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Unknown provider",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let publish_cred = ctx
                .server_state
                .as_ref()
                .and_then(|s| s.publish_credential.clone());
            return match *method {
                Method::GET => {
                    let payload = ctx
                        .state
                        .provider_update
                        .get_status_with_context(
                            provider,
                            ctx.db,
                            ctx.host_state.current_mode(),
                            ctx.data_dir,
                            &ctx.state.setup_status_cache,
                            publish_cred.as_deref(),
                        )
                        .await;
                    Some(json_response_opts(
                        StatusCode::OK,
                        &payload,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ))
                }
                Method::POST => {
                    let resp = ctx
                        .state
                        .provider_update
                        .start_update(crate::provider_update::StartUpdateRequest {
                            provider,
                            db: ctx.db,
                            data_dir: ctx.data_dir,
                            host_mode: ctx.host_state.current_mode(),
                            setup_cache: &ctx.state.setup_status_cache,
                            publish_credential: publish_cred,
                            csp_host: ctx.csp_host,
                            skip_csp: ctx.skip_csp,
                        })
                        .await;
                    Some(resp)
                }
                _ => None,
            };
        }
        let id = raw_id;
        if !is_known_provider_id(&id) {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_provider",
                "Unknown provider",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        match (method, subpath) {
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
                let is_owner = crate::oncall_repro::is_owner_approval_actor(ctx.actor);
                let res = run_db(ctx.db, move |db| {
                    let disabled =
                        db.toggle_provider_disabled_for_actor(&data_dir, &pid, enabled, is_owner)?;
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
                            "error": crate::model_discovery::DiscoveryFailure::Unavailable.message(),
                            "fetchedAt": Value::Null,
                            "discoveryFailureKind": "unavailable",
                        })
                    })
                } else {
                    json!({
                        "id": id,
                        "models": [],
                        "status": "failed",
                        "error": crate::model_discovery::DiscoveryFailure::Unavailable.message(),
                        "fetchedAt": Value::Null,
                        "discoveryFailureKind": "unavailable",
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
        let settings = af_desk_db::settings::try_read_settings_json(ctx.data_dir);
        let scope =
            super::setup_recovery::for_actor(ctx.state.setup_recovery_scope.as_deref(), ctx.actor)
                .filter(|_| {
                    settings.is_ok() && query.get("recovery").is_some_and(|value| value == "1")
                });
        let setup_completed = settings.as_ref().is_ok_and(is_setup_completed);
        let status = ctx
            .state
            .setup_status_cache
            .get_status(ctx.data_dir, setup_completed, refresh)
            .await;
        ctx.state.provider_update.observe_setup_status(&status);
        if let Some(scope) = scope {
            let mut payload = json!(status);
            payload["setupRecoveryScope"] = json!(scope);
            return Some(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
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
        if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Setup actions require host owner access.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let Some((command, args)) = crate::setup_status::login_command_spec(tool) else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_tool",
                &crate::setup_status::login_command_refusal(tool, "Unknown tool"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        if let Ok(provider) = SupportedProvider::from_id(tool) {
            ctx.state.provider_update.mark_auth_flow_window(
                provider,
                &format!("setup:{}", provider.id()),
                crate::provider_update_auto::DEFAULT_AUTH_FLOW_LEASE_SECS,
            );
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "tool": tool, "command": command, "args": args }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/complete" && *method == Method::POST {
        if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Setup actions require host owner access.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(body) => body,
            Err(response) => return Some(*response),
        };
        let scope =
            super::setup_recovery::for_actor(ctx.state.setup_recovery_scope.as_deref(), ctx.actor);
        let requested = body.get("setupRecoveryScope");
        if let Some(value) = requested
            && (scope.is_none() || value.as_str() != scope)
        {
            return Some(json_error_opts(
                StatusCode::CONFLICT,
                "setup_scope_changed",
                "Setup scope changed. Refresh setup before retrying.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let data_dir = ctx.data_dir.to_path_buf();
        let completed_at = now_iso();
        let patch = json!({
            "setupCompleted": true,
            "setup": {
                "completed": true,
                "completedAt": completed_at,
            }
        });
        let limit_resume_policy_lock = ctx
            .server_state
            .as_ref()
            .map(|srv| std::sync::Arc::clone(&srv.batch3_state.env.limit_resume_policy_lock))
            .or_else(|| ctx.state.limit_resume_policy_lock());
        let _limit_resume_policy_guard = match limit_resume_policy_lock.as_ref() {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        let res = run_db(ctx.db, move |db| {
            Ok(db.patch_settings_json_for_server_with_reply_style(
                &data_dir,
                &patch,
                af_desk_db::SettingsWriter::Other,
                false,
            ))
        })
        .await;
        return Some(match res {
            Ok(Ok(updated)) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "setupCompleted": is_setup_completed(&updated),
                    "setup": updated["setup"],
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(_)) if requested.is_some() => json_response_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                &json!({"error":{"code":"setup_save_failed", "message":"Setup settings could not be saved.", "setupRecoveryScope":scope}}),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(err)) | Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/secrets" && *method == Method::GET {
        let map = read_secrets_map(ctx.data_dir);
        let secrets: Vec<Value> = map
            .keys()
            .map(|k| json!({ "key": k, "configured": true }))
            .collect();
        let keys: Vec<Value> = CONTRACT_SECRET_KEYS
            .iter()
            .filter(|k| map.get(**k).is_some_and(|v| !v.trim().is_empty()))
            .map(|k| json!({ "key": k, "set": true }))
            .collect();
        let provider_keys: Vec<Value> = map
            .iter()
            .filter(|(k, v)| is_provider_secret_key(k.as_str()) && !v.trim().is_empty())
            .map(|(k, _)| json!({ "key": k, "set": true }))
            .collect();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "secrets": secrets,
                "backend": "file",
                "keys": keys,
                "providerKeys": provider_keys,
            }),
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
        return Some(handle_get_updates(ctx).await);
    }
    if path == "/updates/notes" && *method == Method::GET {
        return Some(handle_get_update_notes(ctx));
    }
    if path == "/updates/deployment" && *method == Method::GET {
        return crate::server_deployment::deployment_root().map(|root| {
            json_response_opts(
                StatusCode::OK,
                &crate::server_deployment::read_server_deployment(&root),
                ctx.csp_host,
                ctx.skip_csp,
            )
        });
    }

    None
}

const UPDATE_CHECK_CACHE_FILE_NAME: &str = "update-check.json";
const MAX_UPDATE_CHECK_BODY_BYTES: usize = 64 * 1024;
const MAX_CHANGELOG_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateCheckCache {
    #[serde(default)]
    latest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    channel: Option<String>,
    #[serde(default)]
    checked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_success_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_error_at: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    notes: Vec<Value>,
}

#[derive(Default)]
struct UpdateRefreshState {
    next_seq: u64,
    committed_seq: u64,
}

const UNCONFIGURED_UPDATE_FEED_ERROR: &str = "원격 업데이트 피드(AFDESK_UPDATE_CHECK_URL)가 설정되지 않았습니다; 소스 빌드는 git pull로 업데이트하세요";

fn configured_update_feed_url() -> Option<String> {
    std::env::var("AFDESK_UPDATE_CHECK_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

enum UpdateRefreshOutcome {
    Success(UpdateCheckCache),
    Failure(String),
    UnconfiguredFeed,
}

static UPDATE_REFRESH_COORD: OnceLock<Mutex<HashMap<PathBuf, UpdateRefreshState>>> =
    OnceLock::new();

fn update_refresh_coord() -> &'static Mutex<HashMap<PathBuf, UpdateRefreshState>> {
    UPDATE_REFRESH_COORD.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_update_cache_key(data_dir: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(data_dir) {
        return canon;
    }
    let mut suffix = Vec::new();
    let mut cur = data_dir;
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            suffix.push(name.to_os_string());
        }
        if !parent.as_os_str().is_empty()
            && let Ok(mut canon) = fs::canonicalize(parent)
        {
            for part in suffix.into_iter().rev() {
                canon.push(part);
            }
            return canon;
        }
        cur = parent;
    }
    data_dir.to_path_buf()
}

fn begin_update_refresh(data_dir: &Path) -> u64 {
    let key = normalize_update_cache_key(data_dir);
    let mut guard = update_refresh_coord()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(key).or_default();
    entry.next_seq = entry.next_seq.saturating_add(1);
    entry.next_seq
}

fn normalized_channel_name(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        "stable".to_string()
    } else {
        trimmed
    }
}

fn commit_update_refresh(
    data_dir: &Path,
    seq: u64,
    expected_channel: &str,
    outcome: UpdateRefreshOutcome,
) -> UpdateCheckCache {
    let key = normalize_update_cache_key(data_dir);
    let mut guard = update_refresh_coord()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(key).or_default();
    if seq <= entry.committed_seq {
        return read_update_check_cache(data_dir);
    }
    entry.committed_seq = seq;

    let ch = normalized_channel_name(expected_channel);
    let mut cache = read_update_check_cache(data_dir);
    match outcome {
        UpdateRefreshOutcome::Success(fresh) => {
            cache = fresh;
        }
        UpdateRefreshOutcome::Failure(err) => {
            if !cache_channel_matches(&cache, &ch) {
                cache = UpdateCheckCache::default();
            }
            cache.channel = Some(ch);
            if cache.checked_at.is_none() && cache.last_success_at.is_some() {
                cache.checked_at = cache.last_success_at.clone();
            }
            cache.last_error_at = Some(now_iso());
            cache.error = Some(redact_sensitive_text(&err));
        }
        UpdateRefreshOutcome::UnconfiguredFeed => {
            if !cache_channel_matches(&cache, &ch) {
                cache = UpdateCheckCache::default();
            }
            cache.channel = Some(ch);
            if cache.checked_at.is_none() && cache.last_success_at.is_some() {
                cache.checked_at = cache.last_success_at.clone();
            }
            cache.last_error_at = Some(now_iso());
            cache.error = Some(UNCONFIGURED_UPDATE_FEED_ERROR.to_string());
        }
    }
    write_update_check_cache(data_dir, &cache);
    cache
}

fn effective_update_channel() -> String {
    std::env::var("AFDESK_UPDATE_CHANNEL")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "stable".to_string())
}

fn current_update_host_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "unknown"
    }
}

fn is_valid_semver_ident(seg: &str) -> bool {
    !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn parse_strict_semver(raw: &str) -> Option<([u64; 3], Vec<String>)> {
    let trimmed = raw.trim();
    let without_prefix = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if without_prefix.is_empty() || without_prefix.len() > 128 {
        return None;
    }
    let (main, build) = match without_prefix.split_once('+') {
        Some((m, b)) => (m, Some(b)),
        None => (without_prefix, None),
    };
    if let Some(build_meta) = build
        && (build_meta.is_empty() || !build_meta.split('.').all(is_valid_semver_ident))
    {
        return None;
    }
    let (core, pre) = match main.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (main, None),
    };
    let core_parts: Vec<&str> = core.split('.').collect();
    if !(2..=3).contains(&core_parts.len()) {
        return None;
    }
    let mut nums = [0u64; 3];
    for (idx, seg) in core_parts.into_iter().enumerate() {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        nums[idx] = seg.parse::<u64>().ok()?;
    }
    let pre_parts = match pre {
        Some(raw_pre) => {
            if raw_pre.is_empty() {
                return None;
            }
            let parts: Vec<String> = raw_pre.split('.').map(ToString::to_string).collect();
            if !parts.iter().all(|p| is_valid_semver_ident(p)) {
                return None;
            }
            parts
        }
        None => Vec::new(),
    };
    Some((nums, pre_parts))
}

fn effective_update_mode(settings: &Value) -> &'static str {
    let updates = settings.get("updates").and_then(Value::as_object);
    if let Some(mode) = updates
        .and_then(|u| u.get("mode"))
        .and_then(Value::as_str)
        .map(str::trim)
    {
        return match mode.to_ascii_lowercase().as_str() {
            "off" => "off",
            "auto" => "auto",
            _ => "notify",
        };
    }
    if updates
        .and_then(|u| u.get("check"))
        .and_then(Value::as_bool)
        == Some(false)
    {
        return "off";
    }
    "notify"
}

fn env_disables_update_check() -> bool {
    ["AFDESK_UPDATE_CHECK", "CODEDEN_UPDATE_CHECK"]
        .into_iter()
        .any(|var| std::env::var(var).ok().is_some_and(|val| val.trim() == "0"))
}

fn detect_install_source() -> &'static str {
    if let Ok(raw) = std::env::var("AFDESK_INSTALL_SOURCE") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "desktop" => return "desktop",
            "packaged" => return "packaged",
            "source" => return "source",
            _ => {}
        }
    }
    "source"
}

fn read_update_check_cache(data_dir: &Path) -> UpdateCheckCache {
    let file = data_dir.join(UPDATE_CHECK_CACHE_FILE_NAME);
    match fs::read_to_string(&file) {
        Ok(raw) => serde_json::from_str::<UpdateCheckCache>(&raw).unwrap_or_default(),
        Err(_) => UpdateCheckCache::default(),
    }
}

fn write_update_check_cache(data_dir: &Path, cache: &UpdateCheckCache) {
    if let Ok(encoded) = serde_json::to_vec_pretty(cache) {
        let _ = write_private_json_file(data_dir, UPDATE_CHECK_CACHE_FILE_NAME, &encoded);
    }
}

fn compare_parsed_semver(
    a: &([u64; 3], Vec<String>),
    b: &([u64; 3], Vec<String>),
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (ax, apre) = a;
    let (bx, bpre) = b;
    for i in 0..3 {
        match ax[i].cmp(&bx[i]) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    match (apre.is_empty(), bpre.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for i in 0..apre.len().max(bpre.len()) {
                match (apre.get(i), bpre.get(i)) {
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(x), Some(y)) => {
                        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                            (Ok(xn), Ok(yn)) => xn.cmp(&yn),
                            (Ok(_), Err(_)) => Ordering::Less,
                            (Err(_), Ok(_)) => Ordering::Greater,
                            (Err(_), Err(_)) => x.cmp(y),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    (None, None) => break,
                }
            }
            Ordering::Equal
        }
    }
}

pub(crate) fn compare_versions(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    let left = parse_strict_semver(a)?;
    let right = parse_strict_semver(b)?;
    Some(compare_parsed_semver(&left, &right))
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    compare_versions(latest, current) == Some(std::cmp::Ordering::Greater)
}

fn feed_platform_matches(feed_platform: &str, host_platform: &str) -> bool {
    let normalized = feed_platform.trim().to_ascii_lowercase();
    if matches!(normalized.as_str(), "all" | "any") {
        return true;
    }
    match host_platform {
        "macos" => matches!(normalized.as_str(), "macos" | "darwin" | "mac" | "desktop"),
        "linux" => matches!(normalized.as_str(), "linux" | "server"),
        "windows" => matches!(normalized.as_str(), "windows" | "win32"),
        _ => false,
    }
}

fn strip_single_v_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
}

fn first_non_empty_str<'a>(payload: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        payload
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn is_loopback_update_feed_host(host: &str) -> bool {
    let bare = host.trim().trim_matches(['[', ']']);
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

fn validate_remote_update_payload(
    payload: &Value,
    expected_channel: &str,
    host_platform: &str,
) -> Result<(String, Vec<Value>), String> {
    if let Some(product) = first_non_empty_str(payload, &["product"])
        && !matches!(
            product.to_ascii_lowercase().as_str(),
            "agentflow-desk" | "agentflow" | "codeden"
        )
    {
        return Err("업데이트 피드의 제품 대상이 일치하지 않습니다".to_string());
    }

    if let Some(platform) = first_non_empty_str(payload, &["platform", "targetPlatform", "os"])
        && !feed_platform_matches(platform, host_platform)
    {
        return Err("업데이트 피드의 플랫폼 대상이 현재 환경과 일치하지 않습니다".to_string());
    }

    if let Some(channel) = first_non_empty_str(payload, &["channel"])
        && !channel.eq_ignore_ascii_case(expected_channel)
    {
        return Err("업데이트 피드의 채널이 현재 설정과 일치하지 않습니다".to_string());
    }

    let rollout_blocked = payload.get("available").and_then(Value::as_bool) == Some(false)
        || payload.get("rolloutAvailable").and_then(Value::as_bool) == Some(false)
        || payload.get("eligible").and_then(Value::as_bool) == Some(false)
        || payload
            .get("rolloutPercent")
            .and_then(Value::as_f64)
            .is_some_and(|pct| pct <= 0.0)
        || payload
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|st| {
                matches!(
                    st.to_ascii_lowercase().as_str(),
                    "not_rolled_out" | "unavailable" | "staged_pending"
                )
            });
    if rollout_blocked {
        return Err("이 기기 또는 배포 대상에 아직 배포되지 않았습니다".to_string());
    }

    let raw_version = first_non_empty_str(payload, &["latest", "version", "tag_name"])
        .ok_or_else(|| "업데이트 응답에 version 필드가 없습니다".to_string())?;
    if parse_strict_semver(raw_version).is_none() {
        return Err("업데이트 응답의 버전 형식이 올바르지 않습니다".to_string());
    }
    let latest = strip_single_v_prefix(raw_version).to_string();
    let notes = payload
        .get("notes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok((latest, notes))
}

async fn fetch_remote_update_check_for(
    feed_url: &str,
    expected_channel: &str,
    host_platform: &str,
) -> Result<UpdateCheckCache, String> {
    let parsed =
        Url::parse(feed_url).map_err(|_| "올바르지 않은 업데이트 피드 URL입니다".to_string())?;
    if parsed.scheme() != "http" {
        return Err(
            "현재 빌드에서는 HTTP 로컬/테스트 업데이트 피드만 조회할 수 있습니다".to_string(),
        );
    }
    let Some(host) = parsed.host_str() else {
        return Err("업데이트 피드 호스트가 비어 있습니다".to_string());
    };
    if !is_loopback_update_feed_host(host) {
        return Err(
            "현재 빌드에서는 루프백(localhost/127.0.0.1/::1) HTTP 업데이트 피드만 조회할 수 있습니다"
                .to_string(),
        );
    }
    let Some(port) = parsed.port_or_known_default() else {
        return Err("업데이트 피드 포트를 확인할 수 없습니다".to_string());
    };
    let host_owned = host.trim_matches(['[', ']']).to_string();
    let host_header = if parsed.port().is_some() {
        format!("{host}:{port}")
    } else {
        host.to_string()
    };
    let target_uri = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };

    let bytes = tokio::time::timeout(HTTP_PROBE_TIMEOUT, async {
        let stream = TcpStream::connect((host_owned.as_str(), port))
            .await
            .map_err(|err| format!("업데이트 서버 연결 실패: {err}"))?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|err| format!("업데이트 핸드셰이크 실패: {err}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method(Method::GET)
            .uri(if target_uri.is_empty() {
                "/"
            } else {
                target_uri.as_str()
            })
            .header(HOST, &host_header)
            .body(Full::new(Bytes::new()))
            .map_err(|err| format!("업데이트 요청 생성 실패: {err}"))?;
        let resp = sender
            .send_request(req)
            .await
            .map_err(|err| format!("업데이트 응답 실패: {err}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "업데이트 피드 오류 (HTTP {})",
                resp.status().as_u16()
            ));
        }
        let limited = http_body_util::Limited::new(resp.into_body(), MAX_UPDATE_CHECK_BODY_BYTES);
        let body = limited
            .collect()
            .await
            .map_err(|_| "업데이트 응답 크기가 제한을 초과하거나 읽기에 실패했습니다".to_string())?
            .to_bytes();
        Ok::<Bytes, String>(body)
    })
    .await
    .map_err(|_| "업데이트 확인 시간이 초과되었습니다".to_string())??;

    let payload: Value =
        serde_json::from_slice(&bytes).map_err(|_| "업데이트 응답 JSON 구문 오류".to_string())?;
    let (latest, notes) =
        validate_remote_update_payload(&payload, expected_channel, host_platform)?;
    let checked = now_iso();

    Ok(UpdateCheckCache {
        latest: Some(latest),
        channel: Some(expected_channel.trim().to_ascii_lowercase()),
        checked_at: Some(checked.clone()),
        last_success_at: Some(checked),
        last_error_at: None,
        error: None,
        notes,
    })
}

fn cache_channel_matches(cache: &UpdateCheckCache, expected_channel: &str) -> bool {
    match cache
        .channel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(cached) => cached.eq_ignore_ascii_case(expected_channel),
        None => expected_channel.eq_ignore_ascii_case("stable"),
    }
}

#[cfg(test)]
async fn fetch_remote_update_check(feed_url: &str) -> Result<UpdateCheckCache, String> {
    fetch_remote_update_check_for(
        feed_url,
        &effective_update_channel(),
        current_update_host_platform(),
    )
    .await
}

async fn refresh_update_check_cache(
    data_dir: &Path,
    feed_url: Option<&str>,
    expected_channel: &str,
    host_platform: &str,
) -> UpdateCheckCache {
    let seq = begin_update_refresh(data_dir);
    let outcome = match feed_url {
        Some(url) => {
            match fetch_remote_update_check_for(url, expected_channel, host_platform).await {
                Ok(fresh) => UpdateRefreshOutcome::Success(fresh),
                Err(err) => UpdateRefreshOutcome::Failure(err),
            }
        }
        None => UpdateRefreshOutcome::UnconfiguredFeed,
    };
    commit_update_refresh(data_dir, seq, expected_channel, outcome)
}

fn is_readonly_mobile_actor(actor: &str) -> bool {
    actor == "mobile:readonly" || actor.starts_with("mobile:readonly:")
}

async fn handle_get_updates(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let refresh = q
        .get("refresh")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if refresh && is_readonly_mobile_actor(ctx.actor) {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile session cannot trigger update refresh.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let settings = read_settings_json(ctx.data_dir);
    let mode = effective_update_mode(&settings);
    let enabled = mode != "off" && !env_disables_update_check();
    let source = detect_install_source();

    let expected_channel = effective_update_channel();
    let feed_url = configured_update_feed_url();
    let feed_configured = feed_url.is_some();
    let cache = if refresh && enabled {
        refresh_update_check_cache(
            ctx.data_dir,
            feed_url.as_deref(),
            &expected_channel,
            current_update_host_platform(),
        )
        .await
    } else {
        read_update_check_cache(ctx.data_dir)
    };

    let channel_matches = cache_channel_matches(&cache, &expected_channel);
    let visible_latest = if enabled && channel_matches {
        cache.latest
    } else {
        None
    };
    let visible_checked_at = if channel_matches {
        cache.checked_at
    } else {
        None
    };
    let visible_error = if enabled && channel_matches {
        cache.error.or_else(|| {
            (!feed_configured && visible_latest.is_some())
                .then(|| UNCONFIGURED_UPDATE_FEED_ERROR.to_string())
        })
    } else {
        None
    };
    let update_available = enabled
        && feed_configured
        && channel_matches
        && visible_error.is_none()
        && visible_latest
            .as_deref()
            .is_some_and(|latest| is_newer_version(latest, ctx.version));
    let command = if source == "packaged" {
        "npm i -g agentflow-desk@latest"
    } else {
        "git pull && cargo build --release --manifest-path server-rs/Cargo.toml"
    };
    let restart_command = if source == "source" {
        ""
    } else {
        "agentflow-desk"
    };

    let cli_update_summary = ctx.state.provider_update.cached_cli_update_summary();
    let payload = json!({
        "current": ctx.version,
        "currentVersion": ctx.version,
        "latest": visible_latest,
        "updateAvailable": update_available,
        "available": update_available,
        "enabled": enabled,
        "mode": mode,
        "checkedAt": visible_checked_at,
        "error": visible_error,
        "command": command,
        "source": source,
        "state": "idle",
        "target": Value::Null,
        "progress": Value::Null,
        "installError": Value::Null,
        "canRestart": false,
        "restartCommand": restart_command,
        "installed": [],
        "rollbackTo": Value::Null,
        "canRollback": false,
        "warning": Value::Null,
        "cliUpdateSummary": cli_update_summary,
        "checkConfigured": feed_configured,
    });

    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

fn read_changelog_text_bounded(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_CHANGELOG_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn extract_changelog_section(markdown: &str, version: &str) -> Option<String> {
    let clean = strip_single_v_prefix(version);
    let mut capturing = false;
    let mut section = Vec::new();
    let mut first_section = Vec::new();
    let mut capturing_first = false;

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            if capturing {
                break;
            }
            if capturing_first {
                capturing_first = false;
            }
            let heading = trimmed.trim_start_matches('#').trim();
            let normalized = strip_single_v_prefix(
                heading
                    .trim_start_matches('[')
                    .split([']', ' ', '('])
                    .next()
                    .unwrap_or(""),
            );
            if !clean.is_empty() && normalized == clean {
                capturing = true;
                continue;
            }
            if first_section.is_empty() {
                capturing_first = true;
                continue;
            }
        } else if capturing {
            section.push(line);
        } else if capturing_first {
            first_section.push(line);
        }
    }

    let chosen = if !clean.is_empty() {
        section
    } else {
        first_section
    };
    let text = chosen.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn normalize_update_notes_version(raw: &str) -> Option<String> {
    let trimmed = strip_single_v_prefix(raw);
    if trimmed.is_empty()
        || trimmed.len() > 64
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn extract_markdown_bullets(body: &str) -> Vec<Value> {
    body.lines()
        .map(str::trim)
        .filter_map(|line| {
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| Value::String(item.to_string()))
        })
        .collect()
}

fn handle_get_update_notes(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let version = if let Some(raw_ver) = q.get("version").map(String::as_str) {
        let Some(valid) = normalize_update_notes_version(raw_ver) else {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_version",
                "올바르지 않은 버전 형식입니다",
                ctx.csp_host,
                ctx.skip_csp,
            );
        };
        valid
    } else {
        normalize_update_notes_version(ctx.version)
            .unwrap_or_else(|| ctx.version.trim().to_string())
    };
    let url = format!("https://github.com/chonamdoo/agentflow-desk/releases/tag/v{version}");

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_path) = std::env::var("AFDESK_CHANGELOG_PATH") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed));
        }
    }
    candidates.push(ctx.data_dir.join("CHANGELOG.md"));
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("CHANGELOG.md"));
        candidates.push(cwd.join("docs/CHANGELOG.md"));
    }

    let body = candidates
        .iter()
        .find_map(|path| read_changelog_text_bounded(path))
        .and_then(|md| extract_changelog_section(&md, &version));

    let cache = read_update_check_cache(ctx.data_dir);
    let notes = if let Some(ref text) = body {
        let bullets = extract_markdown_bullets(text);
        if bullets.is_empty() {
            vec![Value::String(text.clone())]
        } else {
            bullets
        }
    } else if cache_channel_matches(&cache, &effective_update_channel())
        && cache.latest.as_deref() == Some(version.as_str())
    {
        cache.notes
    } else {
        Vec::new()
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "version": version,
            "body": body,
            "url": url,
            "notes": notes,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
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

const HTTP_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

struct AccountStatusContext {
    secrets_map: BTreeMap<String, String>,
    direct_ready: HashSet<String>,
    probes_map: BTreeMap<String, AccountProbeSnapshot>,
    windows_by_account: HashMap<String, Vec<RateLimitWindowRecord>>,
    pub window_meta: HashMap<(String, String, String), crate::quota_summary::WindowScopeMeta>,
    usage_snapshots: HashMap<String, crate::account_auth_runtime::UsagePolicySnapshot>,
    account_generations: HashMap<String, (String, i64)>,
}

impl AccountStatusContext {
    fn with_secrets_and_probes(data_dir: &Path, secrets_map: BTreeMap<String, String>) -> Self {
        Self {
            secrets_map,
            direct_ready: HashSet::new(),
            probes_map: read_probes_map(data_dir),
            windows_by_account: HashMap::new(),
            window_meta: HashMap::new(),
            usage_snapshots: HashMap::new(),
            account_generations: HashMap::new(),
        }
    }
}

async fn load_account_status_context(ctx: &Batch2Context<'_>) -> AccountStatusContext {
    let secrets = read_secrets_map(ctx.data_dir);
    load_account_status_context_with_secrets(ctx, secrets).await
}

async fn load_account_status_context_with_secrets(
    ctx: &Batch2Context<'_>,
    secrets_map: BTreeMap<String, String>,
) -> AccountStatusContext {
    build_account_status_context(ctx, secrets_map, None).await
}

async fn load_account_status_context_with_ready(
    ctx: &Batch2Context<'_>,
    direct_ready: HashSet<String>,
) -> AccountStatusContext {
    let secrets = read_secrets_map(ctx.data_dir);
    build_account_status_context(ctx, secrets, Some(direct_ready)).await
}

async fn build_account_status_context(
    ctx: &Batch2Context<'_>,
    secrets_map: BTreeMap<String, String>,
    direct_ready: Option<HashSet<String>>,
) -> AccountStatusContext {
    let probes_map = read_probes_map(ctx.data_dir);
    let (windows, window_meta, account_generations) = run_db(ctx.db, |db| {
        let windows = db.usage_limits()?.windows;
        let (meta, gens) = crate::quota_summary::load_active_window_meta_and_generations(db)?;
        Ok((windows, meta, gens))
    })
    .await
    .unwrap_or_default();
    let mut windows_by_account: HashMap<String, Vec<RateLimitWindowRecord>> = HashMap::new();
    let disabled = read_disabled_providers(ctx.data_dir);
    let now = chrono::Utc::now();
    for win in windows {
        let Some(scope) = crate::quota_summary::window_meta_lookup(&window_meta, &win) else {
            continue;
        };
        if !crate::quota_summary::window_is_current(&win, scope, now)
            || is_provider_disabled(&win.provider, &disabled)
            || (!account_generations.contains_key(&win.account_id)
                && SupportedProvider::from_id(&win.provider).is_ok_and(|provider| {
                    ctx.state
                        .setup_status_cache
                        .cached_host_provider_ready(provider)
                        == Some(false)
                        || !ctx
                            .state
                            .setup_status_cache
                            .host_observation_current(provider, &win.observed_at)
                }))
        {
            continue;
        }
        windows_by_account
            .entry(win.account_id.clone())
            .or_default()
            .push(win);
    }
    let mut usage_snapshots = HashMap::new();
    for (account_id, (provider, auth_gen)) in &account_generations {
        if let Some(snap) = crate::quota_summary::peek_usage_snapshot(
            &ctx.state.usage_cache,
            ctx.data_dir,
            provider,
            account_id,
            *auth_gen,
            probes_map.get(account_id).and_then(|p| p.bound_org.clone()),
        ) {
            usage_snapshots.insert(account_id.clone(), snap);
        }
    }
    for provider in SupportedProvider::ALL {
        for account_id in [
            format!("default:{}", provider.id()),
            format!("host:{}", provider.id()),
        ] {
            if !account_generations.contains_key(&account_id)
                && let Some(snap) = crate::quota_summary::peek_usage_snapshot(
                    &ctx.state.usage_cache,
                    ctx.data_dir,
                    provider.id(),
                    &account_id,
                    0,
                    probes_map
                        .get(&account_id)
                        .and_then(|p| p.bound_org.clone()),
                )
            {
                usage_snapshots.insert(account_id, snap);
            }
        }
    }
    let direct_ready = match direct_ready {
        Some(ready) => ready,
        None => direct_api::ready_account_ids(ctx).await,
    };
    AccountStatusContext {
        secrets_map,
        direct_ready,
        probes_map,
        windows_by_account,
        window_meta,
        usage_snapshots,
        account_generations,
    }
}

fn clear_probe_bound_identity(data_dir: &Path, account_id: &str, auth_generation: i64) {
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_probes_map(data_dir);
    if let Some(entry) = map.get_mut(account_id) {
        entry.auth_generation = Some(auth_generation);
        entry.bound_subject = None;
        entry.bound_org = None;
        entry.identity_subject = None;
        entry.identity_org = None;
        entry.account_email = None;
        entry.verification_state = Some("needs_login".to_string());
        entry.auth_state = "needs_login".to_string();
        if let Ok(encoded) = serde_json::to_vec_pretty(&map) {
            let _ = write_private_json_file(data_dir, PROBE_CACHE_FILE_NAME, &encoded);
        }
    }
}

fn remove_probe_entry(data_dir: &Path, account_id: &str) {
    remove_probe_entry_for_provider(data_dir, account_id, None);
}

fn remove_probe_entry_for_provider(
    data_dir: &Path,
    account_id: &str,
    provider: Option<SupportedProvider>,
) {
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_probes_map(data_dir);
    if map.remove(account_id).is_some()
        && let Ok(encoded) = serde_json::to_vec_pretty(&map)
    {
        let _ = write_private_json_file(data_dir, PROBE_CACHE_FILE_NAME, &encoded);
    }
    if let Some(p) = provider {
        p.clear_account_state(data_dir, account_id);
    }
}

async fn probe_subscription_cli_account(
    provider: SupportedProvider,
    account: &Value,
    data_dir: &Path,
    env: &SetupProbeEnv,
) -> AccountProbeSnapshot {
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let auth_generation = account
        .get("authGeneration")
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let profile_dir = match ensure_isolated_profile_dir(data_dir, account) {
        Ok(dir) => dir,
        Err(ProfileDirError::Invalid(m) | ProfileDirError::Io(m)) => {
            return AccountProbeSnapshot::error(redact_sensitive_text(&m));
        }
    };
    if provider.account_capabilities().identity_verification {
        let probe_ctx = crate::providers::AccountIdentityProbeContext {
            data_dir,
            account_id,
            account,
            profile_dir: profile_dir.as_deref(),
            auth_generation,
            probe_env: env,
        };
        let outcome = provider.probe_account_identity(&probe_ctx).await;
        if let Some(snapshot) = outcome.snapshot {
            return snapshot;
        }
        let auth_state = match outcome.verification_state {
            crate::account_auth_runtime::AccountVerificationState::Verified => "ready",
            crate::account_auth_runtime::AccountVerificationState::NeedsLogin => "needs_login",
            crate::account_auth_runtime::AccountVerificationState::Unsupported => "unknown",
            crate::account_auth_runtime::AccountVerificationState::Unverified => "error",
        };
        return AccountProbeSnapshot {
            auth_state: auth_state.to_string(),
            account_email: outcome.identity_subject.clone(),
            login_expires_at: None,
            last_checked_at: now_iso(),
            error_message: outcome.error_message,
            quota_status: None,
            verification_state: Some(outcome.verification_state.as_str().to_string()),
            isolation_status: Some(outcome.isolation_status.as_str().to_string()),
            identity_source: Some(outcome.identity_source.as_str().to_string()),
            identity_subject: outcome.identity_subject,
            identity_org: outcome.identity_org,
            bound_subject: None,
            bound_org: None,
            auth_generation: Some(auth_generation),
            failure_class: outcome.failure_class.map(|c| c.as_str().to_string()),
            recheck_attempt: None,
            next_retry_at: None,
        };
    }
    let desc = provider.descriptor();
    if find_executable(desc.binary_name, env).is_none() {
        return AccountProbeSnapshot::not_connected(Some(format!(
            "{} CLI가 설치되지 않았습니다",
            desc.display_name
        )));
    }

    if let Some(outcome) =
        try_probe_provider_subscription_account(provider, account, data_dir, env, None, false).await
    {
        return outcome.snapshot;
    }

    AccountProbeSnapshot {
        auth_state: "unknown".to_string(),
        last_checked_at: now_iso(),
        quota_status: Some("manual_only".to_string()),
        verification_state: Some("unverified".to_string()),
        isolation_status: Some("host_shared".to_string()),
        identity_source: Some("none".to_string()),
        ..AccountProbeSnapshot::default()
    }
}

async fn try_probe_provider_subscription_account(
    provider: SupportedProvider,
    account: &Value,
    data_dir: &Path,
    env: &SetupProbeEnv,
    quota_status: Option<&str>,
    refresh_token: bool,
) -> Option<crate::providers::RouteSubscriptionProbeOutcome> {
    let isolated = account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    let profile_dir = if isolated {
        match ensure_isolated_profile_dir(data_dir, account) {
            Ok(Some(dir)) => Some(dir),
            Ok(None) => {
                return Some(crate::providers::RouteSubscriptionProbeOutcome {
                    snapshot: AccountProbeSnapshot::error(
                        "격리된 프로필 경로가 누락되었습니다".to_string(),
                    ),
                    should_persist: true,
                });
            }
            Err(ProfileDirError::Invalid(m) | ProfileDirError::Io(m)) => {
                return Some(crate::providers::RouteSubscriptionProbeOutcome {
                    snapshot: AccountProbeSnapshot::error(redact_sensitive_text(&m)),
                    should_persist: true,
                });
            }
        }
    } else {
        None
    };
    let prev_map = read_probes_map(data_dir);
    let prev_snap = account
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| prev_map.get(id));
    provider
        .probe_subscription_account_for_route(&crate::providers::RouteSubscriptionProbeInput {
            account,
            data_dir,
            env,
            profile_dir: profile_dir.as_deref(),
            previous_snapshot: prev_snap,
            quota_status,
            refresh_token,
        })
        .await
}

fn default_endpoint_for_provider(provider_kind: &str) -> Option<&'static str> {
    match provider_kind.trim().to_ascii_lowercase().as_str() {
        "ollama" => Some("http://127.0.0.1:11434"),
        "lmstudio" => Some("http://127.0.0.1:1234"),
        _ => None,
    }
}

fn build_endpoint_probe_path(provider_kind: &str, url: &Url) -> String {
    let base = url.path().trim_end_matches('/');
    if provider_kind.trim().eq_ignore_ascii_case("ollama") && !base.ends_with("/v1") {
        format!("{base}/api/tags")
    } else if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    }
}

fn escape_curl_probe_config_value(raw: &str) -> Result<String, &'static str> {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => return Err("control_char_forbidden"),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

#[cfg(any(test, feature = "test-support"))]
pub async fn probe_http_endpoint_auth_state(
    provider_kind: &str,
    auth_mode: &str,
    raw_endpoint: Option<&str>,
    api_key: Option<&str>,
) -> (String, Option<String>) {
    let snap = probe_http_endpoint_account(provider_kind, auth_mode, raw_endpoint, api_key).await;
    (snap.auth_state, snap.error_message)
}

pub(crate) async fn probe_http_endpoint_account(
    provider_kind: &str,
    auth_mode: &str,
    raw_endpoint: Option<&str>,
    api_key: Option<&str>,
) -> AccountProbeSnapshot {
    let Some(endpoint) = raw_endpoint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| default_endpoint_for_provider(provider_kind))
    else {
        return AccountProbeSnapshot::error("엔드포인트 URL이 설정되지 않았습니다".to_string());
    };
    let Ok(url) = Url::parse(endpoint) else {
        return AccountProbeSnapshot::error("올바르지 않은 엔드포인트 URL입니다".to_string());
    };
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return AccountProbeSnapshot::error("http 또는 https 엔드포인트만 지원합니다".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return AccountProbeSnapshot::error(
            "엔드포인트 URL에 사용자 정보(userinfo)를 포함할 수 없습니다".to_string(),
        );
    }
    let Some(host) = url.host_str() else {
        return AccountProbeSnapshot::error("엔드포인트 호스트가 비어 있습니다".to_string());
    };
    let Some(port) = url.port_or_known_default() else {
        return AccountProbeSnapshot::error("엔드포인트 포트를 확인할 수 없습니다".to_string());
    };
    let host_owned = host.trim_matches(['[', ']']).to_string();
    let key_owned = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if let Some(ref key) = key_owned
        && key.chars().any(char::is_control)
    {
        return AccountProbeSnapshot::error(
            "API 키에 제어 문자나 개행을 포함할 수 없습니다".to_string(),
        );
    }

    if auth_mode == "api_key" && key_owned.is_none() {
        return AccountProbeSnapshot {
            auth_state: "missing_key".to_string(),
            last_checked_at: now_iso(),
            error_message: Some("API 키가 설정되지 않았습니다".to_string()),
            quota_status: None,
            verification_state: Some("needs_login".to_string()),
            ..AccountProbeSnapshot::default()
        };
    }

    if crate::providers::contract::validate_http_endpoint_credential_policy(
        provider_kind,
        scheme,
        &host_owned,
        key_owned.is_some(),
    )
    .is_err()
    {
        return AccountProbeSnapshot::error(
            "원격 HTTP 엔드포인트에는 인증 정보를 평문 전송할 수 없습니다. HTTPS를 사용하세요"
                .to_string(),
        );
    }

    let target_path = build_endpoint_probe_path(provider_kind, &url);
    if scheme == "https" {
        let mut probe_url = url.clone();
        probe_url.set_path(&target_path);
        probe_url.set_query(None);
        probe_url.set_fragment(None);
        let Ok(escaped_url) = escape_curl_probe_config_value(probe_url.as_str()) else {
            return AccountProbeSnapshot::error("올바르지 않은 엔드포인트 URL입니다".to_string());
        };
        let mut curl_cfg = format!("url = {escaped_url}\n");
        if let Some(ref key) = key_owned {
            let header_val = format!("Authorization: Bearer {key}");
            let Ok(escaped_header) = escape_curl_probe_config_value(&header_val) else {
                return AccountProbeSnapshot::error(
                    "API 키에 제어 문자나 개행을 포함할 수 없습니다".to_string(),
                );
            };
            curl_cfg.push_str("header = ");
            curl_cfg.push_str(&escaped_header);
            curl_cfg.push('\n');
        }
        let curl_cfg = crate::vault::Zeroizing::new(curl_cfg);
        let probe_res = tokio::time::timeout(HTTP_PROBE_TIMEOUT, async {
            let mut cmd = tokio::process::Command::new("curl");
            cmd.env_clear();
            for env_key in [
                "PATH",
                "SYSTEMROOT",
                "SSL_CERT_FILE",
                "SSL_CERT_DIR",
                "CURL_CA_BUNDLE",
            ] {
                if let Some(val) = std::env::var_os(env_key) {
                    cmd.env(env_key, val);
                }
            }
            crate::vault::scrub_child_command_env(&mut cmd);
            cmd.env_remove(crate::config::TOKEN_ENV_VAR);
            cmd.args([
                "-q",
                "--silent",
                "--show-error",
                "--max-time",
                "3",
                "--proto",
                "=https",
                "--max-redirs",
                "0",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                "-K",
                "-",
            ]);
            cmd.stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("HTTPS 프로브 실행 실패: {err}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                use tokio::io::AsyncWriteExt;
                stdin
                    .write_all(curl_cfg.as_bytes())
                    .await
                    .map_err(|err| format!("HTTPS 프로브 설정 전달 실패: {err}"))?;
                let _ = stdin.shutdown().await;
            }
            let out = child
                .wait_with_output()
                .await
                .map_err(|err| format!("HTTPS 프로브 응답 실패: {err}"))?;
            let code_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let code = code_str.parse::<u16>().unwrap_or(0);
            if !out.status.success() || code == 0 {
                let err_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if err_msg.is_empty() {
                    "HTTPS 엔드포인트 검증에 실패했습니다".to_string()
                } else {
                    format!("HTTPS 엔드포인트 검증 실패: {err_msg}")
                });
            }
            StatusCode::from_u16(code).map_err(|_| format!("잘못된 HTTP 상태 코드: {code}"))
        })
        .await;
        return match probe_res {
            Ok(Ok(status)) if status.is_success() => AccountProbeSnapshot::ready(None),
            Ok(Ok(status))
                if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN =>
            {
                if auth_mode == "api_key" {
                    AccountProbeSnapshot::error(format!(
                        "엔드포인트 인증 실패 (HTTP {})",
                        status.as_u16()
                    ))
                } else {
                    AccountProbeSnapshot::needs_login(
                        None,
                        None,
                        format!("엔드포인트 인증이 필요합니다 (HTTP {})", status.as_u16()),
                    )
                }
            }
            Ok(Ok(status)) => AccountProbeSnapshot::error(format!(
                "엔드포인트 응답 오류 (HTTP {})",
                status.as_u16()
            )),
            Ok(Err(msg)) => AccountProbeSnapshot::error(redact_sensitive_text(&msg)),
            Err(_) => {
                AccountProbeSnapshot::error("엔드포인트 연결 시간이 초과되었습니다".to_string())
            }
        };
    }

    let host_header = if url.port().is_some() {
        format!("{host}:{port}")
    } else {
        host.to_string()
    };

    let probe_res = tokio::time::timeout(HTTP_PROBE_TIMEOUT, async {
        let stream = TcpStream::connect((host_owned.as_str(), port))
            .await
            .map_err(|err| format!("엔드포인트 연결 실패: {err}"))?;
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|err| format!("엔드포인트 연결 실패: {err}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut builder = Request::builder()
            .method(Method::GET)
            .uri(&target_path)
            .header(HOST, &host_header);
        if let Some(ref key) = key_owned {
            builder = builder.header(AUTHORIZATION, format!("Bearer {key}"));
        }
        let req = builder
            .body(Full::new(Bytes::new()))
            .map_err(|err| format!("요청 생성 실패: {err}"))?;
        let resp = sender
            .send_request(req)
            .await
            .map_err(|err| format!("엔드포인트 응답 실패: {err}"))?;
        Ok::<StatusCode, String>(resp.status())
    })
    .await;

    match probe_res {
        Ok(Ok(status)) if status.is_success() => AccountProbeSnapshot::ready(None),
        Ok(Ok(status)) if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN => {
            if auth_mode == "api_key" {
                AccountProbeSnapshot::error(format!(
                    "엔드포인트 인증 실패 (HTTP {})",
                    status.as_u16()
                ))
            } else {
                AccountProbeSnapshot::needs_login(
                    None,
                    None,
                    format!("엔드포인트 인증이 필요합니다 (HTTP {})", status.as_u16()),
                )
            }
        }
        Ok(Ok(status)) => {
            AccountProbeSnapshot::error(format!("엔드포인트 응답 오류 (HTTP {})", status.as_u16()))
        }
        Ok(Err(msg)) => AccountProbeSnapshot::error(redact_sensitive_text(&msg)),
        Err(_) => AccountProbeSnapshot::error("엔드포인트 연결 시간이 초과되었습니다".to_string()),
    }
}

async fn probe_api_key_account(
    account: &Value,
    secrets_map: &BTreeMap<String, String>,
) -> AccountProbeSnapshot {
    let key_value = account_vault_secret_key(account)
        .and_then(|k| secrets_map.get(k))
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(secret) = key_value else {
        return AccountProbeSnapshot {
            auth_state: "missing_key".to_string(),
            last_checked_at: now_iso(),
            error_message: Some("API 키가 설정되지 않았습니다".to_string()),
            quota_status: None,
            verification_state: Some("needs_login".to_string()),
            ..AccountProbeSnapshot::default()
        };
    };
    let endpoint = account
        .get("endpointUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let kind = account
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or("");
    if endpoint.is_some() || default_endpoint_for_provider(kind).is_some() {
        return probe_http_endpoint_account(kind, "api_key", endpoint, Some(secret)).await;
    }
    AccountProbeSnapshot::ready(None)
}

async fn probe_non_quota_account(
    account: &Value,
    data_dir: &Path,
    secrets_map: &BTreeMap<String, String>,
    env: &SetupProbeEnv,
) -> (AccountProbeSnapshot, bool) {
    if account.get("enabled").and_then(Value::as_bool) != Some(true)
        || !account["archivedAt"].is_null()
    {
        return (AccountProbeSnapshot::not_connected(None), false);
    }
    let auth_mode = account
        .get("authMode")
        .and_then(Value::as_str)
        .unwrap_or("subscription_cli");
    if auth_mode == "api_key" {
        let snap = probe_api_key_account(account, secrets_map).await;
        let ok = snap.probe_ok();
        return (snap, ok);
    }
    let kind = account
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or("");
    let endpoint = account.get("endpointUrl").and_then(Value::as_str);
    if auth_mode == "local_none"
        || default_endpoint_for_provider(kind).is_some()
        || kind.trim().eq_ignore_ascii_case("openai_compat")
    {
        let snap = probe_http_endpoint_account(kind, auth_mode, endpoint, None).await;
        let ok = snap.probe_ok();
        return (snap, ok);
    }
    if let Ok(provider) = SupportedProvider::from_id(kind) {
        let snap = probe_subscription_cli_account(provider, account, data_dir, env).await;
        let ok = snap.probe_ok();
        return (snap, ok);
    }
    let snap = AccountProbeSnapshot {
        auth_state: "unknown".to_string(),
        last_checked_at: now_iso(),
        error_message: Some("자동 상태 점검을 지원하지 않는 프로바이더입니다".to_string()),
        quota_status: None,
        verification_state: Some("unsupported".to_string()),
        ..AccountProbeSnapshot::default()
    };
    (snap, true)
}

fn infer_account_auth_state(account: &Value, status_ctx: &AccountStatusContext) -> &'static str {
    let enabled = account
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auth_mode = account
        .get("authMode")
        .and_then(Value::as_str)
        .unwrap_or("subscription_cli");
    if auth_mode == "api_key" {
        let has_key = match direct_api::key_ready(account, &status_ctx.direct_ready) {
            Some(ready) => ready,
            None => account_vault_secret_key(account)
                .and_then(|k| status_ctx.secrets_map.get(k))
                .is_some_and(|v| !v.trim().is_empty()),
        };
        return if has_key { "ready" } else { "missing_key" };
    }
    if !enabled {
        return "not_connected";
    }
    "ready"
}

#[cfg(test)]
fn build_account_quota_snapshot_at(
    windows: Option<&Vec<RateLimitWindowRecord>>,
    fallback_status: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Value {
    let (snapshot, _) =
        build_account_quota_snapshot_detailed(windows, None, fallback_status, None, now);
    snapshot
}

fn build_account_quota_snapshot_detailed(
    windows: Option<&Vec<RateLimitWindowRecord>>,
    window_meta: Option<&HashMap<(String, String, String), crate::quota_summary::WindowScopeMeta>>,
    fallback_status: Option<&str>,
    auth_generation: Option<i64>,
    now: chrono::DateTime<chrono::Utc>,
) -> (Value, crate::quota_summary::DetailedQuotaSummary) {
    let Some(list) = windows.filter(|w| !w.is_empty()) else {
        let status = crate::quota_summary::normalize_fallback_status(fallback_status);
        let empty = crate::quota_summary::DetailedQuotaSummary {
            limiting: af_protocol::LimitingWindowSummary {
                auth_generation,
                ..af_protocol::LimitingWindowSummary::default()
            },
            status,
            state: "unknown",
            validity: "unavailable",
            observed_at: None,
            unavailable_reason: None,
            has_active_window: false,
            has_unmeasured_active_limit: false,
            primary_data_source: None,
        };
        let snapshot = json!({
            "windows": [],
            "observedAt": Value::Null,
            "worstRemainingPercent": Value::Null,
            "worstRemainingMetric": crate::providers::contract::normalize_usage_metric(None),
            "status": empty.status,
            "resetsAt": Value::Null,
            "limitingWindowId": Value::Null,
            "limitingRemainingPercent": Value::Null,
            "limitingResetsAt": Value::Null,
            "limitingUsedPercentAt": Value::Null,
            "earliestResetsAt": Value::Null,
            "authGeneration": auth_generation,
        });
        return (snapshot, empty);
    };
    let summary = crate::quota_summary::summarize_windows_with_optional_meta(
        list,
        window_meta,
        now,
        auth_generation,
        fallback_status,
    );
    let enriched = match window_meta {
        Some(meta) => crate::quota_summary::enrich_windows(list.clone(), meta),
        None => crate::quota_summary::enrich_windows(list.clone(), &HashMap::new()),
    };
    let snapshot = json!({
        "windows": enriched,
        "observedAt": summary.observed_at,
        "worstRemainingPercent": summary.limiting.limiting_remaining_percent,
        "worstRemainingMetric": crate::providers::contract::normalize_usage_metric(
            summary.limiting.limiting_remaining_percent
        ),
        "status": summary.status,
        "resetsAt": summary.limiting.limiting_resets_at,
        "limitingWindowId": summary.limiting.limiting_window_id,
        "limitingRemainingPercent": summary.limiting.limiting_remaining_percent,
        "limitingResetsAt": summary.limiting.limiting_resets_at,
        "limitingUsedPercentAt": summary.limiting.limiting_used_percent_at,
        "earliestResetsAt": summary.limiting.earliest_resets_at,
        "authGeneration": summary.limiting.auth_generation,
    });
    (snapshot, summary)
}

fn wrap_provider_account_with_status(account: Value, status_ctx: &AccountStatusContext) -> Value {
    let account_id = account
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let enabled = account
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let archived = !account["archivedAt"].is_null();
    let auth_mode = account
        .get("authMode")
        .and_then(Value::as_str)
        .unwrap_or("subscription_cli");
    let baseline_auth = infer_account_auth_state(&account, status_ctx);
    let stored = if !enabled
        || archived
        || is_direct_api_account(&account)
        || (auth_mode == "api_key" && baseline_auth == "missing_key")
    {
        None
    } else {
        status_ctx.probes_map.get(&account_id)
    };
    let (auth_state, account_email, login_expires_at, checked_at, error_message, quota_status) =
        match stored {
            Some(snap) => (
                snap.auth_state.as_str(),
                snap.account_email.as_deref(),
                snap.login_expires_at.as_deref(),
                snap.last_checked_at.clone(),
                snap.error_message.as_deref(),
                snap.quota_status.as_deref(),
            ),
            None => (baseline_auth, None, None, now_iso(), None, None),
        };
    let host_compat = infer_account_host_compatibility(&account);
    let provider_kind = account
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let norm_provider = af_protocol::normalize_provider_key(provider_kind);
    let db_auth_gen = status_ctx
        .account_generations
        .get(&account_id)
        .filter(|(p, _)| *p == norm_provider)
        .map(|(_, g)| *g)
        .unwrap_or_else(|| {
            if af_protocol::providers::account_source_is_host(
                account.get("source").and_then(Value::as_str),
            ) {
                0
            } else {
                account
                    .get("authGeneration")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    .max(0)
            }
        });
    let auth_generation = stored
        .and_then(|s| s.auth_generation)
        .map_or(db_auth_gen, |sg| db_auth_gen.max(sg));
    let isolated_dir = account["profileIsolation"] == "isolated_dir";
    let account_caps = crate::providers::account_capabilities_for_provider_id(provider_kind);
    let quota_verified = enabled
        && !archived
        && auth_mode == "subscription_cli"
        && ((db_auth_gen == 0
            && af_protocol::providers::account_source_is_host(account["source"].as_str())
            && SupportedProvider::from_id(provider_kind)
                .is_ok_and(SupportedProvider::tracks_host_usage_in_setup_cache))
            || (account_caps.per_account_usage_source
                && crate::quota_summary::quota_identity_matches(
                    stored,
                    db_auth_gen,
                    isolated_dir,
                    chrono::Utc::now(),
                )));
    let account_windows = status_ctx
        .windows_by_account
        .get(&account_id)
        .filter(|_| quota_verified);
    let (quota_snapshot, quota_summary) = build_account_quota_snapshot_detailed(
        account_windows,
        Some(&status_ctx.window_meta),
        quota_status,
        Some(db_auth_gen),
        chrono::Utc::now(),
    );
    let is_subscription_cli = auth_mode == "subscription_cli";
    let raw_verification_state = stored
        .map(AccountProbeSnapshot::effective_verification_state)
        .unwrap_or_else(|| {
            crate::account_auth_runtime::AccountVerificationState::from_legacy_auth_state(
                auth_state,
            )
            .as_str()
        });
    let verification_state = if is_subscription_cli
        && isolated_dir
        && !account_caps.isolated_multi_profile
        && matches!(raw_verification_state, "verified" | "unverified")
    {
        "unsupported"
    } else if is_subscription_cli
        && !account_caps.identity_verification
        && raw_verification_state == "verified"
    {
        if isolated_dir {
            "unsupported"
        } else {
            "unverified"
        }
    } else {
        raw_verification_state
    };
    let raw_isolation_status = stored
        .and_then(|s| s.isolation_status.as_deref())
        .unwrap_or_else(|| {
            if account.get("profileIsolation").and_then(Value::as_str) == Some("host_default") {
                "host_shared"
            } else {
                "unverified"
            }
        });
    let isolation_status = if is_subscription_cli
        && isolated_dir
        && !account_caps.isolated_multi_profile
        && matches!(raw_isolation_status, "isolated_verified" | "unverified")
    {
        "unsupported"
    } else {
        raw_isolation_status
    };
    let (identity_source, identity_subject, identity_org, account_email) =
        if is_subscription_cli && !account_caps.identity_verification {
            ("none", None, None, None)
        } else {
            (
                stored
                    .and_then(|s| s.identity_source.as_deref())
                    .unwrap_or("none"),
                stored.and_then(|s| s.identity_subject.as_deref()),
                stored.and_then(|s| s.identity_org.as_deref()),
                account_email,
            )
        };
    let failure_class = stored.and_then(|s| s.failure_class.as_deref());
    let recheck_backoff = stored
        .and_then(|s| s.recheck_attempt)
        .filter(|a| *a > 0)
        .map(|attempt| {
            let max_attempts = crate::account_auth_runtime::AUTH_RECHECK_BACKOFF_SECS.len() as u32;
            json!({
                "attempt": attempt,
                "maxAttempts": max_attempts,
                "nextRetryAt": stored.and_then(|s| s.next_retry_at.as_deref()),
                "manualRecheckRequired": attempt >= max_attempts,
            })
        });
    let min_interval_seconds =
        crate::account_auth_runtime::UsageQueryCache::min_interval_secs_for_provider(
            provider_kind,
            crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        );
    let peeked_usage = status_ctx
        .usage_snapshots
        .get(&account_id)
        .filter(|_| quota_verified);
    let (usage_source, usage_validity, usage_unavailable_reason, usage_limiting) =
        if auth_mode != "subscription_cli" {
            (
                "local_ledger".to_string(),
                "unavailable",
                Some("not_supported"),
                af_protocol::LimitingWindowSummary {
                    auth_generation: Some(db_auth_gen),
                    ..af_protocol::LimitingWindowSummary::default()
                },
            )
        } else if verification_state == "needs_login" {
            (
                "unavailable".to_string(),
                "unavailable",
                Some("auth_failed"),
                af_protocol::LimitingWindowSummary {
                    auth_generation: Some(db_auth_gen),
                    ..af_protocol::LimitingWindowSummary::default()
                },
            )
        } else if !quota_verified {
            (
                "unavailable".to_owned(),
                "unavailable",
                Some("identity_unverified"),
                af_protocol::LimitingWindowSummary {
                    auth_generation: Some(db_auth_gen),
                    ..Default::default()
                },
            )
        } else if account_windows.is_some_and(|w| !w.is_empty())
            && (quota_summary.primary_data_source.is_some()
                || quota_summary.has_active_window
                || matches!(quota_summary.state, "expired" | "stale"))
        {
            let source = quota_summary
                .primary_data_source
                .map(ToString::to_string)
                .or_else(|| {
                    peeked_usage
                        .filter(|s| s.data_source != "unavailable")
                        .map(|s| s.data_source.clone())
                })
                .unwrap_or_else(|| "unavailable".to_string());
            (
                source,
                quota_summary.validity,
                quota_summary.unavailable_reason,
                quota_summary.limiting.clone(),
            )
        } else if SupportedProvider::from_id(provider_kind)
            .is_ok_and(|p| p.descriptor().quota_refresh == QuotaRefreshPolicy::ManualOnly)
        {
            (
                peeked_usage
                    .filter(|s| s.data_source != "unavailable")
                    .map_or_else(|| "unavailable".to_string(), |s| s.data_source.clone()),
                "unavailable",
                Some("manual_only"),
                af_protocol::LimitingWindowSummary {
                    auth_generation: Some(db_auth_gen),
                    ..af_protocol::LimitingWindowSummary::default()
                },
            )
        } else {
            (
                peeked_usage
                    .filter(|s| s.data_source != "unavailable")
                    .map_or_else(|| "unavailable".to_string(), |s| s.data_source.clone()),
                "unavailable",
                Some("not_supported"),
                af_protocol::LimitingWindowSummary {
                    auth_generation: Some(db_auth_gen),
                    ..af_protocol::LimitingWindowSummary::default()
                },
            )
        };
    let usage_fetched_at = peeked_usage.and_then(|s| s.fetched_at.clone());
    let usage_next_allowed = peeked_usage.and_then(|s| s.next_fetch_allowed_at.clone());
    let usage_resets_at = usage_limiting.limiting_resets_at.clone();
    json!({
        "id": account_id,
        "account": account,
        "accountCapabilities": account_caps,
        "status": {
            "accountId": account_id,
            "authState": auth_state,
            "verificationState": verification_state,
            "isolationStatus": isolation_status,
            "identitySource": identity_source,
            "identitySubject": identity_subject,
            "identityOrg": identity_org,
            "authGeneration": auth_generation,
            "failureClass": failure_class,
            "recheckBackoff": recheck_backoff,
            "accountEmail": account_email,
            "loginExpiresAt": login_expires_at,
            "quotaSnapshot": quota_snapshot,
            "usage": {
                "dataSource": usage_source,
                "observedAt": quota_summary.observed_at,
                "fetchedAt": usage_fetched_at,
                "nextFetchAllowedAt": usage_next_allowed,
                "resetsAt": usage_resets_at,
                "validity": usage_validity,
                "unavailableReason": usage_unavailable_reason,
                "minIntervalSeconds": min_interval_seconds,
                "limitingWindowId": usage_limiting.limiting_window_id,
                "limitingRemainingPercent": usage_limiting.limiting_remaining_percent,
                "limitingResetsAt": usage_limiting.limiting_resets_at,
                "limitingUsedPercentAt": usage_limiting.limiting_used_percent_at,
                "earliestResetsAt": usage_limiting.earliest_resets_at,
                "authGeneration": usage_limiting.auth_generation,
            },
            "cooldownUntil": Value::Null,
            "lastCheckedAt": checked_at,
            "hostCompatibility": host_compat,
            "errorMessage": error_message,
        }
    })
}

fn account_capabilities_by_provider_map() -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    for provider in SupportedProvider::ALL {
        let caps = provider.account_capabilities();
        if let Ok(encoded) = serde_json::to_value(caps) {
            map.insert(provider.id().to_string(), encoded);
        }
    }
    for id in KNOWN_PROVIDER_IDS {
        if !map.contains_key(*id)
            && let Ok(encoded) =
                serde_json::to_value(crate::providers::account_capabilities_for_provider_id(id))
        {
            map.insert((*id).to_string(), encoded);
        }
    }
    map
}

fn build_provider_accounts_list_response(
    accounts: Vec<Value>,
    status_ctx: &AccountStatusContext,
) -> Value {
    let wrapped: Vec<Value> = accounts
        .into_iter()
        .map(|acc| wrap_provider_account_with_status(acc, status_ctx))
        .collect();
    json!({
        "accounts": wrapped,
        "accountCapabilitiesByProvider": account_capabilities_by_provider_map(),
        "hostKind": detect_current_host_kind(),
        "isBOff": false,
    })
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

fn build_probe_all_candidates<'a>(
    list: &'a [Value],
    disabled: &[String],
    has_verified_host: impl Fn(SupportedProvider) -> bool,
) -> Vec<(SupportedProvider, String, Option<&'a Value>)> {
    let mut candidates = Vec::new();
    for provider in SupportedProvider::ALL
        .into_iter()
        .filter(|p| p.descriptor().quota_refresh == QuotaRefreshPolicy::AutomaticProbe)
    {
        let host_id = format!("default:{}", provider.id());
        let host_id_taken = list.iter().any(|a| {
            a.get("id").and_then(Value::as_str) == Some(host_id.as_str())
                && !af_protocol::providers::account_source_is_host(
                    a.get("source").and_then(Value::as_str),
                )
        });
        let include_host = !is_provider_disabled(provider.id(), disabled)
            && has_verified_host(provider)
            && !host_id_taken
            && !list
                .iter()
                .any(|a| is_host_quota_subscription_for(a, provider));
        for acc in list {
            if eligible_quota_subscription_for(acc, provider)
                && let Some(id) = acc["id"].as_str()
            {
                candidates.push((provider, id.to_owned(), Some(acc)));
            }
        }
        if include_host {
            candidates.push((provider, host_id, None));
        }
    }
    candidates
}

fn is_host_quota_subscription_for(account: &Value, provider: SupportedProvider) -> bool {
    let matches_provider = account["providerKind"]
        .as_str()
        .is_some_and(|raw| SupportedProvider::from_id(raw) == Ok(provider));
    matches_provider
        && account["authMode"] == "subscription_cli"
        && account["profileIsolation"] == "host_default"
        && !af_protocol::providers::account_source_is_host(
            account.get("source").and_then(Value::as_str),
        )
}

fn eligible_quota_subscription_for(account: &Value, provider: SupportedProvider) -> bool {
    let matches_provider = (provider.descriptor().quota_refresh
        == QuotaRefreshPolicy::AutomaticProbe
        || provider.manual_account_quota())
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

fn snapshot_to_auth_check_result(
    account_id: &str,
    auth_generation: i64,
    snap: &AccountProbeSnapshot,
) -> crate::account_auth_runtime::AuthCheckResult {
    let verification_state = match snap.effective_verification_state() {
        "verified" => crate::account_auth_runtime::AccountVerificationState::Verified,
        "needs_login" => crate::account_auth_runtime::AccountVerificationState::NeedsLogin,
        "unsupported" => crate::account_auth_runtime::AccountVerificationState::Unsupported,
        _ => crate::account_auth_runtime::AccountVerificationState::Unverified,
    };
    let isolation_status = match snap.isolation_status.as_deref() {
        Some("isolated_verified") => {
            crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified
        }
        Some("host_shared") => crate::account_auth_runtime::AccountIsolationStatus::HostShared,
        Some("unsupported") => crate::account_auth_runtime::AccountIsolationStatus::Unsupported,
        _ => crate::account_auth_runtime::AccountIsolationStatus::Unverified,
    };
    let identity_source = match snap.identity_source.as_deref() {
        Some("cli_status" | "official_cli") => {
            crate::account_auth_runtime::AccountIdentitySource::CliStatus
        }
        Some("acp_session" | "app_server") => {
            crate::account_auth_runtime::AccountIdentitySource::AcpSession
        }
        _ => crate::account_auth_runtime::AccountIdentitySource::None,
    };
    let failure_class = match snap.failure_class.as_deref() {
        Some("host_disconnect" | "host_disconnected") => {
            Some(crate::account_auth_runtime::AccountFailureClass::HostDisconnect)
        }
        Some("browser_auth_failed") => {
            Some(crate::account_auth_runtime::AccountFailureClass::BrowserAuthFailed)
        }
        Some("mobile_unpaired") => {
            Some(crate::account_auth_runtime::AccountFailureClass::MobileUnpaired)
        }
        Some("cli_auth_expired") => {
            Some(crate::account_auth_runtime::AccountFailureClass::CliAuthExpired)
        }
        Some("auth_check_delayed") => {
            Some(crate::account_auth_runtime::AccountFailureClass::AuthCheckDelayed)
        }
        Some("network_error") => {
            Some(crate::account_auth_runtime::AccountFailureClass::NetworkError)
        }
        Some("os_keychain_locked" | "keychain_locked") => {
            Some(crate::account_auth_runtime::AccountFailureClass::OsKeychainLocked)
        }
        Some("account_org_mismatch") => {
            Some(crate::account_auth_runtime::AccountFailureClass::AccountOrgMismatch)
        }
        Some("model_restricted") => {
            Some(crate::account_auth_runtime::AccountFailureClass::ModelRestricted)
        }
        Some("workspace_permission_denied") => {
            Some(crate::account_auth_runtime::AccountFailureClass::WorkspacePermissionDenied)
        }
        Some("subscription_limit_exhausted") => {
            Some(crate::account_auth_runtime::AccountFailureClass::SubscriptionLimitExhausted)
        }
        Some("usage_api_failed") => {
            Some(crate::account_auth_runtime::AccountFailureClass::UsageApiFailed)
        }
        Some("billing_inactive") => {
            Some(crate::account_auth_runtime::AccountFailureClass::BillingInactive)
        }
        _ => None,
    };
    crate::account_auth_runtime::AuthCheckResult {
        account_id: account_id.to_string(),
        auth_generation,
        verification_state,
        isolation_status,
        identity_source,
        identity_subject: snap
            .identity_subject
            .clone()
            .or_else(|| snap.account_email.clone()),
        identity_org: snap.identity_org.clone(),
        failure_class,
        error_message: snap.error_message.clone(),
        retry_after_secs: snap
            .error_message
            .as_deref()
            .and_then(crate::account_auth_runtime::parse_retry_after_seconds),
    }
}

fn pin_persisted_identity_if_present(ctx: &Batch2Context<'_>, account_id: &str) {
    pin_persisted_identity_if_present_parts(&ctx.state.auth_checks, ctx.data_dir, account_id);
}

fn pin_persisted_identity_if_present_parts(
    auth_checks: &crate::account_auth_runtime::AuthCheckCoordinator,
    data_dir: &Path,
    account_id: &str,
) {
    if account_id.is_empty() {
        return;
    }
    let probes = read_probes_map(data_dir);
    if let Some(prev) = probes.get(account_id) {
        let sub = prev.bound_subject.clone().or_else(|| {
            (prev.effective_verification_state() == "verified")
                .then(|| {
                    prev.identity_subject
                        .clone()
                        .or_else(|| prev.account_email.clone())
                })
                .flatten()
        });
        let org = prev.bound_org.clone().or_else(|| {
            (prev.effective_verification_state() == "verified")
                .then(|| prev.identity_org.clone())
                .flatten()
        });
        if sub.is_some() || org.is_some() {
            auth_checks.pin_expected_identity(account_id, sub, org);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbePersistOutcome {
    Verified,
    NotVerified,
    DuplicateIdentity,
}

const DUPLICATE_IDENTITY_MESSAGE: &str =
    "This verified identity is already registered under another account.";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProbeCommitResult {
    Committed,
    SkippedStaleGeneration,
    Duplicate(crate::account_auth_runtime::DuplicateAccountIdentity),
}

fn snapshot_holds_identity_ownership(snap: &AccountProbeSnapshot) -> bool {
    if snap.effective_verification_state() == "verified" {
        return true;
    }
    if snap.effective_verification_state() == "unsupported" {
        return false;
    }
    let has_bound = snap
        .bound_subject
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    if !has_bound {
        return false;
    }
    let is_duplicate_rejection = snap.failure_class.as_deref() == Some("account_org_mismatch")
        && snap.error_message.as_deref() == Some(DUPLICATE_IDENTITY_MESSAGE);
    !is_duplicate_rejection
}

fn write_authoritative_probe_entry(
    data_dir: &Path,
    account_id: &str,
    acc_gen: i64,
    snap: &mut AccountProbeSnapshot,
) {
    snap.auth_generation = Some(acc_gen);
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_probes_map(data_dir);
    map.insert(account_id.to_string(), snap.clone());
    if let Ok(encoded) = serde_json::to_vec_pretty(&map) {
        let _ = write_private_json_file(data_dir, PROBE_CACHE_FILE_NAME, &encoded);
    }
}

fn find_duplicate_isolated_identity_in_map(
    map: &std::collections::BTreeMap<String, AccountProbeSnapshot>,
    existing_accounts: &[Value],
    account_id: &str,
    provider_kind: &str,
    cand_sub: Option<&str>,
    cand_org: Option<&str>,
) -> Option<crate::account_auth_runtime::DuplicateAccountIdentity> {
    let claims: Vec<crate::account_auth_runtime::AccountIdentityClaim<'_>> = existing_accounts
        .iter()
        .filter(|acc| {
            acc["archivedAt"].is_null()
                && acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir")
        })
        .filter_map(|acc| {
            let other_id = acc.get("id").and_then(Value::as_str)?;
            let other_kind = acc.get("providerKind").and_then(Value::as_str)?;
            let other_probe = map.get(other_id)?;
            if !snapshot_holds_identity_ownership(other_probe) {
                return None;
            }
            let subject = other_probe
                .bound_subject
                .as_deref()
                .or(other_probe.identity_subject.as_deref())
                .or(other_probe.account_email.as_deref());
            let org = other_probe
                .bound_org
                .as_deref()
                .or(other_probe.identity_org.as_deref());
            Some(crate::account_auth_runtime::AccountIdentityClaim {
                account_id: other_id,
                provider_kind: other_kind,
                subject,
                org,
            })
        })
        .collect();
    crate::account_auth_runtime::find_duplicate_account_identity(
        &claims,
        account_id,
        provider_kind,
        cand_sub,
        cand_org,
    )
}

fn find_duplicate_isolated_identity_in_probes(
    data_dir: &Path,
    existing_accounts: &[Value],
    account_id: &str,
    provider_kind: &str,
    cand_sub: Option<&str>,
    cand_org: Option<&str>,
) -> Option<crate::account_auth_runtime::DuplicateAccountIdentity> {
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let map = read_probes_map(data_dir);
    find_duplicate_isolated_identity_in_map(
        &map,
        existing_accounts,
        account_id,
        provider_kind,
        cand_sub,
        cand_org,
    )
}

fn commit_probe_snapshot_checking_duplicate(
    data_dir: &Path,
    existing_accounts: &[Value],
    account_id: &str,
    provider_kind: &str,
    candidate_is_isolated: bool,
    acc_gen: i64,
    authoritative_db_gen: bool,
    prev_bound_sub: Option<&str>,
    prev_bound_org: Option<&str>,
    snap: &mut AccountProbeSnapshot,
) -> ProbeCommitResult {
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_probes_map(data_dir);
    if authoritative_db_gen {
        snap.auth_generation = Some(acc_gen);
    } else if let Some(existing) = map.get(account_id)
        && let (Some(existing_gen), Some(incoming_gen)) =
            (existing.auth_generation, snap.auth_generation)
        && incoming_gen < existing_gen
    {
        return ProbeCommitResult::SkippedStaleGeneration;
    }
    let dup = if candidate_is_isolated {
        let cand_sub = snap
            .identity_subject
            .as_deref()
            .or(snap.account_email.as_deref());
        let cand_org = snap.identity_org.as_deref();
        find_duplicate_isolated_identity_in_map(
            &map,
            existing_accounts,
            account_id,
            provider_kind,
            cand_sub,
            cand_org,
        )
    } else {
        None
    };
    if dup.is_some() {
        snap.auth_state = "error".to_string();
        snap.verification_state = Some("unverified".to_string());
        snap.failure_class = Some("account_org_mismatch".to_string());
        snap.error_message = Some(DUPLICATE_IDENTITY_MESSAGE.to_string());
        snap.account_email = None;
        snap.identity_subject = None;
        snap.identity_org = None;
        snap.bound_subject = None;
        snap.bound_org = None;
    } else if snap.bound_subject.is_none() {
        snap.bound_subject = prev_bound_sub.map(ToString::to_string);
        snap.bound_org = prev_bound_org.map(ToString::to_string);
    }
    map.insert(account_id.to_string(), snap.clone());
    if let Ok(encoded) = serde_json::to_vec_pretty(&map) {
        let _ = write_private_json_file(data_dir, PROBE_CACHE_FILE_NAME, &encoded);
    }
    match dup {
        Some(found) => ProbeCommitResult::Duplicate(found),
        None => ProbeCommitResult::Committed,
    }
}

fn should_run_deferred_quota_refresh(committed_verified: bool, deferred: bool) -> bool {
    committed_verified && deferred
}

async fn persist_checked_probe_outcome_parts(
    db: &std::sync::Arc<af_desk_db::DeskDb>,
    state: &std::sync::Arc<crate::batch2_state::Batch2State>,
    data_dir: &Path,
    account_id: &str,
    acc_gen: i64,
    outcome: crate::account_auth_runtime::AuthCommitOutcome,
    local_snapshot: Option<AccountProbeSnapshot>,
) -> ProbePersistOutcome {
    if account_id.is_empty() {
        return match outcome {
            crate::account_auth_runtime::AuthCommitOutcome::Committed(ref r)
                if r.verification_state
                    == crate::account_auth_runtime::AccountVerificationState::Verified =>
            {
                ProbePersistOutcome::Verified
            }
            _ => ProbePersistOutcome::NotVerified,
        };
    }
    let op_lock = state.account_op_lock(account_id);
    let _op_guard = op_lock.lock().await;
    let gid = account_id.to_string();
    let latest_account = run_db(db, move |db| db.get_provider_account(&gid))
        .await
        .ok();
    let Some(latest_acc) = latest_account.as_ref() else {
        return ProbePersistOutcome::NotVerified;
    };
    if !latest_acc["archivedAt"].is_null() {
        return ProbePersistOutcome::NotVerified;
    }
    let Some(latest_gen) = latest_acc.get("authGeneration").and_then(Value::as_i64) else {
        return ProbePersistOutcome::NotVerified;
    };
    if latest_gen != acc_gen {
        return ProbePersistOutcome::NotVerified;
    }
    let provider_kind = latest_acc
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let candidate_is_isolated =
        latest_acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    let prev = read_probes_map(data_dir).remove(account_id);
    let prev_owns = prev.as_ref().is_some_and(snapshot_holds_identity_ownership);
    let prev_bound_sub = prev_owns
        .then(|| prev.as_ref().and_then(|p| p.bound_subject.clone()))
        .flatten();
    let prev_bound_org = prev_owns
        .then(|| prev.as_ref().and_then(|p| p.bound_org.clone()))
        .flatten();
    let identity_changed = matches!(
        &outcome,
        crate::account_auth_runtime::AuthCommitOutcome::RejectedOrgMismatch { .. }
            | crate::account_auth_runtime::AuthCommitOutcome::RejectedAccountMismatch { .. }
            | crate::account_auth_runtime::AuthCommitOutcome::RejectedDuplicateIdentity { .. }
    ) || local_snapshot
        .as_ref()
        .is_some_and(|s| s.failure_class.as_deref() == Some("account_org_mismatch"));
    let manual_probe_failed = local_snapshot.as_ref().is_some_and(|s| !s.probe_ok())
        && SupportedProvider::from_id(provider_kind)
            .is_ok_and(SupportedProvider::manual_account_quota);
    if identity_changed {
        state.usage_cache.invalidate_account(account_id);
    }
    if identity_changed || manual_probe_failed {
        let key = account_id.to_owned();
        if run_db(db, move |db| db.discard_account_quota(&key, acc_gen))
            .await
            .is_err()
        {
            let mut snap = AccountProbeSnapshot::error("한도 초기화 실패".to_owned());
            snap.bound_subject = prev_bound_sub;
            snap.bound_org = prev_bound_org;
            snap.failure_class = Some("account_org_mismatch".to_owned());
            write_authoritative_probe_entry(data_dir, account_id, acc_gen, &mut snap);
            return ProbePersistOutcome::NotVerified;
        }
    }
    match outcome {
        crate::account_auth_runtime::AuthCommitOutcome::Committed(res) => {
            let Some(mut snap) = local_snapshot else {
                return if res.verification_state
                    == crate::account_auth_runtime::AccountVerificationState::Verified
                {
                    ProbePersistOutcome::Verified
                } else {
                    ProbePersistOutcome::NotVerified
                };
            };
            let backoff = state.auth_checks.backoff_state(account_id);
            snap.auth_generation = Some(acc_gen);
            snap.recheck_attempt = backoff.as_ref().map(|b| b.attempt);
            snap.next_retry_at = backoff.and_then(|b| b.next_retry_at);
            if snap.effective_verification_state() == "verified" {
                let all_accounts = if candidate_is_isolated {
                    match run_db(db, |db| db.list_provider_accounts()).await {
                        Ok(list) => list,
                        Err(_) => {
                            let _ = state
                                .auth_checks
                                .clear_pin_at_generation(account_id, acc_gen);
                            return ProbePersistOutcome::NotVerified;
                        }
                    }
                } else {
                    Vec::new()
                };
                snap.bound_subject = prev_bound_sub
                    .clone()
                    .or_else(|| snap.identity_subject.clone())
                    .or_else(|| snap.account_email.clone());
                snap.bound_org = prev_bound_org.clone().or_else(|| snap.identity_org.clone());
                if (prev_bound_sub.is_some() && prev_bound_org != snap.bound_org)
                    || prev
                        .as_ref()
                        .is_some_and(|s| s.failure_class.as_deref() == Some("account_org_mismatch"))
                {
                    state.usage_cache.invalidate_account(account_id);
                    let key = account_id.to_owned();
                    if run_db(db, move |db| db.discard_account_quota(&key, acc_gen))
                        .await
                        .is_err()
                    {
                        return ProbePersistOutcome::NotVerified;
                    }
                }
                match commit_probe_snapshot_checking_duplicate(
                    data_dir,
                    &all_accounts,
                    account_id,
                    provider_kind,
                    candidate_is_isolated,
                    acc_gen,
                    true,
                    prev_bound_sub.as_deref(),
                    prev_bound_org.as_deref(),
                    &mut snap,
                ) {
                    ProbeCommitResult::Committed => {
                        state.auth_checks.set_offline(account_id, false);
                        ProbePersistOutcome::Verified
                    }
                    ProbeCommitResult::SkippedStaleGeneration => ProbePersistOutcome::NotVerified,
                    ProbeCommitResult::Duplicate(_) => {
                        let _ = state
                            .auth_checks
                            .clear_pin_at_generation(account_id, acc_gen);
                        ProbePersistOutcome::DuplicateIdentity
                    }
                }
            } else {
                snap.bound_subject = prev_bound_sub;
                snap.bound_org = prev_bound_org;
                let ok = snap.probe_ok();
                write_authoritative_probe_entry(data_dir, account_id, acc_gen, &mut snap);
                if ok {
                    ProbePersistOutcome::Verified
                } else {
                    ProbePersistOutcome::NotVerified
                }
            }
        }
        crate::account_auth_runtime::AuthCommitOutcome::RejectedOrgMismatch {
            expected,
            observed,
        }
        | crate::account_auth_runtime::AuthCommitOutcome::RejectedAccountMismatch {
            expected,
            observed,
        } => {
            if local_snapshot.is_none() {
                return ProbePersistOutcome::NotVerified;
            }
            let mut mismatch_snap = AccountProbeSnapshot::error(format!(
                "Account or organization mismatch (expected {expected}, observed {observed})"
            ));
            mismatch_snap.verification_state = Some("unverified".to_string());
            mismatch_snap.failure_class = Some("account_org_mismatch".to_string());
            mismatch_snap.bound_subject = prev_bound_sub;
            mismatch_snap.bound_org = prev_bound_org;
            write_authoritative_probe_entry(data_dir, account_id, acc_gen, &mut mismatch_snap);
            ProbePersistOutcome::NotVerified
        }
        crate::account_auth_runtime::AuthCommitOutcome::RejectedDuplicateIdentity { .. } => {
            if local_snapshot.is_none() {
                return ProbePersistOutcome::DuplicateIdentity;
            }
            let mut dup_snap = AccountProbeSnapshot::error(DUPLICATE_IDENTITY_MESSAGE.to_string());
            dup_snap.verification_state = Some("unverified".to_string());
            dup_snap.failure_class = Some("account_org_mismatch".to_string());
            dup_snap.bound_subject = None;
            dup_snap.bound_org = None;
            write_authoritative_probe_entry(data_dir, account_id, acc_gen, &mut dup_snap);
            ProbePersistOutcome::DuplicateIdentity
        }
        crate::account_auth_runtime::AuthCommitOutcome::Cancelled
        | crate::account_auth_runtime::AuthCommitOutcome::RejectedStaleGeneration { .. } => {
            ProbePersistOutcome::NotVerified
        }
    }
}

async fn refresh_account_quota(
    provider: SupportedProvider,
    account: &Value,
    ctx: &Batch2Context<'_>,
    manual_refresh: bool,
) -> Result<Option<bool>, DbError> {
    let Some(id) = account["id"]
        .as_str()
        .filter(|_| eligible_quota_subscription_for(account, provider))
    else {
        return Ok(None);
    };
    probe_account_quota(provider, id, Some(account), ctx, manual_refresh).await
}

async fn discard_quota(ctx: &Batch2Context<'_>, id: &str, generation: i64) -> Result<(), DbError> {
    let key = id.to_owned();
    run_db(ctx.db, move |db| db.discard_account_quota(&key, generation)).await
}

async fn read_manual_quota(
    provider: SupportedProvider,
    ctx: &Batch2Context<'_>,
    account: &Value,
    snapshot: &AccountProbeSnapshot,
) -> crate::providers::ManualQuotaResult {
    use crate::providers::DiscardQuota;

    let profile = ensure_isolated_profile_dir(ctx.data_dir, account).map_err(|_| DiscardQuota)?;
    let probe_env = ctx.state.setup_status_cache.probe_env(ctx.data_dir);
    let probe = crate::providers::AccountIdentityProbeContext {
        account,
        account_id: account["id"].as_str().ok_or(DiscardQuota)?,
        data_dir: ctx.data_dir,
        auth_generation: snapshot.auth_generation.ok_or(DiscardQuota)?,
        profile_dir: profile.as_deref(),
        probe_env: &probe_env,
    };
    provider
        .probe_manual_quota(
            &probe,
            snapshot.bound_subject.as_deref().ok_or(DiscardQuota)?,
            snapshot.bound_org.as_deref(),
        )
        .await
}

pub async fn probe_account_quota(
    provider: SupportedProvider,
    id: &str,
    account: Option<&Value>,
    ctx: &Batch2Context<'_>,
    manual_refresh: bool,
) -> Result<Option<bool>, DbError> {
    let manual = manual_refresh && provider.manual_account_quota();
    if (!manual && provider.descriptor().quota_refresh != QuotaRefreshPolicy::AutomaticProbe)
        || is_provider_disabled(provider.id(), &read_disabled_providers(ctx.data_dir))
    {
        return Ok(None);
    }
    let Some(cache) = ctx.model_discovery else {
        return Ok(None);
    };
    let auth_generation = match account {
        Some(a) if af_protocol::providers::account_source_is_host(a["source"].as_str()) => 0,
        Some(a) => a
            .get("authGeneration")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .max(1),
        None => 0,
    };
    let captured_scope = af_desk_db::RateLimitWriteScope {
        provider: provider.id().to_string(),
        account_id: id.to_string(),
        auth_generation,
    };
    let identity = read_probes_map(ctx.data_dir).remove(id);
    if account.is_some()
        && !crate::quota_summary::quota_identity_matches(
            identity.as_ref(),
            auth_generation,
            account.is_some_and(|a| a["profileIsolation"] == "isolated_dir"),
            chrono::Utc::now(),
        )
    {
        return Ok(Some(false));
    }
    let usage_key = crate::account_auth_runtime::UsageCacheKey {
        org_id: identity.as_ref().and_then(|p| p.bound_org.clone()),
        host_id: ctx.data_dir.display().to_string(),
        provider: provider.id().to_string(),
        account_id: id.to_string(),
        auth_generation,
        window_scope: "default".to_string(),
    };
    let floor_secs = provider.min_usage_fetch_interval_secs();
    type QuotaProbeResultCell =
        std::sync::Arc<std::sync::Mutex<Option<Result<Option<bool>, DbError>>>>;
    let applied_cell: QuotaProbeResultCell = std::sync::Arc::new(std::sync::Mutex::new(None));
    let applied_cell_run = std::sync::Arc::clone(&applied_cell);
    let snap = ctx
        .state
        .usage_cache
        .get_or_fetch(usage_key, floor_secs, manual_refresh, || async {
            let account_id = captured_scope.account_id.clone();
            let provider_id = captured_scope.provider.clone();
            let apply_scope = captured_scope.clone();
            let started = now_iso();
            let begin_provider = provider_id.clone();
            let key = account_id.clone();
            let generation = match run_db(ctx.db, move |db| {
                db.begin_quota_probe(&begin_provider, &key)
            })
            .await
            {
                Ok(g) => g,
                Err(err) => {
                    if let Ok(mut guard) = applied_cell_run.lock() {
                        *guard = Some(Err(err));
                    }
                    return crate::account_auth_runtime::UsageFetchOutcome {
                        data_source: "unavailable".to_string(),
                        resets_at: None,
                        unavailable_reason: Some("fetch_failed".to_string()),
                        retry_after_secs: None,
                        succeeded: false,
                    };
                }
            };
            let observed = if manual {
                match (account, identity.as_ref()) {
                    (Some(acc), Some(snap)) => {
                        match read_manual_quota(provider, ctx, acc, snap).await {
                            Ok(value) => value,
                            Err(crate::providers::DiscardQuota) => {
                                let key = account_id.clone();
                                if let Err(err) = run_db(ctx.db, move |db| {
                                    db.discard_account_quota(&key, auth_generation)
                                })
                                .await
                                {
                                    if let Ok(mut guard) = applied_cell_run.lock() {
                                        *guard = Some(Err(err));
                                    }
                                    return crate::account_auth_runtime::UsageFetchOutcome {
                                        data_source: "unavailable".to_owned(),
                                        resets_at: None,
                                        unavailable_reason: Some("fetch_failed".to_owned()),
                                        retry_after_secs: None,
                                        succeeded: false,
                                    };
                                }
                                None
                            }
                        }
                    }
                    _ => None,
                }
            } else {
                cache
                    .probe_account_quota(provider, ctx.data_dir, account)
                    .await
            };
            let fresh = observed.is_some();
            let first_reset = observed.as_ref().and_then(|v| {
                crate::quota_summary::earliest_reset_iso(
                    v.iter().filter_map(|w| w.resets_at.as_deref()),
                )
            });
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
                    window_minutes: w.window_minutes,
                    observed_at: Some(started.clone()),
                    session_id: None,
                })
                .collect();
            let applied = run_db(ctx.db, move |db| {
                db.apply_quota_probe_scoped(
                    provider.id(),
                    &apply_scope,
                    generation,
                    &started,
                    windows,
                )
            })
            .await;
            match applied {
                Ok(ok) => {
                    if let Ok(mut guard) = applied_cell_run.lock() {
                        *guard = Some(Ok(Some(ok && fresh)));
                    }
                    let cached_probe = read_probes_map(ctx.data_dir).remove(&account_id);
                    let unavailable_reason = if ok && fresh {
                        None
                    } else if cached_probe
                        .as_ref()
                        .is_some_and(|p| p.effective_verification_state() == "needs_login")
                    {
                        Some("auth_failed".to_string())
                    } else {
                        Some("fetch_failed".to_string())
                    };
                    let retry_after_secs = cached_probe
                        .as_ref()
                        .and_then(|p| p.error_message.as_deref())
                        .and_then(crate::account_auth_runtime::parse_retry_after_seconds);
                    crate::account_auth_runtime::UsageFetchOutcome {
                        data_source: if ok && fresh {
                            "official_cli".to_string()
                        } else {
                            "unavailable".to_string()
                        },
                        resets_at: first_reset,
                        unavailable_reason,
                        retry_after_secs,
                        succeeded: ok && fresh,
                    }
                }
                Err(err) => {
                    if let Ok(mut guard) = applied_cell_run.lock() {
                        *guard = Some(Err(err));
                    }
                    crate::account_auth_runtime::UsageFetchOutcome {
                        data_source: "unavailable".to_string(),
                        resets_at: None,
                        unavailable_reason: Some("fetch_failed".to_string()),
                        retry_after_secs: None,
                        succeeded: false,
                    }
                }
            }
        })
        .await;
    if let Some(res) = applied_cell.lock().ok().and_then(|mut g| g.take()) {
        return res;
    }
    Ok(Some(snap.validity == "fresh"))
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
    let now = now_iso();
    json!({
        "id": id,
        "providerKind": legacy_provider.id(),
        "label": format!("{} Default", desc.display_name),
        "source": af_protocol::providers::AccountSource::HostLogin.as_str(),
        "authGeneration": 0_i64,
        "authMode": "subscription_cli",
        "profileIsolation": "host_default",
        "profileDir": Value::Null,
        "vaultSecretRef": Value::Null,
        "endpointUrl": Value::Null,
        "enabled": true,
        "priority": 0_u32,
        "defaultModel": Value::Null,
        "defaultEffort": Value::Null,
        "createdAt": &now,
        "updatedAt": &now,
        "archivedAt": Value::Null,
    })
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

fn profile_dir_conflict_response(
    issue: &crate::providers::runtime_settings::RuntimeValidationIssue,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let code = if issue.code == "account_dir_conflict" {
        "profile_dir_conflict"
    } else {
        issue.code.as_str()
    };
    json_error_opts(
        StatusCode::CONFLICT,
        code,
        &issue.message,
        ctx.csp_host,
        ctx.skip_csp,
    )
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

fn reserved_account_id_rejection(
    body: &Value,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let raw_id = body.get("id").and_then(Value::as_str)?;
    if !af_protocol::providers::is_host_login_account_id(raw_id) {
        return None;
    }
    Some(json_error_opts(
        StatusCode::BAD_REQUEST,
        "reserved_account_id",
        "Account id is reserved for the host CLI login",
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn validate_create_provider_account_profile_input(
    data_dir: &Path,
    body: &Value,
) -> Result<(), ProfileDirError> {
    validate_create_provider_account_profile_input_for_host(
        data_dir,
        body,
        detect_current_host_kind(),
    )
}

fn validate_create_provider_account_profile_input_for_host(
    data_dir: &Path,
    body: &Value,
    host_kind: &str,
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

    if host_kind == "cloud_vm"
        && let Some(raw_val) = body.get("profileDir")
        && !raw_val.is_null()
    {
        let Some(raw_dir) = raw_val.as_str() else {
            return Err(ProfileDirError::Invalid(
                "profileDir must be a string".to_string(),
            ));
        };
        let (_, rel_components) = resolve_isolated_profile_components(data_dir, raw_dir)?;
        if rel_components.len() < 2 || rel_components[0] != "profiles" {
            return Err(ProfileDirError::Invalid(
                "On cloud_vm hosts, profileDir must be strictly beneath data_dir/profiles/"
                    .to_string(),
            ));
        }
    }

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
    if host_kind == "cloud_vm" && (rel_components.len() < 2 || rel_components[0] != "profiles") {
        return Err(ProfileDirError::Invalid(
            "On cloud_vm hosts, profileDir must be strictly beneath data_dir/profiles/".to_string(),
        ));
    }
    if body
        .get("providerKind")
        .and_then(Value::as_str)
        .is_some_and(|id| {
            SupportedProvider::from_id(id).is_ok_and(SupportedProvider::requires_exact_profile_dir)
        })
        && (rel_components.len() != 2
            || rel_components[0] != "profiles"
            || (body.get("profileDir").is_some_and(|value| !value.is_null())
                && explicit_id.is_none_or(|id| id != rel_components[1])))
    {
        return Err(ProfileDirError::Invalid(
            "Expected profiles/<account-id>".to_string(),
        ));
    }
    verify_existing_profile_components(data_dir, &rel_components)
}

pub(crate) fn normalized_profile_dir_for_binding(
    data_dir: &Path,
    account: &Value,
) -> Result<Option<PathBuf>, String> {
    if account.get("profileIsolation").and_then(Value::as_str) != Some("isolated_dir") {
        return Ok(None);
    }
    let Some(raw) = account.get("profileDir").and_then(Value::as_str) else {
        return Err("isolated_dir account is missing profileDir".to_string());
    };
    let (canonical_data_dir, rel_components) = resolve_isolated_profile_components(data_dir, raw)
        .map_err(|err| match err {
        ProfileDirError::Invalid(msg) | ProfileDirError::Io(msg) => msg,
    })?;
    let mut normalized = canonical_data_dir;
    for seg in rel_components {
        normalized.push(seg);
    }
    Ok(Some(normalized))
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
    if detect_current_host_kind() == "cloud_vm"
        && (rel_components.len() < 2 || rel_components[0] != "profiles")
    {
        return Err(ProfileDirError::Invalid(
            "On cloud_vm hosts, profileDir must be strictly beneath data_dir/profiles/".to_string(),
        ));
    }
    let isolated_agy = account
        .get("providerKind")
        .and_then(Value::as_str)
        .is_some_and(|id| {
            SupportedProvider::from_id(id).is_ok_and(SupportedProvider::requires_exact_profile_dir)
        });
    if isolated_agy
        && (rel_components.len() != 2
            || rel_components[0] != "profiles"
            || account
                .get("id")
                .and_then(Value::as_str)
                .is_none_or(|id| id != rel_components[1]))
    {
        return Err(ProfileDirError::Invalid(
            "Expected profiles/<account-id>".to_string(),
        ));
    }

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
    if isolated_agy && !valid_isolated_agy_profile(data_dir, &cursor) {
        return Err(ProfileDirError::Invalid(
            "Invalid isolated agy state directory".to_string(),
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
    SupportedProvider::from_id(provider_kind)
        .ok()?
        .login_command_payload(account_id, data_dir, validated_profile_dir)
}

fn build_login_spec_from_payload(
    provider: SupportedProvider,
    payload: &Value,
    data_dir: &Path,
    rebind: bool,
    actor: &str,
    probe_env: Option<&SetupProbeEnv>,
    has_isolated_profile_dir: bool,
) -> Option<crate::provider_login_sessions::ProviderLoginSpec> {
    let argv = payload.get("argv")?.as_array()?;
    let raw_binary = argv.first()?.as_str()?;
    let binary_name = probe_env
        .and_then(|env| find_executable(raw_binary, env))
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| raw_binary.to_string());
    let setup = &provider.descriptor().setup;
    debug_assert_eq!(
        crate::providers::validate_account_descriptor_invariants(
            provider.descriptor(),
            provider.account_capabilities()
        ),
        Ok(())
    );
    let is_remote_login =
        actor.starts_with("ssh_attach:") || detect_current_host_kind() == "cloud_vm";
    let login_args = if is_remote_login && !setup.remote_login_args.is_empty() {
        setup
            .remote_login_args
            .iter()
            .copied()
            .map(ToOwned::to_owned)
            .collect()
    } else {
        argv.iter()
            .skip(1)
            .filter_map(Value::as_str)
            .map(ToOwned::to_owned)
            .collect()
    };
    let mut env = BTreeMap::new();
    if let Some(obj) = payload.get("env").and_then(Value::as_object) {
        for (key, value) in obj {
            if let Some(val) = value.as_str() {
                env.insert(key.clone(), val.to_string());
            }
        }
    }
    let env_remove = payload
        .get("envRemove")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let mut cwd = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)?;
    if !cwd.is_dir() {
        if has_isolated_profile_dir {
            return None;
        }
        let fallback_home = resolve_user_home_dir(data_dir);
        if fallback_home.is_dir() {
            cwd = fallback_home;
        }
    }
    let interaction = if is_remote_login {
        setup
            .remote_login_interaction
            .unwrap_or(af_protocol::provider_login::ProviderLoginInteraction::HostTerminal)
    } else {
        setup
            .local_login_interaction
            .unwrap_or(af_protocol::provider_login::ProviderLoginInteraction::HostBrowser)
    };
    let allowed_oauth_origins = setup
        .oauth_origins
        .iter()
        .map(|origin| (origin.host.to_string(), origin.path_prefix.to_string()))
        .collect();
    let allowed_device_verification_origins = setup
        .device_verification_origins
        .iter()
        .map(|origin| (origin.host.to_string(), origin.path_prefix.to_string()))
        .collect();
    Some(crate::provider_login_sessions::ProviderLoginSpec {
        provider_id: provider.id().to_string(),
        official_login_enabled: provider.account_capabilities().official_login,
        binary_name,
        login_args,
        env,
        env_remove,
        cwd,
        interaction,
        rebind,
        allowed_oauth_origins,
        allowed_device_verification_origins,
    })
}

fn map_probe_verification_state(
    raw: &str,
) -> af_protocol::provider_login::ProviderLoginVerificationState {
    match raw {
        "verified" => af_protocol::provider_login::ProviderLoginVerificationState::Verified,
        "needs_login" => af_protocol::provider_login::ProviderLoginVerificationState::NeedsLogin,
        "unsupported" => af_protocol::provider_login::ProviderLoginVerificationState::Unsupported,
        _ => af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
    }
}

struct PostLoginVerifyTarget {
    provider: SupportedProvider,
    account_id: String,
    expected_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    expected_profile_dir: Option<PathBuf>,
}

fn build_post_login_verify_hook(
    db: &std::sync::Arc<af_desk_db::DeskDb>,
    state: &std::sync::Arc<crate::batch2_state::Batch2State>,
    data_dir: &Path,
    target: PostLoginVerifyTarget,
    probe_env: SetupProbeEnv,
) -> crate::provider_login_sessions::VerifyAfterExitHook {
    let verify_db = std::sync::Arc::clone(db);
    let verify_state = std::sync::Arc::clone(state);
    let verify_data_dir = data_dir.to_path_buf();
    let PostLoginVerifyTarget {
        provider,
        account_id: verify_id,
        expected_gen,
        expected_profile_dir,
    } = target;
    Box::new(move || {
        Box::pin(async move {
            let expected = expected_gen.load(std::sync::atomic::Ordering::SeqCst);
            let lookup_id = verify_id.clone();
            let latest_acc =
                match run_db(&verify_db, move |db| db.get_provider_account(&lookup_id)).await {
                    Ok(acc) => acc,
                    Err(_) => {
                        return crate::provider_login_sessions::ProviderLoginVerificationResult {
                        verified: false,
                        verification_state:
                            af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                        reason_code: Some("account_unavailable".to_owned()),
                        message: Some("Account could not be loaded for verification.".to_owned()),
                    };
                    }
                };
            if !latest_acc["archivedAt"].is_null() {
                return crate::provider_login_sessions::ProviderLoginVerificationResult {
                    verified: false,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                    reason_code: Some("account_unavailable".to_owned()),
                    message: Some("Account is archived.".to_owned()),
                };
            }
            let live_provider = latest_acc
                .get("providerKind")
                .and_then(Value::as_str)
                .and_then(|raw| SupportedProvider::from_id(raw).ok());
            if live_provider != Some(provider) {
                return crate::provider_login_sessions::ProviderLoginVerificationResult {
                    verified: false,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                    reason_code: Some("login_attempt_stale".to_owned()),
                    message: Some(
                        "Account provider changed before verification completed.".to_owned(),
                    ),
                };
            }
            if normalized_profile_dir_for_binding(&verify_data_dir, &latest_acc).ok()
                != Some(expected_profile_dir)
            {
                return crate::provider_login_sessions::ProviderLoginVerificationResult {
                    verified: false,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                    reason_code: Some("login_attempt_stale".to_owned()),
                    message: Some(
                        "Account profile directory changed before verification completed."
                            .to_owned(),
                    ),
                };
            }
            let acc_gen = latest_acc
                .get("authGeneration")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if acc_gen.max(0) as u64 != expected {
                return crate::provider_login_sessions::ProviderLoginVerificationResult {
                    verified: false,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                    reason_code: Some("auth_generation_changed".to_owned()),
                    message: Some(
                        "Account auth generation changed before verification completed.".to_owned(),
                    ),
                };
            }
            let mut snapshot =
                probe_subscription_cli_account(provider, &latest_acc, &verify_data_dir, &probe_env)
                    .await;
            snapshot.auth_generation = Some(acc_gen);
            verify_state
                .auth_checks
                .sync_generation(&verify_id, acc_gen);
            pin_persisted_identity_if_present_parts(
                &verify_state.auth_checks,
                &verify_data_dir,
                &verify_id,
            );
            let auth_check_result = snapshot_to_auth_check_result(&verify_id, acc_gen, &snapshot);
            let verify_is_isolated =
                latest_acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
            let all_accounts_for_dup = if verify_is_isolated {
                match run_db(&verify_db, |db| db.list_provider_accounts()).await {
                    Ok(list) => Some(list),
                    Err(_) => {
                        return crate::provider_login_sessions::ProviderLoginVerificationResult {
                            verified: false,
                            verification_state:
                                af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                            reason_code: Some("account_unavailable".to_owned()),
                            message: Some(
                                "Accounts could not be loaded for duplicate verification."
                                    .to_owned(),
                            ),
                        };
                    }
                }
            } else {
                None
            };
            let outcome = verify_state.auth_checks.commit_result_with_guard(
                &verify_id,
                auth_check_result,
                provider.min_usage_fetch_interval_secs(),
                |res| {
                    let all_accounts = all_accounts_for_dup.as_deref()?;
                    find_duplicate_isolated_identity_in_probes(
                        &verify_data_dir,
                        all_accounts,
                        &verify_id,
                        provider.id(),
                        res.identity_subject.as_deref(),
                        res.identity_org.as_deref(),
                    )
                },
            );
            let is_committed = matches!(
                outcome,
                crate::account_auth_runtime::AuthCommitOutcome::Committed(_)
            );
            let committed_verified = matches!(
                outcome,
                crate::account_auth_runtime::AuthCommitOutcome::Committed(ref r)
                    if r.verification_state
                        == crate::account_auth_runtime::AccountVerificationState::Verified
            );
            let failure_reason = match &outcome {
                crate::account_auth_runtime::AuthCommitOutcome::Committed(_) => {
                    snapshot.failure_class.clone()
                }
                crate::account_auth_runtime::AuthCommitOutcome::RejectedOrgMismatch { .. }
                | crate::account_auth_runtime::AuthCommitOutcome::RejectedAccountMismatch {
                    ..
                } => Some("account_org_mismatch".to_owned()),
                crate::account_auth_runtime::AuthCommitOutcome::RejectedDuplicateIdentity {
                    ..
                } => Some("account_identity_duplicate".to_owned()),
                crate::account_auth_runtime::AuthCommitOutcome::RejectedStaleGeneration {
                    ..
                } => Some("auth_generation_changed".to_owned()),
                crate::account_auth_runtime::AuthCommitOutcome::Cancelled => {
                    Some("verification_cancelled".to_owned())
                }
            };
            let snapshot_verification_state =
                map_probe_verification_state(snapshot.effective_verification_state());
            let rejection_message = match &outcome {
                crate::account_auth_runtime::AuthCommitOutcome::RejectedOrgMismatch { .. }
                | crate::account_auth_runtime::AuthCommitOutcome::RejectedAccountMismatch {
                    ..
                } => Some("Account or organization mismatch during verification.".to_owned()),
                crate::account_auth_runtime::AuthCommitOutcome::RejectedDuplicateIdentity {
                    ..
                } => Some(DUPLICATE_IDENTITY_MESSAGE.to_owned()),
                crate::account_auth_runtime::AuthCommitOutcome::RejectedStaleGeneration {
                    ..
                } => Some(
                    "Account auth generation changed before verification completed.".to_owned(),
                ),
                crate::account_auth_runtime::AuthCommitOutcome::Cancelled => {
                    Some("Account verification was cancelled.".to_owned())
                }
                crate::account_auth_runtime::AuthCommitOutcome::Committed(_) => None,
            };
            let message = rejection_message
                .or_else(|| snapshot.error_message.as_deref().map(redact_sensitive_text));
            let persist_outcome = persist_checked_probe_outcome_parts(
                &verify_db,
                &verify_state,
                &verify_data_dir,
                &verify_id,
                acc_gen,
                outcome,
                Some(snapshot),
            )
            .await;
            if persist_outcome == ProbePersistOutcome::DuplicateIdentity {
                provider.clear_account_state(&verify_data_dir, &verify_id);
                return crate::provider_login_sessions::ProviderLoginVerificationResult {
                    verified: false,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                    reason_code: Some("account_identity_duplicate".to_owned()),
                    message: Some(DUPLICATE_IDENTITY_MESSAGE.to_owned()),
                };
            }
            let ok = persist_outcome == ProbePersistOutcome::Verified;
            if ok && committed_verified {
                verify_state
                    .provider_update
                    .clear_auth_flow_window(provider, &verify_id);
                if latest_acc.get("profileIsolation").and_then(Value::as_str)
                    != Some("isolated_dir")
                {
                    verify_state
                        .provider_update
                        .clear_auth_flow_window(provider, &format!("setup:{}", provider.id()));
                }
                return crate::provider_login_sessions::ProviderLoginVerificationResult {
                    verified: true,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::Verified,
                    reason_code: None,
                    message: None,
                };
            }
            let verification_state = if ok && is_committed {
                snapshot_verification_state
            } else {
                af_protocol::provider_login::ProviderLoginVerificationState::Unverified
            };
            crate::provider_login_sessions::ProviderLoginVerificationResult {
                verified: false,
                verification_state,
                reason_code: failure_reason.or_else(|| Some("verification_required".to_owned())),
                message: message
                    .or_else(|| Some("Account verification did not confirm login.".to_owned())),
            }
        })
    })
}

fn build_db_auth_generation_reader(
    db: &std::sync::Arc<af_desk_db::DeskDb>,
    account_id: &str,
) -> crate::provider_login_sessions::AuthGenerationReader {
    let gen_db = std::sync::Arc::clone(db);
    let gen_id = account_id.to_string();
    std::sync::Arc::new(move || {
        gen_db
            .get_provider_account(&gen_id)
            .ok()
            .and_then(|acc| acc.get("authGeneration").and_then(Value::as_u64))
    })
}

async fn handle_provider_login_session(
    ctx: &Batch2Context<'_>,
    b1: &crate::routes_batch1::Batch1Context<'_>,
    id: String,
    req: af_protocol::provider_login::ProviderLoginCommandRequest,
) -> Response<Full<Bytes>> {
    use af_protocol::provider_login::{
        PROVIDER_LOGIN_DEFAULT_TTL_SECS, ProviderLoginCommandRequest,
    };

    let lookup_id = id.clone();
    let (acc_id, kind, auth_generation, account_opt) =
        match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await {
            Ok(acc) => {
                let acc_id = acc["id"].as_str().unwrap_or("").to_string();
                let kind = acc["providerKind"].as_str().unwrap_or("").to_string();
                let auth_gen = acc
                    .get("authGeneration")
                    .and_then(Value::as_i64)
                    .and_then(|g| u64::try_from(g).ok())
                    .unwrap_or(0);
                (acc_id, kind, auth_gen, Some(acc))
            }
            Err(DbError::NotFound { .. }) => {
                let Some(provider) = SupportedProvider::ALL
                    .into_iter()
                    .find(|p| p.descriptor().setup.matches_legacy_account_alias(&id))
                else {
                    return db_error_response(
                        DbError::NotFound {
                            code: "provider_account_not_found",
                            message: format!("No provider account {id}"),
                        },
                        b1,
                    );
                };
                (id.clone(), provider.id().to_string(), 0_u64, None)
            }
            Err(err) => return db_error_response(err, b1),
        };

    let owner_session = match resolve_login_owner_session(ctx) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };
    if is_any_mobile_actor(ctx.actor)
        && account_opt
            .as_ref()
            .is_some_and(account_uses_api_key_or_vault)
    {
        return mobile_secret_account_forbidden(ctx);
    }
    let audit_device_id = resolve_mobile_device_session_id(ctx);

    match req {
        ProviderLoginCommandRequest::CopyCommand { .. } => json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid login-command request payload.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        ProviderLoginCommandRequest::Status { attempt_id } => {
            let canonical_provider = SupportedProvider::from_id(&kind)
                .ok()
                .map(SupportedProvider::id);
            let live_profile_dir = account_opt
                .as_ref()
                .map(|acc| normalized_profile_dir_for_binding(ctx.data_dir, acc));
            let binding = match (canonical_provider, &live_profile_dir) {
                (Some(provider_id), Some(Ok(dir))) => {
                    crate::provider_login_sessions::LoginAttemptBindingCheck::Valid {
                        provider_id,
                        profile_dir: dir.as_deref(),
                    }
                }
                (Some(provider_id), None) => {
                    crate::provider_login_sessions::LoginAttemptBindingCheck::Valid {
                        provider_id,
                        profile_dir: None,
                    }
                }
                _ => crate::provider_login_sessions::LoginAttemptBindingCheck::Invalid,
            };
            match ctx
                .state
                .provider_login_sessions
                .status_with_binding(
                    &acc_id,
                    &attempt_id,
                    &owner_session,
                    auth_generation,
                    binding,
                )
                .await
            {
                Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
                Err(err) => {
                    let (status, code, msg) = err.status_and_code();
                    json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp)
                }
            }
        }
        ProviderLoginCommandRequest::Cancel { attempt_id } => {
            match ctx
                .state
                .provider_login_sessions
                .cancel(&acc_id, &attempt_id, &owner_session, auth_generation)
                .await
            {
                Ok(resp) => {
                    let actor_label = ctx.actor.to_string();
                    let prov_label = kind.clone();
                    let acc_label = acc_id.clone();
                    let dev_label = audit_device_id.clone();
                    let _ = run_db(ctx.db, move |db| {
                        let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                            actor_kind: &actor_label,
                            device_id: dev_label.as_deref(),
                            provider: &prov_label,
                            account_id: Some(&acc_label),
                            project_id: None,
                            session_id: None,
                            action: "login_session_cancel",
                            outcome: "allowed",
                            reason_code: None,
                            auth_generation: Some(auth_generation as i64),
                        });
                        Ok(())
                    })
                    .await;
                    json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => {
                    let (status, code, msg) = err.status_and_code();
                    json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp)
                }
            }
        }
        ProviderLoginCommandRequest::Start { request_id, rebind } => {
            if let Some(rejection) = direct_api_account_capability_rejection(&kind, ctx).await {
                return rejection;
            }
            if let Some(ref acc) = account_opt {
                let auth_mode = acc
                    .get("authMode")
                    .and_then(Value::as_str)
                    .unwrap_or("subscription_cli");
                if auth_mode != "subscription_cli" {
                    let (status, code, msg) =
                        crate::provider_login_sessions::ProviderLoginError::Unsupported
                            .status_and_code();
                    return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
                }
            }
            let Ok(provider) = SupportedProvider::from_id(&kind) else {
                let (status, code, msg) =
                    crate::provider_login_sessions::ProviderLoginError::Unsupported
                        .status_and_code();
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            };
            if !provider.account_capabilities().official_login {
                let (status, code, msg) =
                    crate::provider_login_sessions::ProviderLoginError::Unsupported
                        .status_and_code();
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            }
            if account_opt
                .as_ref()
                .and_then(|acc| acc.get("profileIsolation").and_then(Value::as_str))
                == Some("isolated_dir")
                && !provider.account_capabilities().isolated_multi_profile
            {
                let (status, code, msg) =
                    crate::provider_login_sessions::ProviderLoginError::Unsupported
                        .status_and_code();
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            }
            let validated_profile_dir = if let Some(ref acc) = account_opt {
                match ensure_isolated_profile_dir(ctx.data_dir, acc) {
                    Ok(dir) => dir,
                    Err(err) => return profile_dir_error_response(err, ctx),
                }
            } else {
                None
            };
            let Some(payload) = build_login_command_payload(
                &acc_id,
                &kind,
                ctx.data_dir,
                validated_profile_dir.as_deref(),
            ) else {
                let (status, code, msg) =
                    crate::provider_login_sessions::ProviderLoginError::Unsupported
                        .status_and_code();
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            };
            let probe_env = ctx.state.setup_status_cache.probe_env(ctx.data_dir);
            let Some(spec) = build_login_spec_from_payload(
                provider,
                &payload,
                ctx.data_dir,
                rebind.unwrap_or(false),
                ctx.actor,
                Some(&probe_env),
                validated_profile_dir.is_some(),
            ) else {
                let (status, code, msg) =
                    crate::provider_login_sessions::ProviderLoginError::SpawnFailed(
                        "Login command descriptor is incomplete.",
                    )
                    .status_and_code();
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            };
            let active_gen =
                std::sync::Arc::new(std::sync::atomic::AtomicU64::new(auth_generation));
            let generation_reader = account_opt
                .as_ref()
                .map(|_| build_db_auth_generation_reader(ctx.db, &acc_id));
            let before_new_spawn: Option<crate::provider_login_sessions::BeforeNewSpawnHook> =
                if rebind == Some(true) && account_opt.is_some() {
                    let bump_db = std::sync::Arc::clone(ctx.db);
                    let bump_state = std::sync::Arc::clone(ctx.state);
                    let bump_models = ctx.model_discovery.map(std::sync::Arc::clone);
                    let bump_data_dir = ctx.data_dir.to_path_buf();
                    let bump_id = acc_id.clone();
                    let bump_active_gen = std::sync::Arc::clone(&active_gen);
                    Some(Box::new(move || {
                        Box::pin(async move {
                            let lookup_id = bump_id.clone();
                            let bumped = run_db(&bump_db, move |db| {
                                db.bump_provider_account_auth_generation(&lookup_id)
                            })
                            .await
                            .map_err(|_| {
                                crate::provider_login_sessions::ProviderLoginError::SpawnFailed(
                                    "Failed to advance account auth generation.",
                                )
                            })?;
                            bump_state.auth_checks.invalidate_account(&bump_id, bumped);
                            bump_state.usage_cache.invalidate_account(&bump_id);
                            if let Some(cache) = bump_models {
                                cache.remove_account(&bump_data_dir, &bump_id);
                            }
                            provider.reset_bound_identity_for_rebind(
                                &bump_data_dir,
                                &bump_id,
                                bumped,
                            );
                            clear_probe_bound_identity(&bump_data_dir, &bump_id, bumped);
                            let next_gen = bumped.max(0) as u64;
                            bump_active_gen.store(next_gen, std::sync::atomic::Ordering::SeqCst);
                            Ok(next_gen)
                        })
                    }))
                } else {
                    None
                };
            let bound_profile_dir = if let Some(ref acc) = account_opt {
                match normalized_profile_dir_for_binding(ctx.data_dir, acc) {
                    Ok(dir) => dir,
                    Err(msg) => {
                        return profile_dir_error_response(ProfileDirError::Invalid(msg), ctx);
                    }
                }
            } else {
                None
            };
            let verify_after_exit = account_opt.as_ref().map(|_| {
                build_post_login_verify_hook(
                    ctx.db,
                    ctx.state,
                    ctx.data_dir,
                    PostLoginVerifyTarget {
                        provider,
                        account_id: acc_id.clone(),
                        expected_gen: active_gen,
                        expected_profile_dir: bound_profile_dir.clone(),
                    },
                    probe_env,
                )
            });
            let start_ctx = crate::provider_login_sessions::ProviderLoginStartContext {
                account_id: acc_id.clone(),
                owner_session: owner_session.clone(),
                auth_generation,
                profile_dir: bound_profile_dir,
                spec,
            };
            let allow_mobile_device_code = is_mobile_standard_account_management_enabled(ctx);
            match ctx
                .state
                .provider_login_sessions
                .start_with_options(
                    start_ctx,
                    request_id,
                    crate::provider_login_sessions::ProviderLoginStartOptions {
                        generation_reader,
                        before_new_spawn,
                        verify_after_exit,
                        allow_mobile_device_code,
                    },
                )
                .await
            {
                Ok(resp) => {
                    ctx.state.provider_update.mark_auth_flow_window(
                        provider,
                        &acc_id,
                        PROVIDER_LOGIN_DEFAULT_TTL_SECS,
                    );
                    let actor_label = ctx.actor.to_string();
                    let prov_label = provider.id().to_string();
                    let acc_label = acc_id.clone();
                    let dev_label = audit_device_id.clone();
                    let gen_val = resp.auth_generation.unwrap_or(auth_generation) as i64;
                    let _ = run_db(ctx.db, move |db| {
                        let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                            actor_kind: &actor_label,
                            device_id: dev_label.as_deref(),
                            provider: &prov_label,
                            account_id: Some(&acc_label),
                            project_id: None,
                            session_id: None,
                            action: "login_session_start",
                            outcome: "allowed",
                            reason_code: None,
                            auth_generation: Some(gen_val),
                        });
                        Ok(())
                    })
                    .await;
                    json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => {
                    let (status, code, msg) = err.status_and_code();
                    json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp)
                }
            }
        }
    }
}

async fn handle_provider_account_logout(
    ctx: &Batch2Context<'_>,
    b1: &crate::routes_batch1::Batch1Context<'_>,
    id: String,
) -> Response<Full<Bytes>> {
    if !can_manage_provider_accounts(ctx) {
        if is_any_mobile_actor(ctx.actor) {
            return provider_account_management_forbidden(ctx);
        }
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the Nara owner can log out provider accounts.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let op_lock = ctx.state.account_op_lock(&id);
    let _op_guard = op_lock.lock().await;
    let lookup_id = id.clone();
    let acc = match run_db(ctx.db, move |db| db.get_provider_account(&lookup_id)).await {
        Ok(acc) => acc,
        Err(err) => return db_error_response(err, b1),
    };
    if is_any_mobile_actor(ctx.actor) && account_uses_api_key_or_vault(&acc) {
        return mobile_secret_account_forbidden(ctx);
    }
    let kind = acc
        .get("providerKind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let auth_mode = acc
        .get("authMode")
        .and_then(Value::as_str)
        .unwrap_or("subscription_cli");
    let resolved = SupportedProvider::from_id(kind).ok();
    let Some(provider) =
        resolved.filter(|p| auth_mode == "subscription_cli" && p.supports_individual_logout())
    else {
        let prov_str = if kind.is_empty() {
            "unknown".to_string()
        } else {
            kind.to_string()
        };
        let audit_id = id.clone();
        let audit_actor = ctx.actor.to_string();
        let audit_device_id = resolve_mobile_device_session_id(ctx);
        let acc_gen = acc.get("authGeneration").and_then(Value::as_i64);
        let _ = run_db(ctx.db, move |db| {
            let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                actor_kind: &audit_actor,
                device_id: audit_device_id.as_deref(),
                provider: &prov_str,
                account_id: Some(&audit_id),
                project_id: None,
                session_id: None,
                action: "account_logout",
                outcome: "denied",
                reason_code: Some("account_logout_unsupported"),
                auth_generation: acc_gen,
            });
            Ok(())
        })
        .await;
        return json_error_opts(
            StatusCode::CONFLICT,
            "account_logout_unsupported",
            "이 계정은 공식 프로필 단위 개별 로그아웃을 지원하지 않습니다",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let logout_provider_guard = provider.acquire_logout_guard(ctx.data_dir, &id).await;

    let _logout_in_progress_guard = ctx.state.begin_account_logout(&id);
    let active_in_memory = ctx
        .state
        .active_account_turns
        .lock()
        .ok()
        .map(|guard| {
            guard
                .values()
                .flat_map(|sessions| sessions.values())
                .filter(|aid| aid.as_str() == id.as_str())
                .count() as u64
        })
        .unwrap_or(0);
    let check_id = id.clone();
    let check_provider = provider.id().to_string();
    let now_ts = now_iso();
    let blocking_reason = run_db(ctx.db, move |db| {
        let impact = db.get_provider_account_impact(&check_id, true)?;
        if impact.blocking_work.running_turns.max(active_in_memory) > 0 {
            return Ok(Some("turn_running"));
        }
        if impact.blocking_work.pending_approvals > 0 {
            return Ok(Some("approval_pending"));
        }
        let accounts = db.list_provider_accounts()?;
        let fallback_default_is_target =
            select_active_account_for_provider(&accounts, &check_provider, None)
                .and_then(|a| a.get("id").and_then(Value::as_str).map(ToString::to_string))
                .as_deref()
                == Some(check_id.as_str());
        let sessions = db.list_sessions(None, None, None, false)?;
        let mut account_session_ids = Vec::new();
        for s in &sessions {
            let matches_account = s.account_id.as_deref() == Some(check_id.as_str())
                || (s.account_id.is_none()
                    && SupportedProvider::from_id(&s.provider)
                        == SupportedProvider::from_id(&check_provider)
                    && fallback_default_is_target);
            if !matches_account {
                continue;
            }
            if s.status.eq_ignore_ascii_case("running") || db.has_active_session_turn(&s.id)? {
                if db.active_turns_carry_own_login(&s.id)? {
                    continue;
                }
                return Ok(Some("turn_running"));
            }
            account_session_ids.push(s.id.clone());
        }
        let pending = db.list_session_tool_approvals(None, Some("pending"), &now_ts)?;
        if pending
            .iter()
            .any(|row| account_session_ids.iter().any(|sid| sid == &row.session_id))
        {
            return Ok(Some("approval_pending"));
        }
        Ok(None)
    })
    .await;

    match blocking_reason {
        Ok(Some(reason)) => {
            return json_response_opts(
                StatusCode::CONFLICT,
                &json!({
                    "error": {
                        "code": "account_switch_blocked",
                        "message": "이 계정에 진행 중인 작업 또는 승인 대기가 있어 로그아웃을 보류했습니다",
                        "blockReason": reason,
                    }
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Ok(None) => {}
        Err(err) => return db_error_response(err, b1),
    }

    let probe_env = SetupProbeEnv::for_production(ctx.data_dir);
    let isolated = acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    let profile_dir = if isolated {
        match ensure_isolated_profile_dir(ctx.data_dir, &acc) {
            Ok(dir) => dir,
            Err(err) => return profile_dir_error_response(err, ctx),
        }
    } else {
        None
    };
    let logout_req = crate::providers::RouteAccountLogoutRequest {
        data_dir: ctx.data_dir,
        account_id: &id,
        account: &acc,
        isolated,
        profile_dir: profile_dir.as_deref(),
        probe_env: &probe_env,
        guard: &logout_provider_guard,
    };
    let (provider_gen, mut logged_out_snapshot) =
        match provider.logout_account_for_route(&logout_req).await {
            crate::providers::RouteAccountLogoutOutcome::LoggedOut {
                auth_generation,
                snapshot,
            } => (auth_generation, *snapshot),
            crate::providers::RouteAccountLogoutOutcome::Unsupported(msg) => {
                return json_error_opts(
                    StatusCode::CONFLICT,
                    "account_logout_unsupported",
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            crate::providers::RouteAccountLogoutOutcome::Failed {
                status,
                code,
                message,
            } => {
                return json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp);
            }
        };

    let logout_id = id.clone();
    let prov_id = provider.id().to_string();
    let audit_actor = ctx.actor.to_string();
    let audit_device_id = resolve_mobile_device_session_id(ctx);
    let next_gen = match run_db(ctx.db, move |db| {
        let next_generation = db.bump_provider_account_auth_generation_at_least(
            &logout_id,
            provider_gen.unwrap_or(0),
        )?;
        let _ = db.clear_account_from_project_defaults(&logout_id)?;
        let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
            actor_kind: &audit_actor,
            device_id: audit_device_id.as_deref(),
            provider: &prov_id,
            account_id: Some(&logout_id),
            project_id: None,
            session_id: None,
            action: "account_logout",
            outcome: "allowed",
            reason_code: None,
            auth_generation: Some(next_generation),
        });
        Ok(next_generation)
    })
    .await
    {
        Ok(g) => g,
        Err(err) => return db_error_response(err, b1),
    };
    ctx.state.auth_checks.invalidate_account(&id, next_gen);
    ctx.state.usage_cache.invalidate_account(&id);
    if let Some(cache) = ctx.model_discovery {
        cache.remove_account(ctx.data_dir, &id);
    }
    logged_out_snapshot.auth_generation = Some(next_gen);
    persist_probe_entry(ctx.data_dir, &id, &logged_out_snapshot);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "accountId": id,
            "authGeneration": next_gen,
            "verificationState": logged_out_snapshot.effective_verification_state(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

const CONTRACT_SECRET_KEYS: [&str; 5] = [
    "elevenlabs.apiKey",
    "openai.apiKey",
    "gemini.apiKey",
    "anthropic.apiKey",
    "github.token",
];

fn is_provider_secret_key(key: &str) -> bool {
    let Some(slug) = key
        .strip_prefix("provider.")
        .and_then(|rest| rest.strip_suffix(".apiKey"))
    else {
        return false;
    };
    let bytes = slug.as_bytes();
    (1..=63).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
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
    let mut map = read_secrets_map_strict(ctx.data_dir).map_err(|_| ())?;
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
    let mut map = read_secrets_map_strict(ctx.data_dir).map_err(|_| ())?;
    if map.remove(key).is_none() {
        return Ok(());
    }
    write_secrets_map(ctx.data_dir, &map)
}

fn write_secrets_map(data_dir: &Path, map: &BTreeMap<String, String>) -> Result<(), ()> {
    let encoded = serde_json::to_vec_pretty(map).map_err(|_| ())?;
    write_private_json_file(
        data_dir,
        crate::provider_secrets_store::SECRETS_FILE_NAME,
        &encoded,
    )
    .map_err(|_| ())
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
    fn make_test_symlink(target: &std::path::Path, link: &std::path::Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ensure_isolated_profile_dir_rejects_symlinks_and_enforces_0700() {
        use std::os::unix::fs::PermissionsExt;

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
        make_test_symlink(&outside, &sym_leaf);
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

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_subscription_cli_reports_missing_needs_login_expiring_and_ready() {
        use std::os::unix::fs::PermissionsExt;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-g30-cli-unit-{nanos}"));
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&home_dir).unwrap();

        let env = crate::setup_status::SetupProbeEnv::for_isolated_path(
            bin_dir.clone(),
            home_dir.clone(),
            std::time::Duration::from_secs(2),
        );
        let claude_acc = json!({
            "id": "c-iso",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/c-iso",
            "enabled": true,
        });

        let missing = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Claude,
            &claude_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(missing.auth_state, "not_connected");
        assert!(missing.error_message.is_some());

        let write_bin = |name: &str, body: &str| {
            let path = bin_dir.join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };

        let claude_script = format!(
            r#"#!/bin/sh
set -eu
[ "$1" = "auth" ] && [ "$2" = "status" ]
[ -n "${{CLAUDE_CONFIG_DIR:-}}" ]
if [ "${{CLAUDE_CONFIG_DIR:-}}" != "{}/profiles/c-iso" ]; then
  echo '{{"loggedIn":false,"authMethod":"none","configDirectory":"'"$CLAUDE_CONFIG_DIR"'"}}'
  exit 0
fi
if [ -f "$CLAUDE_CONFIG_DIR/expiring" ]; then
  IFS= read -r EXP < "$CLAUDE_CONFIG_DIR/expiring"
  printf '{{"loggedIn":true,"email":"ok@example.com","loginExpiresAt":"%s"}}\n' "$EXP"
  exit 0
fi
if [ -f "$CLAUDE_CONFIG_DIR/ready" ]; then
  echo '{{"loggedIn":true,"email":"ok@example.com","loginExpiresAt":"2099-01-01T00:00:00Z"}}'
  exit 0
fi
echo '{{"loggedIn":false,"email":"need@example.com"}}'
exit 1
"#,
            data_dir.display()
        );
        write_bin("claude", &claude_script);

        let needs_login = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Claude,
            &claude_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(needs_login.auth_state, "needs_login");
        assert_eq!(
            needs_login.account_email.as_deref(),
            Some("need@example.com")
        );

        let iso_dir = data_dir.join("profiles/c-iso");
        let soon = (chrono::Utc::now() + chrono::Duration::hours(12)).to_rfc3339();
        std::fs::write(iso_dir.join("expiring"), format!("{soon}\n")).unwrap();
        let expiring = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Claude,
            &claude_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(expiring.auth_state, "expiring");
        assert_eq!(expiring.account_email.as_deref(), Some("ok@example.com"));

        std::fs::remove_file(iso_dir.join("expiring")).unwrap();
        std::fs::write(iso_dir.join("ready"), "1").unwrap();
        let ready = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Claude,
            &claude_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(ready.auth_state, "ready");
        assert_eq!(ready.account_email.as_deref(), Some("ok@example.com"));
        assert!(ready.error_message.is_none());

        let agy_marker = root.join("agy-called");
        write_bin(
            "agy",
            &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", agy_marker.display()),
        );
        let agy_acc = json!({
            "id": "a-iso",
            "providerKind": "agy",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/a-iso",
            "enabled": true,
        });
        let agy_uninit = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Agy,
            &agy_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(agy_uninit.auth_state, "needs_login");
        assert_eq!(agy_uninit.quota_status.as_deref(), Some("manual_only"));
        assert!(!agy_marker.exists());

        let profile = data_dir.join("profiles/a-iso");
        let legacy = profile.join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(profile.join("settings.json"), "{}").unwrap();
        std::fs::write(legacy.join("installation_id"), "legacy").unwrap();
        let legacy_probe = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Agy,
            &agy_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(legacy_probe.auth_state, "needs_login");
        let state = crate::agy_account::isolated_acp_home(&profile)
            .unwrap()
            .join("review");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("installation_id"), "managed").unwrap();
        let agy_init = super::probe_subscription_cli_account(
            crate::providers::SupportedProvider::Agy,
            &agy_acc,
            &data_dir,
            &env,
        )
        .await;
        assert_eq!(agy_init.auth_state, "unknown");
        assert!(!agy_marker.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn probe_http_endpoint_reports_closed_port_auth_required_and_ready() {
        use http::StatusCode;
        use http_body_util::Full;
        use hyper::body::Incoming;
        use hyper::service::service_fn;
        use hyper::{Request, Response};
        use hyper_util::rt::TokioIo;
        use tokio::net::TcpListener;

        let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = unused.local_addr().unwrap().port();
        drop(unused);

        let closed = super::probe_http_endpoint_account(
            "ollama",
            "local_none",
            Some(&format!("http://127.0.0.1:{closed_port}")),
            None,
        )
        .await;
        assert_eq!(closed.auth_state, "error");
        assert!(closed.error_message.is_some());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(
                            io,
                            service_fn(|req: Request<Incoming>| async move {
                                let status = match req.uri().path() {
                                    "/api/tags" => StatusCode::OK,
                                    "/v1/models" => {
                                        let auth = req
                                            .headers()
                                            .get("authorization")
                                            .and_then(|v| v.to_str().ok());
                                        if auth == Some("Bearer sk-valid-test-token") {
                                            StatusCode::OK
                                        } else {
                                            StatusCode::UNAUTHORIZED
                                        }
                                    }
                                    _ => StatusCode::NOT_FOUND,
                                };
                                Ok::<_, hyper::Error>(
                                    Response::builder()
                                        .status(status)
                                        .body(Full::new(bytes::Bytes::new()))
                                        .unwrap(),
                                )
                            }),
                        )
                        .await;
                });
            }
        });

        let ok_ollama = super::probe_http_endpoint_account(
            "ollama",
            "local_none",
            Some(&format!("http://127.0.0.1:{port}")),
            None,
        )
        .await;
        assert_eq!(ok_ollama.auth_state, "ready");
        assert!(ok_ollama.error_message.is_none());

        let unauth_compat = super::probe_http_endpoint_account(
            "openai_compat",
            "local_none",
            Some(&format!("http://127.0.0.1:{port}")),
            None,
        )
        .await;
        assert_eq!(unauth_compat.auth_state, "needs_login");

        let ok_compat = super::probe_http_endpoint_account(
            "openai_compat",
            "api_key",
            Some(&format!("http://127.0.0.1:{port}")),
            Some("sk-valid-test-token"),
        )
        .await;
        assert_eq!(ok_compat.auth_state, "ready");

        task.abort();
    }

    #[test]
    fn build_account_quota_snapshot_ignores_stale_and_expired_windows_when_fresh_present() {
        let mk_window = |window_id: &str,
                         status: &str,
                         stale: bool,
                         used: Option<f64>,
                         resets_at: Option<&str>| {
            af_desk_db::RateLimitWindowRecord {
                account_id: "acct-1".to_string(),
                account_label: None,
                provider: "claude".to_string(),
                window_id: window_id.to_string(),
                label: window_id.to_string(),
                status: status.to_string(),
                used_percent: used,
                used_percent_at: None,
                resets_at: resets_at.map(ToString::to_string),
                window_minutes: None,
                observed_at: "2026-12-07T00:00:00Z".to_string(),
                stale,
                session_id: None,
            }
        };

        let now = chrono::DateTime::parse_from_rfc3339("2026-12-08T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let mixed = vec![
            mk_window(
                "5h",
                "limited",
                true,
                Some(100.0),
                Some("2026-12-06T00:00:00Z"),
            ),
            mk_window(
                "7d-old",
                "expired",
                false,
                Some(100.0),
                Some("2026-12-05T00:00:00Z"),
            ),
            mk_window("7d", "ok", false, Some(25.0), Some("2026-12-10T00:00:00Z")),
        ];
        let snap = super::build_account_quota_snapshot_at(Some(&mixed), None, now);
        assert_eq!(snap["status"], "ok");
        assert_eq!(snap["worstRemainingPercent"], 75.0);
        assert_eq!(snap["resetsAt"], "2026-12-10T00:00:00Z");
        assert_eq!(snap["limitingWindowId"], "7d");
        assert_eq!(snap["limitingRemainingPercent"], 75.0);
        assert_eq!(snap["limitingResetsAt"], "2026-12-10T00:00:00Z");
        assert_eq!(snap["earliestResetsAt"], "2026-12-10T00:00:00Z");

        let only_expired = vec![mk_window(
            "5h",
            "expired",
            false,
            Some(100.0),
            Some("2026-12-06T00:00:00Z"),
        )];
        let stale_snap = super::build_account_quota_snapshot_at(Some(&only_expired), None, now);
        assert_eq!(stale_snap["status"], "expired");
        assert!(stale_snap["worstRemainingPercent"].is_null());
        assert!(stale_snap["resetsAt"].is_null());
        assert!(stale_snap["limitingWindowId"].is_null());
        assert!(stale_snap["limitingRemainingPercent"].is_null());
        assert!(stale_snap["limitingResetsAt"].is_null());
        assert!(stale_snap["earliestResetsAt"].is_null());
    }

    #[test]
    fn legacy_default_agy_probe_account_preserves_generation_zero_windows() {
        let now = chrono::Utc::now();
        let reset = (now + chrono::TimeDelta::hours(4)).to_rfc3339();
        let observed = (now - chrono::TimeDelta::minutes(1)).to_rfc3339();
        let legacy = super::build_default_legacy_probe_account(
            "default:agy",
            crate::providers::SupportedProvider::Agy,
        );
        assert_eq!(legacy["authGeneration"], 0);
        let mut status_ctx = super::AccountStatusContext {
            secrets_map: std::collections::BTreeMap::new(),
            direct_ready: std::collections::HashSet::new(),
            probes_map: std::collections::BTreeMap::new(),
            windows_by_account: std::collections::HashMap::new(),
            window_meta: std::collections::HashMap::new(),
            usage_snapshots: std::collections::HashMap::new(),
            account_generations: std::collections::HashMap::new(),
        };
        status_ctx.windows_by_account.insert(
            "default:agy".to_string(),
            vec![af_desk_db::RateLimitWindowRecord {
                account_id: "default:agy".to_string(),
                account_label: None,
                provider: "agy".to_string(),
                window_id: "weekly".to_string(),
                label: "Weekly".to_string(),
                status: "ok".to_string(),
                used_percent: Some(38.0),
                used_percent_at: Some(observed.clone()),
                resets_at: Some(reset.clone()),
                window_minutes: None,
                observed_at: observed.clone(),
                stale: false,
                session_id: None,
            }],
        );
        status_ctx.window_meta.insert(
            (
                "agy".to_string(),
                "default:agy".to_string(),
                "weekly".to_string(),
            ),
            crate::quota_summary::WindowScopeMeta {
                auth_generation: 0,
                observation_source: af_protocol::RateLimitObservationSource::OfficialCli,
                observed_at: observed,
            },
        );
        let wrapped = super::wrap_provider_account_with_status(legacy, &status_ctx);
        assert_eq!(wrapped["status"]["authGeneration"], 0);
        assert_eq!(wrapped["status"]["quotaSnapshot"]["authGeneration"], 0);
        assert_eq!(
            wrapped["status"]["quotaSnapshot"]["limitingWindowId"],
            "weekly"
        );
        assert_eq!(
            wrapped["status"]["quotaSnapshot"]["limitingRemainingPercent"],
            62.0
        );
        assert_eq!(wrapped["status"]["quotaSnapshot"]["resetsAt"], reset);
        assert_eq!(wrapped["status"]["usage"]["authGeneration"], 0);
        assert_eq!(wrapped["status"]["usage"]["dataSource"], "official_cli");
        assert_eq!(wrapped["status"]["usage"]["validity"], "fresh");
        assert_eq!(wrapped["status"]["usage"]["limitingRemainingPercent"], 62.0);
    }

    #[test]
    fn provider_account_quota_snapshot_serializes_window_minutes_only_when_present() {
        let now = chrono::Utc::now();
        let observed = (now - chrono::TimeDelta::minutes(1)).to_rfc3339();
        let reset = (now + chrono::TimeDelta::hours(4)).to_rfc3339();
        let legacy = super::build_default_legacy_probe_account(
            "default:agy",
            crate::providers::SupportedProvider::Agy,
        );
        let mut status_ctx = super::AccountStatusContext {
            secrets_map: std::collections::BTreeMap::new(),
            direct_ready: std::collections::HashSet::new(),
            probes_map: std::collections::BTreeMap::new(),
            windows_by_account: std::collections::HashMap::new(),
            window_meta: std::collections::HashMap::new(),
            usage_snapshots: std::collections::HashMap::new(),
            account_generations: std::collections::HashMap::new(),
        };
        status_ctx.windows_by_account.insert(
            "default:agy".to_string(),
            vec![
                af_desk_db::RateLimitWindowRecord {
                    account_id: "default:agy".to_string(),
                    account_label: None,
                    provider: "agy".to_string(),
                    window_id: "5h".to_string(),
                    label: "5h".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(25.0),
                    used_percent_at: Some(observed.clone()),
                    resets_at: Some(reset.clone()),
                    window_minutes: Some(300),
                    observed_at: observed.clone(),
                    stale: false,
                    session_id: None,
                },
                af_desk_db::RateLimitWindowRecord {
                    account_id: "default:agy".to_string(),
                    account_label: None,
                    provider: "agy".to_string(),
                    window_id: "weekly".to_string(),
                    label: "Weekly".to_string(),
                    status: "ok".to_string(),
                    used_percent: Some(40.0),
                    used_percent_at: Some(observed.clone()),
                    resets_at: Some(reset),
                    window_minutes: None,
                    observed_at: observed,
                    stale: false,
                    session_id: None,
                },
            ],
        );
        let wrapped = super::wrap_provider_account_with_status(legacy, &status_ctx);
        let windows = wrapped["status"]["quotaSnapshot"]["windows"]
            .as_array()
            .expect("quotaSnapshot.windows array");
        let with_minutes = windows
            .iter()
            .find(|w| w["windowId"] == "5h")
            .expect("5h window");
        assert_eq!(with_minutes["windowMinutes"], 300);
        let without_minutes = windows
            .iter()
            .find(|w| w["windowId"] == "weekly")
            .expect("weekly window");
        assert!(without_minutes.get("windowMinutes").is_none());
    }

    #[test]
    fn update_semver_and_changelog_section_extractors_work() {
        assert!(super::is_newer_version("1.2.0", "1.1.9"));
        assert!(super::is_newer_version("v1.2.0", "1.2.0-rc.1"));
        assert!(super::is_newer_version("0.7.15+build.42", "0.7.14"));
        assert!(!super::is_newer_version("0.7.15+build.2", "0.7.15+build.1"));
        assert!(!super::is_newer_version("1.2.0-rc.1", "1.2.0"));
        assert!(!super::is_newer_version("1.2.0", "1.2.0"));
        assert!(!super::is_newer_version("0.7.15", "unknown"));
        assert!(!super::is_newer_version("0.7.15", "dev"));
        assert!(!super::is_newer_version("0.7.15", ""));
        assert!(!super::is_newer_version("not-a-version", "0.7.14"));
        assert!(!super::is_newer_version("invalid", "0.0.0-dev"));
        assert!(super::parse_strict_semver("0.7.15+20261213").is_some());
        assert!(super::parse_strict_semver("0.7.15+").is_none());
        assert!(super::parse_strict_semver("0.7.15-").is_none());
        assert!(super::parse_strict_semver("1.2.3.4").is_none());

        let md = "## [1.4.0] - 2026-12-07\n- First bullet\n* Second bullet\n\n## [V1.5.0]\n- Uppercase heading\n\n## [1.3.0]\n- Older bullet\n";
        let sec = super::extract_changelog_section(md, "v1.4.0").expect("extract section");
        assert_eq!(sec, "- First bullet\n* Second bullet");
        let sec_upper =
            super::extract_changelog_section(md, "V1.5.0").expect("extract uppercase section");
        assert_eq!(sec_upper, "- Uppercase heading");
        assert!(super::extract_changelog_section(md, "9.9.9").is_none());
        assert_eq!(
            super::normalize_update_notes_version("V1.5.0").as_deref(),
            Some("1.5.0")
        );
        assert!(super::normalize_update_notes_version("1.4.0/../../etc").is_none());
        assert_eq!(
            super::extract_markdown_bullets(&sec),
            vec![json!("First bullet"), json!("Second bullet")]
        );
    }

    #[test]
    fn validate_remote_update_payload_rejects_mismatched_target_channel_and_unrolled() {
        let valid = json!({
            "product": "agentflow-desk",
            "platform": "macos",
            "channel": "stable",
            "available": true,
            "version": "v0.7.15+20261213",
            "notes": ["Fix reply focus"]
        });
        let (ver, notes) = super::validate_remote_update_payload(&valid, "stable", "macos")
            .expect("valid payload");
        assert_eq!(ver, "0.7.15+20261213");
        assert_eq!(notes, vec![json!("Fix reply focus")]);

        let fallback_version = json!({ "latest": null, "version": "0.7.15" });
        let (ver_fb, _) =
            super::validate_remote_update_payload(&fallback_version, "stable", "macos")
                .expect("fallback to version");
        assert_eq!(ver_fb, "0.7.15");

        let fallback_tag = json!({ "latest": "", "version": "   ", "tag_name": "V0.7.15" });
        let (ver_tag, _) = super::validate_remote_update_payload(&fallback_tag, "stable", "macos")
            .expect("fallback to tag_name");
        assert_eq!(ver_tag, "0.7.15");

        let wrong_product = json!({ "product": "other-app", "version": "0.7.15" });
        assert!(
            super::validate_remote_update_payload(&wrong_product, "stable", "macos")
                .unwrap_err()
                .contains("제품 대상")
        );

        let wrong_platform = json!({ "platform": "ios", "version": "0.7.15" });
        assert!(
            super::validate_remote_update_payload(&wrong_platform, "stable", "macos")
                .unwrap_err()
                .contains("플랫폼 대상")
        );

        let null_platform_fallback =
            json!({ "platform": null, "targetPlatform": "ios", "version": "0.7.15" });
        assert!(
            super::validate_remote_update_payload(&null_platform_fallback, "stable", "macos")
                .unwrap_err()
                .contains("플랫폼 대상")
        );

        let empty_platform_fallback =
            json!({ "platform": "", "os": "android", "version": "0.7.15" });
        assert!(
            super::validate_remote_update_payload(&empty_platform_fallback, "stable", "macos")
                .unwrap_err()
                .contains("플랫폼 대상")
        );

        let wrong_channel = json!({ "channel": "canary", "version": "0.7.15" });
        assert!(
            super::validate_remote_update_payload(&wrong_channel, "stable", "macos")
                .unwrap_err()
                .contains("채널")
        );

        for unrolled in [
            json!({ "version": "0.7.15", "available": false }),
            json!({ "version": "0.7.15", "rolloutAvailable": false }),
            json!({ "version": "0.7.15", "eligible": false }),
            json!({ "version": "0.7.15", "rolloutPercent": 0 }),
            json!({ "version": "0.7.15", "status": "not_rolled_out" }),
        ] {
            assert!(
                super::validate_remote_update_payload(&unrolled, "stable", "macos")
                    .unwrap_err()
                    .contains("아직 배포되지 않았습니다"),
                "expected unrolled error for {unrolled}"
            );
        }

        for bad_semver in [
            json!({ "version": "dev-latest" }),
            json!({ "version": "vv0.7.15" }),
            json!({ "version": "Vv0.7.15" }),
        ] {
            assert!(
                super::validate_remote_update_payload(&bad_semver, "stable", "macos")
                    .unwrap_err()
                    .contains("버전 형식"),
                "expected semver error for {bad_semver}"
            );
        }
    }

    #[tokio::test]
    async fn fetch_remote_update_check_reads_mock_http_feed() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"version":"v2.5.0","notes":["Feature A"]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let cache =
            super::fetch_remote_update_check(&format!("http://127.0.0.1:{port}/latest.json"))
                .await
                .expect("fetch update feed");
        assert_eq!(cache.latest.as_deref(), Some("2.5.0"));
        assert!(cache.checked_at.is_some());
        assert_eq!(cache.last_success_at, cache.checked_at);
        assert!(cache.last_error_at.is_none());
        assert_eq!(cache.notes, vec![json!("Feature A")]);
    }

    #[tokio::test]
    async fn refresh_update_check_separates_last_success_from_failure_and_ignores_late_response() {
        use std::sync::Arc;
        use std::time::{SystemTime, UNIX_EPOCH};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::sync::Notify;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("af-upd-unit-{}-{nanos}", std::process::id()));
        let nested_uncreated = dir.join("missing-a").join("missing-b");
        let key_before_create = super::normalize_update_cache_key(&nested_uncreated);
        std::fs::create_dir_all(&nested_uncreated).expect("mkdir nested");
        let key_after_create = super::normalize_update_cache_key(&nested_uncreated);
        assert_eq!(key_before_create, key_after_create);

        let unconfigured = super::refresh_update_check_cache(&dir, None, "stable", "macos").await;
        assert!(unconfigured.latest.is_none());
        assert!(unconfigured.checked_at.is_none());
        assert_eq!(unconfigured.channel.as_deref(), Some("stable"));
        assert!(unconfigured.last_error_at.is_some());
        assert!(unconfigured.error.is_some());

        let non_http = super::refresh_update_check_cache(
            &dir,
            Some("https://releases.invalid/latest.json"),
            "stable",
            "macos",
        )
        .await;
        assert!(non_http.latest.is_none());
        assert!(
            non_http
                .error
                .as_deref()
                .is_some_and(|e| e.contains("HTTP"))
        );

        for remote_url in [
            "http://example.com/latest.json",
            "http://169.254.169.254/latest.json",
        ] {
            let non_loopback =
                super::refresh_update_check_cache(&dir, Some(remote_url), "stable", "macos").await;
            assert!(non_loopback.latest.is_none());
            assert!(
                non_loopback
                    .error
                    .as_deref()
                    .is_some_and(|e| e.contains("루프백")),
                "expected loopback rejection for {remote_url}: {non_loopback:?}"
            );
        }

        let closed_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind closed");
        let closed_port = closed_listener.local_addr().expect("addr").port();
        drop(closed_listener);
        let offline = super::refresh_update_check_cache(
            &dir,
            Some(&format!("http://127.0.0.1:{closed_port}/latest.json")),
            "stable",
            "macos",
        )
        .await;
        assert!(offline.latest.is_none());
        assert!(
            offline
                .error
                .as_deref()
                .is_some_and(|e| e.contains("연결 실패"))
        );

        let slow_started = Arc::new(Notify::new());
        let slow_release = Arc::new(Notify::new());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let started_srv = Arc::clone(&slow_started);
        let release_srv = Arc::clone(&slow_release);
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let started_conn = Arc::clone(&started_srv);
                let release_conn = Arc::clone(&release_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, body) = match path {
                        "/ok-1" => (
                            "200 OK",
                            r#"{"version":"1.5.0","channel":"stable","platform":"macos","notes":["First"]}"#,
                        ),
                        "/fail-503" => ("503 Service Unavailable", r#"{"error":"down"}"#),
                        "/slow-old" => {
                            started_conn.notify_one();
                            release_conn.notified().await;
                            (
                                "200 OK",
                                r#"{"version":"1.4.0","channel":"stable","platform":"macos","notes":["Stale"]}"#,
                            )
                        }
                        "/fast-new" => (
                            "200 OK",
                            r#"{"version":"2.0.0","channel":"stable","platform":"macos","notes":["Fresh"]}"#,
                        ),
                        _ => ("404 Not Found", "{}"),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let ok1 = super::refresh_update_check_cache(
            &dir,
            Some(&format!("http://127.0.0.1:{port}/ok-1")),
            "stable",
            "macos",
        )
        .await;
        assert_eq!(ok1.latest.as_deref(), Some("1.5.0"));
        assert!(ok1.error.is_none());
        let first_checked_at = ok1.checked_at.clone().expect("checked_at");

        let failed = super::refresh_update_check_cache(
            &dir,
            Some(&format!("http://127.0.0.1:{port}/fail-503")),
            "stable",
            "macos",
        )
        .await;
        assert_eq!(failed.latest.as_deref(), Some("1.5.0"));
        assert_eq!(
            failed.checked_at.as_deref(),
            Some(first_checked_at.as_str())
        );
        assert_eq!(
            failed.last_success_at.as_deref(),
            Some(first_checked_at.as_str())
        );
        assert!(failed.last_error_at.is_some());
        assert!(
            failed
                .error
                .as_deref()
                .is_some_and(|e| e.contains("HTTP 503"))
        );

        let dir_slow = dir.clone();
        let slow_url = format!("http://127.0.0.1:{port}/slow-old");
        let slow_handle = tokio::spawn(async move {
            super::refresh_update_check_cache(&dir_slow, Some(&slow_url), "stable", "macos").await
        });
        slow_started.notified().await;

        let fast = super::refresh_update_check_cache(
            &dir,
            Some(&format!("http://127.0.0.1:{port}/fast-new")),
            "stable",
            "macos",
        )
        .await;
        assert_eq!(fast.latest.as_deref(), Some("2.0.0"));
        assert!(fast.error.is_none());

        slow_release.notify_one();
        let late = slow_handle.await.expect("slow join");
        assert_eq!(late.latest.as_deref(), Some("2.0.0"));
        assert!(late.error.is_none());

        let persisted = super::read_update_check_cache(&dir);
        assert_eq!(persisted.latest.as_deref(), Some("2.0.0"));
        assert_eq!(persisted.channel.as_deref(), Some("stable"));
        assert!(super::cache_channel_matches(&persisted, "stable"));
        assert!(!super::cache_channel_matches(&persisted, "canary"));
        assert!(persisted.error.is_none());
        assert_eq!(persisted.notes, vec![json!("Fresh")]);

        let legacy_no_channel = super::UpdateCheckCache {
            latest: Some("1.3.0".to_string()),
            channel: None,
            ..Default::default()
        };
        assert!(super::cache_channel_matches(&legacy_no_channel, "stable"));
        assert!(!super::cache_channel_matches(&legacy_no_channel, "canary"));

        srv.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn login_command_route_enforces_access_control_validation_and_compat() {
        let dir = std::env::temp_dir().join(format!(
            "af-d20-s1-route-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("data dir");
        let db_path = dir.join("desk.db");
        let migrations_dir = af_desk_db::test_support::migrations_dir();
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&db_path, Some(&migrations_dir)).expect("open db"),
        );
        struct FakeLoginRunner;

        impl crate::provider_login_sessions::ProviderLoginRunner for FakeLoginRunner {
            fn spawn_login(
                &self,
                ctx: &crate::provider_login_sessions::ProviderLoginStartContext,
            ) -> Result<
                crate::provider_login_sessions::ProviderLoginSpawned,
                crate::provider_login_sessions::ProviderLoginError,
            > {
                if !ctx.spec.official_login_enabled {
                    return Err(crate::provider_login_sessions::ProviderLoginError::Unsupported);
                }
                Ok(crate::provider_login_sessions::ProviderLoginSpawned {
                    interaction: ctx.spec.interaction,
                    verification_state:
                        af_protocol::provider_login::ProviderLoginVerificationState::NeedsLogin,
                    device_user_code: None,
                    pgid: None,
                    child: None,
                })
            }

            fn verify_after_exit(
                &self,
                _ctx: &crate::provider_login_sessions::ProviderLoginStartContext,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<
                            Output = crate::provider_login_sessions::ProviderLoginVerificationResult,
                        > + Send
                        + '_,
                >,
            >{
                Box::pin(async {
                    crate::provider_login_sessions::ProviderLoginVerificationResult {
                        verified: false,
                        verification_state:
                            af_protocol::provider_login::ProviderLoginVerificationState::Unverified,
                        reason_code: Some("verification_required".to_owned()),
                        message: None,
                    }
                })
            }
        }

        let state = std::sync::Arc::new(
            crate::batch2_state::Batch2State::default().with_provider_login_sessions(
                std::sync::Arc::new(
                    crate::provider_login_sessions::ProviderLoginSessionManager::new(
                        std::sync::Arc::new(FakeLoginRunner),
                        std::time::Duration::from_secs(60),
                        std::time::Duration::from_millis(200),
                        1_000,
                    ),
                ),
            ),
        );
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = crate::auth::IngressMode::Local;

        let call = |actor: &'static str, body: &[u8], account_id: &'static str| {
            let db = std::sync::Arc::clone(&db);
            let state = std::sync::Arc::clone(&state);
            let dir = dir.clone();
            let host_state = &host_state;
            let ingress = &ingress;
            let body = body.to_vec();
            async move {
                let ctx = crate::routes_batch2::Batch2Context {
                    db: &db,
                    state: &state,
                    server_state: None,
                    tailscale_serve: None,
                    ssh_attach: None,
                    ingress_mode: ingress,
                    attach_session: None,
                    actor,
                    origin: None,
                    peer_ip: None,
                    bearer_token: None,
                    tailscale_ingress_host: None,
                    tailscale_authenticated: false,
                    data_dir: &dir,
                    host_state,
                    model_discovery: None,
                    install_token: "",
                    version: "test",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    raw_query: None,
                    content_type: Some("application/json"),
                    body: &body,
                };
                let path = format!("/provider-accounts/{account_id}/login-command");
                super::handle(&http::Method::POST, &path, &ctx)
                    .await
                    .expect("route response")
            }
        };

        let legacy_alias = crate::providers::SupportedProvider::ALL
            .into_iter()
            .find_map(|p| p.descriptor().setup.legacy_account_aliases.first().copied())
            .expect("legacy alias");

        for actor in [
            "mobile:standard",
            "mobile:readonly",
            "remote_browser",
            "anonymous",
        ] {
            for payload in [
                b"{}".as_slice(),
                br#"{"action":"start","requestId":"req-m-1"}"#.as_slice(),
                br#"{"action":"status","attemptId":"att-m-1"}"#.as_slice(),
                br#"{"action":"cancel","attemptId":"att-m-1"}"#.as_slice(),
            ] {
                let resp = call(actor, payload, legacy_alias).await;
                assert_eq!(resp.status(), http::StatusCode::FORBIDDEN);
                let raw = http_body_util::BodyExt::collect(resp.into_body())
                    .await
                    .expect("body")
                    .to_bytes();
                let json: serde_json::Value = serde_json::from_slice(&raw).expect("json");
                assert_eq!(json["error"]["code"], "forbidden");
                assert_eq!(
                    json["error"]["message"],
                    crate::provider_login_sessions::PROVIDER_LOGIN_FORBIDDEN_MESSAGE
                );
                assert!(json.get("authUrl").is_none());
                assert!(json.get("deviceUserCode").is_none());
            }
        }

        for bad in [
            br#"{"action":"start","requestId":"req-1","oauthCode":"must-not-echo"}"#.as_slice(),
            br#"{"action":"start","requestId":"req-2","autoSwitchOnLimit":true}"#.as_slice(),
            br#"{"action":"exchange","requestId":"req-3"}"#.as_slice(),
        ] {
            let resp = call("desktop_owner:local-human", bad, legacy_alias).await;
            assert_eq!(resp.status(), http::StatusCode::BAD_REQUEST);
            let bytes = http_body_util::BodyExt::collect(resp.into_body())
                .await
                .expect("body")
                .to_bytes();
            let raw = std::str::from_utf8(&bytes).expect("utf8");
            assert!(!raw.contains("must-not-echo"));
            assert!(!raw.contains("oauthCode"));
        }

        let legacy_empty = call("desktop_owner:local-human", b"{}", legacy_alias).await;
        assert_eq!(legacy_empty.status(), http::StatusCode::OK);
        let legacy_bytes = http_body_util::BodyExt::collect(legacy_empty.into_body())
            .await
            .expect("body")
            .to_bytes();
        let legacy_json: serde_json::Value = serde_json::from_slice(&legacy_bytes).expect("json");
        assert!(legacy_json.get("argv").is_some());
        assert!(legacy_json.get("command").is_some());

        let legacy_rebind = call(
            "desktop_owner:local-human",
            br#"{"rebind":true}"#,
            legacy_alias,
        )
        .await;
        assert_eq!(legacy_rebind.status(), http::StatusCode::OK);

        let start_resp = call(
            "desktop_owner:local-human",
            br#"{"action":"start","requestId":"req-start-1"}"#,
            legacy_alias,
        )
        .await;
        assert_eq!(start_resp.status(), http::StatusCode::OK);
        let start_bytes = http_body_util::BodyExt::collect(start_resp.into_body())
            .await
            .expect("body")
            .to_bytes();
        let start_json: serde_json::Value = serde_json::from_slice(&start_bytes).expect("json");
        let attempt_id = start_json["attemptId"].as_str().expect("attemptId");
        assert_eq!(start_json["accountId"], legacy_alias);
        assert_eq!(start_json["state"], "awaiting_user");

        let status_hit_body = serde_json::to_vec(&serde_json::json!({
            "action": "status",
            "attemptId": attempt_id,
        }))
        .expect("encode");
        let status_hit = call("desktop_owner:local-human", &status_hit_body, legacy_alias).await;
        assert_eq!(status_hit.status(), http::StatusCode::OK);

        let cancel_hit_body = serde_json::to_vec(&serde_json::json!({
            "action": "cancel",
            "attemptId": attempt_id,
        }))
        .expect("encode");
        let cancel_hit = call("desktop_owner:local-human", &cancel_hit_body, legacy_alias).await;
        assert_eq!(cancel_hit.status(), http::StatusCode::OK);

        let status_resp = call(
            "desktop_owner:local-human",
            br#"{"action":"status","attemptId":"att-missing"}"#,
            legacy_alias,
        )
        .await;
        assert_eq!(status_resp.status(), http::StatusCode::NOT_FOUND);

        let cancel_resp = call(
            "desktop_owner:local-human",
            br#"{"action":"cancel","attemptId":"att-missing"}"#,
            legacy_alias,
        )
        .await;
        assert_eq!(cancel_resp.status(), http::StatusCode::NOT_FOUND);

        let api_key_provider = crate::providers::SupportedProvider::ALL[0].id();
        let created = db
            .create_provider_account(&serde_json::json!({
                "id": "acc-api-key-login-test",
                "providerKind": api_key_provider,
                "label": "API Key Account",
                "authMode": "api_key",
                "profileIsolation": "host_default",
                "enabled": true,
            }))
            .expect("create api_key account");
        let api_key_id = created["id"].as_str().expect("id");
        let gen_reader = super::build_db_auth_generation_reader(&db, api_key_id);
        let initial_gen = gen_reader().expect("initial gen");
        let api_key_start = call(
            "desktop_owner:local-human",
            br#"{"action":"start","requestId":"req-api-key-1","rebind":true}"#,
            "acc-api-key-login-test",
        )
        .await;
        assert_eq!(api_key_start.status(), http::StatusCode::CONFLICT);
        let api_key_bytes = http_body_util::BodyExt::collect(api_key_start.into_body())
            .await
            .expect("body")
            .to_bytes();
        let api_key_json: serde_json::Value = serde_json::from_slice(&api_key_bytes).expect("json");
        assert_eq!(api_key_json["error"]["code"], "login_unsupported");
        assert_eq!(gen_reader(), Some(initial_gen));
        let bumped = db
            .bump_provider_account_auth_generation(api_key_id)
            .expect("bump gen")
            .max(0) as u64;
        assert_eq!(gen_reader(), Some(bumped));
        assert!(bumped > initial_gen);

        let missing_cwd = dir.join("does-not-exist-profile-home");
        let fallback_payload = serde_json::json!({
            "argv": ["cli", "login"],
            "env": {},
            "cwd": missing_cwd.display().to_string(),
            "profileDir": missing_cwd.display().to_string(),
        });
        let spec = super::build_login_spec_from_payload(
            crate::providers::SupportedProvider::ALL[0],
            &fallback_payload,
            &dir,
            false,
            "desktop_owner:local-human",
            None,
            false,
        )
        .expect("login spec");
        assert_eq!(spec.cwd, super::resolve_user_home_dir(&dir));
        assert_ne!(spec.cwd, missing_cwd);
        assert!(
            super::build_login_spec_from_payload(
                crate::providers::SupportedProvider::ALL[0],
                &fallback_payload,
                &dir,
                false,
                "desktop_owner:local-human",
                None,
                true,
            )
            .is_none()
        );

        for provider in crate::providers::SupportedProvider::ALL {
            let setup = &provider.descriptor().setup;
            debug_assert_eq!(
                crate::providers::validate_account_descriptor_invariants(
                    provider.descriptor(),
                    provider.account_capabilities()
                ),
                Ok(())
            );
            let remote_spec = super::build_login_spec_from_payload(
                provider,
                &fallback_payload,
                &dir,
                false,
                "ssh_attach:session-remote-1",
                None,
                false,
            )
            .expect("remote login spec");
            let expected_args: Vec<String> = if !setup.remote_login_args.is_empty() {
                setup
                    .remote_login_args
                    .iter()
                    .copied()
                    .map(ToOwned::to_owned)
                    .collect()
            } else {
                vec!["login".to_owned()]
            };
            assert_eq!(remote_spec.login_args, expected_args);
            assert_eq!(
                remote_spec.interaction,
                setup
                    .remote_login_interaction
                    .unwrap_or(af_protocol::provider_login::ProviderLoginInteraction::HostTerminal)
            );
            assert_eq!(
                remote_spec.allowed_device_verification_origins.len(),
                setup.device_verification_origins.len()
            );

            let mobile_spec = super::build_login_spec_from_payload(
                provider,
                &fallback_payload,
                &dir,
                false,
                "mobile:standard:dev-1",
                None,
                false,
            )
            .expect("mobile login spec");
            assert_eq!(mobile_spec.login_args, vec!["login".to_owned()]);
            assert_eq!(
                mobile_spec.interaction,
                setup
                    .local_login_interaction
                    .unwrap_or(af_protocol::provider_login::ProviderLoginInteraction::HostBrowser)
            );
        }

        let cloud_good = serde_json::json!({
            "id": "cloud-ok",
            "providerKind": crate::providers::SupportedProvider::ALL[0].id(),
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/cloud-ok",
        });
        assert!(
            super::validate_create_provider_account_profile_input_for_host(
                &dir,
                &cloud_good,
                "cloud_vm",
            )
            .is_ok()
        );
        for bad_dir in [
            "custom/cloud-bad",
            "profiles",
            "/tmp/outside-profile",
            "../profiles/escape",
        ] {
            let bad = serde_json::json!({
                "id": "cloud-bad",
                "providerKind": crate::providers::SupportedProvider::ALL[0].id(),
                "profileIsolation": "isolated_dir",
                "profileDir": bad_dir,
            });
            assert!(
                super::validate_create_provider_account_profile_input_for_host(
                    &dir, &bad, "cloud_vm",
                )
                .is_err(),
                "expected cloud_vm rejection for {bad_dir}"
            );
        }
        let non_isolated_custom = serde_json::json!({
            "id": "cloud-custom",
            "providerKind": crate::providers::SupportedProvider::ALL[0].id(),
            "profileDir": "custom/escape",
        });
        assert!(
            super::validate_create_provider_account_profile_input_for_host(
                &dir,
                &non_isolated_custom,
                "cloud_vm",
            )
            .is_err()
        );

        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn create_provider_account_rejects_reserved_host_login_ids_with_400() {
        let dir =
            std::env::temp_dir().join(format!("af-reserved-acc-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = std::sync::Arc::new(af_desk_db::DeskDb::open_in_memory(None).expect("db"));
        let state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = crate::auth::IngressMode::Local;
        let reserved_ids = [
            "default",
            "DEFAULT",
            "host",
            "HOST",
            " host ",
            "default:claude",
            "default:codex",
            "default:agy",
            "legacy:agy",
            "host:claude",
            "host:codex",
            "host:agy",
            "default:future-provider",
            "host:future-provider",
        ];
        for reserved in reserved_ids {
            let body = serde_json::json!({
                "id": reserved,
                "providerKind": "claude",
                "label": "Reserved Test",
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
            })
            .to_string();
            let ctx = crate::routes_batch2::Batch2Context {
                db: &db,
                state: &state,
                server_state: None,
                tailscale_serve: None,
                ssh_attach: None,
                ingress_mode: &ingress,
                attach_session: None,
                actor: "desktop_owner:local-human",
                origin: None,
                peer_ip: None,
                bearer_token: None,
                tailscale_ingress_host: None,
                tailscale_authenticated: false,
                data_dir: &dir,
                host_state: &host_state,
                model_discovery: None,
                install_token: "",
                version: "test",
                port: 0,
                csp_host: None,
                skip_csp: true,
                raw_query: None,
                content_type: Some("application/json"),
                body: body.as_bytes(),
            };
            let res = super::handle(&http::Method::POST, "/provider-accounts", &ctx)
                .await
                .expect("handled");
            assert_eq!(res.status(), http::StatusCode::BAD_REQUEST, "{reserved}");
            let bytes = http_body_util::BodyExt::collect(res.into_body())
                .await
                .expect("body")
                .to_bytes();
            let payload: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(
                payload["error"]["code"], "reserved_account_id",
                "{reserved}"
            );
        }

        let valid_body = serde_json::json!({
            "id": "work-acc-1",
            "providerKind": "claude",
            "label": "Work Account",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
        })
        .to_string();
        let ctx = crate::routes_batch2::Batch2Context {
            db: &db,
            state: &state,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: &ingress,
            attach_session: None,
            actor: "desktop_owner:local-human",
            origin: None,
            peer_ip: None,
            bearer_token: None,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &dir,
            host_state: &host_state,
            model_discovery: None,
            install_token: "",
            version: "test",
            port: 0,
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            content_type: Some("application/json"),
            body: valid_body.as_bytes(),
        };
        let res = super::handle(&http::Method::POST, "/provider-accounts", &ctx)
            .await
            .expect("handled");
        assert!(res.status().is_success(), "status={}", res.status());
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .expect("body")
            .to_bytes();
        let created: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(
            created["account"]["source"],
            af_protocol::providers::AccountSource::Registered.as_str()
        );

        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stored_colliding_account_is_separated_from_host_login_by_source() {
        let status_ctx = super::AccountStatusContext {
            secrets_map: std::collections::BTreeMap::new(),
            direct_ready: std::collections::HashSet::new(),
            probes_map: std::collections::BTreeMap::new(),
            windows_by_account: std::collections::HashMap::new(),
            window_meta: std::collections::HashMap::new(),
            usage_snapshots: std::collections::HashMap::new(),
            account_generations: std::collections::HashMap::new(),
        };
        for provider in crate::providers::SupportedProvider::ALL {
            let colliding_id = format!("default:{}", provider.id());
            let stored = serde_json::json!({
                "id": colliding_id,
                "providerKind": provider.id(),
                "label": "Stored Legacy",
                "source": af_protocol::providers::AccountSource::Registered.as_str(),
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "enabled": true,
                "archivedAt": null,
                "authGeneration": 3,
            });
            let host = super::build_default_legacy_probe_account(&colliding_id, provider);
            let wrapped_stored =
                super::wrap_provider_account_with_status(stored.clone(), &status_ctx);
            let wrapped_host = super::wrap_provider_account_with_status(host.clone(), &status_ctx);
            assert_eq!(
                wrapped_stored["status"]["authGeneration"],
                3,
                "{}",
                provider.id()
            );
            assert_eq!(
                wrapped_host["status"]["authGeneration"],
                0,
                "{}",
                provider.id()
            );
            assert!(super::is_host_quota_subscription_for(&stored, provider));
            assert!(!super::is_host_quota_subscription_for(&host, provider));

            let mixed = vec![host, stored.clone()];
            let picked = super::select_active_account_for_provider(
                &mixed,
                provider.id(),
                Some(&colliding_id),
            )
            .expect("registered account must win over host login");
            assert_eq!(
                picked["source"],
                af_protocol::providers::AccountSource::Registered.as_str()
            );
        }
    }

    #[test]
    fn probe_all_skips_host_synthesis_when_colliding_isolated_account_exists() {
        let colliding_isolated = serde_json::json!({
            "id": "default:codex",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true,
            "archivedAt": null,
            "authGeneration": 2,
        });
        let list = [colliding_isolated];
        let with_collision = super::build_probe_all_candidates(&list, &[], |_| true);
        let codex_with_collision: Vec<_> = with_collision
            .iter()
            .filter(|(p, _, _)| *p == crate::providers::SupportedProvider::Codex)
            .collect();
        assert_eq!(codex_with_collision.len(), 1);
        assert!(codex_with_collision[0].2.is_some());

        let without_collision = super::build_probe_all_candidates(&[], &[], |_| true);
        let codex_without_collision: Vec<_> = without_collision
            .iter()
            .filter(|(p, _, _)| *p == crate::providers::SupportedProvider::Codex)
            .collect();
        assert_eq!(codex_without_collision.len(), 1);
        assert!(codex_without_collision[0].2.is_none());
        assert_eq!(codex_without_collision[0].1, "default:codex");
    }

    #[tokio::test]
    async fn active_env_refuses_disabled_colliding_registered_account_instead_of_host_fallback() {
        let dir =
            std::env::temp_dir().join(format!("af-active-env-{}", af_desk_db::write::new_uuid()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = std::sync::Arc::new(af_desk_db::DeskDb::open_in_memory(None).expect("db"));
        db.create_provider_account(&serde_json::json!({
            "id": "default:agy",
            "providerKind": "agy",
            "label": "Disabled Legacy",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/default:agy",
            "enabled": false,
        }))
        .expect("insert disabled legacy row");
        let state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = crate::auth::IngressMode::Local;
        let ctx = crate::routes_batch2::Batch2Context {
            db: &db,
            state: &state,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: &ingress,
            attach_session: None,
            actor: "desktop_owner:local-human",
            origin: None,
            peer_ip: None,
            bearer_token: None,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &dir,
            host_state: &host_state,
            model_discovery: None,
            install_token: "",
            version: "test",
            port: 0,
            csp_host: None,
            skip_csp: true,
            raw_query: Some("provider=agy&accountId=default:agy"),
            content_type: None,
            body: &[],
        };
        let res = super::handle(&http::Method::GET, "/provider-accounts/active-env", &ctx)
            .await
            .expect("handled");
        assert_eq!(res.status(), http::StatusCode::CONFLICT);
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .expect("body")
            .to_bytes();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(payload["error"]["code"], "account_unavailable");
        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_dir_conflict_blocks_exact_and_nested_overlap_for_isolated_accounts() {
        let dir = std::env::temp_dir().join(format!(
            "af-profile-dir-conflict-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = af_desk_db::DeskDb::open_in_memory(None).expect("open db");
        db.create_provider_account(&serde_json::json!({
            "id": "acc-1",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/Slot",
        }))
        .expect("create primary isolated account");

        for (id, isolation, profile_dir) in [
            ("acc-exact", "isolated_dir", "profiles/Slot"),
            ("acc-case", "isolated_dir", "profiles/slot"),
            ("acc-nested", "isolated_dir", "profiles/slot/child"),
            ("acc-parent", "isolated_dir", "profiles"),
        ] {
            let err = db
                .create_provider_account(&serde_json::json!({
                    "id": id,
                    "providerKind": "codex",
                    "authMode": "subscription_cli",
                    "profileIsolation": isolation,
                    "profileDir": profile_dir,
                }))
                .expect_err("overlapping profileDir must fail atomically in db");
            assert!(matches!(
                err,
                af_desk_db::DbError::Conflict {
                    code: "profile_dir_conflict",
                    ..
                }
            ));
        }

        db.create_provider_account(&serde_json::json!({
            "id": "acc-3",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/slot-3",
        }))
        .expect("distinct isolated dir allowed");
        db.create_provider_account(&serde_json::json!({
            "id": "acc-host-1",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
        }))
        .expect("host_default 1 allowed");
        db.create_provider_account(&serde_json::json!({
            "id": "acc-host-2",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
        }))
        .expect("host_default 2 allowed");
        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_probe_snapshot_rejects_cross_account_duplicate_identity_and_allows_distinct_org() {
        let dir = std::env::temp_dir().join(format!(
            "af-dup-identity-commit-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let existing_accounts = vec![
            serde_json::json!({
                "id": "acc-1",
                "providerKind": "claude",
                "profileIsolation": "isolated_dir",
                "archivedAt": null,
            }),
            serde_json::json!({
                "id": "acc-2",
                "providerKind": "claude",
                "profileIsolation": "isolated_dir",
                "archivedAt": null,
            }),
            serde_json::json!({
                "id": "acc-3",
                "providerKind": "codex",
                "profileIsolation": "isolated_dir",
                "archivedAt": null,
            }),
            serde_json::json!({
                "id": "acc-host-1",
                "providerKind": "claude",
                "profileIsolation": "host_default",
                "archivedAt": null,
            }),
            serde_json::json!({
                "id": "acc-host-2",
                "providerKind": "claude",
                "profileIsolation": "host_default",
                "archivedAt": null,
            }),
        ];

        let mut first = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("owner@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            bound_subject: Some("owner@example.test".to_string()),
            bound_org: Some("org-1".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-1",
                "claude",
                true,
                1,
                false,
                None,
                None,
                &mut first,
            ),
            super::ProbeCommitResult::Committed
        );

        let mut duplicate = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("OWNER@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("OWNER@example.test".to_string()),
            identity_org: Some("ORG-1".to_string()),
            bound_subject: Some("OWNER@example.test".to_string()),
            bound_org: Some("ORG-1".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        let rejected = match super::commit_probe_snapshot_checking_duplicate(
            &dir,
            &existing_accounts,
            "acc-2",
            "claude",
            true,
            1,
            false,
            None,
            None,
            &mut duplicate,
        ) {
            super::ProbeCommitResult::Duplicate(dup) => dup,
            other => panic!("expected Duplicate, got {other:?}"),
        };
        assert_eq!(rejected.existing_account_id, "acc-1");
        assert_eq!(duplicate.auth_state, "error");
        assert_eq!(duplicate.verification_state.as_deref(), Some("unverified"));
        assert_eq!(
            duplicate.failure_class.as_deref(),
            Some("account_org_mismatch")
        );
        assert_eq!(
            duplicate.error_message.as_deref(),
            Some(super::DUPLICATE_IDENTITY_MESSAGE)
        );
        assert!(duplicate.bound_subject.is_none());
        assert!(duplicate.identity_subject.is_none());
        assert!(duplicate.account_email.is_none());

        let probes = super::read_probes_map(&dir);
        assert_eq!(
            probes["acc-1"].bound_subject.as_deref(),
            Some("owner@example.test")
        );
        assert_eq!(probes["acc-2"].effective_verification_state(), "unverified");
        assert!(probes["acc-2"].bound_subject.is_none());

        let mut other_org = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("owner@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-2".to_string()),
            bound_subject: Some("owner@example.test".to_string()),
            bound_org: Some("org-2".to_string()),
            auth_generation: Some(2),
            ..super::AccountProbeSnapshot::default()
        };
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-2",
                "claude",
                true,
                2,
                false,
                None,
                None,
                &mut other_org,
            ),
            super::ProbeCommitResult::Committed
        );

        let mut stale_gen = other_org.clone();
        stale_gen.auth_generation = Some(1);
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-2",
                "claude",
                true,
                1,
                false,
                None,
                None,
                &mut stale_gen,
            ),
            super::ProbeCommitResult::SkippedStaleGeneration
        );

        let mut other_provider = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("owner@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            bound_subject: Some("owner@example.test".to_string()),
            bound_org: Some("org-1".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-3",
                "codex",
                true,
                1,
                false,
                None,
                None,
                &mut other_provider,
            ),
            super::ProbeCommitResult::Committed
        );

        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-1",
                "claude",
                true,
                1,
                false,
                Some("owner@example.test"),
                Some("org-1"),
                &mut first,
            ),
            super::ProbeCommitResult::Committed
        );

        let mut first_transient = first.clone();
        first_transient.auth_state = "error".to_string();
        first_transient.verification_state = Some("unverified".to_string());
        first_transient.failure_class = Some("network_error".to_string());
        first_transient.error_message = Some("temporary offline".to_string());
        first_transient.auth_generation = Some(2);
        super::persist_probe_entry(&dir, "acc-1", &first_transient);
        let mut steal_during_transient = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("owner@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            bound_subject: Some("owner@example.test".to_string()),
            bound_org: Some("org-1".to_string()),
            auth_generation: Some(3),
            ..super::AccountProbeSnapshot::default()
        };
        assert!(matches!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-2",
                "claude",
                true,
                3,
                true,
                None,
                None,
                &mut steal_during_transient,
            ),
            super::ProbeCommitResult::Duplicate(_)
        ));

        let mut first_dup_rejected = first.clone();
        first_dup_rejected.auth_state = "error".to_string();
        first_dup_rejected.verification_state = Some("unverified".to_string());
        first_dup_rejected.failure_class = Some("account_org_mismatch".to_string());
        first_dup_rejected.error_message = Some(super::DUPLICATE_IDENTITY_MESSAGE.to_string());
        first_dup_rejected.auth_generation = Some(3);
        super::persist_probe_entry(&dir, "acc-1", &first_dup_rejected);
        let mut sibling_after_downgrade = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("owner@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            bound_subject: Some("owner@example.test".to_string()),
            bound_org: Some("org-1".to_string()),
            auth_generation: Some(4),
            ..super::AccountProbeSnapshot::default()
        };
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-2",
                "claude",
                true,
                4,
                true,
                None,
                None,
                &mut sibling_after_downgrade,
            ),
            super::ProbeCommitResult::Committed
        );

        let mut host_1 = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("owner@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("host_shared".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            bound_subject: Some("owner@example.test".to_string()),
            bound_org: Some("org-1".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        let mut host_2 = host_1.clone();
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-host-1",
                "claude",
                false,
                1,
                false,
                None,
                None,
                &mut host_1,
            ),
            super::ProbeCommitResult::Committed
        );
        assert_eq!(
            super::commit_probe_snapshot_checking_duplicate(
                &dir,
                &existing_accounts,
                "acc-host-2",
                "claude",
                false,
                1,
                false,
                None,
                None,
                &mut host_2,
            ),
            super::ProbeCommitResult::Committed
        );
        assert_eq!(host_1.effective_verification_state(), "verified");
        assert_eq!(host_2.effective_verification_state(), "verified");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn post_provider_accounts_rejects_duplicate_profile_dir_and_keeps_alias_independent() {
        let dir = std::env::temp_dir().join(format!(
            "af-alias-profile-conflict-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = std::sync::Arc::new(af_desk_db::DeskDb::open_in_memory(None).expect("open db"));
        let state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let host_state_ref = &host_state;
        let ingress = crate::auth::IngressMode::Local;
        let ingress_ref = &ingress;
        let run_req = |method: http::Method, path: &str, body_bytes: Vec<u8>| {
            let db = std::sync::Arc::clone(&db);
            let state = std::sync::Arc::clone(&state);
            let dir = dir.clone();
            let path = path.to_string();
            async move {
                let ctx = crate::routes_batch2::Batch2Context {
                    db: &db,
                    state: &state,
                    server_state: None,
                    tailscale_serve: None,
                    ssh_attach: None,
                    ingress_mode: ingress_ref,
                    attach_session: None,
                    actor: "desktop_owner:local-human",
                    origin: None,
                    peer_ip: None,
                    bearer_token: None,
                    tailscale_ingress_host: None,
                    tailscale_authenticated: false,
                    data_dir: &dir,
                    host_state: host_state_ref,
                    model_discovery: None,
                    install_token: "",
                    version: "test",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    raw_query: None,
                    content_type: Some("application/json"),
                    body: &body_bytes,
                };
                let res = super::handle(&method, &path, &ctx).await.expect("handled");
                let status = res.status();
                let bytes = http_body_util::BodyExt::collect(res.into_body())
                    .await
                    .expect("body")
                    .to_bytes();
                let payload: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
                (status, payload)
            }
        };

        let (st1, acc1) = run_req(
            http::Method::POST,
            "/provider-accounts",
            serde_json::to_vec(&serde_json::json!({
                "id": "acc-iso-1",
                "providerKind": "claude",
                "displayAlias": "Primary",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/iso-slot-1",
            }))
            .expect("json"),
        )
        .await;
        assert_eq!(st1, http::StatusCode::CREATED, "{acc1}");
        let orig_profile = acc1["account"]["profileDir"].clone();
        let orig_gen = acc1["account"]["authGeneration"].clone();

        let (st_dup, dup_body) = run_req(
            http::Method::POST,
            "/provider-accounts",
            serde_json::to_vec(&serde_json::json!({
                "id": "acc-iso-dup",
                "providerKind": "codex",
                "displayAlias": "Collision",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/ISO-SLOT-1",
            }))
            .expect("json"),
        )
        .await;
        assert_eq!(st_dup, http::StatusCode::CONFLICT, "{dup_body}");
        assert_eq!(dup_body["error"]["code"], "profile_dir_conflict");

        let (st_ren, ren_body) = run_req(
            http::Method::PATCH,
            "/provider-accounts/acc-iso-1",
            serde_json::to_vec(&serde_json::json!({ "displayAlias": "Renamed Work" }))
                .expect("json"),
        )
        .await;
        assert_eq!(st_ren, http::StatusCode::OK, "{ren_body}");
        assert_eq!(ren_body["account"]["id"], "acc-iso-1");
        assert_eq!(ren_body["account"]["displayAlias"], "Renamed Work");
        assert_eq!(ren_body["account"]["profileDir"], orig_profile);
        assert_eq!(ren_body["account"]["authGeneration"], orig_gen);

        let gen_before_toggle = orig_gen.as_i64().expect("gen");
        let codex_toggle_acc = run_req(
            http::Method::POST,
            "/provider-accounts",
            serde_json::to_vec(&serde_json::json!({
                "id": "acc-codex-pin",
                "providerKind": "codex",
                "displayAlias": "Codex Pin",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/codex-pin-1",
            }))
            .expect("json"),
        )
        .await;
        assert_eq!(codex_toggle_acc.0, http::StatusCode::CREATED);
        let codex_gen_before = crate::providers::codex_auth::global_codex_coordinator()
            .current_generation(&dir, "acc-codex-pin");
        let (st_off, _) = run_req(
            http::Method::PATCH,
            "/provider-accounts/acc-codex-pin",
            serde_json::to_vec(&serde_json::json!({ "enabled": false })).expect("json"),
        )
        .await;
        assert_eq!(st_off, http::StatusCode::OK);
        let (st_on, _) = run_req(
            http::Method::PATCH,
            "/provider-accounts/acc-codex-pin",
            serde_json::to_vec(&serde_json::json!({ "enabled": true })).expect("json"),
        )
        .await;
        assert_eq!(st_on, http::StatusCode::OK);
        let codex_gen_after = crate::providers::codex_auth::global_codex_coordinator()
            .current_generation(&dir, "acc-codex-pin");
        assert_eq!(codex_gen_after, codex_gen_before);
        assert_eq!(gen_before_toggle, 1);

        let (st_patch_dup, patch_dup_body) = run_req(
            http::Method::PATCH,
            "/provider-accounts/acc-codex-pin",
            serde_json::to_vec(&serde_json::json!({ "profileDir": "profiles/ISO-SLOT-1" }))
                .expect("json"),
        )
        .await;
        assert_eq!(st_patch_dup, http::StatusCode::CONFLICT, "{patch_dup_body}");
        assert_eq!(patch_dup_body["error"]["code"], "profile_dir_conflict");
        let codex_after_dup = db
            .get_provider_account("acc-codex-pin")
            .expect("get codex account");
        assert_eq!(codex_after_dup["profileDir"], "profiles/codex-pin-1");

        let mut rt_file = crate::providers::runtime_settings::RuntimeSettingsFile::default();
        rt_file.global.insert(
            "codex".to_string(),
            crate::providers::runtime_settings::ProviderRuntimeConfig {
                config_dir: Some(
                    dir.join("profiles/cfg-overlap-slot")
                        .to_string_lossy()
                        .to_string(),
                ),
                ..crate::providers::runtime_settings::ProviderRuntimeConfig::default()
            },
        );
        crate::providers::runtime_settings::save_runtime_settings_file(
            &dir,
            &mut rt_file,
            crate::providers::runtime_settings::current_runtime_host_kind(),
        )
        .expect("save runtime settings");
        let (st_post_cfg, post_cfg_body) = run_req(
            http::Method::POST,
            "/provider-accounts",
            serde_json::to_vec(&serde_json::json!({
                "id": "acc-cfg-dup",
                "providerKind": "codex",
                "displayAlias": "Config Collision",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/cfg-overlap-slot",
            }))
            .expect("json"),
        )
        .await;
        assert_eq!(st_post_cfg, http::StatusCode::CONFLICT, "{post_cfg_body}");
        assert_eq!(
            post_cfg_body["error"]["code"],
            "config_account_dir_conflict"
        );
        let (st_patch_cfg, patch_cfg_body) = run_req(
            http::Method::PATCH,
            "/provider-accounts/acc-codex-pin",
            serde_json::to_vec(&serde_json::json!({ "profileDir": "profiles/cfg-overlap-slot" }))
                .expect("json"),
        )
        .await;
        assert_eq!(st_patch_cfg, http::StatusCode::CONFLICT, "{patch_cfg_body}");
        assert_eq!(
            patch_cfg_body["error"]["code"],
            "config_account_dir_conflict"
        );

        let accounts = db.list_provider_accounts().expect("list");
        assert!(matches!(
            crate::account_selection::lookup_requested_account_for_provider(
                &accounts,
                "claude",
                Some("acc-iso-1"),
            ),
            crate::account_selection::AccountLookup::Registered(acc) if acc["id"] == "acc-iso-1"
        ));
        assert!(matches!(
            crate::account_selection::lookup_requested_account_for_provider(
                &accounts,
                "claude",
                Some("Renamed Work"),
            ),
            crate::account_selection::AccountLookup::HostOrDefault
        ));

        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repeated_logout_syncs_auth_checks_to_db_generation_so_relogin_verifies() {
        let state = crate::batch2_state::Batch2State::default();
        let account_id = "acc-relogin-gen";
        let mut db_gen = 1_i64;
        let mut provider_gen = 1_i64;

        for cycle in 1..=2 {
            provider_gen += 1;
            state.auth_checks.sync_generation(account_id, db_gen);
            let login_result = crate::account_auth_runtime::AuthCheckResult {
                account_id: account_id.to_string(),
                auth_generation: db_gen,
                verification_state: crate::account_auth_runtime::AccountVerificationState::Verified,
                isolation_status:
                    crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                identity_subject: Some("owner@example.test".to_string()),
                identity_org: Some("org-1".to_string()),
                failure_class: None,
                error_message: None,
                retry_after_secs: None,
            };
            let outcome = state
                .auth_checks
                .commit_result(account_id, login_result, 60);
            assert!(
                matches!(
                    outcome,
                    crate::account_auth_runtime::AuthCommitOutcome::Committed(_)
                ),
                "cycle {cycle} login must not be rejected as stale (db_gen={db_gen}, provider_gen={provider_gen})"
            );

            db_gen += 1;
            provider_gen = provider_gen.max(db_gen) + 1;
            db_gen = provider_gen;
            state.auth_checks.invalidate_account(account_id, db_gen);
            assert_eq!(state.auth_checks.current_generation(account_id), db_gen);
        }

        state.auth_checks.sync_generation(account_id, db_gen);
        let final_login = crate::account_auth_runtime::AuthCheckResult {
            account_id: account_id.to_string(),
            auth_generation: db_gen,
            verification_state: crate::account_auth_runtime::AccountVerificationState::Verified,
            isolation_status: crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
            identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
            identity_subject: Some("owner@example.test".to_string()),
            identity_org: Some("org-1".to_string()),
            failure_class: None,
            error_message: None,
            retry_after_secs: None,
        };
        assert!(matches!(
            state.auth_checks.commit_result(account_id, final_login, 60),
            crate::account_auth_runtime::AuthCommitOutcome::Committed(_)
        ));
    }

    #[tokio::test]
    async fn logout_aligns_db_generation_and_duplicate_rejection_allows_same_gen_relogin() {
        let dir = std::env::temp_dir().join(format!(
            "af-r2-dup-relogin-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = std::sync::Arc::new(af_desk_db::DeskDb::open_in_memory(None).expect("open db"));
        let state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());

        db.create_provider_account(&serde_json::json!({
            "id": "acc-a",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-a",
        }))
        .expect("create a");
        db.create_provider_account(&serde_json::json!({
            "id": "acc-b",
            "providerKind": "claude",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-b",
        }))
        .expect("create b");

        let bumped = db
            .bump_provider_account_auth_generation_at_least("acc-b", 5)
            .expect("align db gen to provider gen");
        assert_eq!(bumped, 5);
        let acc_b = db.get_provider_account("acc-b").expect("get b");
        assert_eq!(acc_b["authGeneration"].as_i64(), Some(5));

        let snap_a = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("alpha@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("alpha@example.test".to_string()),
            identity_org: Some("org-a".to_string()),
            bound_subject: Some("alpha@example.test".to_string()),
            bound_org: Some("org-a".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        super::persist_probe_entry(&dir, "acc-a", &snap_a);

        let late_dup_outcome = crate::account_auth_runtime::AuthCommitOutcome::Committed(
            crate::account_auth_runtime::AuthCheckResult {
                account_id: "acc-b".to_string(),
                auth_generation: 5,
                verification_state: crate::account_auth_runtime::AccountVerificationState::Verified,
                isolation_status:
                    crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                identity_subject: Some("alpha@example.test".to_string()),
                identity_org: Some("org-a".to_string()),
                failure_class: None,
                error_message: None,
                retry_after_secs: None,
            },
        );
        let dup_snap = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("alpha@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("alpha@example.test".to_string()),
            identity_org: Some("org-a".to_string()),
            auth_generation: Some(5),
            ..super::AccountProbeSnapshot::default()
        };
        let dup_out = super::persist_checked_probe_outcome_parts(
            &db,
            &state,
            &dir,
            "acc-b",
            5,
            late_dup_outcome,
            Some(dup_snap),
        )
        .await;
        assert_eq!(dup_out, super::ProbePersistOutcome::DuplicateIdentity);
        assert_eq!(state.auth_checks.current_generation("acc-b"), 5);

        let fresh_outcome = crate::account_auth_runtime::AuthCommitOutcome::Committed(
            crate::account_auth_runtime::AuthCheckResult {
                account_id: "acc-b".to_string(),
                auth_generation: 5,
                verification_state: crate::account_auth_runtime::AccountVerificationState::Verified,
                isolation_status:
                    crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                identity_subject: Some("beta@example.test".to_string()),
                identity_org: Some("org-b".to_string()),
                failure_class: None,
                error_message: None,
                retry_after_secs: None,
            },
        );
        let fresh_snap = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("beta@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("beta@example.test".to_string()),
            identity_org: Some("org-b".to_string()),
            auth_generation: Some(5),
            ..super::AccountProbeSnapshot::default()
        };
        let ok_out = super::persist_checked_probe_outcome_parts(
            &db,
            &state,
            &dir,
            "acc-b",
            5,
            fresh_outcome,
            Some(fresh_snap),
        )
        .await;
        assert_eq!(ok_out, super::ProbePersistOutcome::Verified);
        let probes = super::read_probes_map(&dir);
        assert_eq!(probes["acc-b"].effective_verification_state(), "verified");
        assert_eq!(
            probes["acc-b"].identity_subject.as_deref(),
            Some("beta@example.test")
        );

        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn r3_regression_inflated_gen_and_legacy_mutual_dup_reconcile_under_db_authority() {
        let dir = std::env::temp_dir().join(format!(
            "af-r3-single-authority-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = std::sync::Arc::new(af_desk_db::DeskDb::open_in_memory(None).expect("open db"));
        let state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());

        for id in ["acc-a", "acc-b", "acc-c", "acc-d"] {
            db.create_provider_account(&serde_json::json!({
                "id": id,
                "providerKind": "claude",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}"),
            }))
            .expect("create account");
        }
        let db_gen_b = db
            .bump_provider_account_auth_generation_at_least("acc-b", 2)
            .expect("bump b");
        assert_eq!(db_gen_b, 2);
        let db_gen_c = db
            .bump_provider_account_auth_generation_at_least("acc-c", 2)
            .expect("bump c");
        assert_eq!(db_gen_c, 2);
        let db_gen_d = db
            .bump_provider_account_auth_generation_at_least("acc-d", 2)
            .expect("bump d");
        assert_eq!(db_gen_d, 2);

        let snap_a = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("alpha@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("alpha@example.test".to_string()),
            identity_org: Some("org-a".to_string()),
            bound_subject: Some("alpha@example.test".to_string()),
            bound_org: Some("org-a".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        super::persist_probe_entry(&dir, "acc-a", &snap_a);

        let inflated_dup_snap = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("alpha@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("alpha@example.test".to_string()),
            identity_org: Some("org-a".to_string()),
            auth_generation: Some(3),
            ..super::AccountProbeSnapshot::default()
        };
        let dup_outcome = crate::account_auth_runtime::AuthCommitOutcome::Committed(
            crate::account_auth_runtime::AuthCheckResult {
                account_id: "acc-b".to_string(),
                auth_generation: 2,
                verification_state: crate::account_auth_runtime::AccountVerificationState::Verified,
                isolation_status:
                    crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                identity_subject: Some("alpha@example.test".to_string()),
                identity_org: Some("org-a".to_string()),
                failure_class: None,
                error_message: None,
                retry_after_secs: None,
            },
        );
        let res_dup = super::persist_checked_probe_outcome_parts(
            &db,
            &state,
            &dir,
            "acc-b",
            2,
            dup_outcome,
            Some(inflated_dup_snap),
        )
        .await;
        assert_eq!(res_dup, super::ProbePersistOutcome::DuplicateIdentity);
        let after_dup = super::read_probes_map(&dir);
        assert_eq!(after_dup["acc-b"].auth_generation, Some(2));
        assert!(after_dup["acc-b"].bound_subject.is_none());

        let mut legacy_inflated = after_dup["acc-b"].clone();
        legacy_inflated.auth_generation = Some(9);
        super::persist_probe_entry(&dir, "acc-b", &legacy_inflated);

        let valid_relogin_snap = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("beta@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("beta@example.test".to_string()),
            identity_org: Some("org-b".to_string()),
            auth_generation: Some(1),
            ..super::AccountProbeSnapshot::default()
        };
        let valid_relogin_outcome = crate::account_auth_runtime::AuthCommitOutcome::Committed(
            crate::account_auth_runtime::AuthCheckResult {
                account_id: "acc-b".to_string(),
                auth_generation: 2,
                verification_state: crate::account_auth_runtime::AccountVerificationState::Verified,
                isolation_status:
                    crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                identity_subject: Some("beta@example.test".to_string()),
                identity_org: Some("org-b".to_string()),
                failure_class: None,
                error_message: None,
                retry_after_secs: None,
            },
        );
        let res_ok = super::persist_checked_probe_outcome_parts(
            &db,
            &state,
            &dir,
            "acc-b",
            2,
            valid_relogin_outcome,
            Some(valid_relogin_snap),
        )
        .await;
        assert_eq!(res_ok, super::ProbePersistOutcome::Verified);
        let after_ok = super::read_probes_map(&dir);
        assert_eq!(after_ok["acc-b"].auth_generation, Some(2));
        assert_eq!(after_ok["acc-b"].effective_verification_state(), "verified");
        assert_eq!(
            after_ok["acc-b"].identity_subject.as_deref(),
            Some("beta@example.test")
        );

        let legacy_mutual = super::AccountProbeSnapshot {
            auth_state: "ready".to_string(),
            account_email: Some("shared-legacy@example.test".to_string()),
            verification_state: Some("verified".to_string()),
            isolation_status: Some("isolated_verified".to_string()),
            identity_source: Some("cli_status".to_string()),
            identity_subject: Some("shared-legacy@example.test".to_string()),
            identity_org: Some("org-legacy".to_string()),
            bound_subject: Some("shared-legacy@example.test".to_string()),
            bound_org: Some("org-legacy".to_string()),
            auth_generation: Some(7),
            ..super::AccountProbeSnapshot::default()
        };
        super::persist_probe_entry(&dir, "acc-c", &legacy_mutual);
        super::persist_probe_entry(&dir, "acc-d", &legacy_mutual);

        let c_out = super::persist_checked_probe_outcome_parts(
            &db,
            &state,
            &dir,
            "acc-c",
            2,
            crate::account_auth_runtime::AuthCommitOutcome::Committed(
                crate::account_auth_runtime::AuthCheckResult {
                    account_id: "acc-c".to_string(),
                    auth_generation: 2,
                    verification_state:
                        crate::account_auth_runtime::AccountVerificationState::Verified,
                    isolation_status:
                        crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                    identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                    identity_subject: Some("shared-legacy@example.test".to_string()),
                    identity_org: Some("org-legacy".to_string()),
                    failure_class: None,
                    error_message: None,
                    retry_after_secs: None,
                },
            ),
            Some(legacy_mutual.clone()),
        )
        .await;
        assert_eq!(c_out, super::ProbePersistOutcome::DuplicateIdentity);
        let d_out = super::persist_checked_probe_outcome_parts(
            &db,
            &state,
            &dir,
            "acc-d",
            2,
            crate::account_auth_runtime::AuthCommitOutcome::Committed(
                crate::account_auth_runtime::AuthCheckResult {
                    account_id: "acc-d".to_string(),
                    auth_generation: 2,
                    verification_state:
                        crate::account_auth_runtime::AccountVerificationState::Verified,
                    isolation_status:
                        crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified,
                    identity_source: crate::account_auth_runtime::AccountIdentitySource::CliStatus,
                    identity_subject: Some("shared-legacy@example.test".to_string()),
                    identity_org: Some("org-legacy".to_string()),
                    failure_class: None,
                    error_message: None,
                    retry_after_secs: None,
                },
            ),
            Some(legacy_mutual),
        )
        .await;
        assert_eq!(d_out, super::ProbePersistOutcome::Verified);
        let final_map = super::read_probes_map(&dir);
        assert_eq!(final_map["acc-c"].auth_generation, Some(2));
        assert!(final_map["acc-c"].bound_subject.is_none());
        assert_eq!(final_map["acc-d"].auth_generation, Some(2));
        assert_eq!(
            final_map["acc-d"].effective_verification_state(),
            "verified"
        );

        let _ = db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrap_provider_account_clamps_stale_isolated_verified_when_descriptor_disables_multi_profile()
    {
        let mut probes_map = std::collections::BTreeMap::new();
        probes_map.insert(
            "agy-stale".to_string(),
            super::AccountProbeSnapshot {
                auth_state: "unknown".to_string(),
                account_email: Some("stale@example.test".to_string()),
                verification_state: Some("verified".to_string()),
                isolation_status: Some("isolated_verified".to_string()),
                identity_source: Some("cli_status".to_string()),
                identity_subject: Some("stale@example.test".to_string()),
                identity_org: Some("org-stale".to_string()),
                quota_status: Some("manual_only".to_string()),
                ..super::AccountProbeSnapshot::default()
            },
        );
        probes_map.insert(
            "agy-host-stale".to_string(),
            super::AccountProbeSnapshot {
                auth_state: "ready".to_string(),
                account_email: Some("host@example.test".to_string()),
                verification_state: Some("verified".to_string()),
                isolation_status: Some("host_shared".to_string()),
                identity_source: Some("cli_status".to_string()),
                identity_subject: Some("host@example.test".to_string()),
                identity_org: Some("org-host".to_string()),
                quota_status: Some("manual_only".to_string()),
                ..super::AccountProbeSnapshot::default()
            },
        );
        probes_map.insert(
            "ollama-local".to_string(),
            super::AccountProbeSnapshot {
                auth_state: "ready".to_string(),
                verification_state: Some("verified".to_string()),
                ..super::AccountProbeSnapshot::default()
            },
        );
        let status_ctx = super::AccountStatusContext {
            secrets_map: std::collections::BTreeMap::new(),
            direct_ready: std::collections::HashSet::new(),
            probes_map,
            windows_by_account: std::collections::HashMap::new(),
            window_meta: std::collections::HashMap::new(),
            account_generations: std::collections::HashMap::new(),
            usage_snapshots: std::collections::HashMap::new(),
        };
        let account = json!({
            "id": "agy-stale",
            "providerKind": "agy",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-stale",
            "enabled": true,
            "archivedAt": serde_json::Value::Null,
        });
        let wrapped = super::wrap_provider_account_with_status(account, &status_ctx);
        assert_eq!(wrapped["status"]["isolationStatus"], "unsupported");
        assert_eq!(wrapped["status"]["verificationState"], "unsupported");
        assert_eq!(wrapped["status"]["identitySource"], "none");
        assert!(wrapped["status"]["identitySubject"].is_null());
        assert!(wrapped["status"]["identityOrg"].is_null());
        assert!(wrapped["status"]["accountEmail"].is_null());
        assert_eq!(
            wrapped["accountCapabilities"]["isolatedMultiProfile"],
            false
        );
        assert_eq!(wrapped["accountCapabilities"]["individualLogout"], false);
        assert_eq!(
            wrapped["accountCapabilities"]["concurrentMultiAccount"],
            false
        );
        assert_eq!(
            wrapped["accountCapabilities"]["perAccountUsageSource"],
            false
        );

        let host_stale = json!({
            "id": "agy-host-stale",
            "providerKind": "agy",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
            "enabled": true,
            "archivedAt": serde_json::Value::Null,
        });
        let wrapped_host = super::wrap_provider_account_with_status(host_stale, &status_ctx);
        assert_eq!(wrapped_host["status"]["isolationStatus"], "host_shared");
        assert_eq!(wrapped_host["status"]["verificationState"], "unverified");
        assert_eq!(wrapped_host["status"]["identitySource"], "none");
        assert!(wrapped_host["status"]["identitySubject"].is_null());
        assert!(wrapped_host["status"]["identityOrg"].is_null());
        assert!(wrapped_host["status"]["accountEmail"].is_null());

        let unprobed = json!({
            "id": "agy-unprobed",
            "providerKind": "agy",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-unprobed",
            "enabled": true,
            "archivedAt": serde_json::Value::Null,
        });
        let wrapped_unprobed = super::wrap_provider_account_with_status(unprobed, &status_ctx);
        assert_eq!(wrapped_unprobed["status"]["isolationStatus"], "unsupported");
        assert_eq!(
            wrapped_unprobed["status"]["verificationState"],
            "unsupported"
        );
        assert_eq!(wrapped_unprobed["status"]["identitySource"], "none");

        let ollama_local = json!({
            "id": "ollama-local",
            "providerKind": "ollama",
            "authMode": "local_none",
            "profileIsolation": "host_default",
            "enabled": true,
            "archivedAt": serde_json::Value::Null,
        });
        let wrapped_ollama = super::wrap_provider_account_with_status(ollama_local, &status_ctx);
        assert_eq!(wrapped_ollama["status"]["verificationState"], "verified");
    }

    #[test]
    fn claude_rate_limit_header_and_codex_official_cli_usage_origins_stay_distinct() {
        let now = chrono::Utc::now();
        let observed = (now - chrono::TimeDelta::minutes(1)).to_rfc3339();
        let reset = (now + chrono::TimeDelta::hours(4)).to_rfc3339();
        let empty_ctx = || super::AccountStatusContext {
            secrets_map: std::collections::BTreeMap::new(),
            direct_ready: std::collections::HashSet::new(),
            probes_map: std::collections::BTreeMap::new(),
            windows_by_account: std::collections::HashMap::new(),
            window_meta: std::collections::HashMap::new(),
            usage_snapshots: std::collections::HashMap::new(),
            account_generations: std::collections::HashMap::new(),
        };

        let verified = |id: &str| super::AccountProbeSnapshot {
            auth_generation: Some(2),
            auth_state: "ready".into(),
            verification_state: Some("verified".into()),
            identity_source: Some("cli_status".into()),
            isolation_status: Some("isolated_verified".into()),
            identity_subject: Some(id.into()),
            bound_subject: Some(id.into()),
            ..Default::default()
        };
        let claude_acc = serde_json::json!({
            "id": "acc-claude-1",
            "providerKind": "claude",
            "label": "Claude Example 1",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true,
            "archivedAt": null,
            "authGeneration": 2,
        });
        let mut claude_empty_ctx = empty_ctx();
        claude_empty_ctx
            .account_generations
            .insert("acc-claude-1".to_string(), ("claude".to_string(), 2));
        let claude_empty =
            super::wrap_provider_account_with_status(claude_acc.clone(), &claude_empty_ctx);
        assert_eq!(
            claude_empty["accountCapabilities"]["perAccountUsageSource"],
            true
        );
        assert_eq!(claude_empty["status"]["usage"]["dataSource"], "unavailable");
        assert_eq!(
            claude_empty["status"]["usage"]["unavailableReason"],
            "identity_unverified"
        );

        let mut claude_hdr_ctx = empty_ctx();
        claude_hdr_ctx
            .account_generations
            .insert("acc-claude-1".to_string(), ("claude".to_string(), 2));
        claude_hdr_ctx
            .probes_map
            .insert("acc-claude-1".into(), verified("subject-a"));
        claude_hdr_ctx.windows_by_account.insert(
            "acc-claude-1".to_string(),
            vec![af_desk_db::RateLimitWindowRecord {
                account_id: "acc-claude-1".to_string(),
                account_label: None,
                provider: "claude".to_string(),
                window_id: "5h".to_string(),
                label: "5h".to_string(),
                status: "ok".to_string(),
                used_percent: Some(25.0),
                used_percent_at: Some(observed.clone()),
                resets_at: Some(reset.clone()),
                window_minutes: Some(300),
                observed_at: observed.clone(),
                stale: false,
                session_id: None,
            }],
        );
        claude_hdr_ctx.window_meta.insert(
            (
                "claude".to_string(),
                "acc-claude-1".to_string(),
                "5h".to_string(),
            ),
            crate::quota_summary::WindowScopeMeta {
                auth_generation: 2,
                observation_source: af_protocol::RateLimitObservationSource::RateLimitHeader,
                observed_at: observed.clone(),
            },
        );
        let claude_hdr = super::wrap_provider_account_with_status(claude_acc, &claude_hdr_ctx);
        assert_eq!(
            claude_hdr["accountCapabilities"]["perAccountUsageSource"],
            true
        );
        assert_eq!(
            claude_hdr["status"]["usage"]["dataSource"],
            "rate_limit_header"
        );
        assert_eq!(claude_hdr["status"]["usage"]["validity"], "fresh");
        assert_eq!(claude_hdr["status"]["usage"]["observedAt"], observed);
        assert_eq!(
            claude_hdr["status"]["quotaSnapshot"]["observedAt"],
            observed
        );
        assert_eq!(
            claude_hdr["status"]["usage"]["limitingRemainingPercent"],
            75.0
        );

        let codex_acc = serde_json::json!({
            "id": "acc-codex-1",
            "providerKind": "codex",
            "label": "Codex Example 1",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true,
            "archivedAt": null,
            "authGeneration": 2,
        });
        let mut codex_ctx = empty_ctx();
        codex_ctx
            .account_generations
            .insert("acc-codex-1".to_string(), ("codex".to_string(), 2));
        codex_ctx
            .probes_map
            .insert("acc-codex-1".into(), verified("subject-b"));
        codex_ctx.windows_by_account.insert(
            "acc-codex-1".to_string(),
            vec![af_desk_db::RateLimitWindowRecord {
                account_id: "acc-codex-1".to_string(),
                account_label: None,
                provider: "codex".to_string(),
                window_id: "5h".to_string(),
                label: "5h".to_string(),
                status: "ok".to_string(),
                used_percent: Some(40.0),
                used_percent_at: Some(observed.clone()),
                resets_at: Some(reset),
                window_minutes: Some(300),
                observed_at: observed.clone(),
                stale: false,
                session_id: None,
            }],
        );
        codex_ctx.window_meta.insert(
            (
                "codex".to_string(),
                "acc-codex-1".to_string(),
                "5h".to_string(),
            ),
            crate::quota_summary::WindowScopeMeta {
                auth_generation: 2,
                observation_source: af_protocol::RateLimitObservationSource::OfficialCli,
                observed_at: observed.clone(),
            },
        );
        let codex_ok = super::wrap_provider_account_with_status(codex_acc.clone(), &codex_ctx);
        assert_eq!(
            codex_ok["accountCapabilities"]["perAccountUsageSource"],
            true
        );
        assert_eq!(codex_ok["status"]["usage"]["dataSource"], "official_cli");
        assert_eq!(codex_ok["status"]["usage"]["validity"], "fresh");
        assert_eq!(
            codex_ok["status"]["usage"]["limitingRemainingPercent"],
            60.0
        );

        codex_ctx.window_meta.insert(
            (
                "codex".to_string(),
                "acc-codex-1".to_string(),
                "5h".to_string(),
            ),
            crate::quota_summary::WindowScopeMeta {
                auth_generation: 1,
                observation_source: af_protocol::RateLimitObservationSource::OfficialCli,
                observed_at: observed,
            },
        );
        let codex_stale_gen = super::wrap_provider_account_with_status(codex_acc, &codex_ctx);
        assert_eq!(
            codex_stale_gen["status"]["usage"]["dataSource"],
            "unavailable"
        );
        assert!(codex_stale_gen["status"]["usage"]["limitingRemainingPercent"].is_null());
    }

    #[test]
    fn deferred_quota_refresh_only_runs_when_probe_commit_verified() {
        assert!(!super::should_run_deferred_quota_refresh(false, true));
        assert!(!super::should_run_deferred_quota_refresh(true, false));
        assert!(!super::should_run_deferred_quota_refresh(false, false));
        assert!(super::should_run_deferred_quota_refresh(true, true));
    }
}
