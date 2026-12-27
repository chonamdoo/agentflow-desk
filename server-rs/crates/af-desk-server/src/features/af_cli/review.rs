use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::write::now_iso;
use af_desk_db::{
    is_provider_disabled, is_setup_completed, read_disabled_providers, read_settings_json,
};
use af_protocol::policy::normalize_provider_key;
use af_protocol::review_policy::{
    LegacyReviewConfig, LegacyReviewSlot, MAX_REVIEW_ROUNDS, MIN_REVIEW_ROUNDS, ReviewFloor,
    ReviewPolicy, ReviewPolicyErrorCode, count_distinct_primary_providers, effective_max_parallel,
    legacy_max_slot_cap, parse_review_show_policy, serialize_review_policy_stdin,
    validate_legacy_review_config, validate_review_policy,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::batch1_context::db_error_response;
pub use crate::capability::FeatureSupport;
use crate::features::af_cli::context::AfHttpContext;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::parse_json_body_opts;
use crate::http_primitives::{parse_query_map, run_db};
use crate::providers::SupportedProvider;
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::cli::{
    AfCallKind, AfInvokeOptions, AfInvokeResult, invoke_af_with_options,
    invoke_af_with_options_and_stdin,
};
use super::compositions::resolve_project_root;
use super::review_policy_bridge::{
    build_review_support_catalog, is_extended_policy_request, map_af_write_failure,
    parse_extended_policy_request, parse_legacy_config_request,
    resolve_authorized_provider_accounts, review_policy_error_response,
};

pub use af_protocol::review_policy::{
    AFDESK_AGY_REVIEW_CAPABILITY, AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY,
    AFDESK_REVIEW_CAPABILITY,
};

fn default_pool_providers() -> Vec<SupportedProvider> {
    SupportedProvider::ALL
        .into_iter()
        .filter(|p| p.provider_id().registration().in_default_review_pool)
        .collect()
}

pub type DeclaredReviewSlot = LegacyReviewSlot;
pub type DeclaredReviewConfig = LegacyReviewConfig;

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

struct ReviewStatusBundle {
    status: Value,
    show_json: Option<Value>,
    accounts: Vec<Value>,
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
    if SupportedProvider::from_id(input.provider)
        .is_ok_and(|p| p.provider_id().registration().requires_review_opt_in)
        && !input.allow_agy_review
    {
        return (false, Some("unknown"));
    }
    (true, None)
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &AfHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    match (method, path) {
        (&Method::GET, "/af/review/status") => Some(handle_status(ctx).await),
        (&Method::PUT, "/af/review/config") => Some(handle_update_config(ctx).await),
        (&Method::POST, "/af/review/floor") => Some(handle_set_floor(ctx).await),
        _ => None,
    }
}

pub async fn collect_start_preflight_for_ctx(ctx: &AfHttpContext<'_>) -> Option<Value> {
    let body = serde_json::from_slice::<Value>(ctx.body).ok()?;
    let project_arg = body
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if project_arg.is_empty() {
        return None;
    }
    let (id, root) = resolve_start_project(project_arg, ctx).await.ok()?;
    collect_start_preflight(&root, &id, ctx).await
}

pub(super) async fn resolve_start_project(
    project: &str,
    ctx: &AfHttpContext<'_>,
) -> Result<(String, PathBuf), Box<Response<Full<Bytes>>>> {
    match resolve_project_root(project, ctx).await {
        Err(resp)
            if resp.status() == StatusCode::NOT_FOUND
                || resp.status() == StatusCode::BAD_REQUEST =>
        {
            let root = fs::canonicalize(project)
                .ok()
                .filter(|root| root.is_dir())
                .ok_or(resp)?;
            Ok((project.to_string(), root))
        }
        result => result,
    }
}

pub async fn attach_start_preflight_value(preflight: Value, resp: &mut Response<Full<Bytes>>) {
    if !resp.status().is_success() {
        return;
    }
    let old_resp = std::mem::replace(resp, Response::new(Full::new(Bytes::new())));
    let (mut parts, old_body) = old_resp.into_parts();
    use http_body_util::BodyExt;
    let Ok(collected) = old_body.collect().await;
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
    ctx: &AfHttpContext<'_>,
) -> Option<Value> {
    let disk_kit = read_kit_from_disk(project_root);
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    if !capabilities
        .iter()
        .any(|c| c == AFDESK_REVIEW_CAPABILITY || c == AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY)
    {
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
        "supportsPolicyConfig": status.get("supportsPolicyConfig").cloned().unwrap_or(json!(false)),
        "floor": status.get("floor").cloned().unwrap_or(json!(ReviewFloor::CrossProvider.as_str())),
        "required": status.get("required").cloned().unwrap_or(json!(2)),
        "usableCount": status.get("usableCount").cloned().unwrap_or(json!(0)),
        "recommendedMaxParallel": status.get("recommendedMaxParallel").cloned().unwrap_or(json!(1)),
        "effectiveMaxParallel": status.get("effectiveMaxParallel").cloned().unwrap_or(json!(1)),
        "independentProviderCount": status.get("independentProviderCount").cloned().unwrap_or(json!(0)),
        "drift": status.get("drift").cloned().unwrap_or(json!("none")),
        "revision": status.get("revision").cloned().unwrap_or(Value::Null),
        "policy": status.get("policy").cloned().unwrap_or(Value::Null),
        "stackConflict": status.get("stackConflict").cloned().unwrap_or(json!(false)),
        "declared": status.get("declared").cloned().unwrap_or_else(|| json!({ "slots": [], "maxParallel": 1 })),
        "units": status.get("units").cloned().unwrap_or_else(|| json!([])),
        "checkedAt": status.get("checkedAt").cloned().unwrap_or_else(|| json!(now_iso())),
    }))
}

