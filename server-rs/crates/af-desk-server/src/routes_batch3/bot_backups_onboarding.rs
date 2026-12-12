use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use af_desk_db::DbError;
use af_desk_db::storage_maintenance::verify_sqlite_snapshot_readonly;
use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_redact::redact_sensitive_text_untruncated;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::auth::IngressMode;
use crate::config::HostMode;
use crate::event_hub::sync_db_events_and_notify;
use crate::host_adopt::{
    HostAdoptErrorCode, read_db_safety_snapshot, sanitize_and_verify_restored_desk_db,
};
use crate::routes_batch1::{Batch1Context, db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::bot_templates::first_chat_proposal_for_template;
use crate::routes_batch3::connectors_runtime::{
    parse_persistence_mode, resolve_vault, safe_connector_http_request,
    validate_connector_endpoint_url,
};
use crate::routes_wave0::json_response_opts;

const MAX_RETAINED_BACKUPS: usize = 10;

fn trimmed_str(body: &Value, key: &str) -> Option<String> {
    body.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn parse_optional_json_object(
    ctx: &Batch3Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let trimmed = std::str::from_utf8(ctx.body).unwrap_or("").trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let parsed: Value = serde_json::from_slice(ctx.body).map_err(|_| {
        Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "Request body must be valid JSON",
        ))
    })?;
    if !parsed.is_object() {
        return Err(Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "Request body must be a JSON object",
        )));
    }
    Ok(parsed)
}

fn onboarding_guard(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    if ctx.actor == "mobile:readonly" {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile session cannot modify bot onboarding",
        ));
    }
    reject_blocked_host_mode(ctx)
}

fn require_local_owner(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    if matches!(ctx.ingress_mode, IngressMode::Local) && ctx.actor.starts_with("desktop_owner:") {
        return None;
    }
    Some(ctx.err(
        StatusCode::FORBIDDEN,
        "local_confirmation_required",
        "Local Desk owner session required for backup restore",
    ))
}

fn reject_blocked_host_mode(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    let (code, msg) = match ctx.host_state.current_mode() {
        HostMode::Normal => return None,
        HostMode::BootHold => (
            "host_boot_hold",
            "Operation is blocked while host is in boot-hold mode",
        ),
        HostMode::Quarantine | HostMode::Adopting => (
            "host_mode_blocked",
            "Operation is blocked in current host mode",
        ),
    };
    Some(ctx.err(StatusCode::CONFLICT, code, msg))
}

fn validate_backup_file_name(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.starts_with('.')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
        || !trimmed.ends_with(".db")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("fileName must be a safe backup *.db filename without path separators");
    }
    Ok(trimmed.to_string())
}

