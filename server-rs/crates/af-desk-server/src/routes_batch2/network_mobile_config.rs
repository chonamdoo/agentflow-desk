use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use af_desk_db::DeskDb;
use af_desk_db::write::{sha256_lower_hex, write_json_atomic};
use bytes::Bytes;
use chrono::{SecondsFormat, Utc};
use http::header::{CACHE_CONTROL, RETRY_AFTER, SET_COOKIE};
use http::{HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

use crate::agent_instructions::{
    AGENTFLOW_INSTRUCTIONS_FILENAME, AgentInstructionsError,
    clean_synced_instructions_from_installed_clis, compute_unified_diff,
    discover_agent_config_files, discover_agent_skills_with_overrides, discover_hooks_with_sources,
    discover_loaded_session_config_with_context, global_instructions_path,
    load_global_instructions_for_cli_sync, preview_managed_instructions_diff_for_installed_clis,
    project_instructions_path, sync_managed_instructions_to_installed_clis,
};
use crate::agy_account::resolve_user_home_dir;
use crate::auth::IngressMode;
use crate::event_hub::Batch4State;
pub use crate::network_config_file::{
    filter_revoked_network_devices, read_network_json_for_update,
};
use crate::providers::SupportedProvider;
pub(super) use crate::routes_batch1::system_fs::ensure_no_symlink_components_under;
use crate::routes_batch1::system_fs::{
    is_forbidden_config_relative_path, is_forbidden_read_config_target, resolve_path_for_guard,
};
use crate::routes_batch1::{db_error_response, parse_query_map, resolve_contained_path, run_db};
use crate::routes_batch2::{
    Batch2Context, Batch2State, IssuedPairCode, PAIR_VERIFICATION_VERSION, PairExchangeError,
    PairExchangeInput, PairExchangeTxError, QaNodeGrantScope, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE,
    hosts_match, is_loopback_bound_host, is_valid_mobile_scope, is_valid_pair_scope,
    pair_verification_code, parse_json_body, parse_json_body_or_empty_obj,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::ssh_attach::DeviceExchangeInput;
use crate::static_web::resolve_environment_id;
pub use crate::tailscale_serve::{DEFAULT_TAILSCALE_SERVE_PORT, write_json_atomic_durable};
use af_protocol::policy::{
    ConfigWriteRoot, is_allowed_home_config_relative_path, resolve_path_for_policy_strict,
    usual_path_spelling,
};

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/network" {
        return match *method {
            Method::GET => {
                let mut net = sanitize_network_response(read_network_json(ctx.data_dir, ctx.port));
                let revoked = match run_db(ctx.db, |db| db.list_revoked_mobile_device_ids()).await {
                    Ok(ids) => ids,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                filter_revoked_network_devices(&mut net, &revoked);
                if let Some(ssh_attach) = ctx.ssh_attach {
                    let current_id = ctx.attach_session.map(|s| s.session_id.as_str());
                    let attach_devices = ssh_attach.list_active_device_records(current_id);
                    if !attach_devices.is_empty()
                        && let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut)
                    {
                        arr.extend(attach_devices);
                    }
                }
                enrich_network_response(&mut net, ctx);
                Some(json_response_opts(
                    StatusCode::OK,
                    &net,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                if is_remote_network_caller(ctx) {
                    return Some(local_network_mutation_required_error(ctx));
                }
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let Some(src) = body.as_object() else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_network_payload",
                        "Expected a JSON object for network settings.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                for k in src.keys() {
                    if !is_allowed_network_put_key(k) {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_network_field",
                            &format!("Field `{k}` cannot be updated via /network."),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
                if let Err(msg) = validate_network_put_fields(src) {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_network_payload",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                enum PutNetworkError {
                    Db(af_desk_db::DbError),
                    Persist(String),
                }
                let db_cl = Arc::clone(ctx.db);
                let state_cl = Arc::clone(ctx.state);
                let dir = ctx.data_dir.to_path_buf();
                let port = ctx.port;
                let patch = src.clone();
                let update_res = tokio::task::spawn_blocking(move || {
                    state_cl.with_remote_access_lock(
                        || -> Result<(Value, std::collections::HashSet<String>), PutNetworkError> {
                            let mut net = read_network_json_for_update(&dir, port)
                                .map_err(PutNetworkError::Persist)?;
                            let revoked = db_cl
                                .list_revoked_mobile_device_ids()
                                .map_err(PutNetworkError::Db)?;
                            if let Some(dst) = net.as_object_mut() {
                                for (k, v) in &patch {
                                    dst.insert(k.clone(), v.clone());
                                }
                                sync_network_enabled_and_mode(dst, &patch);
                            }
                            persist_network_json(&dir, &net).map_err(PutNetworkError::Persist)?;
                            Ok((net, revoked))
                        },
                    )
                })
                .await
                .map_err(|err| {
                    PutNetworkError::Persist(format!("Network update task failed: {err}"))
                })
                .and_then(|res| res);
                let (net, revoked) = match update_res {
                    Ok(pair) => pair,
                    Err(PutNetworkError::Db(err)) => return Some(db_error_response(err, &b1)),
                    Err(PutNetworkError::Persist(err)) => {
                        return Some(json_error_opts(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "storage_write_failed",
                            &err,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let mut safe_net = sanitize_network_response(net);
                filter_revoked_network_devices(&mut safe_net, &revoked);
                enrich_network_response(&mut safe_net, ctx);
                Some(json_response_opts(
                    StatusCode::OK,
                    &safe_net,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/network/password" && *method == Method::POST {
        if is_remote_network_caller(ctx) {
            return Some(local_network_mutation_required_error(ctx));
        }
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let pw = body.get("password").and_then(Value::as_str).unwrap_or("");
        if pw.len() < 8 {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_password",
                "Password must be at least 8 characters",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let pw_hash = sha256_lower_hex(pw.as_bytes());
        let update_res = ctx.state.with_remote_access_lock(|| -> Result<(), String> {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            if let Some(obj) = net.as_object_mut() {
                obj.insert("hasPassword".to_string(), json!(true));
                obj.insert("passwordHash".to_string(), json!(pw_hash));
            }
            persist_network_json(ctx.data_dir, &net)
        });
        if let Err(err) = update_res {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "hasPassword": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/network/password" && *method == Method::DELETE {
        if is_remote_network_caller(ctx) {
            return Some(local_network_mutation_required_error(ctx));
        }
        if !ctx.actor.starts_with("desktop_owner:") {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the local owner can delete the network password.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let update_res = ctx.state.with_remote_access_lock(|| -> Result<(), String> {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            let mut changed = false;
            if let Some(obj) = net.as_object_mut() {
                for key in ["passwordHash", "password", "passwordSet", "passwordSetAt"] {
                    if obj.remove(key).is_some() {
                        changed = true;
                    }
                }
                if obj.get("hasPassword").and_then(Value::as_bool) != Some(false) {
                    obj.insert("hasPassword".to_string(), json!(false));
                    changed = true;
                }
            }
            if changed {
                persist_network_json(ctx.data_dir, &net)?;
            }
            Ok(())
        });
        if let Err(err) = update_res {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "hasPassword": false }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/network/mobile-pair" {
        return handle_mobile_pair(method, ctx).await;
    }

    if path == "/network/tailscale" && *method == Method::GET {
        return Some(handle_tailscale_status(ctx).await);
    }
    if path == "/network/tailscale/probe" && *method == Method::GET {
        return Some(handle_tailscale_probe(ctx).await);
    }
    if path == "/network/tailscale/enable" && *method == Method::POST {
        return Some(handle_tailscale_enable(ctx).await);
    }
    if path == "/network/tailscale/disable" && *method == Method::POST {
        return Some(handle_tailscale_disable(ctx).await);
    }
    if path == "/network/tailscale/pair" && *method == Method::POST {
        return Some(handle_tailscale_pair(ctx).await);
    }

    if path == "/network/devices" && *method == Method::DELETE {
        if is_remote_network_caller(ctx) {
            return Some(local_network_mutation_required_error(ctx));
        }
        let persist_err = match revoke_all_devices_and_hold_atomic(ctx).await {
            Ok(persist_err) => persist_err,
            Err(err) => {
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage_write_failed",
                    &err,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        if let Some(ssh_attach) = ctx.ssh_attach {
            ctx.state
                .with_remote_access_lock(|| ssh_attach.revoke_all_sessions());
        }
        let _ = run_db(ctx.db, |db| db.revoke_all_qa_nodes()).await;
        if let Err(err) = run_db(ctx.db, |db| db.revoke_all_personal_device_permissions()).await {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &format!("Failed to revoke personal device permissions: {err}"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        publish_network_devices_updated(ctx, "revoked_all", None);
        if let Some(err) = persist_err {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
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

    if let Some(did) = path.strip_prefix("/network/devices/")
        && *method == Method::DELETE
    {
        if is_remote_network_caller(ctx) {
            return Some(local_network_mutation_required_error(ctx));
        }
        return Some(revoke_single_device(did, ctx).await);
    }

    if path == "/auth/status" && *method == Method::GET {
        let request_host = ctx.tailscale_ingress_host.or(ctx.csp_host);
        let current_mobile_device_id = if ctx.attach_session.is_none()
            && (ctx.tailscale_ingress_host.is_none() || ctx.tailscale_authenticated)
        {
            ctx.bearer_token
                .zip(request_host)
                .and_then(|(token, host)| ctx.state.verify_cds_session_for_host(token, host))
                .filter(|session| crate::http_primitives::is_valid_mobile_scope(&session.scope))
                .map(|session| session.session_id)
        } else {
            None
        };
        let mut payload = if ctx.tailscale_ingress_host.is_some() {
            json!({
                "authenticated": ctx.tailscale_authenticated,
                "signedIn": ctx.tailscale_authenticated,
                "remote": true,
                "mode": "tailscale",
                "networkEnabled": true,
            })
        } else if ctx.attach_session.is_some() {
            json!({
                "authenticated": true,
                "signedIn": true,
                "remote": true,
                "mode": "ssh-attach",
                "scope": "desktop:attach",
            })
        } else {
            json!({ "authenticated": true, "mode": "loopback" })
        };
        if let Some(device_id) = current_mobile_device_id
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("deviceId".to_string(), json!(device_id));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/auth/ws-ticket" && *method == Method::POST {
        if matches!(ctx.ingress_mode, IngressMode::EncryptedRemote { .. })
            || ctx.actor == crate::encrypted_remote_ingress::REMOTE_SCOPE_DESKTOP_ATTACH
        {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Encrypted remote sessions cannot mint local WebSocket tickets.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if ctx.attach_session.is_some() || ctx.actor.starts_with("ssh_attach:") {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Desktop attach sessions use their session cookie for WebSocket connections.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let ticket = if ctx.actor.starts_with("mobile:") {
            let Some(ticket) = ctx
                .bearer_token
                .and_then(|token| ctx.state.issue_mobile_ws_ticket(token))
            else {
                return Some(json_error_opts(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Mobile session required.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            ticket
        } else {
            ctx.state.issue_ws_ticket()
        };
        let expires_at = (Utc::now() + chrono::Duration::seconds(60))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ticket": ticket, "expiresInSec": 60, "expiresAt": expires_at }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/auth/pair/exchange" && *method == Method::POST {
        return Some(handle_pair_exchange(ctx).await);
    }
    if path == "/auth/device/issue" && *method == Method::POST {
        return Some(handle_device_issue(ctx));
    }
    if path == "/auth/device/exchange" && *method == Method::POST {
        return Some(handle_device_exchange(ctx));
    }
    if path == "/auth/sign-out" && *method == Method::POST {
        return Some(handle_sign_out(ctx).await);
    }

    if let Some(did) = path.strip_prefix("/mobile/devices/")
        && *method == Method::DELETE
    {
        return Some(match resolve_mobile_device_revoke_target(did, ctx) {
            Ok(target) => revoke_single_device(&target, ctx).await,
            Err(resp) => *resp,
        });
    }
    if path == "/mobile/biometric-key" && matches!(*method, Method::POST | Method::DELETE) {
        return Some(handle_mobile_biometric_key(method, ctx).await);
    }

    if path.starts_with("/agent-config") {
        return handle_agent_config(method, path, ctx).await;
    }

    if let Some(sid) = path
        .strip_prefix("/sessions/")
        .and_then(|r| r.strip_suffix("/agent-config/loaded"))
        && !sid.is_empty()
        && !sid.contains('/')
        && *method == Method::GET
    {
        let id = sid.to_string();
        let res = run_db(ctx.db, move |db| {
            let session = db.get_session(&id)?;
            let project = match session
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(pid) => db.get_project(pid).ok(),
                None => None,
            };
            Ok((session, project))
        })
        .await;
        return Some(match res {
            Ok((s, project)) => {
                let home = resolve_user_home_dir(ctx.data_dir);
                let project_id = project.as_ref().map(|p| p.id.clone());
                let project_dir = project.map(|p| PathBuf::from(p.path));
                let payload = discover_loaded_session_config_with_context(
                    ctx.data_dir,
                    &home,
                    project_dir.as_deref(),
                    project_id.as_deref(),
                    &s.id,
                    Some(&s.cwd),
                    &s.provider,
                );
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/mcp/preview" && *method == Method::GET {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let project_id = q
            .get("projectId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bot_id = q
            .get("botId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            if !scope.is_restricted() {
                return db.preview_mcp_servers(&data_dir, project_id.as_deref(), bot_id.as_deref());
            }
            let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
            if let Some(pid) = project_id.as_deref()
                && !scope.allows(Some(pid), &aliases)
            {
                return Err(af_desk_db::DbError::NotFound {
                    code: "project_not_found",
                    message: format!("No project {pid}"),
                });
            }
            if let Some(bid) = bot_id.as_deref()
                && !crate::mobile_project_scope::bot_in_scope(db, &aliases, &scope, bid)?
            {
                return Err(af_desk_db::DbError::NotFound {
                    code: "bot_not_found",
                    message: format!("Bot '{bid}' not found"),
                });
            }
            let effective_pid = project_id.map(|mut id| {
                aliases.storage_id(&mut id);
                id
            });
            db.preview_mcp_servers(&data_dir, effective_pid.as_deref(), bot_id.as_deref())
        })
        .await;
        return Some(match res {
            Ok(servers) => json_response_opts(
                StatusCode::OK,
                &json!({ "servers": servers }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path.starts_with("/mcp-marketplace") {
        return handle_mcp_marketplace(method, path, ctx).await;
    }

    None
}

const MAX_AGENT_CONFIG_BYTES: usize = 2 * 1024 * 1024;
type ConfigRouteError = (StatusCode, &'static str, String);

struct LoadedConfigText {
    content: String,
    sha256: String,
    snap: crate::file_viewer::FileSnapshotMeta,
}

struct ResolvedAgentConfigTarget {
    root_name: String,
    rel_display: String,
    normalized_rel: String,
    read_base_dir: PathBuf,
    read_rel: String,
    target_path: PathBuf,
    project_root: Option<PathBuf>,
    allow_create_parent: bool,
}

struct AgentConfigBaseline {
    exists: bool,
    is_default: bool,
    content: String,
    sha256: String,
    snap: Option<crate::file_viewer::FileSnapshotMeta>,
}

const DEFAULT_NEW_CONFIG_FILE_MODE: u32 = 0o600;

pub(super) enum ExpectedConfigBaseline {
    AnyNonSymlink,
    Missing,
    MatchSnapshotAndSha {
        snap: crate::file_viewer::FileSnapshotMeta,
        sha256: String,
    },
}

pub(super) enum ConfigWriteError {
    Conflict(String),
    Forbidden(String),
    InvalidPath(String),
    Io(String),
}

fn config_file_write_lock_map() -> &'static Mutex<HashMap<String, Weak<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Weak<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn config_file_lock_key(target: &Path) -> String {
    let resolved = resolve_path_for_guard(target).unwrap_or_else(|| target.to_path_buf());
    af_protocol::policy::fold_path_case(&resolved.to_string_lossy())
}

pub(super) fn with_config_file_write_lock<T>(target: &Path, f: impl FnOnce() -> T) -> T {
    let key = config_file_lock_key(target);
    let lock = {
        let mut map = match config_file_write_lock_map().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        map.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
            existing
        } else {
            let created = Arc::new(Mutex::new(()));
            map.insert(key, Arc::downgrade(&created));
            created
        }
    };
    let _guard = match lock.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f()
}

fn read_agent_config_baseline(
    resolved: &ResolvedAgentConfigTarget,
) -> Result<AgentConfigBaseline, ConfigRouteError> {
    match read_agent_config_file_text(&resolved.read_base_dir, &resolved.read_rel)? {
        Some(loaded) => Ok(AgentConfigBaseline {
            exists: true,
            is_default: false,
            content: loaded.content,
            sha256: loaded.sha256,
            snap: Some(loaded.snap),
        }),
        None => Ok(AgentConfigBaseline {
            exists: false,
            is_default: false,
            content: String::new(),
            sha256: sha256_lower_hex(b""),
            snap: None,
        }),
    }
}

async fn handle_agent_config(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let home_path = resolve_user_home_dir(ctx.data_dir);
    let home = home_path.display().to_string();
    let q = parse_query_map(ctx.raw_query);

    if path == "/agent-config/files" && *method == Method::GET {
        let query_pid = q
            .get("projectId")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let resolved_proj = match resolve_optional_project_dir(query_pid, ctx).await {
            Ok(p) => p,
            Err(resp) => return Some(*resp),
        };
        let (pid_opt, proj_dir_opt) = match resolved_proj {
            Some((pid, dir)) => (Some(pid), Some(dir)),
            None => (None, None),
        };
        let payload = discover_agent_config_files(
            ctx.data_dir,
            &home_path,
            proj_dir_opt.as_deref(),
            pid_opt.as_deref(),
        );
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/agent-config/file" {
        return match *method {
            Method::GET => {
                let Some(root_name) = q.get("root").map(String::as_str).filter(|s| !s.is_empty())
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Missing root parameter",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let Some(rel) = q.get("path").map(String::as_str).filter(|s| !s.is_empty()) else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Missing path parameter",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let query_pid = q
                    .get("projectId")
                    .map(String::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let resolved = match resolve_agent_config_file_target(
                    root_name,
                    rel,
                    query_pid,
                    &home,
                    ctx,
                    "Credential or daemon state files cannot be read",
                    false,
                )
                .await
                {
                    Ok(t) => t,
                    Err(resp) => return Some(*resp),
                };
                match read_agent_config_baseline(&resolved) {
                    Ok(baseline) => Some(json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "root": resolved.root_name,
                            "path": resolved.rel_display,
                            "absolutePath": resolved.target_path.display().to_string(),
                            "exists": baseline.exists,
                            "isDefault": baseline.is_default,
                            "content": baseline.content,
                            "sha256": baseline.sha256,
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )),
                    Err((status, code, msg)) => Some(json_error_opts(
                        status,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    )),
                }
            }
            Method::PUT | Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let Some(root_name) = body
                    .get("root")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Missing root field",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let Some(rel) = body
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Missing path field",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let content = match body.get("content") {
                    None => "",
                    Some(Value::String(s)) => s.as_str(),
                    Some(_) => {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "Field `content` must be a string",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                if content.len() > MAX_AGENT_CONFIG_BYTES {
                    return Some(json_error_opts(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "file_too_large",
                        "Content exceeds 2 MiB write limit",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let body_project_id = body
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        q.get("projectId")
                            .map(String::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    });
                let expected_sha256 = body
                    .get("expectedSha256")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                let resolved = match resolve_agent_config_file_target(
                    root_name,
                    rel,
                    body_project_id,
                    &home,
                    ctx,
                    "Credential or daemon state files cannot be modified",
                    true,
                )
                .await
                {
                    Ok(t) => t,
                    Err(resp) => return Some(*resp),
                };

                if root_name == "project" {
                    let shadow_db = std::sync::Arc::clone(ctx.db);
                    let shadow_data_dir = ctx.data_dir.to_path_buf();
                    let shadow_target = resolved.target_path.clone();
                    let shadow_project = body_project_id.map(ToString::to_string);
                    let shadow_rel = resolved.rel_display.clone();
                    crate::policy_shadow::spawn_shadow_task("agent_config_write", move || {
                        let _ = crate::policy_shadow::evaluate_protected_path_shadow(
                            &shadow_db,
                            &shadow_data_dir,
                            "agent_config_write",
                            crate::policy_shadow::ShadowContext {
                                bot_id: None,
                                project_id: shadow_project,
                                reference_id: Some(shadow_rel),
                            },
                            &shadow_target,
                            true,
                        );
                    });
                }

                let write_result = with_config_file_write_lock(&resolved.target_path, || {
                    if *method == Method::POST {
                        match fs::symlink_metadata(&resolved.target_path) {
                            Ok(meta) if meta.file_type().is_symlink() => {
                                return Err((
                                    StatusCode::FORBIDDEN,
                                    "forbidden_file",
                                    "Symlinked target file is not allowed".to_string(),
                                ));
                            }
                            Ok(_) => {
                                return Err((
                                    StatusCode::CONFLICT,
                                    "file_exists",
                                    "File already exists".to_string(),
                                ));
                            }
                            Err(err) if err.kind() == ErrorKind::NotFound => {}
                            Err(err) => {
                                return Err((
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "storage_write_failed",
                                    err.to_string(),
                                ));
                            }
                        }
                    }

                    let expected_baseline = if *method == Method::POST {
                        ExpectedConfigBaseline::Missing
                    } else if let Some(expected) = expected_sha256 {
                        let baseline = read_agent_config_baseline(&resolved)?;
                        let empty_sha = sha256_lower_hex(b"");
                        let matches = expected.eq_ignore_ascii_case(&baseline.sha256)
                            || (baseline.is_default && expected.eq_ignore_ascii_case(&empty_sha));
                        if !matches {
                            return Err((
                                StatusCode::CONFLICT,
                                "file_changed",
                                "File changed on disk since it was loaded".to_string(),
                            ));
                        }
                        match baseline.snap {
                            Some(snap) => ExpectedConfigBaseline::MatchSnapshotAndSha {
                                snap,
                                sha256: baseline.sha256,
                            },
                            None => ExpectedConfigBaseline::Missing,
                        }
                    } else {
                        ExpectedConfigBaseline::AnyNonSymlink
                    };

                    if resolved.allow_create_parent
                        && let Some(parent) = resolved.target_path.parent()
                        && let Err(err) = ensure_non_symlink_dir(parent)
                    {
                        return Err((StatusCode::BAD_REQUEST, "invalid_path", err));
                    }
                    let backup_path = if *method == Method::PUT {
                        backup_agent_config_file(ctx.data_dir, &resolved)?
                    } else {
                        None
                    };
                    write_regular_file_atomic_checked(
                        &resolved.read_base_dir,
                        &resolved.read_rel,
                        &resolved.target_path,
                        content.as_bytes(),
                        expected_baseline,
                    )
                    .map_err(|err| match err {
                        ConfigWriteError::Conflict(msg) => {
                            let code = if *method == Method::POST {
                                "file_exists"
                            } else {
                                "file_changed"
                            };
                            (StatusCode::CONFLICT, code, msg)
                        }
                        ConfigWriteError::Forbidden(msg) => {
                            (StatusCode::FORBIDDEN, "forbidden_file", msg)
                        }
                        ConfigWriteError::InvalidPath(msg) => {
                            (StatusCode::BAD_REQUEST, "invalid_path", msg)
                        }
                        ConfigWriteError::Io(msg) => (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "storage_write_failed",
                            msg,
                        ),
                    })?;
                    Ok(backup_path)
                });
                let backup_path = match write_result {
                    Ok(bp) => bp,
                    Err((status, code, msg)) => {
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                if let Some(ref root) = resolved.project_root {
                    crate::project_materials::invalidate_project_materials_cache(root);
                }
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "sha256": sha256_lower_hex(content.as_bytes()),
                        "backupPath": backup_path,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let Some(root_name) = q.get("root").map(String::as_str).filter(|s| !s.is_empty())
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Missing root parameter",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let rel = q.get("path").map(String::as_str).unwrap_or("");
                let query_pid = q
                    .get("projectId")
                    .map(String::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let resolved = match resolve_agent_config_file_target(
                    root_name,
                    rel,
                    query_pid,
                    &home,
                    ctx,
                    "Credential or daemon state files cannot be deleted",
                    true,
                )
                .await
                {
                    Ok(t) => t,
                    Err(resp) => return Some(*resp),
                };
                let delete_result =
                    with_config_file_write_lock(
                        &resolved.target_path,
                        || match fs::symlink_metadata(&resolved.target_path) {
                            Ok(meta) if meta.file_type().is_symlink() => Err((
                                StatusCode::BAD_REQUEST,
                                "invalid_path",
                                "Symlinked file cannot be deleted".to_string(),
                            )),
                            Ok(meta) if meta.is_file() => {
                                let bp = backup_agent_config_file(ctx.data_dir, &resolved)?;
                                fs::remove_file(&resolved.target_path).map_err(|err| {
                                    (
                                        StatusCode::INTERNAL_SERVER_ERROR,
                                        "storage_write_failed",
                                        err.to_string(),
                                    )
                                })?;
                                Ok((true, bp))
                            }
                            Ok(_) | Err(_) => Ok((false, None)),
                        },
                    );
                let (deleted, backup_path) = match delete_result {
                    Ok(pair) => pair,
                    Err((status, code, msg)) => {
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                if deleted && let Some(ref root) = resolved.project_root {
                    crate::project_materials::invalidate_project_materials_cache(root);
                }
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "deleted": deleted, "backupPath": backup_path }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/agent-config/sync-cli" && *method == Method::POST {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let targets: Option<Vec<String>> = match body.get("targets") {
            None | Some(Value::Null) => None,
            Some(Value::Array(items)) => {
                let mut parsed = Vec::with_capacity(items.len());
                for item in items {
                    let Some(s) = item.as_str() else {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "Field `targets` must contain only strings",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    };
                    parsed.push(s.to_string());
                }
                Some(parsed)
            }
            Some(_) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Field `targets` must be an array of strings",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };

        let global_content = match load_global_instructions_for_cli_sync(ctx.data_dir) {
            Ok(text) => text,
            Err(err) => return Some(agent_instructions_error_response(&err, ctx)),
        };
        if global_content.trim().is_empty() {
            let clean_outcomes =
                clean_synced_instructions_from_installed_clis(&home_path, targets.as_deref());
            let any_action = clean_outcomes
                .iter()
                .any(|o| o.status == "cleaned" || o.status == "error");
            if any_action {
                let ok = !clean_outcomes.iter().any(|o| o.status == "error");
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": ok, "outcomes": clean_outcomes }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "instructions_not_found",
                "Global INSTRUCTIONS.md is empty",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }

        let outcomes = sync_managed_instructions_to_installed_clis(
            &global_content,
            &home_path,
            targets.as_deref(),
        );
        let ok = !outcomes.iter().any(|o| o.status == "error");
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": ok, "outcomes": outcomes }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/agent-config/diff" {
        if *method == Method::GET {
            let global_content = match load_global_instructions_for_cli_sync(ctx.data_dir) {
                Ok(text) => text,
                Err(err) => return Some(agent_instructions_error_response(&err, ctx)),
            };
            let targets: Option<Vec<String>> = q.get("targets").map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            });
            let items = preview_managed_instructions_diff_for_installed_clis(
                &global_content,
                &home_path,
                targets.as_deref(),
            );
            let combined_diff: String = items
                .iter()
                .filter_map(|it| it.get("diff").and_then(Value::as_str))
                .filter(|d| !d.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let changed = items
                .iter()
                .any(|it| it.get("changed").and_then(Value::as_bool) == Some(true));
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "diff": combined_diff,
                    "changed": changed,
                    "items": items,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            let body = match parse_json_body(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let Some(root_name) = body
                .get("root")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Missing root field",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let Some(rel) = body
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Missing path field",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let content = match body.get("content") {
                None => "",
                Some(Value::String(s)) => s.as_str(),
                Some(_) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Field `content` must be a string",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let body_project_id = body
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    q.get("projectId")
                        .map(String::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
            let resolved = match resolve_agent_config_file_target(
                root_name,
                rel,
                body_project_id,
                &home,
                ctx,
                "Credential or daemon state files cannot be accessed",
                false,
            )
            .await
            {
                Ok(t) => t,
                Err(resp) => return Some(*resp),
            };
            let baseline = match read_agent_config_baseline(&resolved) {
                Ok(b) => b,
                Err((status, code, msg)) => {
                    return Some(json_error_opts(
                        status,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let diff = compute_unified_diff(&baseline.content, content, &resolved.normalized_rel);
            let (additions, deletions) = count_diff_lines(&diff);
            let changed = !diff.is_empty();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "diff": diff,
                    "patch": diff,
                    "changed": changed,
                    "exists": baseline.exists,
                    "isDefault": baseline.is_default,
                    "absolutePath": resolved.target_path.display().to_string(),
                    "additions": additions,
                    "deletions": deletions,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }

    if path == "/agent-config/mcp" {
        let store_path = ctx.data_dir.join("agent-config-mcp.json");
        if is_symlink_path_flag(&store_path) {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Symlinked MCP config file is not allowed",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let query_pid = q
            .get("projectId")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        return match *method {
            Method::GET => {
                let _guard = AGENT_CONFIG_MCP_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let (_, doc) = match read_stored_mcp_json(&store_path) {
                    Ok(res) => res,
                    Err((status, code, msg)) => {
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let entries = list_stored_mcp_entries(&doc, query_pid);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "servers": entries }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let _guard = AGENT_CONFIG_MCP_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if body.get("servers").is_some_and(Value::is_object) {
                    if let Err(err) = write_json_atomic(&store_path, &body) {
                        return Some(json_error_opts(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "storage_write_failed",
                            &err.to_string(),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    return Some(json_response_opts(
                        StatusCode::OK,
                        &body,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let (_, old_doc) = match read_stored_mcp_json(&store_path) {
                    Ok(res) => res,
                    Err((status, code, msg)) => {
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let (next_doc, target_pid) = match apply_scoped_mcp_upsert(&old_doc, &body) {
                    Ok(res) => res,
                    Err(msg) => {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                if let Err(err) = write_json_atomic(&store_path, &next_doc) {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "storage_write_failed",
                        &err.to_string(),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let active_pid = target_pid.as_deref().or(query_pid);
                let servers = list_stored_mcp_entries(&next_doc, active_pid);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "file": STORED_MCP_FILE_NAME,
                        "backupPath": Value::Null,
                        "servers": servers,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let _guard = AGENT_CONFIG_MCP_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let name_param = q
                    .get("name")
                    .map(String::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(srv_name) = name_param else {
                    let _ = fs::remove_file(&store_path);
                    return Some(json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let provider_param = q
                    .get("provider")
                    .map(String::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(SHARED_MCP_PROVIDER);
                let scope_param = q
                    .get("scope")
                    .map(String::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("user");
                let (_, old_doc) = match read_stored_mcp_json(&store_path) {
                    Ok(res) => res,
                    Err((status, code, msg)) => {
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let next_doc = match apply_scoped_mcp_remove(
                    &old_doc,
                    provider_param,
                    scope_param,
                    query_pid,
                    srv_name,
                ) {
                    Ok(doc) => doc,
                    Err(msg) => {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                if let Err(err) = write_json_atomic(&store_path, &next_doc) {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "storage_write_failed",
                        &err.to_string(),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let servers = list_stored_mcp_entries(&next_doc, query_pid);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "file": STORED_MCP_FILE_NAME,
                        "backupPath": Value::Null,
                        "servers": servers,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/agent-config/mcp/diff" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let store_path = ctx.data_dir.join("agent-config-mcp.json");
        let _guard = AGENT_CONFIG_MCP_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (exists, old_val) = match read_stored_mcp_json(&store_path) {
            Ok(res) => res,
            Err((status, code, msg)) => {
                return Some(json_error_opts(
                    status,
                    code,
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        let next_val = match build_mcp_diff_candidate(&old_val, &body) {
            Ok(v) => v,
            Err(msg) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        let diff = if old_val == next_val {
            String::new()
        } else {
            let old_text = if exists {
                pretty_json_with_newline(&old_val)
            } else {
                String::new()
            };
            let new_text = pretty_json_with_newline(&next_val);
            compute_unified_diff(&old_text, &new_text, "agent-config-mcp.json")
        };
        let (additions, deletions) = count_diff_lines(&diff);
        let changed = !diff.is_empty();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "diff": diff,
                "patch": diff,
                "changed": changed,
                "exists": exists,
                "absolutePath": store_path.display().to_string(),
                "additions": additions,
                "deletions": deletions,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/agent-config/mcp/test" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let store_path = ctx.data_dir.join("agent-config-mcp.json");
        let _guard = AGENT_CONFIG_MCP_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        return Some(handle_mcp_config_test(&store_path, &body, ctx));
    }

    if path == "/agent-config/hooks" && *method == Method::GET {
        let query_pid = q
            .get("projectId")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let resolved_proj = match resolve_optional_project_dir(query_pid, ctx).await {
            Ok(p) => p,
            Err(resp) => return Some(*resp),
        };
        let (pid_opt, proj_dir) = match resolved_proj {
            Some((pid, dir)) => (Some(pid), Some(dir)),
            None => (None, None),
        };
        let payload = discover_hooks_with_sources(
            &home_path,
            proj_dir.as_deref(),
            proj_dir.as_deref(),
            pid_opt.as_deref(),
        );
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/agent-config/skills" && *method == Method::GET {
        let query_pid = q
            .get("projectId")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let resolved_proj = match resolve_optional_project_dir(query_pid, ctx).await {
            Ok(p) => p,
            Err(resp) => return Some(*resp),
        };
        let (pid_opt, proj_dir) = match resolved_proj {
            Some((pid, dir)) => (Some(pid), Some(dir)),
            None => (None, None),
        };
        let skills = discover_agent_skills_with_overrides(
            &home_path,
            proj_dir.as_deref(),
            pid_opt.as_deref(),
        );
        let mut payload = json!({"skills":skills});
        if let (Some(pid), Some(root)) = (pid_opt, proj_dir)
            && crate::personal_access::is_install_owner(ctx)
        {
            let data_dir = ctx.data_dir.to_path_buf();
            let trust = tokio::task::spawn_blocking(move || {
                match af_desk_db::settings::try_read_persisted_settings_json(&data_dir) {
                    Ok(settings) => crate::agent_instructions::project_skill_trust::catalog(
                        &settings, &pid, &root,
                    ),
                    Err(_) => crate::agent_instructions::project_skill_trust::unavailable_catalog(),
                }
            })
            .await
            .unwrap_or_else(|_| {
                crate::agent_instructions::project_skill_trust::unavailable_catalog()
            });
            payload["projectTrust"] = trust;
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if matches!(
        path,
        "/agent-config/hooks/diff"
            | "/agent-config/hooks"
            | "/agent-config/skills/diff"
            | "/agent-config/skills"
    ) && *method == Method::POST
    {
        return Some(json_error_opts(
            StatusCode::NOT_IMPLEMENTED,
            "read_only_config",
            "Hooks and skills are read-only in this host",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}

async fn resolve_optional_project_dir(
    project_id: Option<&str>,
    ctx: &Batch2Context<'_>,
) -> Result<Option<(String, PathBuf)>, Box<Response<Full<Bytes>>>> {
    let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let b1 = ctx.as_batch1();
    let pid_owned = pid.to_string();
    match run_db(ctx.db, move |db| db.get_project(&pid_owned)).await {
        Ok(proj) => Ok(Some((proj.id, PathBuf::from(proj.path)))),
        Err(err) => Err(Box::new(db_error_response(err, &b1))),
    }
}

pub(super) fn forbidden_config_message<'a>(
    base: &Path,
    is_project_folder: bool,
    forbidden_msg: &'a str,
) -> &'a str {
    if !is_project_folder || resolve_path_for_policy_strict(base).is_some() {
        forbidden_msg
    } else {
        "이 프로젝트 폴더의 실제 위치를 확인할 수 없어요. 보통 경로로 프로젝트를 다시 추가해 주세요."
    }
}

async fn resolve_agentflow_config_target(
    rel: &str,
    normalized_rel: String,
    project_id: Option<&str>,
    home: &str,
    ctx: &Batch2Context<'_>,
    forbidden_msg: &str,
    is_write: bool,
) -> Result<ResolvedAgentConfigTarget, Box<Response<Full<Bytes>>>> {
    if normalized_rel != AGENTFLOW_INSTRUCTIONS_FILENAME {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Only INSTRUCTIONS.md is accessible under agentflow root",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    let resolved_proj = resolve_optional_project_dir(project_id, ctx).await?;
    let is_project_folder = resolved_proj.is_some();
    let (base_dir, target) = if let Some((_, proj_dir)) = resolved_proj {
        if usual_path_spelling(&proj_dir).is_none() {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_file",
                forbidden_config_message(&proj_dir, true, forbidden_msg),
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if is_symlink_path_flag(&proj_dir) {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Project directory cannot be a symlink",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        let af_dir = proj_dir.join(".agent-flow");
        if let Ok(meta) = fs::symlink_metadata(&af_dir) {
            if meta.file_type().is_symlink() {
                let sym_target = af_dir.join(&normalized_rel);
                let is_forbidden = if is_write {
                    crate::policy_shadow::is_protected_config_write_target_for_policy(
                        ConfigWriteRoot::Agentflow,
                        &proj_dir,
                        &normalized_rel,
                        &sym_target,
                        ctx.data_dir,
                        Some(home),
                    )
                } else {
                    resolve_path_for_guard(&sym_target).is_none_or(|resolved_sym| {
                        is_forbidden_read_resolved_target(&resolved_sym, ctx.data_dir)
                    })
                };
                if is_forbidden {
                    return Err(Box::new(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden_file",
                        forbidden_msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    )));
                }
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    "Symlinked .agent-flow directory is not allowed",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            if !meta.is_dir() {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    ".agent-flow path is not a directory",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            let Some(canon_proj) = resolve_path_for_guard(&proj_dir) else {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    "Path escapes project directory",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            };
            let Some(canon_af) = resolve_path_for_guard(&af_dir) else {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    "Path escapes project directory",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            };
            if !canon_af.starts_with(&canon_proj) {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    "Path escapes project directory",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
        }
        let target = project_instructions_path(&proj_dir);
        (proj_dir, target)
    } else {
        if is_symlink_path_flag(ctx.data_dir) {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Data directory cannot be a symlink",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        (
            ctx.data_dir.to_path_buf(),
            global_instructions_path(ctx.data_dir),
        )
    };

    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            let is_forbidden = if is_write {
                crate::policy_shadow::is_protected_config_write_target_for_policy(
                    ConfigWriteRoot::Agentflow,
                    &base_dir,
                    &normalized_rel,
                    &target,
                    ctx.data_dir,
                    Some(home),
                )
            } else {
                resolve_path_for_guard(&target).is_none_or(|resolved_sym| {
                    is_forbidden_read_resolved_target(&resolved_sym, ctx.data_dir)
                })
            };
            if is_forbidden {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden_file",
                    forbidden_msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Symlinked instructions file is not allowed",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if meta.is_dir() {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Target instructions path is a directory",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }
    if is_write
        && crate::policy_shadow::is_protected_config_write_target_for_policy(
            ConfigWriteRoot::Agentflow,
            &base_dir,
            &normalized_rel,
            &target,
            ctx.data_dir,
            Some(home),
        )
    {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            forbidden_config_message(&base_dir, is_project_folder, forbidden_msg),
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    let parent_dir = target.parent().unwrap_or(ctx.data_dir);
    let Some(canon_parent) = resolve_path_for_guard(parent_dir) else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes instructions directory",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    let Some(resolved_target) = resolve_path_for_guard(&target) else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes instructions directory",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    if resolved_target != canon_parent.join(AGENTFLOW_INSTRUCTIONS_FILENAME) {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes instructions directory",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if !is_write
        && resolved_target.components().any(|comp| {
            matches!(
                comp,
                Component::Normal(seg)
                    if matches!(
                        seg.to_string_lossy().to_lowercase().as_str(),
                        ".git" | ".ssh" | ".aws"
                    )
            )
        })
    {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            forbidden_msg,
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    let read_rel = target
        .strip_prefix(&base_dir)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| AGENTFLOW_INSTRUCTIONS_FILENAME.to_string());
    Ok(ResolvedAgentConfigTarget {
        root_name: "agentflow".to_string(),
        rel_display: rel.to_string(),
        normalized_rel,
        read_base_dir: base_dir,
        read_rel,
        target_path: target,
        project_root: None,
        allow_create_parent: true,
    })
}

async fn resolve_agent_config_file_target(
    root_name: &str,
    rel: &str,
    project_id: Option<&str>,
    home: &str,
    ctx: &Batch2Context<'_>,
    forbidden_msg: &str,
    is_write: bool,
) -> Result<ResolvedAgentConfigTarget, Box<Response<Full<Bytes>>>> {
    let normalized_rel = rel.trim_start_matches(['/', '\\']).replace('\\', "/");
    if normalized_rel.is_empty() || normalized_rel == "." || normalized_rel.contains('\0') {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Invalid path",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if is_forbidden_config_relative_path(Path::new(&normalized_rel)) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            forbidden_msg,
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if root_name == "agentflow" {
        return resolve_agentflow_config_target(
            rel,
            normalized_rel,
            project_id,
            home,
            ctx,
            forbidden_msg,
            is_write,
        )
        .await;
    }

    let (base, config_root): (PathBuf, ConfigWriteRoot) = if root_name == "project" {
        let Some((_, proj_dir)) = resolve_optional_project_dir(project_id, ctx).await? else {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Invalid root",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        (proj_dir, ConfigWriteRoot::Project)
    } else if root_name == "home" {
        if !is_allowed_home_config_relative_path(&normalized_rel) {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Home agent-config paths must stay under a provider directory",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if is_home_path_blocked_by_provider_allowlist(&normalized_rel) {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_file",
                forbidden_msg,
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        (PathBuf::from(home), ConfigWriteRoot::Home)
    } else if root_name == "auto_memory" {
        let Some((_, proj_dir)) = resolve_optional_project_dir(project_id, ctx).await? else {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Project id required for auto_memory root",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        let home_path = PathBuf::from(home);
        let cfg_snapshot =
            discover_agent_config_files(ctx.data_dir, &home_path, Some(&proj_dir), project_id);
        let Some(mem_dir) = cfg_snapshot.get("autoMemoryDir").and_then(Value::as_str) else {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "folder_not_found",
                "Auto memory directory not configured",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        (PathBuf::from(mem_dir), ConfigWriteRoot::AutoMemory)
    } else if let Some((provider, cr)) = SupportedProvider::by_config_root(root_name) {
        if !provider
            .descriptor()
            .allows_config_root_rel_path(&normalized_rel)
        {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_file",
                forbidden_msg,
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if let Err(msg) = ensure_no_symlink_components_under(Path::new(home), cr.dir) {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        (PathBuf::from(home).join(cr.dir), cr.write_root)
    } else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid root",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };

    let is_forbidden = if is_write {
        crate::policy_shadow::is_protected_config_write_target_for_policy(
            config_root,
            &base,
            &normalized_rel,
            &base.join(&normalized_rel),
            ctx.data_dir,
            Some(home),
        )
    } else {
        is_forbidden_read_config_target(&base, &normalized_rel, ctx.data_dir, home)
    };
    if is_forbidden {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            forbidden_config_message(&base, root_name == "project", forbidden_msg),
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    let target_path = finalize_contained_agent_config_target(&base, root_name, &normalized_rel)
        .map_err(|(status, code, msg)| {
            Box::new(json_error_opts(
                status,
                code,
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        })?;

    Ok(ResolvedAgentConfigTarget {
        root_name: root_name.to_string(),
        rel_display: rel.to_string(),
        normalized_rel: normalized_rel.clone(),
        read_base_dir: base.clone(),
        read_rel: normalized_rel,
        target_path,
        project_root: (root_name == "project").then_some(base),
        allow_create_parent: true,
    })
}

fn finalize_contained_agent_config_target(
    base: &Path,
    root_name: &str,
    normalized_rel: &str,
) -> Result<PathBuf, (StatusCode, &'static str, String)> {
    for comp in Path::new(normalized_rel).components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Path escapes root directory".to_string(),
            ));
        }
    }

    if let Err(msg) = ensure_no_symlink_components_under(base, normalized_rel) {
        return Err((StatusCode::BAD_REQUEST, "invalid_path", msg));
    }

    let Some(canon_base) = resolve_path_for_guard(base) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes root directory".to_string(),
        ));
    };
    let Some(resolved_target) = resolve_path_for_guard(&base.join(normalized_rel)) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes root directory".to_string(),
        ));
    };
    if !resolved_target.starts_with(&canon_base) {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes root directory".to_string(),
        ));
    }

    let target_path = if base.exists() {
        if let Err((code, msg)) = resolve_contained_path(base, normalized_rel) {
            return Err((StatusCode::BAD_REQUEST, code, msg));
        }
        base.join(normalized_rel)
    } else if SupportedProvider::by_config_root(root_name).is_some() {
        base.join(normalized_rel)
    } else {
        return Err((
            StatusCode::BAD_REQUEST,
            "folder_not_found",
            format!("Folder not found: {}", base.display()),
        ));
    };

    if is_symlink_path_flag(&target_path) {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Symlinked target file is not allowed".to_string(),
        ));
    }

    Ok(target_path)
}

fn is_home_path_blocked_by_provider_allowlist(normalized_rel: &str) -> bool {
    let rel_path = Path::new(normalized_rel);
    SupportedProvider::ALL.iter().any(|provider| {
        let desc = provider.descriptor();
        let Some(cr) = desc.config_root else {
            return false;
        };
        let Ok(sub) = rel_path.strip_prefix(cr.dir) else {
            return false;
        };
        if sub.as_os_str().is_empty() {
            return !cr.editable_files.is_empty();
        }
        let sub_str = sub.to_string_lossy().replace('\\', "/");
        !desc.allows_config_root_rel_path(&sub_str)
    })
}

fn is_symlink_path_flag(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

fn is_forbidden_read_resolved_target(resolved: &Path, data_dir: &Path) -> bool {
    let Some(canon_data) = resolve_path_for_guard(data_dir) else {
        return true;
    };
    if resolved.starts_with(&canon_data)
        && resolved != canon_data.join(AGENTFLOW_INSTRUCTIONS_FILENAME)
    {
        return true;
    }
    is_forbidden_config_relative_path(resolved)
}

fn ensure_non_symlink_dir(dir: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(format!("Refusing symlinked directory: {}", dir.display()));
        }
        if !meta.is_dir() {
            return Err(format!("Path is not a directory: {}", dir.display()));
        }
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|err| err.to_string())
}

fn read_agent_config_file_text(
    base_dir: &Path,
    normalized_rel: &str,
) -> Result<Option<LoadedConfigText>, ConfigRouteError> {
    let outcome = crate::file_viewer::read_pinned_config_file(
        base_dir,
        normalized_rel,
        MAX_AGENT_CONFIG_BYTES as u64,
    )
    .map_err(|err| (err.status, err.code, err.message))?;
    match outcome {
        crate::file_viewer::ConfigFileReadOutcome::Missing => Ok(None),
        crate::file_viewer::ConfigFileReadOutcome::File(loaded) => {
            let sha256 = sha256_lower_hex(&loaded.bytes);
            let content = String::from_utf8(loaded.bytes).map_err(|_| {
                (
                    StatusCode::BAD_REQUEST,
                    "invalid_encoding",
                    "File is not valid UTF-8".to_string(),
                )
            })?;
            Ok(Some(LoadedConfigText {
                content,
                sha256,
                snap: loaded.snap,
            }))
        }
    }
}

fn backup_agent_config_file(
    data_dir: &Path,
    resolved: &ResolvedAgentConfigTarget,
) -> Result<Option<String>, ConfigRouteError> {
    let bytes = match crate::file_viewer::read_pinned_config_file(
        &resolved.read_base_dir,
        &resolved.read_rel,
        MAX_AGENT_CONFIG_BYTES as u64,
    ) {
        Ok(crate::file_viewer::ConfigFileReadOutcome::Missing) => return Ok(None),
        Ok(crate::file_viewer::ConfigFileReadOutcome::File(loaded)) => loaded.bytes,
        Err(err) => return Err((err.status, err.code, err.message)),
    };
    let backups_parent = data_dir.join("backups");
    ensure_non_symlink_dir(&backups_parent)
        .map_err(|err| (StatusCode::BAD_REQUEST, "invalid_path", err))?;
    let backup_root = backups_parent.join("agent-config");
    ensure_non_symlink_dir(&backup_root)
        .map_err(|err| (StatusCode::BAD_REQUEST, "invalid_path", err))?;
    let stamp = Utc::now()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
        .replace([':', '.'], "-");
    let base_name = resolved
        .target_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && !s.contains(['/', '\\', '\0']))
        .unwrap_or("config");
    let mut backup_name = format!("{stamp}-{base_name}");
    if backup_root.join(&backup_name).exists() {
        backup_name = format!("{stamp}-{}-{base_name}", Uuid::new_v4());
    }
    let backup_path = backup_root.join(&backup_name);
    write_regular_file_atomic_checked(
        &backup_root,
        &backup_name,
        &backup_path,
        &bytes,
        ExpectedConfigBaseline::AnyNonSymlink,
    )
    .map_err(|err| match err {
        ConfigWriteError::Conflict(msg) => (StatusCode::CONFLICT, "file_changed", msg),
        ConfigWriteError::Forbidden(msg) => (StatusCode::FORBIDDEN, "forbidden_file", msg),
        ConfigWriteError::InvalidPath(msg) => (StatusCode::BAD_REQUEST, "invalid_path", msg),
        ConfigWriteError::Io(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_write_failed",
            msg,
        ),
    })?;
    Ok(Some(backup_path.display().to_string()))
}

fn target_mode_for_atomic_write(target: &Path) -> Result<u32, ConfigWriteError> {
    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ConfigWriteError::Forbidden(
                    "Refusing to overwrite symlinked file".to_string(),
                ));
            }
            if meta.is_dir() {
                return Err(ConfigWriteError::InvalidPath(
                    "Target path is a directory".to_string(),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(ConfigWriteError::Forbidden(
                    "Target path is not a regular file".to_string(),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                if meta.nlink() != 1 {
                    return Err(ConfigWriteError::Forbidden(
                        "Files with multiple or zero hard links are rejected".to_string(),
                    ));
                }
                Ok(meta.permissions().mode() & 0o777)
            }
            #[cfg(not(unix))]
            {
                Ok(DEFAULT_NEW_CONFIG_FILE_MODE)
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(DEFAULT_NEW_CONFIG_FILE_MODE),
        Err(err) => Err(ConfigWriteError::Io(err.to_string())),
    }
}

fn verify_expected_baseline_before_rename(
    read_base_dir: &Path,
    read_rel: &str,
    target: &Path,
    expected: &ExpectedConfigBaseline,
) -> Result<(), ConfigWriteError> {
    match expected {
        ExpectedConfigBaseline::AnyNonSymlink => {
            let _ = target_mode_for_atomic_write(target)?;
            Ok(())
        }
        ExpectedConfigBaseline::Missing => match fs::symlink_metadata(target) {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Ok(meta) if meta.file_type().is_symlink() => Err(ConfigWriteError::Forbidden(
                "Refusing to overwrite symlinked file".to_string(),
            )),
            Ok(_) => Err(ConfigWriteError::Conflict(
                "File changed on disk since it was loaded".to_string(),
            )),
            Err(err) => Err(ConfigWriteError::Io(err.to_string())),
        },
        ExpectedConfigBaseline::MatchSnapshotAndSha { snap, sha256 } => {
            let outcome = crate::file_viewer::read_pinned_config_file(
                read_base_dir,
                read_rel,
                MAX_AGENT_CONFIG_BYTES as u64,
            )
            .map_err(|err| match err.status {
                StatusCode::FORBIDDEN => ConfigWriteError::Forbidden(err.message),
                StatusCode::CONFLICT => ConfigWriteError::Conflict(err.message),
                StatusCode::BAD_REQUEST => ConfigWriteError::InvalidPath(err.message),
                _ => ConfigWriteError::Io(err.message),
            })?;
            match outcome {
                crate::file_viewer::ConfigFileReadOutcome::Missing => {
                    Err(ConfigWriteError::Conflict(
                        "File changed on disk since it was loaded".to_string(),
                    ))
                }
                crate::file_viewer::ConfigFileReadOutcome::File(current) => {
                    let current_sha = sha256_lower_hex(&current.bytes);
                    if !current.snap.same_snapshot(snap)
                        || !current_sha.eq_ignore_ascii_case(sha256)
                    {
                        Err(ConfigWriteError::Conflict(
                            "File changed on disk since it was loaded".to_string(),
                        ))
                    } else {
                        Ok(())
                    }
                }
            }
        }
    }
}

pub(super) fn write_regular_file_atomic_checked(
    read_base_dir: &Path,
    read_rel: &str,
    target: &Path,
    bytes: &[u8],
    expected: ExpectedConfigBaseline,
) -> Result<(), ConfigWriteError> {
    let parent = target.parent().ok_or_else(|| {
        ConfigWriteError::InvalidPath("Target path has no parent directory".to_string())
    })?;
    ensure_non_symlink_dir(parent).map_err(ConfigWriteError::InvalidPath)?;
    let target_mode = target_mode_for_atomic_write(target)?;
    if matches!(expected, ExpectedConfigBaseline::Missing) && fs::symlink_metadata(target).is_ok() {
        return Err(ConfigWriteError::Conflict(
            "File changed on disk since it was loaded".to_string(),
        ));
    }
    let tmp_path = parent.join(format!(
        ".af-cfg-{}-{}.tmp",
        std::process::id(),
        Uuid::new_v4()
    ));
    let write_res = (|| -> Result<(), std::io::Error> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(target_mode).custom_flags(libc::O_NOFOLLOW);
        }
        let mut f = opts.open(&tmp_path)?;
        f.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(target_mode))?;
        }
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigWriteError::Io(err.to_string()));
    }
    if let Err(err) =
        verify_expected_baseline_before_rename(read_base_dir, read_rel, target, &expected)
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigWriteError::Io(err.to_string()));
    }
    Ok(())
}

fn count_diff_lines(diff: &str) -> (u64, u64) {
    let mut additions = 0u64;
    let mut deletions = 0u64;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++ ") {
            additions += 1;
        } else if line.starts_with('-') && !line.starts_with("--- ") {
            deletions += 1;
        }
    }
    (additions, deletions)
}

fn pretty_json_with_newline(val: &Value) -> String {
    match serde_json::to_string_pretty(val) {
        Ok(s) => format!("{s}\n"),
        Err(_) => String::new(),
    }
}

static AGENT_CONFIG_MCP_LOCK: Mutex<()> = Mutex::new(());
const SHARED_MCP_PROVIDER: &str = af_protocol::providers::DEFAULT_MCP_PROVIDER_ID;
const STORED_MCP_FILE_NAME: &str = "agent-config-mcp.json";

fn validate_mcp_provider(raw: &str) -> Result<&'static str, String> {
    SupportedProvider::from_id(raw.trim())
        .map(SupportedProvider::id)
        .map_err(|_| format!("Unsupported MCP provider `{}`", raw.trim()))
}

fn validate_mcp_scope(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "user" => Ok("user"),
        "local" => Ok("local"),
        "project" => Ok("project"),
        other => Err(format!("Unsupported MCP scope `{other}`")),
    }
}

fn mcp_entry_identity(
    provider: &str,
    scope: &str,
    project_id: Option<&str>,
    name: &str,
) -> (String, String, Option<String>, String) {
    let eff_pid = if scope == "user" {
        None
    } else {
        project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    (
        provider.to_string(),
        scope.to_string(),
        eff_pid,
        name.to_string(),
    )
}

fn read_all_stored_mcp_entries(doc: &Value) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(arr) = doc.get("entries").and_then(Value::as_array) {
        for item in arr {
            let Some(provider) = item.get("provider").and_then(Value::as_str) else {
                continue;
            };
            let Some(scope) = item.get("scope").and_then(Value::as_str) else {
                continue;
            };
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(spec) = item.get("spec").filter(|v| v.is_object()) else {
                continue;
            };
            let pid = item.get("projectId").and_then(Value::as_str);
            let key = mcp_entry_identity(provider, scope, pid, name);
            if !seen.insert(key.clone()) {
                continue;
            }
            let file = item
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or(STORED_MCP_FILE_NAME);
            entries.push(json!({
                "provider": key.0,
                "scope": key.1,
                "name": key.3,
                "spec": spec,
                "file": file,
                "projectId": key.2,
            }));
        }
    }
    if let Some(servers_map) = doc.get("servers").and_then(Value::as_object) {
        let mut names: Vec<&String> = servers_map.keys().collect();
        names.sort();
        for name in names {
            let Some(spec) = servers_map.get(name).filter(|v| v.is_object()) else {
                continue;
            };
            let key = mcp_entry_identity(SHARED_MCP_PROVIDER, "user", None, name);
            if !seen.insert(key) {
                continue;
            }
            entries.push(json!({
                "provider": SHARED_MCP_PROVIDER,
                "scope": "user",
                "name": name,
                "spec": spec,
                "file": STORED_MCP_FILE_NAME,
                "projectId": Value::Null,
            }));
        }
    }
    entries
}

fn list_stored_mcp_entries(doc: &Value, project_id: Option<&str>) -> Vec<Value> {
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    read_all_stored_mcp_entries(doc)
        .into_iter()
        .filter(|entry| {
            let scope = entry.get("scope").and_then(Value::as_str).unwrap_or("user");
            if scope == "user" {
                return true;
            }
            let entry_pid = entry.get("projectId").and_then(Value::as_str);
            clean_pid.is_some() && entry_pid == clean_pid
        })
        .collect()
}

fn normalize_mcp_doc_root(old_val: &Value) -> Value {
    let mut next_val = if old_val.is_object() {
        old_val.clone()
    } else {
        json!({ "servers": {}, "entries": [] })
    };
    if let Some(obj) = next_val.as_object_mut() {
        if !obj.get("servers").is_some_and(Value::is_object) {
            obj.insert("servers".to_string(), json!({}));
        }
        if !obj.get("entries").is_some_and(Value::is_array) {
            obj.insert("entries".to_string(), json!([]));
        }
    }
    next_val
}

fn stored_mcp_slot_identity(slot: &Value) -> (String, String, Option<String>, String) {
    mcp_entry_identity(
        slot.get("provider").and_then(Value::as_str).unwrap_or(""),
        slot.get("scope").and_then(Value::as_str).unwrap_or(""),
        slot.get("projectId").and_then(Value::as_str),
        slot.get("name").and_then(Value::as_str).unwrap_or(""),
    )
}

fn edit_stored_mcp_entries(
    old_val: &Value,
    key: &(String, String, Option<String>, String),
    edit: impl FnOnce(&mut Vec<Value>),
) -> Value {
    let mut next_val = normalize_mcp_doc_root(old_val);
    let (provider, scope, _, name) = key;
    let shared = next_val
        .get_mut("servers")
        .and_then(Value::as_object_mut)
        .filter(|_| scope == "user")
        .and_then(|servers| servers.remove(name));
    if let Some(entries) = next_val.get_mut("entries").and_then(Value::as_array_mut) {
        edit(entries);
        if let Some(spec) = shared.filter(Value::is_object) {
            let copies: Vec<Value> = SupportedProvider::ALL
                .map(|other| mcp_entry_identity(other.id(), scope, None, name))
                .into_iter()
                .filter(|slot| {
                    slot.0 != *provider
                        && !entries.iter().any(|e| stored_mcp_slot_identity(e) == *slot)
                })
                .map(|slot| {
                    json!({
                        "provider": slot.0,
                        "scope": slot.1,
                        "name": slot.3,
                        "spec": spec,
                        "file": STORED_MCP_FILE_NAME,
                        "projectId": Value::Null,
                    })
                })
                .collect();
            entries.splice(0..0, copies);
        }
    }
    next_val
}

fn apply_scoped_mcp_upsert(
    old_val: &Value,
    body: &Value,
) -> Result<(Value, Option<String>), String> {
    let Some(body_obj) = body.as_object() else {
        return Err("Expected a JSON object for MCP upsert request".to_string());
    };
    let provider = validate_mcp_provider(
        body_obj
            .get("provider")
            .and_then(Value::as_str)
            .ok_or_else(|| "Field `provider` is required".to_string())?,
    )?;
    let scope = validate_mcp_scope(
        body_obj
            .get("scope")
            .and_then(Value::as_str)
            .ok_or_else(|| "Field `scope` is required".to_string())?,
    )?;
    let name = body_obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Field `name` must be non-empty".to_string())?;
    let spec = body_obj
        .get("spec")
        .filter(|v| v.is_object())
        .ok_or_else(|| "Field `spec` must be a JSON object".to_string())?;
    let raw_pid = body_obj
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if scope != "user" && raw_pid.is_none() {
        return Err("Field `projectId` is required for local and project scopes".to_string());
    }
    let key = mcp_entry_identity(provider, scope, raw_pid, name);
    let new_entry = json!({
        "provider": key.0,
        "scope": key.1,
        "name": key.3,
        "spec": spec,
        "file": STORED_MCP_FILE_NAME,
        "projectId": key.2,
    });
    let next_val = edit_stored_mcp_entries(old_val, &key, |entries| {
        match entries
            .iter_mut()
            .find(|slot| stored_mcp_slot_identity(slot) == key)
        {
            Some(slot) => *slot = new_entry,
            None => entries.push(new_entry),
        }
    });
    Ok((next_val, key.2))
}

fn apply_scoped_mcp_remove(
    old_val: &Value,
    provider_raw: &str,
    scope_raw: &str,
    project_id: Option<&str>,
    name: &str,
) -> Result<Value, String> {
    let provider = validate_mcp_provider(provider_raw)?;
    let scope = validate_mcp_scope(scope_raw)?;
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    if scope != "user" && clean_pid.is_none() {
        return Err("Field `projectId` is required for local and project scopes".to_string());
    }
    let key = mcp_entry_identity(provider, scope, clean_pid, name);
    Ok(edit_stored_mcp_entries(old_val, &key, |entries| {
        entries.retain(|slot| stored_mcp_slot_identity(slot) != key);
    }))
}

fn read_stored_mcp_json(store_path: &Path) -> Result<(bool, Value), ConfigRouteError> {
    let Some(parent) = store_path.parent() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Stored MCP path has no parent directory".to_string(),
        ));
    };
    let Some(file_name) = store_path.file_name().and_then(|s| s.to_str()) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Stored MCP path has invalid filename".to_string(),
        ));
    };
    match read_agent_config_file_text(parent, file_name)? {
        None => Ok((false, json!({ "servers": {} }))),
        Some(loaded) => {
            let val: Value = serde_json::from_str(&loaded.content).map_err(|err| {
                (
                    StatusCode::BAD_REQUEST,
                    "invalid_stored_mcp_json",
                    format!("Stored agent-config-mcp.json is invalid JSON: {err}"),
                )
            })?;
            Ok((true, val))
        }
    }
}

fn build_mcp_diff_candidate(old_val: &Value, body: &Value) -> Result<Value, String> {
    let Some(body_obj) = body.as_object() else {
        return Err("Expected a JSON object for MCP diff request".to_string());
    };
    if body_obj.contains_key("servers") {
        let Some(servers) = body_obj.get("servers") else {
            return Err("Missing `servers` field".to_string());
        };
        if !servers.is_object() {
            return Err("Field `servers` must be a JSON object".to_string());
        }
        return Ok(body.clone());
    }
    let text = |field: &str| {
        body_obj
            .get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let Some(name) = text("name") else {
        return Err(
            "Expected `servers` object or non-empty `name` in MCP diff request".to_string(),
        );
    };
    let Some(spec) = body_obj.get("spec").filter(|spec| !spec.is_null()) else {
        if let Some(field) = ["provider", "scope"].into_iter().find(|field| {
            body_obj
                .get(*field)
                .is_some_and(|value| !value.is_null() && !value.is_string())
        }) {
            return Err(format!("Field `{field}` must be a string"));
        }
        return apply_scoped_mcp_remove(
            old_val,
            text("provider").unwrap_or(SHARED_MCP_PROVIDER),
            text("scope").unwrap_or("user"),
            text("projectId"),
            name,
        );
    };
    if body_obj.contains_key("provider") && body_obj.contains_key("scope") {
        return apply_scoped_mcp_upsert(old_val, body).map(|(next, _)| next);
    }
    if !spec.is_object() {
        return Err("Field `spec` must be a JSON object".to_string());
    }
    let mut next_val = old_val.clone();
    if !next_val.is_object() {
        next_val = json!({ "servers": {} });
    }
    let root_obj = next_val
        .as_object_mut()
        .ok_or_else(|| "MCP config root must be an object".to_string())?;
    if !root_obj.get("servers").is_some_and(Value::is_object) {
        root_obj.insert("servers".to_string(), json!({}));
    }
    let servers_map = root_obj
        .get_mut("servers")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "MCP servers map must be an object".to_string())?;
    servers_map.insert(name.to_string(), spec.clone());
    Ok(next_val)
}

fn find_stored_mcp_spec(
    stored: &Value,
    body_obj: &serde_json::Map<String, Value>,
    srv_name: &str,
) -> Option<Value> {
    if let (Some(provider_raw), Some(scope_raw)) = (
        body_obj.get("provider").and_then(Value::as_str),
        body_obj.get("scope").and_then(Value::as_str),
    ) {
        let provider = validate_mcp_provider(provider_raw).ok()?;
        let scope = validate_mcp_scope(scope_raw).ok()?;
        let pid = body_obj.get("projectId").and_then(Value::as_str);
        let key = mcp_entry_identity(provider, scope, pid, srv_name);
        for entry in read_all_stored_mcp_entries(stored) {
            let entry_key = mcp_entry_identity(
                entry.get("provider").and_then(Value::as_str).unwrap_or(""),
                entry.get("scope").and_then(Value::as_str).unwrap_or(""),
                entry.get("projectId").and_then(Value::as_str),
                entry.get("name").and_then(Value::as_str).unwrap_or(""),
            );
            if entry_key == key {
                return entry.get("spec").cloned();
            }
        }
        return None;
    }
    if let Some(found) = stored
        .get("servers")
        .and_then(Value::as_object)
        .and_then(|map| map.get(srv_name))
        .cloned()
    {
        return Some(found);
    }
    read_all_stored_mcp_entries(stored)
        .into_iter()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(srv_name))
        .and_then(|entry| entry.get("spec").cloned())
}

fn handle_mcp_config_test(
    store_path: &Path,
    body: &Value,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let Some(body_obj) = body.as_object() else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object for MCP test request",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let name = body_obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let inline_spec = if let Some(spec) = body_obj.get("spec") {
        if !spec.is_object() {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Field `spec` must be a JSON object",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Some(spec.clone())
    } else if body_obj.contains_key("command")
        || body_obj.contains_key("url")
        || body_obj.contains_key("type")
        || body_obj.contains_key("transport")
    {
        Some(body.clone())
    } else {
        None
    };

    let spec_val = match inline_spec {
        Some(spec) => spec,
        None => {
            let Some(srv_name) = name else {
                return json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": false,
                        "valid": false,
                        "durationMs": 0,
                        "stage": "config_validation",
                        "error": "Missing MCP server `name` or `spec`",
                        "errors": ["Missing MCP server `name` or `spec`"],
                        "timedOut": false,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            let (_, stored) = match read_stored_mcp_json(store_path) {
                Ok(res) => res,
                Err((status, code, msg)) => {
                    return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
                }
            };
            let Some(found) = find_stored_mcp_spec(&stored, body_obj, srv_name) else {
                return json_error_opts(
                    StatusCode::NOT_FOUND,
                    "server_not_found",
                    &format!("No MCP server named `{srv_name}`"),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            found
        }
    };

    let (transport, errors) = validate_mcp_server_spec(&spec_val);
    if errors.is_empty() {
        json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "valid": true,
                "durationMs": 0,
                "transport": transport,
                "server": {
                    "name": name.unwrap_or("mcp-server"),
                    "version": "config-valid",
                    "title": Value::Null,
                },
                "protocolVersion": Value::Null,
                "toolCount": 0,
                "morePages": false,
                "tools": [],
                "errors": [],
            }),
            ctx.csp_host,
            ctx.skip_csp,
        )
    } else {
        let first_error = errors
            .first()
            .cloned()
            .unwrap_or_else(|| "Invalid MCP configuration".to_string());
        json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": false,
                "valid": false,
                "durationMs": 0,
                "transport": transport,
                "stage": "config_validation",
                "error": first_error,
                "errors": errors,
                "timedOut": false,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        )
    }
}

fn validate_mcp_server_spec(spec: &Value) -> (String, Vec<String>) {
    let mut errors = Vec::new();
    let Some(obj) = spec.as_object() else {
        errors.push("MCP server spec must be a JSON object".to_string());
        return ("unknown".to_string(), errors);
    };

    if let Some(enabled) = obj.get("enabled")
        && !enabled.is_null()
        && !enabled.is_boolean()
    {
        errors.push("Field `enabled` must be a boolean".to_string());
    }

    let raw_transport = obj
        .get("type")
        .or_else(|| obj.get("transport"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());

    let effective_transport = match raw_transport.as_deref() {
        Some(t) => t.to_string(),
        None => {
            if obj
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            {
                "http".to_string()
            } else if obj
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            {
                "stdio".to_string()
            } else {
                errors.push("Missing `type`/`transport`, `command`, or `url`".to_string());
                return ("unknown".to_string(), errors);
            }
        }
    };

    match effective_transport.as_str() {
        "stdio" => {
            match obj.get("command").and_then(Value::as_str) {
                Some(cmd) if !cmd.trim().is_empty() => {
                    if cmd.contains('\0') || cmd.contains('\r') || cmd.contains('\n') {
                        errors.push("`command` contains invalid control characters".to_string());
                    }
                }
                _ => errors.push("stdio MCP server requires a non-empty `command`".to_string()),
            }
            if let Some(args_val) = obj.get("args")
                && !args_val.is_null()
            {
                match args_val.as_array() {
                    Some(arr) => {
                        for (idx, item) in arr.iter().enumerate() {
                            match item.as_str() {
                                Some(s) if !s.contains('\0') => {}
                                Some(_) => {
                                    errors.push(format!("`args[{idx}]` contains a NUL byte"))
                                }
                                None => errors.push(format!("`args[{idx}]` must be a string")),
                            }
                        }
                    }
                    None => errors.push("Field `args` must be an array of strings".to_string()),
                }
            }
            if let Some(env_val) = obj.get("env")
                && !env_val.is_null()
            {
                match env_val.as_object() {
                    Some(map) => {
                        for (k, v) in map {
                            if k.is_empty() || k.contains('\0') || k.contains('=') {
                                errors.push(format!("Invalid `env` variable name `{k}`"));
                            }
                            match v.as_str() {
                                Some(s) if !s.contains('\0') => {}
                                Some(_) => errors.push(format!("`env.{k}` contains a NUL byte")),
                                None => errors.push(format!("`env.{k}` must be a string")),
                            }
                        }
                    }
                    None => errors.push("Field `env` must be a string map".to_string()),
                }
            }
            if let Some(cwd_val) = obj.get("cwd")
                && !cwd_val.is_null()
            {
                match cwd_val.as_str() {
                    Some(s)
                        if !s.trim().is_empty()
                            && !s.contains('\0')
                            && !s.contains('\r')
                            && !s.contains('\n') => {}
                    _ => {
                        errors.push("Field `cwd` must be a valid non-empty path string".to_string())
                    }
                }
            }
        }
        "http" | "https" | "sse" | "streamable-http" | "streamable_http" => {
            match obj.get("url").and_then(Value::as_str) {
                Some(raw_url) if !raw_url.trim().is_empty() => {
                    let trimmed = raw_url.trim();
                    if trimmed.contains('\0') || trimmed.contains('\r') || trimmed.contains('\n') {
                        errors.push("`url` contains invalid control characters".to_string());
                    } else {
                        match Url::parse(trimmed) {
                            Ok(parsed) => {
                                if !matches!(parsed.scheme(), "http" | "https") {
                                    errors.push(
                                        "MCP `url` scheme must be `http` or `https`".to_string(),
                                    );
                                }
                                if parsed.host_str().is_none_or(str::is_empty) {
                                    errors.push("MCP `url` must include a host".to_string());
                                }
                            }
                            Err(err) => {
                                errors.push(format!("Invalid MCP `url`: {err}"));
                            }
                        }
                    }
                }
                _ => errors.push(format!(
                    "{effective_transport} MCP server requires a non-empty `url`"
                )),
            }
            if let Some(headers_val) = obj.get("headers")
                && !headers_val.is_null()
            {
                match headers_val.as_object() {
                    Some(map) => {
                        for (k, v) in map {
                            if k.trim().is_empty()
                                || k.contains('\0')
                                || k.contains('\r')
                                || k.contains('\n')
                                || k.contains(':')
                            {
                                errors.push(format!("Invalid HTTP header name `{k}`"));
                            }
                            match v.as_str() {
                                Some(s)
                                    if !s.contains('\0')
                                        && !s.contains('\r')
                                        && !s.contains('\n') => {}
                                Some(_) => errors.push(format!(
                                    "Header `{k}` value contains invalid control characters"
                                )),
                                None => errors.push(format!("Header `{k}` value must be a string")),
                            }
                        }
                    }
                    None => errors.push("Field `headers` must be a string map".to_string()),
                }
            }
        }
        other => {
            errors.push(format!("Unsupported MCP transport `{other}`"));
        }
    }

    (effective_transport, errors)
}

async fn handle_mcp_marketplace(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/mcp-marketplace/catalog" && *method == Method::GET {
        let payload = build_mcp_marketplace_catalog_response(&ctx.state.mcp_remote_catalog);
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/mcp-marketplace/refresh-remote" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let allowed_hosts = match af_desk_db::read_mcp_remote_registry_hosts(ctx.data_dir) {
            Ok(hosts) => hosts,
            Err(err) => {
                let message = match err {
                    af_desk_db::DbError::InvalidInput { .. } => {
                        "The saved allowed host list (mcp.remoteRegistryHosts) could not be read, so no remote catalog was fetched. Save the list again in settings."
                    }
                    _ => {
                        "The settings file (settings.json) could not be read, so the allowed host list (mcp.remoteRegistryHosts) is unknown and no remote catalog was fetched. Repair the settings file, then try again."
                    }
                };
                return Some(json_error_opts(
                    StatusCode::CONFLICT,
                    "remote_registry_hosts_unreadable",
                    message,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        return Some(
            match crate::mcp_marketplace_runtime::refresh_remote_catalog(
                &ctx.state.mcp_remote_catalog,
                &body,
                &allowed_hosts,
            )
            .await
            {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err((code_num, code, msg)) => {
                    let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                    json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp)
                }
            },
        );
    }

    if path == "/mcp-marketplace/installs" && *method == Method::GET {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let res = run_db(ctx.db, move |db| {
            let mut installs = db.list_mcp_installs()?;
            if scope.is_restricted() {
                let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                for install in &mut installs {
                    if let Some(bots) = install
                        .get_mut("targetBotIds")
                        .and_then(Value::as_array_mut)
                    {
                        bots.retain(|bot| {
                            bot.as_str().is_some_and(|bot_id| {
                                crate::mobile_project_scope::bot_in_scope(
                                    db, &aliases, &scope, bot_id,
                                )
                                .unwrap_or(false)
                            })
                        });
                    }
                }
            }
            Ok(installs)
        })
        .await;
        return Some(match res {
            Ok(mut installs) => {
                let vault_ref = ctx.server_state.as_ref().map(|s| s.vault.as_ref());
                for install in &mut installs {
                    crate::mcp_marketplace_runtime::enrich_install_view(install, vault_ref);
                }
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "installs": installs }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/mcp-marketplace/install" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let is_intent_install = body
            .get("intentId")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let has_oauth_payload = body.get("oauth").is_some_and(|v| !v.is_null());
        if (!is_intent_install || has_oauth_payload)
            && (!matches!(ctx.ingress_mode, IngressMode::Local)
                || !crate::lsp_manager::install::is_local_desktop_owner_actor(ctx.actor))
        {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "local_confirmation_required",
                "Nara에 직접 추가하거나 OAuth 자격 증명을 포함하는 MCP 서버는 로컬 소유자 세션에서만 등록할 수 있습니다.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let _install_guard = ctx.state.mcp_install_lock.lock().await;
        let mut sanitized_body = body;
        if let Some(obj) = sanitized_body.as_object_mut() {
            obj.remove("ownerConfirmed");
            obj.remove("vaultRefs");
        }
        let local_owner_confirmed = !is_intent_install
            && matches!(ctx.ingress_mode, IngressMode::Local)
            && crate::lsp_manager::install::is_local_desktop_owner_actor(ctx.actor)
            && sanitized_body
                .get("confirmedByOwner")
                .and_then(Value::as_bool)
                == Some(true);
        let vault_ref = ctx.server_state.as_ref().map(|s| s.vault.as_ref());
        let (mut upsert_payload, vault_warnings) =
            match crate::mcp_marketplace_runtime::prepare_install_payload(
                &sanitized_body,
                &ctx.state.mcp_install_intents,
                vault_ref,
            ) {
                Ok(pair) => pair,
                Err((code_num, code, msg)) => {
                    let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                    return Some(json_error_opts(
                        status,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
        if let Some(obj) = upsert_payload.as_object_mut() {
            obj.insert(
                "ownerConfirmed".to_string(),
                Value::Bool(is_intent_install || local_owner_confirmed),
            );
        }
        let staged_vault_refs = upsert_payload.get("vaultRefs").cloned();
        let res = run_db(ctx.db, move |db| db.upsert_mcp_install(&upsert_payload)).await;
        return Some(match res {
            Ok(mut upserted) => {
                let owner_prefix = upserted
                    .install
                    .get("installId")
                    .and_then(Value::as_str)
                    .filter(|s| crate::mcp_marketplace_runtime::is_valid_mcp_id(s))
                    .map(|s| format!("mcp.{s}."));
                crate::mcp_marketplace_runtime::cleanup_orphan_vault_keys(
                    owner_prefix.as_deref(),
                    &upserted.orphan_vault_keys,
                    vault_ref,
                );
                crate::mcp_marketplace_runtime::enrich_install_view(
                    &mut upserted.install,
                    vault_ref,
                );
                let mut payload = json!({ "install": upserted.install });
                if !vault_warnings.is_empty()
                    && let Some(obj) = payload.as_object_mut()
                {
                    obj.insert("vaultWarnings".to_string(), json!(vault_warnings));
                }
                json_response_opts(StatusCode::CREATED, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => {
                crate::mcp_marketplace_runtime::rollback_vault_refs(
                    staged_vault_refs.as_ref(),
                    vault_ref,
                );
                db_error_response(err, &b1)
            }
        });
    }

    if path == "/mcp-marketplace/preview" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let catalog = effective_mcp_marketplace_catalog(&ctx.state.mcp_remote_catalog);
        let host_kind = detect_mcp_marketplace_host_kind();
        return Some(
            match crate::mcp_marketplace_runtime::build_preview(
                &catalog,
                &body,
                host_kind,
                &ctx.state.mcp_install_intents,
            ) {
                Ok(preview) => {
                    json_response_opts(StatusCode::OK, &preview, ctx.csp_host, ctx.skip_csp)
                }
                Err((code_num, code, msg)) => {
                    let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                    json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp)
                }
            },
        );
    }

    if path == "/mcp-marketplace/preview-test" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let has_custom_spec = body.get("spec").is_some_and(|v| !v.is_null());
        if has_custom_spec
            && (!matches!(ctx.ingress_mode, IngressMode::Local)
                || !crate::lsp_manager::install::is_local_desktop_owner_actor(ctx.actor))
        {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "local_confirmation_required",
                "Nara에 직접 추가하는 MCP 서버는 로컬 소유자 세션에서만 시험할 수 있습니다.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let catalog = effective_mcp_marketplace_catalog(&ctx.state.mcp_remote_catalog);
        return Some(
            match crate::mcp_marketplace_runtime::run_preview_test(&catalog, &body).await {
                Ok(result) => {
                    json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
                }
                Err((code_num, code, msg)) => {
                    let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                    json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp)
                }
            },
        );
    }

    if let Some(rest) = path.strip_prefix("/mcp-marketplace/installs/") {
        if let Some(id) = rest.strip_suffix("/oauth/token")
            && matches!(*method, Method::PUT | Method::POST)
        {
            if !matches!(ctx.ingress_mode, IngressMode::Local)
                || !crate::lsp_manager::install::is_local_desktop_owner_actor(ctx.actor)
            {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "local_confirmation_required",
                    "원격 MCP OAuth 자격 증명은 로컬 소유자 세션에서만 저장할 수 있습니다.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if id.is_empty() || id.contains('/') {
                return None;
            }
            let body = match parse_json_body(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if body.get("confirmedByOwner").and_then(Value::as_bool) != Some(true) {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "owner_confirmation_required",
                    "원격 MCP OAuth 자격 증명을 저장하려면 소유자 확인(confirmedByOwner: true)이 필요합니다.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let _install_guard = ctx.state.mcp_install_lock.lock().await;
            let iid = id.to_string();
            let existing = match run_db(ctx.db, move |db| db.get_mcp_install(&iid)).await {
                Ok(v) => v,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let transport = existing
                .get("transport")
                .and_then(Value::as_str)
                .unwrap_or("stdio");
            if transport == "stdio" {
                let (code_num, code, msg) =
                    crate::mcp_marketplace_runtime::McpOAuthError::TransportMismatch
                        .into_route_err();
                let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                return Some(json_error_opts(
                    status,
                    code,
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Err((code_num, code, msg)) =
                crate::mcp_marketplace_runtime::check_oauth_is_only_authorization(&existing)
            {
                let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                return Some(json_error_opts(
                    status,
                    code,
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let persistence_mode = match body.get("rememberSecrets").and_then(Value::as_bool) {
                Some(true) => crate::vault::PersistenceMode::Remember,
                _ => crate::vault::PersistenceMode::MemoryOnly,
            };
            let vault_ref = ctx.server_state.as_ref().map(|s| s.vault.as_ref());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let oauth_input = body.get("oauth").filter(|v| v.is_object()).unwrap_or(&body);
            let bundle =
                match crate::mcp_marketplace_runtime::parse_mcp_oauth_bundle(oauth_input, now) {
                    Ok(b) => b,
                    Err(err) => {
                        let (code_num, code, msg) = err.into_route_err();
                        let status =
                            StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
            if persistence_mode == crate::vault::PersistenceMode::Remember
                && let Some(vault) = vault_ref
                && let Err(e) = vault.check_remember_available()
            {
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "vault_write_failed",
                    &e.to_string(),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let (oauth_key, warn) =
                match crate::mcp_marketplace_runtime::store_mcp_oauth_bundle_in_vault(
                    id,
                    &bundle,
                    persistence_mode,
                    vault_ref,
                ) {
                    Ok(pair) => pair,
                    Err((code_num, code, msg)) => {
                        let status =
                            StatusCode::from_u16(code_num).unwrap_or(StatusCode::BAD_REQUEST);
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
            let staged_ref = format!("vault:{oauth_key}");
            let iid_save = id.to_string();
            let staged_ref_save = staged_ref.clone();
            let save_res = run_db(ctx.db, move |db| {
                db.replace_mcp_install_vault_ref(
                    &iid_save,
                    crate::mcp_marketplace_runtime::MCP_OAUTH_VAULT_REF_KEY,
                    &staged_ref_save,
                )
            })
            .await;
            return Some(match save_res {
                Ok(mut upserted) => {
                    let owner_prefix = crate::mcp_marketplace_runtime::is_valid_mcp_id(id)
                        .then(|| format!("mcp.{id}."));
                    crate::mcp_marketplace_runtime::cleanup_orphan_vault_keys(
                        owner_prefix.as_deref(),
                        &upserted.orphan_vault_keys,
                        vault_ref,
                    );
                    crate::mcp_marketplace_runtime::enrich_install_view(
                        &mut upserted.install,
                        vault_ref,
                    );
                    let oauth_meta = upserted
                        .install
                        .get("oauth")
                        .cloned()
                        .unwrap_or(Value::Null);
                    let mut payload = json!({
                        "install": upserted.install,
                        "oauth": oauth_meta,
                    });
                    if let Some(w) = warn
                        && let Some(obj) = payload.as_object_mut()
                    {
                        obj.insert("vaultWarnings".to_string(), json!([w]));
                    }
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => {
                    let rollback_map = json!({
                        crate::mcp_marketplace_runtime::MCP_OAUTH_VAULT_REF_KEY: staged_ref,
                    });
                    crate::mcp_marketplace_runtime::rollback_vault_refs(
                        Some(&rollback_map),
                        vault_ref,
                    );
                    db_error_response(err, &b1)
                }
            });
        }
        if let Some(id) = rest.strip_suffix("/oauth/refresh")
            && *method == Method::POST
        {
            if id.is_empty() || id.contains('/') {
                return None;
            }
            let iid = id.to_string();
            let existing = match run_db(ctx.db, move |db| db.get_mcp_install(&iid)).await {
                Ok(v) => v,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let vault_arc = ctx.server_state.as_ref().map(|s| Arc::clone(&s.vault));
            let vault_ref = vault_arc.as_deref();
            return Some(
                match crate::mcp_marketplace_runtime::refresh_install_oauth_token_arc(
                    &existing,
                    vault_arc.clone(),
                    true,
                )
                .await
                {
                    Ok((_, refreshed)) => {
                        let mut install = existing;
                        crate::mcp_marketplace_runtime::enrich_install_view(
                            &mut install,
                            vault_ref,
                        );
                        let oauth_meta = install.get("oauth").cloned().unwrap_or(Value::Null);
                        json_response_opts(
                            StatusCode::OK,
                            &json!({
                                "install": install,
                                "oauth": oauth_meta,
                                "refreshed": refreshed,
                            }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => {
                        let (code_num, code, msg) = err.into_route_err();
                        let status = StatusCode::from_u16(code_num).unwrap_or(StatusCode::CONFLICT);
                        json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp)
                    }
                },
            );
        }
        if let Some(id) = rest.strip_suffix("/test")
            && *method == Method::POST
        {
            let iid = id.to_string();
            let res = run_db(ctx.db, move |db| db.get_mcp_install_with_snapshot(&iid)).await;
            return Some(match res {
                Ok((install, cas_snapshot)) => {
                    let vault_arc = ctx.server_state.as_ref().map(|s| Arc::clone(&s.vault));
                    let vault_ref = vault_arc.as_deref();
                    let outcome = crate::mcp_marketplace_runtime::run_installed_test_arc(
                        &install,
                        vault_arc.clone(),
                    )
                    .await;
                    let iid_save = id.to_string();
                    let ok_flag = outcome.ok;
                    let err_opt = outcome.error.clone();
                    let sha_opt = outcome.tool_manifest_sha256.clone();
                    let tools_vec = outcome.discovered_tools.clone();
                    let save_res = run_db(ctx.db, move |db| {
                        db.record_mcp_install_test_result(
                            &iid_save,
                            ok_flag,
                            err_opt.as_deref(),
                            sha_opt.as_deref(),
                            &tools_vec,
                            &cas_snapshot,
                        )
                    })
                    .await;
                    match save_res {
                        Ok(Some(mut updated_install)) => {
                            crate::mcp_marketplace_runtime::enrich_install_view(
                                &mut updated_install,
                                vault_ref,
                            );
                            json_response_opts(
                                StatusCode::OK,
                                &json!({
                                    "install": updated_install,
                                    "result": outcome.result_json,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Ok(None) => json_error_opts(
                            StatusCode::CONFLICT,
                            "mcp_install_changed",
                            "시험 중 MCP 설정이 바뀌어 이전 시험 결과를 저장하지 않았습니다.",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                        Err(err) => db_error_response(err, &b1),
                    }
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !rest.is_empty() && !rest.contains('/') {
            let iid = rest.to_string();
            return match *method {
                Method::PATCH => {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let patch_payload =
                        match crate::mcp_marketplace_runtime::prepare_install_patch_payload(&body) {
                            Ok(v) => v,
                            Err((code_num, code, msg)) => {
                                let status = StatusCode::from_u16(code_num)
                                    .unwrap_or(StatusCode::BAD_REQUEST);
                                return Some(json_error_opts(
                                    status,
                                    code,
                                    &msg,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                ));
                            }
                        };
                    let res = run_db(ctx.db, move |db| {
                        db.update_mcp_install(&iid, &patch_payload)
                    })
                    .await;
                    Some(match res {
                        Ok(mut updated) => {
                            let vault_ref = ctx.server_state.as_ref().map(|s| s.vault.as_ref());
                            crate::mcp_marketplace_runtime::enrich_install_view(
                                &mut updated,
                                vault_ref,
                            );
                            json_response_opts(
                                StatusCode::OK,
                                &json!({ "install": updated }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Err(err) => db_error_response(err, &b1),
                    })
                }
                Method::DELETE => {
                    let _install_guard = ctx.state.mcp_install_lock.lock().await;
                    let iid_fetch = iid.clone();
                    let existing = run_db(ctx.db, move |db| db.get_mcp_install(&iid_fetch))
                        .await
                        .ok();
                    let res = run_db(ctx.db, move |db| db.delete_mcp_install(&iid)).await;
                    Some(match res {
                        Ok(()) => {
                            if let Some(inst) = existing {
                                let vault_ref = ctx.server_state.as_ref().map(|s| s.vault.as_ref());
                                crate::mcp_marketplace_runtime::cleanup_install_vault_secrets(
                                    &inst, vault_ref,
                                );
                            }
                            json_response_opts(
                                StatusCode::OK,
                                &json!({ "ok": true }),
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
    }

    None
}

const PAIR_URI_VERSION: &str = "0.1.0";

struct PairLink {
    pair_uri: String,
    verification_code: String,
}

fn build_pair_link(base_url: &str, issued: &IssuedPairCode) -> Result<PairLink, ()> {
    let mut uri = Url::parse("agentflow://pair").map_err(|_| ())?;
    uri.query_pairs_mut()
        .append_pair("host", base_url)
        .append_pair("code", &issued.code)
        .append_pair("env", &issued.environment_id)
        .append_pair("version", PAIR_URI_VERSION)
        .append_pair("scope", &issued.scope)
        .append_pair("expiresAt", &issued.expires_at_ms.to_string());
    Ok(PairLink {
        pair_uri: uri.to_string(),
        verification_code: pair_verification_code(
            &issued.code,
            base_url,
            &issued.environment_id,
            &issued.scope,
        ),
    })
}

fn pair_issuance_body(base_url: &str, issued: &IssuedPairCode, extra: Value) -> Result<Value, ()> {
    let link = build_pair_link(base_url, issued)?;
    let mut body = serde_json::Map::new();
    body.insert("pairUri".to_string(), json!(link.pair_uri));
    body.insert(
        "verificationCode".to_string(),
        json!(link.verification_code),
    );
    body.insert(
        "verificationVersion".to_string(),
        json!(PAIR_VERIFICATION_VERSION),
    );
    body.insert("code".to_string(), json!(issued.code));
    body.insert("host".to_string(), json!(issued.bound_host));
    body.insert("scope".to_string(), json!(issued.scope));
    body.insert("expiresAt".to_string(), json!(issued.expires_at));
    body.insert("environmentId".to_string(), json!(issued.environment_id));
    if let Some(ref nid) = issued.node_id {
        body.insert("nodeId".to_string(), json!(nid));
        body.insert("projectIds".to_string(), json!(issued.allowed_project_ids));
        body.insert("platforms".to_string(), json!(issued.allowed_platforms));
    }
    if let Value::Object(fields) = extra {
        body.extend(fields);
    }
    Ok(Value::Object(body))
}

fn pair_issuance_response(
    base_url: &str,
    issued: &IssuedPairCode,
    extra: Value,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match pair_issuance_body(base_url, issued, extra) {
        Ok(body) => json_response_opts(StatusCode::OK, &body, ctx.csp_host, ctx.skip_csp),
        Err(()) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Failed to construct pairing URI",
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn build_afdesk_qr_uri(
    base_url: &str,
    code: &str,
    env_id: &str,
    scope: &str,
) -> Result<String, ()> {
    let mut uri = Url::parse("afdesk-pair://v1").map_err(|_| ())?;
    {
        let mut pairs = uri.query_pairs_mut();
        pairs
            .append_pair("url", base_url)
            .append_pair("code", code)
            .append_pair("env", env_id)
            .append_pair("scope", scope);
    }
    Ok(uri.to_string())
}

fn parse_scope_str(
    scope_opt: Option<String>,
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    match scope_opt {
        Some(s) if is_valid_pair_scope(&s) => Ok(s),
        Some(_) => Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "Scope must be mobile:standard, mobile:readonly, or qa:node",
            ctx.csp_host,
            ctx.skip_csp,
        ))),
        None => Ok(SCOPE_MOBILE_STANDARD.to_string()),
    }
}

fn parse_optional_node_id(
    raw_opt: Option<String>,
    ctx: &Batch2Context<'_>,
) -> Result<Option<String>, Box<Response<Full<Bytes>>>> {
    let Some(raw) = raw_opt else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 128
        || trimmed == "."
        || trimmed == ".."
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_node_id",
            "QA nodeId contains invalid characters.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn parse_optional_string_list(
    raw: Option<&Value>,
    ctx: &Batch2Context<'_>,
) -> Result<Option<Vec<String>>, Box<Response<Full<Bytes>>>> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(arr) = val.as_array() else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected an array of strings.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected non-empty string items.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if !out.iter().any(|existing| existing == s) {
            out.push(s.to_string());
        }
    }
    Ok(Some(out))
}

fn parse_optional_qa_platforms(
    raw: Option<&Value>,
    ctx: &Batch2Context<'_>,
) -> Result<Option<Vec<String>>, Box<Response<Full<Bytes>>>> {
    let Some(list) = parse_optional_string_list(raw, ctx)? else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for item in list {
        if !matches!(item.as_str(), "android" | "ios") {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "QA platform must be android or ios.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        out.push(item);
    }
    out.sort();
    Ok(Some(out))
}

async fn handle_tailscale_status(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let paired_count = ctx.state.mobile_session_count();
    let mut status = manager.status(paired_count, false).await;
    if status
        .last_error
        .as_ref()
        .is_some_and(|e| e.code == "tailscale_funnel_enabled")
    {
        ctx.state.revoke_non_loopback_pair_codes();
    }
    if status.enabled
        && matches!(
            status.state,
            "serve_ready" | "paired_active" | "pairing_open"
        )
        && let Some(expected_host) = status.host.as_deref()
    {
        let active_list = ctx.state.active_pair_codes_for_host(expected_host);
        if !active_list.is_empty() {
            status.state = "pairing_open";
        }
        if !is_remote_network_caller(ctx) {
            let mapped: Vec<crate::tailscale_serve::TailscaleActivePairing> = active_list
                .into_iter()
                .map(|active| crate::tailscale_serve::TailscaleActivePairing {
                    pair_id: active.pair_id,
                    scope: active.scope,
                    expires_at: active.expires_at,
                })
                .collect();
            status.active_pairing = mapped.first().cloned();
            status.active_pairings = Some(mapped);
        }
    }
    json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
}

async fn handle_tailscale_probe(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let probe = manager.probe().await;
    json_response_opts(StatusCode::OK, &probe, ctx.csp_host, ctx.skip_csp)
}

async fn handle_tailscale_enable(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let (Some(manager), Some(server_state)) = (ctx.tailscale_serve, ctx.server_state.clone())
    else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let serve_port = match body.get("servePort") {
        None | Some(Value::Null) => DEFAULT_TAILSCALE_SERVE_PORT,
        Some(val) => match val
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&p| p > 0)
        {
            Some(p) => p,
            None => {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_serve_port",
                    "servePort must be an integer between 1 and 65535.",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        },
    };
    let paired_count = ctx.state.mobile_session_count();
    let prev_active = manager.verified_active_snapshot().await;
    match manager.enable(server_state, serve_port, paired_count).await {
        Ok(status) => {
            let switched_or_enabled = prev_active.as_ref().is_none_or(|prev| {
                prev.serve_port != status.serve_port
                    || Some(prev.ingress_port) != status.ts_ingress_port
            });
            if switched_or_enabled {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            publish_network_tailscale_updated(ctx, status.enabled);
            json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => {
            if err.code == "tailscale_funnel_enabled"
                || (prev_active.is_some() && !manager.is_enabled())
            {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}

async fn handle_tailscale_disable(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let paired_count = ctx.state.mobile_session_count();
    match manager.disable(paired_count).await {
        Ok(status) => {
            ctx.state.revoke_non_loopback_pair_codes();
            publish_network_tailscale_updated(ctx, status.enabled);
            json_response_opts(StatusCode::OK, &status, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => {
            if err.code == "tailscale_funnel_enabled" || !manager.is_enabled() {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}

async fn handle_tailscale_pair(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(manager) = ctx.tailscale_serve else {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let scope_opt = body
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let scope = match parse_scope_str(scope_opt, ctx) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };
    let node_id_opt = body
        .get("nodeId")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let node_id = match parse_optional_node_id(node_id_opt, ctx) {
        Ok(n) => n,
        Err(resp) => return *resp,
    };
    let grant_project_ids = match parse_optional_string_list(body.get("projectIds"), ctx) {
        Ok(v) => v.unwrap_or_default(),
        Err(resp) => return *resp,
    };
    let grant_platforms = match parse_optional_qa_platforms(body.get("platforms"), ctx) {
        Ok(v) => v.unwrap_or_default(),
        Err(resp) => return *resp,
    };

    let Some(snap) = manager.verified_active_snapshot().await else {
        if manager.last_error_code().as_deref() == Some("tailscale_funnel_enabled") {
            ctx.state.revoke_non_loopback_pair_codes();
        }
        return json_error_opts(
            StatusCode::CONFLICT,
            "tailscale_not_enabled",
            "Enable Tailscale Serve before creating a pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let env_id = resolve_environment_id(Some(ctx.data_dir), "");
    let issued = ctx.state.issue_pair_code_with_qa_grant(
        snap.host.clone(),
        env_id.clone(),
        scope.clone(),
        QaNodeGrantScope {
            node_id,
            project_ids: grant_project_ids,
            platforms: grant_platforms,
        },
    );
    let pair_id = issued.pair_id.clone();

    let Ok(qr_uri) = build_afdesk_qr_uri(&snap.base_url, &issued.code, &env_id, &scope) else {
        return json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Failed to construct pairing QR URI",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    pair_issuance_response(
        &snap.base_url,
        &issued,
        json!({
            "pairId": pair_id,
            "baseUrl": snap.base_url,
            "qrUri": qr_uri,
            "ok": true,
            "enabled": true,
        }),
        ctx,
    )
}

struct MobilePairRequest {
    scope: Option<String>,
    node_id: Option<String>,
    project_ids: Vec<String>,
    platforms: Vec<String>,
    allow_loopback: bool,
}

fn parse_mobile_pair_request(
    method: &Method,
    ctx: &Batch2Context<'_>,
) -> Result<MobilePairRequest, Box<Response<Full<Bytes>>>> {
    if *method == Method::POST {
        let body = parse_json_body_or_empty_obj(ctx.body, ctx)?;
        let project_ids =
            parse_optional_string_list(body.get("projectIds"), ctx)?.unwrap_or_default();
        let platforms =
            parse_optional_qa_platforms(body.get("platforms"), ctx)?.unwrap_or_default();
        let allow_loopback = match body.get("allowLoopback") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_mobile_pair_payload",
                    "allowLoopback must be a boolean.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
        };
        return Ok(MobilePairRequest {
            scope: body
                .get("scope")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            node_id: body
                .get("nodeId")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            project_ids,
            platforms,
            allow_loopback,
        });
    }
    let query = parse_query_map(ctx.raw_query);
    let allow_loopback = match query.get("allowLoopback").map(|s| s.trim()) {
        None | Some("") | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_mobile_pair_payload",
                "allowLoopback query parameter must be true or false.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    };
    Ok(MobilePairRequest {
        scope: query
            .get("scope")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        node_id: query.get("nodeId").cloned(),
        project_ids: Vec::new(),
        platforms: Vec::new(),
        allow_loopback,
    })
}

fn mobile_pair_remote_unverified_error(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if ctx.tailscale_serve.is_none() {
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "tailscale_unavailable",
            "Tailscale Serve manager is unavailable. Pass allowLoopback to issue a local-only pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    json_error_opts(
        StatusCode::CONFLICT,
        "tailscale_not_enabled",
        "Tailscale Serve is not verified. Enable Tailscale Serve before pairing a phone, or pass allowLoopback to issue a local-only pairing code.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_mobile_pair(
    method: &Method,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if !matches!(*method, Method::GET | Method::POST) {
        return None;
    }
    let request = match parse_mobile_pair_request(method, ctx) {
        Ok(r) => r,
        Err(resp) => return Some(*resp),
    };
    let scope = match parse_scope_str(request.scope, ctx) {
        Ok(s) => s,
        Err(resp) => return Some(*resp),
    };
    let node_id = match parse_optional_node_id(request.node_id, ctx) {
        Ok(n) => n,
        Err(resp) => return Some(*resp),
    };

    let qa_grant = QaNodeGrantScope {
        node_id,
        project_ids: request.project_ids,
        platforms: request.platforms,
    };

    let env_id = resolve_environment_id(Some(ctx.data_dir), "");
    let local_base_url = format!("http://127.0.0.1:{}", ctx.port);

    if let Some(manager) = ctx.tailscale_serve {
        if let Some(snap) = manager.verified_active_snapshot().await {
            let issued = ctx
                .state
                .issue_pair_code_with_qa_grant(snap.host, env_id, scope, qa_grant);
            return Some(pair_issuance_response(
                &snap.base_url,
                &issued,
                json!({
                    "recommendedBaseUrl": snap.base_url,
                    "loopbackOnly": false,
                    "tailscaleHttpsEnabled": true,
                    "tailscaleDnsName": snap.magic_dns_host,
                    "candidates": [
                        { "kind": "tailscale_serve", "baseUrl": snap.base_url },
                        { "kind": "local", "baseUrl": local_base_url },
                    ],
                }),
                ctx,
            ));
        }
        if manager.last_error_code().as_deref() == Some("tailscale_funnel_enabled") {
            ctx.state.revoke_non_loopback_pair_codes();
        }
    }

    if !request.allow_loopback {
        return Some(mobile_pair_remote_unverified_error(ctx));
    }

    if is_remote_network_caller(ctx) {
        return Some(json_error_opts(
            StatusCode::FORBIDDEN,
            "local_ingress_required",
            "Loopback-only pairing is restricted to the local ingress.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    let probe = match ctx.tailscale_serve {
        Some(manager) => Some(manager.probe().await),
        None => None,
    };
    let bound_host = format!("127.0.0.1:{}", ctx.port);
    let issued = ctx
        .state
        .issue_pair_code_with_qa_grant(bound_host, env_id, scope, qa_grant);

    Some(pair_issuance_response(
        &local_base_url,
        &issued,
        json!({
            "recommendedBaseUrl": local_base_url,
            "loopbackOnly": true,
            "tailscaleHttpsEnabled": probe.as_ref().map(|p| p.https_serve_enabled),
            "tailscaleDnsName": probe.as_ref().and_then(|p| p.dns_name.clone()),
            "candidates": [{ "kind": "local", "baseUrl": local_base_url }],
        }),
        ctx,
    ))
}

const MAX_BIOMETRIC_PUBLIC_KEY_LEN: usize = 4096;

struct PairingIdentity<'a> {
    device_id: Option<&'a str>,
    host_id: &'a str,
    bound_host: &'a str,
    device_name: &'a str,
    platform: Option<&'a str>,
}

fn device_matches_pairing_identity(record: &Value, id: &PairingIdentity<'_>) -> bool {
    if let Some(req_did) = id.device_id {
        return record.get("deviceId").and_then(Value::as_str) == Some(req_did)
            || record.get("id").and_then(Value::as_str) == Some(req_did);
    }
    if record
        .get("deviceId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    let Some(rec_label) = record
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    if !rec_label.eq_ignore_ascii_case(id.device_name.trim()) {
        return false;
    }
    if let (Some(rec_plat), Some(req_plat)) = (
        record
            .get("platform")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        id.platform.map(str::trim).filter(|s| !s.is_empty()),
    ) && !rec_plat.eq_ignore_ascii_case(req_plat)
    {
        return false;
    }
    let host_id_match = record
        .get("hostId")
        .and_then(Value::as_str)
        .is_some_and(|h| h == id.host_id);
    let bound_host_match = record
        .get("boundHost")
        .and_then(Value::as_str)
        .is_some_and(|bh| hosts_match(bh, id.bound_host));
    host_id_match || bound_host_match
}

fn find_conflicting_key_session_ids(
    net: &Value,
    id: &PairingIdentity<'_>,
    incoming_key: Option<&str>,
) -> Vec<String> {
    let Some(devices) = net.get("devices").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut conflicting = Vec::new();
    for record in devices {
        if !device_matches_pairing_identity(record, id) {
            continue;
        }
        let Some(existing_key) = record
            .get("biometricPublicKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if incoming_key != Some(existing_key)
            && let Some(sid) = record
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            conflicting.push(sid.to_string());
        }
    }
    conflicting
}

fn publish_network_devices_updated(ctx: &Batch2Context<'_>, action: &str, device_id: Option<&str>) {
    if let Some(srv) = ctx.server_state.as_ref() {
        srv.batch4_state.publish_ephemeral_event(
            "network.devices.updated",
            None,
            None,
            json!({
                "action": action,
                "deviceId": device_id,
            }),
        );
    }
}

fn publish_network_tailscale_updated(ctx: &Batch2Context<'_>, enabled: bool) {
    if let Some(srv) = ctx.server_state.as_ref() {
        srv.batch4_state.publish_ephemeral_event(
            "network.tailscale.updated",
            None,
            None,
            json!({
                "enabled": enabled,
            }),
        );
    }
}

fn remove_devices_from_network_json(
    data_dir: &Path,
    port: u16,
    ids: &[String],
) -> Result<(), String> {
    let mut net = read_network_json_for_update(data_dir, port)?;
    if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
        arr.retain(|d| {
            d.get("id")
                .and_then(Value::as_str)
                .is_none_or(|id| !ids.iter().any(|target| target == id))
        });
    }
    persist_network_json(data_dir, &net)
}

pub(crate) enum FlushExpiredError {
    Hold(String),
    Persist(String),
}

impl FlushExpiredError {
    fn into_message(self) -> String {
        match self {
            Self::Hold(msg) | Self::Persist(msg) => msg,
        }
    }
}

fn flush_expired_mobile_devices_with_report(
    db: &DeskDb,
    state: &Batch2State,
    data_dir: &Path,
    port: u16,
    respect_backoff: bool,
) -> (bool, Option<FlushExpiredError>) {
    state.with_remote_access_lock(|| {
        let expired_ids = state.sweep_expired_mobile_device_ids();
        let cleanup_ids = state.take_revoked_cleanup_ids(respect_backoff);
        if expired_ids.is_empty() && cleanup_ids.is_empty() {
            return (false, None);
        }
        let changed = if expired_ids.is_empty() {
            false
        } else {
            match db.disconnect_mobile_devices_and_hold(&expired_ids) {
                Ok(changed) => changed,
                Err(err) => {
                    state.record_expired_mobile_device_ids(expired_ids);
                    if !cleanup_ids.is_empty() {
                        state.record_revoked_cleanup_ids(cleanup_ids);
                    }
                    return (
                        false,
                        Some(FlushExpiredError::Hold(format!(
                            "Failed to hold expired mobile device turns: {err}"
                        ))),
                    );
                }
            }
        };
        let mut all_cleanup = std::collections::BTreeSet::new();
        all_cleanup.extend(expired_ids);
        all_cleanup.extend(cleanup_ids);
        let all_cleanup_vec: Vec<String> = all_cleanup.into_iter().collect();
        let persist_err = remove_devices_from_network_json(data_dir, port, &all_cleanup_vec)
            .err()
            .map(FlushExpiredError::Persist);
        if persist_err.is_some() {
            state.defer_revoked_cleanup_ids(all_cleanup_vec);
        }
        (changed, persist_err)
    })
}

pub(crate) async fn flush_expired_mobile_devices_detailed(
    db: &Arc<DeskDb>,
    state: &Arc<Batch2State>,
    data_dir: &Path,
    port: u16,
    realtime: Option<&Arc<Batch4State>>,
    respect_backoff: bool,
) -> Result<bool, FlushExpiredError> {
    if !state.has_pending_expired_or_revoked_cleanup(respect_backoff) {
        return Ok(false);
    }
    let db_cl = Arc::clone(db);
    let state_cl = Arc::clone(state);
    let dir = data_dir.to_path_buf();
    let (changed, err) = tokio::task::spawn_blocking(move || {
        flush_expired_mobile_devices_with_report(&db_cl, &state_cl, &dir, port, respect_backoff)
    })
    .await
    .map_err(|err| {
        FlushExpiredError::Hold(format!("Expired mobile device sweep task failed: {err}"))
    })?;
    if changed && let Some(rt) = realtime {
        crate::event_hub::sync_db_events_and_notify(db, rt).await;
    }
    if let Some(err) = err {
        return Err(err);
    }
    Ok(changed)
}

pub(crate) async fn flush_expired_mobile_devices(
    db: &Arc<DeskDb>,
    state: &Arc<Batch2State>,
    data_dir: &Path,
    port: u16,
    realtime: Option<&Arc<Batch4State>>,
) -> Result<bool, String> {
    flush_expired_mobile_devices_detailed(db, state, data_dir, port, realtime, false)
        .await
        .map_err(FlushExpiredError::into_message)
}

async fn revoke_devices_and_hold_atomic(
    ctx: &Batch2Context<'_>,
    device_ids: &[String],
) -> Result<(Vec<String>, Option<String>), String> {
    if device_ids.is_empty() {
        return Ok((Vec::new(), None));
    }
    let db_cl = Arc::clone(ctx.db);
    let state_cl = Arc::clone(ctx.state);
    let dir = ctx.data_dir.to_path_buf();
    let port = ctx.port;
    let ids = device_ids.to_vec();
    let (removed, changed, persist_err) = tokio::task::spawn_blocking(move || {
        let mut held_changed = false;
        let mut persist_err: Option<String> = None;
        let res = state_cl.revoke_devices_with_persist(&ids, || -> Result<(), String> {
            held_changed = db_cl
                .disconnect_mobile_devices_and_hold(&ids)
                .map_err(|err| format!("Failed to revoke mobile devices: {err}"))?;
            if let Err(err) = remove_devices_from_network_json(&dir, port, &ids) {
                persist_err = Some(err);
                state_cl.defer_expired_revoked_cleanup_ids(&ids);
            } else {
                state_cl.clear_pending_expired_mobile_device_ids(&ids);
            }
            Ok(())
        });
        res.map(|removed| (removed, held_changed, persist_err))
    })
    .await
    .map_err(|err| format!("Revoke device task failed: {err}"))??;
    if changed && let Some(server_state) = ctx.server_state.as_ref() {
        crate::event_hub::sync_db_events_and_notify(ctx.db, &server_state.batch4_state).await;
    }
    Ok((removed, persist_err))
}

async fn revoke_all_devices_and_hold_with_state(
    db: &Arc<DeskDb>,
    state: &Arc<Batch2State>,
    server_state: Option<&Arc<crate::server::ServerState>>,
    data_dir: &Path,
    port: u16,
) -> Result<Option<String>, String> {
    let db_cl = Arc::clone(db);
    let state_cl = Arc::clone(state);
    let dir = data_dir.to_path_buf();
    let (changed, persist_err) = tokio::task::spawn_blocking(move || {
        let mut held_changed = false;
        let mut persist_err: Option<String> = None;
        let res = state_cl.revoke_all_devices_with_persist_and_ids(|| -> Result<(), String> {
            let mut id_set = std::collections::BTreeSet::new();
            let net_res = read_network_json_for_update(&dir, port);
            if let Ok(ref net) = net_res
                && let Some(arr) = net.get("devices").and_then(Value::as_array)
            {
                for dev in arr {
                    if let Some(id) = dev.get("id").and_then(Value::as_str).map(str::trim)
                        && !id.is_empty()
                    {
                        id_set.insert(id.to_string());
                    }
                }
            }
            for id in state_cl.live_mobile_device_ids() {
                if !id.trim().is_empty() {
                    id_set.insert(id);
                }
            }
            let pending_ids = state_cl.take_expired_mobile_device_ids();
            for id in &pending_ids {
                if !id.trim().is_empty() {
                    id_set.insert(id.clone());
                }
            }
            let known_ids: Vec<String> = id_set.into_iter().collect();
            held_changed = match db_cl.disconnect_all_mobile_devices_and_hold(&known_ids) {
                Ok(changed) => changed,
                Err(err) => {
                    state_cl.record_expired_mobile_device_ids(pending_ids);
                    return Err(format!("Failed to revoke all mobile devices: {err}"));
                }
            };
            let update_res = net_res.and_then(|mut net| {
                if let Some(obj) = net.as_object_mut() {
                    obj.insert("devices".to_string(), json!([]));
                }
                persist_network_json(&dir, &net)
            });
            if let Err(err) = update_res {
                persist_err = Some(err);
                state_cl.defer_revoked_cleanup_ids(known_ids);
            } else {
                state_cl.clear_all_revoked_cleanup();
            }
            Ok(())
        });
        res.map(|_| (held_changed, persist_err))
    })
    .await
    .map_err(|err| format!("Revoke all devices task failed: {err}"))??;
    if changed && let Some(server_state) = server_state {
        crate::event_hub::sync_db_events_and_notify(db, &server_state.batch4_state).await;
    }
    Ok(persist_err)
}

async fn revoke_all_devices_and_hold_atomic(
    ctx: &Batch2Context<'_>,
) -> Result<Option<String>, String> {
    revoke_all_devices_and_hold_with_state(
        ctx.db,
        ctx.state,
        ctx.server_state.as_ref(),
        ctx.data_dir,
        ctx.port,
    )
    .await
}

async fn revoke_conflicting_sessions(
    session_ids: &[String],
    ctx: &Batch2Context<'_>,
) -> Result<Vec<String>, String> {
    let (removed, persist_err) = revoke_devices_and_hold_atomic(ctx, session_ids).await?;
    for sid in &removed {
        publish_network_devices_updated(ctx, "revoked", Some(sid));
    }
    if let Some(err) = persist_err {
        eprintln!("network_mobile_config: deferred cleanup after key-change revoke: {err}");
    }
    Ok(session_ids.to_vec())
}

async fn rollback_unissued_pair_session(ctx: &Batch2Context<'_>, sid: &str) -> Result<(), String> {
    let sid_owned = sid.to_string();
    match revoke_devices_and_hold_atomic(ctx, std::slice::from_ref(&sid_owned)).await {
        Ok((_, None)) => Ok(()),
        Ok((_, Some(err))) => Err(err),
        Err(err) => {
            let fallback = ctx.state.revoke_device_with_persist(&sid_owned, || {
                remove_devices_from_network_json(
                    ctx.data_dir,
                    ctx.port,
                    std::slice::from_ref(&sid_owned),
                )
            });
            if let Err(fallback_err) = fallback {
                eprintln!(
                    "network_mobile_config: pair rollback fallback failed for {sid_owned}: {fallback_err}"
                );
            }
            Err(err)
        }
    }
}

fn pairing_key_changed_response(
    revoked_ids: &[String],
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    json_response_opts(
        StatusCode::CONFLICT,
        &json!({
            "error": {
                "code": "pairing_key_changed",
                "warning": "host_key_changed",
                "message": "Registered public key changed for existing host or device; previous credentials were revoked. Re-pair explicitly to trust the new key.",
                "revokedSessionIds": revoked_ids,
            }
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn biometric_body_device_id(body: &Value) -> Option<String> {
    body.get("deviceId")
        .or_else(|| body.get("sessionId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn record_matches_device_id(record: &Value, did: &str) -> bool {
    record.get("deviceId").and_then(Value::as_str) == Some(did)
        || record.get("id").and_then(Value::as_str) == Some(did)
}

enum BiometricKeyOwner {
    CallerSession(String),
    Device(String),
}

impl BiometricKeyOwner {
    fn matches(&self, record: &Value) -> bool {
        match self {
            Self::CallerSession(sid) => {
                record.get("id").and_then(Value::as_str) == Some(sid.as_str())
            }
            Self::Device(did) => record_matches_device_id(record, did),
        }
    }
}

fn resolve_biometric_key_owner(
    ctx: &Batch2Context<'_>,
    body: &Value,
) -> Result<BiometricKeyOwner, Box<Response<Full<Bytes>>>> {
    let forbidden = || {
        Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This caller cannot change biometric keys.",
            ctx.csp_host,
            ctx.skip_csp,
        ))
    };
    if ctx.actor.starts_with("mobile:") {
        return ctx
            .bearer_token
            .and_then(|bearer| ctx.state.verify_cds_token(bearer))
            .map(|verified| BiometricKeyOwner::CallerSession(verified.session_id))
            .ok_or_else(forbidden);
    }
    if !ctx.actor.starts_with("desktop_owner:") {
        return Err(forbidden());
    }
    biometric_body_device_id(body)
        .map(BiometricKeyOwner::Device)
        .ok_or_else(|| {
            Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "device_id_required",
                "deviceId is required to change a biometric key.",
                ctx.csp_host,
                ctx.skip_csp,
            ))
        })
}

fn biometric_device_not_found(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::NOT_FOUND,
        "device_not_found",
        "No paired device matches this request.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn biometric_storage_failed(ctx: &Batch2Context<'_>, err: &str) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::INTERNAL_SERVER_ERROR,
        "storage_write_failed",
        err,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn delete_mobile_biometric_key(
    ctx: &Batch2Context<'_>,
    owner: &BiometricKeyOwner,
) -> Response<Full<Bytes>> {
    let revoked = match run_db(ctx.db, |db| db.list_revoked_mobile_device_ids()).await {
        Ok(ids) => ids,
        Err(err) => {
            let b1 = ctx.as_batch1();
            return db_error_response(err, &b1);
        }
    };
    let delete_res = ctx
        .state
        .with_remote_access_lock(|| -> Result<bool, String> {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            let mut found = false;
            if let Some(devices) = net.get_mut("devices").and_then(Value::as_array_mut) {
                for record in devices.iter_mut().filter(|record| {
                    record
                        .get("id")
                        .and_then(Value::as_str)
                        .is_none_or(|id| !revoked.contains(id))
                        && owner.matches(record)
                }) {
                    if let Some(obj) = record.as_object_mut() {
                        obj.remove("biometricPublicKey");
                        obj.insert("biometricKeyRegistered".to_string(), json!(false));
                        found = true;
                    }
                }
            }
            if found {
                persist_network_json(ctx.data_dir, &net)?;
            }
            Ok(found)
        });
    match delete_res {
        Ok(true) => json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(false) => biometric_device_not_found(ctx),
        Err(err) => biometric_storage_failed(ctx, &err),
    }
}

async fn register_mobile_biometric_key(
    ctx: &Batch2Context<'_>,
    owner: &BiometricKeyOwner,
    body: &Value,
) -> Response<Full<Bytes>> {
    let Some(key) = body
        .get("biometricPublicKey")
        .or_else(|| body.get("publicKey"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_biometric_key",
            "Biometric public key is required.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    if key.len() > MAX_BIOMETRIC_PUBLIC_KEY_LEN {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_biometric_key",
            "Biometric public key exceeds maximum length.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let revoked = match run_db(ctx.db, |db| db.list_revoked_mobile_device_ids()).await {
        Ok(ids) => ids,
        Err(err) => {
            let b1 = ctx.as_batch1();
            return db_error_response(err, &b1);
        }
    };
    let check_res = ctx
        .state
        .with_remote_access_lock(|| -> Result<(bool, Vec<String>), String> {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            let mut found = false;
            let mut conflicting = Vec::new();
            let mut updated = false;
            if let Some(devices) = net.get_mut("devices").and_then(Value::as_array_mut) {
                for record in devices.iter_mut().filter(|record| {
                    record
                        .get("id")
                        .and_then(Value::as_str)
                        .is_none_or(|id| !revoked.contains(id))
                        && owner.matches(record)
                }) {
                    found = true;
                    let existing_key = record
                        .get("biometricPublicKey")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    match existing_key {
                        Some(existing) if existing != key.as_str() => {
                            if let Some(sid) = record.get("id").and_then(Value::as_str) {
                                conflicting.push(sid.to_string());
                            }
                        }
                        Some(_) => {}
                        None => {
                            if let Some(obj) = record.as_object_mut() {
                                obj.insert("biometricPublicKey".to_string(), json!(key));
                                obj.insert("biometricKeyRegistered".to_string(), json!(true));
                                updated = true;
                            }
                        }
                    }
                }
            }
            if updated && conflicting.is_empty() {
                persist_network_json(ctx.data_dir, &net)?;
            }
            Ok((found, conflicting))
        });
    let conflicting = match check_res {
        Ok((false, _)) => return biometric_device_not_found(ctx),
        Ok((true, list)) => list,
        Err(err) => return biometric_storage_failed(ctx, &err),
    };
    if !conflicting.is_empty() {
        return match revoke_conflicting_sessions(&conflicting, ctx).await {
            Ok(revoked) => pairing_key_changed_response(&revoked, ctx),
            Err(err) => biometric_storage_failed(ctx, &err),
        };
    }

    json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_mobile_biometric_key(
    method: &Method,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let owner = match resolve_biometric_key_owner(ctx, &body) {
        Ok(owner) => owner,
        Err(r) => return *r,
    };
    if *method == Method::DELETE {
        return delete_mobile_biometric_key(ctx, &owner).await;
    }
    register_mobile_biometric_key(ctx, &owner, &body).await
}

async fn handle_pair_exchange(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(code) = body
        .get("code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let requested_scope = body
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref scope) = requested_scope
        && !is_valid_pair_scope(scope)
    {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "Scope must be mobile:standard, mobile:readonly, or qa:node",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let requested_node_id = match parse_optional_node_id(
        body.get("nodeId")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        ctx,
    ) {
        Ok(nid) => nid,
        Err(resp) => return *resp,
    };
    let requested_project_ids = match parse_optional_string_list(body.get("projectIds"), ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let requested_platforms = match parse_optional_qa_platforms(body.get("platforms"), ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };

    let device_id = body
        .get("deviceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let device_name = body
        .get("deviceName")
        .or_else(|| body.get("deviceLabel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Mobile Device")
        .to_string();
    let platform = body
        .get("platform")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let env = body
        .get("env")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let requested_host_id = body
        .get("hostId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let body_host = body
        .get("host")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let host = match (ctx.tailscale_ingress_host, body_host) {
        (Some(ts_host), Some(ref req_host)) => {
            if !hosts_match(ts_host, req_host) {
                return json_error_opts(
                    StatusCode::UNAUTHORIZED,
                    "invalid_pair_code",
                    "Invalid or expired pairing code.",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            Some(ts_host.to_string())
        }
        (Some(ts_host), None) => Some(ts_host.to_string()),
        (None, other) => other,
    };
    let biometric_public_key = body
        .get("biometricPublicKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref key) = biometric_public_key
        && key.len() > MAX_BIOMETRIC_PUBLIC_KEY_LEN
    {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_biometric_key",
            "Biometric public key exceeds maximum length.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let grant_bound_host = ctx.state.peek_pair_code_bound_host(&code);
    let is_remote_grant = grant_bound_host
        .as_deref()
        .is_some_and(|h| !is_loopback_bound_host(h));

    if ctx.tailscale_ingress_host.is_some() || is_remote_grant {
        let Some(manager) = ctx.tailscale_serve else {
            return json_error_opts(
                StatusCode::SERVICE_UNAVAILABLE,
                "tailscale_unavailable",
                "Remote HTTPS Serve manager is unavailable.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        };
        if let Err(err) = manager
            .verify_pair_exchange_safe(ctx.tailscale_ingress_host.or(grant_bound_host.as_deref()))
            .await
        {
            if err.code == "tailscale_funnel_enabled" {
                ctx.state.revoke_non_loopback_pair_codes();
            }
            return json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    }

    let Some(valid_grant_host) = grant_bound_host else {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let server_env_id = resolve_environment_id(Some(ctx.data_dir), "");
    if let Some(ref req_env) = env
        && req_env != &server_env_id
    {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Some(ref req_host) = host
        && !hosts_match(&valid_grant_host, req_host)
    {
        return json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_pair_code",
            "Invalid or expired pairing code.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let effective_host_id = requested_host_id
        .as_deref()
        .or(env.as_deref())
        .unwrap_or(server_env_id.as_str())
        .to_string();
    let net_snapshot = ctx
        .state
        .with_remote_access_lock(|| read_network_json(ctx.data_dir, ctx.port));
    let revoked = match run_db(ctx.db, |db| db.list_revoked_mobile_device_ids()).await {
        Ok(ids) => ids,
        Err(err) => {
            let b1 = ctx.as_batch1();
            return db_error_response(err, &b1);
        }
    };
    let mut net = net_snapshot;
    filter_revoked_network_devices(&mut net, &revoked);
    let conflicting_ids = {
        let identity = PairingIdentity {
            device_id: device_id.as_deref(),
            host_id: &effective_host_id,
            bound_host: &valid_grant_host,
            device_name: &device_name,
            platform: platform.as_deref(),
        };
        find_conflicting_key_session_ids(&net, &identity, biometric_public_key.as_deref())
    };
    if !conflicting_ids.is_empty() {
        return match revoke_conflicting_sessions(&conflicting_ids, ctx).await {
            Ok(revoked) => pairing_key_changed_response(&revoked, ctx),
            Err(err) => json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            ),
        };
    }

    let device_id_for_persist = device_id.clone();
    let host_id_for_persist = effective_host_id.clone();
    let label_for_qa_node = device_name.clone();
    let output = match ctx.state.exchange_pair_code_with_persist(
        PairExchangeInput {
            code,
            device_name,
            platform,
            requested_scope,
            env,
            host,
            biometric_public_key,
            node_id: requested_node_id,
            requested_project_ids,
            requested_platforms,
        },
        |device_record| {
            let mut net = read_network_json_for_update(ctx.data_dir, ctx.port)?;
            filter_revoked_network_devices(&mut net, &revoked);
            if !net.get("devices").is_some_and(Value::is_array)
                && let Some(obj) = net.as_object_mut()
            {
                obj.insert("devices".to_string(), json!([]));
            }
            let mut persisted_record = device_record.clone();
            if let Some(obj) = persisted_record.as_object_mut() {
                obj.insert("hostId".to_string(), json!(host_id_for_persist));
                if let Some(ref did) = device_id_for_persist {
                    obj.insert("deviceId".to_string(), json!(did));
                }
            }
            if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
                arr.push(persisted_record);
            }
            persist_network_json(ctx.data_dir, &net)
        },
    ) {
        Ok(out) => out,
        Err(PairExchangeTxError::Exchange(PairExchangeError::InvalidCode)) => {
            return json_error_opts(
                StatusCode::UNAUTHORIZED,
                "invalid_pair_code",
                "Invalid or expired pairing code.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(PairExchangeTxError::Exchange(PairExchangeError::ScopeDenied)) => {
            return json_error_opts(
                StatusCode::FORBIDDEN,
                "mobile_scope_denied",
                "Requested scope exceeds pairing grant.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(PairExchangeTxError::Exchange(PairExchangeError::NodeIdentityMismatch)) => {
            return json_error_opts(
                StatusCode::FORBIDDEN,
                "qa_node_identity_mismatch",
                "Requested nodeId does not match pairing grant.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(PairExchangeTxError::Exchange(PairExchangeError::QaNodeScopeMismatch)) => {
            return json_error_opts(
                StatusCode::FORBIDDEN,
                "qa_node_scope_mismatch",
                "Requested projectIds or platforms exceed owner pairing grant.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(PairExchangeTxError::Persist(err)) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &err,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let reg_sid = output.session_id.clone();
    if let Err(err) = run_db(ctx.db, move |db| db.register_mobile_device_state(&reg_sid)).await {
        if let Err(rollback_err) = rollback_unissued_pair_session(ctx, &output.session_id).await {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage_write_failed",
                &format!(
                    "Failed to register mobile device ({err}) and rollback failed: {rollback_err}"
                ),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        let b1 = ctx.as_batch1();
        return db_error_response(err, &b1);
    }

    if output.scope == SCOPE_QA_NODE
        && let Some(ref nid) = output.node_id
    {
        let reg_payload = json!({
            "nodeId": nid,
            "sessionId": output.session_id,
            "label": label_for_qa_node,
            "platforms": output.allowed_platforms,
            "projectIds": output.allowed_project_ids,
        });
        if let Err(err) = run_db(ctx.db, move |db| db.register_qa_node(&reg_payload)).await {
            if let Err(rollback_err) = rollback_unissued_pair_session(ctx, &output.session_id).await
            {
                return json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage_write_failed",
                    &format!(
                        "Failed to register QA node ({err}) and rollback failed: {rollback_err}"
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            let b1 = ctx.as_batch1();
            return db_error_response(err, &b1);
        }
    }

    publish_network_devices_updated(ctx, "paired", Some(&output.session_id));

    let mut payload = json!({
        "sessionId": output.session_id,
        "sessionToken": output.session_token,
        "scope": output.scope,
        "boundHost": output.bound_host,
        "expiresAt": output.expires_at,
        "hostId": output.host_id,
        "serverVersion": output.server_version,
    });
    if let (Some(nid), Some(obj)) = (output.node_id.as_ref(), payload.as_object_mut()) {
        obj.insert("nodeId".to_string(), json!(nid));
        obj.insert("projectIds".to_string(), json!(output.allowed_project_ids));
        obj.insert("platforms".to_string(), json!(output.allowed_platforms));
    }

    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

const CURRENT_DEVICE_ALIAS: &str = "current";

fn resolve_mobile_device_revoke_target(
    did: &str,
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    let forbidden = || {
        Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This caller cannot revoke this device.",
            ctx.csp_host,
            ctx.skip_csp,
        ))
    };
    if ctx.actor.starts_with("mobile:") {
        let session_id = ctx
            .bearer_token
            .and_then(|bearer| ctx.state.verify_cds_token(bearer))
            .map(|verified| verified.session_id)
            .ok_or_else(forbidden)?;
        if did != CURRENT_DEVICE_ALIAS && did != session_id {
            return Err(forbidden());
        }
        return Ok(session_id);
    }
    if !ctx.actor.starts_with("desktop_owner:") {
        return Err(forbidden());
    }
    if did == CURRENT_DEVICE_ALIAS {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "device_id_required",
            "This caller has no device session; pass a device id.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(did.to_string())
}

async fn revoke_single_device(did: &str, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if !is_valid_device_id(did) {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_device_id",
            "Device ID contains invalid characters.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let did_owned = did.to_string();
    let (mobile_revoked, mut persist_err) =
        match revoke_devices_and_hold_atomic(ctx, std::slice::from_ref(&did_owned)).await {
            Ok((removed, persist_err)) => (!removed.is_empty(), persist_err),
            Err(err) => {
                return json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage_write_failed",
                    &err,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
        };
    if persist_err.is_none()
        && let Err(err) = flush_expired_mobile_devices(
            ctx.db,
            ctx.state,
            ctx.data_dir,
            ctx.port,
            ctx.server_state.as_ref().map(|s| &s.batch4_state),
        )
        .await
    {
        persist_err = Some(err);
    }
    let sid_db = did.to_string();
    let _ = run_db(ctx.db, move |db| db.revoke_qa_node_by_session_id(&sid_db)).await;
    let sid_push = did.to_string();
    let _ = run_db(ctx.db, move |db| db.delete_mobile_push_token(&sid_push)).await;
    let attach_revoked = ctx.ssh_attach.is_some_and(|manager| {
        ctx.state
            .with_remote_access_lock(|| manager.revoke_session(did))
    });
    let sid_personal = did.to_string();
    if let Err(err) = run_db(ctx.db, move |db| {
        db.revoke_personal_device_permissions(&sid_personal)
    })
    .await
    {
        return json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_write_failed",
            &format!("Failed to revoke personal device permissions: {err}"),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let revoked = mobile_revoked || attach_revoked;
    if revoked {
        publish_network_devices_updated(ctx, "revoked", Some(did));
    }
    if let Some(err) = persist_err {
        return json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_write_failed",
            &err,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true, "revoked": revoked, "id": did }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn handle_device_issue(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if !matches!(ctx.ingress_mode, IngressMode::Local) {
        return with_no_store(json_error_opts(
            StatusCode::FORBIDDEN,
            "local_ingress_required",
            "Device code issuance is restricted to the local ingress.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let Some(manager) = ctx.ssh_attach else {
        return with_no_store(json_response_opts(
            StatusCode::NOT_FOUND,
            &json!({ "error": "feature_disabled", "feature": "headlessHost" }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    };
    if !manager.feature_enabled() {
        return with_no_store(json_response_opts(
            StatusCode::NOT_FOUND,
            &json!({ "error": "feature_disabled", "feature": "headlessHost" }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return with_no_store(*r),
    };
    if let Some(scope) = body.get("scope").and_then(Value::as_str)
        && scope != "desktop:attach"
    {
        return with_no_store(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "Device code scope must be desktop:attach.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let ttl_secs = match body.get("ttlSeconds") {
        None | Some(Value::Null) => None,
        Some(val) => match val.as_u64() {
            Some(secs) => Some(secs),
            None => {
                return with_no_store(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_ttl",
                    "ttlSeconds must be an integer between 1 and 600.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        },
    };
    match manager.issue_code(ctx.host_state.current_mode(), label, ttl_secs) {
        Ok(resp) => with_no_store(json_response_opts(
            StatusCode::OK,
            &resp,
            ctx.csp_host,
            ctx.skip_csp,
        )),
        Err(err) => with_no_store(json_error_opts(
            err.status,
            err.code,
            &err.message,
            ctx.csp_host,
            ctx.skip_csp,
        )),
    }
}

fn handle_device_exchange(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    if !matches!(ctx.ingress_mode, IngressMode::SshAttach { .. }) {
        return with_no_store(json_error_opts(
            StatusCode::FORBIDDEN,
            "ssh_attach_ingress_required",
            "Device code exchange is only accepted on the ssh-attach ingress.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let Some(manager) = ctx.ssh_attach else {
        return with_no_store(json_response_opts(
            StatusCode::NOT_FOUND,
            &json!({ "error": "feature_disabled", "feature": "headlessHost" }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    };
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return with_no_store(*r),
    };
    let Some(code) = body
        .get("code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return with_no_store(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "invalid_device_code",
            "Invalid or expired desktop attach code.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    };
    let device_label = body
        .get("deviceLabel")
        .or_else(|| body.get("label"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let instance_id = body
        .get("instanceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let peer_key_owned = ctx.peer_ip.map(|ip| ip.to_string());
    match manager.exchange_code(DeviceExchangeInput {
        code,
        device_label,
        instance_id,
        origin: ctx.origin,
        peer_key: peer_key_owned.as_deref(),
    }) {
        Ok(success) => {
            publish_network_devices_updated(ctx, "paired", Some(&success.response.session_id));
            let mut resp = with_no_store(json_response_opts(
                StatusCode::OK,
                &success.response,
                ctx.csp_host,
                ctx.skip_csp,
            ));
            if let Ok(cookie_val) = HeaderValue::from_str(&success.set_cookie) {
                resp.headers_mut().append(SET_COOKIE, cookie_val);
            }
            resp
        }
        Err(err) => {
            let mut resp = with_no_store(json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            ));
            if let Some(retry_after) = err.retry_after_secs
                && let Ok(val) = HeaderValue::from_str(&retry_after.to_string())
            {
                resp.headers_mut().insert(RETRY_AFTER, val);
            }
            resp
        }
    }
}

async fn handle_sign_out(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let mut resp = with_no_store(json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true }),
        ctx.csp_host,
        ctx.skip_csp,
    ));
    if let Some(session) = ctx.attach_session
        && let Some(manager) = ctx.ssh_attach
    {
        let revoked = ctx
            .state
            .with_remote_access_lock(|| manager.revoke_session(&session.session_id));
        if revoked {
            publish_network_devices_updated(ctx, "signed_out", Some(&session.session_id));
        }
        if let Some(clear_cookie) = manager.format_clear_cookie()
            && let Ok(val) = HeaderValue::from_str(&clear_cookie)
        {
            resp.headers_mut().append(SET_COOKIE, val);
        }
        return resp;
    }
    if let Some(bearer) = ctx.bearer_token
        && let Some(verified) = ctx.state.verify_cds_token(bearer)
        && is_valid_mobile_scope(&verified.scope)
    {
        let host_matches = match ctx.tailscale_ingress_host {
            Some(ts_host) => hosts_match(&verified.bound_host, ts_host),
            None => ctx
                .csp_host
                .is_some_and(|req_host| hosts_match(&verified.bound_host, req_host)),
        };
        if host_matches {
            let sid = verified.session_id;
            let (removed, persist_err) =
                match revoke_devices_and_hold_atomic(ctx, std::slice::from_ref(&sid)).await {
                    Ok(res) => res,
                    Err(err) => {
                        return with_no_store(json_error_opts(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "storage_write_failed",
                            &err,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
            let sid_push = sid.clone();
            let _ = run_db(ctx.db, move |db| db.delete_mobile_push_token(&sid_push)).await;
            if !removed.is_empty() {
                publish_network_devices_updated(ctx, "signed_out", Some(&sid));
            }
            if let Some(err) = persist_err {
                return with_no_store(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage_write_failed",
                    &err,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        }
    }
    if let Err(err) = flush_expired_mobile_devices(
        ctx.db,
        ctx.state,
        ctx.data_dir,
        ctx.port,
        ctx.server_state.as_ref().map(|s| &s.batch4_state),
    )
    .await
    {
        return with_no_store(json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_write_failed",
            &err,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    resp
}

fn is_remote_network_caller(ctx: &Batch2Context<'_>) -> bool {
    ctx.attach_session.is_some()
        || ctx.tailscale_ingress_host.is_some()
        || matches!(
            ctx.ingress_mode,
            IngressMode::SshAttach { .. }
                | IngressMode::TailscaleServe { .. }
                | IngressMode::EncryptedRemote { .. }
        )
        || ctx.peer_ip.is_some_and(|ip| !ip.is_loopback())
}

fn local_network_mutation_required_error(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::FORBIDDEN,
        "local_ingress_required",
        "Network settings can only be changed on the local host.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn validate_network_put_fields(src: &serde_json::Map<String, Value>) -> Result<(), String> {
    if let Some(enabled) = src.get("enabled")
        && !enabled.is_boolean()
    {
        return Err("`enabled` must be a boolean.".to_string());
    }
    if let Some(port) = src.get("port")
        && port
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .is_none_or(|p| p == 0)
    {
        return Err("`port` must be an integer between 1 and 65535.".to_string());
    }
    if let Some(bind_host) = src.get("bindHost") {
        let Some(raw) = bind_host.as_str() else {
            return Err("`bindHost` must be a string.".to_string());
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains("://") || trimmed.chars().any(char::is_whitespace)
        {
            return Err("`bindHost` must be a valid host name or IP address.".to_string());
        }
    }
    if let Some(mode) = src.get("mode") {
        let Some(raw) = mode.as_str().map(str::trim) else {
            return Err("`mode` must be `loopback` or `network`.".to_string());
        };
        if !matches!(raw, "loopback" | "network") {
            return Err("`mode` must be `loopback` or `network`.".to_string());
        }
        if let Some(Value::Bool(enabled)) = src.get("enabled")
            && ((*enabled && raw != "network") || (!*enabled && raw != "loopback"))
        {
            return Err("`enabled` and `mode` conflict.".to_string());
        }
    }
    if let Some(ts) = src.get("tailscale")
        && !ts.is_object()
        && !ts.is_null()
    {
        return Err("`tailscale` must be an object or null.".to_string());
    }
    Ok(())
}

fn sync_network_enabled_and_mode(
    dst: &mut serde_json::Map<String, Value>,
    src: &serde_json::Map<String, Value>,
) {
    if src.contains_key("enabled") && !src.contains_key("mode") {
        let enabled = src.get("enabled").and_then(Value::as_bool) == Some(true);
        dst.insert(
            "mode".to_string(),
            json!(if enabled { "network" } else { "loopback" }),
        );
    } else if src.contains_key("mode") && !src.contains_key("enabled") {
        let is_network = src.get("mode").and_then(Value::as_str).map(str::trim) == Some("network");
        dst.insert("enabled".to_string(), json!(is_network));
    }
}

fn is_allowed_network_put_key(key: &str) -> bool {
    matches!(key, "enabled" | "port" | "bindHost" | "mode" | "tailscale")
}

fn enrich_network_response(net: &mut Value, ctx: &Batch2Context<'_>) {
    let effective_port = net
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p > 0)
        .unwrap_or(ctx.port);
    let enabled = net.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let mode_network = net.get("mode").and_then(Value::as_str).map(str::trim) == Some("network");
    let bind_host = net
        .get("bindHost")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let local_addr = json!({
        "kind": "local",
        "label": "이 컴퓨터",
        "interfaceName": Value::Null,
        "host": "127.0.0.1",
        "url": format!("http://127.0.0.1:{effective_port}"),
    });

    let lan_addr = bind_host
        .as_deref()
        .filter(|bh| !is_loopback_bound_host(bh) && !matches!(*bh, "0.0.0.0" | "::" | "[::]"))
        .map(|bh| {
            let formatted_host = if bh.contains(':') && !bh.starts_with('[') {
                format!("[{bh}]")
            } else {
                bh.to_string()
            };
            json!({
                "kind": "lan",
                "label": "로컬 네트워크",
                "interfaceName": Value::Null,
                "host": bh,
                "url": format!("http://{formatted_host}:{effective_port}"),
            })
        });

    let vpn_addr = ctx
        .tailscale_serve
        .filter(|ts| ts.is_enabled())
        .and_then(|ts| {
            let url = ts.active_base_url()?;
            let host = ts.active_dns_name().or_else(|| ts.active_host())?;
            Some(json!({
                "kind": "vpn",
                "label": "Tailscale Serve",
                "interfaceName": "tailscale",
                "host": host,
                "url": url,
            }))
        });

    let mut candidates = vec![local_addr.clone()];
    if let Some(ref lan) = lan_addr {
        candidates.push(lan.clone());
    }
    if let Some(ref vpn) = vpn_addr {
        candidates.push(vpn.clone());
    }

    let mut addresses = vec![local_addr];
    if (enabled || mode_network)
        && let Some(lan) = lan_addr
    {
        addresses.push(lan);
    }
    if let Some(vpn) = vpn_addr.as_ref() {
        addresses.push(vpn.clone());
    }

    let listening = if enabled || mode_network || vpn_addr.is_some() {
        "network"
    } else {
        "loopback"
    };

    if let Some(obj) = net.as_object_mut() {
        obj.insert("port".to_string(), json!(effective_port));
        obj.insert("listening".to_string(), json!(listening));
        obj.insert("addresses".to_string(), Value::Array(addresses));
        obj.insert("candidates".to_string(), Value::Array(candidates));
        obj.insert("remote".to_string(), json!(is_remote_network_caller(ctx)));
    }
}

fn is_valid_device_id(did: &str) -> bool {
    !did.is_empty()
        && did != "."
        && did != ".."
        && did.len() <= 128
        && did
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub use crate::network_config_file::{read_network_json, sanitize_network_response};

fn persist_network_json(data_dir: &Path, net: &Value) -> Result<(), String> {
    let file = data_dir.join("remote-access.json");
    write_json_atomic_durable(&file, net, true)
        .map_err(|err| format!("Failed to persist remote access settings: {err}"))
}

fn detect_mcp_marketplace_host_kind() -> &'static str {
    if crate::routes_batch2::providers_secrets::detect_current_host_kind() == "cloud_vm" {
        "cloud_vm"
    } else {
        "local_mac"
    }
}

fn effective_mcp_marketplace_catalog(
    cache: &crate::mcp_marketplace_runtime::McpRemoteCatalogCache,
) -> Vec<Value> {
    match cache.snapshot() {
        Some(cached) => cached.entries,
        None => builtin_mcp_marketplace_catalog(),
    }
}

fn build_mcp_marketplace_catalog_response(
    cache: &crate::mcp_marketplace_runtime::McpRemoteCatalogCache,
) -> Value {
    match cache.snapshot() {
        Some(cached) => json!({
            "entries": cached.entries,
            "source": "remote_cached",
            "currentHostKind": detect_mcp_marketplace_host_kind(),
            "remoteUpdatedAt": cached.updated_at_ms,
        }),
        None => json!({
            "entries": builtin_mcp_marketplace_catalog(),
            "source": "builtin",
            "currentHostKind": detect_mcp_marketplace_host_kind(),
            "remoteUpdatedAt": Value::Null,
        }),
    }
}

fn builtin_mcp_marketplace_catalog() -> Vec<Value> {
    vec![
        json!({
            "id": "filesystem",
            "name": "filesystem",
            "titleKo": "파일시스템",
            "summaryKo": "지정한 로컬 작업 폴더의 파일을 읽고 쓰며 검색합니다.",
            "publisher": "Model Context Protocol",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "stdio",
            "hostCompat": "local_mac",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": af_desk_db::write::FILESYSTEM_MCP_ACTION_CLASSES,
            "pinnedPackage": {
                "registry": "npm",
                "name": "@modelcontextprotocol/server-filesystem",
                "exactVersion": "2025.3.28",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "{{rootDir}}"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [],
            "configFields": [
                {
                    "key": "rootDir",
                    "labelKo": "허용 폴더 경로",
                    "placeholder": "/Users/me/workspace",
                    "defaultValue": Value::Null,
                    "required": true,
                    "kind": "path"
                }
            ],
            "expectedToolsPreview": af_desk_db::write::FILESYSTEM_MCP_EXPECTED_TOOLS,
            "tags": ["files", "local", "official"]
        }),
        json!({
            "id": "github",
            "name": "github",
            "titleKo": "GitHub",
            "summaryKo": "GitHub 저장소, 이슈, Pull Request와 코드 검색을 연결합니다.",
            "publisher": "GitHub",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "streamable-http",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified", "write_external"],
            "pinnedPackage": {
                "registry": "remote",
                "name": "github-mcp",
                "exactVersion": "1.0.0",
                "integritySha256": Value::Null
            },
            "commandTemplate": Value::Null,
            "urlTemplate": "https://api.githubcopilot.com/mcp/",
            "requiredSecrets": [
                {
                    "envOrHeader": "Authorization",
                    "labelKo": "GitHub Personal Access Token",
                    "kind": "header",
                    "headerName": "Authorization",
                    "required": true,
                    "helpUrl": "https://github.com/settings/tokens"
                }
            ],
            "configFields": [],
            "expectedToolsPreview": ["list_issues", "get_pull_request", "search_code"],
            "tags": ["git", "pr", "issues", "official"]
        }),
        json!({
            "id": "notion",
            "name": "notion",
            "titleKo": "Notion",
            "summaryKo": "Notion 페이지와 데이터베이스를 검색하고 문서를 정리합니다.",
            "publisher": "Notion",
            "trustTier": "verified_official",
            "category": "docs_knowledge",
            "transport": "streamable-http",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified", "write_external"],
            "pinnedPackage": {
                "registry": "remote",
                "name": "notion-mcp",
                "exactVersion": "1.0.0",
                "integritySha256": Value::Null
            },
            "commandTemplate": Value::Null,
            "urlTemplate": "https://mcp.notion.com/mcp",
            "requiredSecrets": [
                {
                    "envOrHeader": "Authorization",
                    "labelKo": "Notion Integration Token",
                    "kind": "header",
                    "headerName": "Authorization",
                    "required": true,
                    "helpUrl": "https://www.notion.so/my-integrations"
                }
            ],
            "configFields": [],
            "expectedToolsPreview": ["search_pages", "get_page", "query_database"],
            "tags": ["docs", "wiki", "official"]
        }),
        json!({
            "id": "slack",
            "name": "slack",
            "titleKo": "Slack",
            "summaryKo": "Slack 채널 메시지를 조회하고 팀 알림을 안전하게 보냅니다.",
            "publisher": "Slack",
            "trustTier": "verified_partner",
            "category": "collab_messenger",
            "transport": "stdio",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["read_remote_verified", "send_message"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@modelcontextprotocol/server-slack",
                "exactVersion": "2025.4.25",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-slack@2025.4.25"],
                "env": {
                    "SLACK_TEAM_ID": "{{teamId}}"
                }
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [
                {
                    "envOrHeader": "SLACK_BOT_TOKEN",
                    "labelKo": "Slack Bot User OAuth Token",
                    "kind": "env",
                    "headerName": Value::Null,
                    "required": true,
                    "helpUrl": "https://api.slack.com/apps"
                }
            ],
            "configFields": [
                {
                    "key": "teamId",
                    "labelKo": "Slack Team ID",
                    "placeholder": "T01234567",
                    "defaultValue": Value::Null,
                    "required": true,
                    "kind": "text"
                }
            ],
            "expectedToolsPreview": ["list_channels", "get_channel_history", "post_message"],
            "tags": ["chat", "messenger", "alerts"]
        }),
        json!({
            "id": "postgres",
            "name": "postgres",
            "titleKo": "PostgreSQL",
            "summaryKo": "PostgreSQL 스키마 조회 및 읽기 전용 SQL 질의를 실행합니다.",
            "publisher": "Model Context Protocol",
            "trustTier": "verified_official",
            "category": "data_db",
            "transport": "stdio",
            "hostCompat": "both",
            "riskTier": "read_only",
            "defaultActionClasses": ["read_remote_verified"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@modelcontextprotocol/server-postgres",
                "exactVersion": "2025.1.14",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-postgres@2025.1.14", "{{connectionUrl}}"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [
                {
                    "envOrHeader": "DATABASE_URL",
                    "labelKo": "PostgreSQL 연결 문자열",
                    "kind": "env",
                    "headerName": Value::Null,
                    "required": true,
                    "helpUrl": Value::Null
                }
            ],
            "configFields": [],
            "expectedToolsPreview": ["query", "list_tables", "describe_table"],
            "tags": ["sql", "database", "readonly"]
        }),
        json!({
            "id": "playwright",
            "name": "playwright",
            "titleKo": "Playwright 브라우저 QA",
            "summaryKo": "실제 브라우저에서 화면을 탐색하고 UI 회귀를 검증합니다.",
            "publisher": "Microsoft",
            "trustTier": "verified_official",
            "category": "browser_qa",
            "transport": "stdio",
            "hostCompat": "both",
            "riskTier": "mutating_requires_approval",
            "defaultActionClasses": ["browser_read", "browser_interact"],
            "pinnedPackage": {
                "registry": "npm",
                "name": "@playwright/mcp",
                "exactVersion": "0.0.28",
                "integritySha256": Value::Null
            },
            "commandTemplate": {
                "command": "npx",
                "args": ["-y", "@playwright/mcp@0.0.28"],
                "env": Value::Null
            },
            "urlTemplate": Value::Null,
            "requiredSecrets": [],
            "configFields": [],
            "expectedToolsPreview": ["browser_navigate", "browser_snapshot", "browser_click"],
            "tags": ["browser", "qa", "e2e", "official"]
        }),
    ]
}

fn agent_instructions_error_response(
    err: &AgentInstructionsError,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let (status, code) = match err {
        AgentInstructionsError::SymlinkRejected(_) | AgentInstructionsError::NotRegularFile(_) => {
            (StatusCode::BAD_REQUEST, "invalid_path")
        }
        AgentInstructionsError::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "file_too_large"),
        AgentInstructionsError::InvalidUtf8(_) => (StatusCode::BAD_REQUEST, "invalid_encoding"),
        AgentInstructionsError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "file_read_failed"),
    };
    json_error_opts(status, code, &err.to_string(), ctx.csp_host, ctx.skip_csp)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn config_refusals_explain_every_folder_without_a_known_location() {
        let base = std::env::temp_dir().join(format!("af-config-lost-{}", uuid::Uuid::new_v4()));
        let plain = base.join("plain");
        std::fs::create_dir_all(&plain).expect("mkdir");
        std::os::unix::fs::symlink(base.join("loop-b"), base.join("loop-a")).expect("link");
        std::os::unix::fs::symlink(base.join("loop-a"), base.join("loop-b")).expect("link");
        assert_eq!(
            super::forbidden_config_message(&plain, true, "general"),
            "general"
        );
        let message = super::forbidden_config_message(&base.join("loop-a"), true, "general");
        assert!(message.contains("실제 위치"), "{message}");
        assert_eq!(
            super::forbidden_config_message(&base.join("loop-a"), false, "general"),
            "general"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn flush_expired_mobile_devices_classifies_readonly_config_as_persist_error() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("af-flush-ro-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).expect("mkdir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&base.join("agentflow.db"), Some(&migrations))
                .expect("open db"),
        );
        let state = std::sync::Arc::new(super::Batch2State::default());
        let expired_id = "expired-ro-dev".to_string();
        db.register_mobile_device_state(&expired_id)
            .expect("register device");
        state.record_expired_mobile_device_ids(vec![expired_id.clone()]);
        assert!(state.has_pending_expired_or_revoked_cleanup(true));

        let mut ro = std::fs::metadata(&base).expect("stat").permissions();
        ro.set_mode(0o555);
        std::fs::set_permissions(&base, ro).expect("chmod readonly");

        let res =
            super::flush_expired_mobile_devices_detailed(&db, &state, &base, 4000, None, false)
                .await;
        assert!(matches!(res, Err(super::FlushExpiredError::Persist(_))));
        assert!(!state.has_pending_expired_or_revoked_cleanup(true));
        assert!(state.has_pending_expired_or_revoked_cleanup(false));
        assert!(
            db.list_revoked_mobile_device_ids()
                .expect("list revoked")
                .contains(&expired_id)
        );
        let backoff_res =
            super::flush_expired_mobile_devices_detailed(&db, &state, &base, 4000, None, true)
                .await;
        assert!(matches!(backoff_res, Ok(false)));
        assert!(state.take_expired_mobile_device_ids().is_empty());
        assert!(state.take_revoked_cleanup_ids(false).contains(&expired_id));

        state.record_expired_mobile_device_ids(vec![expired_id.clone()]);
        state.defer_expired_revoked_cleanup_ids(std::slice::from_ref(&expired_id));
        assert!(!state.has_pending_expired_or_revoked_cleanup(true));
        assert!(state.has_pending_expired_or_revoked_cleanup(false));
        assert!(state.take_expired_mobile_device_ids().is_empty());
        assert!(state.take_revoked_cleanup_ids(false).contains(&expired_id));

        let legacy_id = "legacy-revoke-all-ro".to_string();
        state.record_expired_mobile_device_ids(vec![legacy_id.clone()]);
        let revoke_ro =
            super::revoke_all_devices_and_hold_with_state(&db, &state, None, &base, 4000).await;
        assert!(matches!(revoke_ro, Ok(Some(_))));
        assert!(state.take_expired_mobile_device_ids().is_empty());
        assert!(
            db.list_revoked_mobile_device_ids()
                .expect("list revoked after ro revoke-all")
                .contains(&legacy_id)
        );
        let backoff_after_all =
            super::flush_expired_mobile_devices_detailed(&db, &state, &base, 4000, None, true)
                .await;
        assert!(matches!(backoff_after_all, Ok(false)));

        let mut rw = std::fs::metadata(&base).expect("stat").permissions();
        rw.set_mode(0o755);
        std::fs::set_permissions(&base, rw).expect("chmod writable");

        let revoke_rw =
            super::revoke_all_devices_and_hold_with_state(&db, &state, None, &base, 4000).await;
        assert!(matches!(revoke_rw, Ok(None)));
        assert!(state.take_revoked_cleanup_ids(false).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }
}
