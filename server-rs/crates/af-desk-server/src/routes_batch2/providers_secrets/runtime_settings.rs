use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agy_account::resolve_user_home_dir;
use crate::providers::SupportedProvider;
use crate::providers::runtime_settings::{
    ProviderRuntimeConfig, RESERVED_ENV_PREFIXES, RuntimeSettingsFile, RuntimeValidationContext,
    RuntimeValidationIssue, account_belongs_to_provider, args_note_for_provider,
    capabilities_for_provider, config_dir_note_for_provider, config_dirs_excluding_slot,
    current_host_id_in, current_runtime_host_kind, default_config_dir_display,
    default_profile_dir_for_account, effective_runtime_config_for,
    load_runtime_settings_file_strict, modify_runtime_settings_file,
    modify_runtime_settings_file_with_backup, normalize_host_kind, other_provider_config_dirs,
    redact_config_for_api, reserved_env_vars_for_provider, restore_runtime_settings_bytes,
    snapshot_accounts_from_values, validate_runtime_config,
};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch2::{Batch2Context, Batch2State, parse_json_body};
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::{ensure_isolated_profile_dir, remove_probe_entry};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeSettingsMutationBody {
    provider_id: String,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    host_kind: Option<String>,
    #[serde(default)]
    host_id: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    config_dir: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    unset_env: BTreeSet<String>,
    #[serde(default)]
    account_dirs: BTreeMap<String, String>,
}

impl RuntimeSettingsMutationBody {
    fn to_config(&self) -> ProviderRuntimeConfig {
        ProviderRuntimeConfig {
            command: self.command.clone(),
            config_dir: self.config_dir.clone(),
            args: self.args.clone(),
            env: self.env.clone(),
            unset_env: self.unset_env.clone(),
        }
        .normalized()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HostInfoDto {
    host_kind: &'static str,
    host_id: String,
    supports_local_paths: bool,
}

fn current_host_info(
    data_dir: &Path,
    ctx: &Batch2Context<'_>,
) -> Result<HostInfoDto, Box<Response<Full<Bytes>>>> {
    let host_kind = current_runtime_host_kind();
    let host_id = current_host_id_in(data_dir).map_err(|err| {
        Box::new(json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "host_id_error",
            &err,
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })?;
    Ok(HostInfoDto {
        host_kind,
        host_id,
        supports_local_paths: host_kind != "cloud_vm",
    })
}

pub(super) fn mutation_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub(super) fn account_has_running_turn(state: &Batch2State, account_id: &str) -> bool {
    state.active_account_turns.lock().ok().is_some_and(|guard| {
        guard
            .values()
            .flat_map(|sessions| sessions.values())
            .any(|aid| aid.as_str() == account_id)
    })
}

fn require_owner(ctx: &Batch2Context<'_>) -> Result<(), Box<Response<Full<Bytes>>>> {
    if crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return Ok(());
    }
    Err(Box::new(json_error_opts(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Only the Nara owner can access provider runtime settings.",
        ctx.csp_host,
        ctx.skip_csp,
    )))
}

fn validate_required_host_code(
    req_host_kind: Option<&str>,
    req_host_id: Option<&str>,
    host: &HostInfoDto,
) -> Result<(), (StatusCode, &'static str, &'static str)> {
    let Some(raw_kind) = req_host_kind.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "host_scope_required",
            "hostKind is required for runtime settings mutations.",
        ));
    };
    let Some(raw_id) = req_host_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "host_scope_required",
            "hostId is required for runtime settings mutations.",
        ));
    };
    validate_optional_host_code(Some(raw_kind), Some(raw_id), host)
}

fn validate_optional_host_code(
    req_host_kind: Option<&str>,
    req_host_id: Option<&str>,
    host: &HostInfoDto,
) -> Result<(), (StatusCode, &'static str, &'static str)> {
    if let Some(raw_kind) = req_host_kind.map(str::trim).filter(|s| !s.is_empty()) {
        let Some(norm) = normalize_host_kind(raw_kind) else {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_host_kind",
                "Unknown hostKind value.",
            ));
        };
        if norm != host.host_kind {
            return Err((
                StatusCode::CONFLICT,
                "host_mismatch",
                "Target hostKind does not match this server.",
            ));
        }
    }
    if let Some(raw_id) = req_host_id.map(str::trim).filter(|s| !s.is_empty())
        && raw_id != host.host_id
    {
        return Err((
            StatusCode::CONFLICT,
            "host_mismatch",
            "Target hostId does not match this server.",
        ));
    }
    Ok(())
}