fn scan_disk_backups(backups_dir: &Path, cached: &[Value]) -> Vec<(u64, String, Value)> {
    let mut cached_by_name: BTreeMap<String, Value> = BTreeMap::new();
    for item in cached {
        if let Some(name) = item.get("fileName").and_then(Value::as_str) {
            cached_by_name.insert(name.to_string(), item.clone());
        }
    }

    let Ok(dir_meta) = fs::symlink_metadata(backups_dir) else {
        return Vec::new();
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(ToString::to_string)
        else {
            continue;
        };
        if !name.starts_with("backup-") || !name.ends_with(".db") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let backup_id = name
            .strip_prefix("backup-")
            .and_then(|s| s.strip_suffix(".db"))
            .unwrap_or(&name)
            .to_string();
        let (integrity_ok, foreign_keys_ok) = match cached_by_name.get(&name) {
            Some(entry) => (
                entry
                    .get("integrityOk")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                entry
                    .get("foreignKeysOk")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            ),
            None => verify_sqlite_snapshot_readonly(&path, false)
                .map(|v| (v.integrity_ok, v.foreign_keys_ok))
                .unwrap_or((false, false)),
        };
        out.push((
            modified_ms,
            name.clone(),
            json!({
                "backupId": backup_id,
                "ok": integrity_ok && foreign_keys_ok,
                "fileName": name,
                "byteLen": meta.len(),
                "modifiedAt": modified_ms,
                "integrityOk": integrity_ok,
                "foreignKeysOk": foreign_keys_ok,
            }),
        ));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    out.truncate(MAX_RETAINED_BACKUPS);
    out
}

pub(crate) async fn handle_list_bot_backups(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let cached = ctx
        .state
        .bot_backups
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let backups_dir = ctx.data_dir.join("backups");
    let cached_scan = cached.clone();
    let scanned =
        tokio::task::spawn_blocking(move || scan_disk_backups(&backups_dir, &cached_scan))
            .await
            .unwrap_or_default();
    let items: Vec<Value> = if !scanned.is_empty() {
        scanned.into_iter().map(|(_, _, val)| val).collect()
    } else if ctx.db.db_path().is_none() {
        cached
    } else {
        Vec::new()
    };

    json_response_opts(
        StatusCode::OK,
        &json!({ "backups": items }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn map_backup_meta_err(err: std::io::Error, msg: &str) -> (StatusCode, &'static str, String) {
    if err.kind() == std::io::ErrorKind::NotFound {
        (
            StatusCode::NOT_FOUND,
            "backup_not_found",
            "Backup file not found".to_string(),
        )
    } else {
        (
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            msg.to_string(),
        )
    }
}

fn resolve_verified_backup_file(
    data_dir: &Path,
    file_name: &str,
) -> Result<(PathBuf, u64), (StatusCode, &'static str, String)> {
    let backups_dir = data_dir.join("backups");
    let dir_meta = fs::symlink_metadata(&backups_dir)
        .map_err(|err| map_backup_meta_err(err, "Backups directory is inaccessible"))?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            "Backups directory must not be a symlink".to_string(),
        ));
    }
    let backup_path = backups_dir.join(file_name);
    let meta = fs::symlink_metadata(&backup_path)
        .map_err(|err| map_backup_meta_err(err, "Backup file is inaccessible"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            "Backup file must be a regular non-symlink file".to_string(),
        ));
    }
    let canon_dir = fs::canonicalize(&backups_dir).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            "Failed to resolve backups directory".to_string(),
        )
    })?;
    let canon_file = fs::canonicalize(&backup_path).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            "Failed to resolve backup file".to_string(),
        )
    })?;
    if !canon_file.starts_with(&canon_dir) {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            "Backup file must stay within backups directory".to_string(),
        ));
    }
    Ok((canon_file, meta.len()))
}

pub(crate) async fn handle_restore_bot_backup(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(resp) = require_local_owner(ctx) {
        return resp;
    }
    if let Some(resp) = reject_blocked_host_mode(ctx) {
        return resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    if ctx.raw_query.is_some_and(|query| !query.is_empty())
        || body.as_object().is_some_and(|fields| {
            fields
                .keys()
                .any(|key| !matches!(key.as_str(), "fileName" | "backupId"))
        })
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_restore_request",
            "Only a full Desk database restore is supported. Specify fileName or backupId without a scope.",
        );
    }
    let raw_name = trimmed_str(&body, "fileName")
        .or_else(|| trimmed_str(&body, "backupId").map(|id| format!("backup-{id}.db")));
    let Some(raw_file_name) = raw_name else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_restore_request",
            "fileName or backupId is required",
        );
    };
    let file_name = match validate_backup_file_name(&raw_file_name) {
        Ok(name) => name,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_restore_request", msg),
    };

    let (backup_path, byte_len) = match resolve_verified_backup_file(ctx.data_dir, &file_name) {
        Ok(pair) => pair,
        Err((status, code, msg)) => return ctx.err(status, code, &msg),
    };

    let _exclusive = ctx.state.storage_gate.lock_exclusive().await;
    if let Err(err) = ctx
        .state
        .disk_guard
        .ensure_free_space(ctx.data_dir, byte_len)
    {
        return ctx.err(
            StatusCode::INSUFFICIENT_STORAGE,
            "insufficient_storage",
            &err.message,
        );
    }

    let restore_res = run_db(ctx.db, move |db| {
        let report =
            db.restore_from_verified_backup_staged(&backup_path, |live_db, staged_db| {
                let live_snapshot =
                    read_db_safety_snapshot(live_db).map_err(|err| DbError::Conflict {
                        code: "backup_restore_failed",
                        message: err.message,
                    })?;
                sanitize_and_verify_restored_desk_db(
                    staged_db,
                    &live_snapshot.epochs,
                    live_snapshot.estop_active,
                    live_snapshot.estop_epoch,
                    now_millis(),
                )
                .map_err(|err| match err.code {
                    HostAdoptErrorCode::AdoptVerificationFailed => DbError::Conflict {
                        code: "backup_verification_failed",
                        message: err.message,
                    },
                    _ => DbError::InvalidInput {
                        code: "backup_restore_failed",
                        message: err.message,
                    },
                })
            })?;
        let (estop_active, _, estop_epoch) = db.get_estop_state()?;
        Ok((report, estop_active, estop_epoch))
    })
    .await;

    match restore_res {
        Ok((report, estop_active, estop_epoch)) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "restored": true,
                    "fileName": file_name,
                    "byteLen": byte_len,
                    "sqliteSanitization": report,
                    "postRestoreState": {
                        "estopActive": estop_active,
                        "estopEpoch": estop_epoch,
                    },
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => db_error_response(err, b1),
    }
}

