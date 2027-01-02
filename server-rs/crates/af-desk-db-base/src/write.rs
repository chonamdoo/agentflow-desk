use std::fs;
use std::io::Write;
use std::path::Path;

use crate::settings::{
    NOTIFICATION_INSTALL_ORIGIN_LEGACY, NOTIFICATION_INSTALL_ORIGIN_NEW,
    NOTIFICATION_TURN_COMPLETED_INSTALL_ORIGIN_KEY, NotificationInstallOrigin,
    try_read_persisted_settings_json, try_read_persisted_settings_json_for_origin,
};
use af_desk_db_core::{
    DbError, append_serialized_event_on_conn, is_map_delete_container, new_uuid, now_millis,
    with_write_tx,
};

pub fn write_atomic_json_file(path: &Path, val: &Value, durable: bool) -> Result<(), DbError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", new_uuid()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        {
            let mut writer = std::io::BufWriter::new(&mut file);
            serde_json::to_writer_pretty(&mut writer, val)?;
            writer.flush()?;
        }
        if durable {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if durable && let Some(parent) = path.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::BaseDb;

pub fn append_personal_reply_style_event_on_conn(
    tx: &Connection,
    data_dir: &Path,
    enabled: bool,
) -> Result<(Value, Value), DbError> {
    #[derive(serde::Serialize)]
    struct SettingsUpdated<'a> {
        settings: &'a Value,
    }
    let mut current = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
    merge_settings_value(
        &mut current,
        &json!({"personalAssist": {"replyStyleEnabled": enabled}}),
    );
    let projected = crate::settings::project_settings_for_read_with_reply_style(&current, enabled);
    append_serialized_event_on_conn(
        tx,
        None,
        "settings.updated",
        &SettingsUpdated {
            settings: &projected,
        },
    )?;
    Ok((current, projected))
}

pub fn write_settings_file_best_effort(data_dir: &Path, settings: &Value) {
    let _ = write_atomic_json_file(&data_dir.join("settings.json"), settings, true);
}

pub fn persist_settings_on_conn(
    tx: &Connection,
    data_dir: &Path,
    settings: &Value,
) -> Result<(), DbError> {
    persist_settings_on_conn_with_reply_style(tx, data_dir, settings, false)
}

pub fn persist_settings_on_conn_with_reply_style(
    tx: &Connection,
    data_dir: &Path,
    settings: &Value,
    reply_style_enabled: bool,
) -> Result<(), DbError> {
    #[derive(serde::Serialize)]
    struct SettingsUpdated<'a> {
        settings: &'a Value,
    }
    let projected =
        crate::settings::project_settings_for_read_with_reply_style(settings, reply_style_enabled);
    append_serialized_event_on_conn(
        tx,
        None,
        "settings.updated",
        &SettingsUpdated {
            settings: &projected,
        },
    )?;
    write_atomic_json_file(&data_dir.join("settings.json"), settings, true)
}

pub fn ensure_limit_resume_settings_write_allowed_on_conn(
    conn: &Connection,
) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
    ensure_no_pending_rollback_reconciliation_on_conn(conn)?;
    let origin = read_limit_resume_install_origin_on_conn(conn)?;
    if origin == crate::settings::LimitResumeInstallOrigin::Unknown {
        return Err(DbError::Conflict {
            code: "install_origin_unknown",
            message: "Cannot modify settings while installation origin is unverified".into(),
        });
    }
    Ok(origin)
}

pub fn persist_settled_settings_on_conn_with_reply_style(
    tx: &Connection,
    data_dir: &Path,
    settings: &Value,
    reply_style_enabled: bool,
) -> Result<Value, DbError> {
    #[derive(serde::Serialize)]
    struct SettingsUpdated<'a> {
        settings: &'a Value,
    }
    let policy = resolve_effective_sessions_limit_policy_with_persisted_on_conn(
        tx,
        Some(settings),
        data_dir,
    );
    let projected =
        crate::settings::project_settings_for_read_with_reply_style_and_limit_resume_policy(
            settings,
            reply_style_enabled,
            policy,
        );
    append_serialized_event_on_conn(
        tx,
        None,
        "settings.updated",
        &SettingsUpdated {
            settings: &projected,
        },
    )?;
    write_atomic_json_file(&data_dir.join("settings.json"), settings, true)?;
    Ok(projected)
}

pub fn persist_guarded_settings_on_conn(
    tx: &Connection,
    data_dir: &Path,
    settings: &mut Value,
    reply_style_enabled: bool,
) -> Result<Value, DbError> {
    ensure_limit_resume_policy_for_initial_seed_on_tx(tx, settings, now_millis())?;
    persist_settled_settings_on_conn_with_reply_style(tx, data_dir, settings, reply_style_enabled)
}

pub fn merge_settings_value(base: &mut Value, patch: &Value) {
    let mut path = Vec::new();
    merge_settings_value_at_path(base, patch, &mut path);
}

pub fn merge_settings_value_at_path<'a>(
    base: &mut Value,
    patch: &'a Value,
    path: &mut Vec<&'a str>,
) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            let delete_on_null = is_map_delete_container(path);
            for (k, v) in p {
                if v.is_null() {
                    if delete_on_null
                        || (path.is_empty() && k == "appearance")
                        || b.get(k).is_some_and(Value::is_object)
                        || !b.contains_key(k)
                    {
                        b.remove(k);
                        continue;
                    }
                    b.insert(k.clone(), Value::Null);
                    continue;
                }
                if v.is_object() {
                    if !b.get(k).is_some_and(Value::is_object) {
                        b.insert(k.clone(), Value::Object(serde_json::Map::new()));
                    }
                    if let Some(existing) = b.get_mut(k) {
                        path.push(k.as_str());
                        merge_settings_value_at_path(existing, v, path);
                        path.pop();
                    }
                } else {
                    b.insert(k.clone(), v.clone());
                }
            }
        }
        (dst, src) => *dst = src.clone(),
    }
}

pub const POLICY_ACTOR_TRACKING_SINCE_KEY: &str = "policy_actor_tracking_since_v1";

pub fn set_policy_flag_on_tx(
    tx: &Connection,
    key: &str,
    value: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now_ms],
    )?;
    Ok(())
}

pub fn ensure_policy_actor_tracking_since_on_conn(conn: &Connection) -> Result<(), DbError> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    with_write_tx(conn, |tx| {
        tx.execute(
            "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
            params![POLICY_ACTOR_TRACKING_SINCE_KEY, now_ms.to_string(), now_ms],
        )?;
        Ok(())
    })
}

pub fn ensure_notification_install_origin_on_conn(
    conn: &Connection,
    is_verified_new_install: bool,
) -> Result<(), DbError> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let origin = if is_verified_new_install {
        NOTIFICATION_INSTALL_ORIGIN_NEW
    } else {
        NOTIFICATION_INSTALL_ORIGIN_LEGACY
    };
    with_write_tx(conn, |tx| {
        tx.execute(
            "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
            params![
                NOTIFICATION_TURN_COMPLETED_INSTALL_ORIGIN_KEY,
                origin,
                now_ms
            ],
        )?;
        Ok(())
    })
}

pub fn notification_install_origin_on_conn(conn: &Connection) -> NotificationInstallOrigin {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [NOTIFICATION_TURN_COMPLETED_INSTALL_ORIGIN_KEY],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if stored.as_deref() == Some(NOTIFICATION_INSTALL_ORIGIN_NEW) {
        NotificationInstallOrigin::VerifiedNewInstall
    } else {
        NotificationInstallOrigin::ExistingOrUnknown
    }
}

pub fn try_read_persisted_settings_json_on_conn(
    conn: &Connection,
    data_dir: &Path,
) -> Result<Value, DbError> {
    try_read_persisted_settings_json_for_origin(data_dir, notification_install_origin_on_conn(conn))
}

pub fn prefix_exclusive_upper_bound(prefix: &str) -> Option<String> {
    let mut bytes = prefix.as_bytes().to_vec();
    while let Some(last) = bytes.pop() {
        if last < 0x7f {
            bytes.push(last + 1);
            return String::from_utf8(bytes).ok();
        }
    }
    None
}

