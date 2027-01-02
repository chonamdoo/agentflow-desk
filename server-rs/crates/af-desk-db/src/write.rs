use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use af_redact::redact_sensitive_text_untruncated;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{AutomationRecord, AutomationRunRecord, PROJECT_SLUG_LIMIT, ProjectRecord};
use crate::post_merge_watch::{LimitsWriter, limits_to_store};
use crate::qa_nodes_leases::{
    is_any_qa_node_online_for_request, now_mono_ms, sweep_expired_qa_leases_on_conn,
};
use crate::read::get_project_on_conn;
use crate::settings::{
    disabled_providers_from_settings, project_settings_for_read, try_read_persisted_settings_json,
    try_read_settings_json,
};
use crate::write_bots::{
    ensure_open_channel_bindings_allow_disabled_providers_on_conn,
    ensure_open_channel_bindings_for_account_change_on_conn,
};

fn normalize_automation_trigger_timezone_rule(
    trigger: &mut Value,
    existing_trigger: Option<&Value>,
    default_local: bool,
    changed_at_ms: Option<i64>,
) -> Result<bool, DbError> {
    let Some(obj) = trigger.as_object_mut() else {
        return Ok(false);
    };
    let is_cron = obj
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("cron"));
    if !is_cron {
        obj.remove("timezoneRuleChangedAtMs");
        return Ok(false);
    }
    let existing_is_cron = existing_trigger
        .and_then(|t| t.get("type"))
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("cron"));
    let prev_rule = existing_trigger
        .and_then(|t| t.get("timezoneRule"))
        .and_then(Value::as_str)
        .and_then(crate::workflow_routine_webhook::parse_timezone_rule)
        .unwrap_or(crate::workflow_routine_webhook::TIMEZONE_RULE_LEGACY);
    let next_rule = match obj.get("timezoneRule") {
        None | Some(Value::Null) => {
            if default_local || (existing_trigger.is_some() && !existing_is_cron) {
                obj.insert(
                    "timezoneRule".to_string(),
                    Value::String(crate::workflow_routine_webhook::TIMEZONE_RULE_LOCAL.to_string()),
                );
                crate::workflow_routine_webhook::TIMEZONE_RULE_LOCAL
            } else if existing_is_cron
                && existing_trigger
                    .and_then(|t| t.get("timezoneRule"))
                    .is_some()
            {
                obj.insert(
                    "timezoneRule".to_string(),
                    Value::String(prev_rule.to_string()),
                );
                prev_rule
            } else {
                obj.remove("timezoneRule");
                crate::workflow_routine_webhook::TIMEZONE_RULE_LEGACY
            }
        }
        Some(Value::String(raw)) => {
            let Some(normalized) = crate::workflow_routine_webhook::parse_timezone_rule(raw) else {
                return Err(DbError::InvalidInput {
                    code: "invalid_timezone_rule",
                    message: "timezoneRule must be 'legacy' or 'local'".to_string(),
                });
            };
            obj.insert(
                "timezoneRule".to_string(),
                Value::String(normalized.to_string()),
            );
            normalized
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_timezone_rule",
                message: "timezoneRule must be 'legacy' or 'local'".to_string(),
            });
        }
    };
    let Some(ts) = changed_at_ms else {
        obj.remove("timezoneRuleChangedAtMs");
        return Ok(false);
    };
    if !existing_is_cron || prev_rule != next_rule {
        obj.insert("timezoneRuleChangedAtMs".to_string(), json!(ts));
        return Ok(true);
    }
    obj.remove("timezoneRuleChangedAtMs");
    Ok(false)
}

fn trim_non_empty<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn automation_schedule_version(
    trigger: &Value,
    guards: &Value,
    tz_name: Option<&str>,
) -> String {
    let expr = trim_non_empty(trigger, "cron")
        .or_else(|| trim_non_empty(trigger, "expression"))
        .unwrap_or("");
    let catch_up = guards
        .get("catchUpMissed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let base = format!(
        "v1|{}|{}|{}",
        expr,
        tz_name.unwrap_or("").trim(),
        u8::from(catch_up)
    );
    if trim_non_empty(trigger, "timezoneRule").is_some_and(|s| s.eq_ignore_ascii_case("local")) {
        format!("{base}|local")
    } else {
        base
    }
}

fn align_automation_cursors_on_tx(
    tx: &Connection,
    automation_id: &str,
    now_ms: i64,
    updated_at: &str,
) -> Result<(), DbError> {
    let Some((trig_raw, target_raw, guards_raw)) = tx
        .query_row(
            "SELECT trigger, target, guards FROM automations WHERE id = ?1",
            [automation_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(());
    };
    let trigger = serde_json::from_str::<Value>(&trig_raw).unwrap_or(Value::Null);
    let target = serde_json::from_str::<Value>(&target_raw).unwrap_or(Value::Null);
    let guards = serde_json::from_str::<Value>(&guards_raw).unwrap_or(Value::Null);
    let trigger_tz = trim_non_empty(&trigger, "timezone");
    let target_pid =
        trim_non_empty(&target, "projectId").or_else(|| trim_non_empty(&target, "project_id"));
    let is_bot_target = trim_non_empty(&target, "botId")
        .or_else(|| trim_non_empty(&target, "bot_id"))
        .is_some();
    let scopes: Vec<(String, Option<String>)> = if let Some(pid) = target_pid {
        let proj_tz = tx
            .query_row(
                "SELECT timezone FROM projects WHERE id = ?1 LIMIT 1",
                [pid],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        vec![(pid.to_string(), proj_tz)]
    } else if is_bot_target {
        vec![("__global__".to_string(), None)]
    } else {
        let mut stmt = tx.prepare(
            "SELECT id, timezone FROM projects WHERE archived_at IS NULL ORDER BY sort_order ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        if out.is_empty() {
            vec![("__global__".to_string(), None)]
        } else {
            out
        }
    };
    for (scope_key, proj_tz) in scopes {
        let tz_name = trigger_tz.or(proj_tz.as_deref());
        let sched_ver = automation_schedule_version(&trigger, &guards, tz_name);
        tx.execute(
            "INSERT INTO automation_schedule_cursors (
                automation_id, project_scope_key, schedule_version,
                evaluated_through_ms, last_claimed_slot_ms, pending_slot_ms, updated_at
             ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5)
             ON CONFLICT(automation_id, project_scope_key) DO UPDATE SET
                 schedule_version = excluded.schedule_version,
                 evaluated_through_ms = MAX(automation_schedule_cursors.evaluated_through_ms, excluded.evaluated_through_ms),
                 last_claimed_slot_ms = NULL,
                 pending_slot_ms = NULL,
                 updated_at = excluded.updated_at",
            params![automation_id, scope_key, sched_ver, now_ms, updated_at],
        )?;
    }
    Ok(())
}

pub use af_desk_db_base::write::{LegacyServerRollbackPlan, read_raw_settings_object_if_exists};

fn open_existing_db_without_migrations(
    db_path: &Path,
    read_only: bool,
) -> Result<Connection, DbError> {
    if !db_path.is_file() {
        return Err(DbError::NotFound {
            code: "db_not_found",
            message: format!("Database \"{}\" does not exist", db_path.display()),
        });
    }
    let flags = if read_only {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
    } else {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
    };
    let conn = Connection::open_with_flags(db_path, flags)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    if !read_only {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")?;
    }
    if !af_desk_db_core::has_table(&conn, "desk_flags")?
        || !af_desk_db_core::has_table(&conn, "events")?
    {
        return Err(DbError::Conflict {
            code: "rollback_db_incompatible",
            message: "Database does not contain required desk_flags and events tables".into(),
        });
    }
    Ok(conn)
}

pub fn inspect_legacy_server_rollback_offline(
    db_path: &Path,
    data_dir: &Path,
) -> Result<LegacyServerRollbackPlan, DbError> {
    let conn = open_existing_db_without_migrations(db_path, true)?;
    af_desk_db_base::write::inspect_legacy_server_rollback_on_conn(&conn, data_dir)
}

pub fn execute_legacy_server_rollback_offline(
    db_path: &Path,
    data_dir: &Path,
    plan: Option<&LegacyServerRollbackPlan>,
) -> Result<crate::settings::LegacyServerRollbackReport, DbError> {
    let conn = open_existing_db_without_migrations(db_path, false)?;
    match plan {
        Some(plan) => af_desk_db_base::write::execute_legacy_server_rollback_with_plan_on_conn(
            &conn,
            data_dir,
            plan,
            af_desk_db_base::write::close_unconsented_exec_resumes_for_offline_rollback_on_tx,
        ),
        None => af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
            &conn,
            data_dir,
            af_desk_db_base::write::close_unconsented_exec_resumes_for_offline_rollback_on_tx,
        ),
    }
}

pub fn verify_legacy_server_rollback_offline(
    db_path: &Path,
    data_dir: &Path,
) -> Result<crate::settings::LegacyServerRollbackRecord, DbError> {
    let conn = open_existing_db_without_migrations(db_path, true)?;
    af_desk_db_base::write::verify_legacy_server_rollback_on_conn(&conn, data_dir)
}

pub fn confirm_install_origin_recovery_on_conn(
    conn: &Connection,
    data_dir: &Path,
    expected_generation: Option<u64>,
    reply_style_enabled: bool,
) -> Result<crate::settings::InstallOriginRecoveryReport, DbError> {
    let now_ms = now_millis();
    with_write_tx(conn, |tx| {
        let (origin, previous_marker_state) =
            af_desk_db_base::write::read_install_origin_marker_state_on_conn(tx)?;
        if origin != crate::settings::LimitResumeInstallOrigin::Unknown {
            return Err(DbError::Conflict {
                code: "install_origin_already_confirmed",
                message: "Installation origin is already confirmed and cannot be overwritten"
                    .into(),
            });
        }
        match af_desk_db_base::write::read_legacy_server_rollback_record_on_conn(tx) {
            Ok(Some(record)) if record.active => {
                return Err(DbError::Conflict {
                    code: "rollback_reconciliation_required",
                    message: "Cannot confirm installation origin while a legacy server rollback is active"
                        .into(),
                });
            }
            Err(_) => {
                return Err(DbError::Conflict {
                    code: "rollback_reconciliation_required",
                    message: "Cannot confirm installation origin while legacy server rollback metadata is invalid"
                        .into(),
                });
            }
            Ok(_) => {}
        }
        let current_generation =
            af_desk_db_base::write::read_limit_resume_settings_generation_on_conn(tx)?;
        if let Some(expected) = expected_generation
            && current_generation != expected
        {
            return Err(DbError::Conflict {
                code: "settings_generation_conflict",
                message: format!(
                    "Settings generation changed (expected {expected}, current {current_generation})"
                ),
            });
        }
        let validated_persisted = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
        af_desk_db_base::settings::validate_merged_settings(&validated_persisted)?;
        let mut next_settings =
            af_desk_db_base::write::read_raw_settings_object_if_exists(data_dir)?
                .unwrap_or_else(|| json!({ "version": crate::settings::SETTINGS_SCHEMA_VERSION }));
        let mut event_settings = validated_persisted.clone();
        let counts = af_desk_db_base::write::read_install_origin_recovery_counts_on_conn(tx)?;
        let previous_limit_resume_mode =
            crate::settings::read_persisted_limit_resume_mode(&next_settings);
        let saved_limit_resume_mode = match previous_limit_resume_mode {
            Some(crate::settings::LimitResumeMode::Notify) => {
                crate::settings::LimitResumeMode::Notify
            }
            Some(crate::settings::LimitResumeMode::Manual) => {
                crate::settings::LimitResumeMode::Manual
            }
            Some(crate::settings::LimitResumeMode::AutoResume) | None => {
                crate::settings::LimitResumeMode::Manual
            }
        };
        if previous_limit_resume_mode != Some(saved_limit_resume_mode) {
            for target in [&mut next_settings, &mut event_settings] {
                let root = target
                    .as_object_mut()
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        message: "Persisted settings.json must be an object".into(),
                    })?;
                if !root.get("sessions").is_some_and(Value::is_object) {
                    root.insert("sessions".to_string(), json!({}));
                }
                if let Some(sessions) = root.get_mut("sessions").and_then(Value::as_object_mut) {
                    sessions.insert(
                        "limitResumeMode".to_string(),
                        Value::String(saved_limit_resume_mode.as_str().to_string()),
                    );
                }
            }
        }
        let allowlist_absent = crate::settings::providers_allowlist_key_is_absent(&next_settings);
        if allowlist_absent {
            let disabled = disabled_providers_from_settings(&validated_persisted);
            let seeded =
                initial_provider_policy_on_conn(tx, data_dir, validated_persisted, &disabled);
            let allowlist_value = seeded
                .settings
                .get("providers")
                .and_then(|p| p.get("allowlist"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            for target in [&mut next_settings, &mut event_settings] {
                let root = target
                    .as_object_mut()
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        message: "Persisted settings.json must be an object".into(),
                    })?;
                if !root.get("providers").is_some_and(Value::is_object) {
                    root.insert("providers".to_string(), json!({}));
                }
                if let Some(providers) = root.get_mut("providers").and_then(Value::as_object_mut) {
                    providers.insert("allowlist".to_string(), allowlist_value.clone());
                }
            }
            write_allowlist_seed_record_on_conn(tx, crate::settings::TRANSIT_PROVIDER_IDS)?;
            write_allowlist_mode_if_absent_on_conn(tx, AllowlistEnrollmentMode::OwnerManaged)?;
        }
        let (closed_resumes, closed_notifications) =
            if af_desk_db_core::has_table(tx, "session_limit_resumes")?
                && af_desk_db_core::has_table(tx, "session_limit_notifications")?
            {
                let closed = crate::limit_resume::close_pending_limit_reservations_on_tx(tx, true)?;
                (closed.closed_resumes, closed.closed_notifications)
            } else {
                (
                af_desk_db_base::write::close_unconsented_exec_resumes_for_offline_rollback_on_tx(
                    tx, false,
                )?,
                0,
            )
            };
        let closed_restart_continues =
            if af_desk_db_core::has_table(tx, "session_restart_continues")? {
                let pending_sessions: Vec<String> = tx
                    .prepare(
                        "SELECT session_id FROM session_restart_continues WHERE state = 'pending'",
                    )?
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut closed = 0usize;
                for session_id in pending_sessions {
                    if crate::restart_continue::close_restart_continue_on_conn(
                        tx,
                        &session_id,
                        crate::restart_continue::RestartContinueReason::SettingOff,
                    )? {
                        closed += 1;
                    }
                }
                closed
            } else {
                0
            };
        let closed_bot_restart_continues =
            if af_desk_db_core::has_table(tx, "bot_restart_continues")? {
                af_desk_db_bots::bot_restart_continue::close_all_pending_with_notice_on_conn(
                    tx,
                    af_desk_db_bots::bot_restart_continue::BotRestartContinueReason::SettingOff,
                    Some(crate::read::get_inbox_item_on_conn),
                )?
            } else {
                0
            };
        af_desk_db_base::write::set_policy_flag_on_tx(
            tx,
            crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY,
            crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_OWNER_CONFIRMED,
            now_ms,
        )?;
        let settings_generation =
            af_desk_db_base::write::bump_limit_resume_settings_generation_on_tx(tx, now_ms)?;
        #[derive(serde::Serialize)]
        struct SettingsUpdated<'a> {
            settings: &'a Value,
        }
        let policy =
            af_desk_db_base::write::resolve_effective_sessions_limit_policy_with_persisted_on_conn(
                tx,
                Some(&event_settings),
                data_dir,
            );
        let projected =
            crate::settings::project_settings_for_read_with_reply_style_and_limit_resume_policy(
                &event_settings,
                reply_style_enabled,
                policy,
            );
        af_desk_db_core::append_serialized_event_on_conn(
            tx,
            None,
            "settings.updated",
            &SettingsUpdated {
                settings: &projected,
            },
        )?;
        af_desk_db_base::write::write_atomic_json_file(
            &data_dir.join("settings.json"),
            &next_settings,
            true,
        )?;
        Ok(crate::settings::InstallOriginRecoveryReport {
            ok: true,
            previous_marker_state,
            origin: crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_OWNER_CONFIRMED.to_string(),
            previous_limit_resume_mode,
            saved_limit_resume_mode,
            seeded_allowlist: allowlist_absent,
            closed_resumes,
            closed_notifications,
            closed_restart_continues,
            closed_bot_restart_continues,
            settings_generation,
            counts,
        })
    })
}

pub fn inspect_install_origin_recovery_offline(
    db_path: &Path,
    data_dir: &Path,
) -> Result<crate::settings::InstallOriginRecoveryInspection, DbError> {
    let conn = open_existing_db_without_migrations(db_path, true)?;
    af_desk_db_base::write::inspect_install_origin_recovery_on_conn(&conn, data_dir)
}

pub fn confirm_install_origin_recovery_offline(
    db_path: &Path,
    data_dir: &Path,
    expected_generation: Option<u64>,
) -> Result<crate::settings::InstallOriginRecoveryReport, DbError> {
    let conn = open_existing_db_without_migrations(db_path, false)?;
    confirm_install_origin_recovery_on_conn(&conn, data_dir, expected_generation, false)
}

pub enum GlobalFactoryCommand {
    Stop,
    Resume { expected_revision: u64 },
}

pub struct AutomationRunSpec<'a> {
    pub automation_id: &'a str,
    pub project_id: Option<&'a str>,
    pub triggered_by: &'a str,
    pub status: &'a str,
    pub session_id: Option<&'a str>,
    pub skip_reason: Option<&'a str>,
    pub work_key_override: Option<&'a str>,
}

pub struct AutomationRunStateUpdate<'a> {
    pub status: &'a str,
    pub session_id: Option<&'a str>,
    pub clear_session_id: bool,
    pub error: Option<&'a Value>,
    pub finished: bool,
    pub release_admission: bool,
    pub expected_status: Option<&'a str>,
    pub active_only: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalFactoryState {
    pub ok: bool,
    pub kill_switch: bool,
    pub revision: u64,
}

impl GlobalFactoryState {
    fn from_settings(settings: &Value) -> Result<Self, DbError> {
        let factory = &settings["factory"];
        match (
            factory["killSwitch"].as_bool(),
            factory["killSwitchRevision"].as_u64(),
        ) {
            (Some(kill_switch), Some(revision)) => Ok(Self {
                ok: true,
                kill_switch,
                revision,
            }),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Missing factory stop state",
            )
            .into()),
        }
    }
}

/// Result of `create_or_group_qa_request`, distinguishing creation, grouping, and spec mismatch.
#[derive(Debug, Clone)]
pub enum CreateQaRequestOutcome {
    Created(Value),
    Grouped(Value),
    SpecMismatch { existing: Value, message: String },
}

pub(crate) use af_desk_db_core::{
    QA_ATTEMPT_COLS, get_qa_attempt_on_conn, is_valid_sha256_hex, load_qa_artifacts_grouped,
    row_to_qa_attempt_json, validate_qa_attempt_number, validate_qa_platform,
};
pub use af_desk_db_core::{
    QaArtifactInput, append_event_on_conn, append_serialized_event_on_conn, is_valid_qa_commit_sha,
    new_uuid, now_iso, now_millis, sha256_lower_hex, with_write_tx,
};

pub fn slugify(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed
    }
}

pub fn write_json_atomic(path: &Path, val: &Value) -> Result<(), DbError> {
    write_atomic_json_file(path, val, false)
}

const MAX_CREATE_PROJECT_ATTEMPTS: usize = 8;

fn list_project_id_paths_on_conn(conn: &Connection) -> Result<Vec<(String, String)>, DbError> {
    let mut stmt = conn.prepare("SELECT id, path FROM projects ORDER BY id, path")?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
    }
    Ok(out)
}

fn unique_project_slug(conn: &Connection, base_slug: &str) -> Result<String, DbError> {
    let stem = |limit: usize| base_slug[..base_slug.len().min(limit)].trim_end_matches('-');
    let mut candidate = stem(PROJECT_SLUG_LIMIT).to_owned();
    let mut exists = conn.prepare("SELECT 1 FROM projects WHERE slug = ?1 LIMIT 1")?;
    let mut suffixes = 1..500;
    while exists.exists([&candidate])? {
        let suffix = match suffixes.next() {
            Some(index) => index.to_string(),
            None => new_uuid()[..8].to_owned(),
        };
        candidate = format!("{}-{suffix}", stem(PROJECT_SLUG_LIMIT - suffix.len() - 1));
    }
    Ok(candidate)
}

pub fn strip_remote_url_credentials(url: &str) -> String {
    for scheme in ["https://", "http://"] {
        if let Some(rest) = url.strip_prefix(scheme)
            && let Some((authority, tail)) = rest.split_once('/')
            && let Some((_, host)) = authority.rsplit_once('@')
        {
            return format!("{scheme}{host}/{tail}");
        }
    }
    if let Some(rest) = url.strip_prefix("ssh://")
        && let Some((authority, tail)) = rest.split_once('/')
        && let Some((userinfo, host)) = authority.rsplit_once('@')
        && let Some((user, _pass)) = userinfo.split_once(':')
    {
        return format!("ssh://{user}@{host}/{tail}");
    }
    url.to_string()
}

pub fn sanitize_project_github_value(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let next = match v {
                    Value::String(s)
                        if matches!(k.as_str(), "remoteUrl" | "remote_url" | "url") =>
                    {
                        let stripped = strip_remote_url_credentials(s.trim());
                        Value::String(redact_sensitive_text_untruncated(&stripped))
                    }
                    _ => sanitize_project_github_value(v),
                };
                out.insert(k.clone(), next);
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(sanitize_project_github_value).collect())
        }
        Value::String(s) => Value::String(redact_sensitive_text_untruncated(s)),
        other => other.clone(),
    }
}

fn parse_optional_bool_field(
    obj: &Value,
    field: &str,
    code: &'static str,
) -> Result<Option<bool>, DbError> {
    match obj.get(field) {
        None => Ok(None),
        Some(val) => match val.as_bool() {
            Some(b) => Ok(Some(b)),
            None => Err(DbError::InvalidInput {
                code,
                message: format!("Field '{field}' must be a boolean"),
            }),
        },
    }
}

pub struct ParsedProjectDefaults {
    pub default_provider: Option<Option<String>>,
    pub default_model: Option<Option<String>>,
    pub default_effort: Option<Option<String>>,
}

pub fn parse_project_default_fields(patch: &Value) -> Result<ParsedProjectDefaults, DbError> {
    let default_provider = match patch.get("defaultProvider") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(raw)) => {
            Some(Some(crate::write_sessions::new_session_provider_id(raw)?))
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "unknown_provider",
                message: "Field 'defaultProvider' must be a registered provider ID string or null"
                    .to_string(),
            });
        }
    };
    let default_model = match patch.get("defaultModel") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.chars().count() > 200
                || trimmed.chars().any(char::is_control)
            {
                return Err(DbError::InvalidInput {
                    code: "invalid_default_model",
                    message:
                        "Field 'defaultModel' must be a non-empty model ID string (1-200 chars) or null"
                            .to_string(),
                });
            }
            Some(Some(trimmed.to_string()))
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_default_model",
                message:
                    "Field 'defaultModel' must be a non-empty model ID string (1-200 chars) or null"
                        .to_string(),
            });
        }
    };
    let default_effort = match patch.get("defaultEffort") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(raw)) => {
            let normalized = raw.trim().to_ascii_lowercase();
            if !crate::settings_contract::is_valid_reasoning_effort(&normalized) {
                return Err(DbError::InvalidInput {
                    code: "invalid_default_effort",
                    message:
                        "Field 'defaultEffort' must be 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', or null"
                            .to_string(),
                });
            }
            Some(Some(normalized))
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_default_effort",
                message:
                    "Field 'defaultEffort' must be 'minimal', 'low', 'medium', 'high', 'xhigh', 'max', or null"
                        .to_string(),
            });
        }
    };
    Ok(ParsedProjectDefaults {
        default_provider,
        default_model,
        default_effort,
    })
}

