use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use af_desk_db::DbError;
use af_desk_db::memory_restore_review::{ERR_INVALID_UNFORGET_REQUEST, UnforgetItemRef};
use af_desk_db::storage_maintenance::verify_sqlite_snapshot_readonly;
use af_desk_db::write::sha256_lower_hex;
use af_redact::redact_sensitive_text_untruncated;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::auth::IngressMode;
use crate::config::HostMode;
use crate::event_hub::sync_db_events_and_notify;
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
    _b1: &Batch1Context<'_>,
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
    let raw_name = body
        .as_object()
        .filter(|fields| fields.len() == 1 && ctx.raw_query.is_none_or(str::is_empty))
        .and_then(|_| {
            trimmed_str(&body, "fileName")
                .or_else(|| trimmed_str(&body, "backupId").map(|id| format!("backup-{id}.db")))
        });
    let Some(raw_file_name) = raw_name else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_restore_request",
            "Full restore requires exactly one fileName or backupId and no scope.",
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
    let header_ok = {
        use std::io::Read as _;
        let mut hdr = [0u8; 16];
        byte_len >= 16
            && fs::File::open(&backup_path)
                .and_then(|mut f| f.read_exact(&mut hdr))
                .is_ok()
            && &hdr == b"SQLite format 3\0"
    };
    if !header_ok {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_backup_file",
            "Backup file is not a valid SQLite database",
        );
    }

    ctx.err(
        StatusCode::CONFLICT,
        "offline_restore_required",
        &format!(
            "Online backup restore is disabled per §26.4; stop the Desk server and run offline restore under desk.server.lock: af-desk-host host restore --backup {file_name}"
        ),
    )
}

fn resolve_memory_restore_backup(
    ctx: &Batch3Context<'_>,
    body: &Value,
    allowed: &[&str],
) -> Result<PathBuf, Box<Response<Full<Bytes>>>> {
    let invalid =
        |msg: &str| Box::new(ctx.err(StatusCode::BAD_REQUEST, ERR_INVALID_UNFORGET_REQUEST, msg));
    let Some(fields) = body.as_object() else {
        return Err(invalid("Request body must be a JSON object"));
    };
    if fields.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(invalid("Request body has an unsupported field"));
    }
    let file_name = trimmed_str(body, "fileName");
    let backup_id = trimmed_str(body, "backupId");
    let raw = match (file_name, backup_id) {
        (Some(name), None) => name,
        (None, Some(id)) => format!("backup-{id}.db"),
        _ => return Err(invalid("Exactly one of fileName or backupId is required")),
    };
    let file_name = validate_backup_file_name(&raw).map_err(invalid)?;
    resolve_verified_backup_file(ctx.data_dir, &file_name)
        .map(|(path, _)| path)
        .map_err(|(status, code, msg)| Box::new(ctx.err(status, code, &msg)))
}

pub(crate) async fn handle_preview_backup_forgotten_memory(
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
    let backup_path = match resolve_memory_restore_backup(ctx, &body, &["fileName", "backupId"]) {
        Ok(path) => path,
        Err(resp) => return *resp,
    };
    match run_db(ctx.db, move |db| {
        db.preview_forgotten_memory_in_backup(&backup_path)
    })
    .await
    {
        Ok(preview) => json_response_opts(StatusCode::OK, &preview, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, b1),
    }
}