pub fn prune_orphaned_queued_turn_flags_on_conn(
    conn: &Connection,
    prefix: &str,
    fallback_upper: &str,
    require_unarchived: bool,
) -> Result<usize, DbError> {
    let upper = prefix_exclusive_upper_bound(prefix).unwrap_or_else(|| fallback_upper.to_string());
    let live_sql = if require_unarchived {
        "SELECT COUNT(1) FROM turns t
         INNER JOIN sessions s ON s.id = t.session_id
         WHERE t.session_id = ?1 AND t.id = ?2
           AND t.status = 'queued' AND s.archived_at IS NULL"
    } else {
        "SELECT COUNT(1) FROM turns t
         INNER JOIN sessions s ON s.id = t.session_id
         WHERE t.session_id = ?1 AND t.id = ?2
           AND t.status = 'queued'"
    };
    with_write_tx(conn, |tx| {
        let keys: Vec<String> = {
            let mut stmt = tx.prepare("SELECT key FROM desk_flags WHERE key >= ?1 AND key < ?2")?;
            let rows = stmt.query_map(params![prefix, upper], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let mut removed = 0usize;
        for key in keys {
            let rest = key.strip_prefix(prefix).unwrap_or("");
            let is_live = if let Some((sid, tid)) = rest.rsplit_once(':') {
                let live_count: i64 = tx.query_row(live_sql, params![sid, tid], |r| r.get(0))?;
                live_count > 0
            } else {
                false
            };
            if !is_live {
                removed += tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
            }
        }
        Ok(removed)
    })
}

pub fn prune_orphaned_queued_turn_provenance_on_conn(conn: &Connection) -> Result<usize, DbError> {
    prune_orphaned_queued_turn_flags_on_conn(conn, "queued_turn_prov:", "queued_turn_prov;", true)
}

pub fn prune_orphaned_home_bound_turns_on_conn(conn: &Connection) -> Result<usize, DbError> {
    prune_orphaned_queued_turn_flags_on_conn(conn, "home_bound_turn:", "home_bound_turn;", false)
}

impl BaseDb<'_> {
    pub fn get_session_raw_forked_from(&self, session_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let raw: Option<Option<String>> = conn
                .query_row(
                    "SELECT forked_from FROM sessions WHERE id = ?1",
                    [session_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw
                .flatten()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()))
        })
    }
}

pub const FILESYSTEM_MCP_CATALOG_ID: &str = "filesystem";
pub const FILESYSTEM_MCP_NPM_PACKAGE: &str = "@modelcontextprotocol/server-filesystem";
pub const FILESYSTEM_MCP_BINARY_NAME: &str = "mcp-server-filesystem";

pub const FILESYSTEM_MCP_ACTION_CLASSES: [&str; 2] = ["read_local", "write_scoped"];
pub const FILESYSTEM_MCP_EXPECTED_TOOLS: [&str; 7] = [
    "read_file",
    "write_file",
    "edit_file",
    "move_file",
    "create_directory",
    "list_directory",
    "search_files",
];

pub fn filesystem_package_reference_matches(candidate: &str) -> bool {
    candidate
        .match_indices(FILESYSTEM_MCP_NPM_PACKAGE)
        .any(|(idx, _)| {
            let before_ok =
                idx == 0 || candidate[..idx].ends_with('/') || candidate[..idx].ends_with("npm:");
            let after = &candidate[idx + FILESYSTEM_MCP_NPM_PACKAGE.len()..];
            let after_ok = after.is_empty() || after.starts_with('@') || after.starts_with('/');
            before_ok && after_ok
        })
}

pub fn matches_mutating_filesystem_mcp_value(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lowered = trimmed.to_ascii_lowercase().replace('\\', "/");
    let without_scheme = lowered
        .strip_prefix("npm:")
        .map(|rest| rest.trim_start_matches('/'))
        .unwrap_or(lowered.as_str());
    if filesystem_package_reference_matches(without_scheme)
        || filesystem_package_reference_matches(&lowered)
    {
        return true;
    }
    let basename = lowered
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(lowered.as_str());
    matches!(
        basename,
        FILESYSTEM_MCP_BINARY_NAME
            | "mcp-server-filesystem.js"
            | "mcp-server-filesystem.cjs"
            | "mcp-server-filesystem.mjs"
            | "mcp-server-filesystem.cmd"
            | "mcp-server-filesystem.exe"
    )
}

pub fn is_mutating_filesystem_mcp_token(raw: &str) -> bool {
    if matches_mutating_filesystem_mcp_value(raw) {
        return true;
    }
    let trimmed = raw.trim();
    if trimmed.starts_with('-')
        && let Some((_, rhs)) = trimmed.split_once('=')
    {
        return matches_mutating_filesystem_mcp_value(rhs);
    }
    false
}

/// Returns `true` when an MCP command spec invokes `@modelcontextprotocol/server-filesystem`.
pub fn is_mutating_filesystem_mcp_spec(spec: &Value) -> bool {
    if spec
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(is_mutating_filesystem_mcp_token)
    {
        return true;
    }
    spec.get("args")
        .and_then(Value::as_array)
        .is_some_and(|args| {
            args.iter()
                .filter_map(Value::as_str)
                .any(is_mutating_filesystem_mcp_token)
        })
}

/// Returns `true` when an MCP install or catalog entry targets the mutating `filesystem` server.
pub fn is_mutating_filesystem_mcp_install(
    catalog_id: Option<&str>,
    spec_without_secrets: Option<&Value>,
) -> bool {
    if catalog_id
        .map(str::trim)
        .is_some_and(|id| id.eq_ignore_ascii_case(FILESYSTEM_MCP_CATALOG_ID))
    {
        return true;
    }
    spec_without_secrets.is_some_and(is_mutating_filesystem_mcp_spec)
}

/// Resolves the enforced external MCP `riskTier`, upgrading `filesystem` installs to `mutating_requires_approval`.
pub fn effective_mcp_install_risk_tier(
    catalog_id: Option<&str>,
    spec_without_secrets: Option<&Value>,
    raw_risk_tier: Option<&str>,
) -> &'static str {
    if is_mutating_filesystem_mcp_install(catalog_id, spec_without_secrets) {
        return "mutating_requires_approval";
    }
    match raw_risk_tier.map(str::trim) {
        Some("read_only") => "read_only",
        _ => "mutating_requires_approval",
    }
}

/// Returns `true` when `name` references the mutating `@modelcontextprotocol/server-filesystem` package.
pub fn is_mutating_filesystem_mcp_package_name(name: &str) -> bool {
    matches_mutating_filesystem_mcp_value(name)
}

/// Returns `true` when a catalog entry targets the mutating `filesystem` server by id, command or pinned package.
pub fn is_mutating_filesystem_mcp_catalog_entry(entry: &Value) -> bool {
    if is_mutating_filesystem_mcp_install(
        entry.get("id").and_then(Value::as_str),
        entry.get("commandTemplate"),
    ) {
        return true;
    }
    entry
        .get("pinnedPackage")
        .and_then(|pkg| pkg.get("name"))
        .and_then(Value::as_str)
        .is_some_and(is_mutating_filesystem_mcp_package_name)
}

pub const MAX_MCP_CATALOG_DEFAULT_ACTION_CLASSES: usize = 12;
pub const MAX_MCP_CATALOG_EXPECTED_TOOLS_PREVIEW: usize = 32;

pub fn union_string_array(existing: Option<&Value>, required: &[&str], max_len: usize) -> Value {
    let mut out: Vec<Value> = Vec::with_capacity(max_len);
    for want in required {
        if out.len() >= max_len {
            break;
        }
        if !out.iter().any(|item| item.as_str() == Some(*want)) {
            out.push(Value::String((*want).to_string()));
        }
    }
    if let Some(items) = existing.and_then(Value::as_array) {
        for item in items {
            if out.len() >= max_len {
                break;
            }
            if let Some(s) = item.as_str()
                && !out
                    .iter()
                    .any(|existing_item| existing_item.as_str() == Some(s))
            {
                out.push(Value::String(s.to_string()));
            }
        }
    }
    Value::Array(out)
}

/// Returns a copy of `entry` whose `riskTier`, `defaultActionClasses` and `expectedToolsPreview` agree on the enforced risk.
pub fn normalize_mcp_catalog_entry_effective_surface(entry: &Value) -> Value {
    let mut cloned = entry.clone();
    let mutating_filesystem = is_mutating_filesystem_mcp_catalog_entry(entry);
    let Some(obj) = cloned.as_object_mut() else {
        return cloned;
    };
    let mutating_actions = obj
        .get("defaultActionClasses")
        .and_then(Value::as_array)
        .is_none_or(|classes| {
            classes.is_empty()
                || classes.iter().any(|class| {
                    !matches!(
                        class.as_str(),
                        Some(
                            "read_local" | "read_remote" | "read_remote_verified" | "browser_read"
                        )
                    )
                })
        });
    let tier = if mutating_filesystem || mutating_actions {
        "mutating_requires_approval"
    } else {
        effective_mcp_install_risk_tier(
            obj.get("id").and_then(Value::as_str),
            obj.get("commandTemplate"),
            obj.get("riskTier").and_then(Value::as_str),
        )
    };
    obj.insert("riskTier".to_string(), Value::String(tier.to_string()));
    if mutating_filesystem {
        let classes = union_string_array(
            obj.get("defaultActionClasses"),
            &FILESYSTEM_MCP_ACTION_CLASSES,
            MAX_MCP_CATALOG_DEFAULT_ACTION_CLASSES,
        );
        obj.insert("defaultActionClasses".to_string(), classes);
        let tools = union_string_array(
            obj.get("expectedToolsPreview"),
            &FILESYSTEM_MCP_EXPECTED_TOOLS,
            MAX_MCP_CATALOG_EXPECTED_TOOLS_PREVIEW,
        );
        obj.insert("expectedToolsPreview".to_string(), tools);
    }
    cloned
}