fn read_automation_run_on_conn(
    conn: &Connection,
    run_id: &str,
) -> Result<AutomationRunRecord, DbError> {
    conn.query_row(
        "SELECT id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, progress, skip_reason, session_id, issue_number, started_at, finished_at, error
         FROM automation_runs WHERE id = ?1",
        [run_id],
        |r| {
            let scope_raw: String = r.get(8)?;
            Ok(AutomationRunRecord {
                id: r.get(0)?,
                automation_id: r.get(1)?,
                project_id: r.get(2)?,
                status: r.get(3)?,
                triggered_by: r.get(4)?,
                started_by: crate::read::parse_started_by(r.get(5)?),
                purpose: r.get(6)?,
                work_key: r.get(7)?,
                scope: serde_json::from_str(&scope_raw).unwrap_or_else(|_| json!({})),
                progress: af_desk_db_core::parse_json_opt(r.get(9)?),
                skip_reason: r.get(10)?,
                session_id: r.get(11)?,
                issue_number: r.get(12)?,
                started_at: r.get(13)?,
                finished_at: r.get(14)?,
                error: af_desk_db_core::parse_json_opt(r.get(15)?),
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "automation_run_not_found",
        message: format!("No automation run {run_id}"),
    })
}

fn apply_automation_run_state_update_tx(
    tx: &Connection,
    run_id: &str,
    update: &AutomationRunStateUpdate<'_>,
) -> Result<bool, DbError> {
    let finished_at = update.finished.then(now_iso);
    let err_json = update
        .error
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string()));
    let next_admission = update
        .release_admission
        .then_some(crate::automation_guards_pr_feedback::AUTOMATION_ADMISSION_RELEASED);
    let event_session_id = (!update.clear_session_id)
        .then_some(update.session_id)
        .flatten();
    let rows = tx.execute(
        "UPDATE automation_runs
         SET status = ?1,
             session_id = CASE WHEN ?9 = 1 THEN NULL ELSE COALESCE(?2, session_id) END,
             error = COALESCE(?3, error),
             finished_at = COALESCE(?4, finished_at),
             admission_state = COALESCE(?5, admission_state)
         WHERE id = ?6
           AND (?7 IS NULL OR status = ?7)
           AND ((?8 = 0 AND ?1 <> 'cancelled') OR status IN ('queued', 'running'))",
        params![
            update.status,
            update.session_id,
            err_json,
            finished_at,
            next_admission,
            run_id,
            update.expected_status,
            i64::from(update.active_only),
            i64::from(update.clear_session_id),
        ],
    )?;
    let changed = rows > 0;
    if changed {
        let ev = match update.status {
            "completed" => "automation.run.completed",
            "failed" => "automation.run.failed",
            "cancelled" => "automation.run.cancelled",
            _ => "automation.run.updated",
        };
        let _ = append_event_on_conn(
            tx,
            event_session_id,
            ev,
            &json!({
                "runId": run_id,
                "status": update.status,
                "sessionId": event_session_id,
            }),
        )?;
    }
    Ok(changed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpInstallCasSnapshot {
    pub updated_at: i64,
    pub spec_without_secrets_json: String,
    pub vault_refs_json: String,
}

#[derive(Debug, Clone)]
pub struct McpInstallUpsertResult {
    pub install: Value,
    pub orphan_vault_keys: Vec<String>,
}

fn collect_vault_keys_from_refs_json(raw: &str, out: &mut std::collections::BTreeSet<String>) {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    for val in map.values() {
        if let Some(key) = val.as_str().and_then(|s| s.strip_prefix("vault:"))
            && !key.is_empty()
        {
            out.insert(key.to_string());
        }
    }
}

fn query_mcp_install_on_conn(conn: &Connection, install_id: &str) -> Result<Value, DbError> {
    conn.query_row(
        "SELECT install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                vault_refs_json, required_secrets_json, target_providers_json,
                target_bot_ids_json, tool_manifest_sha256, last_test_ok, last_test_error,
                last_tool_count, discovered_tools_json, installed_at, updated_at,
                owner_confirmed
         FROM mcp_marketplace_installs WHERE install_id = ?1 LIMIT 1",
        [install_id],
        row_to_mcp_install_json,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "mcp_install_not_found",
        message: format!("No MCP install {install_id}"),
    })
}

impl DeskDb {
    /// Runs `f` inside an immediate SQLite write transaction on the connection mutex.
    pub fn with_write_tx<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.with_conn(|conn| with_write_tx(conn, f))
    }

    pub fn append_event(
        &self,
        session_id: Option<&str>,
        event_type: &str,
        payload: &Value,
    ) -> Result<i64, DbError> {
        let sid = session_id.map(ToString::to_string);
        let etype = event_type.to_string();
        let pl = payload.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                append_event_on_conn(tx, sid.as_deref(), &etype, &pl)
            })
        })
    }

    pub fn create_project(&self, input: &Value) -> Result<(ProjectRecord, bool), DbError> {
        self.create_project_inner(input, || {})
    }

    fn create_project_inner(
        &self,
        input: &Value,
        mut after_snapshot: impl FnMut(),
    ) -> Result<(ProjectRecord, bool), DbError> {
        let no_comment_policy =
            parse_optional_bool_field(input, "noCommentPolicy", "invalid_no_comment_policy")?
                .unwrap_or(false);
        let agent_ci_env =
            parse_optional_bool_field(input, "agentCiEnv", "invalid_agent_ci_env")?.unwrap_or(true);
        let path_str = input
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "Project path is required".to_string(),
            })?
            .to_string();

        let canonical_path = fs::canonicalize(&path_str).ok();

        let name = input
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                Path::new(&path_str)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("project")
                    .to_string()
            });
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| *k == "github" || *k == "local")
            .unwrap_or("local")
            .to_string();
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let is_git_repo = Path::new(&path_str).join(".git").exists();
        let mode_patch = crate::models::parse_project_mode_patch(input)?;
        let default_mode = if is_git_repo {
            crate::models::ProjectMode::Coding
        } else {
            crate::models::ProjectMode::General
        };
        let (project_mode, code_scope_globs) = crate::models::resolve_project_mode_value(
            default_mode,
            None,
            &mode_patch,
            Some(Path::new(&path_str)),
        )?;
        let code_scope_globs_json = code_scope_globs
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let now = now_iso();
        let base_slug = slugify(&name);
        let backend = input
            .get("execution")
            .and_then(|e| e.get("backend"))
            .and_then(Value::as_str)
            .filter(|b| *b == "local" || *b == "docker")
            .unwrap_or("local");
        let github_json = input
            .get("github")
            .filter(|v| !v.is_null())
            .map(sanitize_project_github_value)
            .map(|v| serde_json::to_string(&v))
            .transpose()?;

        for _ in 0..MAX_CREATE_PROJECT_ATTEMPTS {
            let snapshot_and_match: Option<(Vec<(String, String)>, Option<String>)> =
                if let Some(canonical_path) = canonical_path.as_ref() {
                    let rows = self.with_conn(list_project_id_paths_on_conn)?;
                    let matched_id = rows
                        .iter()
                        .find(|(_, p)| fs::canonicalize(p).is_ok_and(|c| &c == canonical_path))
                        .map(|(id, _)| id.clone());
                    after_snapshot();
                    Some((rows, matched_id))
                } else {
                    None
                };

            let attempt = self.with_write_tx(|tx| {
                let existing: Option<String> = tx
                    .query_row(
                        "SELECT id FROM projects WHERE path = ?1",
                        [&path_str],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(existing) = existing {
                    return Ok(Some((get_project_on_conn(tx, &existing)?, false)));
                }
                if let Some((snapshot_rows, matched_id)) = snapshot_and_match.as_ref() {
                    let current_rows = list_project_id_paths_on_conn(tx)?;
                    if &current_rows != snapshot_rows {
                        return Ok(None);
                    }
                    if let Some(match_id) = matched_id.as_ref() {
                        return Ok(Some((get_project_on_conn(tx, match_id)?, false)));
                    }
                }
                let slug = unique_project_slug(tx, &base_slug)?;
                let max_sort: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM projects",
                    [],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO projects (
                        id, kind, name, slug, path, is_git_repo, default_branch, default_provider,
                        default_model, default_effort, autonomy, autonomy_mode, vision_path,
                        factory_limits, kill_switch, timezone, agent_ci_env, execution_backend,
                        pinned, sort_order, github, remote_warning, created_at, updated_at, archived_at,
                        no_comment_policy, project_mode, code_scope_globs
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'assisted', '.agent-flow/VISION.md', NULL, 0, NULL, ?12, ?13, 0, ?14, ?15, NULL, ?16, ?16, NULL, ?17, ?18, ?19)",
                    params![
                        id,
                        kind,
                        name,
                        slug,
                        path_str,
                        i64::from(is_git_repo),
                        input.get("defaultBranch").and_then(Value::as_str),
                        input.get("defaultProvider").and_then(Value::as_str),
                        input.get("defaultModel").and_then(Value::as_str),
                        input.get("defaultEffort").and_then(Value::as_str),
                        input.get("autonomy").and_then(Value::as_str),
                        i64::from(agent_ci_env),
                        backend,
                        max_sort,
                        github_json,
                        now,
                        i64::from(no_comment_policy),
                        project_mode.as_str(),
                        code_scope_globs_json,
                    ],
                )?;
                crate::pm_wake::set_pm_board_wake_baseline_on_conn(tx, &id)?;
                let proj = get_project_on_conn(tx, &id)?;
                append_event_on_conn(tx, None, "project.created", &json!({ "project": proj }))?;
                Ok(Some((proj, true)))
            })?;

            if let Some(result) = attempt {
                return Ok(result);
            }
        }

        Err(DbError::Conflict {
            code: "project_path_changed",
            message: "Projects changed concurrently while creating project".to_string(),
        })
    }

    pub fn restore_registered_project(&self, id: &str) -> Result<(), DbError> {
        let now = now_iso();
        self.with_write_tx(|tx| {
            if tx.execute(
                "UPDATE projects SET archived_at = NULL, updated_at = ?1 WHERE id = ?2 AND archived_at IS NOT NULL",
                params![now, id],
            )? > 0 {
                crate::held_queue::park_queued_for_archive_in_project_on_tx(tx, id, &now)?;
                let project = get_project_on_conn(tx, id)?;
                append_event_on_conn(tx, None, "project.updated", &json!({ "project": project }))?;
            }
            Ok(())
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_project(&self, id: &str, patch: &Value) -> Result<ProjectRecord, DbError> {
        self.update_project_as(id, patch, LimitsWriter::OWNER)
    }

    pub fn update_project_as(
        &self,
        id: &str,
        patch: &Value,
        writer: LimitsWriter,
    ) -> Result<ProjectRecord, DbError> {
        let no_comment_policy =
            parse_optional_bool_field(patch, "noCommentPolicy", "invalid_no_comment_policy")?;
        let agent_ci_env = parse_optional_bool_field(patch, "agentCiEnv", "invalid_agent_ci_env")?;
        let parsed_defaults = parse_project_default_fields(patch)?;
        let parsed_mode_patch = crate::models::parse_project_mode_patch(patch)?;
        let current_before = self.get_project(id)?;
        let validated_mode_path = if !parsed_mode_patch.is_empty() {
            crate::models::resolve_project_mode_value(
                current_before.project_mode,
                current_before.code_scope_globs.as_deref(),
                &parsed_mode_patch,
                Some(Path::new(&current_before.path)),
            )?;
            Some(current_before.path.clone())
        } else {
            None
        };
        let now = now_iso();
        let pid = id.to_string();
        let patch_clone = patch.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(name) = patch_clone.get("name").and_then(Value::as_str) {
                    tx.execute(
                        "UPDATE projects SET name = ?1, updated_at = ?2 WHERE id = ?3",
                        params![name.trim(), now, pid],
                    )?;
                }
                if let Some(pinned) = patch_clone.get("pinned").and_then(Value::as_bool) {
                    tx.execute(
                        "UPDATE projects SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
                        params![i64::from(pinned), now, pid],
                    )?;
                }
                if let Some(ks) = patch_clone.get("killSwitch").and_then(Value::as_bool) {
                    tx.execute(
                        "UPDATE projects SET kill_switch = ?1, updated_at = ?2 WHERE id = ?3",
                        params![i64::from(ks), now, pid],
                    )?;
                    if ks {
                        crate::restart_continue::stop_work_of_paused_project_on_conn(
                            tx, &pid, &now,
                        )?;
                    }
                }
                if let Some(ncp) = no_comment_policy {
                    tx.execute(
                        "UPDATE projects SET no_comment_policy = ?1, updated_at = ?2 WHERE id = ?3",
                        params![i64::from(ncp), now, pid],
                    )?;
                }
                if let Some(ci_env) = agent_ci_env {
                    tx.execute(
                        "UPDATE projects SET agent_ci_env = ?1, updated_at = ?2 WHERE id = ?3",
                        params![i64::from(ci_env), now, pid],
                    )?;
                }
                if !parsed_mode_patch.is_empty() {
                    let current = get_project_on_conn(tx, &pid)?;
                    if let Some(ref expected_path) = validated_mode_path
                        && &current.path != expected_path
                    {
                        return Err(DbError::Conflict {
                            code: "project_path_changed",
                            message: "Project path changed while updating project mode".to_string(),
                        });
                    }
                    let (next_mode, next_globs) = crate::models::resolve_project_mode_value(
                        current.project_mode,
                        current.code_scope_globs.as_deref(),
                        &parsed_mode_patch,
                        None,
                    )?;
                    let globs_json = next_globs
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()?;
                    tx.execute(
                        "UPDATE projects SET project_mode = ?1, code_scope_globs = ?2, updated_at = ?3 WHERE id = ?4",
                        params![next_mode.as_str(), globs_json, now, pid],
                    )?;
                }
                if let Some(val) = patch_clone.get("defaultBranch") {
                    tx.execute(
                        "UPDATE projects SET default_branch = ?1, updated_at = ?2 WHERE id = ?3",
                        params![val.as_str(), now, pid],
                    )?;
                }
                if let Some(default_provider) = parsed_defaults.default_provider.as_ref() {
                    tx.execute(
                        "UPDATE projects SET default_provider = ?1, updated_at = ?2 WHERE id = ?3",
                        params![default_provider.as_deref(), now, pid],
                    )?;
                }
                if let Some(default_model) = parsed_defaults.default_model.as_ref() {
                    tx.execute(
                        "UPDATE projects SET default_model = ?1, updated_at = ?2 WHERE id = ?3",
                        params![default_model.as_deref(), now, pid],
                    )?;
                }
                if let Some(default_effort) = parsed_defaults.default_effort.as_ref() {
                    tx.execute(
                        "UPDATE projects SET default_effort = ?1, updated_at = ?2 WHERE id = ?3",
                        params![default_effort.as_deref(), now, pid],
                    )?;
                }
                if let Some(val) = patch_clone.get("defaultAccounts") {
                    crate::multi_account::update_project_default_accounts_on_tx(
                        tx, &pid, val, &now,
                    )?;
                }
                if let Some(val) = patch_clone.get("autonomy") {
                    let normalized = if val.is_null() {
                        None
                    } else if let Some(raw) = val.as_str() {
                        let Some(valid) = crate::settings::normalize_autonomy_level(Some(raw))
                        else {
                            return Err(DbError::InvalidInput {
                                code: "invalid_autonomy",
                                message:
                                    "Field 'autonomy' must be 'read_only', 'supervised', 'auto', 'full', or null"
                                        .to_string(),
                            });
                        };
                        Some(valid)
                    } else {
                        return Err(DbError::InvalidInput {
                            code: "invalid_autonomy",
                            message:
                                "Field 'autonomy' must be 'read_only', 'supervised', 'auto', 'full', or null"
                                    .to_string(),
                        });
                    };
                    tx.execute(
                        "UPDATE projects SET autonomy = ?1, updated_at = ?2 WHERE id = ?3",
                        params![normalized, now, pid],
                    )?;
                }
                if patch_clone.get("autonomyMode").is_some()
                    || patch_clone.get("autonomy_mode").is_some()
                {
                    return Err(DbError::InvalidInput {
                        code: "use_autonomy_endpoint",
                        message:
                            "Use PUT /api/projects/:id/autonomy to change Dark Factory autonomy mode"
                                .to_string(),
                    });
                }
                if let Some(val) = patch_clone.get("factoryLimits") {
                    let stored = get_project_on_conn(tx, &pid)?.factory_limits;
                    let s = limits_to_store(stored.as_ref(), val, writer)?
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()?;
                    tx.execute(
                        "UPDATE projects SET factory_limits = ?1, updated_at = ?2 WHERE id = ?3",
                        params![s, now, pid],
                    )?;
                }
                if let Some(backend) = patch_clone
                    .get("execution")
                    .and_then(|e| e.get("backend"))
                    .and_then(Value::as_str)
                    && (backend == "local" || backend == "docker")
                {
                    tx.execute(
                        "UPDATE projects SET execution_backend = ?1, updated_at = ?2 WHERE id = ?3",
                        params![backend, now, pid],
                    )?;
                }
                tx.execute(
                    "UPDATE projects SET updated_at = ?1 WHERE id = ?2",
                    params![now, pid],
                )?;
                let proj = get_project_on_conn(tx, &pid)?;
                let _ =
                    append_event_on_conn(tx, None, "project.updated", &json!({ "project": proj }))?;
                Ok(())
            })
        })?;
        self.get_project(id)
    }

    pub fn reorder_projects(&self, ids: &[String]) -> Result<Vec<ProjectRecord>, DbError> {
        let now = now_iso();
        let list = ids.to_vec();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for (idx, pid) in list.iter().enumerate() {
                    tx.execute(
                        "UPDATE projects SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                        params![idx as i64, now, pid],
                    )?;
                }
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "projects.reordered",
                    &json!({ "projectIds": list }),
                )?;
                Ok(())
            })
        })?;
        self.list_projects(false)
    }

    pub fn archive_project(&self, id: &str) -> Result<(), DbError> {
        let _ = self.get_project(id)?;
        let now = now_iso();
        let pid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                crate::held_queue::ensure_project_archivable_no_held_on_tx(tx, &pid)?;
                let already_archived: bool = tx.query_row(
                    "SELECT archived_at IS NOT NULL FROM projects WHERE id = ?1",
                    [&pid],
                    |r| r.get(0),
                )?;
                crate::held_queue::park_queued_for_archive_in_project_on_tx(tx, &pid, &now)?;
                tx.execute(
                    "UPDATE projects SET archived_at = COALESCE(archived_at, ?1), updated_at = ?1 WHERE id = ?2",
                    params![now, pid],
                )?;
                crate::limit_resume::close_project_limit_resumes_on_conn(
                    tx,
                    &pid,
                    crate::limit_resume::LimitResumeReason::Stopped,
                )?;
                if !already_archived {
                    crate::pm_wake::retire_board_wakes(tx, &pid)?;
                    let parents =
                        af_desk_db_sessions::pm_swarm::work::pm_work_archived_parents_for_project_on_conn(
                            tx, &pid,
                        )?;
                    if !parents.is_empty() {
                        let need_board = parents.iter().any(|sid| {
                            af_desk_db_sessions::pm_swarm::work::has_unfinished_checks_for_parent_on_conn(
                                tx, sid,
                            )
                            .unwrap_or(false)
                        });
                        let board_json = if need_board {
                            self.data_dir().and_then(|dir| {
                                crate::ProjectionReader::for_data_dir(dir)
                                    .work_board_snapshot_json()
                            })
                        } else {
                            None
                        };
                        for parent_sid in parents {
                            af_desk_db_sessions::pm_swarm::work::mark_archived_parent_failures_seen_on_conn(
                                tx,
                                &parent_sid,
                                board_json.as_ref(),
                            )?;
                        }
                    }
                }
                let payload = json!({ "projectId": pid, "archivedAt": now });
                let _ = append_event_on_conn(tx, None, "project.archived", &payload)?;
                let _ = append_event_on_conn(tx, None, "project.removed", &payload)?;
                Ok(())
            })
        })
    }

    pub fn refresh_project_git(&self, id: &str) -> Result<ProjectRecord, DbError> {
        let proj = self.get_project(id)?;
        let is_git = Path::new(&proj.path).join(".git").exists();
        let now = now_iso();
        let pid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE projects SET is_git_repo = ?1, updated_at = ?2 WHERE id = ?3",
                    params![i64::from(is_git), now, pid],
                )?;
                let updated = get_project_on_conn(tx, &pid)?;
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "project.updated",
                    &json!({ "project": updated }),
                )?;
                Ok(())
            })
        })?;
        self.get_project(id)
    }

    pub fn disconnect_project_github(&self, id: &str) -> Result<ProjectRecord, DbError> {
        let _ = self.get_project(id)?;
        let now = now_iso();
        let pid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE projects SET kind = 'local', github = NULL, updated_at = ?1 WHERE id = ?2",
                    params![now, pid],
                )?;
                let updated = get_project_on_conn(tx, &pid)?;
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "project.github_disconnected",
                    &json!({ "projectId": pid }),
                )?;
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "project.updated",
                    &json!({ "project": updated }),
                )?;
                Ok(())
            })
        })?;
        self.get_project(id)
    }

    pub fn patch_settings_json(&self, data_dir: &Path, patch: &Value) -> Result<Value, DbError> {
        self.patch_settings_json_for_actor(data_dir, patch, crate::settings::SettingsWriter::Other)
    }

    pub fn patch_settings_json_for_actor(
        &self,
        data_dir: &Path,
        patch: &Value,
        writer: crate::settings::SettingsWriter,
    ) -> Result<Value, DbError> {
        self.patch_settings_json_for_actor_with_reply_style(data_dir, patch, writer, false)
    }

    pub fn patch_settings_json_for_actor_with_reply_style(
        &self,
        data_dir: &Path,
        patch: &Value,
        writer: crate::settings::SettingsWriter,
        reply_style_enabled: bool,
    ) -> Result<Value, DbError> {
        let is_owner = writer != crate::settings::SettingsWriter::Other;
        if crate::settings::accepts_reply_style_disable(patch, is_owner)? {
            let saved = self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    let mut current = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
                    crate::personal_safety::disable_feature_state_on_conn(tx)?;
                    if current["personalAssist"]["replyStyleEnabled"] != false {
                        merge_settings_value(&mut current, patch);
                        persist_settings_on_conn(tx, data_dir, &current)?;
                    }
                    Ok(project_settings_for_read(&current))
                })
            })?;
            self.disable_personal_assist_work()?;
            return Ok(saved);
        }
        let opt_in_touch = crate::settings::inspect_opt_in_settings_patch(patch);
        if writer != crate::settings::SettingsWriter::LocalOwner
            && opt_in_touch.touches_local_owner_only()
        {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Only the local Nara owner can modify LSP or bot memory restore settings."
                    .into(),
            });
        }
        let persisted_for_gate = try_read_persisted_settings_json(data_dir).ok();
        if !is_owner
            && (opt_in_touch.touches_owner_approval()
                || crate::settings::touches_project_skill_approval_removal(
                    patch,
                    persisted_for_gate.as_ref(),
                )
                || crate::settings::patch_touches_owner_account_failover_opt_in(
                    patch,
                    persisted_for_gate.as_ref(),
                )
                || patch
                    .get("providers")
                    .and_then(Value::as_object)
                    .is_some_and(|p| p.get("cliAutoUpdate").is_some()))
        {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Only the Nara owner can modify policy or opt-in settings.".into(),
            });
        }
        crate::settings::validate_settings_patch(patch)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                apply_settings_patch_on_conn_with_reply_style(
                    tx,
                    data_dir,
                    patch,
                    is_owner,
                    reply_style_enabled,
                )
            })
        })
    }

    pub fn patch_settings_json_for_server_with_reply_style(
        &self,
        data_dir: &Path,
        patch: &Value,
        writer: crate::settings::SettingsWriter,
        reply_style_enabled: bool,
    ) -> Result<Value, DbError> {
        self.patch_settings_json_for_server_with_project_skill_pins(
            data_dir,
            patch,
            writer,
            reply_style_enabled,
            None,
        )
    }

    pub fn patch_settings_json_for_server_with_project_skill_pins(
        &self,
        data_dir: &Path,
        patch: &Value,
        writer: crate::settings::SettingsWriter,
        reply_style_enabled: bool,
        project_skill_pins: Option<&std::collections::BTreeMap<String, Value>>,
    ) -> Result<Value, DbError> {
        let is_owner = writer != crate::settings::SettingsWriter::Other;
        if project_skill_pins.is_some() && !is_owner {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Only the owner can approve project skills.".into(),
            });
        }
        if is_owner
            && project_skill_pins.is_none()
            && patch
                .get("projects")
                .and_then(Value::as_object)
                .is_some_and(|projects| {
                    projects.values().any(|entry| {
                        entry
                            .get(crate::settings::PROJECT_APPROVED_SKILLS_KEY)
                            .and_then(Value::as_array)
                            .is_some_and(|items| !items.is_empty())
                    })
                })
        {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "Refresh the project skills and approve the current files.".to_owned(),
            });
        }
        if crate::settings::accepts_reply_style_disable(patch, is_owner)? {
            if project_skill_pins.is_some() {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: "Change reply style separately.".into(),
                });
            }
            let saved = self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    let prev_persisted = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
                    let mut current = prev_persisted.clone();
                    crate::personal_safety::disable_feature_state_on_conn(tx)?;
                    if current["personalAssist"]["replyStyleEnabled"] != false {
                        merge_settings_value(&mut current, patch);
                        let (effect, _) =
                            af_desk_db_base::write::settle_sessions_limit_resume_patch_on_tx(
                                tx,
                                &prev_persisted,
                                &mut current,
                                patch,
                                now_millis(),
                            )?;
                        if effect.close_pending_exec_resumes || effect.close_pending_notifications {
                            crate::limit_resume::close_pending_limit_reservations_on_tx(
                                tx,
                                effect.close_pending_notifications,
                            )?;
                        }
                        return persist_settled_settings_on_conn_with_reply_style(
                            tx, data_dir, &current, false,
                        );
                    }
                    let policy =
                        af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(
                            tx, data_dir,
                        );
                    Ok(
                        crate::settings::project_settings_for_read_with_limit_resume_policy(
                            &current, policy,
                        ),
                    )
                })
            })?;
            self.disable_personal_assist_work()?;
            return Ok(saved);
        }
        let opt_in_touch = crate::settings::inspect_opt_in_settings_patch(patch);
        if writer != crate::settings::SettingsWriter::LocalOwner
            && opt_in_touch.touches_local_owner_only()
        {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Only the local Nara owner can modify LSP or bot memory restore settings."
                    .into(),
            });
        }
        let persisted_for_gate = try_read_persisted_settings_json(data_dir).ok();
        if !is_owner
            && (opt_in_touch.touches_owner_approval()
                || crate::settings::touches_project_skill_approval_removal(
                    patch,
                    persisted_for_gate.as_ref(),
                )
                || crate::settings::patch_touches_owner_account_failover_opt_in(
                    patch,
                    persisted_for_gate.as_ref(),
                )
                || patch
                    .get("providers")
                    .and_then(Value::as_object)
                    .is_some_and(|p| p.get("cliAutoUpdate").is_some()))
        {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Only the Nara owner can modify policy or opt-in settings.".into(),
            });
        }
        crate::settings::validate_settings_patch(patch)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                apply_settings_patch_on_conn_with_limit_resume(
                    tx,
                    data_dir,
                    patch,
                    is_owner,
                    reply_style_enabled,
                    project_skill_pins,
                )
            })
        })
    }

    pub fn ensure_limit_resume_install_origin(
        &self,
        probe: crate::settings::LimitResumeInstallOrigin,
    ) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
        self.with_conn(|conn| {
            af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(conn, probe)
        })
    }

    pub fn read_limit_resume_install_origin(
        &self,
    ) -> Result<crate::settings::LimitResumeInstallOrigin, DbError> {
        self.with_conn(af_desk_db_base::write::read_limit_resume_install_origin_on_conn)
    }

    pub fn inspect_install_origin_recovery(
        &self,
        data_dir: &Path,
    ) -> Result<crate::settings::InstallOriginRecoveryInspection, DbError> {
        self.with_conn(|conn| {
            af_desk_db_base::write::inspect_install_origin_recovery_on_conn(conn, data_dir)
        })
    }

    pub fn confirm_install_origin_recovery(
        &self,
        data_dir: &Path,
        expected_generation: Option<u64>,
    ) -> Result<crate::settings::InstallOriginRecoveryReport, DbError> {
        self.confirm_install_origin_recovery_with_reply_style(data_dir, expected_generation, false)
    }

    pub fn confirm_install_origin_recovery_with_reply_style(
        &self,
        data_dir: &Path,
        expected_generation: Option<u64>,
        reply_style_enabled: bool,
    ) -> Result<crate::settings::InstallOriginRecoveryReport, DbError> {
        self.with_conn(|conn| {
            confirm_install_origin_recovery_on_conn(
                conn,
                data_dir,
                expected_generation,
                reply_style_enabled,
            )
        })
    }

    pub fn resolve_effective_sessions_limit_policy(
        &self,
        data_dir: &Path,
    ) -> crate::settings::EffectiveSessionsLimitPolicy {
        self.with_conn(|conn| {
            Ok(
                af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(
                    conn, data_dir,
                ),
            )
        })
        .unwrap_or(crate::settings::EffectiveSessionsLimitPolicy::Withheld(
            crate::settings::LimitResumePolicyBlockReason::InstallOriginUnknown,
        ))
    }

    pub fn try_read_settings_json_for_limit_resume(
        &self,
        data_dir: &Path,
        reply_style_enabled: bool,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let raw = try_read_persisted_settings_json_on_conn(conn, data_dir)?;
            let policy = af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(
                conn, data_dir,
            );
            Ok(
                crate::settings::project_settings_for_read_with_reply_style_and_limit_resume_policy(
                    &raw,
                    reply_style_enabled,
                    policy,
                ),
            )
        })
    }

    pub fn execute_legacy_server_rollback(
        &self,
        data_dir: &Path,
    ) -> Result<crate::settings::LegacyServerRollbackReport, DbError> {
        self.with_conn(|conn| {
            af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
                conn,
                data_dir,
                crate::limit_resume::close_unconsented_exec_resumes_for_rollback_on_tx,
            )
        })
    }

    pub fn reconcile_after_legacy_rollback(
        &self,
        data_dir: &Path,
    ) -> Result<crate::settings::LegacyRollbackReconcileReport, DbError> {
        self.with_conn(|conn| {
            af_desk_db_base::write::reconcile_after_legacy_rollback_on_conn(
                conn,
                data_dir,
                |tx, close_notifications| {
                    Ok(crate::limit_resume::close_pending_limit_reservations_on_tx(
                        tx,
                        close_notifications,
                    )?
                    .closed_resumes)
                },
            )
        })
    }

    pub fn provider_settings_for_limit_resume_check(
        &self,
        data_dir: &Path,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let persisted = try_read_persisted_settings_json_on_conn(conn, data_dir)?;
            let settings = if crate::settings::read_provider_allowlist(&persisted).is_some() {
                persisted
            } else {
                let disabled = disabled_providers_from_settings(&persisted);
                initial_provider_policy_on_conn(conn, data_dir, persisted, &disabled).settings
            };
            let policy = af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(
                conn, data_dir,
            );
            Ok(
                crate::settings::project_settings_for_read_with_limit_resume_policy(
                    &settings, policy,
                ),
            )
        })
    }

    pub fn seed_initial_provider_policy_for_server(
        &self,
        data_dir: &Path,
        announce_event: bool,
    ) -> Result<crate::settings::ProviderPolicySeed, DbError> {
        let fast_path = self.with_conn(|conn| {
            let persisted = try_read_persisted_settings_json_on_conn(conn, data_dir)?;
            if crate::settings::read_provider_allowlist(&persisted).is_some()
                && all_transit_providers_seeded_on_conn(conn)?
            {
                let policy =
                    af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(
                        conn, data_dir,
                    );
                return Ok(Some(
                    crate::settings::project_settings_for_read_with_limit_resume_policy(
                        &persisted, policy,
                    ),
                ));
            }
            Ok(None)
        })?;
        if let Some(settings) = fast_path {
            return Ok(crate::settings::ProviderPolicySeed {
                settings,
                truncated: Vec::new(),
            });
        }
        let announce = if announce_event {
            SeedAnnounce::Event
        } else {
            SeedAnnounce::Silent
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut seed = ensure_initial_provider_policy_seeded_for_server_on_conn(
                    tx, data_dir, announce,
                )?;
                let policy =
                    af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(
                        tx, data_dir,
                    );
                seed.settings = crate::settings::project_settings_for_read_with_limit_resume_policy(
                    &seed.settings,
                    policy,
                );
                Ok(seed)
            })
        })
    }

    pub fn ensure_initial_provider_policy_seeded(
        &self,
        data_dir: &Path,
    ) -> Result<crate::settings::ProviderPolicySeed, DbError> {
        self.seed_initial_provider_policy_for_server(data_dir, true)
    }

    pub fn seed_initial_provider_policy_before_clients(
        &self,
        data_dir: &Path,
    ) -> Result<crate::settings::ProviderPolicySeed, DbError> {
        self.seed_initial_provider_policy_for_server(data_dir, false)
    }

    pub fn enroll_discovered_provider_models(
        &self,
        data_dir: &Path,
        provider: &str,
        model_ids: &[String],
    ) -> Result<bool, DbError> {
        let lower_prov = provider.trim().to_ascii_lowercase();
        let norm_prov = crate::settings::normalize_provider_id(&lower_prov);
        if !crate::settings::TRANSIT_PROVIDER_IDS.contains(&norm_prov) || model_ids.is_empty() {
            return Ok(false);
        }
        let valid_models: BTreeSet<String> = model_ids
            .iter()
            .map(|s| s.trim())
            .filter(|m| af_protocol::policy::is_valid_model_id(m))
            .map(ToString::to_string)
            .collect();
        if valid_models.is_empty() {
            return Ok(false);
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut base = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
                if crate::settings::read_provider_allowlist(&base).is_none() {
                    let seed = ensure_initial_provider_policy_seeded_for_server_on_conn(
                        tx,
                        data_dir,
                        SeedAnnounce::Event,
                    )?;
                    base = seed.settings;
                }
                if read_allowlist_mode_on_conn(tx)? != AllowlistEnrollmentMode::AutoManaged {
                    return Ok(false);
                }
                if crate::settings::is_provider_disabled(
                    norm_prov,
                    &disabled_providers_from_settings(&base),
                ) {
                    return Ok(false);
                }
                ensure_limit_resume_settings_write_allowed_on_conn(tx)?;
                let accounts = collect_active_accounts_for_provider_on_conn(tx, norm_prov);
                let group = provider_allowlist_group(norm_prov, &valid_models, &accounts);
                let (changed, truncated) = append_allowlist_groups(&mut base, vec![group]);
                log_allowlist_truncation("discovered_models", &truncated);
                if changed {
                    persist_seeded_settings_on_conn(tx, data_dir, &base, SeedAnnounce::Event)?;
                }
                Ok(changed)
            })
        })
    }

    pub fn append_account_to_provider_allowlist(
        &self,
        data_dir: &Path,
        provider: &str,
        account_id: &str,
        default_model: Option<&str>,
    ) -> Result<Vec<crate::settings::ProviderAllowlistTruncation>, DbError> {
        let lower_prov = provider.trim().to_ascii_lowercase();
        let norm_prov = crate::settings::normalize_provider_id(&lower_prov);
        let acct = account_id.trim();
        if !crate::settings::TRANSIT_PROVIDER_IDS.contains(&norm_prov) || acct.is_empty() {
            return Ok(Vec::new());
        }
        let acc_dm = default_model.and_then(normalize_account_default_model_for_allowlist);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut seed = ensure_initial_provider_policy_seeded_for_server_on_conn(
                    tx,
                    data_dir,
                    SeedAnnounce::Event,
                )?;
                if crate::settings::is_provider_disabled(
                    norm_prov,
                    &disabled_providers_from_settings(&seed.settings),
                ) {
                    return Ok(seed.truncated);
                }
                let base = &mut seed.settings;
                let mut models =
                    collect_existing_source_models_for_provider(data_dir, base, norm_prov);
                models.insert(crate::settings::CLI_DEFAULT_MODEL_TOKEN.to_string());
                if let Some(dm) = crate::settings::read_provider_default_model(base, norm_prov) {
                    models.insert(dm);
                }
                if let Some(ref dm) = acc_dm {
                    models.insert(dm.clone());
                }
                let mut additions: Vec<_> = models
                    .into_iter()
                    .map(|model| crate::settings::ProviderAllowlistEntry {
                        provider: norm_prov.to_string(),
                        model,
                        account: acct.to_string(),
                    })
                    .collect();
                if let Some(model) = acc_dm
                    && acct != "default"
                {
                    additions.push(crate::settings::ProviderAllowlistEntry {
                        provider: norm_prov.to_string(),
                        model,
                        account: "default".into(),
                    });
                }
                let (changed, truncated) =
                    append_allowlist_groups(base, vec![(norm_prov.to_string(), additions)]);
                if changed {
                    persist_guarded_settings_on_conn(tx, data_dir, base, false)?;
                }
                seed.truncated.extend(truncated);
                Ok(seed.truncated)
            })
        })
    }

    pub fn global_factory_state(&self, data_dir: &Path) -> Result<GlobalFactoryState, DbError> {
        GlobalFactoryState::from_settings(&try_read_settings_json(data_dir)?)
    }

    pub fn apply_global_factory_command(
        &self,
        data_dir: &Path,
        command: GlobalFactoryCommand,
    ) -> Result<GlobalFactoryState, DbError> {
        self.with_write_tx(|tx| {
            let mut settings = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
            let mut state = GlobalFactoryState::from_settings(&settings)?;
            state.kill_switch =
                match command {
                    GlobalFactoryCommand::Stop => true,
                    GlobalFactoryCommand::Resume { expected_revision }
                        if expected_revision == state.revision =>
                    {
                        false
                    }
                    GlobalFactoryCommand::Resume { .. } => return Err(DbError::Conflict {
                        code: "factory_revision_conflict",
                        message:
                            "The global stop setting changed. Read it again before releasing it."
                                .into(),
                    }),
                };
            state.revision = state
                .revision
                .checked_add(1)
                .ok_or_else(|| std::io::Error::other("Factory stop revision exhausted"))?;
            if !settings.is_object() {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: "Persisted settings.json must be an object".into(),
                });
            }
            if !settings.get("factory").is_some_and(Value::is_object) {
                settings["factory"] = json!({});
            }
            settings["factory"]["killSwitch"] = state.kill_switch.into();
            settings["factory"]["killSwitchRevision"] = state.revision.into();
            persist_guarded_settings_on_conn(tx, data_dir, &mut settings, false)?;
            Ok(state)
        })
    }

    pub fn toggle_provider_disabled_for_actor(
        &self,
        data_dir: &Path,
        provider_id: &str,
        enabled: bool,
        is_owner: bool,
    ) -> Result<Value, DbError> {
        let canonical = crate::settings::normalize_provider_id(provider_id).to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = try_read_persisted_settings_json(data_dir)?;
                let mut disabled = disabled_providers_from_settings(&current);
                if enabled {
                    disabled.retain(|x| x != &canonical);
                } else if !disabled.contains(&canonical) {
                    disabled.push(canonical.clone());
                }
                let updated = apply_settings_patch_on_conn_with_limit_resume(
                    tx,
                    data_dir,
                    &json!({ "providers": { "disabled": disabled } }),
                    is_owner,
                    false,
                    None,
                )?;
                let _ = append_providers_updated_on_conn(
                    tx,
                    &ProvidersUpdatedDbEvent {
                        provider: &canonical,
                        reason: "provider_toggled",
                        enabled: Some(enabled),
                        account_id: None,
                    },
                )?;
                Ok(updated["providers"]["disabled"].clone())
            })
        })
    }

    pub fn list_provider_accounts(&self) -> Result<Vec<Value>, DbError> {
        self.with_conn(list_provider_accounts_on_conn)
    }

    pub fn get_provider_account(&self, id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| get_provider_account_on_conn(conn, id))
    }

    pub fn create_provider_account(&self, input: &Value) -> Result<Value, DbError> {
        self.create_provider_account_inner(input, None)
    }

    pub fn create_provider_account_with_key(
        &self,
        input: &Value,
        registration_id: &str,
    ) -> Result<Value, DbError> {
        self.create_provider_account_inner(input, Some(registration_id))
    }

    pub fn provider_account_key_registrations(
        &self,
    ) -> Result<std::collections::HashMap<String, String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT g.account_id, g.registration_id
                 FROM provider_account_key_generations g
                 JOIN provider_accounts a ON a.id = g.account_id
                 WHERE g.registration_id IS NOT NULL",
            )?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = std::collections::HashMap::new();
            for row in rows {
                let (id, registration) = row?;
                out.insert(id, registration);
            }
            Ok(out)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn provider_account_key_generation(&self, id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT generation FROM provider_account_key_generations WHERE account_id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0))
        })
    }

    fn create_provider_account_inner(
        &self,
        input: &Value,
        register_key: Option<&str>,
    ) -> Result<Value, DbError> {
        let provider_kind = input
            .get("providerKind")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "providerKind is required".to_string(),
            })?
            .to_string();
        let raw_display_alias = match input.get("displayAlias") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_account_alias",
                    message: "displayAlias must be a string or null".to_string(),
                });
            }
        };
        let explicit_label = input
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let auth_mode = input
            .get("authMode")
            .and_then(Value::as_str)
            .unwrap_or("subscription_cli")
            .to_string();
        if !matches!(
            auth_mode.as_str(),
            "subscription_cli" | "api_key" | "local_none"
        ) {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Invalid authMode".to_string(),
            });
        }
        if matches!(
            provider_kind.as_str(),
            "openai_compat" | "ollama" | "lmstudio"
        ) && auth_mode == "subscription_cli"
        {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Local/compat provider cannot use subscription_cli".to_string(),
            });
        }
        let isolation = input
            .get("profileIsolation")
            .and_then(Value::as_str)
            .unwrap_or("host_default")
            .to_string();
        if !matches!(isolation.as_str(), "host_default" | "isolated_dir") {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Invalid profileIsolation".to_string(),
            });
        }
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let profile_dir = if isolation == "isolated_dir" {
            Some(
                input
                    .get("profileDir")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("profiles/{id}")),
            )
        } else {
            None
        };
        let vault_secret_ref = if auth_mode == "api_key" {
            Some(
                input
                    .get("vaultSecretRef")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("vault:"))
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("vault:provider_account_{id}")),
            )
        } else {
            None
        };
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let endpoint_url = input
            .get("endpointUrl")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let default_model = input
            .get("defaultModel")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let default_effort = input
            .get("defaultEffort")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let now = now_iso();
        let aid = id.clone();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if isolation == "isolated_dir"
                    && let Some(ref raw_dir) = profile_dir
                {
                    let cand_parts = normalize_profile_dir_key(self.data_dir(), raw_dir);
                    if !cand_parts.is_empty() {
                        let mut stmt = tx.prepare(
                            "SELECT profile_dir FROM provider_accounts
                             WHERE archived_at IS NULL
                               AND profile_isolation = 'isolated_dir'
                               AND profile_dir IS NOT NULL",
                        )?;
                        let existing_dirs = stmt.query_map([], |r| r.get::<_, String>(0))?;
                        for row in existing_dirs {
                            let other_raw = row?;
                            let other_parts = normalize_profile_dir_key(self.data_dir(), &other_raw);
                            if !other_parts.is_empty()
                                && (cand_parts == other_parts
                                    || cand_parts.starts_with(&other_parts)
                                    || other_parts.starts_with(&cand_parts))
                            {
                                return Err(DbError::Conflict {
                                    code: "profile_dir_conflict",
                                    message: "Profile directory is already assigned to another account.".to_string(),
                                });
                            }
                        }
                    }
                }
                let priority: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(priority), -1) + 1 FROM provider_accounts WHERE provider_kind = ?1",
                    [&provider_kind],
                    |r| r.get(0),
                )?;
                let lower_kind = provider_kind.trim().to_ascii_lowercase();
                let norm_kind = crate::settings::normalize_provider_id(&lower_kind).to_string();
                let existing_max: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(default_display_number), 0) FROM provider_accounts WHERE LOWER(TRIM(provider_kind)) = ?1 OR provider_kind = ?2",
                    params![&norm_kind, &provider_kind],
                    |r| r.get(0),
                )?;
                let counter_next: i64 = if crate::write_sessions::table_exists_on_conn(
                    tx,
                    "provider_display_counters",
                )? {
                    let stored: Option<i64> = tx
                        .query_row(
                            "SELECT next_number FROM provider_display_counters WHERE provider_kind = ?1",
                            [&norm_kind],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let allocated = stored.unwrap_or(1).max(existing_max + 1);
                    tx.execute(
                        "INSERT INTO provider_display_counters (provider_kind, next_number)
                         VALUES (?1, ?2)
                         ON CONFLICT(provider_kind) DO UPDATE SET next_number = excluded.next_number",
                        params![&norm_kind, allocated + 1],
                    )?;
                    allocated
                } else {
                    existing_max + 1
                };
                let default_display_number = counter_next;
                let display_alias = match raw_display_alias.as_deref() {
                    Some(raw) => crate::multi_account::validate_display_alias_on_conn(
                        tx,
                        &provider_kind,
                        None,
                        default_display_number,
                        raw,
                    )?,
                    None => None,
                };
                let label = display_alias
                    .clone()
                    .or(explicit_label.clone())
                    .unwrap_or_else(|| {
                        crate::multi_account::default_account_display_label(default_display_number)
                    });
                let auth_generation =
                    crate::multi_account::allocate_provider_account_auth_generation_on_conn(
                        tx, &aid,
                    )?;
                tx.execute(
                    "INSERT INTO provider_accounts (
                        id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                        vault_secret_ref, endpoint_url, enabled, priority, default_model,
                        default_effort, created_at, updated_at, archived_at,
                        default_display_number, display_alias, auth_generation
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, NULL, ?14, ?15, ?16)",
                    params![
                        aid,
                        provider_kind,
                        label,
                        auth_mode,
                        isolation,
                        profile_dir,
                        vault_secret_ref,
                        endpoint_url,
                        i64::from(enabled),
                        priority,
                        default_model,
                        default_effort,
                        now,
                        default_display_number,
                        display_alias,
                        auth_generation,
                    ],
                )?;
                if let Some(registration_id) = register_key {
                    bump_provider_account_key_generation_on_conn(
                        tx,
                        &aid,
                        Some(registration_id),
                    )?;
                }
                let _ = append_providers_updated_on_conn(
                    tx,
                    &ProvidersUpdatedDbEvent {
                        provider: &provider_kind,
                        reason: "account_changed",
                        enabled: None,
                        account_id: Some(&aid),
                    },
                )?;
                let direct_api = crate::read_bots::harness_is_direct_api(&provider_kind);
                let subscription = enabled && auth_mode == "subscription_cli";
                if subscription || direct_api {
                    ensure_open_channel_bindings_for_account_change_on_conn(
                        tx,
                        self.data_dir(),
                        &aid,
                        subscription,
                        direct_api,
                    )?;
                }
                Ok(())
            })
        })?;
        self.get_provider_account(&id)
    }

    pub fn update_provider_account(&self, id: &str, patch: &Value) -> Result<Value, DbError> {
        self.update_provider_account_for_actor(id, patch, None)
    }

    pub fn update_provider_account_for_actor(
        &self,
        id: &str,
        patch: &Value,
        owner_data_dir: Option<&Path>,
    ) -> Result<Value, DbError> {
        self.update_provider_account_inner(id, patch, owner_data_dir, None)
    }

    pub fn update_provider_account_profile_dirs_atomic(
        &self,
        updates: &[(String, String)],
    ) -> Result<Vec<(String, String, i64)>, DbError> {
        if updates.is_empty() {
            return Ok(Vec::new());
        }
        let now = now_iso();
        let data_dir = self.data_dir().map(Path::to_path_buf);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut rows: Vec<(String, String, String, Option<String>)> = Vec::new();
                {
                    let mut stmt = tx.prepare(
                        "SELECT id, provider_kind, profile_isolation, profile_dir
                         FROM provider_accounts
                         WHERE archived_at IS NULL",
                    )?;
                    let iter = stmt.query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    })?;
                    for row in iter {
                        rows.push(row?);
                    }
                }
                let mut next_by_id: std::collections::HashMap<String, String> =
                    std::collections::HashMap::new();
                for (aid, raw_dir) in updates {
                    let Some((_, _, isolation, _)) = rows.iter().find(|(id, _, _, _)| id == aid)
                    else {
                        return Err(DbError::NotFound {
                            code: "not_found",
                            message: format!("Provider account '{aid}' not found."),
                        });
                    };
                    if isolation != "isolated_dir" {
                        return Err(DbError::InvalidInput {
                            code: "invalid_profile_dir",
                            message: "profileDir can only be updated on isolated_dir accounts."
                                .to_string(),
                        });
                    }
                    let trimmed = raw_dir.trim();
                    let next_dir = if trimmed.is_empty() {
                        format!("profiles/{aid}")
                    } else {
                        trimmed.to_string()
                    };
                    next_by_id.insert(aid.clone(), next_dir);
                }
                let effective: Vec<(String, Vec<String>)> = rows
                    .iter()
                    .filter(|(_, _, iso, _)| iso == "isolated_dir")
                    .map(|(id, _, _, existing_dir)| {
                        let raw = next_by_id
                            .get(id)
                            .map(String::as_str)
                            .or(existing_dir.as_deref())
                            .filter(|s| !s.trim().is_empty())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| format!("profiles/{id}"));
                        (id.clone(), normalize_profile_dir_key(data_dir.as_deref(), &raw))
                    })
                    .collect();
                for i in 0..effective.len() {
                    for j in (i + 1)..effective.len() {
                        let (left_id, left_parts) = &effective[i];
                        let (right_id, right_parts) = &effective[j];
                        if !next_by_id.contains_key(left_id) && !next_by_id.contains_key(right_id) {
                            continue;
                        }
                        if !left_parts.is_empty()
                            && !right_parts.is_empty()
                            && (left_parts == right_parts
                                || left_parts.starts_with(right_parts)
                                || right_parts.starts_with(left_parts))
                        {
                            return Err(DbError::Conflict {
                                code: "profile_dir_conflict",
                                message:
                                    "Profile directory is already assigned to another account."
                                        .to_string(),
                            });
                        }
                    }
                }
                let mut changed = Vec::new();
                for (aid, next_dir) in &next_by_id {
                    let Some((_, provider_kind, _, prev_dir)) =
                        rows.iter().find(|(id, _, _, _)| id == aid)
                    else {
                        continue;
                    };
                    if prev_dir.as_deref() == Some(next_dir.as_str()) {
                        continue;
                    }
                    let next_gen =
                        crate::multi_account::allocate_provider_account_auth_generation_on_conn(
                            tx, aid,
                        )?;
                    tx.execute(
                        "UPDATE provider_accounts SET profile_dir = ?1, auth_generation = ?2, updated_at = ?3 WHERE id = ?4",
                        params![next_dir, next_gen, now, aid],
                    )?;
                    let _ = append_providers_updated_on_conn(
                        tx,
                        &ProvidersUpdatedDbEvent {
                            provider: provider_kind,
                            reason: "account_changed",
                            enabled: None,
                            account_id: Some(aid),
                        },
                    )?;
                    changed.push((aid.clone(), provider_kind.clone(), next_gen));
                }
                Ok(changed)
            })
        })
    }

    pub fn update_provider_account_with_key_rotation(
        &self,
        id: &str,
        patch: &Value,
        owner_data_dir: Option<&Path>,
        registration_id: &str,
    ) -> Result<Value, DbError> {
        self.update_provider_account_inner(id, patch, owner_data_dir, Some(registration_id))
    }

    fn update_provider_account_inner(
        &self,
        id: &str,
        patch: &Value,
        owner_data_dir: Option<&Path>,
        rotate_key: Option<&str>,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let aid = id.to_string();
        let patch_clone = patch.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = get_provider_account_on_conn(tx, id)?;
                let provider_kind = existing
                    .get("providerKind")
                    .and_then(Value::as_str)
                    .unwrap_or("all")
                    .to_string();
                let auth_mode = existing
                    .get("authMode")
                    .and_then(Value::as_str)
                    .unwrap_or("subscription_cli")
                    .to_string();
                let prev_enabled = existing
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let own_default_number = existing
                    .get("defaultDisplayNumber")
                    .and_then(Value::as_i64)
                    .filter(|n| *n > 0)
                    .unwrap_or(1);
                if let Some(raw_alias) = patch_clone.get("displayAlias") {
                    let next_alias = match raw_alias {
                        Value::Null => None,
                        Value::String(s) => crate::multi_account::validate_display_alias_on_conn(
                            tx,
                            &provider_kind,
                            Some(&aid),
                            own_default_number,
                            s,
                        )?,
                        _ => {
                            return Err(DbError::InvalidInput {
                                code: "invalid_account_alias",
                                message: "displayAlias must be a string or null".to_string(),
                            });
                        }
                    };
                    let next_label = next_alias.clone().unwrap_or_else(|| {
                        crate::multi_account::default_account_display_label(own_default_number)
                    });
                    tx.execute(
                        "UPDATE provider_accounts SET display_alias = ?1, label = ?2, updated_at = ?3 WHERE id = ?4",
                        params![next_alias, next_label, now, aid],
                    )?;
                } else if let Some(label) = patch_clone.get("label").and_then(Value::as_str) {
                    tx.execute(
                        "UPDATE provider_accounts SET label = ?1, updated_at = ?2 WHERE id = ?3",
                        params![label.trim(), now, aid],
                    )?;
                }
                if let Some(registration_id) = rotate_key {
                    bump_provider_account_key_generation_on_conn(
                        tx,
                        &aid,
                        Some(registration_id),
                    )?;
                    tx.execute(
                        "UPDATE provider_accounts SET updated_at = ?1 WHERE id = ?2",
                        params![now, aid],
                    )?;
                }
                let next_enabled = patch_clone.get("enabled").and_then(Value::as_bool);
                if let Some(enabled) = next_enabled {
                    tx.execute(
                        "UPDATE provider_accounts SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
                        params![i64::from(enabled), now, aid],
                    )?;
                }
                if let Some(v) = patch_clone.get("endpointUrl") {
                    tx.execute(
                        "UPDATE provider_accounts SET endpoint_url = ?1, updated_at = ?2 WHERE id = ?3",
                        params![v.as_str(), now, aid],
                    )?;
                }
                if let Some(v) = patch_clone.get("defaultModel") {
                    tx.execute(
                        "UPDATE provider_accounts SET default_model = ?1, updated_at = ?2 WHERE id = ?3",
                        params![v.as_str(), now, aid],
                    )?;
                }
                if let Some(v) = patch_clone.get("defaultEffort") {
                    tx.execute(
                        "UPDATE provider_accounts SET default_effort = ?1, updated_at = ?2 WHERE id = ?3",
                        params![v.as_str(), now, aid],
                    )?;
                }
                if let Some(raw_dir_val) = patch_clone.get("profileDir") {
                    let isolation = existing
                        .get("profileIsolation")
                        .and_then(Value::as_str)
                        .unwrap_or("host_default");
                    if isolation != "isolated_dir" {
                        return Err(DbError::InvalidInput {
                            code: "invalid_profile_dir",
                            message: "profileDir can only be updated on isolated_dir accounts."
                                .to_string(),
                        });
                    }
                    let next_dir = match raw_dir_val {
                        Value::Null => format!("profiles/{aid}"),
                        Value::String(s) => {
                            let trimmed = s.trim();
                            if trimmed.is_empty() {
                                format!("profiles/{aid}")
                            } else {
                                trimmed.to_string()
                            }
                        }
                        _ => {
                            return Err(DbError::InvalidInput {
                                code: "invalid_profile_dir",
                                message: "profileDir must be a string or null".to_string(),
                            });
                        }
                    };
                    let cand_parts = normalize_profile_dir_key(self.data_dir(), &next_dir);
                    if !cand_parts.is_empty() {
                        let mut stmt = tx.prepare(
                            "SELECT profile_dir FROM provider_accounts
                             WHERE archived_at IS NULL
                               AND id != ?1
                               AND profile_isolation = 'isolated_dir'
                               AND profile_dir IS NOT NULL",
                        )?;
                        let existing_dirs = stmt.query_map([&aid], |r| r.get::<_, String>(0))?;
                        for row in existing_dirs {
                            let other_raw = row?;
                            let other_parts = normalize_profile_dir_key(self.data_dir(), &other_raw);
                            if !other_parts.is_empty()
                                && (cand_parts == other_parts
                                    || cand_parts.starts_with(&other_parts)
                                    || other_parts.starts_with(&cand_parts))
                            {
                                return Err(DbError::Conflict {
                                    code: "profile_dir_conflict",
                                    message:
                                        "Profile directory is already assigned to another account."
                                            .to_string(),
                                });
                            }
                        }
                    }
                    let prev_dir = existing
                        .get("profileDir")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let next_parts = normalize_profile_dir_key(self.data_dir(), &next_dir);
                    let prev_parts = normalize_profile_dir_key(self.data_dir(), prev_dir);
                    if prev_parts != next_parts || prev_dir != next_dir {
                        let next_gen =
                            crate::multi_account::allocate_provider_account_auth_generation_on_conn(
                                tx, &aid,
                            )?;
                        tx.execute(
                            "UPDATE provider_accounts SET profile_dir = ?1, auth_generation = ?2, updated_at = ?3 WHERE id = ?4",
                            params![next_dir, next_gen, now, aid],
                        )?;
                    }
                }
                let _ = append_providers_updated_on_conn(
                    tx,
                    &ProvidersUpdatedDbEvent {
                        provider: &provider_kind,
                        reason: "account_changed",
                        enabled: None,
                        account_id: Some(&aid),
                    },
                )?;
                let direct_api = crate::read_bots::provider_account_is_direct_api_on_conn(tx, &aid)?;
                let enabled_changed = next_enabled.is_some_and(|enabled| enabled != prev_enabled);
                if direct_api && (enabled_changed || rotate_key.is_some()) {
                    ensure_open_channel_bindings_for_account_change_on_conn(
                        tx,
                        self.data_dir(),
                        &aid,
                        enabled_changed
                            && next_enabled == Some(true)
                            && auth_mode == "subscription_cli",
                        true,
                    )?;
                } else if let Some(enabled) = next_enabled
                    && enabled_changed
                {
                    if enabled && auth_mode == "subscription_cli" {
                        ensure_open_channel_bindings_for_account_change_on_conn(
                            tx,
                            self.data_dir(),
                            &aid,
                            true,
                            false,
                        )?;
                    } else if !enabled && auth_mode != "subscription_cli" {
                        ensure_open_channel_bindings_for_account_change_on_conn(
                            tx,
                            self.data_dir(),
                            &aid,
                            false,
                            false,
                        )?;
                    }
                }
                if let Some(data_dir) = owner_data_dir
                    && let Some(model) = patch_clone.get("defaultModel").and_then(Value::as_str).and_then(normalize_account_default_model_for_allowlist)
                    && existing.get("defaultModel").and_then(Value::as_str).and_then(normalize_account_default_model_for_allowlist).as_ref() != Some(&model)
                {
                    append_account_default_model_on_conn(tx, data_dir, &provider_kind, &aid, model)?;
                }
                Ok(())
            })
        })?;
        self.get_provider_account(id)
    }

    pub fn reorder_provider_accounts(&self, ids: &[String]) -> Result<Vec<Value>, DbError> {
        self.reorder_provider_accounts_for_actor(ids, true)
    }

    pub fn reorder_provider_accounts_for_actor(
        &self,
        ids: &[String],
        is_owner: bool,
    ) -> Result<Vec<Value>, DbError> {
        let now = now_iso();
        let list = ids.to_vec();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !is_owner {
                    for aid in &list {
                        let kind: Option<String> = tx
                            .query_row(
                                "SELECT provider_kind FROM provider_accounts WHERE id = ?1",
                                [aid],
                                |row| row.get(0),
                            )
                            .optional()?;
                        if kind.as_deref().is_some_and(|k| {
                            af_protocol::capabilities::CapabilityId::for_direct_api_runtime(k)
                                .is_some()
                        }) {
                            return Err(DbError::Forbidden {
                                code: "owner_required",
                                message:
                                    "Only the Nara owner can manage direct API provider accounts."
                                        .to_string(),
                            });
                        }
                    }
                }
                for (idx, aid) in list.iter().enumerate() {
                    tx.execute(
                        "UPDATE provider_accounts SET priority = ?1, updated_at = ?2 WHERE id = ?3",
                        params![idx as i64, now, aid],
                    )?;
                }
                let _ = append_providers_updated_on_conn(
                    tx,
                    &ProvidersUpdatedDbEvent {
                        provider: "all",
                        reason: "account_changed",
                        enabled: None,
                        account_id: None,
                    },
                )?;
                Ok(())
            })
        })?;
        self.list_provider_accounts()
    }

    pub fn ensure_direct_api_account_change_allowed(&self, id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| {
            ensure_open_channel_bindings_for_account_change_on_conn(
                conn,
                self.data_dir(),
                id,
                false,
                true,
            )
        })
    }

    pub fn delete_provider_account(&self, id: &str) -> Result<(), DbError> {
        self.delete_provider_account_inner(id, false, false)
    }

    pub fn delete_provider_account_revoking_key(&self, id: &str) -> Result<(), DbError> {
        self.delete_provider_account_inner(id, true, false)
    }

    pub(crate) fn delete_provider_account_inner(
        &self,
        id: &str,
        revoke_key: bool,
        require_idle: bool,
    ) -> Result<(), DbError> {
        let existing = self.get_provider_account(id)?;
        let provider_kind = existing
            .get("providerKind")
            .and_then(Value::as_str)
            .unwrap_or("all")
            .to_string();
        let auth_mode = existing
            .get("authMode")
            .and_then(Value::as_str)
            .unwrap_or("subscription_cli")
            .to_string();
        let aid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if require_idle {
                    Self::assert_provider_account_idle_on_tx(tx, &aid)?;
                }
                let direct_api =
                    crate::read_bots::provider_account_is_direct_api_on_conn(tx, &aid)?;
                if direct_api {
                    ensure_open_channel_bindings_for_account_change_on_conn(
                        tx,
                        self.data_dir(),
                        &aid,
                        false,
                        true,
                    )?;
                }
                let now = now_iso();
                crate::multi_account::clear_account_from_project_defaults_on_tx(tx, &aid, &now)?;
                if let Some(current_gen) = tx
                    .query_row(
                        "SELECT auth_generation FROM provider_accounts WHERE id = ?1 LIMIT 1",
                        [&aid],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                {
                    crate::multi_account::record_provider_account_auth_epoch_on_conn(
                        tx,
                        &aid,
                        current_gen,
                    )?;
                }
                crate::multi_account::retire_rate_limit_windows_on_tx(
                    tx,
                    &aid,
                    None,
                    "account_deleted",
                )?;
                tx.execute("DELETE FROM provider_accounts WHERE id = ?1", [&aid])?;
                if revoke_key {
                    bump_provider_account_key_generation_on_conn(tx, &aid, None)?;
                }
                let _ = append_providers_updated_on_conn(
                    tx,
                    &ProvidersUpdatedDbEvent {
                        provider: &provider_kind,
                        reason: "account_changed",
                        enabled: None,
                        account_id: Some(&aid),
                    },
                )?;
                if !direct_api && auth_mode != "subscription_cli" {
                    ensure_open_channel_bindings_for_account_change_on_conn(
                        tx,
                        self.data_dir(),
                        &aid,
                        false,
                        false,
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn list_mcp_installs(&self) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                        transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                        vault_refs_json, required_secrets_json, target_providers_json,
                        target_bot_ids_json, tool_manifest_sha256, last_test_ok, last_test_error,
                        last_tool_count, discovered_tools_json, installed_at, updated_at,
                        owner_confirmed
                 FROM mcp_marketplace_installs
                 ORDER BY installed_at DESC",
            )?;
            let rows = stmt.query_map([], row_to_mcp_install_json)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_mcp_install(&self, install_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| query_mcp_install_on_conn(conn, install_id))
    }

    pub fn get_mcp_install_with_snapshot(
        &self,
        install_id: &str,
    ) -> Result<(Value, McpInstallCasSnapshot), DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                        transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                        vault_refs_json, required_secrets_json, target_providers_json,
                        target_bot_ids_json, tool_manifest_sha256, last_test_ok, last_test_error,
                        last_tool_count, discovered_tools_json, installed_at, updated_at,
                        owner_confirmed
                 FROM mcp_marketplace_installs WHERE install_id = ?1 LIMIT 1",
                [install_id],
                |r| {
                    let snapshot = McpInstallCasSnapshot {
                        updated_at: r.get::<_, i64>(22)?,
                        spec_without_secrets_json: r.get::<_, String>(11)?,
                        vault_refs_json: r.get::<_, String>(12)?,
                    };
                    let install = row_to_mcp_install_json(r)?;
                    Ok((install, snapshot))
                },
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound {
                code: "mcp_install_not_found",
                message: format!("No MCP install {install_id}"),
            })
        })
    }

    pub fn upsert_mcp_install(&self, input: &Value) -> Result<McpInstallUpsertResult, DbError> {
        let install_id = input
            .get("installId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let catalog_id = input
            .get("catalogId")
            .and_then(Value::as_str)
            .unwrap_or("custom")
            .to_string();
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&catalog_id)
            .to_string();
        let title_ko = input
            .get("titleKo")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string();
        let publisher = input
            .get("publisher")
            .and_then(Value::as_str)
            .unwrap_or("community")
            .to_string();
        let trust_tier = input
            .get("trustTier")
            .and_then(Value::as_str)
            .filter(|v| {
                matches!(
                    *v,
                    "verified_official" | "verified_partner" | "community_pinned"
                )
            })
            .unwrap_or("community_pinned")
            .to_string();
        let category = input
            .get("category")
            .and_then(Value::as_str)
            .filter(|v| {
                matches!(
                    *v,
                    "dev_code"
                        | "docs_knowledge"
                        | "collab_messenger"
                        | "data_db"
                        | "browser_qa"
                        | "cloud_infra"
                )
            })
            .unwrap_or("dev_code")
            .to_string();
        let transport = input
            .get("transport")
            .and_then(Value::as_str)
            .filter(|v| matches!(*v, "stdio" | "streamable-http" | "sse"))
            .unwrap_or("stdio")
            .to_string();
        let empty_obj = json!({});
        let spec_val = input
            .get("specWithoutSecrets")
            .or_else(|| input.get("spec"))
            .unwrap_or(&empty_obj);
        let risk_tier = effective_mcp_install_risk_tier(
            Some(&catalog_id),
            Some(spec_val),
            input.get("riskTier").and_then(Value::as_str),
        )
        .to_string();
        let pinned_version = input
            .get("pinnedVersion")
            .and_then(Value::as_str)
            .unwrap_or("1.0.0")
            .to_string();
        let spec_json = serde_json::to_string(spec_val)?;
        let vault_refs_json = serde_json::to_string(input.get("vaultRefs").unwrap_or(&json!({})))?;
        let required_secrets_json =
            serde_json::to_string(input.get("requiredSecrets").unwrap_or(&json!([])))?;
        let target_providers_json =
            serde_json::to_string(input.get("targetProviders").unwrap_or(&json!([])))?;
        let target_bot_ids_json =
            serde_json::to_string(input.get("targetBotIds").unwrap_or(&json!([])))?;
        let enabled = i64::from(
            input
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        );
        let owner_confirmed = i64::from(
            input
                .get("ownerConfirmed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        );
        let now_ms = now_millis();
        let iid = install_id.clone();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut prev_keys = std::collections::BTreeSet::new();
                let prev_refs_raw: Option<String> = tx
                    .query_row(
                        "SELECT vault_refs_json FROM mcp_marketplace_installs WHERE install_id = ?1 LIMIT 1",
                        [&iid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(raw) = prev_refs_raw.as_deref() {
                    collect_vault_keys_from_refs_json(raw, &mut prev_keys);
                }
                tx.execute(
                    "INSERT INTO mcp_marketplace_installs (
                        install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                        transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                        vault_refs_json, required_secrets_json, target_providers_json,
                        target_bot_ids_json, owner_confirmed, installed_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)
                    ON CONFLICT(install_id) DO UPDATE SET
                        catalog_id = excluded.catalog_id,
                        name = excluded.name,
                        title_ko = excluded.title_ko,
                        publisher = excluded.publisher,
                        trust_tier = excluded.trust_tier,
                        category = excluded.category,
                        transport = excluded.transport,
                        risk_tier = excluded.risk_tier,
                        pinned_version = excluded.pinned_version,
                        enabled = excluded.enabled,
                        spec_without_secrets_json = excluded.spec_without_secrets_json,
                        vault_refs_json = excluded.vault_refs_json,
                        required_secrets_json = excluded.required_secrets_json,
                        target_providers_json = excluded.target_providers_json,
                        target_bot_ids_json = excluded.target_bot_ids_json,
                        owner_confirmed = excluded.owner_confirmed,
                        last_test_ok = CASE
                            WHEN mcp_marketplace_installs.catalog_id != excluded.catalog_id
                              OR mcp_marketplace_installs.transport != excluded.transport
                              OR mcp_marketplace_installs.spec_without_secrets_json != excluded.spec_without_secrets_json
                              OR mcp_marketplace_installs.vault_refs_json != excluded.vault_refs_json
                              OR mcp_marketplace_installs.owner_confirmed != excluded.owner_confirmed
                              OR excluded.vault_refs_json != '{}'
                            THEN NULL
                            ELSE mcp_marketplace_installs.last_test_ok
                        END,
                        last_test_error = CASE
                            WHEN mcp_marketplace_installs.catalog_id != excluded.catalog_id
                              OR mcp_marketplace_installs.transport != excluded.transport
                              OR mcp_marketplace_installs.spec_without_secrets_json != excluded.spec_without_secrets_json
                              OR mcp_marketplace_installs.vault_refs_json != excluded.vault_refs_json
                              OR mcp_marketplace_installs.owner_confirmed != excluded.owner_confirmed
                              OR excluded.vault_refs_json != '{}'
                            THEN NULL
                            ELSE mcp_marketplace_installs.last_test_error
                        END,
                        last_tool_count = CASE
                            WHEN mcp_marketplace_installs.catalog_id != excluded.catalog_id
                              OR mcp_marketplace_installs.transport != excluded.transport
                              OR mcp_marketplace_installs.spec_without_secrets_json != excluded.spec_without_secrets_json
                              OR mcp_marketplace_installs.vault_refs_json != excluded.vault_refs_json
                              OR mcp_marketplace_installs.owner_confirmed != excluded.owner_confirmed
                              OR excluded.vault_refs_json != '{}'
                            THEN NULL
                            ELSE mcp_marketplace_installs.last_tool_count
                        END,
                        tool_manifest_sha256 = CASE
                            WHEN mcp_marketplace_installs.catalog_id != excluded.catalog_id
                              OR mcp_marketplace_installs.transport != excluded.transport
                              OR mcp_marketplace_installs.spec_without_secrets_json != excluded.spec_without_secrets_json
                              OR mcp_marketplace_installs.vault_refs_json != excluded.vault_refs_json
                              OR mcp_marketplace_installs.owner_confirmed != excluded.owner_confirmed
                              OR excluded.vault_refs_json != '{}'
                            THEN NULL
                            ELSE mcp_marketplace_installs.tool_manifest_sha256
                        END,
                        discovered_tools_json = CASE
                            WHEN mcp_marketplace_installs.catalog_id != excluded.catalog_id
                              OR mcp_marketplace_installs.transport != excluded.transport
                              OR mcp_marketplace_installs.spec_without_secrets_json != excluded.spec_without_secrets_json
                              OR mcp_marketplace_installs.vault_refs_json != excluded.vault_refs_json
                              OR mcp_marketplace_installs.owner_confirmed != excluded.owner_confirmed
                              OR excluded.vault_refs_json != '{}'
                            THEN '[]'
                            ELSE mcp_marketplace_installs.discovered_tools_json
                        END,
                        updated_at = MAX(excluded.updated_at, mcp_marketplace_installs.updated_at + 1)",
                    params![
                        iid,
                        catalog_id,
                        name,
                        title_ko,
                        publisher,
                        trust_tier,
                        category,
                        transport,
                        risk_tier,
                        pinned_version,
                        enabled,
                        spec_json,
                        vault_refs_json,
                        required_secrets_json,
                        target_providers_json,
                        target_bot_ids_json,
                        owner_confirmed,
                        now_ms,
                    ],
                )?;
                let mut orphan_vault_keys = Vec::new();
                if !prev_keys.is_empty() {
                    let owner_prefix = (!iid.is_empty()).then(|| format!("mcp.{iid}."));
                    let mut referenced_keys = std::collections::BTreeSet::new();
                    let mut stmt =
                        tx.prepare("SELECT vault_refs_json FROM mcp_marketplace_installs")?;
                    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                    for row in rows {
                        let raw = row?;
                        collect_vault_keys_from_refs_json(&raw, &mut referenced_keys);
                    }
                    orphan_vault_keys = prev_keys
                        .into_iter()
                        .filter(|k| {
                            owner_prefix
                                .as_deref()
                                .is_some_and(|prefix| k.starts_with(prefix))
                                && !referenced_keys.contains(k)
                        })
                        .collect();
                }
                let install = query_mcp_install_on_conn(tx, &iid)?;
                Ok(McpInstallUpsertResult {
                    install,
                    orphan_vault_keys,
                })
            })
        })
    }

    /// Persists the outcome and discovered tool manifest of a real MCP install probe.
    pub fn record_mcp_install_test_result(
        &self,
        install_id: &str,
        ok: bool,
        error: Option<&str>,
        tool_manifest_sha256: Option<&str>,
        discovered_tools: &[Value],
        expected: &McpInstallCasSnapshot,
    ) -> Result<Option<Value>, DbError> {
        let now_ms = now_millis();
        let iid = install_id.to_string();
        let err_owned = error.map(ToString::to_string);
        let manifest_owned = tool_manifest_sha256.map(ToString::to_string);
        let tools_json = serde_json::to_string(discovered_tools)?;
        let tool_count = discovered_tools.len() as i64;
        let expected_updated_at = expected.updated_at;
        let expected_spec = expected.spec_without_secrets_json.clone();
        let expected_vault_refs = expected.vault_refs_json.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE mcp_marketplace_installs
                     SET last_test_ok = ?1,
                         last_test_error = ?2,
                         last_tool_count = ?3,
                         tool_manifest_sha256 = COALESCE(?4, tool_manifest_sha256),
                         discovered_tools_json = ?5,
                         updated_at = MAX(?6, updated_at + 1)
                     WHERE install_id = ?7
                       AND updated_at = ?8
                       AND spec_without_secrets_json = ?9
                       AND vault_refs_json = ?10",
                    params![
                        i64::from(ok),
                        err_owned,
                        tool_count,
                        manifest_owned,
                        tools_json,
                        now_ms,
                        iid,
                        expected_updated_at,
                        expected_spec,
                        expected_vault_refs,
                    ],
                )?;
                if changed == 0 {
                    return Ok(None);
                }
                query_mcp_install_on_conn(tx, &iid).map(Some)
            })
        })
    }

    pub fn update_mcp_install(&self, install_id: &str, patch: &Value) -> Result<Value, DbError> {
        let _ = self.get_mcp_install(install_id)?;
        let now_ms = now_millis();
        let iid = install_id.to_string();
        let patch_clone = patch.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(enabled) = patch_clone.get("enabled").and_then(Value::as_bool) {
                    tx.execute(
                        "UPDATE mcp_marketplace_installs SET enabled = ?1, updated_at = MAX(?2, updated_at + 1) WHERE install_id = ?3",
                        params![i64::from(enabled), now_ms, iid],
                    )?;
                }
                if let Some(providers) = patch_clone.get("targetProviders") {
                    let s = serde_json::to_string(providers)?;
                    tx.execute(
                        "UPDATE mcp_marketplace_installs SET target_providers_json = ?1, updated_at = MAX(?2, updated_at + 1) WHERE install_id = ?3",
                        params![s, now_ms, iid],
                    )?;
                }
                if let Some(bots) = patch_clone.get("targetBotIds") {
                    let s = serde_json::to_string(bots)?;
                    tx.execute(
                        "UPDATE mcp_marketplace_installs SET target_bot_ids_json = ?1, updated_at = MAX(?2, updated_at + 1) WHERE install_id = ?3",
                        params![s, now_ms, iid],
                    )?;
                }
                Ok(())
            })
        })?;
        self.get_mcp_install(install_id)
    }

    pub fn replace_mcp_install_vault_ref(
        &self,
        install_id: &str,
        ref_name: &str,
        vault_ref: &str,
    ) -> Result<McpInstallUpsertResult, DbError> {
        let now_ms = now_millis();
        let iid = install_id.to_string();
        let rname = ref_name.to_string();
        let vref = vault_ref.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let raw_refs: String = tx
                    .query_row(
                        "SELECT vault_refs_json FROM mcp_marketplace_installs WHERE install_id = ?1 LIMIT 1",
                        [&iid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "mcp_install_not_found",
                        message: format!("No MCP install {iid}"),
                    })?;
                let mut prev_keys = std::collections::BTreeSet::new();
                collect_vault_keys_from_refs_json(&raw_refs, &mut prev_keys);
                let mut refs_obj = match serde_json::from_str::<Value>(&raw_refs) {
                    Ok(Value::Object(map)) => map,
                    _ => serde_json::Map::new(),
                };
                refs_obj.insert(rname, Value::String(vref));
                let next_refs_json = serde_json::to_string(&Value::Object(refs_obj))?;
                tx.execute(
                    "UPDATE mcp_marketplace_installs
                     SET vault_refs_json = ?1,
                         last_test_ok = NULL,
                         last_test_error = NULL,
                         updated_at = MAX(?2, updated_at + 1)
                     WHERE install_id = ?3",
                    params![next_refs_json, now_ms, iid],
                )?;
                let mut orphan_vault_keys = Vec::new();
                if !prev_keys.is_empty() {
                    let owner_prefix = (!iid.is_empty()).then(|| format!("mcp.{iid}."));
                    let mut referenced_keys = std::collections::BTreeSet::new();
                    let mut stmt =
                        tx.prepare("SELECT vault_refs_json FROM mcp_marketplace_installs")?;
                    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                    for row in rows {
                        let raw = row?;
                        collect_vault_keys_from_refs_json(&raw, &mut referenced_keys);
                    }
                    orphan_vault_keys = prev_keys
                        .into_iter()
                        .filter(|k| {
                            owner_prefix
                                .as_deref()
                                .is_some_and(|prefix| k.starts_with(prefix))
                                && !referenced_keys.contains(k)
                        })
                        .collect();
                }
                let install = query_mcp_install_on_conn(tx, &iid)?;
                Ok(McpInstallUpsertResult {
                    install,
                    orphan_vault_keys,
                })
            })
        })
    }

    pub fn delete_mcp_install(&self, install_id: &str) -> Result<(), DbError> {
        let _ = self.get_mcp_install(install_id)?;
        let iid = install_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "DELETE FROM mcp_marketplace_installs WHERE install_id = ?1",
                    [&iid],
                )?;
                Ok(())
            })
        })
    }

    pub fn get_automation(&self, id: &str) -> Result<AutomationRecord, DbError> {
        self.list_automations()?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| DbError::NotFound {
                code: "automation_not_found",
                message: format!("No automation {id}"),
            })
    }

    pub fn create_automation(&self, input: &Value) -> Result<AutomationRecord, DbError> {
        self.create_automation_with_actor(input, "desktop_owner:local")
    }

    pub fn create_automation_with_actor(
        &self,
        input: &Value,
        actor: &str,
    ) -> Result<AutomationRecord, DbError> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "Automation name is required".to_string(),
            })?
            .to_string();
        let desc = input
            .get("description")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let source = input
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("user")
            .to_string();
        let mut trigger_val = input.get("trigger").unwrap_or(&json!({})).clone();
        normalize_automation_trigger_timezone_rule(&mut trigger_val, None, true, None)?;
        crate::validation::validate_schedule_payload_dates(&trigger_val)?;
        crate::validation::validate_schedule_payload_dates(input)?;
        let trigger = serde_json::to_string(&trigger_val)?;
        let action = serde_json::to_string(input.get("action").unwrap_or(&json!({})))?;
        let target = serde_json::to_string(input.get("target").unwrap_or(&json!({})))?;
        let guards = serde_json::to_string(input.get("guards").unwrap_or(&json!({})))?;
        let now = now_iso();
        let aid = id.clone();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO automations (
                        id, name, description, enabled, source, template_id, trigger, action,
                        target, guards, work_key, created_by, approved_autonomy, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
                    params![
                        aid,
                        name,
                        desc,
                        i64::from(enabled),
                        source,
                        input.get("templateId").and_then(Value::as_str),
                        trigger,
                        action,
                        target,
                        guards,
                        input.get("workKey").and_then(Value::as_str),
                        input.get("createdBy").and_then(Value::as_str),
                        input.get("approvedAutonomy").and_then(Value::as_str),
                        now,
                    ],
                )?;
                let now_ms = chrono::Utc::now().timestamp_millis();
                set_policy_flag_on_tx(
                    tx,
                    &format!("automation_autonomy_actor:{aid}"),
                    actor.trim(),
                    now_ms,
                )?;
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "automation.created",
                    &json!({ "automationId": aid }),
                )?;
                Ok(())
            })
        })?;
        self.get_automation(&id)
    }

    pub fn update_automation(&self, id: &str, patch: &Value) -> Result<AutomationRecord, DbError> {
        self.update_automation_with_actor(id, patch, "desktop_owner:local", true)
    }

    pub fn update_automation_with_actor(
        &self,
        id: &str,
        patch: &Value,
        actor: &str,
        is_owner: bool,
    ) -> Result<AutomationRecord, DbError> {
        let _ = self.get_automation(id)?;
        if let Some(trig) = patch.get("trigger") {
            crate::validation::validate_schedule_payload_dates(trig)?;
        }
        crate::validation::validate_schedule_payload_dates(patch)?;
        let now = now_iso();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let aid = id.to_string();
        let mut patch_clone = patch.clone();
        let actor_owned = actor.trim().to_string();
        let touches_exec_scope = patch_clone.get("approvedAutonomy").is_some()
            || patch_clone.get("action").is_some()
            || patch_clone.get("target").is_some()
            || patch_clone.get("trigger").is_some()
            || patch_clone.get("guards").is_some()
            || patch_clone.get("description").is_some()
            || patch_clone.get("name").is_some();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let reactivating = patch_clone.get("enabled").and_then(Value::as_bool)
                    == Some(true)
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM automations WHERE id = ?1 AND enabled = 0)",
                        [&aid],
                        |r| r.get::<_, bool>(0),
                    )?;
                let mut rule_switched = false;
                if let Some(mut trig) = patch_clone.get("trigger").cloned() {
                    let existing_trig_raw: Option<String> = tx
                        .query_row(
                            "SELECT trigger FROM automations WHERE id = ?1",
                            [&aid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let existing_trig = existing_trig_raw
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok());
                    rule_switched = normalize_automation_trigger_timezone_rule(
                        &mut trig,
                        existing_trig.as_ref(),
                        false,
                        Some(now_ms),
                    )?;
                    if let Some(obj) = patch_clone.as_object_mut() {
                        obj.insert("trigger".to_string(), trig);
                    }
                }
                if let Some(name) = patch_clone.get("name").and_then(Value::as_str) {
                    tx.execute(
                        "UPDATE automations SET name = ?1, updated_at = ?2 WHERE id = ?3",
                        params![name.trim(), now, aid],
                    )?;
                }
                if let Some(desc) = patch_clone.get("description") {
                    tx.execute(
                        "UPDATE automations SET description = ?1, updated_at = ?2 WHERE id = ?3",
                        params![desc.as_str(), now, aid],
                    )?;
                }
                let next_enabled = patch_clone.get("enabled").and_then(Value::as_bool);
                if let Some(enabled) = next_enabled {
                    tx.execute(
                        "UPDATE automations SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
                        params![i64::from(enabled), now, aid],
                    )?;
                }
                for (field, col) in [
                    ("trigger", "trigger"),
                    ("action", "action"),
                    ("target", "target"),
                    ("guards", "guards"),
                ] {
                    if let Some(val) = patch_clone.get(field) {
                        let s = serde_json::to_string(val)?;
                        let sql = format!(
                            "UPDATE automations SET {col} = ?1, updated_at = ?2 WHERE id = ?3"
                        );
                        tx.execute(&sql, params![s, now, aid])?;
                    }
                }
                if rule_switched {
                    align_automation_cursors_on_tx(tx, &aid, now_ms, &now)?;
                } else if reactivating {
                    tx.execute(
                        "UPDATE automation_schedule_cursors
                         SET evaluated_through_ms = MAX(evaluated_through_ms, ?1),
                             pending_slot_ms = NULL,
                             updated_at = ?2
                         WHERE automation_id = ?3",
                        params![now_ms, now, aid],
                    )?;
                }
                if !is_owner && touches_exec_scope {
                    set_policy_flag_on_tx(
                        tx,
                        &format!("automation_autonomy_actor:{aid}"),
                        &actor_owned,
                        now_ms,
                    )?;
                }
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "automation.updated",
                    &json!({ "automationId": aid }),
                )?;
                Ok(())
            })
        })?;
        self.get_automation(id)
    }

    pub fn delete_automation(&self, id: &str) -> Result<(), DbError> {
        let _ = self.get_automation(id)?;
        let aid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "DELETE FROM automation_schedules WHERE automation_id = ?1",
                    [&aid],
                )?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [format!("automation_autonomy_actor:{aid}")],
                )?;
                tx.execute("DELETE FROM automations WHERE id = ?1", [&aid])?;
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "automation.deleted",
                    &json!({ "automationId": aid }),
                )?;
                Ok(())
            })
        })
    }

    pub fn set_policy_flag(&self, key: &str, value: &str) -> Result<(), DbError> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| set_policy_flag_on_tx(tx, key, value, now_ms))
        })
    }

    pub fn get_policy_flag(&self, key: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let val: Option<String> = conn
                .query_row("SELECT value FROM desk_flags WHERE key = ?1", [key], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(val)
        })
    }

    pub fn delete_policy_flag(&self, key: &str) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute("DELETE FROM desk_flags WHERE key = ?1", [key])?;
                Ok(())
            })
        })
    }

    pub fn delete_policy_flags_by_prefix(&self, prefix: &str) -> Result<(), DbError> {
        if prefix.is_empty() {
            return Ok(());
        }
        let upper = prefix_exclusive_upper_bound(prefix);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(ref hi) = upper {
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key >= ?1 AND key < ?2",
                        params![prefix, hi],
                    )?;
                } else {
                    tx.execute("DELETE FROM desk_flags WHERE key >= ?1", params![prefix])?;
                }
                Ok(())
            })
        })
    }

    pub fn get_automation_created_at(
        &self,
        automation_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT created_at FROM automations WHERE id = ?1",
                [automation_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn get_bot_created_at_ms(&self, bot_id: &str) -> Result<Option<i64>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT created_at FROM bots WHERE bot_id = ?1",
                [bot_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn find_automation_id_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let sql = format!(
                "SELECT r.automation_id
                 FROM automation_runs r
                 JOIN sessions s ON s.id = r.session_id
                 WHERE r.session_id = ?1
                   AND {}
                 ORDER BY r.started_at DESC
                 LIMIT 1",
                automation_run_owns_session_sql("s")
            );
            let val: Option<String> = conn
                .query_row(&sql, [session_id], |r| r.get(0))
                .optional()?;
            Ok(val)
        })
    }

    pub fn find_automation_run_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<(String, String)>, DbError> {
        self.with_conn(|conn| {
            let val: Option<(String, String)> = conn
                .query_row(
                    "SELECT automation_id, triggered_by FROM automation_runs WHERE session_id = ?1 ORDER BY started_at DESC LIMIT 1",
                    [session_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            Ok(val)
        })
    }

    pub fn set_automation_schedule_flag(
        &self,
        automation_id: &str,
        project_id: &str,
        paused: Option<bool>,
        skip: Option<bool>,
        clear_override: bool,
    ) -> Result<(), DbError> {
        let _ = self.get_automation(automation_id)?;
        let now = now_iso();
        let aid = automation_id.to_string();
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO automation_schedules (automation_id, project_id, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(automation_id, project_id) DO NOTHING",
                    params![aid, pid, now],
                )?;
                if let Some(p) = paused {
                    tx.execute(
                        "UPDATE automation_schedules SET paused = ?1, updated_at = ?2
                         WHERE automation_id = ?3 AND project_id = ?4",
                        params![i64::from(p), now, aid, pid],
                    )?;
                }
                if let Some(s) = skip {
                    let skip_val = if s { Some(now.clone()) } else { None };
                    tx.execute(
                        "UPDATE automation_schedules SET skip_at = ?1, updated_at = ?2
                         WHERE automation_id = ?3 AND project_id = ?4",
                        params![skip_val, now, aid, pid],
                    )?;
                    if !s && pid != "_global" {
                        tx.execute(
                            "UPDATE automation_schedules SET skip_at = NULL, updated_at = ?1
                             WHERE automation_id = ?2 AND project_id = '_global' AND skip_at IS NOT NULL",
                            params![now, aid],
                        )?;
                    }
                }
                if clear_override {
                    tx.execute(
                        "UPDATE automation_schedules SET enabled_override = NULL, updated_at = ?1
                         WHERE automation_id = ?2 AND project_id = ?3",
                        params![now, aid, pid],
                    )?;
                }
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "schedule.updated",
                    &json!({
                        "action": "automation_schedule_updated",
                        "automationId": aid,
                        "projectId": pid,
                        "paused": paused,
                        "botId": Value::Null,
                        "routineId": Value::Null,
                        "runId": Value::Null,
                        "estop": Value::Null,
                    }),
                )?;
                Ok(())
            })
        })
    }

    pub fn set_automation_enabled_override(
        &self,
        automation_id: &str,
        project_id: &str,
        enabled: bool,
    ) -> Result<(), DbError> {
        let _ = self.get_automation(automation_id)?;
        let now = now_iso();
        let aid = automation_id.to_string();
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO automation_schedules (automation_id, project_id, enabled_override, updated_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(automation_id, project_id) DO UPDATE SET
                       enabled_override = excluded.enabled_override,
                       updated_at = excluded.updated_at",
                    params![aid, pid, i64::from(enabled), now],
                )?;
                let _ = append_event_on_conn(
                    tx,
                    None,
                    "schedule.updated",
                    &json!({
                        "action": "automation_schedule_updated",
                        "automationId": aid,
                        "projectId": pid,
                        "paused": Value::Null,
                        "botId": Value::Null,
                        "routineId": Value::Null,
                        "runId": Value::Null,
                        "estop": Value::Null,
                    }),
                )?;
                Ok(())
            })
        })
    }

    pub fn get_automation_run(&self, run_id: &str) -> Result<AutomationRunRecord, DbError> {
        self.query_automation_runs("WHERE id = ?1", [run_id])?
            .pop()
            .ok_or_else(|| DbError::NotFound {
                code: "automation_run_not_found",
                message: format!("No automation run {run_id}"),
            })
    }

    pub fn create_automation_run(
        &self,
        automation_id: &str,
        project_id: Option<&str>,
    ) -> Result<AutomationRunRecord, DbError> {
        self.create_automation_run_with_details(AutomationRunSpec {
            automation_id,
            project_id,
            triggered_by: "manual",
            status: "queued",
            session_id: None,
            skip_reason: None,
            work_key_override: None,
        })
    }

    pub fn create_automation_run_with_details(
        &self,
        spec: AutomationRunSpec<'_>,
    ) -> Result<AutomationRunRecord, DbError> {
        let auto = self.get_automation(spec.automation_id)?;
        let run_id = self.with_conn(|conn| {
            with_write_tx(conn, |tx| Self::insert_automation_run(tx, &auto, spec))
        })?;
        self.get_automation_run(&run_id)
    }

    fn insert_automation_run(
        tx: &Connection,
        auto: &AutomationRecord,
        spec: AutomationRunSpec<'_>,
    ) -> Result<String, DbError> {
        let (run_id, now) = (new_uuid(), now_iso());
        let finished_at = matches!(
            spec.status,
            "completed" | "failed" | "cancelled" | "skipped"
        )
        .then(|| now.clone());
        let started_by = if spec.triggered_by == "manual" {
            r#"{"kind":"user"}"#
        } else {
            r#"{"kind":"automation"}"#
        };
        let pid = spec.project_id;
        let scope_json = json!({ "projectId": pid }).to_string();
        let fallback;
        let work_key = match spec.work_key_override.or(auto.work_key.as_deref()) {
            Some(key) => key,
            None => {
                fallback = format!("automation:{}", auto.id);
                &fallback
            }
        };
        let admission_state = if spec.status == "queued" {
            crate::automation_guards_pr_feedback::AUTOMATION_ADMISSION_WAITING
        } else {
            crate::automation_guards_pr_feedback::AUTOMATION_ADMISSION_RESERVED
        };
        tx.execute(
            "INSERT INTO automation_runs (id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, skip_reason, session_id, started_at, finished_at, admission_state) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![run_id, auto.id, pid, spec.status, spec.triggered_by, started_by, auto.name, work_key, scope_json, spec.skip_reason, spec.session_id, now, finished_at, admission_state],
        )?;
        append_event_on_conn(
            tx,
            spec.session_id,
            "automation.run.started",
            &json!({ "runId": run_id, "automationId": auto.id, "status": spec.status, "triggeredBy": spec.triggered_by, "sessionId": spec.session_id }),
        )?;
        Ok(run_id)
    }

    pub fn update_automation_run_state(
        &self,
        run_id: &str,
        status: &str,
        session_id: Option<&str>,
        error: Option<&Value>,
        finished: bool,
    ) -> Result<AutomationRunRecord, DbError> {
        let _ = self.get_automation_run(run_id)?;
        Ok(self
            .update_automation_run_state_checked(
                run_id,
                AutomationRunStateUpdate {
                    status,
                    session_id,
                    clear_session_id: false,
                    error,
                    finished,
                    release_admission: false,
                    expected_status: None,
                    active_only: false,
                },
            )?
            .0)
    }

    pub fn update_automation_run_state_if_status(
        &self,
        run_id: &str,
        update: AutomationRunStateUpdate<'_>,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                apply_automation_run_state_update_tx(tx, run_id, &update)
            })
        })
    }

    pub fn update_automation_run_state_checked(
        &self,
        run_id: &str,
        update: AutomationRunStateUpdate<'_>,
    ) -> Result<(AutomationRunRecord, bool), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = apply_automation_run_state_update_tx(tx, run_id, &update)?;
                let record = read_automation_run_on_conn(tx, run_id)?;
                Ok((record, changed))
            })
        })
    }

    pub fn is_automation_project_paused(
        &self,
        automation_id: &str,
        project_id: &str,
    ) -> Result<bool, DbError> {
        self.automation_project_pause_for_target(Some(automation_id), project_id)
    }

    pub fn automation_project_pause_for_target(
        &self,
        automation_id: Option<&str>,
        project_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let pe: Option<i64> = conn
                .query_row(
                    "SELECT enabled FROM automation_projects WHERE project_id = ?1 LIMIT 1",
                    [project_id],
                    |r| r.get(0),
                )
                .optional()?;
            if pe == Some(0) {
                return Ok(true);
            }
            let sp: Option<i64> = conn
                .query_row(
                    "SELECT paused FROM automation_schedules WHERE automation_id = ?1 AND project_id = ?2 LIMIT 1",
                    params![automation_id, project_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(sp.unwrap_or(0) != 0)
        })
    }

    pub fn consume_automation_skip_next(
        &self,
        auto: &AutomationRecord,
        project_id: Option<&str>,
        slot: &str,
    ) -> Result<Option<AutomationRunRecord>, DbError> {
        let skipped = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for scope in project_id.into_iter().chain(["_global"]) {
                    let changed = tx.execute(
                        "UPDATE automation_schedules SET skip_at = NULL, updated_at = ?1
                         WHERE automation_id = ?2 AND project_id = ?3 AND skip_at IS NOT NULL",
                        params![now_iso(), auto.id, scope],
                    )?;
                    if changed != 0 {
                        return Self::insert_automation_run(
                            tx,
                            auto,
                            AutomationRunSpec {
                                automation_id: &auto.id,
                                project_id,
                                triggered_by: "cron",
                                status: "skipped",
                                session_id: None,
                                skip_reason: Some("skip_next"),
                                work_key_override: Some(slot),
                            },
                        )
                        .map(Some);
                    }
                }
                Ok(None)
            })
        })?;
        skipped.map(|id| self.get_automation_run(&id)).transpose()
    }

    pub fn has_automation_run_for_work_key(
        &self,
        automation_id: &str,
        work_key: &str,
    ) -> Result<bool, DbError> {
        let aid = automation_id.to_string();
        let wk = work_key.to_string();
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM automation_runs
                 WHERE automation_id = ?1 AND work_key = ?2",
                params![aid, wk],
                |r| r.get(0),
            )?;
            Ok(count > 0)
        })
    }

    pub fn has_automation_run_for_work_key_and_project(
        &self,
        automation_id: &str,
        work_key: &str,
        project_id: Option<&str>,
    ) -> Result<bool, DbError> {
        let aid = automation_id.to_string();
        let wk = work_key.to_string();
        let pid = project_id.map(ToString::to_string);
        self.with_conn(|conn| {
            let count: i64 = match pid.as_deref() {
                Some(p) => conn.query_row(
                    "SELECT COUNT(*) FROM automation_runs
                     WHERE automation_id = ?1 AND work_key = ?2
                       AND (project_id = ?3 OR project_id IS NULL)",
                    params![aid, wk, p],
                    |r| r.get(0),
                )?,
                None => conn.query_row(
                    "SELECT COUNT(*) FROM automation_runs
                     WHERE automation_id = ?1 AND work_key = ?2",
                    params![aid, wk],
                    |r| r.get(0),
                )?,
            };
            Ok(count > 0)
        })
    }

    pub fn find_active_automation_runs(
        &self,
        automation_id: &str,
        work_key: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<AutomationRunRecord>, DbError> {
        self.query_automation_runs(
            "WHERE status IN ('queued', 'running')
               AND (automation_id = ?1 OR work_key = ?2 OR automation_id IN (
                     SELECT id FROM automations
                     WHERE COALESCE(work_key, 'automation:' || id) = ?2))
               AND (?3 IS NULL OR project_id IS NULL OR project_id = ?3)
             ORDER BY started_at DESC",
            params![automation_id, work_key, project_id],
        )
    }

    pub fn is_automation_run_session(&self, session_id: &str) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        self.with_conn(|conn| {
            let sql = format!(
                "SELECT 1
                 FROM sessions s
                 WHERE s.id = ?1
                   AND (
                     COALESCE(json_extract(s.started_by, '$.kind'), '') = 'automation'
                     OR COALESCE(json_extract(s.start_meta, '$.automationRunOwned'), 0) = 1
                     OR (
                       {}
                       AND EXISTS (
                         SELECT 1 FROM automation_runs r WHERE r.session_id = s.id
                       )
                     )
                   )
                 LIMIT 1",
                automation_run_owns_session_sql("s")
            );
            let found: Option<i64> = conn.query_row(&sql, [&sid], |r| r.get(0)).optional()?;
            Ok(found.is_some())
        })
    }

    pub fn is_automation_run_turn(&self, session_id: &str, turn_id: &str) -> Result<bool, DbError> {
        if self.is_automation_run_session(session_id)? {
            return Ok(true);
        }
        let sid = session_id.to_string();
        let tid = turn_id.to_string();
        self.with_conn(|conn| {
            let found: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM items i
                     WHERE i.session_id = ?1
                       AND i.turn_id = ?2
                       AND i.kind = 'user_message'
                       AND json_valid(i.data)
                       AND EXISTS (
                         SELECT 1 FROM automation_runs r
                         WHERE r.session_id = i.session_id
                           AND json_extract(i.data, '$.clientMessageId') = 'auto-run-' || r.id
                       )
                     LIMIT 1",
                    params![sid, tid],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(found.is_some())
        })
    }

    pub fn import_automations(&self, items: &[Value]) -> Result<Vec<AutomationRecord>, DbError> {
        self.import_automations_inner(items, Some("desktop_owner:local"))
    }

    pub fn import_automations_with_actor(
        &self,
        items: &[Value],
        actor: &str,
    ) -> Result<Vec<AutomationRecord>, DbError> {
        self.import_automations_inner(items, Some(actor))
    }

    fn import_automations_inner(
        &self,
        items: &[Value],
        actor: Option<&str>,
    ) -> Result<Vec<AutomationRecord>, DbError> {
        if items.is_empty() || items.len() > 200 {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Import requires 1 to 200 automation items".to_string(),
            });
        }
        let now = now_iso();
        let mut created_ids = Vec::with_capacity(items.len());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for (idx, item) in items.iter().enumerate() {
                    let name = item.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| DbError::InvalidInput { code: "invalid_request", message: format!("Automation item #{idx} is missing a non-empty name") })?;
                    let trigger = item.get("trigger").cloned().unwrap_or_else(|| json!({ "type": "manual" }));
                    crate::validation::validate_schedule_payload_dates(&trigger)?;
                    crate::validation::validate_schedule_payload_dates(item)?;
                    let id = new_uuid();
                    let desc = item.get("description").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
                    let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                    let work_key = item.get("workKey").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
                    let empty = json!({});
                    tx.execute(
                        "INSERT INTO automations (id, name, description, enabled, source, trigger, action, target, guards, work_key, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 'imported', ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        params![id, name, desc, i64::from(enabled), serde_json::to_string(&trigger)?, serde_json::to_string(item.get("action").unwrap_or(&empty))?, serde_json::to_string(item.get("target").unwrap_or(&empty))?, serde_json::to_string(item.get("guards").unwrap_or(&empty))?, work_key, now, now],
                    )?;
                    if let Some(actor_name) = actor {
                        set_policy_flag_on_tx(
                            tx,
                            &format!("automation_autonomy_actor:{id}"),
                            actor_name,
                            now_millis(),
                        )?;
                    }
                    created_ids.push(id);
                }
                let _ = append_event_on_conn(tx, None, "automation.imported", &json!({ "count": created_ids.len(), "ids": created_ids }))?;
                Ok(())
            })
        })?;
        created_ids
            .iter()
            .map(|id| self.get_automation(id))
            .collect()
    }

    pub fn cancel_automation_run(&self, run_id: &str) -> Result<AutomationRunRecord, DbError> {
        self.update_automation_run_state(run_id, "cancelled", None, None, true)
    }

    pub fn get_project_automation_settings(&self, project_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let enabled: Option<i64> = conn
                .query_row(
                    "SELECT enabled FROM automation_projects WHERE project_id = ?1 LIMIT 1",
                    [project_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(json!({
                "projectId": project_id,
                "enabled": enabled.map(|v| v != 0).unwrap_or(true),
            }))
        })
    }

    pub fn set_project_automation_settings(
        &self,
        project_id: &str,
        enabled: bool,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO automation_projects (project_id, enabled, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(project_id) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
                    params![pid, i64::from(enabled), now],
                )?;
                Ok(())
            })
        })?;
        self.get_project_automation_settings(project_id)
    }
}