pub(crate) async fn handle_unforget_backup_memory(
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
    let backup_path =
        match resolve_memory_restore_backup(ctx, &body, &["fileName", "backupId", "items"]) {
            Ok(path) => path,
            Err(resp) => return *resp,
        };
    let items: Vec<UnforgetItemRef> = match body
        .get("items")
        .cloned()
        .map(serde_json::from_value::<Vec<UnforgetItemRef>>)
    {
        Some(Ok(items)) => items,
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                ERR_INVALID_UNFORGET_REQUEST,
                "items must be an array of { botId, noteId }",
            );
        }
    };
    let res = run_db(ctx.db, move |db| {
        db.unforget_memory_from_backup(&backup_path, &items)
    })
    .await;
    match res {
        Ok(result) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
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
    let undo = match vault.set_secret_with_undo(&vault_key, &serialized_cfg, persistence_mode) {
        Ok((_, undo)) => undo,
        Err(err) => {
            let msg = scrub_connector_error_text(&err.to_string(), &headers);
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "vault_write_failed",
                &msg,
            );
        }
    };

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
        vault.undo_write(undo);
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::{Request, StatusCode};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::net::TcpStream;
    use tokio::sync::oneshot;

    use crate::config::{Config, HostMode};
    use crate::host_adopt::{
        HostAdoptErrorCode, OfflineBackupRestoreOptions, restore_backup_offline,
    };
    use crate::host_cli::{CliDeps, execute as execute_host_cli};
    use crate::server::spawn_server_with_isolated_discovery;

    const TOKEN: &str = "bots-817-memory-tombstone-e2e-token-0123456789abcdef";
    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-817-e2e-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir temp root");
        dir
    }

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
    }

    struct Harness {
        port: u16,
        data_dir: PathBuf,
        root: PathBuf,
        stop: oneshot::Sender<()>,
        stopped: oneshot::Receiver<()>,
    }

    impl Harness {
        async fn start_at(root: PathBuf) -> Self {
            let lock_home = root.join("home");
            let data_dir = root.join("data");
            let discovery_home = root.join("discovery-home");
            let discovery_bin = root.join("discovery-bin");
            fs::create_dir_all(&lock_home).expect("lock home");
            fs::create_dir_all(&data_dir).expect("data dir");
            fs::create_dir_all(&discovery_home).expect("discovery home");
            fs::create_dir_all(&discovery_bin).expect("discovery bin");

            let config = Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
                version: "0.7.14-817".to_string(),
                instance_id: "817-inst".to_string(),
                attach_port: None,
                headless_host: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            };
            let (ready, started) = oneshot::channel();
            let (stop, stop_requested) = oneshot::channel();
            let (exited, stopped) = oneshot::channel();
            std::thread::spawn(move || {
                let process = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("server runtime");
                process.block_on(async move {
                    let server = spawn_server_with_isolated_discovery(
                        config,
                        discovery_home,
                        discovery_bin,
                        true,
                    )
                    .await
                    .expect("spawn test server");
                    server.set_test_disk_free_bytes(Some(4u64 * 1024 * 1024 * 1024));
                    let _ = ready.send(server.local_addr.port());
                    let _ = stop_requested.await;
                    server.shutdown().await;
                });
                drop(process);
                let _ = exited.send(());
            });
            Self {
                port: started.await.expect("server started"),
                data_dir,
                root,
                stop,
                stopped,
            }
        }

        fn port(&self) -> u16 {
            self.port
        }

        async fn shutdown(self) {
            let _ = self.stop.send(());
            self.stopped.await.expect("server exited");
        }

        async fn shutdown_and_cleanup(self) {
            let root = self.root.clone();
            self.shutdown().await;
            let _ = fs::remove_dir_all(root);
        }
    }

    async fn req_json_with_token(
        port: u16,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"));
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let bytes = if let Some(val) = body {
            builder = builder.header("content-type", "application/json");
            Bytes::from(serde_json::to_vec(&val).expect("serialize body"))
        } else {
            Bytes::new()
        };
        let req = builder.body(Full::new(bytes)).expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let collected = resp.into_body().collect().await.expect("collect body");
        let val: Value = serde_json::from_slice(&collected.to_bytes()).unwrap_or(Value::Null);
        (status, val)
    }

    async fn req_json(
        port: u16,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        req_json_with_token(port, method, path, Some(TOKEN), body).await
    }

    fn deleted_history_state(data_dir: &std::path::Path) -> (String, bool, i64) {
        let conn = af_desk_db::rusqlite::Connection::open(data_dir.join("agentflow.db"))
            .expect("open restored db");
        conn.query_row(
            "SELECT
                 (SELECT state FROM p4_rooms WHERE room_id = 'room-2977'),
                 (SELECT archived_at IS NOT NULL FROM bot_conversations
                  WHERE conversation_id = 'conv-2977'),
                 (SELECT COUNT(*) FROM blob_pin
                  WHERE kind = 'chat_message' AND owner_id IN ('room-2977', 'conv-2977'))",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("read deleted history state")
    }

    fn purge_and_expect_history_gone(data_dir: &std::path::Path) {
        let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open restored db");
        for _ in 0..4 {
            db.run_history_purge_batch(50).expect("purge batch");
        }
        db.with_conn(|conn| {
            let left: i64 = conn.query_row(
                "SELECT (SELECT COUNT(*) FROM p4_room_messages WHERE room_id = 'room-2977')
                      + (SELECT COUNT(*) FROM bot_chat_messages
                         WHERE conversation_id = 'conv-2977')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(left, 0);
            Ok(())
        })
        .expect("purged rows stay purged");
        db.close().expect("close restored db");
    }

    #[tokio::test]
    async fn restored_backup_keeps_deleted_rooms_and_bot_conversations_deleted() {
        let root = temp_root("restore-keeps-deletions");
        let h = Harness::start_at(root.clone()).await;
        let data_dir = h.data_dir.clone();
        let lock_home = root.join("home");

        let (st, bind) = req_json(
            h.port(),
            "PUT",
            "/api/bots/provider-bindings/bind-2977",
            Some(json!({
                "harness": "codex",
                "model": "gpt-5",
                "authMode": "host_cli_login"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{bind}");
        let (st, bot) = req_json(
            h.port(),
            "POST",
            "/api/bots",
            Some(json!({
                "displayName": "Purge Bot",
                "slug": "purge-bot",
                "role": "Assistant",
                "bindingId": "bind-2977"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
        let bot_id = bot["bot"]["botId"].as_str().expect("botId").to_string();
        let (st, room) = req_json(
            h.port(),
            "POST",
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-2977",
                "name": "Purge Room",
                "mode": "coordinator",
                "members": [bot_id],
                "autoRun": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{room}");

        let seed = af_desk_db::rusqlite::Connection::open(data_dir.join("agentflow.db"))
            .expect("open live db");
        seed.execute_batch(&format!(
            "PRAGMA busy_timeout = 5000;
             INSERT INTO bot_conversations (conversation_id, bot_id, created_at, updated_at)
             VALUES ('conv-2977', '{bot_id}', 1, 1);
             INSERT INTO bot_chat_messages
                 (message_id, conversation_id, bot_id, seq, role, content, created_at)
             VALUES ('msg-bot-2977', 'conv-2977', '{bot_id}', 1, 'user', 'BOT-2977', 1);
             INSERT INTO p4_room_messages
                 (msg_id, room_id, origin_class, author_ref, taint, body_ref, body_text,
                  body_sha256, created_at, seq_order)
             VALUES ('msg-room-2977', 'room-2977', 'owner', 'owner', 0, 'ref-2977', 'ROOM-2977',
                     'sha-2977', 1, 1);
             INSERT INTO temp_blob (id, relpath, kind, expires_ms, created_at)
             VALUES ('blob-room-2977', 'chat-attachments/room-2977.txt', 'chat_attachment',
                     9999999999999, 1),
                    ('blob-bot-2977', 'chat-attachments/bot-2977.txt', 'chat_attachment',
                     9999999999999, 1);
             INSERT INTO blob_pin (blob_id, kind, owner_id, created_at)
             VALUES ('blob-room-2977', 'chat_message', 'room-2977', 1),
                    ('blob-bot-2977', 'chat_message', 'conv-2977', 1);"
        ))
        .expect("seed history and attachment pins");
        drop(seed);

        let (st, before) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
        assert_eq!(st, StatusCode::CREATED, "{before}");
        let (st, deleted_room) =
            req_json(h.port(), "DELETE", "/api/bots/rooms/room-2977", None).await;
        assert_eq!(st, StatusCode::OK, "{deleted_room}");
        let (st, deleted_conv) = req_json(
            h.port(),
            "DELETE",
            &format!("/api/bots/{bot_id}/conversations/conv-2977"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{deleted_conv}");
        let (st, after) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
        assert_eq!(st, StatusCode::CREATED, "{after}");
        h.shutdown().await;

        let restore = |backup: &Value| {
            let name = backup["fileName"].as_str().expect("fileName");
            let mut opts = OfflineBackupRestoreOptions::new(
                data_dir.clone(),
                data_dir.join("backups").join(name),
            );
            opts.lock_home = Some(lock_home.clone());
            opts.migrations_dir = Some(migrations_dir());
            restore_backup_offline(opts).expect("offline restore");
        };

        restore(&before);
        assert_eq!(
            deleted_history_state(&data_dir),
            ("ARCHIVED".to_string(), true, 0)
        );

        let h = Harness::start_at(root.clone()).await;
        let (st, rooms) = req_json(h.port(), "GET", "/api/bots/rooms", None).await;
        assert_eq!(st, StatusCode::OK, "{rooms}");
        assert!(
            rooms["rooms"]
                .as_array()
                .expect("rooms array")
                .iter()
                .all(|r| r["roomId"] != "room-2977"),
            "{rooms}"
        );
        let (st, gone_room) = req_json(h.port(), "GET", "/api/bots/rooms/room-2977", None).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{gone_room}");
        let (st, messages) = req_json(
            h.port(),
            "GET",
            &format!("/api/bots/{bot_id}/messages?conversationId=conv-2977"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{messages}");
        assert_eq!(messages["messages"], json!([]), "{messages}");
        h.shutdown().await;

        purge_and_expect_history_gone(&data_dir);
        restore(&before);
        purge_and_expect_history_gone(&data_dir);

        for name in ["agentflow.db", "agentflow.db-wal", "agentflow.db-shm"] {
            let _ = fs::remove_file(data_dir.join(name));
        }
        restore(&after);
        assert_eq!(
            deleted_history_state(&data_dir),
            ("ARCHIVED".to_string(), true, 0)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn forgotten_memory_stays_absent_across_http_restore_and_restart_while_normal_memory_restores()
     {
        let root = temp_root("http-restore-restart");
        let h = Harness::start_at(root.clone()).await;

        let (st, bind_resp) = req_json(
            h.port(),
            "PUT",
            "/api/bots/provider-bindings/bind-c55",
            Some(json!({
                "harness": "codex",
                "model": "gpt-5",
                "authMode": "host_cli_login"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{bind_resp}");

        let (st, bot_resp) = req_json(
            h.port(),
            "POST",
            "/api/bots",
            Some(json!({
                "displayName": "Memory Guard Bot",
                "slug": "memory-guard-bot",
                "role": "Assistant",
                "bindingId": "bind-c55"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
        let bot_id = bot_resp["bot"]["botId"]
            .as_str()
            .expect("botId")
            .to_string();

        let (st, revoked_resp) = req_json(
            h.port(),
            "POST",
            &format!("/api/bots/{bot_id}/memory"),
            Some(json!({
                "noteId": "qax-revoked-note",
                "title": "Revoked Canary",
                "body": "QAXREVOKED secret memory content",
                "pinned": true,
                "priority": 10
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{revoked_resp}");

        let (st, normal_resp) = req_json(
            h.port(),
            "POST",
            &format!("/api/bots/{bot_id}/memory"),
            Some(json!({
                "noteId": "qax-normal-note",
                "title": "Normal Memory",
                "body": "QAXNORMAL retained memory content",
                "pinned": false,
                "priority": 5
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{normal_resp}");

        let projected_dir = h.data_dir.join("bots").join(&bot_id);
        fs::create_dir_all(&projected_dir).expect("mkdir projected bot dir");
        let projected_memory = projected_dir.join("MEMORY.md");
        fs::write(&projected_memory, "QAXREVOKED stale disk projection")
            .expect("write stale memory");

        let (st, prep_before) = req_json(
            h.port(),
            "POST",
            &format!("/api/bots/{bot_id}/turns/prepare"),
            Some(json!({
                "conversationId": "conv-e2e-1",
                "turnKey": "turn-before",
                "userText": "remember"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prep_before}");
        assert!(
            prep_before["memoryRenderedText"]
                .as_str()
                .unwrap_or("")
                .contains("QAXREVOKED")
        );
        let cached_key_before = prep_before["cacheKey"].clone();

        let (st, backup_resp) =
            req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
        assert_eq!(st, StatusCode::CREATED, "{backup_resp}");
        let file_name = backup_resp["fileName"]
            .as_str()
            .expect("fileName")
            .to_string();

        let (st, preview_list) = req_json(h.port(), "GET", "/api/bots/backups", None).await;
        assert_eq!(st, StatusCode::OK, "{preview_list}");
        let preview_entry = preview_list["backups"]
            .as_array()
            .expect("backups preview array")
            .iter()
            .find(|b| b["fileName"].as_str() == Some(&file_name))
            .expect("backup preview entry");
        assert_eq!(preview_entry["integrityOk"], true);
        assert_eq!(preview_entry["foreignKeysOk"], true);

        let (st, forget_resp) = req_json(
            h.port(),
            "DELETE",
            &format!("/api/bots/{bot_id}/memory/qax-revoked-note?expectedRev=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{forget_resp}");
        assert_eq!(forget_resp["ok"], true);

        let (st, list_after_forget) = req_json(
            h.port(),
            "GET",
            &format!("/api/bots/{bot_id}/memory?includeInactive=true"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list_after_forget}");
        let notes_after_forget = list_after_forget["notes"].as_array().expect("notes array");
        assert_eq!(notes_after_forget.len(), 1);
        assert_eq!(notes_after_forget[0]["noteId"], "qax-normal-note");

        let (st, unauth_restore) = req_json_with_token(
            h.port(),
            "POST",
            "/api/bots/backups/restore",
            None,
            Some(json!({ "fileName": file_name })),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{unauth_restore}");
        assert!(projected_memory.exists());

        let (st, scoped_restore) = req_json(
            h.port(),
            "POST",
            "/api/bots/backups/restore",
            Some(json!({ "fileName": file_name, "scope": "bot" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{scoped_restore}");
        assert_eq!(scoped_restore["error"]["code"], "invalid_restore_request");
        assert!(projected_memory.exists());

        let (st, live_note_resp) = req_json(
            h.port(),
            "POST",
            &format!("/api/bots/{bot_id}/memory"),
            Some(json!({
                "noteId": "qax-live-before-ro-fail",
                "title": "Live Before Readonly Fail",
                "body": "MUST_STAY_WHEN_MEMORY_MD_LOCKED"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{live_note_resp}");

        let (st, online_rejected) = req_json(
            h.port(),
            "POST",
            "/api/bots/backups/restore",
            Some(json!({ "fileName": file_name })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{online_rejected}");
        assert_eq!(online_rejected["error"]["code"], "offline_restore_required");
        assert!(projected_memory.exists());

        let data_dir = h.data_dir.clone();
        let lock_home = root.join("home");
        let backup_file = data_dir.join("backups").join(&file_name);

        let mut running_opts =
            OfflineBackupRestoreOptions::new(data_dir.clone(), backup_file.clone());
        running_opts.lock_home = Some(lock_home.clone());
        running_opts.migrations_dir = Some(migrations_dir());
        let lock_err = restore_backup_offline(running_opts)
            .expect_err("offline restore must reject while Desk server holds desk.server.lock");
        assert_eq!(lock_err.code, HostAdoptErrorCode::ServerLockHeld);

        h.shutdown().await;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&projected_dir, fs::Permissions::from_mode(0o555))
                .expect("chmod readonly projected dir");
            let mut ro_opts =
                OfflineBackupRestoreOptions::new(data_dir.clone(), backup_file.clone());
            ro_opts.lock_home = Some(lock_home.clone());
            ro_opts.migrations_dir = Some(migrations_dir());
            let ro_err = restore_backup_offline(ro_opts)
                .expect_err("readonly projected dir must fail closed");
            fs::set_permissions(&projected_dir, fs::Permissions::from_mode(0o755))
                .expect("restore projected dir permissions");
            assert_eq!(ro_err.code, HostAdoptErrorCode::AdoptStagingFailed);
            assert!(ro_err.message.contains("projected_memory_cleanup_failed"));
            assert!(projected_memory.exists());

            let check_db =
                af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
                    .expect("reopen live db after failed offline restore");
            let notes = check_db
                .list_bot_memory_notes(&bot_id, true)
                .expect("list preserved live notes");
            assert!(
                notes
                    .iter()
                    .any(|n| n["noteId"] == "qax-live-before-ro-fail")
            );
            check_db.close().expect("close check db");
        }

        let cli_args = vec![
            "host".to_string(),
            "restore".to_string(),
            "--backup".to_string(),
            file_name.clone(),
            "--home".to_string(),
            data_dir.to_string_lossy().to_string(),
            "--lock-home".to_string(),
            lock_home.to_string_lossy().to_string(),
            "--json".to_string(),
        ];
        let cli_out = execute_host_cli(
            &cli_args,
            &CliDeps {
                skip_server_discovery: true,
                ..Default::default()
            },
        )
        .await;
        assert_eq!(
            cli_out.exit_code, 0,
            "stdout={} stderr={}",
            cli_out.stdout, cli_out.stderr
        );
        let restore_resp: Value =
            serde_json::from_str(&cli_out.stdout).expect("parse cli restore json");
        assert_eq!(restore_resp["ok"], true);
        assert_eq!(restore_resp["restored"], true);
        assert_eq!(
            restore_resp["memoryTombstoneSanitization"]["preservedTombstones"],
            1
        );
        assert_eq!(
            restore_resp["memoryTombstoneSanitization"]["purgedMemoryNotes"],
            1
        );
        assert_eq!(
            restore_resp["memoryTombstoneSanitization"]["clearedProjectedMemoryFiles"],
            1
        );
        assert!(!projected_memory.exists());

        let h2 = Harness::start_at(root.clone()).await;

        let (st, list_after_restore) = req_json(
            h2.port(),
            "GET",
            &format!("/api/bots/{bot_id}/memory?includeInactive=true"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list_after_restore}");
        let notes_after_restore = list_after_restore["notes"].as_array().expect("notes");
        assert_eq!(notes_after_restore.len(), 1);
        assert_eq!(notes_after_restore[0]["noteId"], "qax-normal-note");

        let (st, pack_after_restore) = req_json(
            h2.port(),
            "GET",
            &format!("/api/bots/{bot_id}/memory/pack"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pack_after_restore}");
        let pack_rendered = pack_after_restore["renderedText"].as_str().unwrap_or("");
        assert!(!pack_rendered.contains("QAXREVOKED"));
        assert!(pack_rendered.contains("QAXNORMAL"));

        let (st, prep_after_restore) = req_json(
            h2.port(),
            "POST",
            &format!("/api/bots/{bot_id}/turns/prepare"),
            Some(json!({
                "conversationId": "conv-e2e-1",
                "turnKey": "turn-after-restore",
                "userText": "remember again",
                "cachedKey": cached_key_before
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prep_after_restore}");
        assert_eq!(prep_after_restore["cacheHit"], false);
        assert!(
            prep_after_restore["memoryGeneration"].as_i64().unwrap_or(0)
                > prep_before["memoryGeneration"].as_i64().unwrap_or(0)
        );
        let turn_rendered = prep_after_restore["memoryRenderedText"]
            .as_str()
            .unwrap_or("");
        assert!(!turn_rendered.contains("QAXREVOKED"));
        assert!(turn_rendered.contains("QAXNORMAL"));
        assert_eq!(
            prep_after_restore["memoryNoteIds"],
            json!(["qax-normal-note"])
        );

        let (st, readd_err) = req_json(
            h2.port(),
            "POST",
            &format!("/api/bots/{bot_id}/memory"),
            Some(json!({
                "noteId": "qax-revoked-note",
                "title": "Attempt Resurrect",
                "body": "QAXREVOKED retry"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{readd_err}");
        assert_eq!(readd_err["error"]["code"], "note_forgotten");

        let (st, search_resp) = req_json(
            h2.port(),
            "GET",
            "/api/search/transcripts?q=QAXREVOKED",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{search_resp}");
        assert_eq!(
            search_resp["hits"]
                .as_array()
                .expect("transcript search hits array")
                .len(),
            0
        );

        let (st, owner_new_note) = req_json(
            h2.port(),
            "POST",
            &format!("/api/bots/{bot_id}/memory"),
            Some(json!({
                "noteId": "qax-owner-explicit-after-restore",
                "title": "Owner Explicit Post-Restore",
                "body": "QAXOWNER_EXPLICIT_DECISION"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{owner_new_note}");

        let session_dir = h2.data_dir.join("session-export");
        fs::create_dir_all(&session_dir).expect("mkdir session export");
        let (st, mat) = req_json(
            h2.port(),
            "POST",
            &format!("/api/bots/{bot_id}/home/materialize"),
            Some(json!({
                "sessionDir": session_dir.to_string_lossy()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{mat}");
        let mem_export =
            fs::read_to_string(mat["memoryPath"].as_str().expect("memoryPath")).expect("read");
        assert!(!mem_export.contains("QAXREVOKED"));
        assert!(mem_export.contains("QAXNORMAL"));
        assert!(mem_export.contains("QAXOWNER_EXPLICIT_DECISION"));
        let agents_export = fs::read_to_string(
            mat["sessionProjection"]["agentsMdPath"]
                .as_str()
                .expect("agentsMdPath"),
        )
        .expect("read AGENTS.md");
        assert!(!agents_export.contains("QAXREVOKED"));
        assert!(agents_export.contains("QAXNORMAL"));

        h2.shutdown().await;

        let h3 = Harness::start_at(root).await;

        let (st, list_restarted) = req_json(
            h3.port(),
            "GET",
            &format!("/api/bots/{bot_id}/memory?includeInactive=true"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list_restarted}");
        let notes_restarted = list_restarted["notes"].as_array().expect("notes");
        assert_eq!(notes_restarted.len(), 2);
        assert!(
            !notes_restarted
                .iter()
                .any(|n| n["noteId"] == "qax-revoked-note")
        );
        assert!(
            notes_restarted
                .iter()
                .any(|n| n["noteId"] == "qax-normal-note")
        );
        assert!(
            notes_restarted
                .iter()
                .any(|n| n["noteId"] == "qax-owner-explicit-after-restore")
        );

        let (st, pack_restarted) = req_json(
            h3.port(),
            "GET",
            &format!("/api/bots/{bot_id}/memory/pack"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pack_restarted}");
        let restarted_pack = pack_restarted["renderedText"].as_str().unwrap_or("");
        assert!(!restarted_pack.contains("QAXREVOKED"));
        assert!(restarted_pack.contains("QAXNORMAL"));
        assert!(restarted_pack.contains("QAXOWNER_EXPLICIT_DECISION"));

        let (st, prep_restarted) = req_json(
            h3.port(),
            "POST",
            &format!("/api/bots/{bot_id}/turns/prepare"),
            Some(json!({
                "conversationId": "conv-e2e-1",
                "turnKey": "turn-after-restart",
                "userText": "remember after restart"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prep_restarted}");
        let restarted_prompt = prep_restarted["memoryRenderedText"].as_str().unwrap_or("");
        assert!(!restarted_prompt.contains("QAXREVOKED"));
        assert!(restarted_prompt.contains("QAXNORMAL"));
        assert!(restarted_prompt.contains("QAXOWNER_EXPLICIT_DECISION"));
        let restarted_ids = prep_restarted["memoryNoteIds"]
            .as_array()
            .expect("memoryNoteIds");
        assert!(!restarted_ids.iter().any(|id| id == "qax-revoked-note"));
        assert!(restarted_ids.iter().any(|id| id == "qax-normal-note"));

        h3.shutdown_and_cleanup().await;
    }

    #[tokio::test]
    async fn http_two_hop_restore_across_missing_bot_backup_still_blocks_revoked_memory() {
        let root = temp_root("two-hop-http");
        let h = Harness::start_at(root.clone()).await;

        let (st, bot1_resp) = req_json(
            h.port(),
            "POST",
            "/api/bots",
            Some(json!({
                "displayName": "Bot One",
                "slug": "bot-one-two-hop",
                "role": "Assistant"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot1_resp}");

        let (st, backup0_resp) =
            req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
        assert_eq!(st, StatusCode::CREATED, "{backup0_resp}");
        let backup0_name = backup0_resp["fileName"]
            .as_str()
            .expect("backup0 fileName")
            .to_string();

        let (st, bot2_resp) = req_json(
            h.port(),
            "POST",
            "/api/bots",
            Some(json!({
                "displayName": "Bot Two",
                "slug": "bot-two-two-hop",
                "role": "Assistant"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot2_resp}");
        let bot2_id = bot2_resp["bot"]["botId"]
            .as_str()
            .expect("bot2 id")
            .to_string();

        let (st, _) = req_json(
            h.port(),
            "POST",
            &format!("/api/bots/{bot2_id}/memory"),
            Some(json!({
                "noteId": "bot2-revoked",
                "title": "Bot2 Revoked",
                "body": "QAXREVOKED_HTTP_HOP2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, _) = req_json(
            h.port(),
            "POST",
            &format!("/api/bots/{bot2_id}/memory"),
            Some(json!({
                "noteId": "bot2-normal",
                "title": "Bot2 Normal",
                "body": "QAXNORMAL_HTTP_HOP2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, backup1_resp) =
            req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
        assert_eq!(st, StatusCode::CREATED, "{backup1_resp}");
        let backup1_name = backup1_resp["fileName"]
            .as_str()
            .expect("backup1 fileName")
            .to_string();

        let (st, forget_resp) = req_json(
            h.port(),
            "DELETE",
            &format!("/api/bots/{bot2_id}/memory/bot2-revoked?expectedRev=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{forget_resp}");

        let data_dir = h.data_dir.clone();
        let lock_home = root.join("home");
        h.shutdown().await;

        let mut hop1_opts = OfflineBackupRestoreOptions::new(
            data_dir.clone(),
            data_dir.join("backups").join(&backup0_name),
        );
        hop1_opts.lock_home = Some(lock_home.clone());
        hop1_opts.migrations_dir = Some(migrations_dir());
        let hop1_res = restore_backup_offline(hop1_opts).expect("offline hop 1 restore");
        assert_eq!(
            hop1_res.memory_tombstone_sanitization.preserved_tombstones,
            1
        );
        assert_eq!(
            hop1_res.memory_tombstone_sanitization.purged_memory_notes,
            0
        );

        let mut hop2_opts = OfflineBackupRestoreOptions::new(
            data_dir.clone(),
            data_dir.join("backups").join(&backup1_name),
        );
        hop2_opts.lock_home = Some(lock_home);
        hop2_opts.migrations_dir = Some(migrations_dir());
        let hop2_res = restore_backup_offline(hop2_opts).expect("offline hop 2 restore");
        assert_eq!(
            hop2_res.memory_tombstone_sanitization.preserved_tombstones,
            1
        );
        assert_eq!(
            hop2_res.memory_tombstone_sanitization.purged_memory_notes,
            1
        );

        let h2 = Harness::start_at(root).await;

        let (st, list_after) = req_json(
            h2.port(),
            "GET",
            &format!("/api/bots/{bot2_id}/memory?includeInactive=true"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{list_after}");
        let notes = list_after["notes"].as_array().expect("notes");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["noteId"], "bot2-normal");

        let (st, pack_after) = req_json(
            h2.port(),
            "GET",
            &format!("/api/bots/{bot2_id}/memory/pack"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pack_after}");
        let rendered = pack_after["renderedText"].as_str().unwrap_or("");
        assert!(!rendered.contains("QAXREVOKED_HTTP_HOP2"));
        assert!(rendered.contains("QAXNORMAL_HTTP_HOP2"));

        h2.shutdown_and_cleanup().await;
    }
}