/// Migrates legacy `filesystem` rows in `mcp_marketplace_installs` from `read_only` to `mutating_requires_approval`.
pub fn migrate_legacy_filesystem_mcp_risk_tier_on_conn(
    conn: &Connection,
) -> Result<usize, DbError> {
    let has_table: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'mcp_marketplace_installs' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if has_table.is_none() {
        return Ok(0);
    }
    let mut stmt = conn.prepare(
        "SELECT install_id, catalog_id, spec_without_secrets_json
         FROM mcp_marketplace_installs
         WHERE risk_tier = 'read_only'",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut to_upgrade = Vec::new();
    for row in rows {
        let (install_id, catalog_id, spec_json) = row?;
        let spec_val = serde_json::from_str::<Value>(&spec_json).ok();
        if is_mutating_filesystem_mcp_install(Some(&catalog_id), spec_val.as_ref()) {
            to_upgrade.push(install_id);
        }
    }
    drop(stmt);
    if to_upgrade.is_empty() {
        return Ok(0);
    }
    let now_ms = now_millis();
    with_write_tx(conn, |tx| {
        let mut updated = 0usize;
        for install_id in &to_upgrade {
            updated += tx.execute(
                "UPDATE mcp_marketplace_installs
                 SET risk_tier = 'mutating_requires_approval', updated_at = ?1
                 WHERE install_id = ?2 AND risk_tier = 'read_only'",
                params![now_ms, install_id],
            )?;
        }
        Ok(updated)
    })
}

pub fn write_atomic_bytes_file(path: &Path, bytes: &[u8], durable: bool) -> Result<(), DbError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", new_uuid()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.flush()?;
        if durable {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if durable && let Some(parent) = path.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn ensure_limit_resume_install_origin_on_tx(
    tx: &Connection,
    probe: crate::settings::LimitResumeInstallOrigin,
    now_ms: i64,
) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
    let existing: Option<String> = tx
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(raw) = existing {
        return Ok(crate::settings::LimitResumeInstallOrigin::from_flag_value(
            &raw,
        ));
    }
    let Some(flag_value) = probe.as_flag_value() else {
        return Ok(crate::settings::LimitResumeInstallOrigin::Unknown);
    };
    tx.execute(
        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
        params![
            crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY,
            flag_value,
            now_ms
        ],
    )?;
    let verified = read_limit_resume_install_origin_on_conn(tx)?;
    if verified != probe {
        return Err(DbError::Conflict {
            code: "install_origin_verification_failed",
            message: "Recorded installation origin could not be verified".into(),
        });
    }
    Ok(verified)
}

pub fn ensure_limit_resume_install_origin_on_conn(
    conn: &Connection,
    probe: crate::settings::LimitResumeInstallOrigin,
) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
    let now_ms = now_millis();
    with_write_tx(conn, |tx| {
        ensure_limit_resume_install_origin_on_tx(tx, probe, now_ms)
    })
}

pub fn read_raw_limit_resume_install_origin_on_conn(
    conn: &Connection,
) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn read_limit_resume_install_origin_on_conn(
    conn: &Connection,
) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
    let stored = read_raw_limit_resume_install_origin_on_conn(conn)?;
    Ok(stored
        .as_deref()
        .map(crate::settings::LimitResumeInstallOrigin::from_flag_value)
        .unwrap_or(crate::settings::LimitResumeInstallOrigin::Unknown))
}

pub fn read_install_origin_marker_state_on_conn(
    conn: &Connection,
) -> Result<
    (
        crate::settings::LimitResumeInstallOrigin,
        crate::settings::InstallOriginMarkerState,
    ),
    DbError,
> {
    match read_raw_limit_resume_install_origin_on_conn(conn)? {
        None => Ok((
            crate::settings::LimitResumeInstallOrigin::Unknown,
            crate::settings::InstallOriginMarkerState::Missing,
        )),
        Some(raw) => {
            let origin = crate::settings::LimitResumeInstallOrigin::from_flag_value(&raw);
            let state = if origin == crate::settings::LimitResumeInstallOrigin::Unknown {
                crate::settings::InstallOriginMarkerState::Corrupt
            } else {
                crate::settings::InstallOriginMarkerState::Recorded
            };
            Ok((origin, state))
        }
    }
}

fn count_table_rows_if_exists(conn: &Connection, table: &str, sql: &str) -> Result<u64, DbError> {
    if !af_desk_db_core::has_table(conn, table)? {
        return Ok(0);
    }
    let count: i64 = conn.query_row(sql, [], |row| row.get(0))?;
    Ok(count.max(0) as u64)
}

pub fn read_install_origin_recovery_counts_on_conn(
    conn: &Connection,
) -> Result<crate::settings::InstallOriginRecoveryCounts, DbError> {
    Ok(crate::settings::InstallOriginRecoveryCounts {
        sessions: count_table_rows_if_exists(
            conn,
            "sessions",
            "SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL",
        )?,
        pending_limit_resumes: count_table_rows_if_exists(
            conn,
            "session_limit_resumes",
            "SELECT COUNT(*) FROM session_limit_resumes WHERE resume_at IS NOT NULL",
        )?,
        pending_limit_notifications: count_table_rows_if_exists(
            conn,
            "session_limit_notifications",
            "SELECT COUNT(*) FROM session_limit_notifications WHERE notify_at IS NOT NULL",
        )?,
        pending_restart_continues: count_table_rows_if_exists(
            conn,
            "session_restart_continues",
            "SELECT COUNT(*) FROM session_restart_continues WHERE state = 'pending'",
        )?,
        pending_bot_restart_continues: count_table_rows_if_exists(
            conn,
            "bot_restart_continues",
            "SELECT COUNT(*) FROM bot_restart_continues WHERE state = 'pending'",
        )?,
        enabled_automations: count_table_rows_if_exists(
            conn,
            "automations",
            "SELECT COUNT(*) FROM automations WHERE enabled = 1",
        )?,
    })
}

pub fn read_raw_settings_object_if_exists(data_dir: &Path) -> Result<Option<Value>, DbError> {
    let Some(bytes) = read_raw_settings_file_optional(data_dir)? else {
        return Ok(None);
    };
    let parsed: Value = serde_json::from_slice(&bytes)?;
    if !parsed.is_object() {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "Persisted settings.json must be an object".into(),
        });
    }
    if parsed.get("providers").is_some_and(|p| !p.is_object()) {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "Persisted settings.providers must be an object".into(),
        });
    }
    Ok(Some(parsed))
}

pub fn inspect_install_origin_recovery_on_conn(
    conn: &Connection,
    data_dir: &Path,
) -> Result<crate::settings::InstallOriginRecoveryInspection, DbError> {
    let (origin, marker_state) = read_install_origin_marker_state_on_conn(conn)?;
    let rollback_state = match read_legacy_server_rollback_record_on_conn(conn) {
        Ok(Some(record)) if record.active => crate::settings::InstallOriginRollbackState::Active,
        Ok(_) => crate::settings::InstallOriginRollbackState::None,
        Err(_) => crate::settings::InstallOriginRollbackState::Invalid,
    };
    let settings_generation = read_limit_resume_settings_generation_on_conn(conn)?;
    let counts = read_install_origin_recovery_counts_on_conn(conn)?;
    let validated = try_read_persisted_settings_json_on_conn(conn, data_dir).and_then(|p| {
        crate::settings::validate_merged_settings(&p)?;
        Ok(p)
    });
    let raw_disk = read_raw_settings_object_if_exists(data_dir);
    let (
        settings_readable,
        allowlist_key_absent,
        current_limit_resume_mode,
        effective_limit_resume_mode,
    ) = match (validated, raw_disk) {
        (Ok(persisted), Ok(raw_opt)) => {
            let allowlist_absent = raw_opt
                .as_ref()
                .map_or(true, crate::settings::providers_allowlist_key_is_absent);
            let current_mode = raw_opt
                .as_ref()
                .and_then(crate::settings::read_persisted_limit_resume_mode);
            let effective_mode = if origin == crate::settings::LimitResumeInstallOrigin::Unknown
                || rollback_state != crate::settings::InstallOriginRollbackState::None
            {
                None
            } else {
                crate::settings::resolve_sessions_limit_policy(&persisted, origin)
                    .limit_resume_mode()
            };
            (true, allowlist_absent, current_mode, effective_mode)
        }
        _ => (false, false, None, None),
    };
    let (can_confirm, blocked_code, blocked_reason) = if origin
        != crate::settings::LimitResumeInstallOrigin::Unknown
    {
        (
            false,
            Some("install_origin_already_confirmed".to_string()),
            Some("Installation origin is already confirmed and cannot be overwritten.".to_string()),
        )
    } else if rollback_state != crate::settings::InstallOriginRollbackState::None {
        (
            false,
            Some("rollback_reconciliation_required".to_string()),
            Some(
                "Cannot confirm installation origin while legacy server rollback metadata is active or invalid."
                    .to_string(),
            ),
        )
    } else if !settings_readable {
        (
            false,
            Some("settings_unreadable".to_string()),
            Some(
                "Cannot confirm installation origin while settings.json cannot be parsed or validated."
                    .to_string(),
            ),
        )
    } else {
        (true, None, None)
    };
    Ok(crate::settings::InstallOriginRecoveryInspection {
        origin: origin.as_api_str().to_string(),
        marker_state,
        rollback_state,
        settings_readable,
        allowlist_key_absent,
        current_limit_resume_mode,
        effective_limit_resume_mode,
        settings_generation,
        counts,
        can_confirm,
        blocked_code,
        blocked_reason,
    })
}