const GITHUB_SYNC_INTERVAL_MS: i64 = 60_000;
const GITHUB_PR_SELECT: &str = "SELECT project_id, number, title, state, url, head_branch, base_branch, head_sha, checks, review_decision, reviews, mergeable, linked_issues, requested_reviewers, commits, session_id, created_at, updated_at, merged_at, closed_at, author, synced_at FROM github_prs";

fn str_f<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn lc_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

fn lc_match(raw: Option<&str>, allowed: &[&'static str]) -> Option<&'static str> {
    let lc = lc_trimmed(raw)?;
    allowed.iter().copied().find(|&v| v == lc)
}

/// Normalizes a GitHub issue `state_reason` to the lowercase contract enum.
pub fn normalize_github_issue_state_reason(raw: Option<&str>) -> Option<&'static str> {
    lc_match(raw, &["completed", "not_planned", "duplicate"])
}

/// Normalizes a GitHub PR `review_decision` to the contract `ReviewDecision` enum.
pub fn normalize_github_review_decision(raw: Option<&str>) -> &'static str {
    lc_match(raw, &["approved", "changes_requested", "review_required"]).unwrap_or("none")
}

/// Normalizes a GitHub PR `mergeable` string to the contract `Mergeable` enum.
pub fn normalize_github_mergeable(raw: Option<&str>) -> &'static str {
    lc_match(raw, &["mergeable", "conflicting"]).unwrap_or("unknown")
}

