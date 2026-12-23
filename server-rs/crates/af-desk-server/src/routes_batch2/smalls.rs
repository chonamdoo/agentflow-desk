use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_desk_db::write_sessions::RegisterArtifactParams;
use af_desk_db::{is_provider_disabled, read_disabled_providers, read_settings_json};
use bytes::Bytes;
use chrono::Local;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::chat_attachments::decode_base64_relaxed;
use crate::features::read_api::system_fs::{artifact_local_date, evaluate_codex_image_engine};
use crate::model_discovery::read_json_line_matching;
use crate::providers::SupportedProvider;
use crate::providers::codex::initialize_codex_metadata;
use crate::routes_batch1::run_db;
use crate::routes_batch2::providers_secrets::{has_configured_secret, read_secrets_map};
use crate::routes_batch2::{
    Batch2Context, Batch2State, parse_json_body, parse_json_body_or_empty_obj,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::setup_status::{SetupProbeEnv, find_executable};

const CLAUDE_SDK_PACKAGE: &str = "@anthropic-ai/claude-agent-sdk";
const CLAUDE_SDK_VERSION: &str = "0.3.330";
const DEFAULT_IMAGE_TEST_PROMPT: &str =
    "minimal geometric sunrise icon on a clean paper background";
const MAX_GENERATED_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub(crate) const CODEX_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const IMAGE_HTTP_TIMEOUT: Duration = Duration::from_secs(60);

/// Runtime state for on-demand Claude SDK installation under `<data_dir>/deps`.
#[derive(Default, Clone)]
pub struct ClaudeSdkRuntimeState {
    pub installing: bool,
    pub progress: Option<String>,
    pub error: Option<String>,
}

/// Optional test overrides for image connection testing endpoints and Codex binary/env.
#[cfg(any(test, feature = "test-support"))]
#[derive(Default, Clone)]
pub struct ImageTestOverrides {
    pub openai_base_url: Option<String>,
    pub gemini_base_url: Option<String>,
}

struct ImageTestParsedRequest {
    engine: Option<String>,
    project_id: Option<String>,
    generate: bool,
    prompt: String,
}

enum ImageEngineKind {
    Codex,
    Gemini,
    OpenAi,
}

impl ImageEngineKind {
    fn id(&self) -> &'static str {
        match self {
            Self::Codex => SupportedProvider::Codex.id(),
            Self::Gemini => "gemini",
            Self::OpenAi => "openai",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Gemini => "Gemini",
            Self::OpenAi => "OpenAI Images",
        }
    }

    fn default_model(&self) -> &'static str {
        match self {
            Self::Codex => "gpt-image-1",
            Self::Gemini => "gemini-2.5-flash-image",
            Self::OpenAi => "gpt-image-1",
        }
    }
}

/// Handles `/images/test` and `/setup/claude-sdk*` routes.
pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/images/test" && *method == Method::POST {
        return Some(handle_images_test(ctx).await);
    }
    if path == "/setup/claude-sdk" && *method == Method::GET {
        return Some(handle_claude_sdk_status(ctx));
    }
    if path == "/setup/claude-sdk/install" && *method == Method::POST {
        return Some(handle_claude_sdk_install(ctx));
    }
    None
}

pub(crate) fn b2_err(
    ctx: &Batch2Context<'_>,
    status: StatusCode,
    code: &str,
    message: &str,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, ctx.csp_host, ctx.skip_csp)
}

pub(crate) fn b2_ok(ctx: &Batch2Context<'_>, payload: &Value) -> Response<Full<Bytes>> {
    json_response_opts(StatusCode::OK, payload, ctx.csp_host, ctx.skip_csp)
}

pub(crate) fn b2_probe_env(ctx: &Batch2Context<'_>) -> SetupProbeEnv {
    ctx.model_discovery
        .and_then(|cache| cache.isolated_probe_env(ctx.data_dir))
        .unwrap_or_else(|| SetupProbeEnv::for_production(ctx.data_dir))
}

pub(crate) fn b2_db_err(
    err: af_desk_db::DbError,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        af_desk_db::DbError::NotFound { code, message } => {
            b2_err(ctx, StatusCode::NOT_FOUND, code, &message)
        }
        af_desk_db::DbError::InvalidInput { code, message } => {
            b2_err(ctx, StatusCode::BAD_REQUEST, code, &message)
        }
        af_desk_db::DbError::Conflict { code, message } => {
            b2_err(ctx, StatusCode::CONFLICT, code, &message)
        }
        other => b2_err(
            ctx,
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            &other.to_string(),
        ),
    }
}

fn is_safe_project_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && id.chars().all(|c| !c.is_control())
}