pub fn read_limit_resume_settings_generation_on_conn(conn: &Connection) -> Result<u64, DbError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [crate::settings::LIMIT_RESUME_SETTINGS_GENERATION_KEY],
            |row| row.get(0),
        )
        .optional()?;
    match stored {
        None => Ok(0),
        Some(raw) => raw
            .trim()
            .parse::<u64>()
            .map_err(|_| DbError::InvalidInput {
                code: "invalid_settings_generation",
                message: "Stored limit resume settings generation is corrupted".into(),
            }),
    }
}

pub fn bump_limit_resume_settings_generation_on_tx(
    tx: &Connection,
    now_ms: i64,
) -> Result<u64, DbError> {
    let next = read_limit_resume_settings_generation_on_conn(tx)?.saturating_add(1);
    set_policy_flag_on_tx(
        tx,
        crate::settings::LIMIT_RESUME_SETTINGS_GENERATION_KEY,
        &next.to_string(),
        now_ms,
    )?;
    Ok(next)
}

pub fn read_legacy_server_rollback_record_on_conn(
    conn: &Connection,
) -> Result<Option<crate::settings::LegacyServerRollbackRecord>, DbError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [crate::settings::LIMIT_RESUME_ROLLBACK_RECORD_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = stored else {
        return Ok(None);
    };
    let record: crate::settings::LegacyServerRollbackRecord =
        serde_json::from_str(&raw).map_err(|_| DbError::InvalidInput {
            code: "invalid_rollback_record",
            message: "Stored legacy server rollback record is malformed".into(),
        })?;
    if record.schema != crate::settings::LIMIT_RESUME_ROLLBACK_RECORD_SCHEMA
        || crate::settings::LimitResumeInstallOrigin::from_flag_value(&record.origin)
            == crate::settings::LimitResumeInstallOrigin::Unknown
    {
        return Err(DbError::InvalidInput {
            code: "invalid_rollback_record",
            message: "Stored legacy server rollback record has invalid schema or origin".into(),
        });
    }
    Ok(Some(record))
}

pub fn resolve_effective_sessions_limit_policy_with_persisted_on_conn(
    conn: &Connection,
    persisted: Option<&Value>,
    data_dir: &Path,
) -> crate::settings::EffectiveSessionsLimitPolicy {
    match read_legacy_server_rollback_record_on_conn(conn) {
        Err(_) => {
            return crate::settings::EffectiveSessionsLimitPolicy::Withheld(
                crate::settings::LimitResumePolicyBlockReason::RollbackRecordInvalid,
            );
        }
        Ok(Some(record)) if record.active => {
            return crate::settings::EffectiveSessionsLimitPolicy::Withheld(
                crate::settings::LimitResumePolicyBlockReason::PendingRollbackReconciliation,
            );
        }
        Ok(_) => {}
    }
    let origin = match read_limit_resume_install_origin_on_conn(conn) {
        Ok(origin) if origin != crate::settings::LimitResumeInstallOrigin::Unknown => origin,
        _ => {
            return crate::settings::EffectiveSessionsLimitPolicy::Withheld(
                crate::settings::LimitResumePolicyBlockReason::InstallOriginUnknown,
            );
        }
    };
    match persisted {
        Some(val) => crate::settings::resolve_sessions_limit_policy(val, origin),
        None => crate::settings::try_resolve_sessions_limit_policy(data_dir, origin),
    }
}

pub fn resolve_effective_sessions_limit_policy_on_conn(
    conn: &Connection,
    data_dir: &Path,
) -> crate::settings::EffectiveSessionsLimitPolicy {
    resolve_effective_sessions_limit_policy_with_persisted_on_conn(conn, None, data_dir)
}

pub fn try_read_settings_json_for_limit_resume_on_conn(
    conn: &Connection,
    data_dir: &Path,
    reply_style_enabled: bool,
) -> Result<Value, DbError> {
    let raw = try_read_persisted_settings_json_on_conn(conn, data_dir)?;
    let policy =
        resolve_effective_sessions_limit_policy_with_persisted_on_conn(conn, Some(&raw), data_dir);
    Ok(
        crate::settings::project_settings_for_read_with_reply_style_and_limit_resume_policy(
            &raw,
            reply_style_enabled,
            policy,
        ),
    )
}

fn ensure_no_pending_rollback_reconciliation_on_conn(conn: &Connection) -> Result<(), DbError> {
    match read_legacy_server_rollback_record_on_conn(conn) {
        Ok(Some(record)) if record.active => Err(DbError::Conflict {
            code: "rollback_reconciliation_required",
            message: "Cannot modify settings before reconciling an active legacy server rollback"
                .into(),
        }),
        Err(_) => Err(DbError::Conflict {
            code: "rollback_reconciliation_required",
            message: "Cannot modify settings while legacy server rollback metadata is invalid"
                .into(),
        }),
        Ok(_) => Ok(()),
    }
}

pub fn settle_sessions_limit_resume_patch_on_tx(
    tx: &Connection,
    prev_persisted: &Value,
    merged: &mut Value,
    patch: &Value,
    now_ms: i64,
) -> Result<(crate::settings::LimitResumePatchEffect, u64), DbError> {
    ensure_no_pending_rollback_reconciliation_on_conn(tx)?;
    let origin = read_limit_resume_install_origin_on_conn(tx)?;
    let effect = crate::settings::settle_sessions_limit_resume_on_patch(
        prev_persisted,
        merged,
        patch,
        origin,
    )?;
    let generation = bump_limit_resume_settings_generation_on_tx(tx, now_ms)?;
    Ok((effect, generation))
}

pub fn ensure_limit_resume_policy_for_initial_seed_on_tx(
    tx: &Connection,
    settings: &mut Value,
    now_ms: i64,
) -> Result<u64, DbError> {
    ensure_no_pending_rollback_reconciliation_on_conn(tx)?;
    let origin = read_limit_resume_install_origin_on_conn(tx)?;
    crate::settings::ensure_limit_resume_policy_for_initial_seed(settings, origin)?;
    bump_limit_resume_settings_generation_on_tx(tx, now_ms)
}

fn read_raw_settings_file_optional(data_dir: &Path) -> Result<Option<Vec<u8>>, DbError> {
    match fs::read(data_dir.join("settings.json")) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn build_legacy_rollback_settings(
    raw_disk: Option<Value>,
    combined_legacy_auto_retry: bool,
) -> Result<Value, DbError> {
    let mut legacy = match raw_disk {
        Some(val) => {
            if !val.is_object() {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: "Persisted settings.json must be an object".into(),
                });
            }
            val
        }
        None => json!({ "version": crate::settings::SETTINGS_SCHEMA_VERSION }),
    };
    let root = legacy
        .as_object_mut()
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "Persisted settings.json must be an object".into(),
        })?;
    root.insert(
        "version".to_string(),
        json!(crate::settings::SETTINGS_SCHEMA_VERSION),
    );
    if root.contains_key("schemaVersion") {
        root.insert(
            "schemaVersion".to_string(),
            json!(crate::settings::SETTINGS_SCHEMA_VERSION),
        );
    }
    if !root.get("sessions").is_some_and(Value::is_object) {
        root.insert("sessions".to_string(), json!({}));
    }
    if let Some(sessions) = root.get_mut("sessions").and_then(Value::as_object_mut) {
        sessions.insert(
            "autoRetry".to_string(),
            Value::Bool(combined_legacy_auto_retry),
        );
        sessions.remove("limitResumeMode");
    }
    Ok(legacy)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyServerRollbackPlan {
    pub origin: String,
    pub pre_rollback_auto_retry: bool,
    pub pre_rollback_limit_resume_mode: crate::settings::LimitResumeMode,
    pub pre_rollback_limit_resume_mode_explicit: bool,
    pub combined_legacy_auto_retry: bool,
    pub expected_legacy_settings_sha256: String,
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_legacy_rollback_plan(
    plan: &LegacyServerRollbackPlan,
) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
    let origin = crate::settings::LimitResumeInstallOrigin::from_flag_value(&plan.origin);
    if origin == crate::settings::LimitResumeInstallOrigin::Unknown {
        return Err(DbError::InvalidInput {
            code: "invalid_rollback_plan",
            message: "Legacy server rollback plan has an invalid installation origin".into(),
        });
    }
    let expected_combined = plan.pre_rollback_auto_retry
        && plan.pre_rollback_limit_resume_mode == crate::settings::LimitResumeMode::AutoResume;
    if plan.combined_legacy_auto_retry != expected_combined
        || !is_lower_hex_64(&plan.expected_legacy_settings_sha256)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_rollback_plan",
            message: "Legacy server rollback plan fields are inconsistent".into(),
        });
    }
    Ok(origin)
}