async fn load_active_bot_for_onboarding(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
    bot_id: &str,
    estop_msg: &'static str,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let bid_lookup = bot_id.to_string();
    run_db(ctx.db, move |db| {
        let (estop_active, _) = db.get_estop()?;
        if estop_active {
            return Err(DbError::Conflict {
                code: "E_ESTOP",
                message: estop_msg.to_string(),
            });
        }
        let bot = db.get_bot(&bid_lookup)?;
        if bot.get("state").and_then(Value::as_str) == Some("archived") {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid_lookup} is archived"),
            });
        }
        Ok(bot)
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, b1)))
}

pub(crate) async fn handle_accept_first_chat_onboarding(
    bot_id: String,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(resp) = onboarding_guard(ctx) {
        return resp;
    }
    let body = match parse_optional_json_object(ctx) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let requested_template_id = trimmed_str(&body, "templateId");

    let bot = match load_active_bot_for_onboarding(
        ctx,
        b1,
        &bot_id,
        "Onboarding blocked while E-Stop is active",
    )
    .await
    {
        Ok(b) => b,
        Err(resp) => return *resp,
    };

    let resolved_template_id =
        requested_template_id.or_else(|| trimmed_str(&bot, "originTemplateId"));
    let Some(spec) = resolved_template_id
        .as_deref()
        .and_then(first_chat_proposal_for_template)
    else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "proposal_not_found",
            "First chat proposal unavailable",
        );
    };

    let canonical_bot_id = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(&bot_id)
        .to_string();
    let accept_res = run_db(ctx.db, move |db| {
        db.accept_first_chat_onboarding_routine(
            &canonical_bot_id,
            &spec.routine_id,
            &spec.title,
            &spec.prompt_md,
            &spec.cron,
            spec.schedule_mode,
        )
    })
    .await;

    match accept_res {
        Ok(payload) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            let status = if payload
                .get("alreadyExisted")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            let response_body = json!({
                "accepted": payload["accepted"],
                "botId": payload["botId"],
                "routineId": payload["routineId"],
                "paused": payload["paused"],
                "state": payload["state"],
                "cron": payload["cron"],
                "title": payload["title"],
            });
            json_response_opts(status, &response_body, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, b1),
    }
}

fn parse_mcp_headers(body: &Value) -> Result<Vec<(String, String)>, &'static str> {
    let Some(raw_headers) = body.get("headers") else {
        return Ok(Vec::new());
    };
    if raw_headers.is_null() {
        return Ok(Vec::new());
    }
    let Some(obj) = raw_headers.as_object() else {
        return Err("headers must be a JSON object of string values");
    };
    let mut out = Vec::with_capacity(obj.len());
    for (k, v) in obj {
        let name = k.trim();
        let Some(val) = v.as_str() else {
            return Err("headers values must be strings");
        };
        if name.is_empty()
            || name.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
            || val.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
        {
            return Err("headers must not be empty or contain CR, LF, or NUL");
        }
        out.push((name.to_string(), val.to_string()));
    }
    Ok(out)
}