fn parse_image_test_request(
    ctx: &Batch2Context<'_>,
) -> Result<ImageTestParsedRequest, Box<Response<Full<Bytes>>>> {
    let body = parse_json_body_or_empty_obj(ctx.body, ctx)?;
    let Some(obj) = body.as_object() else {
        return Err(Box::new(b2_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_image_test_request",
            "Request body must be a JSON object",
        )));
    };
    for key in obj.keys() {
        if !matches!(key.as_str(), "engine" | "projectId" | "generate" | "prompt") {
            return Err(Box::new(b2_err(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_image_test_request",
                &format!("Unknown field: {key}"),
            )));
        }
    }
    let engine = match obj.get("engine") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed != "auto"
                && trimmed != SupportedProvider::Codex.id()
                && !matches!(trimmed, "gemini" | "openai")
            {
                return Err(Box::new(b2_err(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_image_engine",
                    "engine must be one of: auto, codex, gemini, openai",
                )));
            }
            Some(trimmed.to_string())
        }
        _ => {
            return Err(Box::new(b2_err(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_image_engine",
                "engine must be a string",
            )));
        }
    };
    let project_id = match obj.get("projectId") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if !is_safe_project_id(trimmed) {
                return Err(Box::new(b2_err(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_image_test_request",
                    "Invalid projectId",
                )));
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => {
            return Err(Box::new(b2_err(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_image_test_request",
                "projectId must be a string",
            )));
        }
    };
    let generate = match obj.get("generate") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(val)) => *val,
        _ => {
            return Err(Box::new(b2_err(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_image_test_request",
                "generate must be a boolean",
            )));
        }
    };
    let prompt = match obj.get("prompt") {
        None | Some(Value::Null) => DEFAULT_IMAGE_TEST_PROMPT.to_string(),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.len() > 2000
                || trimmed
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
            {
                return Err(Box::new(b2_err(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_image_test_request",
                    "prompt must be 1..2000 printable characters",
                )));
            }
            trimmed.to_string()
        }
        _ => {
            return Err(Box::new(b2_err(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_image_test_request",
                "prompt must be a string",
            )));
        }
    };
    Ok(ImageTestParsedRequest {
        engine,
        project_id,
        generate,
        prompt,
    })
}