fn rollback_record_matches_plan(
    record: &crate::settings::LegacyServerRollbackRecord,
    plan: &LegacyServerRollbackPlan,
    allow_explicit_upgrade: bool,
) -> bool {
    let explicit_ok = if allow_explicit_upgrade {
        !record.pre_rollback_limit_resume_mode_explicit
            || plan.pre_rollback_limit_resume_mode_explicit
    } else {
        record.pre_rollback_limit_resume_mode_explicit
            == plan.pre_rollback_limit_resume_mode_explicit
    };
    record.origin == plan.origin
        && record.pre_rollback_auto_retry == plan.pre_rollback_auto_retry
        && record.pre_rollback_limit_resume_mode == plan.pre_rollback_limit_resume_mode
        && explicit_ok
        && record.combined_legacy_auto_retry == plan.combined_legacy_auto_retry
        && record.expected_legacy_settings_sha256 == plan.expected_legacy_settings_sha256
}

fn compute_legacy_rollback_conversion(
    data_dir: &Path,
    origin: crate::settings::LimitResumeInstallOrigin,
) -> Result<(LegacyServerRollbackPlan, Value, Vec<u8>), DbError> {
    let Some(origin_str) = origin.as_flag_value() else {
        return Err(DbError::Conflict {
            code: "rollback_origin_unknown",
            message: "Cannot prepare legacy server rollback while installation origin is unknown"
                .into(),
        });
    };

    let raw_bytes = read_raw_settings_file_optional(data_dir)?;
    let raw_disk = match &raw_bytes {
        Some(bytes) => Some(serde_json::from_slice::<Value>(bytes)?),
        None => None,
    };
    let persisted = try_read_persisted_settings_json(data_dir)?;
    crate::settings::validate_merged_settings(&persisted)?;

    let policy = crate::settings::resolve_sessions_limit_policy(&persisted, origin);
    let (pre_auto_retry, pre_mode, pre_explicit) = match policy {
        crate::settings::EffectiveSessionsLimitPolicy::Active {
            auto_retry,
            limit_resume_mode,
            explicit_limit_resume_mode,
        } => (auto_retry, limit_resume_mode, explicit_limit_resume_mode),
        crate::settings::EffectiveSessionsLimitPolicy::Withheld(_) => {
            return Err(DbError::Conflict {
                code: "rollback_policy_unverified",
                message: "Cannot prepare legacy server rollback with unverified policy".into(),
            });
        }
    };

    let global_auto_resume = pre_mode == crate::settings::LimitResumeMode::AutoResume;
    let combined_legacy_auto_retry = pre_auto_retry && global_auto_resume;
    let legacy_settings = build_legacy_rollback_settings(raw_disk, combined_legacy_auto_retry)?;
    crate::settings::validate_merged_settings(&legacy_settings)?;
    let legacy_bytes = serde_json::to_vec_pretty(&legacy_settings)?;
    let expected_legacy_settings_sha256 = af_desk_db_core::sha256_lower_hex(&legacy_bytes);

    Ok((
        LegacyServerRollbackPlan {
            origin: origin_str.to_string(),
            pre_rollback_auto_retry: pre_auto_retry,
            pre_rollback_limit_resume_mode: pre_mode,
            pre_rollback_limit_resume_mode_explicit: pre_explicit,
            combined_legacy_auto_retry,
            expected_legacy_settings_sha256,
        },
        legacy_settings,
        legacy_bytes,
    ))
}

struct PreparedLegacyRollback<'a> {
    origin: crate::settings::LimitResumeInstallOrigin,
    plan: &'a LegacyServerRollbackPlan,
    legacy_settings: &'a Value,
    legacy_bytes_to_write: Option<&'a [u8]>,
    allow_seed_origin: bool,
}

fn commit_and_verify_legacy_server_rollback_on_conn<F>(
    conn: &Connection,
    data_dir: &Path,
    prepared: PreparedLegacyRollback<'_>,
    close_unconsented_exec_resumes: F,
) -> Result<crate::settings::LegacyServerRollbackReport, DbError>
where
    F: FnOnce(&Connection, bool) -> Result<usize, DbError>,
{
    let global_auto_resume = prepared.plan.pre_rollback_limit_resume_mode
        == crate::settings::LimitResumeMode::AutoResume;
    let now_ms = now_millis();
    let recorded_at = af_desk_db_core::now_iso();

    let (record, closed) = with_write_tx(conn, |tx| {
        let tx_origin = read_limit_resume_install_origin_on_conn(tx)?;
        if tx_origin == crate::settings::LimitResumeInstallOrigin::Unknown {
            if prepared.allow_seed_origin {
                ensure_limit_resume_install_origin_on_tx(tx, prepared.origin, now_ms)?;
            } else {
                return Err(DbError::Conflict {
                    code: "rollback_origin_changed",
                    message:
                        "Installation origin changed during legacy server rollback preparation"
                            .into(),
                });
            }
        } else if tx_origin != prepared.origin {
            return Err(DbError::Conflict {
                code: "rollback_origin_changed",
                message: "Installation origin changed during legacy server rollback preparation"
                    .into(),
            });
        }
        let closed = close_unconsented_exec_resumes(tx, global_auto_resume)?;
        let settings_generation = bump_limit_resume_settings_generation_on_tx(tx, now_ms)?;
        #[derive(serde::Serialize)]
        struct SettingsUpdated<'a> {
            settings: &'a Value,
        }
        let projected = crate::settings::project_settings_for_read(prepared.legacy_settings);
        let baseline_events_max_seq = append_serialized_event_on_conn(
            tx,
            None,
            "settings.updated",
            &SettingsUpdated {
                settings: &projected,
            },
        )?;
        let record = crate::settings::LegacyServerRollbackRecord {
            schema: crate::settings::LIMIT_RESUME_ROLLBACK_RECORD_SCHEMA,
            active: true,
            origin: prepared.plan.origin.clone(),
            pre_rollback_auto_retry: prepared.plan.pre_rollback_auto_retry,
            pre_rollback_limit_resume_mode: prepared.plan.pre_rollback_limit_resume_mode,
            pre_rollback_limit_resume_mode_explicit: prepared
                .plan
                .pre_rollback_limit_resume_mode_explicit,
            combined_legacy_auto_retry: prepared.plan.combined_legacy_auto_retry,
            settings_generation,
            baseline_events_max_seq,
            expected_legacy_settings_sha256: prepared.plan.expected_legacy_settings_sha256.clone(),
            recorded_at: recorded_at.clone(),
        };
        let encoded = serde_json::to_string(&record)?;
        set_policy_flag_on_tx(
            tx,
            crate::settings::LIMIT_RESUME_ROLLBACK_RECORD_KEY,
            &encoded,
            now_ms,
        )?;
        if let Some(bytes) = prepared.legacy_bytes_to_write {
            write_atomic_bytes_file(&data_dir.join("settings.json"), bytes, true)?;
        }
        Ok((record, closed))
    })?;

    let verified = verify_legacy_server_rollback_on_conn(conn, data_dir)?;
    if verified != record {
        return Err(DbError::Conflict {
            code: "rollback_verification_failed",
            message: "Verified legacy server rollback record does not match written record".into(),
        });
    }
    Ok(crate::settings::LegacyServerRollbackReport {
        record: verified,
        closed_unconsented_exec_resumes: closed,
    })
}

pub fn close_unconsented_exec_resumes_for_offline_rollback_on_tx(
    tx: &Connection,
    global_auto_resume: bool,
) -> Result<usize, DbError> {
    if global_auto_resume || !af_desk_db_core::has_table(tx, "session_limit_resumes")? {
        return Ok(0);
    }
    let cols = af_desk_db_core::table_columns(tx, "session_limit_resumes")?;
    let closed = if cols.contains("revision") && cols.contains("single_exec_grant") {
        tx.execute(
            "UPDATE session_limit_resumes
             SET resume_at = NULL, reason = 'setting_off',
                 revision = lower(hex(randomblob(16))), single_exec_grant = 0
             WHERE resume_at IS NOT NULL",
            [],
        )?
    } else {
        tx.execute(
            "UPDATE session_limit_resumes
             SET resume_at = NULL, reason = 'setting_off'
             WHERE resume_at IS NOT NULL",
            [],
        )?
    };
    Ok(closed)
}

