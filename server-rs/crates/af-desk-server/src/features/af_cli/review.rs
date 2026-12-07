use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::write::now_iso;
use af_desk_db::{
    ProjectionReader, is_provider_disabled, is_setup_completed, read_disabled_providers,
    read_settings_json,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::providers::SupportedProvider;
use crate::providers::drivers::is_safe_effort_token;
use crate::routes_batch1::{parse_query_map, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body};
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::cli::{AfCallKind, AfInvokeOptions, AfInvokeResult, invoke_af_with_options};

const AFDESK_REVIEW_CAPABILITY: &str = "afdesk/6";
const AFDESK_AGY_REVIEW_CAPABILITY: &str = "afdesk/8";
const DEFAULT_POOL_PROVIDERS: [SupportedProvider; 2] =
    [SupportedProvider::Claude, SupportedProvider::Codex];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewProviderInput<'a> {
    pub provider: &'a str,
    pub disabled: bool,
    pub supports_review_config: bool,
    pub has_backend: bool,
    pub pinned: bool,
    pub has_launcher: bool,
    pub credential: &'a str,
    pub logged_in: Option<bool>,
    pub allow_agy_review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredReviewSlot {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredReviewConfig {
    pub slots: Vec<DeclaredReviewSlot>,
    pub max_parallel: u64,
}

pub fn evaluate_provider_usability(
    input: &ReviewProviderInput<'_>,
) -> (bool, Option<&'static str>) {
    if input.disabled {
        return (false, Some("disabled"));
    }
    if !input.supports_review_config {
        if !input.pinned {
            return (false, Some("not_pinned"));
        }
        return (false, Some("unknown"));
    }
    if !input.pinned {
        return (false, Some("not_pinned"));
    }
    if !input.has_launcher {
        return (false, Some("no_launcher"));
    }
    if !input.has_backend {
        return (false, Some("no_backend"));
    }
    if input.credential == "none" {
        return (false, Some("no_credential"));
    }
    if input.credential.is_empty() || input.credential == "unknown" {
        return (false, Some("unknown"));
    }
    if input.logged_in != Some(true) {
        return (false, Some("logged_out"));
    }
    if SupportedProvider::from_id(input.provider).is_ok_and(|p| p == SupportedProvider::Agy)
        && !input.allow_agy_review
    {
        return (false, Some("unknown"));
    }
    (true, None)
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    match (method, path) {
        (&Method::GET, "/af/review/status") => Some(handle_status(ctx).await),
        (&Method::PUT, "/af/review/config") => Some(handle_update_config(ctx).await),
        (&Method::POST, "/af/review/floor") => Some(handle_set_floor(ctx).await),
        _ => None,
    }
}

pub async fn attach_start_preflight_response(
    ctx: &Batch2Context<'_>,
    resp: &mut Response<Full<Bytes>>,
) {
    let Ok(body) = serde_json::from_slice::<Value>(ctx.body) else {
        return;
    };
    let project_arg = body
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if project_arg.is_empty() {
        return;
    }
    let project_root = match resolve_review_project_root(project_arg, ctx).await {
        Ok((_, root)) => root,
        Err(_) => {
            let Ok(canon) = fs::canonicalize(PathBuf::from(project_arg)) else {
                return;
            };
            if !canon.is_dir() {
                return;
            }
            canon
        }
    };
    let Some(preflight) = collect_start_preflight(&project_root, project_arg, ctx).await else {
        return;
    };
    let old_resp = std::mem::replace(resp, Response::new(Full::new(Bytes::new())));
    let (mut parts, old_body) = old_resp.into_parts();
    use http_body_util::BodyExt;
    let Ok(collected) = old_body.collect().await else {
        return;
    };
    let bytes = collected.to_bytes();
    let Ok(mut payload) = serde_json::from_slice::<Value>(&bytes) else {
        *resp = Response::from_parts(parts, Full::new(bytes));
        return;
    };
    merge_start_preflight_into_payload(&mut payload, Some(preflight));
    let Ok(encoded) = serde_json::to_vec(&payload) else {
        *resp = Response::from_parts(parts, Full::new(bytes));
        return;
    };
    parts.headers.remove(http::header::CONTENT_LENGTH);
    *resp = Response::from_parts(parts, Full::new(Bytes::from(encoded)));
}

pub async fn collect_start_preflight(
    project_root: &Path,
    project_arg: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Value> {
    let disk_kit = read_kit_from_disk(project_root);
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    if !capabilities.iter().any(|c| c == AFDESK_REVIEW_CAPABILITY) {
        return None;
    }
    let project_id = if project_arg.trim().is_empty() {
        project_root.display().to_string()
    } else {
        project_arg.trim().to_string()
    };
    let status = build_review_status(&project_id, project_root, disk_kit, true, ctx).await;
    Some(json!({
        "supportsReviewConfig": status.get("supportsReviewConfig").cloned().unwrap_or(json!(false)),
        "floor": status.get("floor").cloned().unwrap_or(json!("cross_provider")),
        "required": status.get("required").cloned().unwrap_or(json!(2)),
        "usableCount": status.get("usableCount").cloned().unwrap_or(json!(0)),
        "recommendedMaxParallel": status.get("recommendedMaxParallel").cloned().unwrap_or(json!(1)),
        "drift": status.get("drift").cloned().unwrap_or(json!("none")),
        "declared": status.get("declared").cloned().unwrap_or_else(|| json!({ "slots": [], "maxParallel": 1 })),
        "units": status.get("units").cloned().unwrap_or_else(|| json!([])),
        "checkedAt": status.get("checkedAt").cloned().unwrap_or_else(|| json!(now_iso())),
    }))
}

async fn handle_status(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let raw_project_id = q
        .get("projectId")
        .or_else(|| q.get("project"))
        .map(String::as_str)
        .unwrap_or("");
    let refresh = matches!(q.get("refresh").map(String::as_str), Some("1" | "true"));
    let (project_id, project_root) = match resolve_review_project_root(raw_project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let disk_kit = read_kit_from_disk(&project_root);
    let status = build_review_status(&project_id, &project_root, disk_kit, refresh, ctx).await;
    json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
}

async fn handle_update_config(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let raw_project_id = body
        .get("projectId")
        .or_else(|| body.get("project"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let (project_id, project_root) = match resolve_review_project_root(raw_project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };

    let disk_kit = read_kit_from_disk(&project_root);
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    if !capabilities.iter().any(|c| c == AFDESK_REVIEW_CAPABILITY) {
        return review_error(
            StatusCode::CONFLICT,
            "kit_too_old",
            "Project kit lacks afdesk/6; upgrade kit before configuring review slots.",
            ctx,
        );
    }
    let allow_agy_review = capabilities
        .iter()
        .any(|c| c == AFDESK_AGY_REVIEW_CAPABILITY);
    let max_cap = if allow_agy_review { 3 } else { 2 };

    let Some(slots_arr) = body.get("slots").and_then(Value::as_array) else {
        return review_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'slots' must be a non-empty array",
            ctx,
        );
    };
    if slots_arr.is_empty() || slots_arr.len() > max_cap {
        return review_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("Field 'slots' must contain between 1 and {max_cap} entries"),
            ctx,
        );
    }

    let Some(max_parallel) = body.get("maxParallel").and_then(Value::as_u64) else {
        return review_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Field 'maxParallel' must be a positive integer",
            ctx,
        );
    };
    if max_parallel < 1 || max_parallel > slots_arr.len() as u64 {
        return review_error(
            StatusCode::BAD_REQUEST,
            "invalid_max_parallel",
            "Field 'maxParallel' must be between 1 and the number of configured slots",
            ctx,
        );
    }

    let mut parsed_slots = Vec::with_capacity(slots_arr.len());
    let mut seen_providers = HashSet::new();
    let status =
        build_review_status(&project_id, &project_root, disk_kit.clone(), false, ctx).await;
    if !status
        .get("supportsReviewConfig")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return review_error(
            StatusCode::CONFLICT,
            "kit_too_old",
            "af review show is unavailable for this project kit; upgrade af and project kit.",
            ctx,
        );
    }

    for entry in slots_arr {
        let Some(provider_raw) = entry.get("provider").and_then(Value::as_str) else {
            return review_error(
                StatusCode::BAD_REQUEST,
                "invalid_provider",
                "Each review slot requires a 'provider' string",
                ctx,
            );
        };
        let parsed_provider = SupportedProvider::from_id(provider_raw.trim());
        let Ok(sp) = parsed_provider else {
            return review_error(
                StatusCode::BAD_REQUEST,
                "invalid_provider",
                &format!("Unsupported review provider: {provider_raw}"),
                ctx,
            );
        };
        if sp == SupportedProvider::Agy && !allow_agy_review {
            return review_error(
                StatusCode::BAD_REQUEST,
                "invalid_provider",
                &format!("Unsupported review provider: {provider_raw}"),
                ctx,
            );
        }
        let provider = sp.descriptor().id.to_string();
        if !seen_providers.insert(provider.clone()) {
            return review_error(
                StatusCode::BAD_REQUEST,
                "duplicate_provider",
                &format!("Duplicate review provider: {provider}"),
                ctx,
            );
        }

        let model = match extract_optional_token(entry.get("model"), is_safe_model_token) {
            Ok(m) => m,
            Err(msg) => {
                return review_error(StatusCode::BAD_REQUEST, "invalid_model", &msg, ctx);
            }
        };
        let effort = match extract_optional_token(entry.get("effort"), is_safe_effort_token) {
            Ok(e) => e,
            Err(msg) => {
                return review_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_effort",
                    &msg,
                    ctx,
                );
            }
        };

        if effort.is_some() && !provider_supports_effort(&status, &provider) {
            return review_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_effort",
                &format!("Provider '{provider}' does not support reasoning effort"),
                ctx,
            );
        }
        if let (Some(model_id), Some(effort_val)) = (&model, &effort)
            && !model_allows_effort(&status, &provider, model_id, effort_val)
        {
            return review_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_effort",
                &format!(
                    "Effort '{effort_val}' is not supported for '{provider}' model '{model_id}'"
                ),
                ctx,
            );
        }

        if let Some(reason) = unusable_reason_for_provider(&status, &provider) {
            return json_response_opts(
                StatusCode::CONFLICT,
                &json!({
                    "error": {
                        "code": "provider_unusable",
                        "message": format!("Provider '{provider}' is not usable ({reason})"),
                        "provider": provider,
                        "reason": reason,
                    }
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }

        parsed_slots.push(DeclaredReviewSlot {
            provider,
            model,
            effort,
        });
    }

    let mut argv = vec![
        "review".to_string(),
        "set".to_string(),
        "--project".to_string(),
        project_id.clone(),
    ];
    for slot in &parsed_slots {
        argv.push("--slot".to_string());
        argv.push(format_slot_arg(slot));
    }
    argv.push("--max-parallel".to_string());
    argv.push(max_parallel.to_string());

    let out = match invoke_af_write(&argv, &project_root, ctx).await {
        Ok(out) => out,
        Err(resp) => return resp,
    };
    if let Some(err_resp) = map_af_write_failure(&out, "invalid_review_config", ctx) {
        return err_resp;
    }

    let refreshed = build_review_status(&project_id, &project_root, disk_kit, false, ctx).await;
    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "status": refreshed,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_set_floor(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let raw_project_id = body
        .get("projectId")
        .or_else(|| body.get("project"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let confirm = body.get("confirm").and_then(Value::as_bool) == Some(true);
    if !confirm {
        return review_error(
            StatusCode::BAD_REQUEST,
            "confirmation_required",
            "Field 'confirm: true' is required before changing the project review floor",
            ctx,
        );
    }
    let floor = body
        .get("floor")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if floor != "single" && floor != "cross_provider" {
        return review_error(
            StatusCode::BAD_REQUEST,
            "invalid_floor",
            "Field 'floor' must be 'single' or 'cross_provider'",
            ctx,
        );
    }

    let (project_id, project_root) = match resolve_review_project_root(raw_project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let disk_kit = read_kit_from_disk(&project_root);
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    if !capabilities.iter().any(|c| c == AFDESK_REVIEW_CAPABILITY) {
        return review_error(
            StatusCode::CONFLICT,
            "kit_too_old",
            "Project kit lacks afdesk/6; upgrade kit before changing review floor.",
            ctx,
        );
    }

    let argv = vec![
        "project".to_string(),
        "set".to_string(),
        project_id.clone(),
        "--review-floor".to_string(),
        floor.to_string(),
    ];
    let out = match invoke_af_write(&argv, &project_root, ctx).await {
        Ok(out) => out,
        Err(resp) => return resp,
    };
    if let Some(err_resp) = map_af_write_failure(&out, "review_floor_refused", ctx) {
        return err_resp;
    }

    let refreshed = build_review_status(&project_id, &project_root, disk_kit, false, ctx).await;
    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "status": refreshed,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn invoke_af_write(
    argv: &[String],
    project_root: &Path,
    ctx: &Batch2Context<'_>,
) -> Result<AfInvokeResult, Response<Full<Bytes>>> {
    invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: project_root,
        argv,
        kind: AfCallKind::Write,
        human: true,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .map_err(|err| review_error(StatusCode::BAD_GATEWAY, err.code, &err.message, ctx))
}

fn map_af_write_failure(
    out: &AfInvokeResult,
    default_code: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if out.timed_out {
        return Some(review_error(
            StatusCode::GATEWAY_TIMEOUT,
            "af_timeout",
            "af command timed out",
            ctx,
        ));
    }
    if out.code == Some(0) {
        return None;
    }
    let exit_code = out.code.unwrap_or(-1);
    let (status, code) = match exit_code {
        78 => (StatusCode::CONFLICT, "kit_too_old"),
        2 => (StatusCode::UNPROCESSABLE_ENTITY, default_code),
        _ => (StatusCode::BAD_GATEWAY, "af_failed"),
    };
    let msg = first_non_empty_line(&out.stderr)
        .or_else(|| first_non_empty_line(&out.stdout))
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("af exited with code {exit_code}"));
    Some(review_error(status, code, &msg, ctx))
}

async fn build_review_status(
    project_id: &str,
    project_root: &Path,
    disk_kit: Option<Value>,
    refresh: bool,
    ctx: &Batch2Context<'_>,
) -> Value {
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    let has_afdesk6 = capabilities.iter().any(|c| c == AFDESK_REVIEW_CAPABILITY);
    let allow_agy_review = capabilities
        .iter()
        .any(|c| c == AFDESK_AGY_REVIEW_CAPABILITY);
    let max_cap = if allow_agy_review { 3usize } else { 2usize };

    let settings = read_settings_json(ctx.data_dir);
    let setup_completed = is_setup_completed(&settings);
    let disabled = read_disabled_providers(ctx.data_dir);
    let setup_status = ctx
        .state
        .setup_status_cache
        .get_status(ctx.data_dir, setup_completed, refresh)
        .await;
    let accounts = run_db(ctx.db, |db| db.list_provider_accounts())
        .await
        .unwrap_or_default();

    let (available_models, supports_effort) = build_provider_model_metadata(ctx, &accounts);
    let show_json = if has_afdesk6 {
        invoke_review_show(project_id, project_root, ctx).await
    } else {
        None
    };

    let (supports_review_config, degraded_reason) = match (&show_json, has_afdesk6) {
        (Some(_), true) => (true, None),
        (None, false) => (false, Some("kit_too_old")),
        (None, true) => (false, Some("af_unavailable")),
        (Some(_), false) => (false, Some("kit_too_old")),
    };

    let disk_pins = extract_kit_pinned_providers(disk_kit.as_ref());
    let show_val = show_json.as_ref();
    let backend = show_val
        .and_then(|v| v.get("backend"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let global_has_backend = backend
        .as_deref()
        .is_some_and(|b| !b.eq_ignore_ascii_case("none") && !b.eq_ignore_ascii_case("unavailable"));
    let profile = show_val
        .and_then(|v| v.get("profile"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let floor = show_val
        .and_then(|v| v.get("floor"))
        .and_then(Value::as_str)
        .filter(|s| *s == "single" || *s == "cross_provider")
        .unwrap_or("cross_provider")
        .to_string();
    let required = show_val
        .and_then(|v| v.get("required"))
        .and_then(Value::as_u64)
        .unwrap_or(if floor == "single" { 1 } else { 2 });
    let declared = parse_declared_config(show_val);

    let mut raw_units_by_provider: BTreeMap<String, &Value> = BTreeMap::new();
    if let Some(arr) = show_val
        .and_then(|v| v.get("units"))
        .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(p) = item
                .get("provider")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            {
                raw_units_by_provider.entry(p).or_insert(item);
            }
        }
    }

    let mut ordered_providers: Vec<String> = DEFAULT_POOL_PROVIDERS
        .iter()
        .map(|p| p.descriptor().id.to_string())
        .collect();
    for p in raw_units_by_provider.keys() {
        let is_blocked_agy = !allow_agy_review
            && SupportedProvider::from_id(p).is_ok_and(|sp| sp == SupportedProvider::Agy);
        if !ordered_providers.contains(p) && !is_blocked_agy {
            ordered_providers.push(p.clone());
        }
    }

    let mut units_out = Vec::with_capacity(ordered_providers.len());
    let mut usable_count = 0usize;

    for provider in ordered_providers {
        let raw_unit = raw_units_by_provider.get(&provider).copied();
        let check = setup_status.checks.iter().find(|c| c.id == provider);
        let pinned = raw_unit
            .and_then(|u| u.get("pinned").and_then(Value::as_bool))
            .unwrap_or_else(|| disk_pins.contains(&provider));
        let version = raw_unit
            .and_then(|u| u.get("version").and_then(Value::as_str))
            .map(ToString::to_string);
        let launcher = parse_launcher_field(raw_unit);
        let has_launcher = launcher.is_some();
        let unit_backend_ok = raw_unit
            .and_then(|u| {
                u.get("sandbox")
                    .or_else(|| u.get("backend"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(global_has_backend);
        let credential = raw_unit
            .and_then(|u| u.get("credential").and_then(Value::as_str))
            .unwrap_or(if supports_review_config {
                "none"
            } else {
                "unknown"
            });

        let is_disabled = is_provider_disabled(&provider, &disabled);
        let logged_in = check.and_then(|c| c.logged_in);
        let login_expires_at = check.and_then(|c| c.login_expires_at.clone());
        let (usable, reason) = evaluate_provider_usability(&ReviewProviderInput {
            provider: &provider,
            disabled: is_disabled,
            supports_review_config,
            has_backend: unit_backend_ok,
            pinned,
            has_launcher,
            credential,
            logged_in,
            allow_agy_review,
        });
        if usable {
            usable_count += 1;
        }

        let (account_count, account_labels) = summarize_provider_accounts(&accounts, &provider);
        let provider_supports_effort = supports_effort
            .get(&provider)
            .and_then(Value::as_bool)
            .unwrap_or(false);

        units_out.push(json!({
            "provider": provider,
            "pinned": pinned,
            "version": version,
            "launcher": launcher,
            "credential": credential,
            "loggedIn": logged_in,
            "loginExpiresAt": login_expires_at,
            "disabled": is_disabled,
            "usable": usable,
            "reason": reason,
            "supportsEffort": provider_supports_effort,
            "accountCount": account_count,
            "accountLabels": account_labels,
        }));
    }

    let capped_usable = usable_count.min(max_cap);
    let recommended_max_parallel = if capped_usable >= 2 { 2 } else { 1 };
    let drift = compute_drift(supports_review_config, declared.slots.len(), capped_usable);

    json!({
        "projectId": project_id,
        "supportsReviewConfig": supports_review_config,
        "degradedReason": degraded_reason,
        "kitCapabilities": capabilities,
        "profile": profile,
        "backend": backend,
        "floor": floor,
        "required": required,
        "usableCount": capped_usable,
        "maxParallelCap": max_cap,
        "recommendedMaxParallel": recommended_max_parallel,
        "drift": drift,
        "declared": declared,
        "units": units_out,
        "availableModels": Value::Object(available_models),
        "supportsEffort": Value::Object(supports_effort),
        "checkedAt": now_iso(),
    })
}

async fn invoke_review_show(
    project_id: &str,
    project_root: &Path,
    ctx: &Batch2Context<'_>,
) -> Option<Value> {
    let argv = vec![
        "review".to_string(),
        "show".to_string(),
        "--json".to_string(),
        "--project".to_string(),
        project_id.to_string(),
    ];
    let out = invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: project_root,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    .ok()?;
    if out.timed_out || out.code != Some(0) {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(out.stdout.trim()).ok()?;
    if parsed.is_object() {
        Some(parsed)
    } else {
        None
    }
}

fn parse_declared_config(show_val: Option<&Value>) -> DeclaredReviewConfig {
    let Some(decl) = show_val.and_then(|v| v.get("declared")) else {
        return DeclaredReviewConfig {
            slots: Vec::new(),
            max_parallel: 1,
        };
    };
    let max_parallel = decl
        .get("max_parallel")
        .or_else(|| decl.get("maxParallel"))
        .and_then(Value::as_u64)
        .filter(|n| *n >= 1)
        .unwrap_or(1);
    let slots = decl
        .get("slots")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let provider = item
                        .get("provider")
                        .or_else(|| item.get("reviewer"))
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())?;
                    let model = item
                        .get("model")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    let effort = item
                        .get("effort")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    Some(DeclaredReviewSlot {
                        provider,
                        model,
                        effort,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    DeclaredReviewConfig {
        slots,
        max_parallel,
    }
}

fn compute_drift(
    supports_review_config: bool,
    declared_count: usize,
    usable_count: usize,
) -> &'static str {
    if !supports_review_config {
        return "none";
    }
    match usable_count.cmp(&declared_count) {
        std::cmp::Ordering::Less => "fewer",
        std::cmp::Ordering::Greater => "more",
        std::cmp::Ordering::Equal => "none",
    }
}

fn extract_kit_capabilities(disk_kit: Option<&Value>) -> Vec<String> {
    let Some(kit_val) = disk_kit else {
        return Vec::new();
    };
    let kit_obj = kit_val
        .get("kit")
        .filter(|v| v.is_object())
        .unwrap_or(kit_val);
    kit_obj
        .get("capabilities")
        .or_else(|| kit_val.get("capabilities"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_kit_pinned_providers(disk_kit: Option<&Value>) -> HashSet<String> {
    let mut pins = HashSet::new();
    let Some(kit_val) = disk_kit else {
        return pins;
    };
    let kit_obj = kit_val
        .get("kit")
        .filter(|v| v.is_object())
        .unwrap_or(kit_val);
    for key in ["pinned_providers", "pinnedProviders", "pinned"] {
        if let Some(arr) = kit_obj
            .get(key)
            .or_else(|| kit_val.get(key))
            .and_then(Value::as_array)
        {
            for v in arr {
                if let Some(s) = v.as_str().map(|s| s.trim().to_ascii_lowercase())
                    && !s.is_empty()
                {
                    pins.insert(s);
                }
            }
        }
    }
    for key in ["toolchain", "toolchains", "pinned"] {
        if let Some(obj) = kit_obj
            .get(key)
            .or_else(|| kit_val.get(key))
            .and_then(Value::as_object)
        {
            for (k, v) in obj {
                let present = match v {
                    Value::Null => false,
                    Value::Bool(b) => *b,
                    Value::String(s) => !s.trim().is_empty(),
                    Value::Object(_) | Value::Array(_) | Value::Number(_) => true,
                };
                if present {
                    pins.insert(k.trim().to_ascii_lowercase());
                }
            }
        }
    }
    pins
}

fn parse_launcher_field(unit: Option<&Value>) -> Option<String> {
    let raw = unit.and_then(|u| u.get("launcher"))?;
    match raw {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Bool(true) => Some("configured".to_string()),
        _ => None,
    }
}

fn build_provider_model_metadata(
    ctx: &Batch2Context<'_>,
    accounts: &[Value],
) -> (Map<String, Value>, Map<String, Value>) {
    let snapshot_entries = ctx
        .model_discovery
        .map(|cache| cache.snapshot_providers(ctx.data_dir, accounts))
        .unwrap_or_default();
    let mut available_models = Map::new();
    let mut supports_effort = Map::new();
    for provider in SupportedProvider::ALL {
        let desc = provider.descriptor();
        let pid = desc.id;
        supports_effort.insert(pid.to_string(), Value::Bool(desc.models.reasoning_effort));
        let models = snapshot_entries
            .iter()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(pid))
            .and_then(|entry| entry.get("models"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        available_models.insert(pid.to_string(), models);
    }
    (available_models, supports_effort)
}

fn summarize_provider_accounts(accounts: &[Value], provider: &str) -> (usize, Vec<String>) {
    let mut count = 0usize;
    let mut labels = Vec::new();
    for acc in accounts {
        let acc_provider = acc
            .get("providerKind")
            .or_else(|| acc.get("provider"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        if acc_provider.as_deref() != Some(provider) {
            continue;
        }
        if acc.get("enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if acc.get("archivedAt").is_some_and(|v| !v.is_null()) {
            continue;
        }
        count += 1;
        if let Some(label) = acc
            .get("label")
            .or_else(|| acc.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            labels.push(label.to_string());
        }
    }
    (count, labels)
}

fn provider_supports_effort(status: &Value, provider: &str) -> bool {
    status
        .get("supportsEffort")
        .and_then(|m| m.get(provider))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            SupportedProvider::from_id(provider)
                .is_ok_and(|p| p.descriptor().models.reasoning_effort)
        })
}

fn model_allows_effort(status: &Value, provider: &str, model_id: &str, effort: &str) -> bool {
    let Some(models) = status
        .get("availableModels")
        .and_then(|m| m.get(provider))
        .and_then(Value::as_array)
    else {
        return true;
    };
    let Some(model_obj) = models.iter().find(|item| {
        item.get("id").and_then(Value::as_str) == Some(model_id)
            || item.get("resolvedId").and_then(Value::as_str) == Some(model_id)
    }) else {
        return true;
    };
    let Some(efforts) = model_obj.get("efforts").and_then(Value::as_array) else {
        return true;
    };
    if efforts.is_empty() {
        return false;
    }
    efforts
        .iter()
        .filter_map(Value::as_str)
        .any(|e| e.eq_ignore_ascii_case(effort))
}

fn unusable_reason_for_provider(status: &Value, provider: &str) -> Option<String> {
    let units = status.get("units")?.as_array()?;
    let unit = units
        .iter()
        .find(|u| u.get("provider").and_then(Value::as_str) == Some(provider))?;
    if unit.get("usable").and_then(Value::as_bool) == Some(true) {
        None
    } else {
        Some(
            unit.get("reason")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
        )
    }
}

pub fn format_slot_arg(slot: &DeclaredReviewSlot) -> String {
    match (&slot.model, &slot.effort) {
        (Some(m), Some(e)) => format!("{}:{m}:{e}", slot.provider),
        (Some(m), None) => format!("{}:{m}", slot.provider),
        (None, Some(e)) => format!("{}::{e}", slot.provider),
        (None, None) => slot.provider.clone(),
    }
}

fn extract_optional_token(
    raw: Option<&Value>,
    validator: fn(&str) -> bool,
) -> Result<Option<String>, String> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(s) = val.as_str() else {
        return Err("Token field must be a string or null".to_string());
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !validator(trimmed) {
        return Err(format!("Invalid token '{trimmed}'"));
    }
    Ok(Some(trimmed.to_string()))
}

fn is_safe_model_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

fn first_non_empty_line(raw: &str) -> Option<&str> {
    raw.lines().map(str::trim).find(|line| !line.is_empty())
}

fn review_error(
    status: StatusCode,
    code: &str,
    message: &str,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, ctx.csp_host, ctx.skip_csp)
}

pub fn merge_start_preflight_into_payload(payload: &mut Value, preflight: Option<Value>) {
    if let (Some(obj), Some(pf)) = (payload.as_object_mut(), preflight) {
        obj.insert("reviewPreflight".to_string(), pf);
    }
}

async fn resolve_review_project_root(
    raw_project_id: &str,
    ctx: &Batch2Context<'_>,
) -> Result<(String, PathBuf), Response<Full<Bytes>>> {
    let project_id = raw_project_id.trim().to_string();
    let bytes = project_id.as_bytes();
    let valid_id = !bytes.is_empty()
        && bytes.len() <= 128
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
    if !valid_id {
        return Err(review_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Valid project ID is required",
            ctx,
        ));
    }
    let pid = project_id.clone();
    let db_path = run_db(ctx.db, move |db| {
        if let Ok(proj) = db.get_project(&pid) {
            return Ok(Some(proj.path));
        }
        if let Ok(projects) = db.list_projects(false)
            && let Some(found) = projects.into_iter().find(|p| p.slug == pid || p.id == pid)
        {
            return Ok(Some(found.path));
        }
        Ok(None)
    })
    .await
    .ok()
    .flatten();
    let candidate = db_path.or_else(|| {
        let reader = ProjectionReader::for_data_dir(ctx.data_dir);
        let conn = reader.open_readonly()?;
        conn.query_row(
            "SELECT path FROM projects WHERE id = ?1 LIMIT 1",
            [&project_id],
            |r| r.get::<_, String>(0),
        )
        .ok()
    });
    let Some(raw_path) = candidate else {
        return Err(review_error(
            StatusCode::NOT_FOUND,
            "project_not_found",
            &format!("Project not found: {project_id}"),
            ctx,
        ));
    };
    let Ok(canon) = fs::canonicalize(&raw_path) else {
        return Err(review_error(
            StatusCode::NOT_FOUND,
            "project_not_found",
            &format!("Project directory does not exist: {raw_path}"),
            ctx,
        ));
    };
    if !canon.is_dir() {
        return Err(review_error(
            StatusCode::NOT_FOUND,
            "project_not_found",
            &format!("Project directory does not exist: {raw_path}"),
            ctx,
        ));
    }
    Ok((project_id, canon))
}

fn read_kit_from_disk(project_root: &Path) -> Option<Value> {
    let kit_path = project_root
        .join(".git")
        .join("agent-flow")
        .join("kit")
        .join("kit.json");
    let raw = fs::read_to_string(kit_path).ok()?;
    let val = serde_json::from_str::<Value>(&raw).ok()?;
    val.is_object().then_some(val)
}