fn read_secret_first(data_dir: &Path, keys: &[&str]) -> Option<String> {
    let map = read_secrets_map(data_dir);
    for key in keys {
        if let Some(val) = map.get(*key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn evaluate_all_image_engines(
    data_dir: &Path,
    probe_env: &SetupProbeEnv,
    accounts: &[Value],
) -> [(ImageEngineKind, bool, Option<String>); 3] {
    let disabled = read_disabled_providers(data_dir);
    let (codex_avail, codex_reason) =
        evaluate_codex_image_engine(data_dir, probe_env, &disabled, accounts);
    let (gemini_avail, gemini_reason) = if is_provider_disabled("gemini", &disabled) {
        (
            false,
            Some("Settings -> Providers에서 Gemini가 비활성화됨".to_string()),
        )
    } else if has_configured_secret(
        data_dir,
        &["gemini.apiKey", "GEMINI_API_KEY", "GOOGLE_API_KEY"],
    ) {
        (true, Some("Google AI API 키 설정됨".to_string()))
    } else {
        (
            false,
            Some("Google AI API 키를 추가하세요 (gemini.apiKey)".to_string()),
        )
    };
    let (openai_avail, openai_reason) =
        if has_configured_secret(data_dir, &["openai.apiKey", "OPENAI_API_KEY"]) {
            (true, Some("OpenAI API 키 설정됨".to_string()))
        } else {
            (
                false,
                Some("OpenAI API 키를 추가하세요 (openai.apiKey)".to_string()),
            )
        };
    [
        (ImageEngineKind::Codex, codex_avail, codex_reason),
        (ImageEngineKind::Gemini, gemini_avail, gemini_reason),
        (ImageEngineKind::OpenAi, openai_avail, openai_reason),
    ]
}

fn pick_image_engine(
    choice: &str,
    statuses: [(ImageEngineKind, bool, Option<String>); 3],
) -> Result<ImageEngineKind, String> {
    let normalized = choice.trim().to_ascii_lowercase();
    if normalized == "none" {
        return Err("Image generation is turned off in Settings.".to_string());
    }
    if normalized != "auto" {
        for (kind, avail, reason) in statuses {
            if kind.id() == normalized {
                if avail {
                    return Ok(kind);
                }
                return Err(reason.unwrap_or_else(|| {
                    format!("The {} image engine is unavailable.", kind.label())
                }));
            }
        }
        return Err(format!("The {choice} image engine is not registered."));
    }
    let mut reasons = Vec::new();
    for (kind, avail, reason) in statuses {
        if avail {
            return Ok(kind);
        }
        reasons.push(format!(
            "{}: {}",
            kind.label(),
            reason.unwrap_or_else(|| "unavailable".to_string())
        ));
    }
    Err(reasons.join(" "))
}

#[derive(Clone, Copy)]
struct ImageOutput {
    size: &'static str,
    aspect_ratio: &'static str,
    quality: &'static str,
}

impl ImageOutput {
    fn from_settings(
        global: Option<&serde_json::Map<String, Value>>,
        project: Option<&serde_json::Map<String, Value>>,
    ) -> Self {
        let stored = |key: &str| {
            [project, global]
                .into_iter()
                .flatten()
                .find_map(|settings| settings.get(key).and_then(Value::as_str))
        };
        let (size, aspect_ratio) = match stored("defaultSize") {
            Some("1536x1024") => ("1536x1024", "3:2"),
            Some("1024x1536") => ("1024x1536", "2:3"),
            _ => ("1024x1024", "1:1"),
        };
        let quality = match stored("quality") {
            Some("auto") => "auto",
            Some("medium") => "medium",
            Some("high") => "high",
            _ => "low",
        };
        Self {
            size,
            aspect_ratio,
            quality,
        }
    }
}

async fn handle_images_test(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let started = Instant::now();
    let req = match parse_image_test_request(ctx) {
        Ok(parsed) => parsed,
        Err(resp) => return *resp,
    };

    let (accounts, artifacts) = match run_db(ctx.db, |db| {
        let accounts = db.list_provider_accounts()?;
        let artifacts = db.list_artifacts(None, None)?;
        Ok((accounts, artifacts))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => return b2_db_err(err, ctx),
    };

    let settings = read_settings_json(ctx.data_dir);
    let ig = settings.get("imageGeneration").and_then(Value::as_object);
    let proj_ig = req.project_id.as_deref().and_then(|pid| {
        ig.and_then(|m| m.get("projects"))
            .and_then(Value::as_object)
            .and_then(|projects| projects.get(pid))
            .and_then(Value::as_object)
    });
    let choice = req.engine.clone().unwrap_or_else(|| {
        proj_ig
            .and_then(|o| o.get("engine"))
            .and_then(Value::as_str)
            .or_else(|| ig.and_then(|m| m.get("engine")).and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .to_string()
    });
    let global_cap = ig
        .and_then(|m| m.get("dailyCap"))
        .and_then(Value::as_u64)
        .unwrap_or(50);
    let project_cap = proj_ig
        .and_then(|o| o.get("dailyCap"))
        .and_then(Value::as_u64);

    let probe_env = b2_probe_env(ctx);
    let statuses = evaluate_all_image_engines(ctx.data_dir, &probe_env, &accounts);
    let engine = match pick_image_engine(&choice, statuses) {
        Ok(eng) => eng,
        Err(reason) => {
            return b2_ok(
                ctx,
                &json!({
                    "ok": false,
                    "engine": Value::Null,
                    "durationMs": started.elapsed().as_millis() as u64,
                    "error": {
                        "code": "no_image_engine",
                        "message": reason,
                    }
                }),
            );
        }
    };

    if !req.generate {
        return b2_ok(
            ctx,
            &json!({
                "ok": true,
                "engine": engine.id(),
                "durationMs": started.elapsed().as_millis() as u64,
            }),
        );
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let global_used_today = artifacts
        .iter()
        .filter(|art| {
            art.kind.eq_ignore_ascii_case("image")
                && artifact_local_date(&art.created_at).as_deref() == Some(today.as_str())
        })
        .count() as u64;
    if let (Some(pid), Some(pcap)) = (req.project_id.as_deref(), project_cap) {
        let project_used_today = artifacts
            .iter()
            .filter(|art| {
                art.kind.eq_ignore_ascii_case("image")
                    && artifact_local_date(&art.created_at).as_deref() == Some(today.as_str())
                    && art.project_id.as_deref().map(str::trim) == Some(pid)
            })
            .count() as u64;
        if project_used_today >= pcap {
            return b2_ok(
                ctx,
                &json!({
                    "ok": false,
                    "engine": engine.id(),
                    "durationMs": started.elapsed().as_millis() as u64,
                    "error": {
                        "code": "daily_cap_exceeded",
                        "message": format!(
                            "Daily project image cap reached ({project_used_today}/{pcap})"
                        ),
                    }
                }),
            );
        }
    }
    if global_used_today >= global_cap {
        return b2_ok(
            ctx,
            &json!({
                "ok": false,
                "engine": engine.id(),
                "durationMs": started.elapsed().as_millis() as u64,
                "error": {
                    "code": "daily_cap_exceeded",
                    "message": format!("Daily image cap reached ({global_used_today}/{global_cap})"),
                }
            }),
        );
    }

    let estop_rx = ctx
        .server_state
        .as_ref()
        .map(|s| s.batch3_state.subscribe_estop_sweep());
    let img_host_mode = ctx.host_state.current_mode();
    let img_data_dir = ctx.data_dir.to_path_buf();
    let img_is_codex = matches!(engine, ImageEngineKind::Codex);
    let img_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let img_policy_check = run_db(ctx.db, move |db| {
        if img_is_codex {
            let img_settings = af_desk_db::read_settings_json(&img_data_dir);
            let img_autonomy = crate::policy_shadow::autonomy_input_for_kind(
                crate::policy_shadow::ExecutionAutonomyKind::CodexTestImage,
                &img_settings,
                img_actor_grant,
                false,
            );
            Ok(crate::policy_shadow::enforce_provider_policy(
                crate::policy_shadow::ProviderPolicyParams {
                    db,
                    data_dir: &img_data_dir,
                    host_mode: img_host_mode,
                    scope_paused: false,
                    project_paused: false,
                    requested_provider: "codex",
                    requested_model: None,
                    requested_account: None,
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                    autonomy: img_autonomy,
                },
            )
            .map(|enforced| crate::policy_shadow::resolved_model_for_cli(&enforced.resolved_model)))
        } else {
            Ok(
                crate::policy_shadow::enforce_stop_policy(db, img_host_mode, false, false)
                    .map(|()| None),
            )
        }
    })
    .await;
    let codex_resolved_model = match img_policy_check {
        Ok(Ok(model)) => model,
        Ok(Err(reason)) => {
            return crate::policy_shadow::stop_deny_http_response(
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => {
            return crate::policy_shadow::StopEnforceError::StateUnavailable(err)
                .http_response(ctx.csp_host, ctx.skip_csp);
        }
    };

    let output = ImageOutput::from_settings(ig, proj_ig);
    let generated = match engine {
        ImageEngineKind::OpenAi => generate_openai_test_image(ctx, &req.prompt, output).await,
        ImageEngineKind::Gemini => generate_gemini_test_image(ctx, &req.prompt, output).await,
        ImageEngineKind::Codex => {
            let _update_turn_guard = match ctx
                .state
                .provider_update
                .try_acquire_turn_guard(crate::providers::SupportedProvider::Codex)
            {
                Ok(guard) => guard,
                Err(_) => {
                    return crate::provider_update::provider_update_in_progress_response(
                        ctx.csp_host,
                        ctx.skip_csp,
                    );
                }
            };
            let shadow_db = std::sync::Arc::clone(ctx.db);
            let shadow_data_dir = ctx.data_dir.to_path_buf();
            let shadow_host_mode = ctx.host_state.current_mode();
            let shadow_project_id = req.project_id.clone();
            let shadow_codex_model = codex_resolved_model.clone();
            crate::policy_shadow::spawn_shadow_task("codex_test_image", move || {
                let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                    crate::policy_shadow::ProviderShadowParams {
                        db: &shadow_db,
                        data_dir: &shadow_data_dir,
                        host_mode: shadow_host_mode,
                        site: "codex_test_image",
                        session_id: None,
                        ctx: crate::policy_shadow::ShadowContext {
                            bot_id: None,
                            project_id: shadow_project_id,
                            reference_id: Some("POST /api/images/test".to_string()),
                        },
                        scope_paused: false,
                        project_paused: false,
                        requested_provider: "codex",
                        requested_model: None,
                        requested_account: None,
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_target: None,
                        requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                        shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                        parent_cap: af_protocol::policy::AutonomyLevel::Full,
                        grant: af_protocol::policy::ElevationGrant::Owner,
                        attended: true,
                        is_blackbox: false,
                        actual: crate::policy_shadow::ActualExecution {
                            will_start: true,
                            deny_reason: None,
                            provider: Some("codex".to_string()),
                            model: shadow_codex_model.clone(),
                            account: None,
                            autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                            ask: Some(af_protocol::policy::ApprovalAskPolicy::Owner),
                        },
                    },
                );
            });
            generate_codex_test_image(
                &probe_env,
                &req.prompt,
                output,
                codex_resolved_model.as_deref(),
                estop_rx,
            )
            .await
        }
    };

    match generated {
        Ok((bytes, mime, model)) => {
            match persist_generated_test_artifact(ctx, &bytes, &mime, req.project_id.as_deref())
                .await
            {
                Ok(artifact_val) => b2_ok(
                    ctx,
                    &json!({
                        "ok": true,
                        "engine": engine.id(),
                        "model": model,
                        "durationMs": started.elapsed().as_millis() as u64,
                        "artifact": artifact_val,
                    }),
                ),
                Err((code, msg)) => b2_ok(
                    ctx,
                    &json!({
                        "ok": false,
                        "engine": engine.id(),
                        "durationMs": started.elapsed().as_millis() as u64,
                        "error": {
                            "code": code,
                            "message": msg,
                        }
                    }),
                ),
            }
        }
        Err((code, _)) if code == "estop_active" => crate::policy_shadow::stop_deny_http_response(
            af_protocol::policy::PolicyDenyReason::EstopActive,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err((code, msg)) => b2_ok(
            ctx,
            &json!({
                "ok": false,
                "engine": engine.id(),
                "durationMs": started.elapsed().as_millis() as u64,
                "error": {
                    "code": code,
                    "message": msg,
                }
            }),
        ),
    }
}

fn escape_curl_cfg_str(raw: &str) -> Result<String, (String, String)> {
    if raw.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
        return Err((
            "invalid_header".to_string(),
            "Credential or URL contains forbidden control characters".to_string(),
        ));
    }
    let escaped = raw.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("\"{escaped}\""))
}

fn is_test_loopback_http(url: &str) -> bool {
    url.starts_with("http://127.0.0.1:") || url.starts_with("http://[::1]:")
}

async fn post_json_via_curl_with_secret(
    url: &str,
    header_line: &str,
    payload: &Value,
) -> Result<Value, (String, String)> {
    let allow_plain_loopback = is_test_loopback_http(url);
    if !allow_plain_loopback && !url.starts_with("https://") {
        return Err((
            "unsafe_endpoint".to_string(),
            "Image generation endpoint must use HTTPS".to_string(),
        ));
    }
    let body_text = serde_json::to_string(payload)
        .map_err(|e| ("serialization_failed".to_string(), e.to_string()))?;
    let proto_arg = if allow_plain_loopback {
        "=http,https"
    } else {
        "=https"
    };
    let cfg = format!(
        "url = {}\nheader = \"Content-Type: application/json\"\nheader = {}\ndata = {}\n",
        escape_curl_cfg_str(url)?,
        escape_curl_cfg_str(header_line)?,
        escape_curl_cfg_str(&body_text)?,
    );

    let mut cmd = Command::new("curl");
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.args([
        "-sS",
        "--fail-with-body",
        "--proto",
        proto_arg,
        "--max-redirs",
        "0",
        "--max-time",
        "60",
        "--config",
        "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        (
            "http_client_unavailable".to_string(),
            format!("Failed to start HTTPS client (curl): {e}"),
        )
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cfg.as_bytes())
            .await
            .map_err(|e| ("http_write_failed".to_string(), e.to_string()))?;
    }
    let out = tokio::time::timeout(IMAGE_HTTP_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| {
            (
                "timeout".to_string(),
                "Image test request timed out".to_string(),
            )
        })?
        .map_err(|e| ("http_exec_failed".to_string(), e.to_string()))?;

    if !out.status.success() {
        let stderr_msg = String::from_utf8_lossy(&out.stderr);
        let stdout_msg = String::from_utf8_lossy(&out.stdout);
        let snippet = if !stdout_msg.trim().is_empty() {
            stdout_msg.trim()
        } else {
            stderr_msg.trim()
        };
        let bounded: String = snippet.chars().take(240).collect();
        return Err((
            "upstream_error".to_string(),
            if bounded.is_empty() {
                format!("Image provider returned exit {}", out.status)
            } else {
                bounded
            },
        ));
    }

    serde_json::from_slice(&out.stdout).map_err(|e| {
        (
            "invalid_provider_response".to_string(),
            format!("Invalid JSON response from image provider: {e}"),
        )
    })
}

async fn generate_openai_test_image(
    ctx: &Batch2Context<'_>,
    prompt: &str,
    output: ImageOutput,
) -> Result<(Vec<u8>, String, String), (String, String)> {
    let api_key = read_secret_first(ctx.data_dir, &["openai.apiKey", "OPENAI_API_KEY"])
        .ok_or_else(|| {
            (
                "missing_api_key".to_string(),
                "OpenAI API key is not configured".to_string(),
            )
        })?;
    let base_url = openai_base_url(ctx.state);
    let url = format!("{}/images/generations", base_url.trim_end_matches('/'));
    let model = ImageEngineKind::OpenAi.default_model().to_string();
    let payload = json!({
        "model": model,
        "prompt": prompt,
        "n": 1,
        "size": output.size,
        "quality": output.quality,
        "output_format": "png",
    });
    let auth_header = format!("Authorization: Bearer {api_key}");
    let resp = post_json_via_curl_with_secret(&url, &auth_header, &payload).await?;
    let b64 = resp
        .get("data")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("b64_json"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            (
                "no_image".to_string(),
                "OpenAI did not return base64 image data".to_string(),
            )
        })?;
    let bytes = decode_base64_relaxed(b64).ok_or_else(|| {
        (
            "invalid_image_data".to_string(),
            "Failed to decode base64 image payload".to_string(),
        )
    })?;
    if bytes.is_empty() || bytes.len() > MAX_GENERATED_IMAGE_BYTES {
        return Err((
            "invalid_image_data".to_string(),
            "Generated image payload exceeded bounds".to_string(),
        ));
    }
    Ok((bytes, "image/png".to_string(), model))
}

async fn generate_gemini_test_image(
    ctx: &Batch2Context<'_>,
    prompt: &str,
    output: ImageOutput,
) -> Result<(Vec<u8>, String, String), (String, String)> {
    let api_key = read_secret_first(
        ctx.data_dir,
        &["gemini.apiKey", "GEMINI_API_KEY", "GOOGLE_API_KEY"],
    )
    .ok_or_else(|| {
        (
            "missing_api_key".to_string(),
            "Google AI API key is not configured".to_string(),
        )
    })?;
    let base_url = gemini_base_url(ctx.state);
    let model = ImageEngineKind::Gemini.default_model().to_string();
    let url = format!(
        "{}/models/{model}:generateContent",
        base_url.trim_end_matches('/')
    );
    let payload = json!({
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "responseModalities": ["IMAGE"],
            "imageConfig": { "aspectRatio": output.aspect_ratio }
        }
    });
    let key_header = format!("x-goog-api-key: {api_key}");
    let resp = post_json_via_curl_with_secret(&url, &key_header, &payload).await?;
    let parts = resp
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            (
                "no_image".to_string(),
                "Gemini did not return image candidates".to_string(),
            )
        })?;
    let inline = parts
        .iter()
        .find_map(|p| p.get("inlineData").or_else(|| p.get("inline_data")))
        .ok_or_else(|| {
            (
                "no_image".to_string(),
                "Gemini response contained no inline image part".to_string(),
            )
        })?;
    let b64 = inline.get("data").and_then(Value::as_str).ok_or_else(|| {
        (
            "no_image".to_string(),
            "Gemini inlineData missing data".to_string(),
        )
    })?;
    let mime = inline
        .get("mimeType")
        .or_else(|| inline.get("mime_type"))
        .and_then(Value::as_str)
        .unwrap_or("image/png")
        .to_string();
    let bytes = decode_base64_relaxed(b64).ok_or_else(|| {
        (
            "invalid_image_data".to_string(),
            "Failed to decode Gemini image payload".to_string(),
        )
    })?;
    if bytes.is_empty() || bytes.len() > MAX_GENERATED_IMAGE_BYTES {
        return Err((
            "invalid_image_data".to_string(),
            "Generated image payload exceeded bounds".to_string(),
        ));
    }
    Ok((bytes, mime, model))
}

async fn generate_codex_test_image(
    probe_env: &SetupProbeEnv,
    prompt: &str,
    output: ImageOutput,
    resolved_model: Option<&str>,
    mut estop_rx: Option<tokio::sync::watch::Receiver<u64>>,
) -> Result<(Vec<u8>, String, String), (String, String)> {
    let bin = find_executable(SupportedProvider::Codex.id(), probe_env).ok_or_else(|| {
        (
            "codex_unavailable".to_string(),
            "Codex CLI is not installed".to_string(),
        )
    })?;
    let mut cmd = Command::new(&bin);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    apply_probe_command_env(&mut cmd, probe_env);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| {
        (
            "codex_spawn_failed".to_string(),
            format!("Failed to spawn codex: {e}"),
        )
    })?;
    let child_pgid = child.id();
    let mut pg_guard =
        crate::providers::drivers::ProcessGroupGuard::new(child_pgid, Duration::from_millis(600));
    let mut stdin = child.stdin.take().ok_or_else(|| {
        (
            "codex_io_failed".to_string(),
            "Failed to open codex stdin".to_string(),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        (
            "codex_io_failed".to_string(),
            "Failed to open codex stdout".to_string(),
        )
    })?;
    let mut lines = BufReader::new(stdout).lines();

    let estop_wait = async {
        match estop_rx.as_mut() {
            Some(rx) => {
                let _ = rx.changed().await;
            }
            None => std::future::pending::<()>().await,
        }
    };
    let rpc_fut = tokio::time::timeout(CODEX_RPC_TIMEOUT, async {
        initialize_codex_metadata(&mut stdin, &mut lines, false)
            .await
            .map_err(|e| ("codex_init_failed".to_string(), e))?;
        let mut thread_params = json!({
            "ephemeral": true,
            "approvalPolicy": "never",
            "sandbox": "read-only"
        });
        if let Some(model_id) = resolved_model.map(str::trim).filter(|m| !m.is_empty())
            && let Some(obj) = thread_params.as_object_mut()
        {
            obj.insert("model".to_string(), json!(model_id));
        }
        let thread_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "thread/start",
            "params": thread_params
        });
        write_jsonrpc_line(&mut stdin, &thread_req).await?;
        let thread_resp = read_json_line_matching(&mut lines, |v| v["id"] == 2)
            .await
            .map_err(|e| ("codex_rpc_failed".to_string(), e))?;
        if let Some(err_obj) = thread_resp.get("error") {
            let msg = err_obj
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Codex thread/start failed");
            return Err(("codex_rpc_failed".to_string(), msg.to_string()));
        }
        let thread_id = thread_resp
            .get("result")
            .and_then(|r| r.get("thread"))
            .and_then(|t| t.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                (
                    "codex_rpc_failed".to_string(),
                    "Codex thread/start returned no thread id".to_string(),
                )
            })?
            .to_string();

        let prompt_body = format!(
            "Generate one image with your built-in image generation tool.\nDo not run commands or use any other tool.\nImage size: {}. Image quality: {}.\n\nImage description:\n{prompt}",
            output.size, output.quality
        );
        let turn_req = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "turn/start",
            "params": {
                "threadId": thread_id,
                "input": [{ "type": "text", "text": prompt_body }]
            }
        });
        write_jsonrpc_line(&mut stdin, &turn_req).await?;

        let mut image_path: Option<PathBuf> = None;
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if msg.get("id") == Some(&json!(3))
                && let Some(err_obj) = msg.get("error")
            {
                let err_msg = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex turn/start failed");
                return Err(("codex_turn_failed".to_string(), err_msg.to_string()));
            }
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            if method == "item/completed" {
                let item = &msg["params"]["item"];
                if let Some(arr) = item.get("generatedImages").and_then(Value::as_array)
                    && let Some(first_path) = arr
                        .first()
                        .and_then(|g| g.get("path"))
                        .and_then(Value::as_str)
                {
                    image_path = Some(PathBuf::from(first_path));
                }
            } else if method == "turn/completed" {
                break;
            } else if method == "turn/failed" {
                let err_msg = msg["params"]["error"]["message"]
                    .as_str()
                    .unwrap_or("Codex image test turn failed");
                return Err(("codex_turn_failed".to_string(), err_msg.to_string()));
            }
        }
        let Some(img_path) = image_path else {
            return Err((
                "no_image".to_string(),
                "Codex finished without generating an image".to_string(),
            ));
        };
        let meta = fs::symlink_metadata(&img_path).map_err(|e| {
            (
                "no_image".to_string(),
                format!("Generated image unreadable: {e}"),
            )
        })?;
        if meta.file_type().is_symlink()
            || !meta.is_file()
            || meta.len() as usize > MAX_GENERATED_IMAGE_BYTES
        {
            return Err((
                "invalid_image_data".to_string(),
                "Generated Codex image file is invalid or too large".to_string(),
            ));
        }
        let bytes = fs::read(&img_path).map_err(|e| ("no_image".to_string(), e.to_string()))?;
        let mime = if img_path.extension().and_then(|s| s.to_str()) == Some("jpg") {
            "image/jpeg"
        } else {
            "image/png"
        };
        Ok((
            bytes,
            mime.to_string(),
            resolved_model
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| ImageEngineKind::Codex.default_model().to_string()),
        ))
    });

    let outcome = tokio::select! {
        biased;
        _ = estop_wait => {
            let _ = child.kill().await;
            crate::providers::drivers::reap_child_process_group(
                child_pgid,
                Duration::from_millis(600),
            )
            .await;
            pg_guard.disarm();
            return Err((
                "estop_active".to_string(),
                crate::policy_shadow::stop_deny_message(
                    af_protocol::policy::PolicyDenyReason::EstopActive,
                )
                .to_string(),
            ));
        }
        res = rpc_fut => res,
    };

    let _ = child.kill().await;
    crate::providers::drivers::reap_child_process_group(child_pgid, Duration::from_millis(600))
        .await;
    pg_guard.disarm();
    match outcome {
        Ok(res) => res,
        Err(_) => Err((
            "timeout".to_string(),
            "Codex image test timed out".to_string(),
        )),
    }
}

