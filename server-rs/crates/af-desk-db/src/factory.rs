use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb, add_column_if_missing, table_columns};
use crate::models::ProjectRecord;
use crate::read::get_project_on_conn;
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

/// Migrates legacy session-permission values stored in `projects.autonomy_mode` into `projects.autonomy` and resets `autonomy_mode` to `'assisted'`.
pub fn migrate_legacy_project_autonomy_mode_on_conn(
    conn: &Connection,
) -> Result<usize, rusqlite::Error> {
    conn.execute(
        "UPDATE projects
         SET autonomy = CASE lower(trim(autonomy_mode))
                 WHEN 'readonly' THEN 'read_only'
                 WHEN 'read-only' THEN 'read_only'
                 ELSE lower(trim(autonomy_mode))
             END,
             autonomy_mode = 'assisted'
         WHERE autonomy IS NULL
           AND lower(trim(autonomy_mode)) IN ('read_only', 'readonly', 'read-only', 'supervised', 'auto', 'full')",
        [],
    )
}

pub(crate) fn ensure_factory_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS factory_item_events (
            project_id TEXT NOT NULL,
            item_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            event TEXT NOT NULL,
            at TEXT NOT NULL,
            PRIMARY KEY (project_id, item_id, seq),
            CHECK (json_valid(event))
        );
        CREATE INDEX IF NOT EXISTS factory_item_events_project_at
            ON factory_item_events (project_id, at);
        CREATE TABLE IF NOT EXISTS factory_review_gate_reports (
            project_id TEXT NOT NULL,
            item_id TEXT NOT NULL,
            run_id TEXT NOT NULL,
            head_sha TEXT NOT NULL,
            round INTEGER NOT NULL,
            manifest_sha256 TEXT NOT NULL,
            report TEXT NOT NULL,
            mode TEXT NOT NULL,
            created_at TEXT NOT NULL,
            PRIMARY KEY (project_id, item_id, run_id, head_sha, round),
            CHECK (json_valid(report))
        );",
    )?;

    let mut item_cols = table_columns(conn, "factory_items")?;
    add_column_if_missing(
        conn,
        &mut item_cols,
        "factory_items",
        "rev",
        "INTEGER NOT NULL DEFAULT 0",
    )?;

    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = conn.execute_batch(
        "UPDATE factory_items
         SET work_key = 'issue-dup:' || substr(work_key, 7) || ':' || id
         WHERE work_key LIKE 'issue:%'
           AND EXISTS (
               SELECT 1 FROM factory_items AS newer
               WHERE newer.project_id = factory_items.project_id
                 AND newer.work_key = factory_items.work_key
                 AND (newer.updated_at > factory_items.updated_at
                      OR (newer.updated_at = factory_items.updated_at
                          AND newer.id > factory_items.id))
           );
         CREATE UNIQUE INDEX IF NOT EXISTS factory_items_project_issue_uniq
             ON factory_items (project_id, work_key)
             WHERE work_key LIKE 'issue:%';",
    );
    match res {
        Ok(()) => conn.execute_batch("COMMIT;")?,
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(err.into());
        }
    }
    Ok(())
}

/// Canonical Dark Factory project autonomy modes.
pub const FACTORY_AUTONOMY_MODES: &[&str] = &[
    "manual",
    "assisted",
    "software_factory",
    "dark_factory",
];

/// Normalizes a Dark Factory project autonomy mode string to its canonical wire value.
pub fn normalize_factory_autonomy_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "manual" => Some("manual"),
        "assisted" => Some("assisted"),
        "software_factory" | "autopilot" => Some("software_factory"),
        "dark_factory" => Some("dark_factory"),
        _ => None,
    }
}

/// Returns `true` when `raw` matches one of the four Dark Factory project autonomy modes.
pub fn is_factory_autonomy_mode(raw: &str) -> bool {
    normalize_factory_autonomy_mode(raw).is_some()
}