fn scrub_connector_error_text(raw: &str, headers: &[(String, String)]) -> String {
    let mut scrubbed = redact_sensitive_text_untruncated(raw);
    for (_, val) in headers {
        let trimmed = val.trim();
        if trimmed.len() >= 4 {
            scrubbed = scrubbed.replace(trimmed, "[REDACTED]");
        }
    }
    scrubbed
}

fn parse_mcp_initialize_capabilities(raw_body: &str) -> Option<Value> {
    let trimmed = raw_body.trim();
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed)
        && let Some(caps) = parsed.pointer("/result/capabilities")
    {
        return Some(caps.clone());
    }
    for line in trimmed.lines() {
        if let Some(data) = line.strip_prefix("data:")
            && let Ok(parsed) = serde_json::from_str::<Value>(data.trim())
            && let Some(caps) = parsed.pointer("/result/capabilities")
        {
            return Some(caps.clone());
        }
    }
    None
}

struct ParsedMcpConnectorInput {
    connector_id: String,
    url: String,
    headers: Vec<(String, String)>,
    protocol_version: Option<String>,
    verified_read_only: bool,
    persistence_mode: crate::vault::PersistenceMode,
    serialized_cfg: String,
    manifest_sha: String,
}

fn parse_mcp_connector_input(
    body: &Value,
    ctx: &Batch3Context<'_>,
) -> Result<ParsedMcpConnectorInput, (StatusCode, &'static str, String)> {
    let err_bad = |code: &'static str, msg: &str| (StatusCode::BAD_REQUEST, code, msg.to_string());
    let connector_id = trimmed_str(body, "connectorId")
        .ok_or_else(|| err_bad("invalid_mcp_connector", "connectorId is required"))?;
    if connector_id.len() > 128
        || !connector_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(err_bad(
            "invalid_mcp_connector",
            "connectorId must be 1..=128 characters of [a-zA-Z0-9._-]",
        ));
    }
    if connector_id == "desk" {
        return Err(err_bad(
            "reserved_connector_id",
            "Connector id 'desk' is reserved for the local Desk MCP server",
        ));
    }
    let url = trimmed_str(body, "url")
        .ok_or_else(|| err_bad("invalid_mcp_connector", "url is required"))?;
    validate_connector_endpoint_url(&url, ctx)
        .map_err(|msg| (StatusCode::FORBIDDEN, "ssrf_blocked", msg))?;
    let headers = parse_mcp_headers(body).map_err(|msg| err_bad("invalid_mcp_connector", msg))?;
    let protocol_version = trimmed_str(body, "protocolVersion");
    let verified_read_only = body
        .get("verifiedReadOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let persistence_mode =
        parse_persistence_mode(body).map_err(|msg| err_bad("invalid_mcp_connector", &msg))?;

    let mut config_obj = Map::new();
    config_obj.insert("serverId".to_string(), json!(connector_id));
    config_obj.insert("url".to_string(), json!(url));
    if !headers.is_empty() {
        let headers_obj: Map<String, Value> = headers
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        config_obj.insert("headers".to_string(), Value::Object(headers_obj));
    }
    if let Some(ref proto) = protocol_version {
        config_obj.insert("protocolVersion".to_string(), json!(proto));
    }
    let serialized_cfg = serde_json::to_string(&Value::Object(config_obj)).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "serialize_failed",
            e.to_string(),
        )
    })?;
    let manifest_sha = if let Some(explicit) = trimmed_str(body, "toolManifestSha256") {
        if explicit.len() != 64
            || !explicit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(err_bad(
                "invalid_mcp_connector",
                "toolManifestSha256 must be a 64-character lowercase hex string",
            ));
        }
        explicit
    } else {
        sha256_lower_hex(serialized_cfg.as_bytes())
    };
    Ok(ParsedMcpConnectorInput {
        connector_id,
        url,
        headers,
        protocol_version,
        verified_read_only,
        persistence_mode,
        serialized_cfg,
        manifest_sha,
    })
}