async fn handle_status(ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let raw_project_id = q
        .get("projectId")
        .or_else(|| q.get("project"))
        .map(String::as_str)
        .unwrap_or("");
    let refresh = matches!(q.get("refresh").map(String::as_str), Some("1" | "true"));
    let b1 = ctx.as_batch1();
    let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
    if scope.is_restricted() {
        let aliases = match run_db(ctx.db, Registry::aliases).await {
            Ok(aliases) => aliases,
            Err(err) => return db_error_response(err, &b1),
        };
        if !scope.allows(Some(raw_project_id), &aliases) {
            return json_error_opts(
                StatusCode::NOT_FOUND,
                "project_not_found",
                &format!("No project {raw_project_id}"),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    }
    let (project_id, project_root) = match resolve_project_root(raw_project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let disk_kit = read_kit_from_disk(&project_root);
    let status = build_review_status(&project_id, &project_root, disk_kit, refresh, ctx).await;
    json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
}

async fn handle_update_config(ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let raw_project_id = body
        .get("projectId")
        .or_else(|| body.get("project"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let (project_id, project_root) = match resolve_project_root(raw_project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };

    let disk_kit = read_kit_from_disk(&project_root);
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    let has_afdesk6 = capabilities.iter().any(|c| c == AFDESK_REVIEW_CAPABILITY);
    let has_afdesk9 = capabilities
        .iter()
        .any(|c| c == AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY);
    let allow_agy_review = capabilities
        .iter()
        .any(|c| c == AFDESK_AGY_REVIEW_CAPABILITY);

    if is_extended_policy_request(&body) {
        if !has_afdesk9 {
            return review_error(
                StatusCode::CONFLICT,
                ReviewPolicyErrorCode::KitTooOld.as_str(),
                "Project kit lacks afdesk/9; upgrade kit before configuring review policy.",
                ctx,
            );
        }
        let publish_isolation = super::cli::ctx_publish_credential(ctx).is_some();
        let launch = match super::cli::resolve_af_launch_for_probe(
            ctx.data_dir,
            &project_root,
            None,
            publish_isolation,
        )
        .await
        {
            Ok(pair) => pair,
            Err(_) => {
                return crate::capability::unavailable_response(
                    crate::capability::Capability::AfParallelReview,
                    crate::capability::Reason::MissingDependency,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        };
        let parallel_support = match ctx.af_cli_probe.as_deref() {
            Some(probe) => {
                let caps = probe
                    .probe_or_cached_with_launch(
                        ctx.data_dir,
                        &project_root,
                        &launch.0,
                        launch.1.as_deref(),
                        publish_isolation,
                    )
                    .await;
                if caps.executable_path != launch.0 {
                    FeatureSupport::ProbeFailed
                } else {
                    caps.parallel_review
                }
            }
            None => FeatureSupport::Unsupported,
        };
        if parallel_support != FeatureSupport::Supported {
            let reason = match parallel_support {
                FeatureSupport::Unsupported => crate::capability::Reason::Disabled,
                _ => crate::capability::Reason::MissingDependency,
            };
            return crate::capability::unavailable_response(
                crate::capability::Capability::AfParallelReview,
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }

        let bundle =
            build_review_status_bundle(&project_id, &project_root, disk_kit.clone(), false, ctx)
                .await;
        if !bundle
            .status
            .get("supportsPolicyConfig")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return review_error(
                StatusCode::CONFLICT,
                ReviewPolicyErrorCode::KitTooOld.as_str(),
                "af review show is unavailable for this project kit; upgrade af and project kit.",
                ctx,
            );
        }

        let parsed = match parse_extended_policy_request(&body) {
            Ok(policy) => policy,
            Err(err) => return review_policy_error_response(&err, ctx),
        };
        let catalog = build_review_support_catalog(
            &bundle.status,
            bundle.show_json.as_ref(),
            &bundle.accounts,
            allow_agy_review,
            true,
        );
        let normalized = match validate_review_policy(&parsed, &catalog) {
            Ok(policy) => policy,
            Err(err) => return review_policy_error_response(&err, ctx),
        };
        let encoded = match serialize_review_policy_stdin(&normalized) {
            Ok(json_str) => json_str,
            Err(err) => {
                return review_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "policy_encode_failed",
                    &format!("Failed to serialize review policy: {err}"),
                    ctx,
                );
            }
        };

        let argv = vec![
            "review".to_string(),
            "set".to_string(),
            "--project".to_string(),
            project_id.clone(),
            "--policy-stdin".to_string(),
        ];
        let out =
            match invoke_af_write_with_stdin(&argv, Some(encoded.as_bytes()), &project_root, ctx)
                .await
            {
                Ok(out) => out,
                Err(resp) => return *resp,
            };
        if let Some(err_resp) = map_af_write_failure(&out, "invalid_review_config", ctx) {
            return err_resp;
        }

        let refreshed = build_review_status(&project_id, &project_root, disk_kit, false, ctx).await;
        if !refreshed
            .get("supportsPolicyConfig")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || !verify_refreshed_review_policy(&refreshed, &normalized)
        {
            return review_error(
                StatusCode::BAD_GATEWAY,
                "review_verify_failed",
                "Failed to verify applied review policy via af review show.",
                ctx,
            );
        }
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "status": refreshed,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    if !has_afdesk6 {
        if has_afdesk9 {
            return review_error(
                StatusCode::CONFLICT,
                ReviewPolicyErrorCode::ReviewPolicyRequired.as_str(),
                "Project kit supports afdesk/9 policy only; submit extended review policy instead of legacy slots.",
                ctx,
            );
        }
        return review_error(
            StatusCode::CONFLICT,
            ReviewPolicyErrorCode::KitTooOld.as_str(),
            "Project kit lacks afdesk/6; upgrade kit before configuring review slots.",
            ctx,
        );
    }

    let legacy_req = match parse_legacy_config_request(&body) {
        Ok(cfg) => cfg,
        Err(err) => return review_policy_error_response(&err, ctx),
    };

    let bundle =
        build_review_status_bundle(&project_id, &project_root, disk_kit.clone(), false, ctx).await;
    if !bundle
        .status
        .get("supportsReviewConfig")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return review_error(
            StatusCode::CONFLICT,
            ReviewPolicyErrorCode::KitTooOld.as_str(),
            "af review show is unavailable for this project kit; upgrade af and project kit.",
            ctx,
        );
    }

    if bundle
        .status
        .get("hasExtendedPolicy")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return review_error(
            StatusCode::CONFLICT,
            ReviewPolicyErrorCode::ReviewPolicyRequired.as_str(),
            "Project uses extended review policy (afdesk/9); update with policy payload instead of legacy slots.",
            ctx,
        );
    }

    let catalog = build_review_support_catalog(
        &bundle.status,
        bundle.show_json.as_ref(),
        &bundle.accounts,
        allow_agy_review,
        false,
    );
    let validated = match validate_legacy_review_config(&legacy_req, &catalog) {
        Ok(cfg) => cfg,
        Err(err) => return review_policy_error_response(&err, ctx),
    };

    let mut argv = vec![
        "review".to_string(),
        "set".to_string(),
        "--project".to_string(),
        project_id.clone(),
    ];
    for slot in &validated.slots {
        argv.push("--slot".to_string());
        argv.push(format_slot_arg(slot));
    }
    argv.push("--max-parallel".to_string());
    argv.push(validated.max_parallel.to_string());

    let out = match invoke_af_write(&argv, &project_root, ctx).await {
        Ok(out) => out,
        Err(resp) => return *resp,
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

async fn handle_set_floor(ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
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
    let floor_raw = body.get("floor").and_then(Value::as_str).unwrap_or("");
    let floor = match ReviewFloor::parse(floor_raw) {
        Ok(parsed) => parsed,
        Err(err) => return review_policy_error_response(&err, ctx),
    };

    let (project_id, project_root) = match resolve_project_root(raw_project_id, ctx).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let disk_kit = read_kit_from_disk(&project_root);
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    if !capabilities
        .iter()
        .any(|c| c == AFDESK_REVIEW_CAPABILITY || c == AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY)
    {
        return review_error(
            StatusCode::CONFLICT,
            ReviewPolicyErrorCode::KitTooOld.as_str(),
            "Project kit lacks afdesk/6; upgrade kit before changing review floor.",
            ctx,
        );
    }

    let argv = vec![
        "project".to_string(),
        "set".to_string(),
        project_id.clone(),
        "--review-floor".to_string(),
        floor.as_str().to_string(),
    ];
    let out = match invoke_af_write(&argv, &project_root, ctx).await {
        Ok(out) => out,
        Err(resp) => return *resp,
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
    ctx: &AfHttpContext<'_>,
) -> Result<AfInvokeResult, Box<Response<Full<Bytes>>>> {
    invoke_af_write_with_stdin(argv, None, project_root, ctx).await
}

async fn invoke_af_write_with_stdin(
    argv: &[String],
    stdin_bytes: Option<&[u8]>,
    project_root: &Path,
    ctx: &AfHttpContext<'_>,
) -> Result<AfInvokeResult, Box<Response<Full<Bytes>>>> {
    invoke_af_with_options_and_stdin(
        AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: project_root,
            argv,
            kind: AfCallKind::Write,
            human: true,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        stdin_bytes,
    )
    .await
    .map_err(|err| {
        Box::new(review_error(
            StatusCode::BAD_GATEWAY,
            err.code,
            &err.message,
            ctx,
        ))
    })
}

async fn build_review_status(
    project_id: &str,
    project_root: &Path,
    disk_kit: Option<Value>,
    refresh: bool,
    ctx: &AfHttpContext<'_>,
) -> Value {
    build_review_status_bundle(project_id, project_root, disk_kit, refresh, ctx)
        .await
        .status
}

async fn build_review_status_bundle(
    project_id: &str,
    project_root: &Path,
    disk_kit: Option<Value>,
    refresh: bool,
    ctx: &AfHttpContext<'_>,
) -> ReviewStatusBundle {
    let capabilities = extract_kit_capabilities(disk_kit.as_ref());
    let has_afdesk6 = capabilities.iter().any(|c| c == AFDESK_REVIEW_CAPABILITY);
    let has_afdesk9 = capabilities
        .iter()
        .any(|c| c == AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY);
    let allow_agy_review = capabilities
        .iter()
        .any(|c| c == AFDESK_AGY_REVIEW_CAPABILITY);
    let max_cap = legacy_max_slot_cap(allow_agy_review);

    let settings = read_settings_json(ctx.data_dir);
    let setup_completed = is_setup_completed(&settings);
    let disabled = read_disabled_providers(ctx.data_dir);
    let setup_status = ctx
        .setup_status_cache
        .get_status(ctx.data_dir, setup_completed, refresh)
        .await;
    let accounts = run_db(ctx.db, |db| db.list_provider_accounts())
        .await
        .unwrap_or_default();

    let (available_models, supports_effort) = build_provider_model_metadata(ctx, &accounts);
    let show_json = if has_afdesk6 || has_afdesk9 {
        invoke_review_show(project_id, project_root, ctx).await
    } else {
        None
    };

    let has_show_capability = has_afdesk6 || has_afdesk9;
    let (supports_review_config, degraded_reason) = match (&show_json, has_show_capability) {
        (Some(_), true) => (true, None),
        (None, false) => (false, Some("kit_too_old")),
        (None, true) => (false, Some("af_unavailable")),
        (Some(_), false) => (false, Some("kit_too_old")),
    };
    let supports_policy_config = has_afdesk9 && show_json.is_some();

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
        .and_then(|raw| ReviewFloor::parse(raw).ok())
        .unwrap_or(ReviewFloor::CrossProvider);
    let required = show_val
        .and_then(|v| v.get("required"))
        .and_then(Value::as_u64)
        .unwrap_or_else(|| u64::from(floor.required_approvals(2)));

    let parsed_policy = parse_review_show_policy(show_val);
    let runner_parallel_cap = show_val
        .and_then(|v| {
            v.get("runner_max_parallel")
                .or_else(|| v.get("max_parallel_cap"))
                .or_else(|| v.get("maxParallelCap"))
                .and_then(Value::as_u64)
        })
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n >= 1)
        .unwrap_or_else(|| {
            if has_afdesk9 {
                parsed_policy
                    .policy
                    .as_ref()
                    .map(|p| p.slots.len())
                    .unwrap_or(1)
                    .max(max_cap)
            } else {
                max_cap
            }
        });

    let declared =
        parse_declared_config(show_val, parsed_policy.policy.as_ref(), runner_parallel_cap);

    let mut raw_units_by_provider: BTreeMap<String, &Value> = BTreeMap::new();
    if let Some(arr) = show_val
        .and_then(|v| v.get("units"))
        .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(p) = item
                .get("provider")
                .and_then(Value::as_str)
                .map(normalize_provider_key)
                .filter(|s| !s.is_empty())
            {
                raw_units_by_provider.entry(p).or_insert(item);
            }
        }
    }

    let mut ordered_providers: Vec<String> = default_pool_providers()
        .into_iter()
        .map(|p| p.descriptor().id.to_string())
        .collect();
    for p in raw_units_by_provider.keys() {
        let is_blocked_agy = !allow_agy_review
            && SupportedProvider::from_id(p)
                .is_ok_and(|sp| sp.provider_id().registration().requires_review_opt_in);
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

        let resolved_accounts =
            resolve_authorized_provider_accounts(raw_unit, &accounts, &provider, usable);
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
            "accountCount": resolved_accounts.count,
            "accountLabels": resolved_accounts.labels,
            "accountIds": resolved_accounts.ids,
        }));
    }

    let capped_usable = usable_count.min(max_cap);
    let recommended_max_parallel = if capped_usable >= 2 { 2 } else { 1 };
    let effective_parallel = match parsed_policy.policy.as_ref() {
        Some(policy) => {
            effective_max_parallel(policy.parallel, policy.slots.len(), runner_parallel_cap)
        }
        None => (declared.max_parallel as usize).max(1),
    };
    let independent_provider_count = match parsed_policy.policy.as_ref() {
        Some(policy) => count_distinct_primary_providers(&policy.slots),
        None => {
            let distinct: BTreeSet<String> = declared
                .slots
                .iter()
                .map(|slot| normalize_provider_key(&slot.provider))
                .filter(|s| !s.is_empty())
                .collect();
            distinct.len()
        }
    };
    let drift = compute_drift(supports_review_config, declared.slots.len(), capped_usable);

    let status = json!({
        "projectId": project_id,
        "supportsReviewConfig": supports_review_config,
        "supportsPolicyConfig": supports_policy_config,
        "degradedReason": degraded_reason,
        "kitCapabilities": capabilities,
        "profile": profile,
        "backend": backend,
        "floor": floor.as_str(),
        "required": required,
        "usableCount": capped_usable,
        "legacyMaxSlotCap": max_cap,
        "runnerMaxParallelCap": runner_parallel_cap,
        "maxParallelCap": if has_afdesk9 { runner_parallel_cap } else { max_cap },
        "recommendedMaxParallel": recommended_max_parallel,
        "effectiveMaxParallel": effective_parallel,
        "independentProviderCount": independent_provider_count,
        "minRoundsCap": MIN_REVIEW_ROUNDS,
        "maxRoundsCap": MAX_REVIEW_ROUNDS,
        "drift": drift,
        "revision": parsed_policy.revision,
        "policy": parsed_policy.policy,
        "hasExtendedPolicy": parsed_policy.has_extended_policy,
        "policyParseError": parsed_policy.policy_parse_error,
        "stackPolicies": parsed_policy.stack_policies,
        "stackConflict": parsed_policy.stack_conflict,
        "declared": declared,
        "units": units_out,
        "availableModels": Value::Object(available_models),
        "supportsEffort": Value::Object(supports_effort),
        "checkedAt": now_iso(),
    });

    ReviewStatusBundle {
        status,
        show_json,
        accounts,
    }
}

async fn invoke_review_show(
    project_id: &str,
    project_root: &Path,
    ctx: &AfHttpContext<'_>,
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

fn parse_declared_config(
    show_val: Option<&Value>,
    policy: Option<&ReviewPolicy>,
    runner_parallel_cap: usize,
) -> DeclaredReviewConfig {
    if let Some(decl) = show_val.and_then(|v| v.get("declared")) {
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
                            .map(normalize_provider_key)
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
        return DeclaredReviewConfig {
            slots,
            max_parallel,
        };
    }

    if let Some(p) = policy {
        let slots = p
            .slots
            .iter()
            .map(|slot| DeclaredReviewSlot {
                provider: normalize_provider_key(&slot.primary.provider),
                model: slot.primary.model.clone(),
                effort: slot.primary.effort.clone(),
            })
            .collect();
        let max_parallel =
            effective_max_parallel(p.parallel, p.slots.len(), runner_parallel_cap) as u64;
        return DeclaredReviewConfig {
            slots,
            max_parallel,
        };
    }

    DeclaredReviewConfig {
        slots: Vec::new(),
        max_parallel: 1,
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
                if let Some(s) = v.as_str().map(normalize_provider_key)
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
                    pins.insert(normalize_provider_key(k));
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
    ctx: &AfHttpContext<'_>,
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

fn verify_refreshed_review_policy(refreshed: &Value, expected: &ReviewPolicy) -> bool {
    let Some(actual_val) = refreshed.get("policy") else {
        return false;
    };
    let Ok(actual) = serde_json::from_value::<ReviewPolicy>(actual_val.clone()) else {
        return false;
    };
    actual.parallel == expected.parallel
        && actual.max_rounds == expected.max_rounds
        && actual.slots == expected.slots
}

pub fn format_slot_arg(slot: &DeclaredReviewSlot) -> String {
    match (&slot.model, &slot.effort) {
        (Some(m), Some(e)) => format!("{}:{m}:{e}", slot.provider),
        (Some(m), None) => format!("{}:{m}", slot.provider),
        (None, Some(e)) => format!("{}::{e}", slot.provider),
        (None, None) => slot.provider.clone(),
    }
}

fn review_error(
    status: StatusCode,
    code: &str,
    message: &str,
    ctx: &AfHttpContext<'_>,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, ctx.csp_host, ctx.skip_csp)
}

pub fn merge_start_preflight_into_payload(payload: &mut Value, preflight: Option<Value>) {
    if let (Some(obj), Some(pf)) = (payload.as_object_mut(), preflight) {
        obj.insert("reviewPreflight".to_string(), pf);
    }
}

fn read_kit_from_disk(project_root: &Path) -> Option<Value> {
    read_kit_from_git_dir(&project_root.join(".git"))
}

fn read_kit_from_git_dir(git_dir: &Path) -> Option<Value> {
    let kit_path = git_dir.join("agent-flow").join("kit").join("kit.json");
    let raw = fs::read_to_string(kit_path).ok()?;
    let val = serde_json::from_str::<Value>(&raw).ok()?;
    val.is_object().then_some(val)
}

pub(super) fn kit_has_capability(git_dir: &Path, capability: &str) -> bool {
    extract_kit_capabilities(read_kit_from_git_dir(git_dir).as_ref())
        .iter()
        .any(|item| item == capability)
}