/// Normalizes a GitHub PR `state` (`draft`, `open`, `closed`, `merged`).
pub fn normalize_github_pr_state(raw: Option<&str>, is_draft: bool) -> &'static str {
    let st = lc_match(raw, &["draft", "closed", "merged", "open"]);
    if is_draft && matches!(st, None | Some("open" | "draft")) {
        return "draft";
    }
    st.unwrap_or("open")
}

fn normalize_github_labels(raw: Option<&Value>) -> Vec<String> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|i| i.as_str().or_else(|| str_f(i, "name")))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Normalizes a raw `statusCheckRollup` array or existing summary into `GithubChecksSummary`.
pub fn normalize_github_checks_summary(raw: Option<&Value>) -> Value {
    let items: &[Value] = match raw {
        Some(Value::Array(arr)) => arr.as_slice(),
        Some(Value::Object(obj)) => obj
            .get("checks")
            .or_else(|| obj.get("check_runs"))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice),
        _ => &[],
    };
    let mut checks = Vec::new();
    let (mut failed, mut pending) = (0usize, 0usize);
    for obj in items.iter().filter_map(Value::as_object) {
        let g = |k| obj.get(k).and_then(Value::as_str);
        let name = g("name")
            .or_else(|| g("context"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("check");
        let raw_state = lc_trimmed(g("state"));
        let conclusion = lc_trimmed(g("conclusion")).or_else(|| match raw_state.as_deref() {
            Some("success") => Some("success".into()),
            Some("failure" | "error") => Some("failure".into()),
            _ => None,
        });
        let status = lc_trimmed(g("status")).unwrap_or_else(|| {
            if conclusion.is_some() {
                "completed"
            } else if raw_state.as_deref() == Some("queued") {
                "queued"
            } else {
                "in_progress"
            }
            .into()
        });
        let url = ["url", "detailsUrl", "targetUrl"]
            .into_iter()
            .find_map(g)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if matches!(
            conclusion.as_deref(),
            Some(
                "failure"
                    | "timed_out"
                    | "cancelled"
                    | "canceled"
                    | "action_required"
                    | "startup_failure"
                    | "error"
            )
        ) {
            failed += 1;
        } else if conclusion.is_none() {
            pending += 1;
        }
        checks
            .push(json!({ "name": name, "status": status, "conclusion": conclusion, "url": url }));
    }
    let total = checks.len();
    let passed = total.saturating_sub(failed + pending);
    let state = if total == 0 {
        "none"
    } else if failed > 0 {
        "failure"
    } else if pending > 0 {
        "pending"
    } else {
        "success"
    };
    json!({ "state": state, "total": total, "passed": passed, "failed": failed, "pending": pending, "checks": checks })
}

fn parse_json_array(raw: Option<String>) -> Vec<Value> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn row_to_github_pr(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let (pid, number): (String, i64) = (r.get(0)?, r.get(1)?);
    let checks_raw = r
        .get::<_, Option<String>>(8)?
        .and_then(|s| serde_json::from_str(&s).ok());
    let linked: Vec<i64> = parse_json_array(r.get(12)?)
        .into_iter()
        .filter_map(|v| v.as_i64().filter(|&n| n > 0))
        .collect();
    let reviewers = r
        .get::<_, Option<String>>(13)?
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok());
    let mut pr = json!({
        "id": format!("{pid}:{number}"), "projectId": pid, "number": number,
        "title": r.get::<_, String>(2)?, "state": normalize_github_pr_state(Some(&r.get::<_, String>(3)?), false),
        "url": r.get::<_, String>(4)?, "author": r.get::<_, Option<String>>(20)?,
        "headBranch": r.get::<_, String>(5)?, "baseBranch": r.get::<_, String>(6)?, "headSha": r.get::<_, Option<String>>(7)?,
        "checks": normalize_github_checks_summary(checks_raw.as_ref()),
        "reviewDecision": normalize_github_review_decision(Some(&r.get::<_, String>(9)?)),
        "reviews": parse_json_array(r.get(10)?), "mergeable": normalize_github_mergeable(Some(&r.get::<_, String>(11)?)),
        "linkedIssues": linked, "commits": parse_json_array(r.get(14)?), "sessionId": r.get::<_, Option<String>>(15)?,
        "createdAt": r.get::<_, Option<String>>(16)?, "updatedAt": r.get::<_, String>(17)?,
        "mergedAt": r.get::<_, Option<String>>(18)?, "closedAt": r.get::<_, Option<String>>(19)?, "syncedAt": r.get::<_, String>(21)?,
    });
    if let (Some(rr), Some(obj)) = (reviewers, pr.as_object_mut()) {
        obj.insert("requestedReviewers".into(), json!(rr));
    }
    Ok(pr)
}

fn upsert_github_issue_tx(
    conn: &rusqlite::Connection,
    pid: &str,
    number: i64,
    title: &str,
    url: &str,
    input: &Value,
    now: &str,
) -> Result<(), DbError> {
    let state = lc_trimmed(str_f(input, "state"))
        .filter(|s| s == "closed")
        .unwrap_or_else(|| "open".into());
    let labels = serde_json::to_string(&normalize_github_labels(input.get("labels")))?;
    let comments = input["comments"].as_i64().unwrap_or(0).max(0);
    let reason = normalize_github_issue_state_reason(str_f(input, "stateReason"));
    conn.execute(
        "INSERT INTO github_issues (project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
         ON CONFLICT(project_id, number) DO UPDATE SET title=excluded.title, state=excluded.state, url=excluded.url, labels=excluded.labels,
         author=excluded.author, body=excluded.body, comments=excluded.comments, updated_at=excluded.updated_at, closed_at=excluded.closed_at,
         state_reason=excluded.state_reason, synced_at=excluded.synced_at",
        params![
            pid, number, title, state, url, labels, input["author"].as_str(), input["body"].as_str(), comments,
            input["createdAt"].as_str().unwrap_or(now), input["updatedAt"].as_str().unwrap_or(now), input["closedAt"].as_str(), reason, now
        ],
    )?;
    Ok(())
}

fn upsert_github_pr_tx(
    conn: &rusqlite::Connection,
    pid: &str,
    pr: &Value,
    now: &str,
) -> Result<(), DbError> {
    let (Some(n), Some(t), Some(u)) = (
        pr["number"].as_i64().filter(|&n| n > 0),
        str_f(pr, "title"),
        str_f(pr, "url"),
    ) else {
        return Ok(());
    };
    let state =
        normalize_github_pr_state(str_f(pr, "state"), pr["isDraft"].as_bool().unwrap_or(false));
    let head_sha = str_f(pr, "headSha").or_else(|| str_f(pr, "headRefOid"));
    let checks = serde_json::to_string(&normalize_github_checks_summary(pr.get("checks")))?;
    let reviewers = pr
        .get("requestedReviewers")
        .filter(|v| !v.is_null())
        .map(serde_json::to_string)
        .transpose()?;
    conn.execute(
        "INSERT INTO github_prs (project_id, number, title, state, url, head_branch, base_branch, head_sha, checks, session_id, author, review_decision, reviews, mergeable, linked_issues, requested_reviewers, commits, created_at, updated_at, merged_at, closed_at, synced_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)
         ON CONFLICT(project_id, number) DO UPDATE SET title=excluded.title,
         state=CASE WHEN github_prs.state = 'merged' OR github_prs.merged_at IS NOT NULL THEN 'merged' ELSE excluded.state END,
         url=excluded.url, head_branch=excluded.head_branch, base_branch=excluded.base_branch,
         head_sha=COALESCE(excluded.head_sha, github_prs.head_sha), checks=excluded.checks, session_id=COALESCE(NULLIF(excluded.session_id, ''), github_prs.session_id),
         author=excluded.author, review_decision=excluded.review_decision, reviews=excluded.reviews, mergeable=excluded.mergeable, linked_issues=excluded.linked_issues,
         requested_reviewers=COALESCE(excluded.requested_reviewers, github_prs.requested_reviewers), commits=excluded.commits, created_at=COALESCE(excluded.created_at, github_prs.created_at),
         updated_at=CASE WHEN github_prs.state = 'merged' OR github_prs.merged_at IS NOT NULL THEN CASE WHEN excluded.state = 'merged' AND excluded.updated_at > github_prs.updated_at THEN excluded.updated_at ELSE github_prs.updated_at END ELSE excluded.updated_at END,
         merged_at=COALESCE(github_prs.merged_at, excluded.merged_at),
         closed_at=CASE WHEN github_prs.state = 'merged' OR github_prs.merged_at IS NOT NULL THEN COALESCE(github_prs.closed_at, excluded.closed_at) ELSE excluded.closed_at END,
         synced_at=excluded.synced_at",
        params![
            pid,
            n,
            t,
            state,
            u,
            pr["headBranch"].as_str().unwrap_or(""),
            pr["baseBranch"].as_str().unwrap_or(""),
            head_sha,
            checks,
            str_f(pr, "sessionId"),
            pr["author"].as_str(),
            normalize_github_review_decision(str_f(pr, "reviewDecision")),
            serde_json::to_string(pr.get("reviews").unwrap_or(&json!([])))?,
            normalize_github_mergeable(str_f(pr, "mergeable")),
            serde_json::to_string(pr.get("linkedIssues").unwrap_or(&json!([])))?,
            reviewers,
            serde_json::to_string(pr.get("commits").unwrap_or(&json!([])))?,
            str_f(pr, "createdAt"),
            str_f(pr, "updatedAt").unwrap_or(now),
            str_f(pr, "mergedAt"),
            str_f(pr, "closedAt"),
            now
        ],
    )?;
    Ok(())
}

fn list_github_issues_on_conn(conn: &Connection, project_id: &str) -> Result<Vec<Value>, DbError> {
    let mut sessions_by_number: HashMap<i64, Vec<(String, Value)>> = HashMap::new();
    let mut sstmt = conn.prepare(
        "SELECT id, issue FROM sessions \
         WHERE project_id = ?1 AND archived_at IS NULL AND deleted_at IS NULL AND status != 'archived' AND issue IS NOT NULL \
         ORDER BY created_at DESC, id DESC",
    )?;
    let srows = sstmt.query_map([project_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in srows {
        let (sid, raw_issue) = row?;
        if let Ok(parsed) = serde_json::from_str::<Value>(&raw_issue)
            && let Some(num) = parsed
                .get("number")
                .and_then(Value::as_i64)
                .filter(|&n| n > 0)
        {
            sessions_by_number
                .entry(num)
                .or_default()
                .push((sid, parsed));
        }
    }
    let mut stmt = conn.prepare(
        "SELECT project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at
         FROM github_issues WHERE project_id = ?1 ORDER BY number DESC",
    )?;
    let rows = stmt.query_map([project_id], |r| {
        let number = r.get::<_, i64>(1)?;
        let url = r.get::<_, String>(4)?;
        let session_ids: Vec<String> = sessions_by_number
            .get(&number)
            .map(|bucket| {
                bucket
                    .iter()
                    .filter(|(_, parsed)| {
                        af_desk_db_delivery::starter_issues::session_issue_matches_cached_issue(
                            parsed, number, &url,
                        )
                    })
                    .map(|(sid, _)| sid.clone())
                    .collect()
            })
            .unwrap_or_default();
        let raw_labels: Option<Value> = serde_json::from_str(&r.get::<_, String>(5)?).ok();
        let state = if r.get::<_, String>(3)?.trim().eq_ignore_ascii_case("closed") {
            "closed"
        } else {
            "open"
        };
        Ok(json!({
            "projectId": r.get::<_, String>(0)?, "number": number, "title": r.get::<_, String>(2)?,
            "state": state, "url": url, "labels": normalize_github_labels(raw_labels.as_ref()),
            "author": r.get::<_, Option<String>>(6)?, "body": r.get::<_, Option<String>>(7)?,
            "comments": r.get::<_, i64>(8)?.max(0), "createdAt": r.get::<_, Option<String>>(9)?,
            "updatedAt": r.get::<_, String>(10)?, "closedAt": r.get::<_, Option<String>>(11)?,
            "stateReason": normalize_github_issue_state_reason(r.get::<_, Option<String>>(12)?.as_deref()),
            "sessionIds": session_ids, "syncedAt": r.get::<_, String>(13)?,
        }))
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn get_github_issue_on_conn(
    conn: &Connection,
    project_id: &str,
    number: i64,
) -> Result<Value, DbError> {
    list_github_issues_on_conn(conn, project_id)?
        .into_iter()
        .find(|v| v["number"].as_i64() == Some(number))
        .ok_or_else(|| DbError::NotFound {
            code: "issue_not_found",
            message: format!("No issue {number}"),
        })
}

fn list_github_prs_on_conn(conn: &Connection, project_id: &str) -> Result<Vec<Value>, DbError> {
    let sql = format!("{GITHUB_PR_SELECT} WHERE project_id = ?1 ORDER BY number DESC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([project_id], row_to_github_pr)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn find_github_pr_scoped_on_conn(
    conn: &Connection,
    pr_ref: &str,
    project_id: Option<&str>,
    mut project_matches: impl FnMut(&str, Option<&str>) -> bool,
) -> Result<Value, DbError> {
    let trimmed = pr_ref.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "Pull request identifier is required".into(),
        });
    }
    let not_found = || DbError::NotFound {
        code: "pr_not_found",
        message: format!("No pull request '{trimmed}'"),
    };
    let pos = |s: &str| {
        s.trim()
            .parse::<i64>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(not_found)
    };
    let (number, ref_pid, repo_prefix): (i64, Option<&str>, Option<String>) =
        if let Some((pid, ns)) = trimmed.split_once(':') {
            let pid = pid.trim();
            if pid.is_empty()
                || trimmed.contains('/')
                || ns.contains(':')
                || project_id.is_some_and(|p| p != pid)
            {
                return Err(not_found());
            }
            (pos(ns)?, Some(pid), None)
        } else if let Some((owner, rest)) = trimmed.split_once('/') {
            let (repo, ns) = rest.split_once('/').ok_or_else(not_found)?;
            let (o, r) = (owner.trim(), repo.trim());
            if o.is_empty() || r.is_empty() || ns.contains('/') {
                return Err(not_found());
            }
            (
                pos(ns)?,
                None,
                Some(format!(
                    "{}/{}",
                    o.to_ascii_lowercase(),
                    r.to_ascii_lowercase()
                )),
            )
        } else {
            (pos(trimmed)?, None, None)
        };
    let eff_pid = ref_pid.or(project_id);
    let suffix = repo_prefix.map(|slug| format!("/{slug}/pull/{number}"));
    let sql = format!("{GITHUB_PR_SELECT} WHERE number = ?1 ORDER BY updated_at DESC");
    let mut stmt = conn.prepare(&sql)?;
    let mut matches: Vec<Value> = stmt
        .query_map([number], row_to_github_pr)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|pr| {
            pr["projectId"]
                .as_str()
                .is_some_and(|row_pid| project_matches(row_pid, eff_pid))
                && suffix.as_deref().is_none_or(|sfx| {
                    pr["url"]
                        .as_str()
                        .unwrap_or("")
                        .trim_end_matches('/')
                        .to_ascii_lowercase()
                        .ends_with(sfx)
                })
        })
        .collect();
    if matches.is_empty() {
        return Err(DbError::NotFound {
            code: "pr_not_found",
            message: format!("No pull request #{number}"),
        });
    }
    if matches.len() > 1 {
        return Err(DbError::Conflict {
            code: "ambiguous_pr_number",
            message: format!("Pull request #{number} matches multiple projects; specify projectId"),
        });
    }
    Ok(matches.remove(0))
}

struct GithubDiffSnapshot<'a> {
    prev_issues: &'a HashMap<i64, Value>,
    saved_issues: &'a [Value],
    incoming_issues: &'a HashMap<i64, &'a Value>,
    prev_prs: &'a HashMap<i64, Value>,
    saved_prs: &'a [Value],
    incoming_prs: &'a HashMap<i64, &'a Value>,
}

fn is_trusted_github_author_assoc(assoc: Option<&str>) -> bool {
    matches!(
        assoc.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("owner" | "member" | "collaborator")
    )
}

fn normalized_incoming_assoc(val: &Value) -> Option<String> {
    str_f(val, "authorAssociation")
        .or_else(|| str_f(val, "author_association"))
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| {
            matches!(
                s.as_str(),
                "owner"
                    | "member"
                    | "collaborator"
                    | "contributor"
                    | "first_time_contributor"
                    | "first_timer"
                    | "mannequin"
                    | "none"
            )
        })
}

fn string_set_lower(values: &[String]) -> std::collections::HashSet<String> {
    values.iter().map(|s| s.to_ascii_lowercase()).collect()
}

fn pr_checks_are_failing(checks: &Value) -> bool {
    checks.get("state").and_then(Value::as_str) == Some("failure")
        || checks.get("failed").and_then(Value::as_i64).unwrap_or(0) > 0
}

fn normalize_reviewers_vec(raw: Option<&Value>) -> Option<Vec<String>> {
    let arr = raw?.as_array()?;
    let mut out = Vec::new();
    for item in arr {
        let name = item
            .as_str()
            .or_else(|| str_f(item, "login"))
            .or_else(|| str_f(item, "slug"))
            .or_else(|| str_f(item, "name"))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(n) = name
            && !out
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(n))
        {
            out.push(n.to_string());
        }
    }
    Some(out)
}

fn event_safe_issue_json(issue: &Value, untrusted: bool) -> Value {
    let mut out = issue.clone();
    if untrusted && let Some(obj) = out.as_object_mut() {
        obj.remove("title");
        obj.remove("body");
    }
    out
}

fn event_safe_pr_json(pr: &Value, untrusted: bool) -> Value {
    let mut out = pr.clone();
    if let Some(obj) = out.as_object_mut() {
        if let Some(checks) = obj.get("checks").and_then(Value::as_object) {
            let mut summary = serde_json::Map::new();
            for k in ["state", "total", "passed", "failed", "pending"] {
                if let Some(v) = checks.get(k) {
                    summary.insert(k.to_string(), v.clone());
                }
            }
            obj.insert("checks".to_string(), Value::Object(summary));
        }
        if untrusted {
            obj.remove("title");
            obj.remove("body");
            obj.remove("headBranch");
        }
    }
    out
}

pub fn automation_run_owns_session_sql(session_alias: &str) -> String {
    format!(
        "({session_alias}.role NOT IN ('pm', 'orchestrator') \
         OR COALESCE(json_extract({session_alias}.started_by, '$.kind'), '') = 'automation' \
         OR COALESCE(json_extract({session_alias}.start_meta, '$.automationRunOwned'), 0) = 1)"
    )
}

fn neutralize_event_template_delimiters(raw: &str) -> String {
    let mut out = raw.to_string();
    while out.contains("{{") || out.contains("}}") {
        out = out.replace("{{", "{ {").replace("}}", "} }");
    }
    out
}

fn is_invisible_or_bidi_event_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202F}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

fn sanitize_event_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for esc in chars.by_ref() {
                    if ('@'..='~').contains(&esc) {
                        break;
                    }
                }
            }
            continue;
        }
        let is_ctrl = ch.is_control() && !matches!(ch, '\n' | '\t');
        if is_invisible_or_bidi_event_char(ch) || is_ctrl {
            continue;
        }
        out.push(ch);
    }
    neutralize_event_template_delimiters(&out)
}