async fn persist_generated_test_artifact(
    ctx: &Batch2Context<'_>,
    bytes: &[u8],
    mime: &str,
    project_id: Option<&str>,
) -> Result<Value, (String, String)> {
    let dir = ctx.data_dir.join("artifacts").join("images");
    fs::create_dir_all(&dir).map_err(|e| ("artifact_write_failed".to_string(), e.to_string()))?;
    let ext = match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    let artifact_id = new_uuid();
    let filename = format!("test-{artifact_id}.{ext}");
    let full_path = dir.join(&filename);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    {
        use std::io::Write;
        let mut f = opts
            .open(&full_path)
            .map_err(|e| ("artifact_write_failed".to_string(), e.to_string()))?;
        f.write_all(bytes)
            .map_err(|e| ("artifact_write_failed".to_string(), e.to_string()))?;
        f.flush()
            .map_err(|e| ("artifact_write_failed".to_string(), e.to_string()))?;
    }
    let rel_path = format!("artifacts/images/{filename}");
    let sha = sha256_lower_hex(bytes);
    let size_bytes = i64::try_from(bytes.len()).unwrap_or(0);
    let aid_clone = artifact_id.clone();
    let fname_clone = filename.clone();
    let mime_clone = mime.to_string();
    let rel_clone = rel_path.clone();
    let sha_clone = sha.clone();
    let pid_clone = project_id.map(ToString::to_string);
    let record = run_db(ctx.db, move |db| {
        db.register_artifact(&RegisterArtifactParams {
            id: &aid_clone,
            kind: "image",
            name: &fname_clone,
            media_type: &mime_clone,
            rel_path: &rel_clone,
            size_bytes,
            sha256: Some(&sha_clone),
            project_id: pid_clone.as_deref(),
            session_id: None,
        })?;
        db.get_artifact(&aid_clone)
    })
    .await
    .map_err(|e| ("artifact_db_failed".to_string(), e.to_string()))?;

    serde_json::to_value(record).map_err(|e| ("serialization_failed".to_string(), e.to_string()))
}

