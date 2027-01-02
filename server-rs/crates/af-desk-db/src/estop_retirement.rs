use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use af_desk_db_core::{
    DbError, estop_epoch_on_conn, now_iso, now_millis, set_policy_flag_on_tx, with_write_tx,
};
use af_desk_db_delivery::factory::{
    FactoryTuningPatch, normalize_factory_autonomy_mode, set_project_factory_mode_on_tx,
};
use af_desk_db_sessions::pm_swarm::work::PAUSED_BY_USER;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};

use crate::post_merge_watch::LimitsWriter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveExecutionFence {
    pub estop_active: bool,
    pub execution_generation: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyEstopRetirement {
    pub was_active: bool,
    pub unlocked_rooms: usize,
    pub execution_generation: i64,
}

pub fn next_restored_execution_generation(live: i64, backup: i64) -> i64 {
    live.max(backup).max(0).saturating_add(1)
}

pub fn is_legacy_estop_value(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "on"
    )
}

pub fn is_legacy_estop_active_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.as_deref().is_some_and(is_legacy_estop_value))
}

pub fn disable_automations_in_settings_file(data_dir: &Path) -> Result<(), DbError> {
    let path = data_dir.join("settings.json");
    let mut settings: Value = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(err) if err.kind() == ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err.into()),
    };
    let Some(root) = settings.as_object_mut() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings",
            message: "settings.json must hold a JSON object".to_string(),
        });
    };
    let automations = root.entry("automations").or_insert_with(|| json!({}));
    match automations.as_object_mut() {
        Some(map) => {
            map.insert("enabled".to_string(), Value::Bool(false));
        }
        None => *automations = json!({ "enabled": false }),
    }
    crate::write::write_atomic_json_file(&path, &settings, true)
}

pub fn retire_legacy_estop_on_boot(
    conn: &Connection,
    data_dir: &Path,
) -> Result<LegacyEstopRetirement, DbError> {
    let was_active = is_legacy_estop_active_on_conn(conn)?;
    if was_active {
        disable_automations_in_settings_file(data_dir)?;
    }
    with_write_tx(conn, |tx| {
        let current = estop_epoch_on_conn(tx)?;
        let generation = if was_active {
            next_restored_execution_generation(current, current)
        } else {
            current
        };
        retire_on_tx(tx, was_active, current, generation)
    })
}

pub fn retire_legacy_estop_in_staged_db(
    staged_db_path: &Path,
    live: LiveExecutionFence,
) -> Result<LegacyEstopRetirement, DbError> {
    let conn = Connection::open_with_flags(
        staged_db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA wal_checkpoint(TRUNCATE);
         PRAGMA journal_mode = DELETE;",
    )?;
    let was_active = live.estop_active || is_legacy_estop_active_on_conn(&conn)?;
    with_write_tx(&conn, |tx| {
        let current = estop_epoch_on_conn(tx)?;
        let generation = next_restored_execution_generation(live.execution_generation, current);
        retire_on_tx(tx, was_active, current, generation)
    })
}

fn retire_on_tx(
    tx: &Connection,
    was_active: bool,
    current_generation: i64,
    generation: i64,
) -> Result<LegacyEstopRetirement, DbError> {
    let now = now_millis();
    if generation != current_generation {
        set_policy_flag_on_tx(tx, "estop_epoch", &generation.to_string(), now)?;
    }
    if was_active {
        expire_legacy_stopped_work_on_tx(tx, now)?;
        tx.execute("DELETE FROM desk_flags WHERE key = 'estop'", [])?;
    }
    Ok(LegacyEstopRetirement {
        was_active,
        unlocked_rooms: crate::rooms::unlock_estopped_rooms_on_tx(tx, now)?,
        execution_generation: generation,
    })
}

fn expire_legacy_stopped_work_on_tx(tx: &Connection, now: i64) -> Result<(), DbError> {
    let now_rfc = now_iso();
    af_desk_db_bots::write_bots::stop_all_work_for_estop_on_tx(
        tx,
        &crate::bots_deps(None),
        now,
        &now_rfc,
    )?;
    crate::restart_continue::close_queued_recovery_turns_on_conn(tx)?;
    tx.execute(
        "UPDATE bots SET state = 'paused', updated_at = ?1 WHERE state IN ('active', 'estopped')",
        [now],
    )?;
    tx.execute(
        "UPDATE automation_schedules SET enabled_override = NULL, updated_at = ?1 \
         WHERE enabled_override <> 0",
        [&now_rfc],
    )?;
    lower_factory_projects_to_assisted_on_tx(tx, now, &now_rfc)?;
    tx.execute(
        "UPDATE workflow_handoffs SET state = 'expired', updated_at = ?1 \
         WHERE state IN ('queued', 'dispatched')",
        [now],
    )?;
    tx.execute(
        "UPDATE workflow_runs SET status = 'NEEDS_YOU', state_seq = state_seq + 1, \
         updated_at = ?1 WHERE status = 'WAITING_HANDOFF'",
        [now],
    )?;
    close_waiting_swarm_slices_on_tx(tx, &now_rfc)
}

fn lower_factory_projects_to_assisted_on_tx(
    tx: &Connection,
    now: i64,
    now_rfc: &str,
) -> Result<(), DbError> {
    let projects: Vec<(String, String, bool)> = tx
        .prepare("SELECT id, autonomy_mode, archived_at IS NOT NULL FROM projects ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (project_id, mode, archived) in projects {
        if !matches!(
            normalize_factory_autonomy_mode(&mode),
            Some("software_factory" | "dark_factory")
        ) {
            continue;
        }
        if archived {
            tx.execute(
                "UPDATE projects SET autonomy_mode = 'assisted', updated_at = ?1 WHERE id = ?2",
                params![now_rfc, project_id],
            )?;
        } else {
            set_project_factory_mode_on_tx(
                tx,
                &project_id,
                "assisted",
                None,
                FactoryTuningPatch::default(),
                now,
                LimitsWriter {
                    is_owner: false,
                    watch_unavailable: None,
                },
            )?;
        }
    }
    Ok(())
}

fn close_waiting_swarm_slices_on_tx(tx: &Connection, now: &str) -> Result<(), DbError> {
    tx.execute(
        "UPDATE pm_swarm_slices SET state = 'withdrawn', updated_at = ?1 \
         WHERE state = 'approved' AND parent_session_id IS NULL",
        [now],
    )?;
    tx.execute(
        "UPDATE pm_swarm_slices SET stopped_at = ?1, stop_reason = ?2, updated_at = ?1 \
         WHERE parent_session_id IS NOT NULL AND accepted_at IS NULL \
           AND (state = 'approved' \
                OR (executor = 'desk_session' AND state IN ('submitting', 'submitted', 'unknown')))",
        params![now, PAUSED_BY_USER],
    )?;
    Ok(())
}