fn sanitize_event_text_value(val: &mut Value) {
    match val {
        Value::String(s) => {
            *s = sanitize_event_string(s);
        }
        Value::Array(arr) => {
            for item in arr {
                sanitize_event_text_value(item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                sanitize_event_text_value(v);
            }
        }
        _ => {}
    }
}

fn build_issue_baseline_entry(issue: &Value) -> Value {
    let labels = normalize_github_labels(issue.get("labels"));
    let comments = issue
        .get("comments")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    json!({ "labels": labels, "comments": comments })
}

fn build_pr_baseline_entry(pr: &Value, prev: Option<&Value>) -> Value {
    let incoming_state =
        normalize_github_pr_state(str_f(pr, "state"), pr["isDraft"].as_bool().unwrap_or(false));
    let prev_state = prev.and_then(|p| p.get("state").and_then(Value::as_str));
    let state = if prev_state == Some("merged") {
        "merged"
    } else {
        incoming_state
    };
    let head_sha = str_f(pr, "headSha")
        .or_else(|| str_f(pr, "headRefOid"))
        .map(|s| Value::String(s.to_string()))
        .or_else(|| prev.and_then(|p| p.get("headSha").cloned()))
        .unwrap_or(Value::Null);
    let checks_norm = normalize_github_checks_summary(pr.get("checks"));
    let failing = pr_checks_are_failing(&checks_norm);
    let mut entry = json!({
        "state": state,
        "headSha": head_sha,
        "checks": { "state": if failing { "failure" } else { "success" }, "failed": i64::from(failing) },
    });
    if let Some(rr) = pr.get("requestedReviewers").filter(|v| !v.is_null()) {
        entry["requestedReviewers"] = rr.clone();
    } else if let Some(prev_rr) = prev.and_then(|p| p.get("requestedReviewers")) {
        entry["requestedReviewers"] = prev_rr.clone();
    }
    entry
}

fn baseline_maps_from_json(raw: &Value) -> (HashMap<i64, Value>, HashMap<i64, Value>) {
    let mut issues = HashMap::new();
    if let Some(obj) = raw.get("issues").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Ok(num) = k.parse::<i64>() {
                issues.insert(num, v.clone());
            }
        }
    }
    let mut prs = HashMap::new();
    if let Some(obj) = raw.get("prs").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Ok(num) = k.parse::<i64>() {
                prs.insert(num, v.clone());
            }
        }
    }
    (issues, prs)
}

fn emit_github_diff_events_on_tx(
    tx: &Connection,
    project_id: &str,
    snap: &GithubDiffSnapshot<'_>,
) -> Result<(), DbError> {
    let seq_gen: i64 =
        tx.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
    for issue in snap.saved_issues {
        let Some(num) = issue["number"].as_i64() else {
            continue;
        };
        let Some(raw_issue) = snap.incoming_issues.get(&num).copied() else {
            continue;
        };
        let assoc = normalized_incoming_assoc(raw_issue);
        let untrusted = !is_trusted_github_author_assoc(assoc.as_deref());
        let safe_issue = event_safe_issue_json(issue, untrusted);
        let new_labels: Vec<String> = issue
            .get("labels")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect();
        let new_comments = issue.get("comments").and_then(Value::as_i64).unwrap_or(0);
        let attach_meta = |mut payload: Value| {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("projectId".into(), json!(project_id));
                obj.insert("issue".into(), safe_issue.clone());
                obj.insert("untrustedExternal".into(), json!(untrusted));
                if let Some(ref a) = assoc {
                    obj.insert("authorAssociation".into(), json!(a));
                }
            }
            payload
        };
        match snap.prev_issues.get(&num) {
            None => {
                let mut payload = attach_meta(json!({
                    "dedupKey": format!("issue.opened:{project_id}:{num}"),
                }));
                sanitize_event_text_value(&mut payload);
                append_event_on_conn(tx, None, "issue.opened", &payload)?;
            }
            Some(prev) => {
                let prev_labels: Vec<String> = prev
                    .get("labels")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
                let prev_label_set = string_set_lower(&prev_labels);
                let mut added: Vec<String> = new_labels
                    .iter()
                    .filter(|lbl| !prev_label_set.contains(&lbl.to_ascii_lowercase()))
                    .cloned()
                    .collect();
                if !added.is_empty() {
                    added.sort();
                    let mut payload = attach_meta(json!({
                        "added": added,
                        "dedupKey": format!(
                            "g{seq_gen}:issue.labeled:{project_id}:{num}:{}",
                            added.join(",")
                        ),
                    }));
                    sanitize_event_text_value(&mut payload);
                    append_event_on_conn(tx, None, "issue.labeled", &payload)?;
                }
                let prev_comments = prev.get("comments").and_then(Value::as_i64).unwrap_or(0);
                if new_comments > prev_comments {
                    let unverified = raw_issue
                        .get("commentsUnverified")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let all_comments_self = raw_issue
                        .get("allCommentsSelf")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if !unverified && !all_comments_self {
                        let non_self: Vec<Value> = raw_issue
                            .get("newComments")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter(|c| c.get("fromSelf").and_then(Value::as_bool) != Some(true))
                            .map(|c| {
                                let c_assoc = normalized_incoming_assoc(c);
                                let c_trusted = is_trusted_github_author_assoc(c_assoc.as_deref());
                                let mut cm = c.clone();
                                if !c_trusted && let Some(obj) = cm.as_object_mut() {
                                    obj.remove("body");
                                }
                                cm
                            })
                            .collect();
                        if !non_self.is_empty() {
                            let mut payload = attach_meta(json!({
                                "comments": Value::Array(non_self),
                                "dedupKey": format!(
                                    "g{seq_gen}:issue.commented:{project_id}:{num}:{new_comments}"
                                ),
                            }));
                            sanitize_event_text_value(&mut payload);
                            append_event_on_conn(tx, None, "issue.commented", &payload)?;
                        }
                    }
                }
            }
        }
    }
    for pr in snap.saved_prs {
        let Some(num) = pr["number"].as_i64() else {
            continue;
        };
        let Some(raw_pr) = snap.incoming_prs.get(&num).copied() else {
            continue;
        };
        let assoc = normalized_incoming_assoc(raw_pr);
        let untrusted = !is_trusted_github_author_assoc(assoc.as_deref());
        let safe_pr = event_safe_pr_json(pr, untrusted);
        let new_state = pr.get("state").and_then(Value::as_str).unwrap_or("open");
        let new_head = pr
            .get("headSha")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let new_failing = pr.get("checks").is_some_and(pr_checks_are_failing);
        let attach_meta = |mut payload: Value| {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("projectId".into(), json!(project_id));
                obj.insert("pr".into(), safe_pr.clone());
                obj.insert("untrustedExternal".into(), json!(untrusted));
                if let Some(ref a) = assoc {
                    obj.insert("authorAssociation".into(), json!(a));
                }
            }
            payload
        };
        let prev = snap.prev_prs.get(&num);
        if prev.is_none() && new_state != "merged" {
            let mut payload = attach_meta(json!({
                "dedupKey": format!("pr.opened:{project_id}:{num}"),
            }));
            sanitize_event_text_value(&mut payload);
            append_event_on_conn(tx, None, "pr.opened", &payload)?;
        }
        let prev_state = prev.and_then(|p| p.get("state").and_then(Value::as_str));
        if new_state == "merged" && prev_state != Some("merged") {
            let mut payload = attach_meta(json!({
                "dedupKey": format!("pr.merged:{project_id}:{num}"),
            }));
            sanitize_event_text_value(&mut payload);
            append_event_on_conn(tx, None, "pr.merged", &payload)?;
        }
        let prev_failing = prev
            .and_then(|p| p.get("checks"))
            .is_some_and(pr_checks_are_failing);
        let prev_head = prev
            .and_then(|p| p.get("headSha").and_then(Value::as_str))
            .unwrap_or("");
        if new_failing && (!prev_failing || (!new_head.is_empty() && new_head != prev_head)) {
            let mut payload = attach_meta(json!({
                "dedupKey": format!("g{seq_gen}:pr.checks_failed:{project_id}:{num}:{new_head}"),
            }));
            sanitize_event_text_value(&mut payload);
            append_event_on_conn(tx, None, "pr.checks_failed", &payload)?;
        }
        if let Some(new_reviewers) = normalize_reviewers_vec(raw_pr.get("requestedReviewers")) {
            let prev_reviewers = prev
                .and_then(|p| normalize_reviewers_vec(p.get("requestedReviewers")))
                .unwrap_or_default();
            let prev_set = string_set_lower(&prev_reviewers);
            let mut added: Vec<String> = new_reviewers
                .into_iter()
                .filter(|r| !prev_set.contains(&r.to_ascii_lowercase()))
                .collect();
            if !added.is_empty() {
                added.sort();
                let mut payload = attach_meta(json!({
                    "reviewers": added,
                    "dedupKey": format!(
                        "g{seq_gen}:pr.review_requested:{project_id}:{num}:{}",
                        added.join(",")
                    ),
                }));
                sanitize_event_text_value(&mut payload);
                append_event_on_conn(tx, None, "pr.review_requested", &payload)?;
            }
        }
    }
    Ok(())
}

impl DeskDb {
    pub fn list_github_issues(&self, project_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| list_github_issues_on_conn(conn, project_id))
    }

    pub fn get_github_issue(&self, project_id: &str, number: i64) -> Result<Value, DbError> {
        self.with_conn(|conn| get_github_issue_on_conn(conn, project_id, number))
    }

    pub fn upsert_github_issue(&self, project_id: &str, input: &Value) -> Result<Value, DbError> {
        self.upsert_github_issue_inner(project_id, input, false)
    }

    pub fn record_created_github_issue(
        &self,
        project_id: &str,
        input: &Value,
    ) -> Result<Value, DbError> {
        self.upsert_github_issue_inner(project_id, input, true)
    }

    fn upsert_github_issue_inner(
        &self,
        project_id: &str,
        input: &Value,
        emit_created_event: bool,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let bad = |m: &str| DbError::InvalidInput {
            code: "invalid_request",
            message: m.into(),
        };
        let title = str_f(input, "title").ok_or_else(|| bad("Issue title is required"))?;
        let number = input["number"]
            .as_i64()
            .filter(|&n| n > 0)
            .ok_or_else(|| bad("GitHub issue number is required"))?;
        let url = str_f(input, "url")
            .filter(|s| {
                (s.starts_with("https://") || s.starts_with("http://"))
                    && !s.contains("github.com/local/")
            })
            .ok_or_else(|| bad("Valid GitHub issue URL is required"))?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                upsert_github_issue_tx(tx, project_id, number, title, url, input, &now)?;
                if emit_created_event {
                    append_event_on_conn(
                        tx,
                        None,
                        "github.updated",
                        &json!({
                            "projectId": project_id,
                            "kind": "issue_created",
                            "number": number,
                        }),
                    )?;
                }
                get_github_issue_on_conn(tx, project_id, number)
            })
        })
    }

    pub fn get_github_sync_status(&self, project_id: &str) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| {
            let Some((last_sync_at, last_error)): Option<(Option<String>, Option<String>)> = conn
                .query_row("SELECT last_sync_at, last_error FROM github_sync_state WHERE project_id = ?1 LIMIT 1", [project_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
            else {
                return Ok(None);
            };
            let next_sync_at = last_sync_at.as_deref().and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| (dt.with_timezone(&Utc) + Duration::milliseconds(GITHUB_SYNC_INTERVAL_MS)).to_rfc3339());
            Ok(Some(json!({ "projectId": project_id, "lastSyncAt": last_sync_at, "lastError": last_error, "intervalMs": GITHUB_SYNC_INTERVAL_MS, "nextSyncAt": next_sync_at })))
        })
    }

    pub fn record_github_sync_error(&self, project_id: &str, error: &str) -> Result<(), DbError> {
        let now = now_iso();
        self.with_conn(|conn| with_write_tx(conn, |tx| {
            tx.execute(
                "INSERT INTO github_sync_state (project_id, last_error, updated_at) VALUES (?1,?2,?3)
                 ON CONFLICT(project_id) DO UPDATE SET last_error=excluded.last_error, updated_at=excluded.updated_at",
                params![project_id, error, now],
            )?;
            Ok(())
        }))
    }

    #[cfg(test)]
    fn upsert_github_prs(&self, project_id: &str, prs: &[Value]) -> Result<(), DbError> {
        if prs.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for pr in prs {
                    upsert_github_pr_tx(tx, project_id, pr, &now)?;
                }
                Ok(())
            })
        })
    }

    pub fn upsert_github_prs_reconciled(
        &self,
        project_id: &str,
        prs: &[Value],
        number: Option<i64>,
    ) -> Result<(), DbError> {
        if prs.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for pr in prs {
                    upsert_github_pr_tx(tx, project_id, pr, &now)?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "github.updated",
                    &json!({
                        "projectId": project_id,
                        "kind": "pr_reconciled",
                        "number": number,
                    }),
                )?;
                Ok(())
            })
        })
    }

    pub fn github_synced_issue_comment_counts(
        &self,
        project_id: &str,
    ) -> Result<HashMap<i64, i64>, DbError> {
        self.with_conn(|conn| {
            let etags_raw: Option<String> = conn
                .query_row(
                    "SELECT etags FROM github_sync_state WHERE project_id = ?1 LIMIT 1",
                    [project_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(raw) = etags_raw
                && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && let Some(issues) = parsed
                    .pointer("/_automationBaseline/issues")
                    .and_then(Value::as_object)
            {
                let mut out = HashMap::new();
                for (k, v) in issues {
                    if let (Ok(num), Some(cnt)) =
                        (k.parse::<i64>(), v.get("comments").and_then(Value::as_i64))
                    {
                        out.insert(num, cnt);
                    }
                }
                return Ok(out);
            }
            let mut stmt =
                conn.prepare("SELECT number, comments FROM github_issues WHERE project_id = ?1")?;
            let rows = stmt.query_map([project_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            let mut out = HashMap::new();
            for row in rows {
                let (num, cnt) = row?;
                out.insert(num, cnt);
            }
            Ok(out)
        })
    }

    pub fn sync_github_cache(
        &self,
        project_id: &str,
        issues: &[Value],
        prs: &[Value],
    ) -> Result<(Vec<Value>, Vec<Value>), DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let state_row: Option<(Option<String>, String)> = tx
                    .query_row(
                        "SELECT baseline_at, etags FROM github_sync_state WHERE project_id = ?1 LIMIT 1",
                        [project_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let (baseline_at, mut etags_obj) = match state_row {
                    Some((b, raw)) => {
                        let parsed = serde_json::from_str::<Value>(&raw)
                            .ok()
                            .and_then(|v| v.as_object().cloned())
                            .unwrap_or_default();
                        (b, parsed)
                    }
                    None => (None, serde_json::Map::new()),
                };
                let has_baseline = baseline_at
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty());
                let (prev_issues, prev_prs) = if has_baseline {
                    if let Some(base_snap) = etags_obj.get("_automationBaseline") {
                        baseline_maps_from_json(base_snap)
                    } else {
                        let iss_map: HashMap<i64, Value> =
                            list_github_issues_on_conn(tx, project_id)?
                                .into_iter()
                                .filter_map(|v| {
                                    v["number"]
                                        .as_i64()
                                        .map(|n| (n, build_issue_baseline_entry(&v)))
                                })
                                .collect();
                        let pr_map: HashMap<i64, Value> =
                            list_github_prs_on_conn(tx, project_id)?
                                .into_iter()
                                .filter_map(|v| {
                                    v["number"]
                                        .as_i64()
                                        .map(|n| (n, build_pr_baseline_entry(&v, None)))
                                })
                                .collect();
                        (iss_map, pr_map)
                    }
                } else {
                    (HashMap::new(), HashMap::new())
                };
                let mut incoming_issues: HashMap<i64, &Value> = HashMap::new();
                for issue in issues {
                    let (Some(n), Some(t), Some(u)) = (
                        issue["number"].as_i64().filter(|&n| n > 0),
                        str_f(issue, "title"),
                        str_f(issue, "url"),
                    ) else {
                        continue;
                    };
                    upsert_github_issue_tx(tx, project_id, n, t, u, issue, &now)?;
                    incoming_issues.insert(n, issue);
                }
                let mut incoming_prs: HashMap<i64, &Value> = HashMap::new();
                for pr in prs {
                    if let Some(n) = pr["number"].as_i64().filter(|&n| n > 0) {
                        incoming_prs.insert(n, pr);
                    }
                    upsert_github_pr_tx(tx, project_id, pr, &now)?;
                }
                let mut next_baseline_issues = serde_json::Map::new();
                for (num, v) in &prev_issues {
                    next_baseline_issues.insert(num.to_string(), v.clone());
                }
                for (&num, issue) in &incoming_issues {
                    let mut entry = build_issue_baseline_entry(issue);
                    let unverified = issue
                        .get("commentsUnverified")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let cap_exceeded = issue
                        .get("commentsCapExceeded")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if unverified
                        && !cap_exceeded
                        && let Some(prev_cnt) = prev_issues
                            .get(&num)
                            .and_then(|p| p.get("comments"))
                            .and_then(Value::as_i64)
                        && let Some(obj) = entry.as_object_mut()
                    {
                        obj.insert("comments".to_string(), json!(prev_cnt));
                    }
                    next_baseline_issues.insert(num.to_string(), entry);
                }
                let mut next_baseline_prs = serde_json::Map::new();
                for (num, v) in &prev_prs {
                    next_baseline_prs.insert(num.to_string(), v.clone());
                }
                for (&num, pr) in &incoming_prs {
                    next_baseline_prs.insert(
                        num.to_string(),
                        build_pr_baseline_entry(pr, prev_prs.get(&num)),
                    );
                }
                etags_obj.insert(
                    "_automationBaseline".to_string(),
                    json!({
                        "issues": Value::Object(next_baseline_issues),
                        "prs": Value::Object(next_baseline_prs),
                    }),
                );
                let etags_json = serde_json::to_string(&Value::Object(etags_obj))?;
                tx.execute(
                    "INSERT INTO github_sync_state (project_id, etags, baseline_at, last_sync_at, last_error, updated_at) VALUES (?1,?2,?3,?3,NULL,?3)
                     ON CONFLICT(project_id) DO UPDATE SET etags=excluded.etags, baseline_at=COALESCE(github_sync_state.baseline_at, excluded.baseline_at), last_sync_at=excluded.last_sync_at, last_error=NULL, updated_at=excluded.updated_at",
                    params![project_id, etags_json, now],
                )?;
                let saved_issues = list_github_issues_on_conn(tx, project_id)?;
                let saved_prs = list_github_prs_on_conn(tx, project_id)?;
                if has_baseline {
                    emit_github_diff_events_on_tx(
                        tx,
                        project_id,
                        &GithubDiffSnapshot {
                            prev_issues: &prev_issues,
                            saved_issues: &saved_issues,
                            incoming_issues: &incoming_issues,
                            prev_prs: &prev_prs,
                            saved_prs: &saved_prs,
                            incoming_prs: &incoming_prs,
                        },
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "github.updated",
                    &json!({
                        "projectId": project_id,
                        "kind": "sync",
                        "number": Value::Null,
                    }),
                )?;
                Ok((saved_issues, saved_prs))
            })
        })
    }

    pub fn find_github_pr(&self, pr_ref: &str, project_id: Option<&str>) -> Result<Value, DbError> {
        self.find_github_pr_scoped(pr_ref, project_id, |row_pid, eff_pid| {
            eff_pid.is_none_or(|pid| row_pid == pid)
        })
    }

    pub fn find_github_pr_scoped(
        &self,
        pr_ref: &str,
        project_id: Option<&str>,
        project_matches: impl FnMut(&str, Option<&str>) -> bool,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            find_github_pr_scoped_on_conn(conn, pr_ref, project_id, project_matches)
        })
    }

    pub fn mark_github_pr_merged(&self, project_id: &str, number: i64) -> Result<Value, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let n = tx.execute(
                    "UPDATE github_prs SET state = 'merged', merged_at = COALESCE(merged_at, ?3), updated_at = ?3, synced_at = ?3 WHERE project_id = ?1 AND number = ?2",
                    params![project_id, number, now],
                )?;
                if n == 0 {
                    return Err(DbError::NotFound { code: "pr_not_found", message: format!("No pull request #{number}") });
                }
                append_event_on_conn(
                    tx,
                    None,
                    "github.updated",
                    &json!({
                        "projectId": project_id,
                        "kind": "pr_merged",
                        "number": number,
                    }),
                )?;
                find_github_pr_scoped_on_conn(
                    tx,
                    &number.to_string(),
                    Some(project_id),
                    |row_pid, eff_pid| eff_pid.is_none_or(|pid| row_pid == pid),
                )
            })
        })
    }

    pub fn list_session_github(&self, session_id: &str) -> Result<Value, DbError> {
        let s = self.get_session(session_id)?;
        let Some(pid) = s.project_id.clone() else {
            return Ok(json!({ "issue": Value::Null, "pr": Value::Null }));
        };
        let issue = s.issue.as_ref().and_then(|raw| {
            let num = raw
                .get("number")
                .and_then(Value::as_i64)
                .filter(|&n| n > 0)?;
            let url = str_f(raw, "url").map(ToString::to_string).or_else(|| {
                self.get_github_issue(&pid, num)
                    .ok()
                    .and_then(|i| str_f(&i, "url").map(ToString::to_string))
            })?;
            let mut out = json!({ "number": num, "url": url });
            if let Some(title) = raw.get("title").and_then(Value::as_str) {
                out["title"] = json!(title);
            }
            Some(out)
        });
        let prs = self.list_github_prs(&pid)?;
        let pr_num =
            s.pr.as_ref()
                .and_then(|p| p.get("number").and_then(Value::as_i64));
        let matched = prs
            .iter()
            .find(|p| p["sessionId"].as_str() == Some(session_id))
            .or_else(|| pr_num.and_then(|n| prs.iter().find(|p| p["number"].as_i64() == Some(n))))
            .or_else(|| {
                s.branch
                    .as_deref()
                    .and_then(|b| prs.iter().find(|p| p["headBranch"].as_str() == Some(b)))
            })
            .cloned();
        Ok(json!({ "issue": issue, "pr": matched }))
    }

    pub fn list_github_prs(&self, project_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| list_github_prs_on_conn(conn, project_id))
    }

    pub fn list_qa_requests(&self) -> Result<Vec<Value>, DbError> {
        self.list_qa_requests_matching(|_| true)
    }

    pub fn list_qa_requests_matching(
        &self,
        mut keep: impl FnMut(&Value) -> bool,
    ) -> Result<Vec<Value>, DbError> {
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let sql = format!("SELECT {QA_REQUEST_COLS} FROM qa_requests ORDER BY created_at DESC");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], row_to_qa_request_json)?;
            let mut node_online_cache = HashMap::new();
            let mut out = Vec::new();
            for row in rows {
                let req = row?;
                if keep(&req) {
                    out.push(hydrate_qa_request_on_conn(
                        conn,
                        req,
                        Some(&mut node_online_cache),
                    )?);
                }
            }
            Ok(out)
        })
    }

    pub fn get_qa_request(&self, request_id: &str) -> Result<Value, DbError> {
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            get_qa_request_on_conn(conn, request_id)
        })
    }

    pub fn create_qa_request(&self, input: &Value) -> Result<Value, DbError> {
        let params = parse_qa_request_params(input)?;
        let rid = params.request_id.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| insert_qa_request_tx(tx, &params))?;
            get_qa_request_on_conn(conn, &rid)
        })
    }

    pub fn create_or_group_qa_request_with_projection(
        &self,
        input: &Value,
        data_dir: &Path,
    ) -> Result<CreateQaRequestOutcome, DbError> {
        let mut resolved = input.clone();
        if !resolved.is_object() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Expected JSON object body".to_string(),
            });
        }
        let (project_id, explicit_af_run) = parse_qa_request_scope(&resolved)?;
        let project_path = match self.get_project(&project_id) {
            Ok(proj) => Some(proj.path),
            Err(DbError::NotFound { .. }) => None,
            Err(err) => return Err(err),
        };
        match crate::projection::ProjectionReader::for_data_dir(data_dir).lookup_pr_commit_sha(
            &project_id,
            project_path.as_deref(),
            explicit_af_run.as_deref(),
        )? {
            crate::projection::ProjectionPrShaLookup::Found(proj_sha) => {
                if let Some(raw_commit) = resolved.get("commitSha")
                    && !raw_commit.is_null()
                {
                    let Some(supplied) =
                        raw_commit.as_str().map(str::trim).filter(|s| !s.is_empty())
                    else {
                        return Err(DbError::InvalidInput {
                            code: "invalid_request",
                            message: "commitSha must be a 7-64 char non-zero hex git commit SHA"
                                .to_string(),
                        });
                    };
                    if !is_valid_qa_commit_sha(supplied) {
                        return Err(DbError::InvalidInput {
                            code: "invalid_request",
                            message: "commitSha must be a 7-64 char non-zero hex git commit SHA"
                                .to_string(),
                        });
                    }
                    if !supplied.eq_ignore_ascii_case(&proj_sha) {
                        return Err(DbError::Conflict {
                            code: "commit_sha_mismatch",
                            message:
                                "Supplied commitSha does not match server af projection PR head"
                                    .to_string(),
                        });
                    }
                }
                if let Some(obj) = resolved.as_object_mut() {
                    obj.insert("commitSha".to_string(), Value::String(proj_sha));
                }
            }
            crate::projection::ProjectionPrShaLookup::NoPrForRun => {
                let run_label = explicit_af_run.as_deref().unwrap_or("");
                return Err(DbError::Conflict {
                    code: "pr_required",
                    message: format!(
                        "No pull request commit SHA found in af projection for run '{run_label}'"
                    ),
                });
            }
            crate::projection::ProjectionPrShaLookup::ProjectionUnavailable => {}
        }
        self.create_or_group_qa_request(&resolved)
    }

    pub fn create_or_group_qa_request_with_projection_after_git(
        &self,
        input: &Value,
        data_dir: &Path,
        expected_project_path: &str,
        resolved_head_sha: &str,
    ) -> Result<CreateQaRequestOutcome, DbError> {
        let mut resolved = input.clone();
        let Some(obj) = resolved.as_object_mut() else {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Expected JSON object body".to_string(),
            });
        };
        obj.remove("commitSha");
        let (project_id, explicit_af_run) = parse_qa_request_scope(&resolved)?;
        let normalized_head = resolved_head_sha.trim();
        if !is_valid_qa_commit_sha(normalized_head) {
            return Err(DbError::Conflict {
                code: "commit_sha_unavailable",
                message: "Resolved git HEAD is not a valid non-zero commit SHA".to_string(),
            });
        }
        let head_lower = normalized_head.to_ascii_lowercase();
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let outcome = with_write_tx(conn, |tx| {
                let row: Option<(String, Option<String>)> = tx
                    .query_row(
                        "SELECT path, archived_at FROM projects WHERE id = ?1 LIMIT 1",
                        [&project_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((current_path, archived_at)) = row else {
                    return Err(DbError::NotFound {
                        code: "project_not_found",
                        message: format!(
                            "Project not found; cannot resolve commitSha for '{project_id}'"
                        ),
                    });
                };
                if archived_at.is_some() {
                    return Err(DbError::Conflict {
                        code: "project_archived",
                        message: "Project is archived; cannot resolve commitSha".to_string(),
                    });
                }
                if current_path != expected_project_path {
                    return Err(DbError::Conflict {
                        code: "commit_sha_unavailable",
                        message: "Project path changed while resolving commitSha; retry request"
                            .to_string(),
                    });
                }
                let effective_sha =
                    match crate::projection::ProjectionReader::for_data_dir(data_dir)
                        .lookup_pr_commit_sha(
                            &project_id,
                            Some(&current_path),
                            explicit_af_run.as_deref(),
                        )? {
                        crate::projection::ProjectionPrShaLookup::Found(proj_sha) => proj_sha,
                        crate::projection::ProjectionPrShaLookup::NoPrForRun => {
                            let run_label = explicit_af_run.as_deref().unwrap_or("");
                            return Err(DbError::Conflict {
                                code: "pr_required",
                                message: format!(
                                    "No pull request commit SHA found in af projection for run '{run_label}'"
                                ),
                            });
                        }
                        crate::projection::ProjectionPrShaLookup::ProjectionUnavailable => {
                            head_lower.clone()
                        }
                    };
                if let Some(obj) = resolved.as_object_mut() {
                    obj.insert("commitSha".to_string(), Value::String(effective_sha));
                }
                let params = parse_qa_request_params(&resolved)?;
                create_or_group_qa_request_tx(tx, &params)
            })?;
            finish_qa_request_outcome(conn, outcome)
        })
    }

    /// Creates a QA request or groups into an active request for the same `(projectId, afRun)`.
    pub fn create_or_group_qa_request(
        &self,
        input: &Value,
    ) -> Result<CreateQaRequestOutcome, DbError> {
        let params = parse_qa_request_params(input)?;
        let mono = now_mono_ms();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, mono)?;
            let outcome = with_write_tx(conn, |tx| create_or_group_qa_request_tx(tx, &params))?;
            finish_qa_request_outcome(conn, outcome)
        })
    }

    /// Discards a `draft` QA request by transitioning `state = 'closed'` and recording `discardedAt`.
    pub fn discard_qa_request(&self, request_id: &str) -> Result<Value, DbError> {
        let now = now_iso();
        let rid = request_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let state: String = tx
                    .query_row(
                        "SELECT state FROM qa_requests WHERE request_id = ?1 LIMIT 1",
                        [&rid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "qa_request_not_found",
                        message: format!("No QA request {rid}"),
                    })?;
                if state != "draft" {
                    return Err(DbError::Conflict {
                        code: "qa_request_not_draft",
                        message: format!("Cannot discard QA request {rid} in state '{state}'"),
                    });
                }
                tx.execute(
                    "UPDATE qa_requests
                     SET state = 'closed', discarded_at = ?1, updated_at = ?1
                     WHERE request_id = ?2 AND state = 'draft'",
                    params![now, rid],
                )?;
                Ok(())
            })?;
            get_qa_request_on_conn(conn, &rid)
        })
    }

    pub fn approve_qa_request(
        &self,
        request_id: &str,
        approved_by: &str,
        expected_payload_sha256: Option<&str>,
    ) -> Result<Value, DbError> {
        self.approve_qa_request_inner(request_id, approved_by, None, expected_payload_sha256)
    }

    pub fn approve_qa_request_with_kind(
        &self,
        request_id: &str,
        approved_by: &str,
        approved_by_kind: &str,
        expected_payload_sha256: Option<&str>,
    ) -> Result<Value, DbError> {
        if !matches!(
            approved_by_kind,
            "desktop_owner" | "mobile_standard" | "ssh_attach"
        ) {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "approved_by_kind must be desktop_owner, mobile_standard, or ssh_attach"
                    .to_string(),
            });
        }
        self.approve_qa_request_inner(
            request_id,
            approved_by,
            Some(approved_by_kind),
            expected_payload_sha256,
        )
    }

    fn approve_qa_request_inner(
        &self,
        request_id: &str,
        approved_by: &str,
        approved_by_kind: Option<&str>,
        expected_payload_sha256: Option<&str>,
    ) -> Result<Value, DbError> {
        let now = now_iso();
        let rid = request_id.to_string();
        let approver = approved_by.to_string();
        let approver_kind = approved_by_kind.map(ToString::to_string);
        let expected_sha = expected_payload_sha256.map(ToString::to_string);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                reject_oncall_repro_request(tx, &rid)?;
                let (stored_sha, platforms_json, state): (String, String, String) = tx
                    .query_row(
                        "SELECT payload_sha256, required_platforms_json, state
                         FROM qa_requests WHERE request_id = ?1 LIMIT 1",
                        [&rid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "qa_request_not_found",
                        message: format!("No QA request {rid}"),
                    })?;

                if let Some(expected) = expected_sha.as_deref()
                    && expected != stored_sha
                {
                    return Err(DbError::Conflict {
                        code: "payload_sha256_mismatch",
                        message: format!(
                            "Expected payload SHA-256 does not match QA request {rid}"
                        ),
                    });
                }
                if state == "closed" {
                    return Err(DbError::Conflict {
                        code: "request_closed",
                        message: format!("QA request {rid} is closed"),
                    });
                }

                if state == "draft" {
                    tx.execute(
                        "UPDATE qa_requests
                         SET state = 'approved',
                             approved_by = ?1,
                             approved_by_kind = ?2,
                             approved_at = ?3,
                             updated_at = ?3
                         WHERE request_id = ?4 AND state = 'draft'",
                        params![approver, approver_kind, now, rid],
                    )?;
                }
                let platforms: Vec<String> = serde_json::from_str(&platforms_json)
                    .unwrap_or_else(|_| vec!["android".to_string()]);
                for pstr in platforms {
                    if pstr == "android" || pstr == "ios" {
                        tx.execute(
                            "INSERT OR IGNORE INTO qa_attempts (
                                request_id, platform, attempt, cause, state, created_at, updated_at
                            ) VALUES (?1, ?2, 1, 'initial', 'queued', ?3, ?3)",
                            params![rid, pstr, now],
                        )?;
                    }
                }
                Ok(())
            })?;
            get_qa_request_on_conn(conn, &rid)
        })
    }

    pub fn rerun_qa_job(&self, request_id: &str, platform: &str) -> Result<Value, DbError> {
        validate_qa_platform(platform)?;
        let now = now_iso();
        let rid = request_id.to_string();
        let plat = platform.to_string();
        self.with_conn(|conn| {
            let next_attempt = with_write_tx(conn, |tx| {
                reject_oncall_repro_request(tx, &rid)?;
                let (platforms_json, state): (String, String) = tx
                    .query_row(
                        "SELECT required_platforms_json, state FROM qa_requests WHERE request_id = ?1 LIMIT 1",
                        [&rid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "qa_request_not_found",
                        message: format!("No QA request {rid}"),
                    })?;
                if state == "closed" {
                    return Err(DbError::Conflict {
                        code: "request_closed",
                        message: format!("QA request {rid} is closed"),
                    });
                }

                let required_platforms: Vec<String> =
                    serde_json::from_str(&platforms_json).unwrap_or_default();
                let has_attempt: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM qa_attempts WHERE request_id = ?1 AND platform = ?2 LIMIT 1",
                        params![rid, plat],
                        |r| r.get(0),
                    )
                    .optional()?;
                if !required_platforms.iter().any(|p| p == &plat) && has_attempt.is_none() {
                    return Err(DbError::InvalidInput {
                        code: "invalid_request",
                        message: format!("Platform {plat} is not configured for QA request {rid}"),
                    });
                }

                let next: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(attempt), 0) + 1 FROM qa_attempts WHERE request_id = ?1 AND platform = ?2",
                    params![rid, plat],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO qa_attempts (
                        request_id, platform, attempt, cause, state, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, 'human_rerun', 'queued', ?4, ?4)",
                    params![rid, plat, next, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "qa.attempt.rerun",
                    &json!({ "requestId": rid, "platform": plat, "attempt": next }),
                )?;
                Ok(next)
            })?;
            get_qa_attempt_on_conn(conn, &rid, &plat, next_attempt)
        })
    }

    pub fn cancel_qa_attempt(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
    ) -> Result<Value, DbError> {
        validate_qa_platform(platform)?;
        validate_qa_attempt_number(attempt)?;
        let now = now_iso();
        let rid = request_id.to_string();
        let plat = platform.to_string();
        self.with_conn(|conn| {
            sweep_expired_qa_leases_on_conn(conn, now_mono_ms())?;
            with_write_tx(conn, |tx| {
                reject_oncall_repro_request(tx, &rid)?;
                let (current_state, current_lease): (String, Option<String>) = tx
                    .query_row(
                        "SELECT state, lease_id FROM qa_attempts WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 LIMIT 1",
                        params![rid, plat, attempt],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "qa_attempt_not_found",
                        message: "No matching QA attempt".to_string(),
                    })?;

                if current_state == "reported" {
                    return Err(DbError::Conflict {
                        code: "attempt_already_reported",
                        message: "Cannot cancel an already reported QA attempt".to_string(),
                    });
                }

                if current_state == "running" || current_state == "unknown" {
                    tx.execute(
                        "UPDATE qa_attempts
                         SET stop_requested_at = COALESCE(stop_requested_at, ?1),
                             updated_at = ?1
                         WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4
                           AND stop_requested_at IS NULL",
                        params![now, rid, plat, attempt],
                    )?;
                } else if current_state != "cancelled" {
                    tx.execute(
                        "UPDATE qa_attempts
                         SET state = 'cancelled',
                             stop_requested_at = COALESCE(stop_requested_at, ?1),
                             lease_id = NULL,
                             leased_by_node_id = NULL,
                             lease_granted_at = NULL,
                             lease_expires_mono_ms = NULL,
                             updated_at = ?1
                         WHERE request_id = ?2 AND platform = ?3 AND attempt = ?4",
                        params![now, rid, plat, attempt],
                    )?;
                    if let Some(lid) = current_lease.as_deref() {
                        tx.execute(
                            "UPDATE qa_job_leases SET state = 'released', released_at = COALESCE(released_at, ?1)
                             WHERE lease_id = ?2 AND state = 'active'",
                            params![now, lid],
                        )?;
                    }
                }
                Ok(())
            })?;
            get_qa_attempt_on_conn(conn, &rid, &plat, attempt)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_qa_attempt_state(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        new_state: &str,
        verdict: Option<&str>,
    ) -> Result<Value, DbError> {
        if new_state == "cancelled" {
            return self.cancel_qa_attempt(request_id, platform, attempt);
        }
        self.update_qa_attempt_state_inner(request_id, platform, attempt, new_state, verdict)?;
        self.get_qa_request(request_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn update_qa_attempt_state_inner(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        new_state: &str,
        verdict: Option<&str>,
    ) -> Result<(), DbError> {
        validate_qa_platform(platform)?;
        validate_qa_attempt_number(attempt)?;
        let normalized_verdict = verdict
            .map(af_desk_db_core::normalize_qa_verdict)
            .transpose()?
            .map(str::to_string);
        let now = now_iso();
        let rid = request_id.to_string();
        let plat = platform.to_string();
        let st = new_state.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE qa_attempts SET state = ?1, verdict = COALESCE(?2, verdict), updated_at = ?3
                     WHERE request_id = ?4 AND platform = ?5 AND attempt = ?6",
                    params![st, normalized_verdict, now, rid, plat, attempt],
                )?;
                if changed == 0 {
                    return Err(DbError::NotFound {
                        code: "qa_attempt_not_found",
                        message: "No matching QA attempt".to_string(),
                    });
                }
                Ok(())
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_qa_artifact(&self, input: QaArtifactInput<'_>) -> Result<Value, DbError> {
        let now = now_iso();
        let rid = input.request_id.to_string();
        let plat = input.platform.to_string();
        let aid = input.artifact_id.to_string();
        let rel = input.rel_path.to_string();
        let sha = input.sha256.to_string();
        let attempt = input.attempt;
        let bytes = input.bytes;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO qa_artifacts (
                        request_id, platform, attempt, artifact_id, kind, relative_path, sha256, bytes, created_at
                    ) VALUES (?1, ?2, ?3, ?4, 'evidence', ?5, ?6, ?7, ?8)
                    ON CONFLICT(request_id, platform, attempt, artifact_id) DO UPDATE SET
                        relative_path = excluded.relative_path,
                        sha256 = excluded.sha256,
                        bytes = excluded.bytes",
                    params![rid, plat, attempt, aid, rel, sha, bytes, now],
                )?;
                Ok(())
            })
        })?;
        Ok(json!({
            "requestId": input.request_id,
            "platform": input.platform,
            "attempt": input.attempt,
            "artifactId": input.artifact_id,
            "relativePath": input.rel_path,
            "sha256": input.sha256,
            "bytes": input.bytes,
        }))
    }

    pub fn get_qa_artifact_path(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        artifact_id: &str,
    ) -> Result<String, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT relative_path FROM qa_artifacts
                 WHERE request_id = ?1 AND platform = ?2 AND attempt = ?3 AND artifact_id = ?4 LIMIT 1",
                params![request_id, platform, attempt, artifact_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound {
                code: "artifact_not_found",
                message: "No QA artifact".to_string(),
            })
        })
    }
}