#[cfg(any(test, feature = "test-support"))]
fn openai_base_url(state: &Batch2State) -> String {
    state
        .image_test_overrides
        .lock()
        .ok()
        .and_then(|g| g.openai_base_url.clone())
        .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
}

#[cfg(not(any(test, feature = "test-support")))]
fn openai_base_url(_state: &Batch2State) -> String {
    "https://api.openai.com/v1".to_string()
}

#[cfg(any(test, feature = "test-support"))]
fn gemini_base_url(state: &Batch2State) -> String {
    state
        .image_test_overrides
        .lock()
        .ok()
        .and_then(|g| g.gemini_base_url.clone())
        .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".to_string())
}

#[cfg(not(any(test, feature = "test-support")))]
fn gemini_base_url(_state: &Batch2State) -> String {
    "https://generativelanguage.googleapis.com/v1beta".to_string()
}

fn claude_sdk_source() -> &'static str {
    match std::env::var("CODEDEN_CLAUDE_SDK").as_deref() {
        Ok("workspace") => "workspace",
        _ => "deps",
    }
}

fn installed_claude_sdk_version(deps_dir: &Path) -> Option<String> {
    let pkg_path = deps_dir
        .join("node_modules")
        .join("@anthropic-ai")
        .join("claude-agent-sdk")
        .join("package.json");
    let raw = fs::read_to_string(pkg_path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    val.get("version")
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn build_claude_sdk_status_json(ctx: &Batch2Context<'_>) -> Value {
    let source = claude_sdk_source();
    if source == "workspace" {
        return json!({
            "state": "ready",
            "version": CLAUDE_SDK_VERSION,
            "source": "workspace",
            "location": Value::Null,
            "progress": Value::Null,
            "error": Value::Null,
        });
    }
    let deps_dir = ctx.data_dir.join("deps");
    let installed = installed_claude_sdk_version(&deps_dir).as_deref() == Some(CLAUDE_SDK_VERSION);
    let runtime = ctx
        .state
        .claude_sdk
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let (state, progress, error) = if runtime.installing {
        ("installing", runtime.progress, None)
    } else if installed {
        ("ready", None, None)
    } else if let Some(err) = runtime.error {
        ("failed", None, Some(err))
    } else {
        ("missing", None, None)
    };
    json!({
        "state": state,
        "version": CLAUDE_SDK_VERSION,
        "source": "deps",
        "location": deps_dir.to_string_lossy(),
        "progress": progress,
        "error": error,
    })
}

fn handle_claude_sdk_status(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    b2_ok(ctx, &build_claude_sdk_status_json(ctx))
}

fn handle_claude_sdk_install(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return *r,
        };
        if !body.is_object() {
            return b2_err(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Request body must be a JSON object",
            );
        }
    }
    let current = build_claude_sdk_status_json(ctx);
    let current_state = current.get("state").and_then(Value::as_str).unwrap_or("");
    if matches!(current_state, "ready" | "installing") {
        return b2_ok(ctx, &current);
    }

    if let Ok(mut rt) = ctx.state.claude_sdk.lock() {
        if rt.installing {
            drop(rt);
            return b2_ok(ctx, &build_claude_sdk_status_json(ctx));
        }
        rt.installing = true;
        rt.error = None;
        rt.progress = Some("Starting".to_string());
    }

    let state = Arc::clone(ctx.state);
    let deps_dir = ctx.data_dir.join("deps");
    let probe_env = b2_probe_env(ctx);
    tokio::spawn(async move {
        let result = run_claude_sdk_install(&state, &deps_dir, &probe_env).await;
        if let Ok(mut rt) = state.claude_sdk.lock() {
            rt.installing = false;
            rt.progress = None;
            rt.error = result.err();
        }
    });

    b2_ok(ctx, &build_claude_sdk_status_json(ctx))
}