pub(crate) async fn handle_register_bot_mcp_connector(
    bot_id: String,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(resp) = onboarding_guard(ctx) {
        return resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let ParsedMcpConnectorInput {
        connector_id,
        url,
        headers,
        protocol_version,
        verified_read_only,
        persistence_mode,
        serialized_cfg,
        manifest_sha,
    } = match parse_mcp_connector_input(&body, ctx) {
        Ok(parsed) => parsed,
        Err((status, code, msg)) => return ctx.err(status, code, &msg),
    };

    let bot = match load_active_bot_for_onboarding(
        ctx,
        b1,
        &bot_id,
        "MCP connector registration blocked while E-Stop is active",
    )
    .await
    {
        Ok(b) => b,
        Err(resp) => return *resp,
    };
    let canonical_bot_id = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(&bot_id)
        .to_string();

    let vault = resolve_vault(ctx);
    let vault_key = format!("mcp.{canonical_bot_id}.{connector_id}");
    let vault_ref = format!("vault:{vault_key}");
    if let Err(err) = vault.set_secret(&vault_key, &serialized_cfg, persistence_mode) {
        let msg = scrub_connector_error_text(&err.to_string(), &headers);
        return ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "vault_write_failed",
            &msg,
        );
    }

    let bid_write = canonical_bot_id.clone();
    let cid_write = connector_id.clone();
    let sha_write = manifest_sha.clone();
    let vref_write = vault_ref.clone();
    if let Err(err) = run_db(ctx.db, move |db| {
        db.upsert_bot_mcp_connection(
            &bid_write,
            &cid_write,
            &sha_write,
            verified_read_only,
            &vref_write,
        )
    })
    .await
    {
        let _ = vault.delete_secret(&vault_key);
        return db_error_response(err, b1);
    }

    sync_db_events_and_notify(ctx.db, ctx.realtime).await;

    let mut probe_headers = headers.clone();
    probe_headers.push(("Content-Type".to_string(), "application/json".to_string()));
    probe_headers.push((
        "Accept".to_string(),
        "application/json, text/event-stream".to_string(),
    ));
    if let Some(ref proto) = protocol_version {
        probe_headers.push(("Mcp-Protocol-Version".to_string(), proto.clone()));
    }
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": protocol_version.as_deref().unwrap_or("2025-03-26"),
            "capabilities": {},
            "clientInfo": { "name": "agentflow-desk", "version": "1.0.0" }
        }
    });
    let init_payload = init_req.to_string();
    let probe_res =
        safe_connector_http_request("POST", &url, &probe_headers, Some(&init_payload), ctx).await;
    let mut out = json!({
        "ok": true,
        "botId": canonical_bot_id,
        "connectorId": connector_id,
        "vaultRef": vault_ref,
        "toolManifestSha256": manifest_sha,
        "verifiedReadOnly": verified_read_only,
    });
    if let Some(obj) = out.as_object_mut() {
        match probe_res {
            Ok(resp) if (200..300).contains(&resp.status) => {
                let body_text = String::from_utf8_lossy(&resp.body);
                let caps = parse_mcp_initialize_capabilities(&body_text).unwrap_or(json!({}));
                obj.insert("discovered".to_string(), json!(true));
                obj.insert("capabilities".to_string(), caps);
            }
            Ok(resp) => {
                let msg = scrub_connector_error_text(
                    &format!("MCP discovery returned HTTP {}", resp.status),
                    &headers,
                );
                obj.insert("discovered".to_string(), json!(false));
                obj.insert("discoveryError".to_string(), json!(msg));
            }
            Err(err) => {
                let msg = scrub_connector_error_text(&err.message, &headers);
                obj.insert("discovered".to_string(), json!(false));
                obj.insert("discoveryError".to_string(), json!(msg));
            }
        }
    }
    json_response_opts(StatusCode::CREATED, &out, ctx.csp_host, ctx.skip_csp)
}