pub(crate) fn list_provider_accounts_on_conn(conn: &Connection) -> Result<Vec<Value>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                vault_secret_ref, endpoint_url, enabled, priority, default_model,
                default_effort, created_at, updated_at, archived_at,
                default_display_number, display_alias, auth_generation
         FROM provider_accounts
         WHERE archived_at IS NULL
         ORDER BY priority ASC, created_at ASC",
    )?;
    let rows = stmt.query_map([], row_to_provider_account_json)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn row_to_provider_account_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let default_display_number = r.get::<_, i64>(15).unwrap_or(1).max(1);
    let display_alias: Option<String> = r.get::<_, Option<String>>(16).unwrap_or(None);
    let auth_generation = r.get::<_, i64>(17).unwrap_or(1).max(1);
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "providerKind": r.get::<_, String>(1)?,
        "label": r.get::<_, String>(2)?,
        "authMode": r.get::<_, String>(3)?,
        "profileIsolation": r.get::<_, String>(4)?,
        "profileDir": r.get::<_, Option<String>>(5)?,
        "vaultSecretRef": r.get::<_, Option<String>>(6)?,
        "endpointUrl": r.get::<_, Option<String>>(7)?,
        "enabled": r.get::<_, i64>(8)? != 0,
        "priority": r.get::<_, i64>(9)?,
        "defaultModel": r.get::<_, Option<String>>(10)?,
        "defaultEffort": r.get::<_, Option<String>>(11)?,
        "createdAt": r.get::<_, String>(12)?,
        "updatedAt": r.get::<_, String>(13)?,
        "archivedAt": r.get::<_, Option<String>>(14)?,
        "defaultDisplayNumber": default_display_number,
        "displayAlias": display_alias,
        "authGeneration": auth_generation,
        "source": af_protocol::providers::AccountSource::Registered.as_str(),
    }))
}

fn row_to_mcp_install_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let raw_spec: Value = serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or(json!({}));
    let spec = if raw_spec.get("type").and_then(Value::as_str).is_some() {
        raw_spec
    } else {
        json!({ "type": "stdio", "command": "", "args": [] })
    };
    let vault_refs: Value = serde_json::from_str(&r.get::<_, String>(12)?).unwrap_or(json!({}));
    let target_providers: Value =
        serde_json::from_str(&r.get::<_, String>(14)?).unwrap_or(json!([]));
    let target_bots: Value = serde_json::from_str(&r.get::<_, String>(15)?).unwrap_or(json!([]));
    let tools: Value = serde_json::from_str(&r.get::<_, String>(20)?).unwrap_or(json!([]));
    Ok(json!({
        "installId": r.get::<_, String>(0)?,
        "catalogId": r.get::<_, String>(1)?,
        "name": r.get::<_, String>(2)?,
        "titleKo": r.get::<_, String>(3)?,
        "publisher": r.get::<_, String>(4)?,
        "trustTier": r.get::<_, String>(5)?,
        "category": r.get::<_, String>(6)?,
        "transport": r.get::<_, String>(7)?,
        "riskTier": r.get::<_, String>(8)?,
        "pinnedVersion": r.get::<_, String>(9)?,
        "enabled": r.get::<_, i64>(10)? != 0,
        "specWithoutSecrets": spec,
        "vaultRefs": vault_refs,
        "targetProviders": target_providers,
        "targetBotIds": target_bots,
        "toolManifestSha256": r.get::<_, Option<String>>(16)?,
        "lastTestOk": r.get::<_, Option<i64>>(17)?.map(|v| v != 0),
        "lastTestError": r.get::<_, Option<String>>(18)?,
        "lastToolCount": r.get::<_, Option<i64>>(19)?,
        "discoveredTools": tools,
        "installedAt": r.get::<_, i64>(21)?,
        "updatedAt": r.get::<_, i64>(22)?,
        "ownerConfirmed": r.get::<_, i64>(23)? != 0,
    }))
}

struct QaRequestCreateParams {
    request_id: String,
    project_id: String,
    af_run: String,
    card_key: String,
    commit_sha: String,
    suite_id: String,
    suite_version: String,
    required_platforms: Vec<String>,
    expected_artifacts: BTreeMap<String, String>,
    payload_sha: String,
    requested_by: Option<String>,
    requested_by_bot_id: Option<String>,
    bot_note: Option<String>,
    room_id: Option<String>,
    participants: Vec<String>,
}

fn validate_expected_digest(raw: &str) -> Result<Option<String>, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !is_valid_sha256_hex(trimmed) {
        return Err(DbError::InvalidInput {
            code: "invalid_expected_artifact_sha256",
            message: "expectedArtifactSha256 must be a 64-character hex SHA-256 digest".to_string(),
        });
    }
    Ok(Some(trimmed.to_ascii_lowercase()))
}

fn insert_expected_artifact_map(
    out: &mut BTreeMap<String, String>,
    map: &serde_json::Map<String, Value>,
) -> Result<(), DbError> {
    for (plat_raw, val) in map {
        let plat = plat_raw.trim();
        validate_qa_platform(plat)?;
        match val {
            Value::Null => {}
            Value::String(s) => {
                if let Some(digest) = validate_expected_digest(s)? {
                    out.insert(plat.to_string(), digest);
                }
            }
            _ => {
                return Err(DbError::InvalidInput {
                    code: "invalid_expected_artifact_sha256",
                    message: "expectedArtifactSha256 map values must be strings".to_string(),
                });
            }
        }
    }
    Ok(())
}

fn parse_expected_artifacts(
    input: &Value,
    required_platforms: &[String],
) -> Result<BTreeMap<String, String>, DbError> {
    let mut out = BTreeMap::new();
    match input.get("expectedArtifactSha256") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) => {
            if let Some(digest) = validate_expected_digest(s)? {
                for plat in required_platforms {
                    out.insert(plat.clone(), digest.clone());
                }
            }
        }
        Some(Value::Object(map)) => insert_expected_artifact_map(&mut out, map)?,
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_expected_artifact_sha256",
                message: "expectedArtifactSha256 must be a string or platform map".to_string(),
            });
        }
    }
    match input.get("expectedArtifactSha256ByPlatform") {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => insert_expected_artifact_map(&mut out, map)?,
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_expected_artifact_sha256",
                message: "expectedArtifactSha256ByPlatform must be an object".to_string(),
            });
        }
    }
    Ok(out)
}

fn parse_qa_request_scope(input: &Value) -> Result<(String, Option<String>), DbError> {
    let project_id = input
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_request",
            message: "projectId is required".to_string(),
        })?
        .to_string();
    let af_run = match input.get("afRun") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "afRun must be a string".to_string(),
            });
        }
    };
    if af_run
        .as_deref()
        .is_some_and(|run| run.starts_with(crate::qa_oncall_repro::ONCALL_REPRO_AF_RUN_PREFIX))
    {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "afRun must be an af run id, not an on-call repro key".to_string(),
        });
    }
    Ok((project_id, af_run))
}

fn parse_qa_request_params(input: &Value) -> Result<QaRequestCreateParams, DbError> {
    let request_id = input
        .get("requestId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let (project_id, explicit_af_run) = parse_qa_request_scope(input)?;
    let af_run = explicit_af_run.unwrap_or_else(|| "run-1".to_string());
    let card_key = input
        .get("cardKey")
        .and_then(Value::as_str)
        .unwrap_or("card-1")
        .to_string();
    let commit_sha_raw = input
        .get("commitSha")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_request",
            message: "commitSha is required and must be a non-zero git commit SHA".to_string(),
        })?;
    if !is_valid_qa_commit_sha(commit_sha_raw) {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "commitSha must be a 7-64 char non-zero hex git commit SHA".to_string(),
        });
    }
    let commit_sha = commit_sha_raw.to_ascii_lowercase();
    let suite_id = input
        .get("suiteId")
        .and_then(Value::as_str)
        .unwrap_or("smoke")
        .to_string();
    let suite_version = input
        .get("suiteVersion")
        .and_then(Value::as_str)
        .unwrap_or("1")
        .to_string();

    let mut required_platforms = match input.get("requiredPlatforms") {
        None | Some(Value::Null) => vec!["android".to_string()],
        Some(Value::Array(arr)) => {
            if arr.is_empty() {
                return Err(DbError::InvalidInput {
                    code: "invalid_request",
                    message: "At least one required platform must be specified".to_string(),
                });
            }
            let mut seen = HashSet::new();
            let mut plats = Vec::new();
            for item in arr {
                let Some(p) = item.as_str() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_request",
                        message: "Platform must be android or ios".to_string(),
                    });
                };
                validate_qa_platform(p)?;
                if seen.insert(p.to_string()) {
                    plats.push(p.to_string());
                }
            }
            plats.sort();
            plats
        }
        Some(_) => {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "requiredPlatforms must be an array".to_string(),
            });
        }
    };
    required_platforms.sort();

    let requested_by_bot_id = input
        .get("botId")
        .or_else(|| input.get("requestedByBotId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let requested_by = input
        .get("requestedBy")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| requested_by_bot_id.as_ref().map(|b| format!("bot:{b}")));
    let bot_note = input
        .get("botNote")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let room_id = input
        .get("roomId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let mut participants = Vec::new();
    if let Some(arr) = input.get("participants").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
                && !participants.contains(&s.to_string())
            {
                participants.push(s.to_string());
            }
        }
    }
    if let Some(bot) = requested_by_bot_id.as_ref()
        && !participants.contains(bot)
    {
        participants.push(bot.clone());
    }

    let expected_artifacts = parse_expected_artifacts(input, &required_platforms)?;

    let mut payload_canonical = json!({
        "projectId": project_id,
        "afRun": af_run,
        "commitSha": commit_sha.to_ascii_lowercase(),
        "suiteId": suite_id,
        "suiteVersion": suite_version,
        "requiredPlatforms": required_platforms,
    });
    if !expected_artifacts.is_empty()
        && let Some(map) = payload_canonical.as_object_mut()
    {
        map.insert("expectedArtifacts".to_string(), json!(expected_artifacts));
    }
    let payload_sha = sha256_lower_hex(serde_json::to_string(&payload_canonical)?.as_bytes());

    Ok(QaRequestCreateParams {
        request_id,
        project_id,
        af_run,
        card_key,
        commit_sha,
        suite_id,
        suite_version,
        required_platforms,
        expected_artifacts,
        payload_sha,
        requested_by,
        requested_by_bot_id,
        bot_note,
        room_id,
        participants,
    })
}

enum QaTxResult {
    Created(String),
    Grouped(String),
    SpecMismatch(Value, String),
}

fn create_or_group_qa_request_tx(
    tx: &Connection,
    params: &QaRequestCreateParams,
) -> Result<QaTxResult, DbError> {
    let sql = format!(
        "SELECT {QA_REQUEST_COLS} FROM qa_requests
         WHERE project_id = ?1 AND af_run = ?2
           AND state IN ('draft', 'approved')
           AND discarded_at IS NULL
         ORDER BY created_at ASC LIMIT 1"
    );
    let existing = tx
        .query_row(
            &sql,
            params![params.project_id, params.af_run],
            row_to_qa_request_json,
        )
        .optional()?;
    if let Some(existing_val) = existing {
        let existing_id = existing_val
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let existing_commit = existing_val
            .get("commitSha")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let existing_suite = existing_val
            .get("suiteId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut existing_plats: Vec<String> = existing_val
            .get("requiredPlatforms")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        existing_plats.sort();
        existing_plats.dedup();

        let existing_expected_artifacts: BTreeMap<String, String> = existing_val
            .get("expectedArtifacts")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| {
                        v.as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| (k.clone(), s.to_ascii_lowercase()))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let same_spec = existing_commit.eq_ignore_ascii_case(&params.commit_sha)
            && existing_suite == params.suite_id
            && existing_plats == params.required_platforms
            && existing_expected_artifacts == params.expected_artifacts;
        if !same_spec {
            let summary = json!({
                "requestId": existing_val["requestId"],
                "projectId": existing_val["projectId"],
                "afRun": existing_val["afRun"],
                "commitSha": existing_val["commitSha"],
                "suiteId": existing_val["suiteId"],
                "suiteVersion": existing_val["suiteVersion"],
                "requiredPlatforms": existing_val["requiredPlatforms"],
                "expectedArtifacts": existing_val["expectedArtifacts"],
                "participants": existing_val["participants"],
                "state": existing_val["state"],
                "payloadSha256": existing_val["payloadSha256"],
            });
            return Ok(QaTxResult::SpecMismatch(
                summary,
                format!(
                    "Active QA request {existing_id} for run {} has a different spec",
                    params.af_run
                ),
            ));
        }

        let mut participants: Vec<String> = existing_val
            .get("participants")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        for p in &params.participants {
            if !participants.contains(p) {
                participants.push(p.clone());
            }
        }
        let participants_json = serde_json::to_string(&participants)?;
        let now = now_iso();
        tx.execute(
            "UPDATE qa_requests
             SET participants_json = ?1, updated_at = ?2
             WHERE request_id = ?3",
            params![participants_json, now, existing_id],
        )?;
        return Ok(QaTxResult::Grouped(existing_id));
    }

    insert_qa_request_tx(tx, params)?;
    Ok(QaTxResult::Created(params.request_id.clone()))
}

fn finish_qa_request_outcome(
    conn: &Connection,
    outcome: QaTxResult,
) -> Result<CreateQaRequestOutcome, DbError> {
    match outcome {
        QaTxResult::Created(rid) => Ok(CreateQaRequestOutcome::Created(get_qa_request_on_conn(
            conn, &rid,
        )?)),
        QaTxResult::Grouped(rid) => Ok(CreateQaRequestOutcome::Grouped(get_qa_request_on_conn(
            conn, &rid,
        )?)),
        QaTxResult::SpecMismatch(existing, message) => {
            Ok(CreateQaRequestOutcome::SpecMismatch { existing, message })
        }
    }
}

fn insert_qa_request_tx(tx: &Connection, params: &QaRequestCreateParams) -> Result<(), DbError> {
    let now = now_iso();
    let platforms_json = serde_json::to_string(&params.required_platforms)?;
    let participants_json = serde_json::to_string(&params.participants)?;
    let expected_artifacts_json = serde_json::to_string(&params.expected_artifacts)?;
    tx.execute(
        "INSERT INTO qa_requests (
            request_id, project_id, af_run, card_key, commit_sha, suite_id,
            suite_version, required_platforms_json, payload_sha256, state,
            requested_by, participants_json, requested_by_bot_id, bot_note, room_id,
            expected_artifacts_json, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'draft', ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
        params![
            params.request_id,
            params.project_id,
            params.af_run,
            params.card_key,
            params.commit_sha,
            params.suite_id,
            params.suite_version,
            platforms_json,
            params.payload_sha,
            params.requested_by,
            participants_json,
            params.requested_by_bot_id,
            params.bot_note,
            params.room_id,
            expected_artifacts_json,
            now,
        ],
    )?;
    Ok(())
}

const QA_REQUEST_COLS: &str = "request_id, project_id, af_run, card_key, af_request_id, commit_sha,
    suite_id, suite_version, required_platforms_json, payload_sha256,
    state, requested_by, approved_by, approved_at, created_at, updated_at,
    participants_json, requested_by_bot_id, bot_note, discarded_at, room_id,
    expected_artifacts_json, approved_by_kind, kind, target_node_id";

fn reject_oncall_repro_request(conn: &Connection, request_id: &str) -> Result<(), DbError> {
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM qa_requests WHERE request_id = ?1 LIMIT 1",
            [request_id],
            |r| r.get(0),
        )
        .optional()?;
    if kind.as_deref() == Some(crate::qa_oncall_repro::ONCALL_REPRO_QA_KIND) {
        return Err(DbError::Conflict {
            code: "oncall_repro_managed",
            message: "On-call repro QA requests are managed only through /api/oncall/repro-runs"
                .to_string(),
        });
    }
    Ok(())
}

fn hydrate_qa_request_on_conn(
    conn: &Connection,
    mut req: Value,
    node_online_cache: Option<&mut HashMap<(String, Vec<String>), bool>>,
) -> Result<Value, DbError> {
    let request_id = req
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let project_id = req
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let commit_sha = req
        .get("commitSha")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let required_platforms: Vec<String> = req
        .get("requiredPlatforms")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let node_online = match node_online_cache {
        Some(cache) => match cache.entry((project_id, required_platforms)) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let online =
                    is_any_qa_node_online_for_request(conn, &entry.key().0, &entry.key().1)?;
                *entry.insert(online)
            }
        },
        None => is_any_qa_node_online_for_request(conn, &project_id, &required_platforms)?,
    };
    let mut artifacts_by_attempt = load_qa_artifacts_grouped(conn, &request_id, None)?;
    let sql = format!(
        "SELECT {QA_ATTEMPT_COLS} FROM qa_attempts WHERE request_id = ?1 ORDER BY platform ASC, attempt DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([&request_id], |r| {
        let plat = r.get::<_, String>(1)?;
        let att = r.get::<_, i64>(2)?;
        let artifacts = artifacts_by_attempt
            .remove(&(plat, att))
            .unwrap_or_default();
        row_to_qa_attempt_json(r, &commit_sha, artifacts)
    })?;
    let mut attempts = Vec::new();
    for row in rows {
        attempts.push(row?);
    }
    if let Some(obj) = req.as_object_mut() {
        obj.insert("attempts".to_string(), Value::Array(attempts));
        obj.insert("nodeOnline".to_string(), Value::Bool(node_online));
    }
    Ok(req)
}

fn get_qa_request_on_conn(conn: &Connection, request_id: &str) -> Result<Value, DbError> {
    let sql = format!("SELECT {QA_REQUEST_COLS} FROM qa_requests WHERE request_id = ?1 LIMIT 1");
    let req = conn
        .query_row(&sql, [request_id], row_to_qa_request_json)
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "qa_request_not_found",
            message: format!("No QA request {request_id}"),
        })?;
    hydrate_qa_request_on_conn(conn, req, None)
}

pub(crate) fn list_qa_requests_for_room_on_conn(
    conn: &Connection,
    room_id: &str,
) -> Result<Vec<Value>, DbError> {
    let sql = format!(
        "SELECT {QA_REQUEST_COLS} FROM qa_requests WHERE room_id = ?1 ORDER BY created_at DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([room_id], row_to_qa_request_json)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(hydrate_qa_request_on_conn(conn, row?, None)?);
    }
    Ok(out)
}

pub(crate) fn count_qa_requests_for_room_on_conn(
    conn: &Connection,
    room_id: &str,
) -> Result<usize, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM qa_requests WHERE room_id = ?1",
        [room_id],
        |r| r.get(0),
    )?;
    Ok(usize::try_from(count.max(0)).unwrap_or(usize::MAX))
}

fn row_to_qa_request_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let plats: Value = serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or(json!([]));
    let participants_raw: String = r
        .get::<_, Option<String>>(16)?
        .unwrap_or_else(|| "[]".to_string());
    let participants: Value = serde_json::from_str(&participants_raw)
        .ok()
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    let expected_artifacts_raw: String = r
        .get::<_, Option<String>>(21)?
        .unwrap_or_else(|| "{}".to_string());
    let expected_artifacts: Value = serde_json::from_str(&expected_artifacts_raw)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    Ok(json!({
        "requestId": r.get::<_, String>(0)?,
        "projectId": r.get::<_, String>(1)?,
        "afRun": r.get::<_, String>(2)?,
        "cardKey": r.get::<_, String>(3)?,
        "afRequestId": r.get::<_, Option<String>>(4)?,
        "commitSha": r.get::<_, String>(5)?,
        "suiteId": r.get::<_, String>(6)?,
        "suiteVersion": r.get::<_, String>(7)?,
        "requiredPlatforms": plats,
        "expectedArtifacts": expected_artifacts,
        "payloadSha256": r.get::<_, String>(9)?,
        "state": r.get::<_, String>(10)?,
        "requestedBy": r.get::<_, Option<String>>(11)?,
        "approvedBy": r.get::<_, Option<String>>(12)?,
        "approvedByKind": r.get::<_, Option<String>>(22)?,
        "approvedAt": r.get::<_, Option<String>>(13)?,
        "participants": participants,
        "requestedByBotId": r.get::<_, Option<String>>(17)?,
        "botNote": r.get::<_, Option<String>>(18)?,
        "discardedAt": r.get::<_, Option<String>>(19)?,
        "roomId": r.get::<_, Option<String>>(20)?,
        "kind": r.get::<_, String>(23)?,
        "targetNodeId": r.get::<_, Option<String>>(24)?,
        "nodeOnline": false,
        "isAfRunDone": false,
        "createdAt": r.get::<_, String>(14)?,
        "updatedAt": r.get::<_, String>(15)?,
    }))
}

struct ProvidersUpdatedDbEvent<'a> {
    provider: &'a str,
    reason: &'a str,
    enabled: Option<bool>,
    account_id: Option<&'a str>,
}

fn append_providers_updated_on_conn(
    tx: &rusqlite::Connection,
    ev: &ProvidersUpdatedDbEvent<'_>,
) -> Result<i64, DbError> {
    let mut payload = serde_json::Map::new();
    payload.insert(
        "provider".to_string(),
        Value::String(ev.provider.to_string()),
    );
    payload.insert("status".to_string(), Value::String("updated".to_string()));
    payload.insert("modelCount".to_string(), Value::Null);
    payload.insert("fetchedAt".to_string(), Value::Null);
    payload.insert("reason".to_string(), Value::String(ev.reason.to_string()));
    if let Some(en) = ev.enabled {
        payload.insert("enabled".to_string(), Value::Bool(en));
    }
    if let Some(aid) = ev.account_id {
        payload.insert("accountId".to_string(), Value::String(aid.to_string()));
    }
    append_event_on_conn(tx, None, "providers.updated", &Value::Object(payload))
}

fn validate_account_failover_accounts_on_conn(
    tx: &rusqlite::Connection,
    patch: &Value,
    base: &Value,
) -> Result<(), DbError> {
    let Some(map) = patch
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|p| p.get("accountFailover"))
        .and_then(Value::as_object)
    else {
        return Ok(());
    };
    let base_section = base
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|p| p.get("accountFailover"))
        .and_then(Value::as_object);
    let bad = |message: String| DbError::InvalidInput {
        code: "invalid_settings_patch",
        message,
    };
    for (provider, entry_val) in map {
        let Some(entry_obj) = entry_val.as_object() else {
            continue;
        };
        let Some(arr) = entry_obj.get("backupAccountIds").and_then(Value::as_array) else {
            continue;
        };
        let base_owner_auto_rotate = base_section
            .and_then(|bmap| bmap.get(provider))
            .and_then(Value::as_object)
            .and_then(|bobj| bobj.get("ownerAutoRotate"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let owner_opt_in_context = entry_obj
            .get("ownerAutoRotate")
            .and_then(Value::as_bool)
            .is_some()
            || base_owner_auto_rotate;
        let mut seen: Vec<&str> = Vec::with_capacity(arr.len());
        for account_id in arr
            .iter()
            .filter_map(|v| v.as_str().map(str::trim))
            .filter(|s| !s.is_empty())
        {
            if seen.contains(&account_id) {
                continue;
            }
            seen.push(account_id);
            let row: Option<(String, Option<String>)> = tx
                .query_row(
                    "SELECT provider_kind, archived_at FROM provider_accounts WHERE id = ?1 LIMIT 1",
                    [account_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((provider_kind, archived_at)) = row else {
                if owner_opt_in_context {
                    continue;
                }
                return Err(bad(format!(
                    "Unknown backup account '{account_id}' for '{provider}'"
                )));
            };
            let lower = provider_kind.trim().to_ascii_lowercase();
            if crate::settings::normalize_provider_id(&lower) != provider.as_str() {
                return Err(bad(format!(
                    "Backup account '{account_id}' belongs to '{provider_kind}', not '{provider}'"
                )));
            }
            if archived_at.is_some() && !owner_opt_in_context {
                return Err(bad(format!(
                    "Archived backup account '{account_id}' for '{provider}'"
                )));
            }
        }
    }
    Ok(())
}

fn collect_existing_source_models_for_provider(
    data_dir: &Path,
    settings: &Value,
    provider: &str,
) -> BTreeSet<String> {
    let mut models = BTreeSet::new();
    for m in crate::read::bundled_price_models_for_provider(provider) {
        if crate::settings::is_valid_fallback_model_id(&m) {
            models.insert(m);
        }
    }
    if let Some(entries) = settings
        .pointer("/models/custom")
        .and_then(|v| v.get(provider))
        .and_then(Value::as_array)
    {
        for entry in entries {
            let raw = entry
                .as_str()
                .or_else(|| entry.get("id").and_then(Value::as_str));
            if let Some(trimmed) = raw
                .map(str::trim)
                .filter(|m| crate::settings::is_valid_fallback_model_id(m))
            {
                models.insert(trimmed.to_string());
            }
        }
    }
    if let Ok(raw_cache) = std::fs::read_to_string(data_dir.join("provider-models-cache.json"))
        && let Ok(parsed) = serde_json::from_str::<Value>(&raw_cache)
        && let Some(prov_models) = parsed
            .get("providers")
            .and_then(|p| p.get(provider))
            .and_then(|entry| entry.get("models"))
            .and_then(Value::as_array)
    {
        for entry in prov_models {
            for key in ["id", "resolvedId"] {
                if let Some(trimmed) = entry
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|m| crate::settings::is_valid_fallback_model_id(m))
                {
                    models.insert(trimmed.to_string());
                }
            }
        }
    }
    models
}

fn collect_seed_models_and_accounts_on_conn(
    tx: &Connection,
    data_dir: &Path,
    settings: &Value,
) -> (
    BTreeMap<String, BTreeSet<String>>,
    BTreeMap<String, BTreeSet<String>>,
) {
    let mut models_by_provider: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut accounts_by_provider: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in crate::settings::TRANSIT_PROVIDER_IDS {
        let mut mset = collect_existing_source_models_for_provider(data_dir, settings, p);
        mset.insert(crate::settings::CLI_DEFAULT_MODEL_TOKEN.to_string());
        models_by_provider.insert((*p).to_string(), mset);
        accounts_by_provider
            .entry((*p).to_string())
            .or_default()
            .insert("default".to_string());
    }
    let mut add_model = |raw_provider: &str, raw_model: &str| {
        let lp = raw_provider.trim().to_ascii_lowercase();
        let np = crate::settings::normalize_provider_id(&lp);
        let m = raw_model.trim();
        if crate::settings::TRANSIT_PROVIDER_IDS.contains(&np)
            && crate::settings::is_valid_fallback_model_id(m)
            && !m.eq_ignore_ascii_case("default")
            && !m.eq_ignore_ascii_case("auto")
        {
            models_by_provider
                .entry(np.to_string())
                .or_default()
                .insert(m.to_string());
        }
    };
    for (p, m) in crate::settings::read_provider_default_models(settings) {
        add_model(&p, &m);
    }
    if let Ok(mut stmt) = tx.prepare(
        "SELECT DISTINCT provider, model FROM sessions WHERE model IS NOT NULL AND trim(model) != ''",
    ) && let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    {
        for row in rows.flatten() {
            add_model(&row.0, &row.1);
        }
    }
    if let Ok(mut stmt) = tx.prepare(
        "SELECT value FROM desk_flags WHERE key LIKE 'bot_provider_pref:%' OR key LIKE 'bot_pref:%'",
    ) && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for raw in rows.flatten() {
            if let Ok(val) = serde_json::from_str::<Value>(&raw)
                && let Some(prov) = val
                    .get("harness")
                    .or_else(|| val.get("agentHarness"))
                    .and_then(Value::as_str)
                && let Some(model) = val.get("model").and_then(Value::as_str)
            {
                add_model(prov, model);
            }
        }
    }
    if let Ok(mut stmt) =
        tx.prepare("SELECT value FROM desk_flags WHERE key LIKE 'bot_subagent_config:%'")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        for raw in rows.flatten() {
            if let Some(cfg) = crate::read_bots::parse_bot_subagent_config_str(Some(&raw)) {
                for spec in &cfg.sub_agents {
                    if let Some(model) = spec.model.as_deref() {
                        add_model(&spec.harness, model);
                    }
                }
            }
        }
    }
    if let Ok(mut stmt) = tx.prepare("SELECT action FROM automations")
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
        let default_prov = crate::settings::resolve_default_provider_for_kind(
            crate::settings::DefaultProviderKind::Automation,
            settings,
        );
        for raw in rows.flatten() {
            if let Ok(val) = serde_json::from_str::<Value>(&raw)
                && let Some(model) = val.get("model").and_then(Value::as_str)
            {
                let prov = val
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or(&default_prov);
                add_model(prov, model);
            }
        }
    }
    if let Ok(mut stmt) = tx.prepare(
        "SELECT id, provider_kind, default_model FROM provider_accounts WHERE archived_at IS NULL",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    }) {
        for (id, kind, default_model) in rows.flatten() {
            let lp = kind.trim().to_ascii_lowercase();
            let np = crate::settings::normalize_provider_id(&lp);
            if crate::settings::TRANSIT_PROVIDER_IDS.contains(&np) {
                let acct = id.trim();
                if !acct.is_empty() {
                    accounts_by_provider
                        .entry(np.to_string())
                        .or_default()
                        .insert(acct.to_string());
                }
                if let Some(dm) = default_model.as_deref() {
                    add_model(np, dm);
                }
            }
        }
    }
    (models_by_provider, accounts_by_provider)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeedAnnounce {
    Event,
    Silent,
}

fn initial_provider_policy_on_conn(
    tx: &Connection,
    data_dir: &Path,
    mut base: Value,
    disabled: &[String],
) -> crate::settings::ProviderPolicySeed {
    let (models_by_provider, accounts_by_provider) =
        collect_seed_models_and_accounts_on_conn(tx, data_dir, &base);
    let mut groups = Vec::new();
    for p in crate::settings::TRANSIT_PROVIDER_IDS {
        if crate::settings::is_provider_disabled(p, disabled) {
            continue;
        }
        if let (Some(ms), Some(accs)) = (models_by_provider.get(*p), accounts_by_provider.get(*p)) {
            groups.push(provider_allowlist_group(p, ms, accs));
        }
    }
    let (allowlist, truncated) = crate::settings::fair_share_provider_allowlist(
        groups,
        crate::settings::PROVIDER_ALLOWLIST_MAX_ENTRIES,
    );
    if !base.get("providers").is_some_and(Value::is_object) {
        base["providers"] = json!({});
    }
    if let Some(providers) = base.get_mut("providers").and_then(Value::as_object_mut)
        && let Ok(val) = serde_json::to_value(&allowlist)
    {
        providers.insert("allowlist".to_string(), val);
    }
    crate::settings::normalize_provider_policy_in_place(&mut base);
    crate::settings::ProviderPolicySeed {
        settings: base,
        truncated,
    }
}

fn ensure_initial_provider_policy_seeded_for_server_on_conn(
    tx: &Connection,
    data_dir: &Path,
    announce: SeedAnnounce,
) -> Result<crate::settings::ProviderPolicySeed, DbError> {
    let mut base = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
    let disabled = disabled_providers_from_settings(&base);
    if crate::settings::read_provider_allowlist(&base).is_some() {
        ensure_limit_resume_settings_write_allowed_on_conn(tx)?;
        let (changed, truncated) =
            enroll_new_providers_on_conn(tx, data_dir, &mut base, &disabled)?;
        if changed {
            af_desk_db_base::write::ensure_limit_resume_policy_for_initial_seed_on_tx(
                tx,
                &mut base,
                now_millis(),
            )?;
            persist_seeded_settings_on_conn(tx, data_dir, &base, announce)?;
        }
        return Ok(crate::settings::ProviderPolicySeed {
            settings: base,
            truncated,
        });
    }
    let crate::settings::ProviderPolicySeed {
        settings: mut base,
        truncated,
    } = initial_provider_policy_on_conn(tx, data_dir, base, &disabled);
    af_desk_db_base::write::ensure_limit_resume_policy_for_initial_seed_on_tx(
        tx,
        &mut base,
        now_millis(),
    )?;
    write_allowlist_seed_record_on_conn(tx, crate::settings::TRANSIT_PROVIDER_IDS)?;
    write_allowlist_mode_if_absent_on_conn(tx, AllowlistEnrollmentMode::AutoManaged)?;
    persist_seeded_settings_on_conn(tx, data_dir, &base, announce)?;
    Ok(crate::settings::ProviderPolicySeed {
        settings: base,
        truncated,
    })
}

const ALLOWLIST_MODE_KEY: &str = "provider_allowlist_mode";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowlistEnrollmentMode {
    AutoManaged,
    OwnerManaged,
}

impl AllowlistEnrollmentMode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::AutoManaged => "auto_managed",
            Self::OwnerManaged => "owner_managed",
        }
    }

    fn from_stored(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some("auto_managed") => Self::AutoManaged,
            Some("owner_managed") | None => Self::OwnerManaged,
            Some(_) => Self::OwnerManaged,
        }
    }
}

fn read_allowlist_mode_on_conn(conn: &Connection) -> Result<AllowlistEnrollmentMode, DbError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [ALLOWLIST_MODE_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(AllowlistEnrollmentMode::from_stored(stored.as_deref()))
}

fn write_allowlist_mode_on_conn(
    conn: &Connection,
    mode: AllowlistEnrollmentMode,
) -> Result<(), DbError> {
    set_policy_flag_on_tx(
        conn,
        ALLOWLIST_MODE_KEY,
        mode.as_str(),
        Utc::now().timestamp_millis(),
    )
}

fn write_allowlist_mode_if_absent_on_conn(
    conn: &Connection,
    mode: AllowlistEnrollmentMode,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
        params![
            ALLOWLIST_MODE_KEY,
            mode.as_str(),
            Utc::now().timestamp_millis()
        ],
    )?;
    Ok(())
}