async fn run_claude_sdk_install(
    state: &Arc<Batch2State>,
    deps_dir: &Path,
    probe_env: &SetupProbeEnv,
) -> Result<(), String> {
    fs::create_dir_all(deps_dir).map_err(|e| format!("Failed to create deps directory: {e}"))?;
    let manifest_path = deps_dir.join("package.json");
    if !manifest_path.exists() {
        let manifest = json!({ "name": "agentflow-deps", "private": true });
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        fs::write(&manifest_path, bytes).map_err(|e| e.to_string())?;
    }
    if installed_claude_sdk_version(deps_dir).as_deref() == Some(CLAUDE_SDK_VERSION) {
        return Ok(());
    }
    let npm_bin = find_executable("npm", probe_env)
        .ok_or_else(|| "npm executable is not installed".to_string())?;
    let spec = format!("{CLAUDE_SDK_PACKAGE}@{CLAUDE_SDK_VERSION}");
    if let Ok(mut rt) = state.claude_sdk.lock() {
        rt.progress = Some(format!("Downloading {spec} from npm"));
    }

    let mut cmd = Command::new(&npm_bin);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    apply_probe_command_env(&mut cmd, probe_env);
    cmd.args([
        "install",
        &spec,
        "--omit=optional",
        "--omit=peer",
        "--no-audit",
        "--no-fund",
        "--save-exact",
        "--prefix",
    ])
    .arg(deps_dir)
    .current_dir(deps_dir)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch npm installer: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let state_out = Arc::clone(state);
    let out_task = tokio::spawn(async move {
        let mut last_out = String::new();
        if let Some(s) = stdout {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    let clipped: String = trimmed.chars().take(160).collect();
                    if let Ok(mut rt) = state_out.claude_sdk.lock() {
                        rt.progress = Some(clipped.clone());
                    }
                    last_out = clipped;
                }
            }
        }
        last_out
    });
    let err_task = tokio::spawn(async move {
        let mut primary_lines: Vec<String> = Vec::new();
        let mut log_line = String::new();
        if let Some(s) = stderr {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.contains("A complete log of this run can be found in:") {
                    log_line = trimmed.chars().take(240).collect();
                } else if primary_lines.len() < 8 {
                    primary_lines.push(trimmed.chars().take(200).collect());
                }
            }
        }
        if !primary_lines.is_empty() {
            primary_lines.join(" | ").chars().take(400).collect()
        } else {
            log_line
        }
    });

    let status = tokio::time::timeout(Duration::from_secs(300), child.wait())
        .await
        .map_err(|_| "Timed out installing Claude SDK".to_string())?
        .map_err(|e| format!("Failed waiting for npm installer: {e}"))?;
    let stdout_tail = out_task.await.unwrap_or_default();
    let stderr_summary = err_task.await.unwrap_or_default();

    if !status.success() {
        return Err(if !stderr_summary.is_empty() {
            stderr_summary
        } else if !stdout_tail.is_empty() {
            stdout_tail
        } else {
            format!("npm install exited with status {status}")
        });
    }
    if installed_claude_sdk_version(deps_dir).as_deref() != Some(CLAUDE_SDK_VERSION) {
        return Err(format!(
            "npm finished but {spec} was not found in {}",
            deps_dir.display()
        ));
    }
    Ok(())
}

pub(crate) async fn write_jsonrpc_line(
    stdin: &mut tokio::process::ChildStdin,
    payload: &Value,
) -> Result<(), (String, String)> {
    let serialized = format!("{payload}\n");
    stdin
        .write_all(serialized.as_bytes())
        .await
        .map_err(|e| ("rpc_write_failed".to_string(), e.to_string()))?;
    stdin
        .flush()
        .await
        .map_err(|e| ("rpc_flush_failed".to_string(), e.to_string()))?;
    Ok(())
}

pub(crate) fn apply_probe_command_env(cmd: &mut Command, probe_env: &SetupProbeEnv) {
    if !probe_env.path.is_empty() {
        cmd.env("PATH", &probe_env.path);
    }
    if !probe_env.home.as_os_str().is_empty() {
        cmd.env("HOME", &probe_env.home);
    }
}