fn is_closed_unmerged_pr_entry(entry: &Value) -> bool {
    let Some(obj) = entry.as_object() else {
        return false;
    };
    let is_pr_entry = obj.contains_key("prNumber")
        || obj.contains_key("pr_number")
        || obj.contains_key("pullRequest")
        || obj.contains_key("pull_request")
        || obj.contains_key("prState")
        || obj
            .get("kind")
            .or_else(|| obj.get("type"))
            .and_then(Value::as_str)
            .is_some_and(|k| {
                matches!(
                    k.trim().to_ascii_lowercase().as_str(),
                    "pr" | "pull_request" | "pullrequest"
                )
            });
    if !is_pr_entry {
        return false;
    }
    let state_closed = obj
        .get("prState")
        .or_else(|| obj.get("state"))
        .or_else(|| obj.get("status"))
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("closed"));
    if !state_closed {
        return false;
    }
    let merged_flag = obj.get("merged").and_then(Value::as_bool) == Some(true);
    let merged_at_present = obj
        .get("mergedAt")
        .or_else(|| obj.get("merged_at"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    !merged_flag && !merged_at_present
}

fn filter_closed_unmerged_merge_checks(value: &mut Value) {
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    if let Some(checks) = obj.get_mut("mergeChecks").and_then(Value::as_array_mut) {
        checks.retain(|entry| !is_closed_unmerged_pr_entry(entry));
    }
    if let Some(pr) = obj.get_mut("pr").and_then(Value::as_object_mut)
        && let Some(checks) = pr.get_mut("mergeChecks").and_then(Value::as_array_mut)
    {
        checks.retain(|entry| !is_closed_unmerged_pr_entry(entry));
    }
}

fn is_held_factory_item(stage: &str, item: &Value) -> bool {
    stage.trim().eq_ignore_ascii_case("held")
        || item.get("held").and_then(Value::as_bool) == Some(true)
}

fn parse_existing_loop_object(raw: Option<String>) -> Value {
    raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

impl DeskDb {
    /// Atomically updates `projects.autonomy_mode`, optional `projects.factory_limits`, and synchronizes `factory_loops`.
    pub fn set_project_factory_mode(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
    ) -> Result<Value, DbError> {
        let Some(canonical_mode) = normalize_factory_autonomy_mode(mode) else {
            return Err(DbError::InvalidInput {
                code: "invalid_autonomy_mode",
                message: format!(
                    "Invalid autonomy mode '{}': expected manual|assisted|software_factory|dark_factory",
                    mode.trim()
                ),
            });
        };
        let pid = project_id.to_string();
        let limits_clone = limits.cloned();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current_project = get_project_on_conn(tx, &pid)?;
                tx.execute(
                    "UPDATE projects SET autonomy_mode = ?1, updated_at = ?2 WHERE id = ?3",
                    params![canonical_mode, now, pid],
                )?;
                if let Some(lim) = limits_clone.as_ref() {
                    let encoded = if lim.is_null() {
                        None
                    } else {
                        Some(serde_json::to_string(lim)?)
                    };
                    tx.execute(
                        "UPDATE projects SET factory_limits = ?1, updated_at = ?2 WHERE id = ?3",
                        params![encoded, now, pid],
                    )?;
                }
                let existing_loop: Option<String> = tx
                    .query_row(
                        "SELECT loop FROM factory_loops WHERE project_id = ?1",
                        [&pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let mut loop_obj = parse_existing_loop_object(existing_loop);
                if let Some(map) = loop_obj.as_object_mut() {
                    map.insert("mode".to_string(), Value::String(canonical_mode.to_string()));
                    if let Some(lim) = limits_clone.as_ref() {
                        if lim.is_null() {
                            map.remove("limits");
                        } else {
                            map.insert("limits".to_string(), lim.clone());
                        }
                    }
                }
                let loop_state = if current_project.kill_switch {
                    "stopped"
                } else {
                    "idle"
                };
                let loop_json = serde_json::to_string(&loop_obj)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, loop_state, loop_json, now],
                )?;
                let updated_project = get_project_on_conn(tx, &pid)?;
                append_event_on_conn(
                    tx,
                    None,
                    "project.updated",
                    &json!({ "project": updated_project }),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": loop_state, "mode": canonical_mode }),
                )?;
                Ok(json!({
                    "ok": true,
                    "projectId": pid,
                    "mode": canonical_mode,
                    "autonomyMode": canonical_mode,
                    "factoryLimits": updated_project.factory_limits,
                    "state": loop_state,
                    "loop": loop_obj,
                    "updatedAt": now,
                    "project": updated_project
                }))
            })
        })
    }

    /// Atomically updates both `projects.kill_switch` and `factory_loops.state` (`stopped` or `idle`).
    pub fn set_project_kill_switch(
        &self,
        project_id: &str,
        active: bool,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let now = now_iso();
        let loop_state = if active { "stopped" } else { "idle" };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_project_on_conn(tx, &pid)?;
                tx.execute(
                    "UPDATE projects SET kill_switch = ?1, updated_at = ?2 WHERE id = ?3",
                    params![i64::from(active), now, pid],
                )?;
                let existing_loop: Option<String> = tx
                    .query_row(
                        "SELECT loop FROM factory_loops WHERE project_id = ?1",
                        [&pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let mut loop_obj = parse_existing_loop_object(existing_loop);
                if let Some(map) = loop_obj.as_object_mut() {
                    map.insert("killSwitch".to_string(), Value::Bool(active));
                }
                let loop_json = serde_json::to_string(&loop_obj)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, loop_state, loop_json, now],
                )?;
                let updated_project = get_project_on_conn(tx, &pid)?;
                append_event_on_conn(
                    tx,
                    None,
                    "project.updated",
                    &json!({ "project": updated_project }),
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": loop_state, "killSwitch": active }),
                )?;
                Ok(json!({
                    "ok": true,
                    "projectId": pid,
                    "killSwitch": active,
                    "state": loop_state,
                    "loop": loop_obj,
                    "updatedAt": now,
                    "project": updated_project
                }))
            })
        })
    }

    /// Atomically validates project kill-switch and autonomy mode, counts non-held queued items, merges telemetry into `factory_loops.loop`, and records `"idle"`.
    pub fn record_factory_idle_probe(
        &self,
        project_id: &str,
        action: &str,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let act = action.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let project = get_project_on_conn(tx, &pid)?;
                if project.kill_switch {
                    return Err(DbError::Conflict {
                        code: "project_kill_switch_active",
                        message: "Project kill-switch is active; resume the project factory first"
                            .to_string(),
                    });
                }
                if act == "scout" && project.autonomy_mode != "dark_factory" {
                    return Err(DbError::Conflict {
                        code: "not_dark_factory_mode",
                        message: "Scout requires project autonomy_mode to be dark_factory"
                            .to_string(),
                    });
                }
                if act == "tick"
                    && !matches!(
                        project.autonomy_mode.as_str(),
                        "software_factory" | "dark_factory"
                    )
                {
                    return Err(DbError::Conflict {
                        code: "factory_loop_not_active",
                        message:
                            "Project must be in software_factory or dark_factory mode to run a factory tick"
                                .to_string(),
                    });
                }
                let queued_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM factory_items \
                     WHERE project_id = ?1 AND LOWER(stage) = 'queued' \
                       AND COALESCE(json_extract(item, '$.held'), 0) != 1",
                    [&pid],
                    |r| r.get(0),
                )?;
                let existing_loop: Option<String> = tx
                    .query_row(
                        "SELECT loop FROM factory_loops WHERE project_id = ?1",
                        [&pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let mut loop_obj = parse_existing_loop_object(existing_loop);
                if let Some(map) = loop_obj.as_object_mut() {
                    map.insert(
                        "mode".to_string(),
                        Value::String(project.autonomy_mode.clone()),
                    );
                    map.insert("lastAction".to_string(), Value::String(act.clone()));
                    map.insert("lastCheckedAt".to_string(), Value::String(now.clone()));
                    map.insert("queuedCount".to_string(), Value::from(queued_count));
                    map.insert("executed".to_string(), Value::Bool(false));
                    map.insert(
                        "reason".to_string(),
                        Value::String("no_autonomous_worker_attached".to_string()),
                    );
                }
                let loop_json = serde_json::to_string(&loop_obj)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, 'idle', ?2, ?3) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, loop_json, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": "idle", "action": act }),
                )?;
                Ok(json!({
                    "ok": true,
                    "projectId": pid,
                    "state": "idle",
                    "action": act,
                    "executed": false,
                    "queuedCount": queued_count,
                    "reason": "no_autonomous_worker_attached",
                    "loop": loop_obj,
                    "updatedAt": now
                }))
            })
        })
    }

    /// Persists a validated relative `vision_path` onto `projects` and emits `project.updated`.
    pub fn set_project_vision_path(
        &self,
        project_id: &str,
        vision_path: &str,
    ) -> Result<ProjectRecord, DbError> {
        let pid = project_id.to_string();
        let vp = vision_path.trim().to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_project_on_conn(tx, &pid)?;
                tx.execute(
                    "UPDATE projects SET vision_path = ?1, updated_at = ?2 WHERE id = ?3",
                    params![vp, now, pid],
                )?;
                let updated = get_project_on_conn(tx, &pid)?;
                append_event_on_conn(
                    tx,
                    None,
                    "project.updated",
                    &json!({ "project": updated }),
                )?;
                Ok(updated)
            })
        })
    }

    pub fn get_factory_project_state(&self, project_id: &str) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            let loop_row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT state, loop, updated_at FROM factory_loops WHERE project_id = ?1",
                    [&pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let mut item_stmt = conn.prepare(
                "SELECT id, stage, work_key, item, created_at, updated_at FROM factory_items \
                 WHERE project_id = ?1 ORDER BY updated_at DESC LIMIT 200",
            )?;
            let raw_items = item_stmt
                .query_map([&pid], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut items = Vec::with_capacity(raw_items.len());
            for (id, stage, work_key, raw, created_at, updated_at) in raw_items {
                let mut item_val = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                filter_closed_unmerged_merge_checks(&mut item_val);
                items.push(json!({
                    "id": id,
                    "stage": stage,
                    "workKey": work_key,
                    "item": item_val,
                    "createdAt": created_at,
                    "updatedAt": updated_at
                }));
            }
            let mut held_stmt = conn.prepare(
                "SELECT id, stage, work_key, item, created_at, updated_at FROM factory_items \
                 WHERE project_id = ?1 AND (LOWER(stage) = 'held' OR json_extract(item, '$.held') = 1) \
                 ORDER BY updated_at DESC LIMIT 500",
            )?;
            let raw_held = held_stmt
                .query_map([&pid], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut held = Vec::with_capacity(raw_held.len());
            for (id, stage, work_key, raw, created_at, updated_at) in raw_held {
                let mut item_val = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                filter_closed_unmerged_merge_checks(&mut item_val);
                if is_held_factory_item(&stage, &item_val) {
                    held.push(json!({
                        "id": id,
                        "stage": stage,
                        "workKey": work_key,
                        "item": item_val,
                        "createdAt": created_at,
                        "updatedAt": updated_at
                    }));
                }
            }
            let mut digest_stmt = conn.prepare(
                "SELECT id, day, digest, created_at FROM factory_digests \
                 WHERE project_id = ?1 ORDER BY created_at DESC LIMIT 30",
            )?;
            let digests = digest_stmt
                .query_map([&pid], |r| {
                    let raw: String = r.get(2)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "day": r.get::<_, String>(1)?,
                        "digest": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        "createdAt": r.get::<_, String>(3)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut lesson_stmt = conn.prepare(
                "SELECT id, key, lesson, last_seen_at, removed_at FROM factory_lessons \
                 WHERE project_id = ?1 AND removed_at IS NULL ORDER BY last_seen_at DESC LIMIT 100",
            )?;
            let lessons = lesson_stmt
                .query_map([&pid], |r| {
                    let raw: String = r.get(2)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "key": r.get::<_, String>(1)?,
                        "lesson": serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        "lastSeenAt": r.get::<_, String>(3)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let loop_val = loop_row.map(|(state, raw, updated_at)| {
                let mut parsed =
                    serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                filter_closed_unmerged_merge_checks(&mut parsed);
                json!({
                    "projectId": pid,
                    "state": state,
                    "loop": parsed,
                    "updatedAt": updated_at
                })
            });
            Ok(json!({
                "projectId": pid,
                "loop": loop_val,
                "items": items,
                "held": held,
                "digests": digests,
                "lessons": lessons
            }))
        })
    }

    pub fn upsert_factory_loop_state(
        &self,
        project_id: &str,
        state: &str,
        loop_patch: &Value,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let st = state.to_string();
        let patch = loop_patch.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let loop_json = serde_json::to_string(&patch)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, st, loop_json, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": st }),
                )?;
                Ok(json!({ "projectId": pid, "state": st, "loop": patch, "updatedAt": now }))
            })
        })
    }

    pub fn upsert_factory_item(
        &self,
        project_id: &str,
        item_id: Option<&str>,
        stage: &str,
        work_key: &str,
        item: &Value,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let id = item_id
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let st = stage.to_string();
        let wk = work_key.to_string();
        let item_val = item.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let encoded = serde_json::to_string(&item_val)?;
                tx.execute(
                    "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
                     ON CONFLICT(id) DO UPDATE SET stage = excluded.stage, item = excluded.item, updated_at = excluded.updated_at",
                    params![id, pid, st, wk, encoded, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": pid, "itemId": id, "stage": st }),
                )?;
                Ok(json!({ "id": id, "projectId": pid, "stage": st, "workKey": wk, "item": item_val }))
            })
        })
    }

    pub fn remove_factory_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, DbError> {
        let pid = project_id.to_string();
        let lid = lesson_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE factory_lessons SET removed_at = ?3 WHERE id = ?1 AND project_id = ?2",
                    params![lid, pid, now],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "factory.lesson.updated",
                        &json!({ "projectId": pid, "lessonId": lid, "removed": true }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn get_factory_item(&self, project_id: &str, item_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let row: Option<(String, String, String, String, String, String)> = conn
                .query_row(
                    "SELECT id, project_id, stage, work_key, item, created_at, updated_at \
                     FROM factory_items WHERE id = ?1 AND project_id = ?2 LIMIT 1",
                    params![item_id, project_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )
                .optional()?;
            let Some((id, stage, work_key, raw_item, created_at, updated_at)) = row else {
                return Err(DbError::NotFound {
                    code: "item_not_found",
                    message: format!("Factory item {item_id} not found"),
                });
            };
            let mut item: Value =
                serde_json::from_str(&raw_item).unwrap_or(Value::String(raw_item));
            filter_closed_unmerged_merge_checks(&mut item);
            Ok(json!({
                "id": id,
                "projectId": project_id,
                "stage": stage,
                "workKey": work_key,
                "item": item,
                "createdAt": created_at,
                "updatedAt": updated_at
            }))
        })
    }

    pub fn update_factory_item_stage(
        &self,
        project_id: &str,
        item_id: &str,
        stage: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        let st = stage.to_string();
        let patch_val = patch.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT work_key, item FROM factory_items WHERE id = ?1 AND project_id = ?2 LIMIT 1",
                        params![iid, pid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((work_key, raw_item)) = existing else {
                    return Err(DbError::NotFound {
                        code: "item_not_found",
                        message: format!("Factory item {iid} not found"),
                    });
                };
                let mut item_obj: Value =
                    serde_json::from_str(&raw_item).unwrap_or_else(|_| json!({}));
                if let (Some(dst), Some(src)) = (item_obj.as_object_mut(), patch_val.as_object()) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                    dst.insert("stage".to_string(), Value::String(st.clone()));
                }
                let encoded = serde_json::to_string(&item_obj)?;
                tx.execute(
                    "UPDATE factory_items SET stage = ?3, item = ?4, updated_at = ?5 \
                     WHERE id = ?1 AND project_id = ?2",
                    params![iid, pid, st, encoded, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": pid, "itemId": iid, "stage": st }),
                )?;
                filter_closed_unmerged_merge_checks(&mut item_obj);
                Ok(json!({
                    "id": iid,
                    "projectId": pid,
                    "stage": st,
                    "workKey": work_key,
                    "item": item_obj,
                    "updatedAt": now
                }))
            })
        })
    }

    pub fn create_factory_digest(&self, project_id: &str, body: &Value) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let id = new_uuid();
        let now = now_iso();
        let day = body
            .get("day")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| now.get(..10).unwrap_or(&now).to_string());
        let body_clone = body.clone();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT id, stage, work_key, item FROM factory_items WHERE project_id = ?1",
                )?;
                let rows = stmt
                    .query_map([&pid], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut shipped = Vec::new();
                let mut rejected = Vec::new();
                let mut waiting = Vec::new();
                for (iid, stage, work_key, raw) in &rows {
                    let parsed: Value = serde_json::from_str(raw).unwrap_or_else(|_| json!({}));
                    let title = parsed
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(work_key)
                        .to_string();
                    match stage.as_str() {
                        "merged" | "shipped" => {
                            shipped.push(json!({ "itemId": iid, "title": title }))
                        }
                        "rejected" | "failed" => {
                            rejected.push(json!({ "itemId": iid, "title": title, "stage": stage }))
                        }
                        _ => waiting.push(json!({ "itemId": iid, "title": title, "stage": stage })),
                    }
                }
                let text = format!(
                    "Factory digest ({day}): {} shipped, {} rejected, {} waiting",
                    shipped.len(),
                    rejected.len(),
                    waiting.len()
                );
                let mut digest_val = json!({
                    "id": id,
                    "projectId": pid,
                    "day": day,
                    "shipped": shipped,
                    "rejected": rejected,
                    "waiting": waiting,
                    "totalItems": rows.len(),
                    "text": text,
                    "createdAt": now
                });
                if let (Some(dst), Some(src)) = (digest_val.as_object_mut(), body_clone.as_object())
                {
                    for (k, v) in src {
                        if k != "id" && k != "projectId" {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                }
                let encoded = serde_json::to_string(&digest_val)?;
                tx.execute(
                    "INSERT INTO factory_digests (id, project_id, day, digest, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![id, pid, day, encoded, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.digest.created",
                    &json!({ "projectId": pid, "digestId": id, "day": day }),
                )?;
                Ok(json!({
                    "id": id,
                    "projectId": pid,
                    "day": day,
                    "digest": digest_val,
                    "createdAt": now
                }))
            })
        })
    }

    pub fn factory_scorecard(&self, project_id: &str, days: i64) -> Result<Value, DbError> {
        let clamped_days = days.clamp(1, 365);
        let since = (chrono::Utc::now() - chrono::Duration::days(clamped_days)).to_rfc3339();
        self.with_conn(|conn| {
            let mut item_stmt = conn.prepare(
                "SELECT id, stage, item, updated_at FROM factory_items WHERE project_id = ?1",
            )?;
            let rows = item_stmt
                .query_map([project_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let cost_usd = crate::read::sum_project_effective_cost_since(
                conn,
                self.data_dir(),
                project_id,
                &since,
            )?;

            let mut merged_count = 0i64;
            let mut failed_count = 0i64;
            let mut first_pass = 0i64;
            let mut revise_rounds = 0i64;
            let mut reverted_count = 0i64;
            let mut spot_checked = 0i64;
            let mut spot_problems = 0i64;
            let mut builders: std::collections::BTreeMap<String, (i64, i64, i64)> =
                std::collections::BTreeMap::new();
            let mut reviewers: std::collections::BTreeMap<String, (i64, i64, i64)> =
                std::collections::BTreeMap::new();

            for (_, stage, raw, updated_at) in &rows {
                if updated_at < &since {
                    continue;
                }
                let parsed: Value = serde_json::from_str(raw).unwrap_or_else(|_| json!({}));
                let attempts = parsed.get("attempts").and_then(Value::as_i64).unwrap_or(0);
                let builder = parsed
                    .get("builderProvider")
                    .and_then(Value::as_str)
                    .unwrap_or("unassigned")
                    .to_string();
                let reviewer = parsed
                    .get("reviewerProvider")
                    .and_then(Value::as_str)
                    .unwrap_or("unassigned")
                    .to_string();
                let spot_state = parsed
                    .get("spotCheck")
                    .and_then(|s| s.get("state"))
                    .and_then(Value::as_str);
                if matches!(spot_state, Some("looks_good" | "problem")) {
                    spot_checked += 1;
                }
                if spot_state == Some("problem") {
                    spot_problems += 1;
                }
                if stage == "reverted" {
                    reverted_count += 1;
                }
                let is_merged = stage == "merged" || stage == "shipped";
                let is_failed = stage == "failed" || stage == "rejected";
                if is_merged || is_failed {
                    revise_rounds += attempts;
                    let b_entry = builders.entry(builder).or_insert((0, 0, 0));
                    let r_entry = reviewers.entry(reviewer).or_insert((0, 0, 0));
                    b_entry.0 += 1;
                    r_entry.0 += 1;
                    if is_merged {
                        merged_count += 1;
                        b_entry.1 += 1;
                        r_entry.1 += 1;
                        if attempts == 0 {
                            first_pass += 1;
                        }
                    } else {
                        failed_count += 1;
                        b_entry.2 += 1;
                        r_entry.2 += 1;
                    }
                }
            }

            let builder_rows: Vec<Value> = builders
                .into_iter()
                .map(|(provider, (fin, m, f))| {
                    json!({
                        "key": provider,
                        "builder": { "provider": provider, "model": Value::Null },
                        "finished": fin,
                        "merged": m,
                        "failed": f
                    })
                })
                .collect();
            let reviewer_rows: Vec<Value> = reviewers
                .into_iter()
                .map(|(provider, (fin, m, f))| {
                    json!({
                        "key": provider,
                        "reviewer": { "provider": provider, "model": Value::Null },
                        "finished": fin,
                        "merged": m,
                        "failed": f
                    })
                })
                .collect();

            let finished = merged_count + failed_count;
            Ok(json!({
                "projectId": project_id,
                "days": clamped_days,
                "since": since,
                "finished": finished,
                "merged": merged_count,
                "failed": failed_count,
                "firstPass": first_pass,
                "reviseRounds": revise_rounds,
                "reverted": reverted_count,
                "spotChecked": spot_checked,
                "spotProblems": spot_problems,
                "costUsd": cost_usd,
                "builders": builder_rows,
                "reviewers": reviewer_rows,
                "pairs": [],
                "scorecard": {
                    "finished": finished,
                    "merged": merged_count,
                    "failed": failed_count,
                    "firstPass": first_pass,
                    "reviseRounds": revise_rounds,
                    "reverted": reverted_count,
                    "spotChecked": spot_checked,
                    "spotProblems": spot_problems,
                    "costUsd": cost_usd,
                    "builders": builder_rows,
                    "reviewers": reviewer_rows
                }
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn set_project_factory_mode_validates_persists_and_syncs_loop() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Factory Mode", "path": "/tmp/fm" }))
            .expect("create project");
        assert_eq!(proj.vision_path, ".agent-flow/VISION.md");

        let bad = db
            .set_project_factory_mode(&proj.id, "supervised", None)
            .expect_err("supervised is not a factory mode");
        assert!(matches!(
            bad,
            DbError::InvalidInput {
                code: "invalid_autonomy_mode",
                ..
            }
        ));

        assert_eq!(
            normalize_factory_autonomy_mode("autopilot"),
            Some("software_factory")
        );

        let updated = db
            .set_project_factory_mode(
                &proj.id,
                "dark_factory",
                Some(&json!({ "maxConcurrent": 2 })),
            )
            .expect("set dark_factory");
        assert_eq!(updated["mode"], "dark_factory");
        assert_eq!(updated["state"], "idle");
        assert_eq!(updated["factoryLimits"], json!({ "maxConcurrent": 2 }));

        let reloaded = db.get_project(&proj.id).expect("reload project");
        assert_eq!(reloaded.autonomy_mode, "dark_factory");
        assert_eq!(reloaded.factory_limits, Some(json!({ "maxConcurrent": 2 })));

        let state = db.get_factory_project_state(&proj.id).expect("factory state");
        assert_eq!(state["loop"]["state"], "idle");
        assert_eq!(state["loop"]["loop"]["mode"], "dark_factory");
    }

    #[test]
    fn set_project_kill_switch_atomically_updates_project_and_loop() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Kill Switch", "path": "/tmp/ks" }))
            .expect("create project");

        let stopped = db
            .set_project_kill_switch(&proj.id, true)
            .expect("activate kill switch");
        assert_eq!(stopped["killSwitch"], true);
        assert_eq!(stopped["state"], "stopped");
        assert!(db.get_project(&proj.id).expect("reload").kill_switch);
        let state = db.get_factory_project_state(&proj.id).expect("state");
        assert_eq!(state["loop"]["state"], "stopped");

        let resumed = db
            .set_project_kill_switch(&proj.id, false)
            .expect("clear kill switch");
        assert_eq!(resumed["killSwitch"], false);
        assert_eq!(resumed["state"], "idle");
        assert!(!db.get_project(&proj.id).expect("reload").kill_switch);
        let state = db.get_factory_project_state(&proj.id).expect("state");
        assert_eq!(state["loop"]["state"], "idle");
    }

    #[test]
    fn get_factory_project_state_filters_closed_unmerged_prs_and_exposes_held_items() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Hygiene", "path": "/tmp/hygiene" }))
            .expect("create project");

        db.upsert_factory_item(
            &proj.id,
            Some("item-open"),
            "reviewing",
            "issue-1",
            &json!({
                "title": "PR checks",
                "mergeChecks": [
                    { "prNumber": 10, "state": "closed", "merged": false },
                    { "prNumber": 11, "prState": "CLOSED" },
                    { "prNumber": 12, "state": "closed", "merged": true },
                    { "prNumber": 13, "state": "open", "conclusion": "success" },
                    { "name": "ci/build", "status": "passed" },
                    { "name": "ci/gate", "status": "closed" }
                ]
            }),
        )
        .expect("insert item-open");

        db.upsert_factory_item(
            &proj.id,
            Some("item-held-stage"),
            "held",
            "issue-2",
            &json!({ "title": "Held by stage" }),
        )
        .expect("insert held stage");

        db.upsert_factory_item(
            &proj.id,
            Some("item-held-flag"),
            "queued",
            "issue-3",
            &json!({ "title": "Held by flag", "held": true }),
        )
        .expect("insert held flag");

        let state = db.get_factory_project_state(&proj.id).expect("state");
        let items = state["items"].as_array().expect("items array");
        let open_item = items
            .iter()
            .find(|i| i["id"] == "item-open")
            .expect("item-open present");
        let checks = open_item["item"]["mergeChecks"]
            .as_array()
            .expect("mergeChecks array");
        assert_eq!(checks.len(), 4);
        assert!(checks.iter().all(|c| c["prNumber"] != 10 && c["prNumber"] != 11));
        assert!(checks.iter().any(|c| c["prNumber"] == 12));
        assert!(checks.iter().any(|c| c["prNumber"] == 13));
        assert!(checks.iter().any(|c| c["name"] == "ci/build"));
        assert!(checks.iter().any(|c| c["name"] == "ci/gate"));

        let staged = db
            .update_factory_item_stage(&proj.id, "item-open", "reviewing", &json!({ "note": "ok" }))
            .expect("stage update filters mergeChecks");
        assert_eq!(
            staged["item"]["mergeChecks"].as_array().map(Vec::len),
            Some(4)
        );

        let held = state["held"].as_array().expect("held array");
        assert_eq!(held.len(), 2);
        assert!(held.iter().any(|i| i["id"] == "item-held-stage"));
        assert!(held.iter().any(|i| i["id"] == "item-held-flag"));
    }

    #[test]
    fn record_factory_idle_probe_preserves_limits_excludes_held_and_respects_kill_switch() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Atomic Probe", "path": "/tmp/probe" }))
            .expect("create project");

        db.set_project_factory_mode(
            &proj.id,
            "autopilot",
            Some(&json!({ "maxConcurrent": 3 })),
        )
        .expect("set autopilot -> software_factory");
        assert_eq!(
            db.get_project(&proj.id).expect("reload").autonomy_mode,
            "software_factory"
        );

        db.upsert_factory_item(&proj.id, Some("q1"), "queued", "k1", &json!({}))
            .expect("queued normal");
        db.upsert_factory_item(
            &proj.id,
            Some("q2"),
            "queued",
            "k2",
            &json!({ "held": true }),
        )
        .expect("queued held");

        let probe = db
            .record_factory_idle_probe(&proj.id, "tick")
            .expect("atomic tick probe");
        assert_eq!(probe["state"], "idle");
        assert_eq!(probe["queuedCount"], 1);
        assert_eq!(probe["loop"]["limits"], json!({ "maxConcurrent": 3 }));

        db.set_project_kill_switch(&proj.id, true)
            .expect("stop project");
        let err = db
            .record_factory_idle_probe(&proj.id, "tick")
            .expect_err("stopped project cannot tick");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "project_kill_switch_active",
                ..
            }
        ));
        let state = db.get_factory_project_state(&proj.id).expect("state");
        assert_eq!(state["loop"]["state"], "stopped");
    }

    #[test]
    fn migration_moves_legacy_session_permission_from_autonomy_mode_without_fail_open_escalation() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("af-db-autonomy-mig-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("agentflow.db");

        let proj_id = {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open initial db");
            db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "full" } }))
                .expect("set global default full");
            let (proj, _) = db
                .create_project(&json!({ "name": "Legacy Restricted", "path": dir.display().to_string() }))
                .expect("create project");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE projects SET autonomy = NULL, autonomy_mode = 'read_only' WHERE id = ?1",
                    params![proj.id],
                )
                .map_err(DbError::from)
            })
            .expect("seed legacy read_only in autonomy_mode");
            proj.id
        };

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen migrated db");
        let migrated = reopened.get_project(&proj_id).expect("load migrated project");
        assert_eq!(migrated.autonomy.as_deref(), Some("read_only"));
        assert_eq!(migrated.autonomy_mode, "assisted");

        let resolved = crate::settings::resolve_session_body_with_enabled_provider(
            &reopened,
            &dir,
            "worker",
            Some(&proj_id),
            None,
            &json!({ "provider": "codex" }),
        )
        .expect("resolve session after migration");
        assert_eq!(resolved["autonomy"], json!("read_only"));
        drop(reopened);

        let reopened_again =
            DeskDb::open(&db_path, Some(&migrations_dir())).expect("idempotent second reopen");
        let again = reopened_again
            .get_project(&proj_id)
            .expect("reload after second reopen");
        assert_eq!(again.autonomy.as_deref(), Some("read_only"));
        assert_eq!(again.autonomy_mode, "assisted");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