fn extract_optional_host_field<'a>(
    body: &'a Value,
    key: &str,
    ctx: &Batch2Context<'_>,
) -> Result<Option<&'a str>, Box<Response<Full<Bytes>>>> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("{key} must be a string."),
            ctx.csp_host,
            ctx.skip_csp,
        ))),
    }
}

pub(super) fn validate_optional_host_body(
    body: &Value,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let host_kind = extract_optional_host_field(body, "hostKind", ctx)?;
    let host_id = extract_optional_host_field(body, "hostId", ctx)?;
    let has_kind = host_kind.map(str::trim).is_some_and(|s| !s.is_empty());
    let has_id = host_id.map(str::trim).is_some_and(|s| !s.is_empty());
    if !has_kind && !has_id {
        return Ok(());
    }
    validate_optional_host_fields(host_kind, host_id, ctx)
}

pub(super) fn validate_optional_host_fields(
    req_host_kind: Option<&str>,
    req_host_id: Option<&str>,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let host = current_host_info(ctx.data_dir, ctx)?;
    validate_optional_host_code(req_host_kind, req_host_id, &host).map_err(|(status, code, msg)| {
        Box::new(json_error_opts(
            status,
            code,
            msg,
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })
}

fn validate_required_host(
    req_host_kind: Option<&str>,
    req_host_id: Option<&str>,
    host: &HostInfoDto,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    validate_required_host_code(req_host_kind, req_host_id, host).map_err(|(status, code, msg)| {
        Box::new(json_error_opts(
            status,
            code,
            msg,
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })
}

async fn resolve_project_scope(
    ctx: &Batch2Context<'_>,
    raw_project_id: Option<&str>,
) -> Result<Option<(String, String)>, Box<Response<Full<Bytes>>>> {
    let b1 = ctx.as_batch1();
    let Some(pid) = raw_project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return Ok(None);
    };
    let lookup_id = pid.clone();
    match run_db(ctx.db, move |db| db.get_project(&lookup_id)).await {
        Ok(project) => Ok(Some((project.id, project.name))),
        Err(err) => Err(Box::new(db_error_response(err, &b1))),
    }
}

fn build_provider_entry(
    provider: SupportedProvider,
    file: &RuntimeSettingsFile,
    project_id: Option<&str>,
    accounts: &[crate::providers::runtime_settings::AccountDirSnapshot],
) -> Value {
    let desc = provider.descriptor();
    let caps = capabilities_for_provider(provider);
    let global_raw = file
        .global
        .get(provider.id())
        .cloned()
        .unwrap_or_default()
        .normalized();
    let project_raw = project_id
        .and_then(|pid| file.projects.get(pid))
        .and_then(|map| map.get(provider.id()))
        .cloned()
        .map(|cfg| cfg.normalized());
    let effective_raw = effective_runtime_config_for(file, provider.id(), project_id);

    let global = redact_config_for_api(&global_raw, provider);
    let project_override = project_raw
        .as_ref()
        .map(|cfg| redact_config_for_api(cfg, provider));
    let effective = redact_config_for_api(&effective_raw, provider);

    let provider_accounts: Vec<Value> = accounts
        .iter()
        .filter(|acc| account_belongs_to_provider(acc, provider))
        .map(|acc| {
            let default_dir = default_profile_dir_for_account(&acc.id);
            let effective_dir = acc
                .profile_dir
                .clone()
                .unwrap_or_else(|| default_dir.clone());
            json!({
                "id": acc.id,
                "displayName": acc.display_name,
                "profileIsolation": acc.profile_isolation,
                "profileDir": acc.profile_dir,
                "defaultProfileDir": default_dir,
                "effectiveProfileDir": effective_dir,
                "exactProfileDirRequired": caps.exact_profile_dir_required,
            })
        })
        .collect();
    json!({
        "providerId": desc.id,
        "displayName": desc.display_name,
        "defaultBinaryName": desc.binary_name,
        "defaultConfigDir": default_config_dir_display(desc),
        "configDirNote": config_dir_note_for_provider(provider),
        "argsNote": args_note_for_provider(provider),
        "capabilities": caps,
        "reservedEnvVars": reserved_env_vars_for_provider(provider),
        "global": global,
        "projectOverride": project_override,
        "effective": effective,
        "accounts": provider_accounts,
    })
}

async fn handle_get(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let query = parse_query_map(ctx.raw_query);
    let raw_project_id = query.get("projectId").map(String::as_str);
    let project = match resolve_project_scope(ctx, raw_project_id).await {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let host = match current_host_info(ctx.data_dir, ctx) {
        Ok(h) => h,
        Err(resp) => return *resp,
    };
    let file = match load_runtime_settings_file_strict(ctx.data_dir) {
        Ok(f) => f,
        Err(err) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "read_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let providers: Vec<Value> = SupportedProvider::ALL
        .into_iter()
        .map(|provider| build_provider_entry(provider, &file, project_id, &accounts))
        .collect();
    let project_json = project
        .as_ref()
        .map(|(id, name)| json!({ "projectId": id, "name": name }))
        .unwrap_or(Value::Null);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "host": host,
            "project": project_json,
            "reservedEnvPrefixes": RESERVED_ENV_PREFIXES,
            "providers": providers,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn parse_mutation_body(
    ctx: &Batch2Context<'_>,
) -> Result<RuntimeSettingsMutationBody, Box<Response<Full<Bytes>>>> {
    let raw = parse_json_body(ctx.body, ctx)?;
    serde_json::from_value(raw).map_err(|err| {
        Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("Invalid runtime settings payload: {err}"),
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })
}

fn resolve_provider(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Result<SupportedProvider, Box<Response<Full<Bytes>>>> {
    SupportedProvider::from_id(raw.trim()).map_err(|_| {
        Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "unknown_provider",
            "Unknown provider",
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })
}

fn issue_http_status(issues: &[RuntimeValidationIssue]) -> StatusCode {
    if issues.iter().any(|i| {
        matches!(
            i.code.as_str(),
            "account_dir_conflict" | "config_account_dir_conflict" | "config_dir_conflict"
        )
    }) {
        StatusCode::CONFLICT
    } else {
        StatusCode::BAD_REQUEST
    }
}

async fn handle_validate(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_mutation_body(ctx) {
        Ok(b) => b,
        Err(resp) => return *resp,
    };
    let provider = match resolve_provider(&body.provider_id, ctx) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let host = match current_host_info(ctx.data_dir, ctx) {
        Ok(h) => h,
        Err(resp) => return *resp,
    };
    if let Err(resp) = validate_required_host(
        body.host_kind.as_deref(),
        body.host_id.as_deref(),
        &host,
        ctx,
    ) {
        return *resp;
    }
    let project = match resolve_project_scope(ctx, body.project_id.as_deref()).await {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let file = match load_runtime_settings_file_strict(ctx.data_dir) {
        Ok(f) => f,
        Err(err) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "read_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let other_cfg = other_provider_config_dirs(&file, provider, project_id);
    let inherited_cfg = project_id
        .and_then(|_| file.global.get(provider.id()))
        .and_then(|cfg| cfg.config_dir.as_deref());
    let all_cfg = config_dirs_excluding_slot(&file, provider.id(), project_id);
    let home_dir = resolve_user_home_dir(ctx.data_dir);
    let candidate = body.to_config();
    let issues = validate_runtime_config(
        &candidate,
        &RuntimeValidationContext {
            provider,
            data_dir: ctx.data_dir,
            home_dir: &home_dir,
            host_kind: host.host_kind,
            inherited_config_dir: inherited_cfg,
            all_config_dirs: &all_cfg,
            accounts: &accounts,
            account_dir_overrides: &body.account_dirs,
            other_provider_config_dirs: &other_cfg,
        },
    );
    let project_json = project
        .as_ref()
        .map(|(id, name)| json!({ "projectId": id, "name": name }))
        .unwrap_or(Value::Null);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "valid": issues.is_empty(),
            "issues": issues,
            "host": host,
            "project": project_json,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_put(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_mutation_body(ctx) {
        Ok(b) => b,
        Err(resp) => return *resp,
    };
    let provider = match resolve_provider(&body.provider_id, ctx) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let host = match current_host_info(ctx.data_dir, ctx) {
        Ok(h) => h,
        Err(resp) => return *resp,
    };
    if let Err(resp) = validate_required_host(
        body.host_kind.as_deref(),
        body.host_id.as_deref(),
        &host,
        ctx,
    ) {
        return *resp;
    }
    let project = match resolve_project_scope(ctx, body.project_id.as_deref()).await {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let _mutation_guard = mutation_lock().lock().await;
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let mut account_updates: Vec<(String, String)> = Vec::new();
    for (acc_id, raw_dir) in &body.account_dirs {
        let Some(acc) = accounts.iter().find(|a| &a.id == acc_id) else {
            continue;
        };
        if !account_belongs_to_provider(acc, provider) || acc.profile_isolation != "isolated_dir" {
            continue;
        }
        let trimmed = raw_dir.trim();
        let next_dir = if trimmed.is_empty() {
            default_profile_dir_for_account(acc_id)
        } else {
            trimmed.to_string()
        };
        let prev_dir = acc
            .profile_dir
            .clone()
            .unwrap_or_else(|| default_profile_dir_for_account(acc_id));
        if prev_dir == next_dir {
            continue;
        }
        if account_has_running_turn(ctx.state, acc_id) {
            return json_error_opts(
                StatusCode::CONFLICT,
                "turn_running",
                "Cannot change account profile directory while a turn is running.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        account_updates.push((acc_id.clone(), next_dir));
    }

    let home_dir = resolve_user_home_dir(ctx.data_dir);
    let candidate = body.to_config();
    let pid_owned = project_id.map(ToString::to_string);
    let provider_id_owned = provider.id().to_string();
    let candidate_for_write = candidate.clone();
    let write_res = modify_runtime_settings_file_with_backup(
        ctx.data_dir,
        host.host_kind,
        &host.host_id,
        |file| {
            let other_cfg = other_provider_config_dirs(file, provider, pid_owned.as_deref());
            let inherited_cfg = pid_owned
                .as_deref()
                .and_then(|_| file.global.get(provider.id()))
                .and_then(|cfg| cfg.config_dir.as_deref());
            let all_cfg = config_dirs_excluding_slot(file, provider.id(), pid_owned.as_deref());
            let issues = validate_runtime_config(
                &candidate_for_write,
                &RuntimeValidationContext {
                    provider,
                    data_dir: ctx.data_dir,
                    home_dir: &home_dir,
                    host_kind: host.host_kind,
                    inherited_config_dir: inherited_cfg,
                    all_config_dirs: &all_cfg,
                    accounts: &accounts,
                    account_dir_overrides: &body.account_dirs,
                    other_provider_config_dirs: &other_cfg,
                },
            );
            if !issues.is_empty() {
                return Ok((false, Err(issues)));
            }
            if let Some(pid) = pid_owned.as_deref() {
                if candidate_for_write.is_empty() {
                    if let Some(map) = file.projects.get_mut(pid) {
                        map.remove(&provider_id_owned);
                        if map.is_empty() {
                            file.projects.remove(pid);
                        }
                    }
                } else {
                    file.projects
                        .entry(pid.to_string())
                        .or_default()
                        .insert(provider_id_owned.clone(), candidate_for_write);
                }
            } else if candidate_for_write.is_empty() {
                file.global.remove(&provider_id_owned);
            } else {
                file.global.insert(provider_id_owned, candidate_for_write);
            }
            Ok((true, Ok(file.clone())))
        },
    );

    let (previous_bytes, updated_file) = match write_res {
        Ok((previous, Ok(file))) => (previous, file),
        Ok((_, Err(issues))) => {
            let status = issue_http_status(&issues);
            let first = &issues[0];
            return json_response_opts(
                status,
                &json!({
                    "error": {
                        "code": first.code,
                        "message": first.message,
                    },
                    "issues": issues,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let changed_accounts = if !account_updates.is_empty() {
        let updates = account_updates.clone();
        match run_db(ctx.db, move |db| {
            db.update_provider_account_profile_dirs_atomic(&updates)
        })
        .await
        {
            Ok(changed) => changed,
            Err(err) => {
                if let Err(restore_err) =
                    restore_runtime_settings_bytes(ctx.data_dir, previous_bytes.as_deref())
                {
                    eprintln!(
                        "error: failed to restore runtime settings after account dir update failure: {restore_err}"
                    );
                    return json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "rollback_failed",
                        "Runtime settings rollback failed after account directory update error.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    );
                }
                return db_error_response(err, &b1);
            }
        }
    } else {
        Vec::new()
    };

    for (acc_id, pkind, new_gen) in &changed_accounts {
        remove_probe_entry(ctx.data_dir, acc_id);
        if let Ok(resolved_provider) = SupportedProvider::from_id(pkind) {
            resolved_provider.clear_account_state(ctx.data_dir, acc_id);
            resolved_provider.reset_bound_identity_for_rebind(ctx.data_dir, acc_id, *new_gen);
        }
        let lookup = acc_id.clone();
        if let Ok(acc_val) = run_db(ctx.db, move |db| db.get_provider_account(&lookup)).await {
            let _ = ensure_isolated_profile_dir(ctx.data_dir, &acc_val);
        }
    }

    let fresh_accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let fresh_accounts = snapshot_accounts_from_values(&fresh_accounts_raw);
    let updated_entry = build_provider_entry(provider, &updated_file, project_id, &fresh_accounts);
    let project_json = project
        .as_ref()
        .map(|(id, name)| json!({ "projectId": id, "name": name }))
        .unwrap_or(Value::Null);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "saved": true,
            "host": host,
            "project": project_json,
            "provider": updated_entry,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_delete(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let query = parse_query_map(ctx.raw_query);
    let Some(raw_provider) = query.get("providerId").map(String::as_str) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing providerId query parameter.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let provider = match resolve_provider(raw_provider, ctx) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let host = match current_host_info(ctx.data_dir, ctx) {
        Ok(h) => h,
        Err(resp) => return *resp,
    };
    if let Err(resp) = validate_required_host(
        query.get("hostKind").map(String::as_str),
        query.get("hostId").map(String::as_str),
        &host,
        ctx,
    ) {
        return *resp;
    }
    let project = match resolve_project_scope(ctx, query.get("projectId").map(String::as_str)).await
    {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let pid_owned = project_id.map(ToString::to_string);
    let provider_id_owned = provider.id().to_string();
    let _mutation_guard = mutation_lock().lock().await;
    let updated_file =
        match modify_runtime_settings_file(ctx.data_dir, host.host_kind, &host.host_id, |file| {
            let mut changed = false;
            if let Some(pid) = pid_owned.as_deref() {
                if let Some(map) = file.projects.get_mut(pid) {
                    changed = map.remove(&provider_id_owned).is_some();
                    if map.is_empty() {
                        file.projects.remove(pid);
                    }
                }
            } else {
                changed = file.global.remove(&provider_id_owned).is_some();
            }
            Ok((changed, file.clone()))
        }) {
            Ok(f) => f,
            Err(err) => {
                return json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "write_failed",
                    &err,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        };
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let entry = build_provider_entry(provider, &updated_file, project_id, &accounts);
    let project_json = project
        .as_ref()
        .map(|(id, name)| json!({ "projectId": id, "name": name }))
        .unwrap_or(Value::Null);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "reset": true,
            "host": host,
            "project": project_json,
            "provider": entry,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub async fn handle(
    method: &Method,
    subpath: Option<&str>,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_owner(ctx) {
        return *resp;
    }
    match (method, subpath) {
        (&Method::GET, None) => handle_get(ctx).await,
        (&Method::POST, Some("validate")) => handle_validate(ctx).await,
        (&Method::PUT, None) => handle_put(ctx).await,
        (&Method::DELETE, None) => handle_delete(ctx).await,
        _ => json_error_opts(
            StatusCode::NOT_FOUND,
            "not_found",
            "Unknown runtime settings endpoint.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use http_body_util::BodyExt;

    use super::*;
    use crate::auth::IngressMode;
    use crate::providers::runtime_settings::{
        ProviderRuntimeConfig, resolve_runtime_launch, runtime_settings_path,
        save_runtime_settings_file,
    };
    use crate::routes_batch2::providers_secrets;

    async fn body_json(resp: Response<Full<Bytes>>) -> Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn rejects_invalid_missing_and_mismatched_target_hosts() {
        let host = HostInfoDto {
            host_kind: "local_mac",
            host_id: "mac-studio-1".to_string(),
            supports_local_paths: true,
        };
        assert_eq!(
            validate_required_host_code(None, Some("mac-studio-1"), &host),
            Err((
                StatusCode::BAD_REQUEST,
                "host_scope_required",
                "hostKind is required for runtime settings mutations.",
            ))
        );
        assert_eq!(
            validate_required_host_code(Some("local_mac"), None, &host),
            Err((
                StatusCode::BAD_REQUEST,
                "host_scope_required",
                "hostId is required for runtime settings mutations.",
            ))
        );
        assert_eq!(
            validate_required_host_code(Some("unknown_host"), Some("mac-studio-1"), &host),
            Err((
                StatusCode::BAD_REQUEST,
                "invalid_host_kind",
                "Unknown hostKind value.",
            ))
        );
        assert_eq!(
            validate_required_host_code(Some("cloud_vm"), Some("mac-studio-1"), &host),
            Err((
                StatusCode::CONFLICT,
                "host_mismatch",
                "Target hostKind does not match this server.",
            ))
        );
        assert_eq!(
            validate_required_host_code(Some("local_mac"), Some("other-mac"), &host),
            Err((
                StatusCode::CONFLICT,
                "host_mismatch",
                "Target hostId does not match this server.",
            ))
        );
        assert_eq!(
            validate_required_host_code(Some("local_mac"), Some("mac-studio-1"), &host),
            Ok(())
        );
    }

    #[tokio::test]
    async fn server_journey_enforces_owner_host_redaction_swap_and_fake_cli_launch() {
        let tmp = std::env::temp_dir().join(format!("af-rt-journey-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Arc::new(DeskDb::open_in_memory(None).unwrap());
        let state = Arc::new(crate::batch2_state::Batch2State::default());
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = IngressMode::Local;
        let owner = "desktop_owner:local-human";
        let mobile = "mobile:standard:dev-1";
        let host_kind = current_runtime_host_kind();
        let host_id = current_host_id_in(&tmp).unwrap();
        let host_id_persisted = std::fs::read_to_string(tmp.join("runtime-host-id")).unwrap();
        assert_eq!(host_id_persisted.trim(), host_id);
        assert_eq!(current_host_id_in(&tmp).unwrap(), host_id);
        let host = HostInfoDto {
            host_kind,
            host_id,
            supports_local_paths: host_kind != "cloud_vm",
        };

        let make_ctx =
            |actor: &'static str, raw_query: Option<&'static str>, body: &'static [u8]| {
                crate::routes_batch2::Batch2Context {
                    db: &db,
                    state: &state,
                    server_state: None,
                    tailscale_serve: None,
                    ssh_attach: None,
                    ingress_mode: &ingress,
                    attach_session: None,
                    actor,
                    origin: None,
                    peer_ip: None,
                    bearer_token: None,
                    tailscale_ingress_host: None,
                    tailscale_authenticated: false,
                    data_dir: &tmp,
                    host_state: &host_state,
                    model_discovery: None,
                    install_token: "",
                    version: "test",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    raw_query,
                    content_type: Some("application/json"),
                    body,
                }
            };

        let deny_get = providers_secrets::handle(
            &Method::GET,
            "/providers/runtime-settings",
            &make_ctx(mobile, None, &[]),
        )
        .await
        .unwrap();
        assert_eq!(deny_get.status(), StatusCode::FORBIDDEN);

        let mobile_create_body = Box::leak(
            serde_json::to_vec(&json!({
                "providerKind": "codex",
                "label": "비소유자",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/mobile-custom",
            }))
            .unwrap()
            .into_boxed_slice(),
        );
        let deny_create = providers_secrets::handle(
            &Method::POST,
            "/provider-accounts",
            &make_ctx(mobile, None, mobile_create_body),
        )
        .await
        .unwrap();
        assert_eq!(deny_create.status(), StatusCode::FORBIDDEN);

        let del_missing_query = "providerId=codex";
        let deny_del = providers_secrets::handle(
            &Method::DELETE,
            "/providers/runtime-settings",
            &make_ctx(owner, Some(del_missing_query), &[]),
        )
        .await
        .unwrap();
        assert_eq!(deny_del.status(), StatusCode::BAD_REQUEST);

        let del_mismatch_query = Box::leak(
            format!(
                "providerId=codex&hostKind={}&hostId=wrong-host",
                host.host_kind
            )
            .into_boxed_str(),
        );
        let mismatch_del = providers_secrets::handle(
            &Method::DELETE,
            "/providers/runtime-settings",
            &make_ctx(owner, Some(del_mismatch_query), &[]),
        )
        .await
        .unwrap();
        assert_eq!(mismatch_del.status(), StatusCode::CONFLICT);

        let acc_a = db
            .create_provider_account(&json!({
                "id": "codex-a",
                "providerKind": "codex",
                "label": "계정A",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/codex-a",
            }))
            .unwrap();
        let acc_b = db
            .create_provider_account(&json!({
                "id": "codex-b",
                "providerKind": "codex",
                "label": "계정B",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/codex-b",
            }))
            .unwrap();
        let gen_a_before = acc_a["authGeneration"].as_i64().unwrap_or(1);
        let gen_b_before = acc_b["authGeneration"].as_i64().unwrap_or(1);

        let swap_body = Box::leak(
            serde_json::to_vec(&json!({
                "providerId": "codex",
                "hostKind": host.host_kind,
                "hostId": host.host_id,
                "accountDirs": {
                    "codex-a": "profiles/codex-b",
                    "codex-b": "profiles/codex-a"
                }
            }))
            .unwrap()
            .into_boxed_slice(),
        );
        let swap_resp = providers_secrets::handle(
            &Method::PUT,
            "/providers/runtime-settings",
            &make_ctx(owner, None, swap_body),
        )
        .await
        .unwrap();
        assert_eq!(swap_resp.status(), StatusCode::OK);
        let after_a = db.get_provider_account("codex-a").unwrap();
        let after_b = db.get_provider_account("codex-b").unwrap();
        assert_eq!(after_a["profileDir"].as_str(), Some("profiles/codex-b"));
        assert_eq!(after_b["profileDir"].as_str(), Some("profiles/codex-a"));
        assert!(after_a["authGeneration"].as_i64().unwrap() > gen_a_before);
        assert!(after_b["authGeneration"].as_i64().unwrap() > gen_b_before);

        let mut dirty_file = RuntimeSettingsFile::default();
        dirty_file.global.insert(
            "codex".to_string(),
            ProviderRuntimeConfig {
                env: BTreeMap::from([
                    ("API_KEY".to_string(), "disk-secret-never-leak".to_string()),
                    ("SAFE_MODE".to_string(), "ok".to_string()),
                ]),
                args: vec![
                    "-c".to_string(),
                    "sandbox_mode=danger-full-access".to_string(),
                ],
                ..ProviderRuntimeConfig::default()
            },
        );
        save_runtime_settings_file(&tmp, &mut dirty_file, host.host_kind).unwrap();
        let get_resp = providers_secrets::handle(
            &Method::GET,
            "/providers/runtime-settings",
            &make_ctx(owner, None, &[]),
        )
        .await
        .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);
        let get_text = serde_json::to_string(&body_json(get_resp).await).unwrap();
        assert!(!get_text.contains("disk-secret-never-leak"));
        assert!(!get_text.contains("danger-full-access"));
        let _ = std::fs::remove_file(runtime_settings_path(&tmp));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fake_cli = tmp.join("fake-codex");
            let capture = tmp.join("captured.txt");
            let custom_cfg = tmp.join("codex-custom-home");
            std::fs::create_dir_all(&custom_cfg).unwrap();
            let script = format!(
                "#!/bin/sh\nprintf '%s|%s|%s\\n' \"$CODEX_HOME\" \"$DEMO_FLAG\" \"$*\" > '{}'\n",
                capture.display()
            );
            std::fs::write(&fake_cli, script).unwrap();
            std::fs::set_permissions(&fake_cli, std::fs::Permissions::from_mode(0o755)).unwrap();

            let save_body = Box::leak(
                serde_json::to_vec(&json!({
                    "providerId": "codex",
                    "hostKind": host.host_kind,
                    "hostId": host.host_id,
                    "command": fake_cli.display().to_string(),
                    "configDir": custom_cfg.display().to_string(),
                    "args": ["--color", "never"],
                    "env": { "DEMO_FLAG": "active" }
                }))
                .unwrap()
                .into_boxed_slice(),
            );
            let save_resp = providers_secrets::handle(
                &Method::PUT,
                "/providers/runtime-settings",
                &make_ctx(owner, None, save_body),
            )
            .await
            .unwrap();
            assert_eq!(save_resp.status(), StatusCode::OK);

            let exec_state = crate::runtime_state::ExecEnvState::default();
            let cli = crate::providers::drivers::ProviderCli::resolve_for_project(
                &exec_state,
                SupportedProvider::Codex,
                &tmp,
                &tmp,
                None,
            )
            .unwrap();
            assert_eq!(cli.binary, fake_cli);
            let rt = resolve_runtime_launch(
                &tmp,
                &resolve_user_home_dir(&tmp),
                SupportedProvider::Codex,
                None,
            )
            .unwrap()
            .unwrap();
            let mut pre_launch_env = BTreeMap::new();
            crate::providers::runtime_settings::apply_config_dir_to_env(&mut pre_launch_env, &rt);
            assert_eq!(
                pre_launch_env.get("CODEX_HOME").map(String::as_str),
                Some(custom_cfg.display().to_string().as_str())
            );
            let transport = crate::providers::TurnTransport::OneShotCli {
                spawn: crate::providers::ProcessSpec {
                    args: vec!["--".to_string(), "prompt".to_string()],
                    input: None,
                    env: pre_launch_env,
                    env_remove: Vec::new(),
                    login_guard: crate::providers::login_dirs::LoginDirGuard::Unguarded,
                    settings_at: None,
                    write_boundary: Default::default(),
                },
                dialect: crate::providers::StreamDialect::CodexJsonl,
                startup_timeout: crate::providers::StartupTimeout::Standard,
                interactive_control: None,
            }
            .with_runtime_launch(&rt);
            let spawn = transport.spawn_spec();
            let mut cmd = tokio::process::Command::new(&cli.binary);
            cmd.args(&spawn.args).envs(&spawn.env).current_dir(&cli.cwd);
            let status = cmd.status().await.unwrap();
            assert!(status.success());
            let captured = std::fs::read_to_string(&capture).unwrap();
            assert!(captured.contains(&custom_cfg.display().to_string()));
            assert!(captured.contains("active"));
            assert!(captured.contains("--color never -- prompt"));

            db.create_project(&json!({
                "id": "proj-rt-1",
                "name": "RT Project",
                "path": tmp.display().to_string(),
            }))
            .unwrap();
            let inherited_conflict_body = Box::leak(
                serde_json::to_vec(&json!({
                    "providerId": "codex",
                    "projectId": "proj-rt-1",
                    "hostKind": host.host_kind,
                    "hostId": host.host_id,
                    "accountDirs": {
                        "codex-a": custom_cfg.display().to_string()
                    }
                }))
                .unwrap()
                .into_boxed_slice(),
            );
            let conflict_resp = providers_secrets::handle(
                &Method::PUT,
                "/providers/runtime-settings",
                &make_ctx(owner, None, inherited_conflict_body),
            )
            .await
            .unwrap();
            assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
            let conflict_json = body_json(conflict_resp).await;
            assert_eq!(
                conflict_json["error"]["code"].as_str(),
                Some("config_account_dir_conflict")
            );

            std::fs::write(runtime_settings_path(&tmp), b"{corrupted").unwrap();
            assert!(
                resolve_runtime_launch(
                    &tmp,
                    &resolve_user_home_dir(&tmp),
                    SupportedProvider::Codex,
                    None,
                )
                .is_err()
            );
            let _ = std::fs::remove_file(runtime_settings_path(&tmp));

            let shared_cross_dir = tmp.join("shared-cross-provider-home");
            std::fs::create_dir_all(&shared_cross_dir).unwrap();
            let proj_claude_body = Box::leak(
                serde_json::to_vec(&json!({
                    "providerId": "claude",
                    "projectId": "proj-rt-1",
                    "hostKind": host.host_kind,
                    "hostId": host.host_id,
                    "configDir": shared_cross_dir.display().to_string()
                }))
                .unwrap()
                .into_boxed_slice(),
            );
            let proj_claude_resp = providers_secrets::handle(
                &Method::PUT,
                "/providers/runtime-settings",
                &make_ctx(owner, None, proj_claude_body),
            )
            .await
            .unwrap();
            assert_eq!(proj_claude_resp.status(), StatusCode::OK);

            let global_codex_body = Box::leak(
                serde_json::to_vec(&json!({
                    "providerId": "codex",
                    "hostKind": host.host_kind,
                    "hostId": host.host_id,
                    "configDir": shared_cross_dir.display().to_string()
                }))
                .unwrap()
                .into_boxed_slice(),
            );
            let global_codex_resp = providers_secrets::handle(
                &Method::PUT,
                "/providers/runtime-settings",
                &make_ctx(owner, None, global_codex_body),
            )
            .await
            .unwrap();
            assert_eq!(global_codex_resp.status(), StatusCode::CONFLICT);
            let cross_json = body_json(global_codex_resp).await;
            assert_eq!(
                cross_json["error"]["code"].as_str(),
                Some("config_dir_conflict")
            );

            let shared_acc_dir = "profiles/shared-race";
            let put_a_body = Box::leak(
                serde_json::to_vec(&json!({
                    "providerId": "codex",
                    "hostKind": host.host_kind,
                    "hostId": host.host_id,
                    "accountDirs": { "codex-a": shared_acc_dir }
                }))
                .unwrap()
                .into_boxed_slice(),
            );
            let put_b_body = Box::leak(
                serde_json::to_vec(&json!({
                    "providerId": "codex",
                    "hostKind": host.host_kind,
                    "hostId": host.host_id,
                    "accountDirs": { "codex-b": shared_acc_dir }
                }))
                .unwrap()
                .into_boxed_slice(),
            );
            let ctx_a = make_ctx(owner, None, put_a_body);
            let ctx_b = make_ctx(owner, None, put_b_body);
            let (resp_a, resp_b) = tokio::join!(
                providers_secrets::handle(&Method::PUT, "/providers/runtime-settings", &ctx_a),
                providers_secrets::handle(&Method::PUT, "/providers/runtime-settings", &ctx_b),
            );
            let mut statuses = [resp_a.unwrap().status(), resp_b.unwrap().status()];
            statuses.sort_by_key(|s| s.as_u16());
            assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
            let final_a = db.get_provider_account("codex-a").unwrap();
            let final_b = db.get_provider_account("codex-b").unwrap();
            assert_ne!(
                final_a["profileDir"].as_str(),
                final_b["profileDir"].as_str()
            );
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
