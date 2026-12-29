use std::collections::BTreeMap;

use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agy_account::resolve_user_home_dir;
use crate::providers::SupportedProvider;
use crate::providers::runtime_settings::{
    ProviderRuntimeConfig, RESERVED_ENV_PREFIXES, RuntimeValidationContext, RuntimeValidationIssue,
    args_note_for_provider, capabilities_for_provider, config_dir_note_for_provider,
    current_host_id, default_config_dir_display, default_profile_dir_for_account,
    effective_runtime_config_for, load_runtime_settings_file, normalize_host_kind,
    other_provider_config_dirs, reserved_env_vars_for_provider, save_runtime_settings_file,
    snapshot_accounts_from_values, validate_runtime_config,
};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body};
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::detect_current_host_kind;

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
    account_dirs: BTreeMap<String, String>,
}

impl RuntimeSettingsMutationBody {
    fn to_config(&self) -> ProviderRuntimeConfig {
        ProviderRuntimeConfig {
            command: self.command.clone(),
            config_dir: self.config_dir.clone(),
            args: self.args.clone(),
            env: self.env.clone(),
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

fn current_host_info() -> HostInfoDto {
    let host_kind = detect_current_host_kind();
    HostInfoDto {
        host_kind,
        host_id: current_host_id(),
        supports_local_paths: host_kind != "cloud_vm",
    }
}

fn require_owner(ctx: &Batch2Context<'_>) -> Result<(), Response<Full<Bytes>>> {
    if crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return Ok(());
    }
    Err(json_error_opts(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Only the Nara owner can access provider runtime settings.",
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn validate_target_host_code(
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

fn validate_target_host(
    req_host_kind: Option<&str>,
    req_host_id: Option<&str>,
    host: &HostInfoDto,
    ctx: &Batch2Context<'_>,
) -> Result<(), Response<Full<Bytes>>> {
    validate_target_host_code(req_host_kind, req_host_id, host).map_err(|(status, code, msg)| {
        json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp)
    })
}

async fn resolve_project_scope(
    ctx: &Batch2Context<'_>,
    raw_project_id: Option<&str>,
) -> Result<Option<(String, String)>, Response<Full<Bytes>>> {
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
        Err(err) => Err(db_error_response(err, &b1)),
    }
}

fn build_provider_entry(
    provider: SupportedProvider,
    file: &crate::providers::runtime_settings::RuntimeSettingsFile,
    project_id: Option<&str>,
    accounts: &[crate::providers::runtime_settings::AccountDirSnapshot],
) -> Value {
    let desc = provider.descriptor();
    let caps = capabilities_for_provider(provider);
    let global = file
        .global
        .get(provider.id())
        .cloned()
        .unwrap_or_default()
        .normalized();
    let project_override = project_id
        .and_then(|pid| file.projects.get(pid))
        .and_then(|map| map.get(provider.id()))
        .cloned()
        .map(|cfg| cfg.normalized());
    let effective = effective_runtime_config_for(file, provider.id(), project_id);
    let provider_accounts: Vec<Value> = accounts
        .iter()
        .filter(|acc| acc.provider_kind.eq_ignore_ascii_case(provider.id()))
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
        Err(resp) => return resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let host = current_host_info();
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let file = load_runtime_settings_file(ctx.data_dir);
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
) -> Result<RuntimeSettingsMutationBody, Response<Full<Bytes>>> {
    let raw = parse_json_body(ctx.body, ctx).map_err(|r| *r)?;
    serde_json::from_value(raw).map_err(|err| {
        json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("Invalid runtime settings payload: {err}"),
            ctx.csp_host,
            ctx.skip_csp,
        )
    })
}

fn resolve_provider(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Result<SupportedProvider, Response<Full<Bytes>>> {
    SupportedProvider::from_id(raw.trim()).map_err(|_| {
        json_error_opts(
            StatusCode::BAD_REQUEST,
            "unknown_provider",
            "Unknown provider",
            ctx.csp_host,
            ctx.skip_csp,
        )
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
        Err(resp) => return resp,
    };
    let provider = match resolve_provider(&body.provider_id, ctx) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let host = current_host_info();
    if let Err(resp) = validate_target_host(
        body.host_kind.as_deref(),
        body.host_id.as_deref(),
        &host,
        ctx,
    ) {
        return resp;
    }
    let project = match resolve_project_scope(ctx, body.project_id.as_deref()).await {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let file = load_runtime_settings_file(ctx.data_dir);
    let other_cfg = other_provider_config_dirs(&file, provider, project_id);
    let home_dir = resolve_user_home_dir(ctx.data_dir);
    let candidate = body.to_config();
    let issues = validate_runtime_config(
        &candidate,
        &RuntimeValidationContext {
            provider,
            data_dir: ctx.data_dir,
            home_dir: &home_dir,
            host_kind: host.host_kind,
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
        Err(resp) => return resp,
    };
    let provider = match resolve_provider(&body.provider_id, ctx) {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let host = current_host_info();
    if let Err(resp) = validate_target_host(
        body.host_kind.as_deref(),
        body.host_id.as_deref(),
        &host,
        ctx,
    ) {
        return resp;
    }
    let project = match resolve_project_scope(ctx, body.project_id.as_deref()).await {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let mut file = load_runtime_settings_file(ctx.data_dir);
    let other_cfg = other_provider_config_dirs(&file, provider, project_id);
    let home_dir = resolve_user_home_dir(ctx.data_dir);
    let candidate = body.to_config();
    let issues = validate_runtime_config(
        &candidate,
        &RuntimeValidationContext {
            provider,
            data_dir: ctx.data_dir,
            home_dir: &home_dir,
            host_kind: host.host_kind,
            accounts: &accounts,
            account_dir_overrides: &body.account_dirs,
            other_provider_config_dirs: &other_cfg,
        },
    );
    if !issues.is_empty() {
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

    if let Some(pid) = project_id {
        if candidate.is_empty() {
            if let Some(map) = file.projects.get_mut(pid) {
                map.remove(provider.id());
                if map.is_empty() {
                    file.projects.remove(pid);
                }
            }
        } else {
            file.projects
                .entry(pid.to_string())
                .or_default()
                .insert(provider.id().to_string(), candidate);
        }
    } else if candidate.is_empty() {
        file.global.remove(provider.id());
    } else {
        file.global.insert(provider.id().to_string(), candidate);
    }

    if let Err(err) = save_runtime_settings_file(ctx.data_dir, &mut file, host.host_kind) {
        return json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            &err,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let updated_entry = build_provider_entry(provider, &file, project_id, &accounts);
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
        Err(resp) => return resp,
    };
    let project = match resolve_project_scope(ctx, query.get("projectId").map(String::as_str)).await
    {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let project_id = project.as_ref().map(|(id, _)| id.as_str());
    let host = current_host_info();
    let mut file = load_runtime_settings_file(ctx.data_dir);
    if let Some(pid) = project_id {
        if let Some(map) = file.projects.get_mut(pid) {
            map.remove(provider.id());
            if map.is_empty() {
                file.projects.remove(pid);
            }
        }
    } else {
        file.global.remove(provider.id());
    }
    if let Err(err) = save_runtime_settings_file(ctx.data_dir, &mut file, host.host_kind) {
        return json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "write_failed",
            &err,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let accounts_raw = match run_db(ctx.db, |db| db.list_provider_accounts()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let accounts = snapshot_accounts_from_values(&accounts_raw);
    let entry = build_provider_entry(provider, &file, project_id, &accounts);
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
        return resp;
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
    use super::*;

    #[test]
    fn rejects_invalid_and_mismatched_target_hosts() {
        let host = HostInfoDto {
            host_kind: "local_mac",
            host_id: "mac-studio-1".to_string(),
            supports_local_paths: true,
        };
        assert_eq!(
            validate_target_host_code(Some("unknown_host"), None, &host),
            Err((
                StatusCode::BAD_REQUEST,
                "invalid_host_kind",
                "Unknown hostKind value.",
            ))
        );
        assert_eq!(
            validate_target_host_code(Some("cloud_vm"), None, &host),
            Err((
                StatusCode::CONFLICT,
                "host_mismatch",
                "Target hostKind does not match this server.",
            ))
        );
        assert_eq!(
            validate_target_host_code(Some("local_mac"), Some("other-mac"), &host),
            Err((
                StatusCode::CONFLICT,
                "host_mismatch",
                "Target hostId does not match this server.",
            ))
        );
        assert_eq!(
            validate_target_host_code(Some("local_mac"), Some("mac-studio-1"), &host),
            Ok(())
        );
    }
}