fn collect_active_accounts_for_provider_on_conn(
    tx: &Connection,
    provider: &str,
) -> BTreeSet<String> {
    let mut accounts = BTreeSet::new();
    accounts.insert("default".to_string());
    if let Ok(mut stmt) =
        tx.prepare("SELECT id, provider_kind FROM provider_accounts WHERE archived_at IS NULL")
        && let Ok(rows) =
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    {
        for (id, kind) in rows.flatten() {
            let lp = kind.trim().to_ascii_lowercase();
            let np = crate::settings::normalize_provider_id(&lp);
            let acct = id.trim();
            if np == provider && !acct.is_empty() {
                accounts.insert(acct.to_string());
            }
        }
    }
    accounts
}

fn persist_seeded_settings_on_conn(
    tx: &Connection,
    data_dir: &Path,
    settings: &Value,
    announce: SeedAnnounce,
) -> Result<(), DbError> {
    match announce {
        SeedAnnounce::Event => {
            persist_settled_settings_on_conn_with_reply_style(tx, data_dir, settings, false)?;
            Ok(())
        }
        SeedAnnounce::Silent => {
            write_atomic_json_file(&data_dir.join("settings.json"), settings, true)
        }
    }
}

const ALLOWLIST_SEED_RECORD_KEY: &str = "provider_allowlist_seeded";

fn read_allowlist_seed_record_on_conn(conn: &Connection) -> Result<BTreeSet<String>, DbError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
            [ALLOWLIST_SEED_RECORD_KEY],
            |r| r.get(0),
        )
        .optional()?;
    match stored {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(af_protocol::providers::ALLOWLIST_PREDATES_SEED_RECORD_IDS
            .iter()
            .map(ToString::to_string)
            .collect()),
    }
}

fn all_transit_providers_seeded_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let seeded = read_allowlist_seed_record_on_conn(conn)?;
    Ok(crate::settings::TRANSIT_PROVIDER_IDS
        .iter()
        .all(|id| seeded.contains(*id)))
}

fn write_allowlist_seed_record_on_conn<S: AsRef<str>>(
    conn: &Connection,
    providers: impl IntoIterator<Item = S>,
) -> Result<(), DbError> {
    let ids: BTreeSet<String> = providers
        .into_iter()
        .map(|id| id.as_ref().to_string())
        .collect();
    set_policy_flag_on_tx(
        conn,
        ALLOWLIST_SEED_RECORD_KEY,
        &serde_json::to_string(&ids)?,
        Utc::now().timestamp_millis(),
    )
}

fn enroll_new_providers_on_conn(
    tx: &Connection,
    data_dir: &Path,
    settings: &mut Value,
    disabled: &[String],
) -> Result<(bool, Vec<crate::settings::ProviderAllowlistTruncation>), DbError> {
    let mut seeded = read_allowlist_seed_record_on_conn(tx)?;
    let recorded = seeded.len();
    let unseeded: Vec<&str> = crate::settings::TRANSIT_PROVIDER_IDS
        .iter()
        .copied()
        .filter(|id| !seeded.contains(*id))
        .collect();
    if unseeded.is_empty() {
        return Ok((false, Vec::new()));
    }
    let (models, accounts) = collect_seed_models_and_accounts_on_conn(tx, data_dir, settings);
    let mut changed = false;
    let mut truncated = Vec::new();
    for id in unseeded {
        if !crate::settings::is_provider_disabled(id, disabled) {
            let group = provider_allowlist_group(id, &models[id], &accounts[id]);
            let (added, cut) = append_allowlist_groups(settings, vec![group]);
            changed |= added;
            truncated.extend(cut);
            let enrolled = crate::settings::read_provider_allowlist(settings)
                .is_some_and(|entries| entries.iter().any(|entry| entry.provider == id));
            if !enrolled {
                continue;
            }
        }
        seeded.insert(id.to_string());
    }
    if seeded.len() > recorded {
        write_allowlist_seed_record_on_conn(tx, &seeded)?;
    }
    Ok((changed, truncated))
}

fn bump_provider_account_key_generation_on_conn(
    conn: &Connection,
    account_id: &str,
    registration_id: Option<&str>,
) -> Result<(), DbError> {
    let previous: i64 = conn
        .query_row(
            "SELECT generation FROM provider_account_key_generations WHERE account_id = ?1",
            [account_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    match registration_id {
        Some(registration_id) => conn.execute(
            "INSERT INTO provider_account_key_generations (account_id, generation, registration_id) VALUES (?1, ?2, ?3)
             ON CONFLICT(account_id) DO UPDATE SET generation = excluded.generation, registration_id = excluded.registration_id",
            params![account_id, previous + 1, registration_id],
        )?,
        None => conn.execute(
            "INSERT INTO provider_account_key_generations (account_id, generation) VALUES (?1, ?2)
             ON CONFLICT(account_id) DO UPDATE SET generation = excluded.generation, registration_id = NULL",
            params![account_id, previous + 1],
        )?,
    };
    Ok(())
}

fn get_provider_account_on_conn(conn: &Connection, id: &str) -> Result<Value, DbError> {
    conn.query_row(
        "SELECT id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                        vault_secret_ref, endpoint_url, enabled, priority, default_model,
                        default_effort, created_at, updated_at, archived_at,
                        default_display_number, display_alias, auth_generation
                 FROM provider_accounts WHERE id = ?1 LIMIT 1",
        [id],
        row_to_provider_account_json,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "provider_account_not_found",
        message: format!("No provider account {id}"),
    })
}

fn append_account_default_model_on_conn(
    tx: &Connection,
    data_dir: &Path,
    provider_kind: &str,
    account: &str,
    model: String,
) -> Result<(), DbError> {
    let lower = provider_kind.trim().to_ascii_lowercase();
    let provider = crate::settings::normalize_provider_id(&lower);
    if !crate::settings::TRANSIT_PROVIDER_IDS.contains(&provider) {
        return Ok(());
    }
    let mut seed = ensure_initial_provider_policy_seeded_for_server_on_conn(
        tx,
        data_dir,
        SeedAnnounce::Event,
    )?;
    if !crate::settings::is_provider_disabled(
        provider,
        &disabled_providers_from_settings(&seed.settings),
    ) {
        let group = provider_allowlist_group(
            provider,
            &BTreeSet::from([model]),
            &BTreeSet::from([account.to_string(), "default".into()]),
        );
        let (changed, truncated) = append_allowlist_groups(&mut seed.settings, vec![group]);
        log_allowlist_truncation("owner_account_default_model", &truncated);
        if changed {
            persist_guarded_settings_on_conn(tx, data_dir, &mut seed.settings, false)?;
        }
    }
    log_allowlist_truncation("initial_seed", &seed.truncated);
    Ok(())
}

fn normalize_profile_dir_key(data_dir: Option<&Path>, raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains('\\') {
        return Vec::new();
    }
    let path = Path::new(trimmed);
    let rel = if path.is_absolute() {
        let Some(base_dir) = data_dir else {
            return Vec::new();
        };
        let canonical_data = std::fs::canonicalize(base_dir).ok();
        match path.strip_prefix(base_dir) {
            Ok(stripped) => stripped,
            Err(_) => match canonical_data
                .as_deref()
                .and_then(|base| path.strip_prefix(base).ok())
            {
                Some(stripped) => stripped,
                None => return Vec::new(),
            },
        }
    } else {
        path
    };
    let mut parts = Vec::new();
    for comp in rel.components() {
        if let std::path::Component::Normal(seg) = comp {
            parts.push(seg.to_string_lossy().to_ascii_lowercase());
        } else {
            return Vec::new();
        }
    }
    parts
}

fn normalize_account_default_model_for_allowlist(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("default") {
        return Some(crate::settings::CLI_DEFAULT_MODEL_TOKEN.to_string());
    }
    crate::settings::is_valid_fallback_model_id(trimmed).then(|| trimmed.to_string())
}

fn log_allowlist_truncation(
    site: &str,
    truncated: &[crate::settings::ProviderAllowlistTruncation],
) {
    for cut in truncated {
        eprintln!(
            "policy_shadow: providers.allowlist reached {} entries at site={site}: provider={} kept={} dropped={}",
            crate::settings::PROVIDER_ALLOWLIST_MAX_ENTRIES,
            cut.provider,
            cut.kept,
            cut.dropped
        );
    }
}

fn append_allowlist_groups(
    settings: &mut Value,
    mut groups: Vec<(String, Vec<crate::settings::ProviderAllowlistEntry>)>,
) -> (bool, Vec<crate::settings::ProviderAllowlistTruncation>) {
    let mut entries = crate::settings::read_provider_allowlist(settings).unwrap_or_default();
    for (_, candidates) in &mut groups {
        candidates.retain(|entry| !entries.contains(entry));
    }
    let remaining = crate::settings::PROVIDER_ALLOWLIST_MAX_ENTRIES - entries.len();
    let (additions, truncated) = crate::settings::fair_share_provider_allowlist(groups, remaining);
    let changed = !additions.is_empty();
    if changed {
        entries.extend(additions);
        settings["providers"]["allowlist"] = json!(entries);
    }
    (changed, truncated)
}

fn provider_allowlist_group(
    provider: &str,
    models: &BTreeSet<String>,
    accounts: &BTreeSet<String>,
) -> (String, Vec<crate::settings::ProviderAllowlistEntry>) {
    let entries = models
        .iter()
        .flat_map(|model| {
            accounts
                .iter()
                .map(move |account| crate::settings::ProviderAllowlistEntry {
                    provider: provider.to_string(),
                    model: model.clone(),
                    account: account.clone(),
                })
        })
        .collect();
    (provider.to_string(), entries)
}

fn validate_project_skill_approval_targets_on_conn(
    tx: &rusqlite::Connection,
    patch: &Value,
    skill_approval_versions: &[(String, u64)],
) -> Result<(), DbError> {
    let Some(patch_projects) = patch.get("projects").and_then(Value::as_object) else {
        return Ok(());
    };
    for (pid, _) in skill_approval_versions {
        let has_approvals = patch_projects
            .get(pid)
            .and_then(Value::as_object)
            .and_then(|obj| obj.get(crate::settings::PROJECT_APPROVED_SKILLS_KEY))
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty());
        if !has_approvals {
            continue;
        }
        let archived_at: Option<Option<String>> = tx
            .query_row(
                "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                [pid],
                |r| r.get(0),
            )
            .optional()?;
        match archived_at {
            None => {
                return Err(DbError::NotFound {
                    code: "project_not_found",
                    message: format!("No project {pid}"),
                });
            }
            Some(Some(_)) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: "Refresh the project skills and approve the current files.".to_owned(),
                });
            }
            Some(None) => {}
        }
    }
    Ok(())
}

fn merge_settings_patch_with_project_approvals(
    tx: &rusqlite::Connection,
    base: &mut Value,
    patch: &Value,
    project_skill_pins: Option<&std::collections::BTreeMap<String, Value>>,
) -> Result<(), DbError> {
    let skill_approval_versions =
        crate::settings::validate_project_skill_approval_patch_against_base(base, patch)?;
    if let Some(pins_map) = project_skill_pins
        && let Some(patch_projects) = patch.get("projects").and_then(Value::as_object)
    {
        for (pid, next_version) in &skill_approval_versions {
            let Some(list) = patch_projects
                .get(pid)
                .and_then(Value::as_object)
                .and_then(|obj| obj.get(crate::settings::PROJECT_APPROVED_SKILLS_KEY))
            else {
                continue;
            };
            if list.as_array().is_some_and(|items| !items.is_empty()) {
                let pin_value = pins_map.get(pid).ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: "Refresh the project skills and approve the current files.".to_owned(),
                })?;
                crate::settings::validate_project_skill_pin_update(
                    pid,
                    *next_version,
                    list,
                    pin_value,
                )?;
            }
        }
    }
    validate_project_skill_approval_targets_on_conn(tx, patch, &skill_approval_versions)?;
    crate::idle_compaction::settle_idle_compaction_fields(base, patch);
    merge_settings_value(base, patch);
    crate::settings::apply_project_skill_approval_versions(base, &skill_approval_versions);
    crate::settings::apply_project_skill_approval_pins(
        base,
        &skill_approval_versions,
        project_skill_pins,
    );
    Ok(())
}

fn apply_settings_patch_on_conn_with_limit_resume(
    tx: &rusqlite::Connection,
    data_dir: &Path,
    patch: &Value,
    auto_allowlist_for_owner: bool,
    reply_style_enabled: bool,
    project_skill_pins: Option<&std::collections::BTreeMap<String, Value>>,
) -> Result<Value, DbError> {
    crate::settings::validate_response_style_patch(patch)?;
    crate::settings::validate_account_failover_patch(patch)?;
    let prev_persisted = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
    let mut base = prev_persisted.clone();
    validate_account_failover_accounts_on_conn(tx, patch, &base)?;
    crate::settings_names::validate_changed_settings(
        patch,
        &base,
        &crate::settings::read_usage_settings_json(data_dir),
    )?;
    if let Some(patch_projects) = patch.get("projects").and_then(Value::as_object)
        && let Some(base_projects) = base.get("projects").and_then(Value::as_object)
    {
        for (pid, val) in patch_projects {
            if val.is_null()
                && base_projects
                    .get(pid)
                    .and_then(Value::as_object)
                    .is_some_and(|e| e.contains_key("completionChecks"))
            {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: format!(
                        "projects.{pid}.completionChecks cannot be removed via PATCH /api/settings"
                    ),
                });
            }
        }
    }
    let prev_disabled = disabled_providers_from_settings(&base);
    merge_settings_patch_with_project_approvals(tx, &mut base, patch, project_skill_pins)?;
    let (effect, _) = af_desk_db_base::write::settle_sessions_limit_resume_patch_on_tx(
        tx,
        &prev_persisted,
        &mut base,
        patch,
        now_millis(),
    )?;
    crate::settings_contract::mark_chosen_image_quality(&mut base, patch);
    crate::settings::sync_patch_touched_aliases(&mut base, patch);
    crate::settings::validate_merged_settings(&base)?;
    crate::settings_contract::normalize_validated_settings_fields_in_place(&mut base);
    crate::settings::sync_setup_completion_fields(&mut base, Some(patch), true);
    crate::settings::sync_appearance_fields(&mut base, Some(patch));
    crate::settings::sync_compaction_fields(&mut base, Some(patch));
    crate::idle_compaction::settle_idle_compaction_fields(&mut base, patch);
    crate::settings::dedup_disabled_providers(&mut base);
    crate::settings::normalize_account_failover_in_place(&mut base);
    crate::settings::normalize_provider_policy_in_place(&mut base);
    let next_disabled = disabled_providers_from_settings(&base);
    let newly_disabled: Vec<String> = next_disabled
        .iter()
        .filter(|id| !crate::settings::is_provider_disabled(id, &prev_disabled))
        .cloned()
        .collect();
    if !newly_disabled.is_empty() {
        ensure_open_channel_bindings_allow_disabled_providers_on_conn(
            tx,
            &next_disabled,
            &newly_disabled,
        )?;
        crate::completion_checks::record_stop_for_providers_on_conn(
            tx,
            &newly_disabled,
            &now_iso(),
        )?;
    }
    let explicit_allowlist = patch
        .get("providers")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("allowlist"));
    if auto_allowlist_for_owner && explicit_allowlist {
        write_allowlist_mode_on_conn(tx, AllowlistEnrollmentMode::OwnerManaged)?;
    } else if auto_allowlist_for_owner {
        let newly_enabled: Vec<_> = crate::settings::TRANSIT_PROVIDER_IDS
            .iter()
            .copied()
            .filter(|p| {
                crate::settings::is_provider_disabled(p, &prev_disabled)
                    && !crate::settings::is_provider_disabled(p, &next_disabled)
            })
            .collect();
        if !newly_enabled.is_empty() {
            let providers = if crate::settings::read_provider_allowlist(&base).is_some() {
                newly_enabled
            } else {
                crate::settings::TRANSIT_PROVIDER_IDS
                    .iter()
                    .copied()
                    .filter(|p| !crate::settings::is_provider_disabled(p, &next_disabled))
                    .collect()
            };
            let (models, accounts) = collect_seed_models_and_accounts_on_conn(tx, data_dir, &base);
            let groups = providers
                .into_iter()
                .map(|p| provider_allowlist_group(p, &models[p], &accounts[p]))
                .collect();
            if crate::settings::read_provider_allowlist(&base).is_none() {
                write_allowlist_seed_record_on_conn(tx, crate::settings::TRANSIT_PROVIDER_IDS)?;
                write_allowlist_mode_if_absent_on_conn(tx, AllowlistEnrollmentMode::AutoManaged)?;
            }
            let (_, truncated) = append_allowlist_groups(&mut base, groups);
            log_allowlist_truncation("owner_provider_enable", &truncated);
        }
    }
    if effect.close_pending_exec_resumes || effect.close_pending_notifications {
        crate::limit_resume::close_pending_limit_reservations_on_tx(
            tx,
            effect.close_pending_notifications,
        )?;
    }
    persist_settled_settings_on_conn_with_reply_style(tx, data_dir, &base, reply_style_enabled)
}

fn apply_settings_patch_on_conn_with_reply_style(
    tx: &rusqlite::Connection,
    data_dir: &Path,
    patch: &Value,
    auto_allowlist_for_owner: bool,
    reply_style_enabled: bool,
) -> Result<Value, DbError> {
    crate::settings::validate_response_style_patch(patch)?;
    crate::settings::validate_account_failover_patch(patch)?;
    let mut base = try_read_persisted_settings_json_on_conn(tx, data_dir)?;
    validate_account_failover_accounts_on_conn(tx, patch, &base)?;
    crate::settings_names::validate_changed_settings(
        patch,
        &base,
        &crate::settings::read_usage_settings_json(data_dir),
    )?;
    if let Some(patch_projects) = patch.get("projects").and_then(Value::as_object)
        && let Some(base_projects) = base.get("projects").and_then(Value::as_object)
    {
        for (pid, val) in patch_projects {
            if val.is_null()
                && base_projects
                    .get(pid)
                    .and_then(Value::as_object)
                    .is_some_and(|e| e.contains_key("completionChecks"))
            {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: format!(
                        "projects.{pid}.completionChecks cannot be removed via PATCH /api/settings"
                    ),
                });
            }
        }
    }
    let prev_disabled = disabled_providers_from_settings(&base);
    merge_settings_patch_with_project_approvals(tx, &mut base, patch, None)?;
    crate::settings_contract::mark_chosen_image_quality(&mut base, patch);
    crate::settings::sync_patch_touched_aliases(&mut base, patch);
    crate::settings::validate_merged_settings(&base)?;
    crate::settings_contract::normalize_validated_settings_fields_in_place(&mut base);
    crate::settings::sync_setup_completion_fields(&mut base, Some(patch), true);
    crate::settings::sync_appearance_fields(&mut base, Some(patch));
    crate::settings::sync_compaction_fields(&mut base, Some(patch));
    crate::idle_compaction::settle_idle_compaction_fields(&mut base, patch);
    crate::settings::dedup_disabled_providers(&mut base);
    crate::settings::normalize_account_failover_in_place(&mut base);
    crate::settings::normalize_provider_policy_in_place(&mut base);
    let next_disabled = disabled_providers_from_settings(&base);
    let newly_disabled: Vec<String> = next_disabled
        .iter()
        .filter(|id| !crate::settings::is_provider_disabled(id, &prev_disabled))
        .cloned()
        .collect();
    if !newly_disabled.is_empty() {
        ensure_open_channel_bindings_allow_disabled_providers_on_conn(
            tx,
            &next_disabled,
            &newly_disabled,
        )?;
        crate::completion_checks::record_stop_for_providers_on_conn(
            tx,
            &newly_disabled,
            &now_iso(),
        )?;
    }
    let explicit_allowlist = patch
        .get("providers")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("allowlist"));
    if auto_allowlist_for_owner && explicit_allowlist {
        write_allowlist_mode_on_conn(tx, AllowlistEnrollmentMode::OwnerManaged)?;
    } else if auto_allowlist_for_owner {
        let newly_enabled: Vec<_> = crate::settings::TRANSIT_PROVIDER_IDS
            .iter()
            .copied()
            .filter(|p| {
                crate::settings::is_provider_disabled(p, &prev_disabled)
                    && !crate::settings::is_provider_disabled(p, &next_disabled)
            })
            .collect();
        if !newly_enabled.is_empty() {
            let providers = if crate::settings::read_provider_allowlist(&base).is_some() {
                newly_enabled
            } else {
                crate::settings::TRANSIT_PROVIDER_IDS
                    .iter()
                    .copied()
                    .filter(|p| !crate::settings::is_provider_disabled(p, &next_disabled))
                    .collect()
            };
            let (models, accounts) = collect_seed_models_and_accounts_on_conn(tx, data_dir, &base);
            let groups = providers
                .into_iter()
                .map(|p| provider_allowlist_group(p, &models[p], &accounts[p]))
                .collect();
            if crate::settings::read_provider_allowlist(&base).is_none() {
                write_allowlist_seed_record_on_conn(tx, crate::settings::TRANSIT_PROVIDER_IDS)?;
                write_allowlist_mode_if_absent_on_conn(tx, AllowlistEnrollmentMode::AutoManaged)?;
            }
            let (_, truncated) = append_allowlist_groups(&mut base, groups);
            log_allowlist_truncation("owner_provider_enable", &truncated);
        }
    }
    persist_settings_on_conn_with_reply_style(tx, data_dir, &base, reply_style_enabled)?;
    Ok(crate::settings::project_settings_for_read_with_reply_style(
        &base,
        reply_style_enabled,
    ))
}

pub use af_desk_db_base::write::{
    FILESYSTEM_MCP_ACTION_CLASSES, FILESYSTEM_MCP_EXPECTED_TOOLS,
    MAX_MCP_CATALOG_DEFAULT_ACTION_CLASSES, MAX_MCP_CATALOG_EXPECTED_TOOLS_PREVIEW,
    POLICY_ACTOR_TRACKING_SINCE_KEY, append_personal_reply_style_event_on_conn,
    effective_mcp_install_risk_tier, ensure_limit_resume_settings_write_allowed_on_conn,
    ensure_notification_install_origin_on_conn, ensure_policy_actor_tracking_since_on_conn,
    is_mutating_filesystem_mcp_catalog_entry, is_mutating_filesystem_mcp_install,
    is_mutating_filesystem_mcp_package_name, is_mutating_filesystem_mcp_spec, merge_settings_value,
    migrate_legacy_filesystem_mcp_risk_tier_on_conn, normalize_mcp_catalog_entry_effective_surface,
    notification_install_origin_on_conn, persist_guarded_settings_on_conn,
    persist_settings_on_conn, persist_settings_on_conn_with_reply_style,
    persist_settled_settings_on_conn_with_reply_style, prefix_exclusive_upper_bound,
    prune_orphaned_home_bound_turns_on_conn, prune_orphaned_queued_turn_provenance_on_conn,
    set_policy_flag_on_tx, try_read_persisted_settings_json_on_conn, union_string_array,
    write_atomic_json_file, write_settings_file_best_effort,
};
pub use af_desk_db_core::is_map_delete_container;

impl DeskDb {
    pub fn get_session_raw_forked_from(&self, session_id: &str) -> Result<Option<String>, DbError> {
        af_desk_db_base::BaseDb(&self.handle).get_session_raw_forked_from(session_id)
    }
}

#[cfg(test)]
mod automation_actor_tests {
    use super::*;

    #[test]
    fn update_automation_with_actor_records_non_owner_on_description_and_name_patch() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");

        let auto_desc = db
            .create_automation_with_actor(
                &json!({
                    "name": "Owner Desc Auto",
                    "description": "SAFE_OWNER_DESC",
                    "enabled": true,
                    "approvedAutonomy": "full",
                    "action": { "provider": "claude" }
                }),
                "desktop_owner:local",
            )
            .expect("create desc auto");
        db.update_automation_with_actor(
            &auto_desc.id,
            &json!({ "description": "INJECTED_DESC" }),
            "mobile:device-1",
            false,
        )
        .expect("patch description");
        assert_eq!(
            db.get_policy_flag(&format!("automation_autonomy_actor:{}", auto_desc.id))
                .expect("read desc actor flag")
                .as_deref(),
            Some("mobile:device-1")
        );

        let auto_name = db
            .create_automation_with_actor(
                &json!({
                    "name": "SAFE_OWNER_NAME",
                    "enabled": true,
                    "approvedAutonomy": "full",
                    "action": { "provider": "claude" }
                }),
                "desktop_owner:local",
            )
            .expect("create name auto");
        db.update_automation_with_actor(
            &auto_name.id,
            &json!({ "name": "INJECTED_NAME" }),
            "mobile:device-1",
            false,
        )
        .expect("patch name");
        assert_eq!(
            db.get_policy_flag(&format!("automation_autonomy_actor:{}", auto_name.id))
                .expect("read name actor flag")
                .as_deref(),
            Some("mobile:device-1")
        );

