use std::fs;
use std::io::Write;
use std::path::Path;

use crate::settings::try_read_persisted_settings_json;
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
    let mut current = try_read_persisted_settings_json(data_dir)?;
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