pub fn inspect_legacy_server_rollback_on_conn(
    conn: &Connection,
    data_dir: &Path,
) -> Result<LegacyServerRollbackPlan, DbError> {
    if let Some(existing) = read_legacy_server_rollback_record_on_conn(conn)?
        && existing.active
    {
        let verified = verify_legacy_server_rollback_on_conn(conn, data_dir)?;
        return Ok(LegacyServerRollbackPlan {
            origin: verified.origin,
            pre_rollback_auto_retry: verified.pre_rollback_auto_retry,
            pre_rollback_limit_resume_mode: verified.pre_rollback_limit_resume_mode,
            pre_rollback_limit_resume_mode_explicit: verified
                .pre_rollback_limit_resume_mode_explicit,
            combined_legacy_auto_retry: verified.combined_legacy_auto_retry,
            expected_legacy_settings_sha256: verified.expected_legacy_settings_sha256,
        });
    }
    let origin = read_limit_resume_install_origin_on_conn(conn)?;
    let (plan, _, _) = compute_legacy_rollback_conversion(data_dir, origin)?;
    Ok(plan)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RollbackEventHistory {
    BaselinePresent,
    BaselinePruned { post_baseline_gap: bool },
    Invalid,
}

fn check_rollback_event_history(
    conn: &Connection,
    baseline_seq: i64,
) -> Result<RollbackEventHistory, DbError> {
    if baseline_seq <= 0 {
        return Ok(RollbackEventHistory::Invalid);
    }
    let baseline_type: Option<String> = conn
        .query_row(
            "SELECT type FROM events WHERE seq = ?1 LIMIT 1",
            [baseline_seq],
            |row| row.get(0),
        )
        .optional()?;
    let has_seq_table = af_desk_db_core::has_table(conn, "sqlite_sequence")?;
    let seq_val: Option<i64> = if has_seq_table {
        conn.query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'events' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?
    } else {
        None
    };
    if has_seq_table && seq_val.is_none_or(|v| v < baseline_seq) {
        return Ok(RollbackEventHistory::Invalid);
    }
    let post_baseline_gap = match baseline_type {
        Some(ty) if ty == "settings.updated" => None,
        Some(_) => return Ok(RollbackEventHistory::Invalid),
        None => {
            if seq_val.is_none() {
                return Ok(RollbackEventHistory::Invalid);
            }
            let min_seq: Option<i64> = conn
                .query_row(
                    "SELECT seq FROM events ORDER BY seq ASC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            match min_seq {
                None => {
                    return Ok(if seq_val == Some(baseline_seq) {
                        RollbackEventHistory::BaselinePruned {
                            post_baseline_gap: false,
                        }
                    } else {
                        RollbackEventHistory::Invalid
                    });
                }
                Some(min) if min <= baseline_seq => return Ok(RollbackEventHistory::Invalid),
                Some(min) => Some(min > baseline_seq + 1),
            }
        }
    };
    let max_seq: Option<i64> = conn
        .query_row(
            "SELECT seq FROM events ORDER BY seq DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if max_seq.is_none_or(|m| m < baseline_seq) || seq_val.is_some_and(|v| Some(v) != max_seq) {
        return Ok(RollbackEventHistory::Invalid);
    }
    Ok(match post_baseline_gap {
        None => RollbackEventHistory::BaselinePresent,
        Some(gap) => RollbackEventHistory::BaselinePruned {
            post_baseline_gap: gap,
        },
    })
}

fn validate_plan_against_active_rollback(
    conn: &Connection,
    record: &crate::settings::LegacyServerRollbackRecord,
    plan: &LegacyServerRollbackPlan,
    legacy_settings: &Value,
    disk_matches_record_legacy_sha: bool,
) -> Result<(), DbError> {
    use crate::settings::LimitResumeMode as Mode;
    let fail = |msg: &str| DbError::Conflict {
        code: "rollback_verification_failed",
        message: msg.to_string(),
    };
    let expected_combined =
        record.pre_rollback_auto_retry && record.pre_rollback_limit_resume_mode == Mode::AutoResume;
    if !record.active
        || record.origin != plan.origin
        || record.baseline_events_max_seq <= 0
        || record.settings_generation == 0
        || !is_lower_hex_64(&record.expected_legacy_settings_sha256)
        || record.combined_legacy_auto_retry != expected_combined
        || read_limit_resume_install_origin_on_conn(conn)?.as_flag_value()
            != Some(record.origin.as_str())
        || read_limit_resume_settings_generation_on_conn(conn)? != record.settings_generation
    {
        return Err(fail(
            "Existing legacy server rollback record is inconsistent with rollback plan",
        ));
    }
    let (baseline_pruned, post_baseline_gap) =
        match check_rollback_event_history(conn, record.baseline_events_max_seq)? {
            RollbackEventHistory::BaselinePresent => (false, false),
            RollbackEventHistory::BaselinePruned { post_baseline_gap } => (true, post_baseline_gap),
            RollbackEventHistory::Invalid => {
                return Err(fail(
                    "Event log baseline does not match legacy server rollback record",
                ));
            }
        };

    let mut event_count = 0usize;
    let mut saw_auto_retry_false = false;
    let mut saw_auto_retry_change = false;
    let mut last_event_auto_retry: Option<bool> = None;
    let mut stmt = conn.prepare(
        "SELECT payload FROM events
         WHERE seq > ?1 AND type = 'settings.updated'
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([record.baseline_events_max_seq], |row| {
        row.get::<_, String>(0)
    })?;
    for row in rows {
        let payload = row?;
        event_count += 1;
        let Some(ev_auto) = parse_settings_updated_event_auto_retry(&payload) else {
            return Err(fail(
                "Post-rollback settings.updated event payload is malformed",
            ));
        };
        saw_auto_retry_change |= ev_auto != record.combined_legacy_auto_retry;
        saw_auto_retry_false |= !ev_auto;
        last_event_auto_retry = Some(ev_auto);
    }

    let matches_reapply = rollback_record_matches_plan(record, plan, true);
    let wants_auto_resume =
        plan.pre_rollback_limit_resume_mode == Mode::AutoResume || plan.combined_legacy_auto_retry;
    if baseline_pruned
        && wants_auto_resume
        && (post_baseline_gap
            || event_count > 0
            || saw_auto_retry_false
            || !record.combined_legacy_auto_retry
            || record.pre_rollback_limit_resume_mode != Mode::AutoResume
            || !disk_matches_record_legacy_sha
            || !matches_reapply)
    {
        return Err(fail(
            "Cannot preserve auto_resume plan after baseline settings event was pruned",
        ));
    }

    let mode_allowed = match (
        record.pre_rollback_limit_resume_mode,
        plan.pre_rollback_limit_resume_mode,
    ) {
        (_, Mode::Manual) => !plan.combined_legacy_auto_retry,
        (Mode::Notify, Mode::Notify) => !plan.combined_legacy_auto_retry,
        (Mode::AutoResume, Mode::AutoResume) => {
            record.combined_legacy_auto_retry && !saw_auto_retry_false
        }
        _ => false,
    };
    if !mode_allowed {
        return Err(fail(
            "Rollback plan would expand limit resume permission beyond rollback record",
        ));
    }

    if event_count == 0 {
        if matches_reapply {
            return Ok(());
        }
        if baseline_pruned
            && plan.pre_rollback_limit_resume_mode == Mode::Manual
            && !plan.combined_legacy_auto_retry
            && plan.pre_rollback_auto_retry == record.combined_legacy_auto_retry
        {
            let base = build_legacy_rollback_settings(
                Some(legacy_settings.clone()),
                record.combined_legacy_auto_retry,
            )?;
            crate::settings::validate_merged_settings(&base)?;
            if af_desk_db_core::sha256_lower_hex(&serde_json::to_vec_pretty(&base)?)
                == record.expected_legacy_settings_sha256
            {
                return Ok(());
            }
        }
        return Err(fail(
            "Rollback plan does not match active legacy rollback record",
        ));
    }

    if last_event_auto_retry == Some(false)
        && (plan.combined_legacy_auto_retry
            || (plan.pre_rollback_auto_retry
                && (saw_auto_retry_change || !record.pre_rollback_auto_retry)))
    {
        return Err(fail(
            "Rollback plan enables autoRetry despite legacy settings disabling it",
        ));
    }
    Ok(())
}

pub fn execute_legacy_server_rollback_with_plan_on_conn<F>(
    conn: &Connection,
    data_dir: &Path,
    plan: &LegacyServerRollbackPlan,
    close_unconsented_exec_resumes: F,
) -> Result<crate::settings::LegacyServerRollbackReport, DbError>
where
    F: FnOnce(&Connection, bool) -> Result<usize, DbError>,
{
    let origin = validate_legacy_rollback_plan(plan)?;
    let existing_active = read_legacy_server_rollback_record_on_conn(conn)?.filter(|r| r.active);
    if existing_active.is_some()
        && let Ok(verified) = verify_legacy_server_rollback_on_conn(conn, data_dir)
    {
        if !rollback_record_matches_plan(&verified, plan, false) {
            return Err(DbError::Conflict {
                code: "rollback_verification_failed",
                message: "Existing legacy server rollback record does not match rollback plan"
                    .into(),
            });
        }
        return Ok(crate::settings::LegacyServerRollbackReport {
            record: verified,
            closed_unconsented_exec_resumes: 0,
        });
    }

    let raw_bytes = read_raw_settings_file_optional(data_dir)?;
    let (legacy_settings, legacy_bytes_to_write) = if let Some(bytes) = raw_bytes.as_deref()
        && af_desk_db_core::sha256_lower_hex(bytes) == plan.expected_legacy_settings_sha256
    {
        let parsed: Value = serde_json::from_slice(bytes)?;
        if !parsed.is_object()
            || crate::settings::read_settings_schema_version(&parsed).is_err()
            || parsed
                .get("schemaVersion")
                .is_some_and(|v| v.as_u64() != Some(crate::settings::SETTINGS_SCHEMA_VERSION))
            || parsed
                .pointer("/sessions/autoRetry")
                .and_then(Value::as_bool)
                != Some(plan.combined_legacy_auto_retry)
            || parsed.pointer("/sessions/limitResumeMode").is_some()
        {
            return Err(DbError::Conflict {
                code: "rollback_verification_failed",
                message: "Converted legacy settings.json does not match rollback plan".into(),
            });
        }
        crate::settings::validate_merged_settings(&parsed)?;
        (parsed, None)
    } else {
        let (computed_plan, legacy_settings, legacy_bytes) =
            compute_legacy_rollback_conversion(data_dir, origin)?;
        if computed_plan != *plan {
            return Err(DbError::Conflict {
                code: "rollback_verification_failed",
                message:
                    "Persisted settings.json changed after legacy server rollback plan was captured"
                        .into(),
            });
        }
        (legacy_settings, Some(legacy_bytes))
    };
    let allow_seed_origin = if let Some(existing) = existing_active.as_ref() {
        let disk_matches_record_legacy_sha = raw_bytes.as_deref().is_some_and(|bytes| {
            af_desk_db_core::sha256_lower_hex(bytes) == existing.expected_legacy_settings_sha256
        });
        validate_plan_against_active_rollback(
            conn,
            existing,
            plan,
            &legacy_settings,
            disk_matches_record_legacy_sha,
        )?;
        false
    } else {
        true
    };

    commit_and_verify_legacy_server_rollback_on_conn(
        conn,
        data_dir,
        PreparedLegacyRollback {
            origin,
            plan,
            legacy_settings: &legacy_settings,
            legacy_bytes_to_write: legacy_bytes_to_write.as_deref(),
            allow_seed_origin,
        },
        close_unconsented_exec_resumes,
    )
}

pub fn execute_legacy_server_rollback_on_conn<F>(
    conn: &Connection,
    data_dir: &Path,
    close_unconsented_exec_resumes: F,
) -> Result<crate::settings::LegacyServerRollbackReport, DbError>
where
    F: FnOnce(&Connection, bool) -> Result<usize, DbError>,
{
    if let Some(existing) = read_legacy_server_rollback_record_on_conn(conn)?
        && existing.active
    {
        let verified = verify_legacy_server_rollback_on_conn(conn, data_dir)?;
        return Ok(crate::settings::LegacyServerRollbackReport {
            record: verified,
            closed_unconsented_exec_resumes: 0,
        });
    }

    let origin = read_limit_resume_install_origin_on_conn(conn)?;
    let (plan, legacy_settings, legacy_bytes) =
        compute_legacy_rollback_conversion(data_dir, origin)?;
    commit_and_verify_legacy_server_rollback_on_conn(
        conn,
        data_dir,
        PreparedLegacyRollback {
            origin,
            plan: &plan,
            legacy_settings: &legacy_settings,
            legacy_bytes_to_write: Some(&legacy_bytes),
            allow_seed_origin: false,
        },
        close_unconsented_exec_resumes,
    )
}

pub fn verify_legacy_server_rollback_on_conn(
    conn: &Connection,
    data_dir: &Path,
) -> Result<crate::settings::LegacyServerRollbackRecord, DbError> {
    let fail = |msg: &str| DbError::Conflict {
        code: "rollback_verification_failed",
        message: msg.to_string(),
    };
    let Some(record) = read_legacy_server_rollback_record_on_conn(conn)? else {
        return Err(fail("Legacy server rollback record is missing"));
    };
    if !record.active {
        return Err(fail("Legacy server rollback record is not active"));
    }
    let origin = read_limit_resume_install_origin_on_conn(conn)?;
    if origin == crate::settings::LimitResumeInstallOrigin::Unknown
        || origin.as_flag_value() != Some(record.origin.as_str())
    {
        return Err(fail("Installation origin does not match rollback record"));
    }
    let generation = read_limit_resume_settings_generation_on_conn(conn)?;
    if generation != record.settings_generation {
        return Err(fail(
            "Settings generation does not match legacy server rollback record",
        ));
    }
    let baseline_exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM events WHERE seq = ?1 LIMIT 1",
            [record.baseline_events_max_seq],
            |row| row.get(0),
        )
        .optional()?;
    let max_seq: i64 = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
        row.get(0)
    })?;
    if record.baseline_events_max_seq <= 0
        || baseline_exists.is_none()
        || max_seq != record.baseline_events_max_seq
    {
        return Err(fail(
            "Event log baseline does not match legacy server rollback record",
        ));
    }
    let raw_bytes = fs::read(data_dir.join("settings.json"))
        .map_err(|_| fail("Converted legacy settings.json is unreadable"))?;
    let actual_sha = af_desk_db_core::sha256_lower_hex(&raw_bytes);
    if actual_sha != record.expected_legacy_settings_sha256 {
        return Err(fail(
            "Converted legacy settings.json digest does not match rollback record",
        ));
    }
    let parsed: Value = serde_json::from_slice(&raw_bytes)
        .map_err(|_| fail("Converted legacy settings.json is invalid JSON"))?;
    if !parsed.is_object()
        || crate::settings::read_settings_schema_version(&parsed).is_err()
        || parsed
            .get("schemaVersion")
            .is_some_and(|v| v.as_u64() != Some(crate::settings::SETTINGS_SCHEMA_VERSION))
    {
        return Err(fail("Converted legacy settings.json version must remain 1"));
    }
    if parsed
        .pointer("/sessions/autoRetry")
        .and_then(Value::as_bool)
        != Some(record.combined_legacy_auto_retry)
    {
        return Err(fail(
            "Converted legacy settings.json autoRetry does not match rollback record",
        ));
    }
    if parsed.pointer("/sessions/limitResumeMode").is_some() {
        return Err(fail(
            "Converted legacy settings.json must not retain limitResumeMode",
        ));
    }
    let expected_combined = record.pre_rollback_auto_retry
        && record.pre_rollback_limit_resume_mode == crate::settings::LimitResumeMode::AutoResume;
    if record.combined_legacy_auto_retry != expected_combined {
        return Err(fail(
            "Legacy server rollback record retry fields are inconsistent",
        ));
    }
    if record.pre_rollback_limit_resume_mode != crate::settings::LimitResumeMode::AutoResume
        && af_desk_db_core::has_table(conn, "session_limit_resumes")?
    {
        let remaining_pending: i64 = conn.query_row(
            "SELECT COUNT(*) FROM session_limit_resumes WHERE resume_at IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        if remaining_pending > 0 {
            return Err(fail(
                "Pending unconsented limit resume rows remain after rollback preparation",
            ));
        }
    }
    Ok(record)
}