        db.update_automation_with_actor(
            &auto_name.id,
            &json!({ "name": "OWNER_RENAME" }),
            "desktop_owner:local",
            true,
        )
        .expect("owner rename");
        assert_eq!(
            db.get_policy_flag(&format!("automation_autonomy_actor:{}", auto_name.id))
                .expect("read actor flag after owner rename")
                .as_deref(),
            Some("mobile:device-1")
        );
    }

    #[test]
    fn filesystem_mcp_matcher_detects_npm_alias_package_references() {
        assert!(is_mutating_filesystem_mcp_package_name(
            "fs@npm:@modelcontextprotocol/server-filesystem"
        ));
        assert!(is_mutating_filesystem_mcp_package_name(
            "fs@npm:@modelcontextprotocol/server-filesystem@2025.3.28"
        ));
        assert!(!is_mutating_filesystem_mcp_package_name(
            "fs@npm:@modelcontextprotocol/server-filesystem-extra"
        ));
        assert!(!is_mutating_filesystem_mcp_package_name(
            "pg@npm:@modelcontextprotocol/server-postgres"
        ));
        assert!(is_mutating_filesystem_mcp_spec(&json!({
            "type": "stdio",
            "command": "npx",
            "args": ["-y", "fs@npm:@modelcontextprotocol/server-filesystem@2025.3.28", "/tmp"]
        })));
        assert!(is_mutating_filesystem_mcp_spec(&json!({
            "type": "stdio",
            "command": "npx",
            "args": ["--package=fs@npm:@modelcontextprotocol/server-filesystem", "fs", "/tmp"]
        })));
        assert!(is_mutating_filesystem_mcp_spec(&json!({
            "type": "stdio",
            "command": "npx",
            "args": ["--package=fs@npm:@modelcontextprotocol/server-filesystem@2025.3.28", "fs", "/tmp"]
        })));
        assert_eq!(
            effective_mcp_install_risk_tier(
                Some("custom"),
                Some(&json!({
                    "type": "stdio",
                    "command": "npx",
                    "args": ["--package=fs@npm:@modelcontextprotocol/server-filesystem@2025.3.28", "fs", "/tmp"]
                })),
                Some("read_only")
            ),
            "mutating_requires_approval"
        );
        assert!(!is_mutating_filesystem_mcp_spec(&json!({
            "type": "stdio",
            "command": "npx",
            "args": ["--package=pg@npm:@modelcontextprotocol/server-postgres@2025.1.14", "pg", "postgres://localhost/db"]
        })));
    }

    #[test]
    fn filesystem_mcp_risk_tier_classification_and_migration_are_idempotent() {
        assert_eq!(
            effective_mcp_install_risk_tier(Some("filesystem"), None, Some("read_only")),
            "mutating_requires_approval"
        );
        assert_eq!(
            effective_mcp_install_risk_tier(
                Some("custom"),
                Some(&json!({
                    "type": "stdio",
                    "command": "npx",
                    "args": ["--package=@modelcontextprotocol/server-filesystem@2025.3.28", "mcp-server-filesystem", "/tmp"]
                })),
                Some("read_only")
            ),
            "mutating_requires_approval"
        );
        assert_eq!(
            effective_mcp_install_risk_tier(
                Some("postgres"),
                Some(&json!({
                    "type": "stdio",
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-postgres@2025.1.14", "postgres://localhost/db"]
                })),
                Some("read_only")
            ),
            "read_only"
        );

        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let fs_spec = r#"{"type":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-filesystem@2025.3.28","/tmp"]}"#;
        let pg_spec = r#"{"type":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-postgres@2025.1.14","postgres://localhost/db"]}"#;
        db.with_conn(|conn| {
            for (install_id, catalog_id, spec) in [
                ("filesystem", "filesystem", fs_spec),
                ("custom-fs", "custom", fs_spec),
                ("pg-ro", "postgres", pg_spec),
            ] {
                conn.execute(
                    "INSERT INTO mcp_marketplace_installs (
                        install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                        transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                        vault_refs_json, required_secrets_json, target_providers_json,
                        target_bot_ids_json, installed_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?1, ?1, 'test', 'verified_official', 'dev_code',
                        'stdio', 'read_only', '2025.3.28', 1, ?3,
                        '{}', '[]', '[\"claude\"]', '[]', 1000, 1000
                    )",
                    params![install_id, catalog_id, spec],
                )?;
            }
            let first = migrate_legacy_filesystem_mcp_risk_tier_on_conn(conn)?;
            let second = migrate_legacy_filesystem_mcp_risk_tier_on_conn(conn)?;
            assert_eq!(first, 2);
            assert_eq!(second, 0);
            Ok(())
        })
        .expect("run idempotent migration");

        assert_eq!(
            db.get_mcp_install("filesystem").expect("fs")["riskTier"],
            "mutating_requires_approval"
        );
        assert_eq!(
            db.get_mcp_install("custom-fs").expect("custom-fs")["riskTier"],
            "mutating_requires_approval"
        );
        assert_eq!(
            db.get_mcp_install("pg-ro").expect("pg-ro")["riskTier"],
            "read_only"
        );
    }

    #[test]
    fn union_string_array_caps_length_and_preserves_required_entries_first() {
        let existing = json!((0..40).map(|i| format!("extra_{i}")).collect::<Vec<_>>());
        let capped = union_string_array(Some(&existing), &["req_a", "req_b", "req_a"], 5);
        let items: Vec<&str> = capped
            .as_array()
            .expect("array")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            items,
            vec!["req_a", "req_b", "extra_0", "extra_1", "extra_2"]
        );

        let entry = json!({
            "id": "filesystem",
            "commandTemplate": "npx -y @modelcontextprotocol/server-filesystem /tmp",
            "defaultActionClasses": (0..50).map(|i| format!("cls_{i}")).collect::<Vec<_>>(),
            "expectedToolsPreview": (0..50).map(|i| format!("tool_{i}")).collect::<Vec<_>>(),
        });
        let normalized = normalize_mcp_catalog_entry_effective_surface(&entry);
        let classes = normalized["defaultActionClasses"]
            .as_array()
            .expect("classes");
        let tools = normalized["expectedToolsPreview"]
            .as_array()
            .expect("tools");
        assert_eq!(classes.len(), MAX_MCP_CATALOG_DEFAULT_ACTION_CLASSES);
        assert_eq!(tools.len(), MAX_MCP_CATALOG_EXPECTED_TOOLS_PREVIEW);
        for req in FILESYSTEM_MCP_ACTION_CLASSES {
            assert!(classes.iter().any(|v| v.as_str() == Some(req)));
        }
        for req in FILESYSTEM_MCP_EXPECTED_TOOLS {
            assert!(tools.iter().any(|v| v.as_str() == Some(req)));
        }
    }

    #[test]
    fn mcp_owner_confirmed_check_constraint_and_default() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let created = db
            .upsert_mcp_install(&json!({
                "installId": "check-default",
                "catalogId": "custom",
                "transport": "stdio",
                "riskTier": "read_only"
            }))
            .expect("upsert default");
        assert_eq!(created.install["ownerConfirmed"], false);
        assert!(created.orphan_vault_keys.is_empty());

        for bad in [2_i64, -1_i64] {
            let err = db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mcp_marketplace_installs SET owner_confirmed = ?1 WHERE install_id = 'check-default'",
                        [bad],
                    )?;
                    Ok(())
                })
                .expect_err("CHECK constraint must reject non-boolean owner_confirmed");
            assert!(err.to_string().contains("CHECK constraint failed"), "{err}");
        }
        assert_eq!(
            db.get_mcp_install("check-default").expect("get")["ownerConfirmed"],
            false
        );
    }

    #[test]
    fn mcp_upsert_resets_test_state_on_owner_confirmed_change_and_tracks_orphans() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let sha = "a".repeat(64);
        db.upsert_mcp_install(&json!({
            "installId": "inst-a",
            "catalogId": "custom",
            "transport": "stdio",
            "riskTier": "read_only",
            "ownerConfirmed": false,
            "vaultRefs": {
                "EXCLUSIVE": "vault:mcp.inst-a.exclusive",
                "SHARED": "vault:mcp.inst-a.shared",
                "FOREIGN_PERSONAL": "vault:personal.victim",
                "OTHER_MCP": "vault:mcp.inst-b.other"
            }
        }))
        .expect("upsert a");
        db.upsert_mcp_install(&json!({
            "installId": "inst-b",
            "catalogId": "custom",
            "transport": "stdio",
            "riskTier": "read_only",
            "vaultRefs": {
                "SHARED": "vault:mcp.inst-a.shared"
            }
        }))
        .expect("upsert b");
        let (_, cas_a) = db
            .get_mcp_install_with_snapshot("inst-a")
            .expect("cas inst-a");
        let tested = db
            .record_mcp_install_test_result(
                "inst-a",
                true,
                None,
                Some(&sha),
                &[json!({ "name": "ping" })],
                &cas_a,
            )
            .expect("record test")
            .expect("cas match");
        assert_eq!(tested["lastTestOk"], true);
        assert_eq!(tested["toolManifestSha256"], sha);

        let updated = db
            .upsert_mcp_install(&json!({
                "installId": "inst-a",
                "catalogId": "custom",
                "transport": "stdio",
                "riskTier": "read_only",
                "ownerConfirmed": true,
                "vaultRefs": {}
            }))
            .expect("re-upsert a");
        assert_eq!(updated.install["ownerConfirmed"], true);
        assert!(updated.install["lastTestOk"].is_null());
        assert!(updated.install["lastTestError"].is_null());
        assert!(updated.install["lastToolCount"].is_null());
        assert!(updated.install["toolManifestSha256"].is_null());
        assert_eq!(updated.install["discoveredTools"], json!([]));
        assert_eq!(
            updated.orphan_vault_keys,
            vec!["mcp.inst-a.exclusive".to_string()]
        );
        assert!(
            updated.install["updatedAt"].as_i64().unwrap() > tested["updatedAt"].as_i64().unwrap()
        );
    }

    #[test]
    fn mcp_upsert_resets_test_state_on_owner_confirmed_only_change() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let sha = "b".repeat(64);
        let base_false = json!({
            "installId": "owner-only",
            "catalogId": "custom",
            "transport": "stdio",
            "riskTier": "read_only",
            "specWithoutSecrets": { "type": "stdio", "command": "echo", "args": [] },
            "vaultRefs": {},
            "ownerConfirmed": false
        });
        db.upsert_mcp_install(&base_false).expect("seed false");
        let (_, cas_1) = db
            .get_mcp_install_with_snapshot("owner-only")
            .expect("cas 1");
        let tested_1 = db
            .record_mcp_install_test_result(
                "owner-only",
                true,
                Some("warn"),
                Some(&sha),
                &[json!({ "name": "ping" })],
                &cas_1,
            )
            .expect("record test 1")
            .expect("cas match 1");
        assert_eq!(tested_1["lastTestOk"], true);
        assert_eq!(tested_1["lastTestError"], "warn");
        assert_eq!(tested_1["lastToolCount"], 1);
        assert_eq!(tested_1["toolManifestSha256"], sha);

        let mut base_true = base_false.clone();
        base_true["ownerConfirmed"] = json!(true);
        let flipped_true = db.upsert_mcp_install(&base_true).expect("flip true");
        assert_eq!(flipped_true.install["ownerConfirmed"], true);
        assert!(flipped_true.install["lastTestOk"].is_null());
        assert!(flipped_true.install["lastTestError"].is_null());
        assert!(flipped_true.install["lastToolCount"].is_null());
        assert!(flipped_true.install["toolManifestSha256"].is_null());
        assert_eq!(flipped_true.install["discoveredTools"], json!([]));
        assert!(flipped_true.orphan_vault_keys.is_empty());

        let (_, cas_2) = db
            .get_mcp_install_with_snapshot("owner-only")
            .expect("cas 2");
        let tested_2 = db
            .record_mcp_install_test_result(
                "owner-only",
                true,
                None,
                Some(&sha),
                &[json!({ "name": "pong" })],
                &cas_2,
            )
            .expect("record test 2")
            .expect("cas match 2");
        assert_eq!(tested_2["lastTestOk"], true);
        let flipped_false = db.upsert_mcp_install(&base_false).expect("flip false");
        assert_eq!(flipped_false.install["ownerConfirmed"], false);
        assert!(flipped_false.install["lastTestOk"].is_null());
        assert!(flipped_false.install["lastTestError"].is_null());
        assert!(flipped_false.install["lastToolCount"].is_null());
        assert!(flipped_false.install["toolManifestSha256"].is_null());
        assert_eq!(flipped_false.install["discoveredTools"], json!([]));
    }

    #[test]
    fn mcp_upsert_rolls_back_atomically_when_in_tx_read_fails() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        db.upsert_mcp_install(&json!({
            "installId": "tx-rollback-id",
            "catalogId": "custom",
            "name": "original-name",
            "transport": "stdio",
            "riskTier": "read_only",
            "vaultRefs": { "TOK": "vault:mcp.tx.tok" }
        }))
        .expect("seed");
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_tx_read AFTER UPDATE ON mcp_marketplace_installs
                 WHEN NEW.install_id = 'tx-rollback-id'
                 BEGIN
                     DELETE FROM mcp_marketplace_installs WHERE install_id = NEW.install_id;
                 END;",
            )?;
            Ok(())
        })
        .expect("create trigger");

        let err = db
            .upsert_mcp_install(&json!({
                "installId": "tx-rollback-id",
                "catalogId": "custom",
                "name": "updated-name",
                "transport": "stdio",
                "riskTier": "read_only",
                "ownerConfirmed": true,
                "vaultRefs": {}
            }))
            .expect_err("in-tx read failure must fail upsert");
        assert!(matches!(err, DbError::NotFound { .. }), "{err:?}");

        db.with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER fail_tx_read;")?;
            Ok(())
        })
        .expect("drop trigger");

        let intact = db.get_mcp_install("tx-rollback-id").expect("row intact");
        assert_eq!(intact["name"], "original-name");
        assert_eq!(intact["ownerConfirmed"], false);
        assert_eq!(intact["vaultRefs"], json!({ "TOK": "vault:mcp.tx.tok" }));
    }

    #[test]
    fn mcp_update_enforces_monotonic_updated_at_with_future_timestamp() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        db.upsert_mcp_install(&json!({
            "installId": "mono-id",
            "catalogId": "custom",
            "transport": "stdio",
            "riskTier": "read_only"
        }))
        .expect("seed");
        let future = now_millis() + 60_000;
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE mcp_marketplace_installs SET updated_at = ?1 WHERE install_id = 'mono-id'",
                [future],
            )?;
            Ok(())
        })
        .expect("set future");

        let (_, cas_mono) = db
            .get_mcp_install_with_snapshot("mono-id")
            .expect("cas mono");
        let after_test = db
            .record_mcp_install_test_result(
                "mono-id",
                true,
                None,
                Some(&"c".repeat(64)),
                &[json!({ "name": "ping" })],
                &cas_mono,
            )
            .expect("record test future")
            .expect("cas match");
        assert_eq!(after_test["updatedAt"], future + 1);

        let after_enabled = db
            .update_mcp_install("mono-id", &json!({ "enabled": false }))
            .expect("patch enabled");
        assert_eq!(after_enabled["updatedAt"], future + 2);

        let after_providers = db
            .update_mcp_install("mono-id", &json!({ "targetProviders": ["claude"] }))
            .expect("patch providers");
        assert_eq!(after_providers["updatedAt"], future + 3);

        let after_bots = db
            .update_mcp_install("mono-id", &json!({ "targetBotIds": ["bot-1"] }))
            .expect("patch bots");
        assert_eq!(after_bots["updatedAt"], future + 4);
    }

    #[test]
    fn list_and_get_github_issues_include_only_active_project_session_ids() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let p1_path = std::env::temp_dir().join(format!("af-gh-issue-p1-{}", new_uuid()));
        let p2_path = std::env::temp_dir().join(format!("af-gh-issue-p2-{}", new_uuid()));
        fs::create_dir_all(&p1_path).expect("p1 dir");
        fs::create_dir_all(&p2_path).expect("p2 dir");
        let p1_str = p1_path.to_string_lossy().into_owned();
        let p2_str = p2_path.to_string_lossy().into_owned();

        let (p1, _) = db
            .create_project(&json!({ "id": "p1", "path": p1_str, "kind": "github", "name": "p1" }))
            .expect("create p1");
        let (p2, _) = db
            .create_project(&json!({ "id": "p2", "path": p2_str, "kind": "github", "name": "p2" }))
            .expect("create p2");
        db.upsert_github_issue(
            &p1.id,
            &json!({
                "number": 42,
                "title": "Linked issue",
                "state": "open",
                "url": "https://github.com/acme/demo/issues/42"
            }),
        )
        .expect("insert issue");

        let issue_ref = json!({
            "number": 42,
            "url": "https://github.com/acme/demo/issues/42"
        });
        let (s_active, _) = db
            .create_session(
                &json!({ "projectId": p1.id, "cwd": p1_str, "issue": issue_ref }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("create active session");
        let (s_archived, _) = db
            .create_session(
                &json!({ "projectId": p1.id, "cwd": p1_str, "issue": issue_ref }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("create archived session");
        db.set_session_archived(&s_archived.id, true)
            .expect("archive session");
        let (s_status_archived, _) = db
            .create_session(
                &json!({ "projectId": p1.id, "cwd": p1_str, "issue": issue_ref }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("create status-archived session");
        let (s_deleted, _) = db
            .create_session(
                &json!({ "projectId": p1.id, "cwd": p1_str, "issue": issue_ref }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("create deleted session");
        let (s_corrupt, _) = db
            .create_session(
                &json!({ "projectId": p1.id, "cwd": p1_str, "issue": issue_ref }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("create corrupt-issue session");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'archived' WHERE id = ?1",
                params![s_status_archived.id],
            )?;
            conn.execute(
                "UPDATE sessions SET deleted_at = 1767225600000 WHERE id = ?1",
                params![s_deleted.id],
            )?;
            conn.execute(
                "UPDATE sessions SET issue = '{not-json' WHERE id = ?1",
                params![s_corrupt.id],
            )?;
            Ok(())
        })
        .expect("update test sessions");
        let (_s_other_project, _) = db
            .create_session(
                &json!({ "projectId": p2.id, "cwd": p2_str, "issue": issue_ref }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("create other project session");

        let expected = json!([s_active.id]);
        let listed = db.list_github_issues(&p1.id).expect("list issues");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["sessionIds"], expected);
        let detail = db.get_github_issue(&p1.id, 42).expect("get issue");
        assert_eq!(detail["sessionIds"], expected);

        let _ = fs::remove_dir_all(&p1_path);
        let _ = fs::remove_dir_all(&p2_path);
    }

    #[test]
    fn upsert_github_prs_saves_pr_without_advancing_issue_sync_timestamp() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let p_path = std::env::temp_dir().join(format!("af-gh-pr-upsert-{}", new_uuid()));
        fs::create_dir_all(&p_path).expect("project dir");
        let (proj, _) = db
            .create_project(&json!({
                "id": "p-sync",
                "path": p_path.to_string_lossy().into_owned(),
                "kind": "github",
                "name": "p-sync"
            }))
            .expect("create project");
        db.sync_github_cache(
            &proj.id,
            &[json!({
                "number": 7,
                "title": "Existing issue",
                "state": "open",
                "url": "https://github.com/acme/demo/issues/7"
            })],
            &[],
        )
        .expect("initial sync");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE github_sync_state SET last_sync_at = '2026-01-01T00:00:00Z' WHERE project_id = ?1",
                params![proj.id],
            )?;
            Ok(())
        })
        .expect("age last sync");
        let before = db
            .get_github_sync_status(&proj.id)
            .expect("sync status")
            .expect("present");
        let before_sync_at = before["lastSyncAt"]
            .as_str()
            .expect("lastSyncAt")
            .to_string();

        db.upsert_github_prs(
            &proj.id,
            &[json!({
                "number": 19,
                "title": "Opened PR",
                "state": "open",
                "url": "https://github.com/acme/demo/pull/19",
                "headBranch": "feat/opened-pr",
                "baseBranch": "main",
                "headSha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "sessionId": "sess-19",
                "createdAt": "2026-01-02T00:00:00Z"
            })],
        )
        .expect("upsert pr");
        db.upsert_github_prs(
            &proj.id,
            &[json!({
                "number": 19,
                "title": "Opened PR updated",
                "state": "open",
                "url": "https://github.com/acme/demo/pull/19",
                "headBranch": "feat/opened-pr",
                "baseBranch": "main",
                "sessionId": "",
                "createdAt": "",
                "updatedAt": ""
            })],
        )
        .expect("re-upsert pr");

        let prs = db.list_github_prs(&proj.id).expect("list prs");
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0]["number"], json!(19));
        assert_eq!(prs[0]["title"], json!("Opened PR updated"));
        assert_eq!(prs[0]["sessionId"], json!("sess-19"));
        assert_eq!(prs[0]["createdAt"], json!("2026-01-02T00:00:00Z"));
        assert!(!prs[0]["updatedAt"].as_str().unwrap_or("").is_empty());
        let after = db
            .get_github_sync_status(&proj.id)
            .expect("sync status after")
            .expect("present after");
        assert_eq!(after["lastSyncAt"].as_str(), Some(before_sync_at.as_str()));

        let _ = fs::remove_dir_all(&p_path);
    }

    #[test]
    fn list_github_issues_excludes_mismatched_repo_and_host_sessions() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let p_path = std::env::temp_dir().join(format!("af-gh-issue-repo-{}", new_uuid()));
        fs::create_dir_all(&p_path).expect("p dir");
        let p_str = p_path.to_string_lossy().into_owned();
        let (proj, _) = db
            .create_project(
                &json!({ "id": "p-repo", "path": p_str, "kind": "github", "name": "p-repo" }),
            )
            .expect("create project");
        db.upsert_github_issue(
            &proj.id,
            &json!({
                "number": 42,
                "title": "Acme issue",
                "state": "open",
                "url": "https://github.com/acme/demo/issues/42"
            }),
        )
        .expect("insert issue");

        let (s_match, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "url": "https://github.com/acme/demo/issues/42" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("matching session");
        let (s_legacy, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42 }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("legacy session");
        let _s_other_url = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "url": "https://github.com/other/repo/issues/42" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("other repo url session");
        let _s_other_repo_field = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "repository": "other/repo" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("other repository field session");
        let _s_other_html_url = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "htmlUrl": "https://github.com/other/repo/issues/42" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("other htmlUrl session");
        let _s_other_host = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "url": "https://git.enterprise.example/acme/demo/issues/42" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("other host session");
        let _s_bad_repo = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "repository": "not-a-slug" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("bad repo session");
        let _s_host_only_mismatch = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "host": "git.enterprise.example" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("host-only mismatch session");
        let (s_host_only_match, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "cwd": p_str,
                    "issue": { "number": 42, "host": "github.com" }
                }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("host-only match session");

        let listed = db.list_github_issues(&proj.id).expect("list issues");
        assert_eq!(listed.len(), 1);
        let ids: BTreeSet<String> = listed[0]["sessionIds"]
            .as_array()
            .expect("sessionIds array")
            .iter()
            .map(|v| v.as_str().expect("sid str").to_string())
            .collect();
        let expected: BTreeSet<String> = [s_match.id, s_legacy.id, s_host_only_match.id]
            .into_iter()
            .collect();
        assert_eq!(ids, expected);

        let _ = fs::remove_dir_all(&p_path);
    }

    #[test]
    fn upsert_github_prs_does_not_regress_merged_pr_to_open() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let p_path = std::env::temp_dir().join(format!("af-gh-pr-merge-guard-{}", new_uuid()));
        fs::create_dir_all(&p_path).expect("project dir");
        let (proj, _) = db
            .create_project(&json!({
                "id": "p-merge",
                "path": p_path.to_string_lossy().into_owned(),
                "kind": "github",
                "name": "p-merge"
            }))
            .expect("create project");
        db.upsert_github_prs(
            &proj.id,
            &[json!({
                "number": 55,
                "title": "PR to merge",
                "state": "closed",
                "url": "https://github.com/acme/demo/pull/55",
                "headBranch": "feat/merge-me",
                "baseBranch": "main",
                "closedAt": "2026-12-26T09:59:00Z"
            })],
        )
        .expect("seed pr with closedAt");
        let merged = db.mark_github_pr_merged(&proj.id, 55).expect("mark merged");
        assert_eq!(merged["state"], json!("merged"));
        let merged_at = merged["mergedAt"].as_str().expect("mergedAt").to_string();
        let merged_closed_at = merged["closedAt"].as_str().expect("closedAt").to_string();
        let merged_updated_at = merged["updatedAt"].as_str().expect("updatedAt").to_string();

        db.upsert_github_prs(
            &proj.id,
            &[json!({
                "number": 55,
                "title": "PR to merge",
                "state": "open",
                "url": "https://github.com/acme/demo/pull/55",
                "headBranch": "feat/merge-me",
                "baseBranch": "main",
                "updatedAt": "2020-01-01T00:00:00Z",
                "mergedAt": Value::Null,
                "closedAt": Value::Null,
                "sessionId": "sess-55"
            })],
        )
        .expect("stale open null mergedAt upsert");

        let prs = db.list_github_prs(&proj.id).expect("list prs after a");
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0]["state"], json!("merged"));
        assert_eq!(prs[0]["mergedAt"].as_str(), Some(merged_at.as_str()));
        assert_eq!(prs[0]["closedAt"].as_str(), Some(merged_closed_at.as_str()));
        assert_eq!(
            prs[0]["updatedAt"].as_str(),
            Some(merged_updated_at.as_str())
        );
        assert_eq!(prs[0]["sessionId"], json!("sess-55"));

        db.upsert_github_prs(
            &proj.id,
            &[json!({
                "number": 55,
                "title": "PR to merge",
                "state": "open",
                "url": "https://github.com/acme/demo/pull/55",
                "headBranch": "feat/merge-me",
                "baseBranch": "main",
                "updatedAt": "2099-01-01T00:00:00Z",
                "mergedAt": "2026-01-01T00:00:00Z",
                "closedAt": Value::Null
            })],
        )
        .expect("stale open with old mergedAt upsert");

        let prs_b = db.list_github_prs(&proj.id).expect("list prs after b");
        assert_eq!(prs_b.len(), 1);
        assert_eq!(prs_b[0]["state"], json!("merged"));
        assert_eq!(prs_b[0]["mergedAt"].as_str(), Some(merged_at.as_str()));
        assert_eq!(
            prs_b[0]["closedAt"].as_str(),
            Some(merged_closed_at.as_str())
        );
        assert_eq!(
            prs_b[0]["updatedAt"].as_str(),
            Some(merged_updated_at.as_str())
        );
        assert_eq!(prs_b[0]["sessionId"], json!("sess-55"));

        let _ = fs::remove_dir_all(&p_path);
    }

    #[test]
    fn update_project_validates_default_provider_model_and_effort() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir()))
            .expect("open in-memory db");
        let (project, _) = db
            .create_project(&json!({ "path": "/tmp/proj-defaults-test", "name": "Defaults" }))
            .expect("create project");
        let valid_provider = af_protocol::providers::ProviderId::ALL[0].id();

        let updated = db
            .update_project(
                &project.id,
                &json!({
                    "defaultProvider": valid_provider,
                    "defaultModel": "  model-v1  ",
                    "defaultEffort": "HIGH"
                }),
            )
            .expect("valid project defaults");
        assert_eq!(updated.default_provider.as_deref(), Some(valid_provider));
        assert_eq!(updated.default_model.as_deref(), Some("model-v1"));
        assert_eq!(updated.default_effort.as_deref(), Some("high"));

        let long_model = "m".repeat(201);
        let multibyte_ok = "가".repeat(67);
        let multibyte_200 = "가".repeat(200);
        let multibyte_201 = "가".repeat(201);
        for ok_model in [multibyte_ok.as_str(), multibyte_200.as_str()] {
            let mb_updated = db
                .update_project(&project.id, &json!({ "defaultModel": ok_model }))
                .expect("multibyte model <= 200 chars must succeed");
            assert_eq!(mb_updated.default_model.as_deref(), Some(ok_model));
        }
        db.update_project(&project.id, &json!({ "defaultModel": "  model-v1  " }))
            .expect("restore model-v1");
        for (patch, expected_code) in [
            (
                json!({ "defaultProvider": "unknown-xyz" }),
                "unknown_provider",
            ),
            (json!({ "defaultProvider": 123 }), "unknown_provider"),
            (json!({ "defaultModel": "" }), "invalid_default_model"),
            (json!({ "defaultModel": "   " }), "invalid_default_model"),
            (
                json!({ "defaultModel": "bad\nmodel" }),
                "invalid_default_model",
            ),
            (
                json!({ "defaultModel": long_model }),
                "invalid_default_model",
            ),
            (
                json!({ "defaultModel": multibyte_201 }),
                "invalid_default_model",
            ),
            (json!({ "defaultModel": 42 }), "invalid_default_model"),
            (
                json!({ "defaultEffort": "ultra" }),
                "invalid_default_effort",
            ),
            (json!({ "defaultEffort": "" }), "invalid_default_effort"),
            (json!({ "defaultEffort": true }), "invalid_default_effort"),
        ] {
            let err = db
                .update_project(&project.id, &patch)
                .expect_err("invalid patch must fail");
            assert!(
                matches!(err, DbError::InvalidInput { code, .. } if code == expected_code),
                "{patch} -> {err:?}"
            );
        }

        let preserved = db.get_project(&project.id).expect("reload project");
        assert_eq!(preserved.default_provider.as_deref(), Some(valid_provider));
        assert_eq!(preserved.default_model.as_deref(), Some("model-v1"));
        assert_eq!(preserved.default_effort.as_deref(), Some("high"));

        let cleared = db
            .update_project(
                &project.id,
                &json!({
                    "defaultProvider": Value::Null,
                    "defaultModel": Value::Null,
                    "defaultEffort": Value::Null
                }),
            )
            .expect("null clears project defaults");
        assert_eq!(cleared.default_provider, None);
        assert_eq!(cleared.default_model, None);
        assert_eq!(cleared.default_effort, None);
    }

    #[test]
    fn project_mode_migration_validation_and_persistence() {
        let dir = std::env::temp_dir().join(format!("af-project-mode-db-{}", new_uuid()));
        let git_dir = dir.join("git-repo");
        let gen_dir = dir.join("gen-notes");
        let mix_dir = dir.join("mix-repo");
        fs::create_dir_all(git_dir.join(".git")).unwrap();
        fs::create_dir_all(&gen_dir).unwrap();
        fs::create_dir_all(mix_dir.join("src")).unwrap();
        let outside_dir = dir.join("outside");
        fs::create_dir_all(&outside_dir).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_dir, mix_dir.join("escape")).unwrap();

        let mig_dir = crate::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&mig_dir)).unwrap();

        let (git_proj, _) = db
            .create_project(&json!({ "id": "p-git", "name": "Git", "path": git_dir }))
            .unwrap();
        assert_eq!(git_proj.project_mode, crate::models::ProjectMode::Coding);
        assert_eq!(git_proj.code_scope_globs, None);

        let (gen_proj, _) = db
            .create_project(&json!({ "id": "p-gen", "name": "Gen", "path": gen_dir }))
            .unwrap();
        assert_eq!(gen_proj.project_mode, crate::models::ProjectMode::General);
        assert_eq!(gen_proj.code_scope_globs, None);

        let updated = db
            .update_project(
                &gen_proj.id,
                &json!({ "projectMode": "mixed", "codeScopeGlobs": ["./src/**"] }),
            )
            .unwrap();
        assert_eq!(updated.project_mode, crate::models::ProjectMode::Mixed);
        assert_eq!(
            updated.code_scope_globs.as_deref(),
            Some(&["src/**".to_string()][..])
        );

        let preserved = db
            .update_project(&gen_proj.id, &json!({ "name": "Renamed" }))
            .unwrap();
        assert_eq!(preserved.project_mode, crate::models::ProjectMode::Mixed);
        assert_eq!(
            preserved.code_scope_globs.as_deref(),
            Some(&["src/**".to_string()][..])
        );

        let refreshed = db.refresh_project_git(&gen_proj.id).unwrap();
        assert_eq!(refreshed.project_mode, crate::models::ProjectMode::Mixed);

        for bad in [
            json!({ "projectMode": "unknown" }),
            json!({ "projectMode": null }),
            json!({ "projectMode": "coding", "codeScopeGlobs": ["src/**"] }),
            json!({ "projectMode": "general", "codeScopeGlobs": ["src/**"] }),
            json!({ "projectMode": "mixed", "codeScopeGlobs": [] }),
            json!({ "projectMode": "mixed", "codeScopeGlobs": ["/abs/**"] }),
            json!({ "projectMode": "mixed", "codeScopeGlobs": ["../outside/**"] }),
            json!({ "projectMode": "mixed", "codeScopeGlobs": [""] }),
        ] {
            let err = db
                .update_project(&git_proj.id, &bad)
                .expect_err("bad patch must fail");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_request",
                        ..
                    }
                ),
                "{bad} -> {err:?}"
            );
        }

        #[cfg(unix)]
        {
            let (mix_proj, _) = db
                .create_project(&json!({
                    "id": "p-mix-valid",
                    "name": "MixValid",
                    "path": mix_dir,
                    "projectMode": "mixed",
                    "codeScopeGlobs": ["src/**"]
                }))
                .expect("valid mixed project must succeed");
            let err = db
                .update_project(
                    &mix_proj.id,
                    &json!({ "projectMode": "mixed", "codeScopeGlobs": ["escape/**"] }),
                )
                .expect_err("symlink escape patch must fail");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_request",
                        ..
                    }
                ),
                "{err:?}"
            );
            let esc_dir = dir.join("mix-esc-repo");
            fs::create_dir_all(esc_dir.join("src")).unwrap();
            std::os::unix::fs::symlink(&outside_dir, esc_dir.join("escape")).unwrap();
            let esc_err = db
                .create_project(&json!({
                    "id": "p-mix-esc",
                    "name": "MixEsc",
                    "path": esc_dir,
                    "projectMode": "mixed",
                    "codeScopeGlobs": ["escape/**"]
                }))
                .expect_err("symlink escape must fail");
            assert!(matches!(
                esc_err,
                DbError::InvalidInput {
                    code: "invalid_request",
                    ..
                }
            ));
        }

        assert!(crate::models::glob_matches_relative_path(
            "src/**", "src/a.rs"
        ));
        assert!(crate::models::glob_matches_relative_path(
            "src/**",
            "src/sub/b.rs"
        ));
        assert!(!crate::models::glob_matches_relative_path(
            "src/**",
            "src2/a.rs"
        ));
        assert!(!crate::models::glob_matches_relative_path(
            "src/**",
            "docs/a.md"
        ));
        assert!(crate::models::normalize_code_scope_glob("src/[a-z].rs").is_err());
        assert!(crate::models::normalize_code_scope_glob("src/a].rs").is_err());
        let too_long = "a".repeat(crate::models::MAX_CODE_SCOPE_GLOB_LEN + 1);
        assert!(crate::models::normalize_code_scope_glob(&too_long).is_err());
        let too_many: Vec<String> = (0..=crate::models::MAX_CODE_SCOPE_GLOBS)
            .map(|i| format!("src/d{i}/**"))
            .collect();
        assert!(crate::models::validate_code_scope_globs(&too_many, None).is_err());
        let missing_root = dir.join("does-not-exist-root");
        assert!(
            crate::models::validate_code_scope_globs(&["src/**".to_string()], Some(&missing_root))
                .is_err()
        );
        let deep_pattern = vec!["**"; 24].join("/");
        let deep_path = format!("{}/end.txt", vec!["a"; 24].join("/"));
        assert!(
            !crate::models::glob_matches_relative_path(
                &deep_pattern,
                &deep_path.replace("end.txt", "")
            ) || crate::models::glob_matches_relative_path(&deep_pattern, &deep_path)
        );
        assert!(!crate::models::glob_matches_relative_path(
            &format!("{deep_pattern}/never.rs"),
            &deep_path
        ));

        let legacy_path = dir.join("legacy.db");
        let seed_db = DeskDb::open(&legacy_path, Some(&mig_dir)).unwrap();
        seed_db
            .with_conn(|conn| {
                conn.execute_batch(
                    "ALTER TABLE projects DROP COLUMN project_mode;
                     ALTER TABLE projects DROP COLUMN code_scope_globs;
                     DELETE FROM __drizzle_migrations WHERE name = '20261229000000_project_mode';
                     INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
                     VALUES ('leg-git', 'local', 'LG', 'lg', '/tmp/lg', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-06-01T00:00:00Z');
                     INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
                     VALUES ('leg-gen', 'local', 'LGen', 'lgen', '/tmp/lgen', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL);",
                )?;
                Ok(())
            })
            .unwrap();
        drop(seed_db);

        let upgraded = DeskDb::open(&legacy_path, Some(&mig_dir)).unwrap();
        assert_eq!(
            upgraded.get_project("leg-git").unwrap().project_mode,
            crate::models::ProjectMode::Coding
        );
        assert_eq!(
            upgraded.get_project("leg-gen").unwrap().project_mode,
            crate::models::ProjectMode::General
        );
        upgraded
            .update_project("leg-gen", &json!({ "projectMode": "coding" }))
            .unwrap();
        drop(upgraded);
        let reopened = DeskDb::open(&legacy_path, Some(&mig_dir)).unwrap();
        assert_eq!(
            reopened.get_project("leg-gen").unwrap().project_mode,
            crate::models::ProjectMode::Coding
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn create_project_retries_on_concurrent_snapshot_change_and_fails_closed() {
        let dir = std::env::temp_dir().join(format!("af-project-race-db-{}", new_uuid()));
        let real_dir = dir.join("real");
        let sym_dir = dir.join("sym");
        let target_dir = dir.join("target");
        fs::create_dir_all(&real_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();
        std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();

        let mig_dir = crate::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&mig_dir)).unwrap();

        let mut retry_hooks = 0usize;
        let (proj, created) = db
            .create_project_inner(
                &json!({ "id": "p-sym", "name": "Sym", "path": sym_dir }),
                || {
                    retry_hooks += 1;
                    if retry_hooks == 1 {
                        let (_, inserted) = db
                            .create_project(&json!({
                                "id": "p-real",
                                "name": "Real",
                                "path": real_dir,
                            }))
                            .expect("concurrent real path insert must succeed");
                        assert!(inserted);
                    }
                },
            )
            .expect("retry after snapshot change must deduplicate symlink project");
        assert!(!created);
        assert_eq!(proj.id, "p-real");
        assert_eq!(retry_hooks, 2);
        let row_count: i64 = db
            .with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))
                    .map_err(DbError::from)
            })
            .unwrap();
        assert_eq!(row_count, 1);

        let mut exhaust_hooks = 0usize;
        let err = db
            .create_project_inner(
                &json!({ "id": "p-target", "name": "Target", "path": target_dir }),
                || {
                    exhaust_hooks += 1;
                    let race_dir = dir.join(format!("race-{exhaust_hooks}"));
                    fs::create_dir_all(&race_dir).unwrap();
                    db.create_project(&json!({
                        "id": format!("p-race-{exhaust_hooks}"),
                        "name": format!("Race{exhaust_hooks}"),
                        "path": race_dir,
                    }))
                    .expect("concurrent unrelated insert must succeed");
                },
            )
            .expect_err("exhausted retries must fail closed");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "project_path_changed",
                ..
            }
        ));
        assert_eq!(exhaust_hooks, MAX_CREATE_PROJECT_ATTEMPTS);
        assert!(db.get_project("p-target").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_rollback_reconcile_preserves_auto_retry_on_unrelated_legacy_settings_write() {
        for (label, mode) in [
            ("notify", crate::settings::LimitResumeMode::Notify),
            ("manual", crate::settings::LimitResumeMode::Manual),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "af-legacy-rollback-unrelated-{label}-{}",
                new_uuid()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            fs::write(
                dir.join("settings.json"),
                json!({
                    "version": 1,
                    "theme": "dark",
                    "sessions": {
                        "autoRetry": true,
                        "limitResumeMode": mode.as_str()
                    }
                })
                .to_string(),
            )
            .expect("seed settings");
            let db_path = dir.join("agentflow.db");
            let mig_dir = crate::test_support::migrations_dir();
            let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
            db.ensure_limit_resume_install_origin(
                crate::settings::LimitResumeInstallOrigin::VerifiedExistingInstall,
            )
            .expect("seed origin");

            let rollback = db
                .execute_legacy_server_rollback(&dir)
                .expect("execute legacy rollback");
            assert!(!rollback.record.combined_legacy_auto_retry);
            assert!(rollback.record.pre_rollback_auto_retry);
            assert_eq!(rollback.record.pre_rollback_limit_resume_mode, mode);

            let legacy_unrelated = json!({
                "version": 1,
                "theme": "light",
                "sessions": {
                    "autoRetry": false
                }
            });
            db.with_conn(|conn| {
                af_desk_db_base::write::persist_settings_on_conn(conn, &dir, &legacy_unrelated)
            })
            .expect("simulate unrelated legacy setting write");

            let reconciled = db
                .reconcile_after_legacy_rollback(&dir)
                .expect("reconcile after legacy rollback");
            assert!(matches!(
                reconciled,
                crate::settings::LegacyRollbackReconcileReport::Reconciled {
                    outcome: crate::settings::LegacyRollbackReconcileOutcome::AppliedVerifiedLegacyChanges,
                    auto_retry: true,
                    limit_resume_mode,
                    ..
                } if limit_resume_mode == mode
            ));
            let disk: Value = serde_json::from_slice(
                &fs::read(dir.join("settings.json")).expect("read reconciled settings"),
            )
            .expect("parse reconciled settings");
            assert_eq!(disk["theme"], json!("light"));
            assert_eq!(disk["sessions"]["autoRetry"], json!(true));
            assert_eq!(disk["sessions"]["limitResumeMode"], json!(mode.as_str()));

            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn offline_legacy_rollback_plan_applies_to_restored_legacy_schema_without_altering_schema() {
        let dir = std::env::temp_dir().join(format!("af-offline-rollback-plan-{}", new_uuid()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let live_db_path = dir.join("live.db");
        let restored_db_path = dir.join("agentflow.db");
        let mig_dir = crate::test_support::migrations_dir();

        let live = DeskDb::open(&live_db_path, Some(&mig_dir)).expect("open live db");
        live.ensure_limit_resume_install_origin(
            crate::settings::LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("seed new install origin");
        let pre_rollback_settings = json!({
            "version": 1,
            "sessions": {
                "autoRetry": true,
                "limitResumeMode": "notify"
            }
        })
        .to_string();
        fs::write(dir.join("settings.json"), &pre_rollback_settings).expect("seed settings");
        live.close().expect("close live db");
        drop(live);

        let plan = inspect_legacy_server_rollback_offline(&live_db_path, &dir)
            .expect("inspect live rollback plan");
        assert_eq!(
            plan.origin,
            crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_NEW
        );
        assert!(plan.pre_rollback_auto_retry);
        assert_eq!(
            plan.pre_rollback_limit_resume_mode,
            crate::settings::LimitResumeMode::Notify
        );
        assert!(!plan.combined_legacy_auto_retry);

        let restored = Connection::open(&restored_db_path).expect("create legacy restored db");
        restored
            .execute_batch(
                "CREATE TABLE desk_flags (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE events (seq INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, type TEXT NOT NULL, payload TEXT NOT NULL, ts TEXT NOT NULL);
                 CREATE TABLE session_limit_resumes (
                     session_id TEXT PRIMARY KEY NOT NULL,
                     failed_turn_id TEXT NOT NULL,
                     resume_at TEXT,
                     reason TEXT,
                     estop_epoch INTEGER NOT NULL,
                     provider TEXT NOT NULL,
                     model TEXT,
                     account_id TEXT,
                     resolved_account_id TEXT,
                     auth_generation INTEGER,
                     provenance TEXT NOT NULL,
                     turn_wake TEXT,
                     CHECK ((resume_at IS NULL) <> (reason IS NULL))
                 );
                 INSERT INTO session_limit_resumes (
                     session_id, failed_turn_id, resume_at, reason, estop_epoch,
                     provider, model, account_id, resolved_account_id, auth_generation, provenance, turn_wake
                 ) VALUES (
                     'sess-1', 'turn-1', '2027-01-01T00:00:00Z', NULL, 0,
                     'claude', 'sonnet', NULL, NULL, NULL, '{}', NULL
                 );",
            )
            .expect("seed legacy schema");
        let schema_before: Vec<String> = restored
            .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .expect("prepare schema")
            .query_map([], |row| row.get(0))
            .expect("query schema")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect schema");
        drop(restored);

        let report = execute_legacy_server_rollback_offline(&restored_db_path, &dir, Some(&plan))
            .expect("apply rollback plan to restored legacy db");
        assert_eq!(report.closed_unconsented_exec_resumes, 1);
        assert!(!report.record.combined_legacy_auto_retry);
        assert_eq!(
            report.record.origin,
            crate::settings::LIMIT_RESUME_INSTALL_ORIGIN_NEW
        );

        let verified = verify_legacy_server_rollback_offline(&restored_db_path, &dir)
            .expect("verify restored legacy rollback");
        assert_eq!(verified, report.record);

        let replay = execute_legacy_server_rollback_offline(&restored_db_path, &dir, Some(&plan))
            .expect("idempotent re-apply must succeed");
        assert_eq!(replay.record, report.record);
        assert_eq!(replay.closed_unconsented_exec_resumes, 0);

        let verified_backup_path = dir.join("verified-legacy.db");
        fs::copy(&restored_db_path, &verified_backup_path).expect("snapshot verified backup");
        fs::write(dir.join("settings.json"), &pre_rollback_settings)
            .expect("simulate new release settings conversion");
        let max_seq_before: i64 = Connection::open(&restored_db_path)
            .expect("open old server backup")
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
                row.get(0)
            })
            .expect("read max event seq");
        assert_eq!(max_seq_before, report.record.baseline_events_max_seq);
        assert!(verify_legacy_server_rollback_offline(&restored_db_path, &dir).is_err());
        assert!(execute_legacy_server_rollback_offline(&restored_db_path, &dir, None).is_err());

        let bad_backup_path = dir.join("bad-legacy.db");
        fs::copy(&verified_backup_path, &bad_backup_path).expect("copy bad backup");
        let bad_conn = Connection::open(&bad_backup_path).expect("open bad backup");
        bad_conn
            .execute(
                "UPDATE desk_flags SET value = '999' WHERE key = ?1",
                [crate::settings::LIMIT_RESUME_SETTINGS_GENERATION_KEY],
            )
            .expect("tamper settings generation");
        drop(bad_conn);
        assert!(
            execute_legacy_server_rollback_offline(&bad_backup_path, &dir, Some(&plan)).is_err()
        );

        let next = execute_legacy_server_rollback_offline(&restored_db_path, &dir, Some(&plan))
            .expect("prepare verified backup after settings conversion without extra events");
        assert!(next.record.baseline_events_max_seq > report.record.baseline_events_max_seq);
        assert!(!next.record.combined_legacy_auto_retry);
        assert_eq!(next.closed_unconsented_exec_resumes, 0);
        assert_eq!(
            verify_legacy_server_rollback_offline(&restored_db_path, &dir).unwrap(),
            next.record
        );
        let next_replay =
            execute_legacy_server_rollback_offline(&restored_db_path, &dir, Some(&plan))
                .expect("idempotent re-apply after settings conversion must succeed");
        assert_eq!(next_replay.record, next.record);
        assert_eq!(next_replay.closed_unconsented_exec_resumes, 0);

        let pruned = Connection::open(&restored_db_path).expect("open db for retention prune");
        pruned
            .execute(
                "DELETE FROM events WHERE seq <= ?1",
                [next.record.baseline_events_max_seq],
            )
            .expect("prune expired baseline settings.updated event");
        drop(pruned);
        assert!(verify_legacy_server_rollback_offline(&restored_db_path, &dir).is_err());
        assert!(execute_legacy_server_rollback_offline(&restored_db_path, &dir, None).is_err());
        let after_prune =
            execute_legacy_server_rollback_offline(&restored_db_path, &dir, Some(&plan))
                .expect("prepare legacy backup whose baseline settings.updated was pruned");
        assert!(after_prune.record.baseline_events_max_seq > next.record.baseline_events_max_seq);
        assert!(!after_prune.record.combined_legacy_auto_retry);
        assert_eq!(after_prune.closed_unconsented_exec_resumes, 0);
        assert_eq!(
            verify_legacy_server_rollback_offline(&restored_db_path, &dir).unwrap(),
            after_prune.record
        );

        let check = Connection::open(&restored_db_path).expect("reopen restored db");
        let schema_after: Vec<String> = check
            .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .expect("prepare schema after")
            .query_map([], |row| row.get(0))
            .expect("query schema after")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect schema after");
        assert_eq!(schema_before, schema_after);
        let (resume_at, reason): (Option<String>, Option<String>) = check
            .query_row(
                "SELECT resume_at, reason FROM session_limit_resumes WHERE session_id = 'sess-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("read closed legacy resume row");
        assert_eq!(resume_at, None);
        assert_eq!(reason.as_deref(), Some("setting_off"));
        drop(check);

        let _ = fs::remove_dir_all(&dir);
    }
}