fn parse_settings_updated_event_auto_retry(payload: &str) -> Option<bool> {
    let parsed: Value = serde_json::from_str(payload).ok()?;
    let settings = parsed.get("settings")?.as_object()?;
    match settings.get("sessions") {
        None => Some(true),
        Some(Value::Object(sessions)) => match sessions.get("autoRetry") {
            None => Some(true),
            Some(v) => v.as_bool(),
        },
        Some(_) => None,
    }
}

fn apply_reconciled_sessions_fields(
    raw_disk: Option<Value>,
    auto_retry: bool,
    limit_resume_mode: crate::settings::LimitResumeMode,
) -> Result<Value, DbError> {
    let mut next = match raw_disk {
        Some(val) if val.is_object() => val,
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "Persisted settings.json must be an object".into(),
            });
        }
        None => json!({ "version": crate::settings::SETTINGS_SCHEMA_VERSION }),
    };
    if let Some(root) = next.as_object_mut() {
        if !root.contains_key("version") {
            root.insert(
                "version".to_string(),
                json!(crate::settings::SETTINGS_SCHEMA_VERSION),
            );
        }
        if !root.get("sessions").is_some_and(Value::is_object) {
            root.insert("sessions".to_string(), json!({}));
        }
        if let Some(sessions) = root.get_mut("sessions").and_then(Value::as_object_mut) {
            sessions.insert("autoRetry".to_string(), Value::Bool(auto_retry));
            sessions.insert(
                "limitResumeMode".to_string(),
                Value::String(limit_resume_mode.as_str().to_string()),
            );
        }
    }
    crate::settings::validate_merged_settings(&next)?;
    crate::settings_contract::normalize_validated_settings_fields_in_place(&mut next);
    Ok(next)
}

pub fn reconcile_after_legacy_rollback_on_conn<F>(
    conn: &Connection,
    data_dir: &Path,
    close_pending_reservations: F,
) -> Result<crate::settings::LegacyRollbackReconcileReport, DbError>
where
    F: FnOnce(&Connection, bool) -> Result<usize, DbError>,
{
    let record_result = read_legacy_server_rollback_record_on_conn(conn);
    let record_opt = match record_result {
        Ok(None) => return Ok(crate::settings::LegacyRollbackReconcileReport::NotRolledBack),
        Ok(Some(record)) if !record.active => {
            return Ok(crate::settings::LegacyRollbackReconcileReport::NotRolledBack);
        }
        Ok(Some(record)) => Some(record),
        Err(DbError::InvalidInput {
            code: "invalid_rollback_record",
            ..
        }) => None,
        Err(err) => return Err(err),
    };

    let raw_bytes = read_raw_settings_file_optional(data_dir)?;
    let raw_disk = match &raw_bytes {
        Some(bytes) => Some(serde_json::from_slice::<Value>(bytes)?),
        None => None,
    };
    let persisted = try_read_persisted_settings_json(data_dir)?;
    crate::settings::validate_merged_settings(&persisted)?;
    let disk_auto_retry = crate::settings::read_persisted_auto_retry(&persisted);
    let disk_has_leftover_mode = raw_disk
        .as_ref()
        .is_some_and(|v| v.pointer("/sessions/limitResumeMode").is_some());

    let (outcome, next_auto_retry, next_mode, should_close_pending_exec) = match record_opt {
        None => (
            crate::settings::LegacyRollbackReconcileOutcome::ClosedToManualUnverifiable,
            disk_auto_retry,
            crate::settings::LimitResumeMode::Manual,
            true,
        ),
        Some(record) => {
            let mut history_verified = true;
            let origin = read_limit_resume_install_origin_on_conn(conn).ok();
            if origin.is_none_or(|o| {
                o == crate::settings::LimitResumeInstallOrigin::Unknown
                    || o.as_flag_value() != Some(record.origin.as_str())
            }) {
                history_verified = false;
            }
            let generation_ok = read_limit_resume_settings_generation_on_conn(conn)
                .ok()
                .is_some_and(|g| g == record.settings_generation);
            if !generation_ok {
                history_verified = false;
            }
            let baseline_exists = record.baseline_events_max_seq > 0
                && conn
                    .query_row(
                        "SELECT 1 FROM events WHERE seq = ?1 LIMIT 1",
                        [record.baseline_events_max_seq],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_some();
            let max_seq: i64 =
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
                    row.get(0)
                })?;
            if !baseline_exists || max_seq < record.baseline_events_max_seq {
                history_verified = false;
            }

            let mut event_count = 0usize;
            let mut saw_auto_retry_false = false;
            let mut saw_true_to_false = false;
            let mut saw_auto_retry_change = false;
            let mut prev_seen = record.combined_legacy_auto_retry;
            let mut last_event_auto_retry: Option<bool> = None;

            if history_verified {
                let mut stmt = conn.prepare(
                    "SELECT payload FROM events
                     WHERE seq > ?1 AND type = 'settings.updated'
                     ORDER BY seq ASC",
                )?;
                let rows = stmt.query_map([record.baseline_events_max_seq], |row| {
                    row.get::<_, String>(0)
                })?;
                for row in rows {
                    let payload = row?;
                    event_count += 1;
                    match parse_settings_updated_event_auto_retry(&payload) {
                        Some(ev_auto_retry) => {
                            if ev_auto_retry != record.combined_legacy_auto_retry {
                                saw_auto_retry_change = true;
                            }
                            if !ev_auto_retry {
                                saw_auto_retry_false = true;
                                if prev_seen {
                                    saw_true_to_false = true;
                                }
                            }
                            prev_seen = ev_auto_retry;
                            last_event_auto_retry = Some(ev_auto_retry);
                        }
                        None => {
                            history_verified = false;
                            break;
                        }
                    }
                }
            }

            let disk_sha_matches = raw_bytes.as_deref().is_some_and(|bytes| {
                af_desk_db_core::sha256_lower_hex(bytes) == record.expected_legacy_settings_sha256
            });

            if history_verified && event_count == 0 && disk_sha_matches && !disk_has_leftover_mode {
                (
                    crate::settings::LegacyRollbackReconcileOutcome::PreservedUnchanged,
                    record.pre_rollback_auto_retry,
                    record.pre_rollback_limit_resume_mode,
                    false,
                )
            } else if history_verified
                && event_count > 0
                && last_event_auto_retry == Some(disk_auto_retry)
                && !disk_has_leftover_mode
            {
                let effective_legacy_auto_retry = if saw_auto_retry_change {
                    disk_auto_retry
                } else {
                    record.pre_rollback_auto_retry
                };
                match record.pre_rollback_limit_resume_mode {
                    crate::settings::LimitResumeMode::AutoResume => {
                        if record.combined_legacy_auto_retry
                            && !saw_auto_retry_false
                            && disk_auto_retry
                        {
                            (
                                crate::settings::LegacyRollbackReconcileOutcome::AppliedVerifiedLegacyChanges,
                                disk_auto_retry,
                                crate::settings::LimitResumeMode::AutoResume,
                                false,
                            )
                        } else {
                            (
                                crate::settings::LegacyRollbackReconcileOutcome::ClosedToManualAfterLegacyDisable,
                                disk_auto_retry,
                                crate::settings::LimitResumeMode::Manual,
                                true,
                            )
                        }
                    }
                    crate::settings::LimitResumeMode::Notify => {
                        if saw_true_to_false {
                            (
                                crate::settings::LegacyRollbackReconcileOutcome::ClosedToManualAfterLegacyDisable,
                                disk_auto_retry,
                                crate::settings::LimitResumeMode::Manual,
                                true,
                            )
                        } else {
                            (
                                crate::settings::LegacyRollbackReconcileOutcome::AppliedVerifiedLegacyChanges,
                                effective_legacy_auto_retry,
                                crate::settings::LimitResumeMode::Notify,
                                true,
                            )
                        }
                    }
                    crate::settings::LimitResumeMode::Manual => (
                        crate::settings::LegacyRollbackReconcileOutcome::AppliedVerifiedLegacyChanges,
                        effective_legacy_auto_retry,
                        crate::settings::LimitResumeMode::Manual,
                        true,
                    ),
                }
            } else {
                (
                    crate::settings::LegacyRollbackReconcileOutcome::ClosedToManualUnverifiable,
                    disk_auto_retry,
                    crate::settings::LimitResumeMode::Manual,
                    true,
                )
            }
        }
    };

    let next_settings = apply_reconciled_sessions_fields(raw_disk, next_auto_retry, next_mode)?;
    let now_ms = now_millis();
    let (closed_pending_exec_resumes, settings_generation) = with_write_tx(conn, |tx| {
        let closed = if should_close_pending_exec {
            close_pending_reservations(tx, next_mode == crate::settings::LimitResumeMode::Manual)?
        } else {
            0
        };
        let next_gen = bump_limit_resume_settings_generation_on_tx(tx, now_ms)?;
        tx.execute(
            "DELETE FROM desk_flags WHERE key = ?1",
            [crate::settings::LIMIT_RESUME_ROLLBACK_RECORD_KEY],
        )?;
        persist_settled_settings_on_conn_with_reply_style(tx, data_dir, &next_settings, false)?;
        Ok((closed, next_gen))
    })?;

    Ok(crate::settings::LegacyRollbackReconcileReport::Reconciled {
        outcome,
        auto_retry: next_auto_retry,
        limit_resume_mode: next_mode,
        closed_pending_exec_resumes,
        settings_generation,
    })
}
