use std::collections::{BTreeMap, BTreeSet};

use af_factory_core::{
    EventRecord, InboxKind, ItemCostRecord, ItemEvent, ItemState, MergedCommit, MetricsExtras,
    REVERT_WINDOW_SECONDS, RevertCommit, StageData, compute_metrics_with_extras,
    next as next_factory_item_state, shas_match,
};
use af_protocol::factory::{SpotCheckVerdict, pending_spot_check_sample};
use chrono::{DateTime, Local, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{InboxItemRecord, ProjectRecord};
use crate::read::{get_inbox_item_on_conn, get_project_on_conn};
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

pub(crate) fn ensure_factory_spot_check_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS factory_spot_check_publications (
            project_id TEXT NOT NULL,
            item_id TEXT NOT NULL,
            sampled_at TEXT NOT NULL,
            status TEXT NOT NULL,
            attempt_token TEXT NOT NULL,
            issue_number INTEGER,
            issue_url TEXT,
            last_error TEXT,
            started_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (project_id, item_id, sampled_at),
            CHECK (status IN ('filing', 'filed', 'failed', 'uncertain'))
        );",
    )?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SpotCheckFilingReservation {
    pub item: Value,
    pub sample_key: String,
    pub note: String,
    pub attempt_token: String,
    pub reconcile_since: Option<String>,
}

struct SpotCheckPublicationRow {
    status: String,
    attempt_token: String,
    issue_number: Option<i64>,
    issue_url: Option<String>,
    last_error: Option<String>,
    started_at: String,
    updated_at: String,
}

fn load_spot_check_publication_on_tx(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
    sample_key: &str,
) -> Result<Option<SpotCheckPublicationRow>, DbError> {
    tx.query_row(
        "SELECT status, issue_number, issue_url, last_error, started_at, updated_at, attempt_token \
         FROM factory_spot_check_publications \
         WHERE project_id = ?1 AND item_id = ?2 AND sampled_at = ?3 LIMIT 1",
        params![project_id, item_id, sample_key],
        |r| {
            Ok(SpotCheckPublicationRow {
                status: r.get(0)?,
                issue_number: r.get(1)?,
                issue_url: r.get(2)?,
                last_error: r.get(3)?,
                started_at: r.get(4)?,
                updated_at: r.get(5)?,
                attempt_token: r.get(6)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

fn spot_check_publication_conflict(
    status: &str,
    existing: Option<&SpotCheckPublicationRow>,
) -> DbError {
    let message = if status == "filed" {
        match existing {
            Some(row) => match (row.issue_number, row.issue_url.as_deref()) {
                (Some(num), Some(url)) => format!(
                    "A follow-up issue (#{num}, {url}) has already been filed for this spot-check (updated {})",
                    row.updated_at
                ),
                (Some(num), None) => format!(
                    "A follow-up issue (#{num}) has already been filed for this spot-check (updated {})",
                    row.updated_at
                ),
                (None, Some(url)) => format!(
                    "A follow-up issue ({url}) has already been filed for this spot-check (updated {})",
                    row.updated_at
                ),
                (None, None) => format!(
                    "A follow-up issue has already been filed for this spot-check (updated {})",
                    row.updated_at
                ),
            },
            None => "A follow-up issue has already been filed for this spot-check".to_string(),
        }
    } else if status == "failed" {
        match existing.and_then(|row| row.last_error.as_deref()) {
            Some(err) if !err.is_empty() => format!(
                "The last follow-up issue filing attempt for this spot-check failed without creating an issue ({err}). Use File issue to try again."
            ),
            _ => "The last follow-up issue filing attempt for this spot-check failed without creating an issue. Use File issue to try again.".to_string(),
        }
    } else {
        match existing {
            Some(row) => match row.last_error.as_deref() {
                Some(err) if !err.is_empty() => format!(
                    "A follow-up issue filing attempt started at {} is already in progress or unconfirmed for this spot-check (updated {}, last error: {err})",
                    row.started_at, row.updated_at
                ),
                _ => format!(
                    "A follow-up issue filing attempt started at {} is already in progress or unconfirmed for this spot-check (updated {})",
                    row.started_at, row.updated_at
                ),
            },
            None => {
                "A follow-up issue filing attempt is already in progress or unconfirmed for this spot-check"
                    .to_string()
            }
        }
    };
    DbError::Conflict {
        code: "spot_check_issue_filed",
        message,
    }
}

fn reserve_spot_check_publication_on_tx(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
    sample_key: &str,
    now: &str,
) -> Result<String, DbError> {
    let existing = load_spot_check_publication_on_tx(tx, project_id, item_id, sample_key)?;
    if let Some(row) = existing.as_ref()
        && row.status != "failed"
    {
        return Err(spot_check_publication_conflict(&row.status, Some(row)));
    }
    let attempt_token = new_uuid();
    let changed = tx.execute(
        "INSERT INTO factory_spot_check_publications \
            (project_id, item_id, sampled_at, status, attempt_token, issue_number, issue_url, last_error, started_at, updated_at) \
         VALUES (?1, ?2, ?3, 'filing', ?4, NULL, NULL, NULL, ?5, ?5) \
         ON CONFLICT(project_id, item_id, sampled_at) DO UPDATE SET \
            status = 'filing', \
            attempt_token = excluded.attempt_token, \
            issue_number = NULL, \
            issue_url = NULL, \
            last_error = NULL, \
            started_at = excluded.started_at, \
            updated_at = excluded.updated_at \
         WHERE factory_spot_check_publications.status = 'failed'",
        params![project_id, item_id, sample_key, attempt_token, now],
    )?;
    if changed != 1 {
        return Err(spot_check_publication_conflict("filing", None));
    }
    Ok(attempt_token)
}

enum SpotCheckFilingStep {
    Reserved(SpotCheckFilingReservation),
    Checked { fresh: bool },
}

fn load_factory_item_for_spot_check_tx(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
) -> Result<(String, Value), DbError> {
    let (stage, raw): (String, String) = tx
        .query_row(
            "SELECT stage, item FROM factory_items WHERE id = ?1 AND project_id = ?2 LIMIT 1",
            params![item_id, project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "item_not_found",
            message: format!("Factory item {item_id} not found"),
        })?;
    let item = Value::Object(serde_json::from_str(&raw)?);
    Ok((stage, item))
}

const SPOT_CHECK_SUMMARY_PENDING_MAX: usize = 20;
const SPOT_CHECK_SUMMARY_RECENT_MAX: usize = 10;
const SPOT_CHECK_SUMMARY_WINDOW_DAYS: i64 = 30;

fn spot_check_summary_on_conn(
    conn: &Connection,
    project_id: &str,
    now: DateTime<Utc>,
) -> Result<Value, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, stage, work_key, item, created_at, updated_at FROM factory_items \
         WHERE project_id = ?1 AND json_type(item, '$.spotCheck') = 'object'",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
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
    let window_start = now - chrono::Duration::days(SPOT_CHECK_SUMMARY_WINDOW_DAYS);
    let mut pending = Vec::new();
    let mut recent = Vec::new();
    let mut problems = 0usize;
    for (id, stage, work_key, raw, created_at, updated_at) in rows {
        let Ok(mut item) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        filter_closed_unmerged_merge_checks(&mut item);
        let spot = &item["spotCheck"];
        let sampled =
            decidable_spot_check_sample(spot).and_then(|at| DateTime::parse_from_rfc3339(at).ok());
        let checked = matches!(spot["state"].as_str(), Some("looks_good" | "problem"))
            .then(|| spot["checkedAt"].as_str())
            .flatten()
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .filter(|at| *at >= window_start);
        if sampled.is_none() && checked.is_none() {
            continue;
        }
        let is_problem = spot["state"] == "problem";
        let row = json!({
            "id": id,
            "stage": stage,
            "workKey": work_key,
            "item": item,
            "createdAt": created_at,
            "updatedAt": updated_at
        });
        if let Some(at) = sampled {
            if !stage.eq_ignore_ascii_case("reverted") {
                pending.push((at, row));
            }
        } else if let Some(at) = checked {
            problems += usize::from(is_problem);
            recent.push((at, row));
        }
    }
    pending.sort_by(|a, b| b.0.cmp(&a.0));
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(json!({
        "outstanding": pending.len(),
        "checked30d": recent.len(),
        "problems30d": problems,
        "pending": pending.into_iter().take(SPOT_CHECK_SUMMARY_PENDING_MAX).map(|(_, row)| row).collect::<Vec<_>>(),
        "recent": recent.into_iter().take(SPOT_CHECK_SUMMARY_RECENT_MAX).map(|(_, row)| row).collect::<Vec<_>>()
    }))
}

fn decidable_spot_check_sample(spot: &Value) -> Option<&str> {
    pending_spot_check_sample(spot).filter(|at| DateTime::parse_from_rfc3339(at).is_ok())
}

fn apply_pending_spot_check_verdict(
    item: &mut Value,
    verdict: SpotCheckVerdict,
    note: Option<&str>,
    now: &str,
) -> Result<String, DbError> {
    let spot = item
        .get_mut("spotCheck")
        .filter(|spot| decidable_spot_check_sample(spot).is_some())
        .ok_or_else(|| DbError::Conflict {
            code: "spot_check_not_pending",
            message: "This item has no pending spot-check sample".to_string(),
        })?;
    let sampled_at = spot["sampledAt"].as_str().unwrap_or_default().to_string();
    spot["state"] = json!(verdict);
    spot["note"] = json!(note);
    spot["checkedAt"] = json!(now);
    Ok(sampled_at)
}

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

/// Canonical Dark Factory project autonomy modes.
pub const FACTORY_AUTONOMY_MODES: &[&str] =
    &["manual", "assisted", "software_factory", "dark_factory"];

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

const FACTORY_WORKER_DETACHED_REASON: &str = "no_autonomous_worker_attached";

#[derive(Debug, Clone)]
pub struct FactoryPassOutcome {
    pub action: String,
    pub state: String,
    pub executed: bool,
    pub executed_count: usize,
    pub intaken_queued: usize,
    pub intaken_ignored: usize,
    pub builds_started: usize,
    pub fallback_reason: String,
    pub worker: Value,
}

fn validate_factory_control_on_conn(
    conn: &Connection,
    project_id: &str,
    action: &str,
) -> Result<ProjectRecord, DbError> {
    let project = get_project_on_conn(conn, project_id)?;
    if project.kill_switch {
        return Err(DbError::Conflict {
            code: "project_kill_switch_active",
            message: "Project kill-switch is active; resume the project factory first".to_string(),
        });
    }
    if action == "scout" && project.autonomy_mode != "dark_factory" {
        return Err(DbError::Conflict {
            code: "not_dark_factory_mode",
            message: "Scout requires project autonomy_mode to be dark_factory".to_string(),
        });
    }
    if action == "tick"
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
    Ok(project)
}

fn count_queued_factory_items_on_conn(conn: &Connection, project_id: &str) -> Result<i64, DbError> {
    conn.query_row(
        "SELECT COUNT(*) FROM factory_items \
         WHERE project_id = ?1 AND LOWER(stage) = 'queued' \
           AND COALESCE(json_extract(item, '$.held'), 0) != 1",
        [project_id],
        |r| r.get(0),
    )
    .map_err(DbError::from)
}

fn read_factory_loop_row_on_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<(Option<String>, Option<String>), DbError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT state, loop FROM factory_loops WHERE project_id = ?1",
            [project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        Some((st, raw)) => (Some(st), Some(raw)),
        None => (None, None),
    })
}

fn write_factory_control_record_on_conn(
    tx: &Connection,
    project: &ProjectRecord,
    mut loop_obj: Value,
    outcome: &FactoryPassOutcome,
    write_worker_into_loop: bool,
    now: &str,
) -> Result<Value, DbError> {
    let project_id = project.id.as_str();
    let state = outcome.state.as_str();
    let queued_count = count_queued_factory_items_on_conn(tx, project_id)?;
    let reason = outcome.fallback_reason.clone();
    if let Some(map) = loop_obj.as_object_mut() {
        map.insert(
            "mode".to_string(),
            Value::String(project.autonomy_mode.clone()),
        );
        map.insert(
            "lastAction".to_string(),
            Value::String(outcome.action.clone()),
        );
        map.insert("lastCheckedAt".to_string(), Value::String(now.to_string()));
        map.insert("queuedCount".to_string(), Value::from(queued_count));
        map.insert("executed".to_string(), Value::Bool(outcome.executed));
        map.insert(
            "executedCount".to_string(),
            Value::from(outcome.executed_count),
        );
        map.insert(
            "intakenQueued".to_string(),
            Value::from(outcome.intaken_queued),
        );
        map.insert(
            "intakenIgnored".to_string(),
            Value::from(outcome.intaken_ignored),
        );
        map.insert(
            "buildsStarted".to_string(),
            Value::from(outcome.builds_started),
        );
        map.insert("reason".to_string(), Value::String(reason.clone()));
        if write_worker_into_loop {
            map.insert("worker".to_string(), outcome.worker.clone());
        }
    }
    let loop_json = serde_json::to_string(&loop_obj)?;
    tx.execute(
        "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
        params![project_id, state, loop_json, now],
    )?;
    append_event_on_conn(
        tx,
        None,
        "factory.loop.updated",
        &json!({
            "projectId": project_id,
            "state": state,
            "action": outcome.action,
            "executed": outcome.executed,
            "executedCount": outcome.executed_count,
            "queuedCount": queued_count
        }),
    )?;
    Ok(json!({
        "ok": true,
        "projectId": project_id,
        "state": state,
        "action": outcome.action,
        "executed": outcome.executed,
        "executedCount": outcome.executed_count,
        "queuedCount": queued_count,
        "intakenQueued": outcome.intaken_queued,
        "intakenIgnored": outcome.intaken_ignored,
        "buildsStarted": outcome.builds_started,
        "reason": reason,
        "worker": outcome.worker,
        "loop": loop_obj,
        "updatedAt": now
    }))
}

#[derive(Debug, Clone)]
pub struct FactoryItemStateRow {
    pub id: String,
    pub project_id: String,
    pub rev: i64,
    pub work_key: String,
    pub state: ItemState,
    pub created_at: String,
    pub updated_at: String,
}

impl FactoryItemStateRow {
    pub fn to_api_json(&self) -> Result<Value, DbError> {
        let item_val = factory_item_projection(&self.state)?;
        Ok(json!({
            "id": self.id,
            "projectId": self.project_id,
            "stage": self.state.stage().as_str(),
            "workKey": self.work_key,
            "rev": self.rev,
            "item": item_val,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at
        }))
    }
}

#[derive(Debug, Clone)]
pub struct FactoryLoopRow {
    pub project_id: String,
    pub state: String,
    pub loop_data: Value,
    pub updated_at: String,
}

fn factory_worker_status() -> Value {
    json!({ "attached": false, "reason": FACTORY_WORKER_DETACHED_REASON })
}

fn extract_worker_status(loop_obj: Option<&Value>) -> Value {
    if let Some(worker) = loop_obj.and_then(|v| v.get("worker"))
        && worker.get("attached").and_then(Value::as_bool).is_some()
        && worker.get("reason").and_then(Value::as_str).is_some()
    {
        return worker.clone();
    }
    factory_worker_status()
}

fn factory_item_projection(state: &ItemState) -> Result<Value, DbError> {
    let mut val = serde_json::to_value(state)?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "title".to_string(),
            Value::String(state.issue.title.clone()),
        );
    }
    Ok(val)
}

fn serialize_factory_item_state(state: &ItemState) -> Result<String, DbError> {
    Ok(serde_json::to_string(&factory_item_projection(state)?)?)
}

fn sample_observed_merge(
    tx: &Connection,
    project_id: &str,
    before: &ItemState,
    at: &str,
) -> Result<Option<Value>, DbError> {
    use af_factory_core::{HeldReason, TrustKind};
    let reason = if before.trust == Some(TrustKind::Admitted) {
        "untrusted_author"
    } else if matches!(
        before.data,
        StageData::Held {
            reason: HeldReason::TooLarge,
            ..
        }
    ) {
        "large_change"
    } else {
        return Ok(None);
    };
    let enabled: bool = tx.query_row(
        "SELECT COALESCE(json_extract(l.loop, '$.tuning.spotCheckPercent') > 0,
                         p.autonomy_mode = 'dark_factory')
         FROM projects p LEFT JOIN factory_loops l ON l.project_id = p.id WHERE p.id = ?1",
        [project_id],
        |row| row.get(0),
    )?;
    Ok(enabled.then(|| {
        let mut sample = json!({ "reason": reason, "state": "pending", "sampledAt": at });
        if let Some(pr) = before.attached_pr() {
            sample["pr"] = json!({ "number": pr.number, "url": pr.url });
        }
        sample
    }))
}

#[derive(Debug, Clone)]
pub struct FactoryReviewGateReportInput<'a> {
    pub project_id: &'a str,
    pub item_id: &'a str,
    pub run_id: &'a str,
    pub head_sha: &'a str,
    pub manifest_sha256: &'a str,
    pub report_json: &'a Value,
    pub mode: &'a str,
    pub created_at: &'a str,
}

#[derive(Debug, Clone)]
pub struct FactoryInboxNoticeInput<'a> {
    pub project_id: &'a str,
    pub item_id: &'a str,
    pub core_kind: &'a InboxKind,
    pub wire_kind: &'a str,
    pub priority: &'a str,
    pub title: &'a str,
    pub body: Option<&'a str>,
    pub pr: Option<&'a Value>,
}

fn factory_inbox_row_id(project_id: &str, item_id: &str) -> String {
    format!("factory:{project_id}:{item_id}")
}

fn append_factory_item_event_on_conn(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
    event: &ItemEvent,
    at: &str,
) -> Result<i64, DbError> {
    let next_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM factory_item_events \
         WHERE project_id = ?1 AND item_id = ?2",
        params![project_id, item_id],
        |r| r.get(0),
    )?;
    let encoded = serde_json::to_string(event)?;
    tx.execute(
        "INSERT INTO factory_item_events (project_id, item_id, seq, event, at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![project_id, item_id, next_seq, encoded, at],
    )?;
    Ok(next_seq)
}

fn parse_existing_loop_object(raw: Option<String>) -> Value {
    raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

const DIGEST_TITLES_PER_GROUP: usize = 10;

fn factory_digest_notice_body(digest: &Value) -> String {
    let groups = [
        ("완료", "shipped"),
        ("거절", "rejected"),
        ("대기", "waiting"),
    ]
    .map(|(label, key)| {
        (
            label,
            digest[key]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        )
    });
    let mut lines = vec![
        groups
            .map(|(label, entries)| format!("{label} {}건", entries.len()))
            .join(" · "),
    ];
    for (label, entries) in groups {
        lines.extend(
            entries
                .iter()
                .rev()
                .take(DIGEST_TITLES_PER_GROUP)
                .filter_map(|entry| entry["title"].as_str())
                .map(|title| format!("- {label}: {}", title.replace(['\r', '\n'], " "))),
        );
        let hidden = entries.len().saturating_sub(DIGEST_TITLES_PER_GROUP);
        if hidden > 0 {
            lines.push(format!("- {label}: 외 {hidden}건"));
        }
    }
    lines.join("\n")
}

fn factory_digest_merge_facts(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
) -> Result<(Option<Value>, Option<bool>), DbError> {
    let mut stmt = tx.prepare(
        "SELECT event FROM factory_item_events \
         WHERE project_id = ?1 AND item_id = ?2 ORDER BY seq",
    )?;
    let events = stmt
        .query_map(params![project_id, item_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let (mut pr, mut reverted) = (None, None);
    for raw in events {
        match serde_json::from_str::<ItemEvent>(&raw) {
            Ok(ItemEvent::Published { pr: found })
                if found.number > 0
                    && !found
                        .url
                        .contains(|c: char| c.is_whitespace() || c.is_control())
                    && found
                        .url
                        .strip_prefix("https://")
                        .is_some_and(|rest| !rest.is_empty()) =>
            {
                pr = Some(json!({ "number": found.number, "url": found.url, "state": "merged" }));
            }
            Ok(ItemEvent::WatchingCompleted) => reverted = Some(false),
            Ok(ItemEvent::RevertedObserved { .. }) => reverted = Some(true),
            _ => {}
        }
    }
    Ok((pr, reverted))
}

fn factory_digest_rejection_reason(raw: &str) -> Option<Value> {
    match serde_json::from_str::<ItemState>(raw).ok()?.data {
        StageData::Rejected { reason } => serde_json::to_value(reason).ok(),
        StageData::Failed { code, .. } => Some(json!(code)),
        _ => None,
    }
}

fn raise_factory_digest_notice_on_conn(
    tx: &Connection,
    project_id: &str,
    day: &str,
    digest: &Value,
    at: &str,
) -> Result<(), DbError> {
    let id = format!("inbox:factory-digest:{project_id}:{day}");
    let existed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM inbox_items WHERE id = ?1)",
        [&id],
        |r| r.get(0),
    )?;
    let changed = tx.execute(
        "INSERT INTO inbox_items ( \
            id, kind, status, priority, notify, title, body, project_id, attempts, created_at, updated_at \
         ) VALUES (?1, 'message', 'open', 'low', 'factory', ?2, ?3, ?4, 1, ?5, ?5) \
         ON CONFLICT(id) DO UPDATE SET \
            status = 'open', body = excluded.body, resolution = NULL, resolved_at = NULL, \
            attempts = CASE WHEN inbox_items.status = 'open' \
                THEN inbox_items.attempts ELSE inbox_items.attempts + 1 END, \
            updated_at = excluded.updated_at \
         WHERE inbox_items.body IS NOT excluded.body",
        params![
            id,
            format!("공장 하루 요약 ({day})"),
            factory_digest_notice_body(digest),
            project_id,
            at
        ],
    )?;
    if changed == 0 {
        return Ok(());
    }
    let item = get_inbox_item_on_conn(tx, &id)?;
    if existed {
        append_event_on_conn(
            tx,
            None,
            "inbox.updated",
            &json!({ "id": id, "status": "open", "item": item }),
        )?;
    } else {
        append_event_on_conn(tx, None, "inbox.created", &json!({ "item": item }))?;
    }
    Ok(())
}

impl DeskDb {
    /// Atomically updates `projects.autonomy_mode`, optional `projects.factory_limits`, and synchronizes `factory_loops`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_project_factory_mode(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
    ) -> Result<Value, DbError> {
        self.set_project_factory_mode_at(project_id, mode, limits, Utc::now().timestamp())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_project_factory_mode_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        enabled_at_ts: i64,
    ) -> Result<Value, DbError> {
        self.set_project_factory_mode_and_sampling_at(project_id, mode, limits, None, enabled_at_ts)
    }

    pub fn set_project_factory_mode_and_sampling_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        spot_check_percent: Option<Option<u8>>,
        enabled_at_ts: i64,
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
                let was_autonomous = matches!(
                    current_project.autonomy_mode.as_str(),
                    "software_factory" | "dark_factory"
                );
                let is_autonomous = matches!(canonical_mode, "software_factory" | "dark_factory");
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
                    if let Some(percent) = spot_check_percent {
                        let tuning = map.entry("tuning").or_insert_with(|| json!({}));
                        if let Some(object) = tuning.as_object_mut() {
                            object.insert("spotCheckPercent".into(), json!(percent));
                        } else {
                            *tuning = json!({ "spotCheckPercent": percent });
                        }
                    }
                    if let Some(lim) = limits_clone.as_ref() {
                        if lim.is_null() {
                            map.remove("limits");
                        } else {
                            map.insert("limits".to_string(), lim.clone());
                        }
                    }
                    if is_autonomous {
                        if !was_autonomous || !map.contains_key("factoryEnabledAt") {
                            map.insert(
                                "factoryEnabledAt".to_string(),
                                Value::from(enabled_at_ts),
                            );
                        }
                    } else {
                        map.remove("factoryEnabledAt");
                        map.remove("worker");
                        map.remove("workerRefusal");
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

    pub fn resume_project_factory(&self, project_id: &str) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = get_project_on_conn(tx, &pid)?;
                tx.execute(
                    "UPDATE projects SET kill_switch = 0, updated_at = ?1 WHERE id = ?2",
                    params![now, pid],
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
                    let next_resume_seq = map
                        .get("resumeSeq")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .saturating_add(1);
                    map.insert("resumeSeq".to_string(), Value::from(next_resume_seq));
                    map.insert("killSwitch".to_string(), Value::Bool(false));
                    map.insert("consecutiveFailures".to_string(), Value::from(0));
                    if map
                        .get("pausedReason")
                        .and_then(Value::as_str)
                        .is_some_and(|r| matches!(r.trim(), "failures" | "regression"))
                    {
                        map.insert("pausedReason".to_string(), Value::Null);
                    }
                }
                let next_loop_state = if loop_obj
                    .get("pausedReason")
                    .and_then(Value::as_str)
                    .is_some_and(|r| !r.trim().is_empty())
                {
                    "paused"
                } else {
                    "idle"
                };
                let loop_json = serde_json::to_string(&loop_obj)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, next_loop_state, loop_json, now],
                )?;

                let queued_rows: Vec<(String, String, i64)> = {
                    let mut stmt = tx.prepare(
                        "SELECT id, item, rev FROM factory_items \
                         WHERE project_id = ?1 AND LOWER(stage) = 'queued' \
                         ORDER BY created_at ASC, id ASC",
                    )?;
                    stmt.query_map([&pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                        .collect::<Result<Vec<_>, _>>()?
                };

                let mut resumed_items = 0usize;
                for (item_id, raw_item, current_rev) in queued_rows {
                    let Ok(current_state) = serde_json::from_str::<ItemState>(&raw_item) else {
                        continue;
                    };
                    if !matches!(
                        current_state.data,
                        StageData::Queued {
                            resume_required: true,
                            ..
                        }
                    ) {
                        continue;
                    }
                    let next_state =
                        next_factory_item_state(&current_state, ItemEvent::Resume).map_err(
                            |rejected| DbError::Conflict {
                                code: "invalid_factory_transition",
                                message: rejected.to_string(),
                            },
                        )?;
                    let next_stage = next_state.stage().as_str().to_string();
                    let next_rev = current_rev.saturating_add(1);
                    let encoded = serialize_factory_item_state(&next_state)?;
                    tx.execute(
                        "UPDATE factory_items SET stage = ?3, item = ?4, rev = ?5, updated_at = ?6 \
                         WHERE id = ?1 AND project_id = ?2 AND rev = ?7",
                        params![item_id, pid, next_stage, encoded, next_rev, now, current_rev],
                    )?;
                    append_factory_item_event_on_conn(tx, &pid, &item_id, &ItemEvent::Resume, &now)?;
                    append_event_on_conn(
                        tx,
                        None,
                        "factory.item.updated",
                        &json!({ "projectId": pid, "itemId": item_id, "stage": next_stage }),
                    )?;
                    resumed_items = resumed_items.saturating_add(1);
                }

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
                    &json!({ "projectId": pid, "state": next_loop_state, "killSwitch": false }),
                )?;
                Ok(json!({
                    "ok": true,
                    "projectId": pid,
                    "killSwitch": false,
                    "state": next_loop_state,
                    "resumedItems": resumed_items,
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
                let project = validate_factory_control_on_conn(tx, &pid, &act)?;
                let (_, existing_loop) = read_factory_loop_row_on_conn(tx, &pid)?;
                let loop_obj = parse_existing_loop_object(existing_loop);
                let worker = extract_worker_status(Some(&loop_obj));
                write_factory_control_record_on_conn(
                    tx,
                    &project,
                    loop_obj,
                    &FactoryPassOutcome {
                        action: act,
                        state: "idle".to_string(),
                        executed: false,
                        executed_count: 0,
                        intaken_queued: 0,
                        intaken_ignored: 0,
                        builds_started: 0,
                        fallback_reason: FACTORY_WORKER_DETACHED_REASON.to_string(),
                        worker,
                    },
                    false,
                    &now,
                )
            })
        })
    }

    pub fn validate_factory_control_target(
        &self,
        project_id: &str,
        action: &str,
    ) -> Result<ProjectRecord, DbError> {
        self.with_conn(|conn| validate_factory_control_on_conn(conn, project_id, action))
    }

    pub fn record_factory_pass_outcome(
        &self,
        project_id: &str,
        outcome: &FactoryPassOutcome,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let outcome = outcome.clone();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let project = get_project_on_conn(tx, &pid)?;
                let (existing_state, existing_loop) = read_factory_loop_row_on_conn(tx, &pid)?;
                let state = existing_state
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| outcome.state.clone());
                let loop_obj = parse_existing_loop_object(existing_loop);
                let reason = if outcome.executed {
                    String::new()
                } else {
                    loop_obj
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            outcome
                                .worker
                                .get("reason")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })
                        .or_else(|| {
                            loop_obj
                                .get("pausedReason")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })
                        .or_else(|| {
                            let fb = outcome.fallback_reason.trim();
                            (!fb.is_empty()).then_some(fb)
                        })
                        .unwrap_or("")
                        .to_string()
                };
                write_factory_control_record_on_conn(
                    tx,
                    &project,
                    loop_obj,
                    &FactoryPassOutcome {
                        state,
                        fallback_reason: reason,
                        ..outcome
                    },
                    true,
                    &now,
                )
            })
        })
    }

    pub fn get_factory_loop_row(
        &self,
        project_id: &str,
    ) -> Result<Option<FactoryLoopRow>, DbError> {
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            let row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT state, loop, updated_at FROM factory_loops WHERE project_id = ?1 LIMIT 1",
                    [&pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            Ok(row.map(|(state, raw, updated_at)| FactoryLoopRow {
                project_id: pid.clone(),
                state,
                loop_data: parse_existing_loop_object(Some(raw)),
                updated_at,
            }))
        })
    }

    pub fn list_factory_item_states(
        &self,
        project_id: &str,
    ) -> Result<Vec<FactoryItemStateRow>, DbError> {
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, work_key, item, rev, created_at, updated_at FROM factory_items \
                 WHERE project_id = ?1 ORDER BY created_at ASC, id ASC",
            )?;
            let rows = stmt
                .query_map([&pid], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::with_capacity(rows.len());
            for (id, work_key, raw_item, rev, created_at, updated_at) in rows {
                if let Ok(state) = serde_json::from_str::<ItemState>(&raw_item) {
                    out.push(FactoryItemStateRow {
                        id,
                        project_id: pid.clone(),
                        rev,
                        work_key,
                        state,
                        created_at,
                        updated_at,
                    });
                }
            }
            Ok(out)
        })
    }

    pub fn get_factory_item_state(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Option<FactoryItemStateRow>, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        self.with_conn(|conn| {
            let row: Option<(String, String, i64, String, String)> = conn
                .query_row(
                    "SELECT work_key, item, rev, created_at, updated_at FROM factory_items \
                     WHERE id = ?1 AND project_id = ?2 LIMIT 1",
                    params![iid, pid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((work_key, raw_item, rev, created_at, updated_at)) = row else {
                return Ok(None);
            };
            let Ok(state) = serde_json::from_str::<ItemState>(&raw_item) else {
                return Ok(None);
            };
            Ok(Some(FactoryItemStateRow {
                id: iid,
                project_id: pid,
                rev,
                work_key,
                state,
                created_at,
                updated_at,
            }))
        })
    }

    pub fn find_factory_item_state_by_work_key(
        &self,
        project_id: &str,
        work_key: &str,
    ) -> Result<Option<FactoryItemStateRow>, DbError> {
        let pid = project_id.to_string();
        let wk = work_key.to_string();
        self.with_conn(|conn| {
            let row: Option<(String, String, i64, String, String)> = conn
                .query_row(
                    "SELECT id, item, rev, created_at, updated_at FROM factory_items \
                     WHERE project_id = ?1 AND work_key = ?2 LIMIT 1",
                    params![pid, wk],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((id, raw_item, rev, created_at, updated_at)) = row else {
                return Ok(None);
            };
            let Ok(state) = serde_json::from_str::<ItemState>(&raw_item) else {
                return Ok(None);
            };
            Ok(Some(FactoryItemStateRow {
                id,
                project_id: pid,
                rev,
                work_key: wk,
                state,
                created_at,
                updated_at,
            }))
        })
    }

    pub fn insert_factory_item_state(
        &self,
        project_id: &str,
        work_key: &str,
        state: &ItemState,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, DbError> {
        let pid = project_id.to_string();
        let wk = work_key.to_string();
        let item_state = state.clone();
        let ev = event.clone();
        let ts = at.to_string();
        let stage = item_state.stage().as_str().to_string();
        let encoded = serialize_factory_item_state(&item_state)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if wk != "work" {
                    let existing_key: Option<String> = tx
                        .query_row(
                            "SELECT id FROM factory_items WHERE project_id = ?1 AND work_key = ?2 LIMIT 1",
                            params![pid, wk],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if existing_key.is_some() {
                        return Err(DbError::Conflict {
                            code: "factory_item_work_key_exists",
                            message: format!(
                                "A factory item for {wk} already exists in this project"
                            ),
                        });
                    }
                }
                tx.execute(
                    "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)",
                    params![item_state.id, pid, stage, wk, encoded, ts],
                )
                .map_err(|err| insert_factory_item_conflict(err, &item_state.id, &wk))?;
                append_factory_item_event_on_conn(tx, &pid, &item_state.id, &ev, &ts)?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": pid, "itemId": item_state.id, "stage": stage }),
                )?;
                Ok(FactoryItemStateRow {
                    id: item_state.id.clone(),
                    project_id: pid,
                    rev: 1,
                    work_key: wk,
                    state: item_state,
                    created_at: ts.clone(),
                    updated_at: ts,
                })
            })
        })
    }

    pub fn insert_factory_item_from_issue(
        &self,
        project_id: &str,
        state: &ItemState,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, DbError> {
        self.insert_factory_item_state(project_id, &state.work_key(), state, event, at)
    }

    pub fn apply_item_event(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        let ev = event.clone();
        let ts = at.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String, i64, String)> = tx
                    .query_row(
                        "SELECT work_key, item, rev, created_at FROM factory_items \
                         WHERE id = ?1 AND project_id = ?2 LIMIT 1",
                        params![iid, pid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((work_key, raw_item, current_rev, created_at)) = existing else {
                    return Err(DbError::NotFound {
                        code: "item_not_found",
                        message: format!("Factory item {iid} not found"),
                    });
                };
                if current_rev != expected_rev {
                    return Err(DbError::Conflict {
                        code: "factory_item_rev_mismatch",
                        message: format!(
                            "Factory item {iid} revision mismatch: expected {expected_rev}, actual {current_rev}"
                        ),
                    });
                }
                let mut raw: Value = serde_json::from_str(&raw_item)?;
                let previous_sample = raw.as_object_mut().and_then(|obj| obj.remove("spotCheck"));
                let current_state: ItemState = serde_json::from_value(raw)?;
                let next_state =
                    next_factory_item_state(&current_state, ev.clone()).map_err(|rejected| {
                        DbError::Conflict {
                            code: "invalid_factory_transition",
                            message: rejected.to_string(),
                        }
                    })?;
                let next_stage = next_state.stage().as_str().to_string();
                let next_rev = current_rev.saturating_add(1);
                let mut projection = factory_item_projection(&next_state)?;
                let sample = match ev {
                    ItemEvent::MergedObserved { .. } => sample_observed_merge(tx, &pid, &current_state, &ts)?,
                    ItemEvent::RevertedObserved { .. } => previous_sample.filter(|sample| sample["state"] != "pending"),
                    _ => previous_sample,
                };
                if let Some(sample) = sample {
                    projection["spotCheck"] = sample;
                }
                let encoded = serde_json::to_string(&projection)?;
                let updated = tx.execute(
                    "UPDATE factory_items SET stage = ?3, item = ?4, rev = ?5, updated_at = ?6 \
                     WHERE id = ?1 AND project_id = ?2 AND rev = ?7",
                    params![iid, pid, next_stage, encoded, next_rev, ts, expected_rev],
                )?;
                if updated != 1 {
                    return Err(DbError::Conflict {
                        code: "factory_item_rev_mismatch",
                        message: format!("Factory item {iid} changed concurrently"),
                    });
                }
                append_factory_item_event_on_conn(tx, &pid, &iid, &ev, &ts)?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": pid, "itemId": iid, "stage": next_stage }),
                )?;
                Ok(FactoryItemStateRow {
                    id: iid,
                    project_id: pid,
                    rev: next_rev,
                    work_key,
                    state: next_state,
                    created_at,
                    updated_at: ts,
                })
            })
        })
    }

    pub fn has_factory_digest_for_day(&self, project_id: &str, day: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM factory_digests WHERE project_id = ?1 AND day = ?2",
                params![project_id, day],
                |r| r.get(0),
            )?;
            Ok(count > 0)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_factory_item_events(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Vec<(i64, Value, String)>, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT seq, event, at FROM factory_item_events \
                 WHERE project_id = ?1 AND item_id = ?2 ORDER BY seq ASC",
            )?;
            let rows = stmt
                .query_map(params![pid, iid], |r| {
                    let seq: i64 = r.get(0)?;
                    let raw: String = r.get(1)?;
                    let at: String = r.get(2)?;
                    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                    Ok((seq, parsed, at))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn upsert_factory_review_gate_report(
        &self,
        input: &FactoryReviewGateReportInput<'_>,
    ) -> Result<i64, DbError> {
        let pid = input.project_id.to_string();
        let iid = input.item_id.to_string();
        let rid = input.run_id.to_string();
        let head = input.head_sha.to_string();
        let manifest_sha = input.manifest_sha256.to_string();
        let encoded_report = serde_json::to_string(input.report_json)?;
        let mode = input.mode.to_string();
        let created_at = input.created_at.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing_round: Option<i64> = tx
                    .query_row(
                        "SELECT round FROM factory_review_gate_reports \
                         WHERE project_id = ?1 AND item_id = ?2 AND run_id = ?3 AND head_sha = ?4 \
                         ORDER BY round DESC LIMIT 1",
                        params![pid, iid, rid, head],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(round) = existing_round {
                    tx.execute(
                        "UPDATE factory_review_gate_reports \
                         SET manifest_sha256 = ?6, report = ?7, mode = ?8, created_at = ?9 \
                         WHERE project_id = ?1 AND item_id = ?2 AND run_id = ?3 AND head_sha = ?4 AND round = ?5",
                        params![pid, iid, rid, head, round, manifest_sha, encoded_report, mode, created_at],
                    )?;
                    return Ok(round);
                }
                let next_round: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(round), 0) + 1 FROM factory_review_gate_reports \
                     WHERE project_id = ?1 AND item_id = ?2 AND run_id = ?3",
                    params![pid, iid, rid],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO factory_review_gate_reports \
                     (project_id, item_id, run_id, head_sha, round, manifest_sha256, report, mode, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![pid, iid, rid, head, next_round, manifest_sha, encoded_report, mode, created_at],
                )?;
                Ok(next_round)
            })
        })
    }

    pub fn list_factory_review_gate_reports(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Vec<Value>, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT run_id, head_sha, round, manifest_sha256, report, mode, created_at \
                 FROM factory_review_gate_reports \
                 WHERE project_id = ?1 AND item_id = ?2 ORDER BY round ASC, created_at ASC",
            )?;
            let rows = stmt
                .query_map(params![pid, iid], |r| {
                    let raw: String = r.get(4)?;
                    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                    Ok(json!({
                        "runId": r.get::<_, String>(0)?,
                        "headSha": r.get::<_, String>(1)?,
                        "round": r.get::<_, i64>(2)?,
                        "manifestSha256": r.get::<_, String>(3)?,
                        "report": parsed,
                        "mode": r.get::<_, String>(5)?,
                        "createdAt": r.get::<_, String>(6)?,
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn raise_factory_inbox_notice(
        &self,
        input: &FactoryInboxNoticeInput<'_>,
    ) -> Result<InboxItemRecord, DbError> {
        let id = factory_inbox_row_id(input.project_id, input.item_id);
        let pid = input.project_id.to_string();
        let iid = input.item_id.to_string();
        let wire_kind = input.wire_kind.to_string();
        let priority = input.priority.to_string();
        let title = input.title.to_string();
        let body = input.body.map(ToString::to_string);
        let resolution_json =
            serde_json::to_string(&json!({ "factoryInboxKind": input.core_kind }))?;
        let pr_json = input.pr.map(serde_json::to_string).transpose()?;
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                type ExistingInboxTuple = (
                    String,
                    String,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                    Option<String>,
                    Option<String>,
                );
                let existing: Option<ExistingInboxTuple> = tx
                    .query_row(
                        "SELECT status, kind, priority, title, body, issue, pr, resolution \
                         FROM inbox_items WHERE id = ?1 LIMIT 1",
                        [&id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                            ))
                        },
                    )
                    .optional()?;
                if let Some((st, k, prio, cur_title, cur_body, cur_issue, cur_pr, cur_resolution)) =
                    existing
                {
                    if st == "open"
                        && k == wire_kind
                        && prio == priority
                        && cur_title == title
                        && cur_body == body
                        && cur_issue.is_none()
                        && cur_pr == pr_json
                        && cur_resolution.as_deref() == Some(resolution_json.as_str())
                    {
                        return get_inbox_item_on_conn(tx, &id);
                    }
                    tx.execute(
                        "UPDATE inbox_items \
                         SET kind = ?2, status = 'open', priority = ?3, notify = 'needs_you', \
                             title = ?4, body = ?5, project_id = ?6, item_id = ?7, \
                             issue = NULL, pr = ?8, resolution = ?9, \
                             attempts = CASE WHEN status = 'open' THEN attempts ELSE attempts + 1 END, \
                             resolved_at = NULL, updated_at = ?10 \
                         WHERE id = ?1",
                        params![
                            id,
                            wire_kind,
                            priority,
                            title,
                            body,
                            pid,
                            iid,
                            pr_json,
                            resolution_json,
                            now
                        ],
                    )?;
                    let item = get_inbox_item_on_conn(tx, &id)?;
                    append_event_on_conn(
                        tx,
                        None,
                        "inbox.updated",
                        &json!({ "id": id, "status": "open", "item": item }),
                    )?;
                    return Ok(item);
                }
                tx.execute(
                    "INSERT INTO inbox_items ( \
                        id, kind, status, priority, notify, title, body, project_id, item_id, \
                        issue, pr, resolution, attempts, created_at, updated_at, resolved_at \
                     ) VALUES (?1, ?2, 'open', ?3, 'needs_you', ?4, ?5, ?6, ?7, NULL, ?8, ?9, 1, ?10, ?10, NULL)",
                    params![
                        id,
                        wire_kind,
                        priority,
                        title,
                        body,
                        pid,
                        iid,
                        pr_json,
                        resolution_json,
                        now
                    ],
                )?;
                let item = get_inbox_item_on_conn(tx, &id)?;
                append_event_on_conn(tx, None, "inbox.created", &json!({ "item": item }))?;
                Ok(item)
            })
        })
    }

    pub fn resolve_factory_inbox_notice(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<bool, DbError> {
        let id = factory_inbox_row_id(project_id, item_id);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let resolved_res = json!({ "by": "factory", "note": "resolved" }).to_string();
                let changed = tx.execute(
                    "UPDATE inbox_items SET status = 'resolved', resolved_at = ?2, resolution = ?3, updated_at = ?2 \
                     WHERE id = ?1 AND status = 'open'",
                    params![id, now, resolved_res],
                )?;
                if changed == 0 {
                    return Ok(false);
                }
                let item = get_inbox_item_on_conn(tx, &id).ok();
                append_event_on_conn(
                    tx,
                    None,
                    "inbox.updated",
                    &json!({ "id": id, "status": "resolved", "item": item }),
                )?;
                Ok(true)
            })
        })
    }

    pub fn get_open_factory_inbox_kind(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Option<InboxKind>, DbError> {
        let id = factory_inbox_row_id(project_id, item_id);
        self.with_conn(|conn| {
            let row: Option<(String, Option<String>)> = conn
                .query_row(
                    "SELECT kind, resolution FROM inbox_items WHERE id = ?1 AND status = 'open' LIMIT 1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((wire_kind, raw_resolution)) = row else {
                return Ok(None);
            };
            if let Some(parsed) = raw_resolution
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|val| val.get("factoryInboxKind").cloned())
                .and_then(|kind_val| serde_json::from_value::<InboxKind>(kind_val).ok())
            {
                return Ok(Some(parsed));
            }
            Ok((wire_kind == "pr_review").then_some(InboxKind::ReadyToMerge))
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
                append_event_on_conn(tx, None, "project.updated", &json!({ "project": updated }))?;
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
            let worker = extract_worker_status(loop_val.as_ref().and_then(|v| v.get("loop")));
            let spot_check_summary = spot_check_summary_on_conn(conn, &pid, Utc::now())?;
            Ok(json!({
                "projectId": pid,
                "loop": loop_val,
                "items": items,
                "spotCheckSummary": spot_check_summary,
                "held": held,
                "digests": digests,
                "lessons": lessons,
                "worker": worker
            }))
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn merge_factory_loop_state(
        &self,
        project_id: &str,
        state: &str,
        loop_patch: &Value,
    ) -> Result<Value, DbError> {
        self.merge_factory_loop_state_impl(project_id, state, loop_patch, None)
    }

    pub fn merge_factory_loop_state_checking_resume(
        &self,
        project_id: &str,
        expected_resume_seq: u64,
        state: &str,
        loop_patch: &Value,
        resumed_state: &str,
        resumed_loop_patch: &Value,
    ) -> Result<Value, DbError> {
        self.merge_factory_loop_state_impl(
            project_id,
            state,
            loop_patch,
            Some((expected_resume_seq, resumed_state, resumed_loop_patch)),
        )
    }

    fn merge_factory_loop_state_impl(
        &self,
        project_id: &str,
        state: &str,
        loop_patch: &Value,
        resume_fallback: Option<(u64, &str, &Value)>,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let st = state.to_string();
        let patch = loop_patch.clone();
        let fallback =
            resume_fallback.map(|(seq, rst, rpatch)| (seq, rst.to_string(), rpatch.clone()));
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<String> = tx
                    .query_row(
                        "SELECT loop FROM factory_loops WHERE project_id = ?1",
                        [&pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let mut merged = parse_existing_loop_object(existing);
                let db_resume_seq = merged
                    .get("resumeSeq")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let (chosen_state, chosen_patch) = match &fallback {
                    Some((expected_seq, r_state, r_patch)) if db_resume_seq > *expected_seq => {
                        (r_state.clone(), r_patch.clone())
                    }
                    _ => (st.clone(), patch.clone()),
                };
                if let (Some(dst), Some(src)) = (merged.as_object_mut(), chosen_patch.as_object()) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                let loop_json = serde_json::to_string(&merged)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, chosen_state, loop_json, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": chosen_state }),
                )?;
                Ok(json!({ "projectId": pid, "state": chosen_state, "loop": merged, "updatedAt": now }))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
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

    #[cfg(any(test, feature = "test-support"))]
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
                )
                .map_err(|err| work_key_conflict(err, &wk))?;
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
            let mut ev_stmt = conn.prepare(
                "SELECT seq, event, at FROM factory_item_events \
                 WHERE project_id = ?1 AND item_id = ?2 ORDER BY seq ASC",
            )?;
            let raw_events = ev_stmt
                .query_map(params![project_id, &id], |r| {
                    let seq: i64 = r.get(0)?;
                    let raw: String = r.get(1)?;
                    let at: String = r.get(2)?;
                    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                    Ok((seq, parsed, at))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let duration_report = crate::factory_duration::compute_item_stage_durations(
                &id,
                &stage,
                &item,
                &raw_events,
                &created_at,
                &updated_at,
                Utc::now().timestamp_millis(),
            );
            Ok(json!({
                "id": id,
                "projectId": project_id,
                "stage": stage,
                "workKey": work_key,
                "item": item,
                "createdAt": created_at,
                "updatedAt": updated_at,
                "stageDurations": duration_report.stage_durations,
                "totalDurationMs": duration_report.total_duration_ms
            }))
        })
    }

    pub fn record_factory_spot_check(
        &self,
        project_id: &str,
        item_id: &str,
        verdict: SpotCheckVerdict,
        note: Option<&str>,
    ) -> Result<Value, DbError> {
        let note = verdict
            .validated_note(note)
            .map_err(|message| DbError::InvalidInput {
                code: "invalid_request",
                message: message.to_string(),
            })?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (stage, mut item) =
                    load_factory_item_for_spot_check_tx(tx, project_id, item_id)?;
                let now = now_iso();
                let _ = apply_pending_spot_check_verdict(&mut item, verdict, note, &now)?;
                tx.execute(
                    "UPDATE factory_items SET item = ?3, updated_at = ?4 \
                     WHERE id = ?1 AND project_id = ?2",
                    params![item_id, project_id, serde_json::to_string(&item)?, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": project_id, "itemId": item_id, "stage": stage }),
                )?;
                filter_closed_unmerged_merge_checks(&mut item);
                Ok(item)
            })
        })
    }

    pub fn record_factory_spot_check_and_reserve_issue(
        &self,
        project_id: &str,
        item_id: &str,
        note: Option<&str>,
    ) -> Result<SpotCheckFilingReservation, DbError> {
        let normalized_note = SpotCheckVerdict::Problem
            .validated_note(note)
            .map_err(|message| DbError::InvalidInput {
                code: "invalid_request",
                message: message.to_string(),
            })?
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "A problem verdict requires a non-empty note".to_string(),
            })?
            .to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (stage, mut item) =
                    load_factory_item_for_spot_check_tx(tx, project_id, item_id)?;
                let now = now_iso();
                let sample_key = apply_pending_spot_check_verdict(
                    &mut item,
                    SpotCheckVerdict::Problem,
                    Some(&normalized_note),
                    &now,
                )?;
                let attempt_token = reserve_spot_check_publication_on_tx(
                    tx,
                    project_id,
                    item_id,
                    &sample_key,
                    &now,
                )?;
                tx.execute(
                    "UPDATE factory_items SET item = ?3, updated_at = ?4 \
                     WHERE id = ?1 AND project_id = ?2",
                    params![item_id, project_id, serde_json::to_string(&item)?, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": project_id, "itemId": item_id, "stage": stage }),
                )?;
                filter_closed_unmerged_merge_checks(&mut item);
                Ok(SpotCheckFilingReservation {
                    item,
                    sample_key,
                    note: normalized_note.clone(),
                    attempt_token,
                    reconcile_since: None,
                })
            })
        })
    }

    pub fn reserve_factory_spot_check_issue_filing(
        &self,
        project_id: &str,
        item_id: &str,
        has_repo: bool,
    ) -> Result<SpotCheckFilingReservation, DbError> {
        match self.spot_check_issue_filing_step(project_id, item_id, has_repo, false)? {
            SpotCheckFilingStep::Reserved(reservation) => Ok(reservation),
            SpotCheckFilingStep::Checked { .. } => Err(DbError::Conflict {
                code: "spot_check_issue_filing",
                message: "The follow-up issue filing was not reserved".to_string(),
            }),
        }
    }

    pub fn factory_spot_check_issue_filing_is_fresh(
        &self,
        project_id: &str,
        item_id: &str,
        has_repo: bool,
    ) -> Result<bool, DbError> {
        match self.spot_check_issue_filing_step(project_id, item_id, has_repo, true)? {
            SpotCheckFilingStep::Checked { fresh } => Ok(fresh),
            SpotCheckFilingStep::Reserved(_) => Ok(false),
        }
    }

    pub fn factory_spot_check_is_pending(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let (_, item) = load_factory_item_for_spot_check_tx(conn, project_id, item_id)?;
            Ok(item
                .get("spotCheck")
                .is_some_and(|spot| decidable_spot_check_sample(spot).is_some()))
        })
    }

    fn spot_check_issue_filing_step(
        &self,
        project_id: &str,
        item_id: &str,
        has_repo: bool,
        check_only: bool,
    ) -> Result<SpotCheckFilingStep, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (_, mut item) = load_factory_item_for_spot_check_tx(tx, project_id, item_id)?;
                let Some(spot) = item.get("spotCheck").filter(|v| v.is_object()) else {
                    return Err(DbError::Conflict {
                        code: "spot_check_not_problem",
                        message: "No spot-check verdict recorded for this item".to_string(),
                    });
                };
                if spot.get("state").and_then(Value::as_str) != Some("problem") {
                    return Err(DbError::Conflict {
                        code: "spot_check_not_problem",
                        message: "Spot-check verdict must be 'problem' to file a follow-up issue"
                            .to_string(),
                    });
                }
                if !matches!(
                    spot.get("reason").and_then(Value::as_str),
                    Some("sampled" | "untrusted_author" | "large_change")
                ) || spot
                    .get("sampledAt")
                    .and_then(Value::as_str)
                    .is_none_or(|at| DateTime::parse_from_rfc3339(at).is_err())
                {
                    return Err(DbError::Conflict {
                        code: "spot_check_not_problem",
                        message: "This spot-check has no complete sample record to file from"
                            .to_string(),
                    });
                }
                if spot.get("issue").is_some_and(|v| !v.is_null()) {
                    let sample_key = spot
                        .get("sampledAt")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("");
                    let existing =
                        load_spot_check_publication_on_tx(tx, project_id, item_id, sample_key)?;
                    return Err(spot_check_publication_conflict("filed", existing.as_ref()));
                }
                let normalized_note = SpotCheckVerdict::Problem
                    .validated_note(spot.get("note").and_then(Value::as_str))
                    .map_err(|message| DbError::InvalidInput {
                        code: "invalid_request",
                        message: message.to_string(),
                    })?
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_request",
                        message: "Spot-check problem must include a non-empty note".to_string(),
                    })?
                    .to_string();
                let sample_key = spot
                    .get("sampledAt")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_string();
                let existing =
                    load_spot_check_publication_on_tx(tx, project_id, item_id, &sample_key)?;
                if let Some(row) = existing.as_ref()
                    && row.status == "filed"
                {
                    return Err(spot_check_publication_conflict(&row.status, Some(row)));
                }
                if !has_repo {
                    return Err(DbError::Conflict {
                        code: "github_repo_not_configured",
                        message: "Project has no GitHub repository configured".to_string(),
                    });
                }
                if check_only {
                    return Ok(SpotCheckFilingStep::Checked {
                        fresh: existing.as_ref().is_none_or(|row| row.status == "failed"),
                    });
                }
                let (attempt_token, reconcile_since) = match existing {
                    Some(row) if row.status != "failed" => {
                        (row.attempt_token, Some(row.started_at))
                    }
                    _ => (
                        reserve_spot_check_publication_on_tx(
                            tx,
                            project_id,
                            item_id,
                            &sample_key,
                            &now_iso(),
                        )?,
                        None,
                    ),
                };
                filter_closed_unmerged_merge_checks(&mut item);
                Ok(SpotCheckFilingStep::Reserved(SpotCheckFilingReservation {
                    item,
                    sample_key,
                    note: normalized_note,
                    attempt_token,
                    reconcile_since,
                }))
            })
        })
    }

    pub fn complete_factory_spot_check_issue_filing(
        &self,
        project_id: &str,
        item_id: &str,
        sample_key: &str,
        attempt_token: &str,
        issue_ref: &Value,
    ) -> Result<Value, DbError> {
        enum CompleteSpotCheckOutcome {
            Applied(Value),
            StaleSample,
        }

        let issue_number = issue_ref.get("number").and_then(Value::as_i64);
        let issue_url = issue_ref.get("url").and_then(Value::as_str);
        let outcome = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (stage, mut item) =
                    load_factory_item_for_spot_check_tx(tx, project_id, item_id)?;
                let matches_current_problem_sample = item
                    .get("spotCheck")
                    .and_then(Value::as_object)
                    .is_some_and(|spot| {
                        let current_sample_key = spot
                            .get("sampledAt")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("");
                        spot.get("state").and_then(Value::as_str) == Some("problem")
                            && current_sample_key == sample_key
                    });
                if matches_current_problem_sample
                    && item["spotCheck"]
                        .get("issue")
                        .is_some_and(|v| !v.is_null())
                {
                    let existing =
                        load_spot_check_publication_on_tx(tx, project_id, item_id, sample_key)?;
                    if existing.as_ref().is_some_and(|row| row.status == "filed"
                        && row.attempt_token == attempt_token && row.issue_number == issue_number
                        && row.issue_url.as_deref() == issue_url)
                        && item["spotCheck"]["issue"] == *issue_ref {
                        filter_closed_unmerged_merge_checks(&mut item);
                        return Ok(CompleteSpotCheckOutcome::Applied(item));
                    }
                    return Err(spot_check_publication_conflict("filed", existing.as_ref()));
                }
                let now = now_iso();
                let changed = tx.execute(
                    "UPDATE factory_spot_check_publications \
                     SET status = 'filed', issue_number = ?5, issue_url = ?6, last_error = NULL, updated_at = ?7 \
                     WHERE project_id = ?1 AND item_id = ?2 AND sampled_at = ?3 \
                       AND status IN ('filing', 'uncertain') AND attempt_token = ?4",
                    params![
                        project_id,
                        item_id,
                        sample_key,
                        attempt_token,
                        issue_number,
                        issue_url,
                        now
                    ],
                )?;
                if changed != 1 {
                    let existing =
                        load_spot_check_publication_on_tx(tx, project_id, item_id, sample_key)?;
                    let status = existing.as_ref().map_or("filing", |row| row.status.as_str());
                    return Err(spot_check_publication_conflict(status, existing.as_ref()));
                }
                if !matches_current_problem_sample {
                    return Ok(CompleteSpotCheckOutcome::StaleSample);
                }
                if let Some(spot) = item.get_mut("spotCheck").and_then(Value::as_object_mut) {
                    spot.insert("issue".to_string(), issue_ref.clone());
                }
                tx.execute(
                    "UPDATE factory_items SET item = ?3, updated_at = ?4 \
                     WHERE id = ?1 AND project_id = ?2",
                    params![item_id, project_id, serde_json::to_string(&item)?, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": project_id, "itemId": item_id, "stage": stage }),
                )?;
                filter_closed_unmerged_merge_checks(&mut item);
                Ok(CompleteSpotCheckOutcome::Applied(item))
            })
        })?;
        match outcome {
            CompleteSpotCheckOutcome::Applied(item) => Ok(item),
            CompleteSpotCheckOutcome::StaleSample => Err(DbError::Conflict {
                code: "spot_check_not_problem",
                message:
                    "Spot-check sample or verdict changed before the follow-up issue was recorded"
                        .to_string(),
            }),
        }
    }

    pub fn release_factory_spot_check_issue_filing(
        &self,
        project_id: &str,
        item_id: &str,
        sample_key: &str,
        attempt_token: &str,
        definite_failure: bool,
        error_message: &str,
    ) -> Result<(), DbError> {
        let next_status = if definite_failure {
            "failed"
        } else {
            "uncertain"
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let now = now_iso();
                tx.execute(
                    "UPDATE factory_spot_check_publications \
                     SET status = ?5, last_error = ?6, updated_at = ?7 \
                     WHERE project_id = ?1 AND item_id = ?2 AND sampled_at = ?3 \
                       AND status = 'filing' AND attempt_token = ?4",
                    params![
                        project_id,
                        item_id,
                        sample_key,
                        attempt_token,
                        next_status,
                        error_message,
                        now
                    ],
                )?;
                Ok(())
            })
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
            .and_then(|s| chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
            .unwrap_or_else(|| Local::now().date_naive())
            .format("%Y-%m-%d")
            .to_string();
        let body_clone = body.clone();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT id, stage, work_key, item FROM factory_items WHERE project_id = ?1 \
                     ORDER BY created_at, id",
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
                            let (pr, reverted) = factory_digest_merge_facts(tx, &pid, iid)?;
                            shipped.push(json!({
                                "itemId": iid,
                                "title": title,
                                "pr": pr,
                                "reverted": reverted
                            }))
                        }
                        "rejected" | "failed" => rejected.push(json!({
                            "itemId": iid,
                            "title": title,
                            "stage": stage,
                            "reason": factory_digest_rejection_reason(raw)
                        })),
                        _ => waiting.push(json!({
                            "itemId": iid,
                            "title": title,
                            "stage": stage,
                            "inboxItemId": null
                        })),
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
                    "createdAt": now,
                    "spend": null,
                    "decisions": null,
                    "handled": null,
                    "spotChecks": null,
                    "lessons": null,
                    "followUps": null
                });
                if let (Some(dst), Some(src)) = (digest_val.as_object_mut(), body_clone.as_object())
                {
                    for (k, v) in src {
                        if k != "id" && k != "projectId" && k != "day" {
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
                raise_factory_digest_notice_on_conn(tx, &pid, &day, &digest_val, &now)?;
                let mut response = digest_val.clone();
                response["day"] = json!(day);
                response["createdAt"] = json!(now);
                response["digest"] = digest_val;
                Ok(response)
            })
        })
    }

    pub fn factory_scorecard_merge_targets(
        &self,
        project_id: &str,
        days: i64,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let win = load_scorecard_window(conn, project_id, days)?;
            let mut event_shas: BTreeMap<String, String> = BTreeMap::new();
            for (item_id, _, raw_ev, _) in &win.raw_events {
                if let Ok(ItemEvent::MergedObserved { sha, .. }) =
                    serde_json::from_str::<ItemEvent>(raw_ev)
                {
                    event_shas.insert(item_id.clone(), sha);
                }
            }
            let mut targets: BTreeSet<String> = BTreeSet::new();
            for row in &win.rows {
                if !win.window_item_ids.contains(&row.0) {
                    continue;
                }
                if let Some(sha) = event_shas.get(&row.0) {
                    let trimmed = sha.trim();
                    if !trimmed.is_empty() {
                        targets.insert(trimmed.to_string());
                    }
                } else {
                    let parsed: Value = serde_json::from_str(&row.3).unwrap_or_else(|_| json!({}));
                    let core_state = serde_json::from_str::<ItemState>(&row.3).ok();
                    if let Some(sha) = extract_item_merge_sha(&parsed, core_state.as_ref()) {
                        targets.insert(sha);
                    }
                }
            }
            Ok(targets.into_iter().collect())
        })
    }

    pub fn factory_scorecard_with_reverts(
        &self,
        project_id: &str,
        days: i64,
        revert_scan: &FactoryRevertScan,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let win = load_scorecard_window(conn, project_id, days)?;
            let clamped_days = win.clamped_days;
            let since = win.since;
            let since_ts = win.since_ts;
            let rows = win.rows;
            let window_item_ids = win.window_item_ids;

            let mut parsed_events_by_item: BTreeMap<String, Vec<EventRecord>> = BTreeMap::new();
            let mut raw_events_by_item: BTreeMap<String, Vec<(i64, Value, String)>> = BTreeMap::new();
            let mut run_to_item: BTreeMap<String, String> = BTreeMap::new();
            for (item_id, seq, raw_ev, at_str) in win.raw_events {
                if let Ok(ev_val) = serde_json::from_str::<Value>(&raw_ev) {
                    raw_events_by_item
                        .entry(item_id.clone())
                        .or_default()
                        .push((seq, ev_val, at_str.clone()));
                }
                let Ok(seq_u64) = u64::try_from(seq) else {
                    continue;
                };
                let Ok(event) = serde_json::from_str::<ItemEvent>(&raw_ev) else {
                    continue;
                };
                if let ItemEvent::StartAccepted { ref run } = event {
                    run_to_item.insert(run.clone(), item_id.clone());
                }
                let at_ts = parse_factory_timestamp_secs(&at_str).unwrap_or(0);
                parsed_events_by_item.entry(item_id.clone()).or_default().push(EventRecord {
                    item_id,
                    seq: seq_u64,
                    event,
                    at: at_ts,
                });
            }

            let mut work_key_to_item: BTreeMap<String, String> = BTreeMap::new();
            let mut raw_items_by_id: BTreeMap<String, (String, Value, String, String)> =
                BTreeMap::new();
            for (item_id, st, work_key, raw, updated_at, created_at) in &rows {
                if !work_key.trim().is_empty() {
                    work_key_to_item.insert(work_key.clone(), item_id.clone());
                }
                let item_val = serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!({}));
                raw_items_by_id.insert(
                    item_id.clone(),
                    (
                        st.clone(),
                        item_val,
                        created_at.clone(),
                        updated_at.clone(),
                    ),
                );
                if let Ok(state) = serde_json::from_str::<ItemState>(raw)
                    && let Some(run_id) = state.active_run()
                {
                    run_to_item.insert(run_id.to_string(), item_id.clone());
                }
            }

            let mut events_in_window: Vec<EventRecord> = Vec::new();
            let mut retried_item_ids: BTreeSet<String> = BTreeSet::new();
            let mut failed_gates_by_item: BTreeMap<String, i64> = BTreeMap::new();
            let mut merged_from_events: BTreeMap<String, MergedCommit> = BTreeMap::new();
            let mut intake_at_by_item: BTreeMap<String, i64> = BTreeMap::new();
            let mut budget_cost_by_item: BTreeMap<String, f64> = BTreeMap::new();

            for item_id in &window_item_ids {
                if let Some(ev_list) = parsed_events_by_item.get(item_id) {
                    for ev in ev_list {
                        match &ev.event {
                            ItemEvent::IssueSeen { .. } | ItemEvent::Admitted { .. }
                                if ev.at > 0 =>
                            {
                                intake_at_by_item.entry(item_id.clone()).or_insert(ev.at);
                            }
                            ItemEvent::Retry { .. } => {
                                retried_item_ids.insert(item_id.clone());
                            }
                            ItemEvent::GatesEvaluated { report, .. } if !report.passed => {
                                *failed_gates_by_item.entry(item_id.clone()).or_insert(0) += 1;
                            }
                            ItemEvent::MergedObserved { sha, .. } => {
                                merged_from_events.insert(
                                    item_id.clone(),
                                    MergedCommit {
                                        item_id: item_id.clone(),
                                        merge_sha: sha.trim().to_string(),
                                        merged_at: 0,
                                    },
                                );
                            }
                            ItemEvent::ItemBudgetExceeded { spent_usd }
                                if spent_usd.is_finite() && *spent_usd > 0.0 =>
                            {
                                let entry =
                                    budget_cost_by_item.entry(item_id.clone()).or_insert(0.0);
                                if *spent_usd > *entry {
                                    *entry = *spent_usd;
                                }
                            }
                            _ => {}
                        }
                        events_in_window.push(ev.clone());
                    }
                }
            }

            let cost_breakdown = crate::read::sum_project_effective_cost_since_breakdown(
                conn,
                self.data_dir(),
                project_id,
                &since,
            )?;

            let mut item_cost_map: BTreeMap<String, f64> = BTreeMap::new();
            let mut item_est_cost_map: BTreeMap<String, f64> = BTreeMap::new();
            let mut item_unpriced_map: BTreeMap<String, i64> = BTreeMap::new();
            for ((wk_opt, run_opt), sc) in &cost_breakdown.by_session_keys {
                let target_item = wk_opt
                    .as_deref()
                    .and_then(|wk| work_key_to_item.get(wk))
                    .or_else(|| run_opt.as_deref().and_then(|run| run_to_item.get(run)));
                if let Some(item_id) = target_item
                    && window_item_ids.contains(item_id)
                {
                    if sc.total_usd.is_finite() && sc.total_usd > 0.0 {
                        *item_cost_map.entry(item_id.clone()).or_insert(0.0) += sc.total_usd;
                    }
                    if sc.estimated_usd.is_finite() && sc.estimated_usd > 0.0 {
                        *item_est_cost_map.entry(item_id.clone()).or_insert(0.0) +=
                            sc.estimated_usd;
                    }
                    if sc.unpriced_turns > 0 {
                        *item_unpriced_map.entry(item_id.clone()).or_insert(0) += sc.unpriced_turns;
                    }
                }
            }

            let mut unledgered_cost_usd = 0.0f64;
            for (item_id, spent_usd) in &budget_cost_by_item {
                if !item_cost_map.contains_key(item_id) && *spent_usd > 0.0 {
                    item_cost_map.insert(item_id.clone(), *spent_usd);
                    unledgered_cost_usd += *spent_usd;
                }
            }

            let mut merged_commits: Vec<MergedCommit> = merged_from_events.values().cloned().collect();
            let mut merged_commit_items: BTreeSet<String> =
                merged_from_events.keys().cloned().collect();

            let mut merged_count = 0i64;
            let mut failed_count = 0i64;
            let mut first_pass = 0i64;
            let mut revise_rounds = 0i64;
            let mut reverted_item_ids: BTreeSet<String> = BTreeSet::new();
            let mut spot_checked = 0i64;
            let mut spot_problems = 0i64;
            let mut finished_summaries: Vec<ScorecardFinishedItem> = Vec::new();

            for (item_id, stage, _, raw, _, created_at) in &rows {
                if !window_item_ids.contains(item_id) {
                    continue;
                }
                let parsed: Value = serde_json::from_str(raw).unwrap_or_else(|_| json!({}));
                let core_state = serde_json::from_str::<ItemState>(raw).ok();
                let attempts = parsed.get("attempts").and_then(Value::as_i64).unwrap_or(0).max(0);
                let item_revise = attempts.max(failed_gates_by_item.get(item_id).copied().unwrap_or(0));
                let is_retried = retried_item_ids.contains(item_id)
                    || core_state.as_ref().is_some_and(|s| s.retry_count > 0)
                    || attempts > 0;
                if let Some(json_cost) = parsed
                    .get("costUsd")
                    .or_else(|| parsed.get("spentUsd"))
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    && !item_cost_map.contains_key(item_id)
                {
                    item_cost_map.insert(item_id.clone(), json_cost);
                    unledgered_cost_usd += json_cost;
                }
                if !merged_commit_items.contains(item_id)
                    && let Some(sha) = extract_item_merge_sha(&parsed, core_state.as_ref())
                {
                    merged_commits.push(MergedCommit {
                        item_id: item_id.clone(),
                        merge_sha: sha,
                        merged_at: 0,
                    });
                    merged_commit_items.insert(item_id.clone());
                }
                let builder = parse_scorecard_agent(
                    &parsed,
                    &["builderProvider", "builder_provider"],
                    &["builderModel", "builder_model"],
                    "builder",
                );
                let reviewer = parse_scorecard_agent(
                    &parsed,
                    &["reviewerProvider", "reviewer_provider"],
                    &["reviewerModel", "reviewer_model"],
                    "reviewer",
                );
                let spot_state = parsed
                    .get("spotCheck")
                    .and_then(|s| s.get("state"))
                    .and_then(Value::as_str);
                let item_spot_checked = matches!(spot_state, Some("looks_good" | "problem"));
                let item_spot_problem = spot_state == Some("problem");
                if item_spot_checked {
                    spot_checked += 1;
                }
                if item_spot_problem {
                    spot_problems += 1;
                }
                if stage == "reverted" {
                    reverted_item_ids.insert(item_id.clone());
                }
                let is_merged = stage == "merged" || stage == "shipped";
                let is_failed = stage == "failed" || stage == "rejected";
                if is_merged || is_failed {
                    revise_rounds += item_revise;
                    if is_merged {
                        merged_count += 1;
                    } else {
                        failed_count += 1;
                    }
                    let intake_at = intake_at_by_item
                        .get(item_id)
                        .copied()
                        .or_else(|| parse_factory_timestamp_secs(created_at));
                    finished_summaries.push(ScorecardFinishedItem {
                        item_id: item_id.clone(),
                        builder,
                        reviewer,
                        is_merged,
                        is_first_pass: is_merged && !is_retried && item_revise == 0,
                        revise_rounds: item_revise,
                        spot_checked: i64::from(item_spot_checked),
                        spot_problems: i64::from(item_spot_problem),
                        cost_usd: item_cost_map.get(item_id).copied().unwrap_or(0.0),
                        estimated_usd: item_est_cost_map.get(item_id).copied().unwrap_or(0.0),
                        unpriced_turns: item_unpriced_map.get(item_id).copied().unwrap_or(0),
                        intake_at,
                    });
                }
            }

            let mut resolved_merge_ts_by_item: BTreeMap<String, i64> = BTreeMap::new();
            let mut merge_ts_missing = false;
            for commit in &mut merged_commits {
                match revert_scan.merge_commit_timestamp(&commit.merge_sha) {
                    Some(ts) => {
                        commit.merged_at = ts;
                        resolved_merge_ts_by_item.insert(commit.item_id.clone(), ts);
                    }
                    None => {
                        merge_ts_missing = true;
                    }
                }
            }

            let mut inbox_stmt = conn.prepare(
                "SELECT resolved_at, updated_at FROM inbox_items \
                 WHERE project_id = ?1 \
                   AND status = 'resolved' \
                   AND (item_id IS NOT NULL OR substr(id, 1, length('factory:' || ?1 || ':')) = ('factory:' || ?1 || ':')) \
                   AND CASE WHEN resolution IS NOT NULL AND json_valid(resolution) THEN COALESCE(json_extract(resolution, '$.by'), '') ELSE '' END != 'factory'",
            )?;
            let resolved_inbox_rows = inbox_stmt
                .query_map([project_id], |r| {
                    Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut resolved_inbox_items = 0u64;
            for (resolved_at, updated_at) in resolved_inbox_rows {
                let ts_str = resolved_at.as_deref().unwrap_or(&updated_at);
                if is_timestamp_at_or_after(ts_str, since_ts, &since) {
                    resolved_inbox_items = resolved_inbox_items.saturating_add(1);
                }
            }

            let item_costs: Vec<ItemCostRecord> = item_cost_map
                .into_iter()
                .map(|(item_id, cost_usd)| ItemCostRecord { item_id, cost_usd })
                .collect();

            let (effective_scan_available, effective_scan_reason) = if !revert_scan.available {
                (false, revert_scan.reason.as_str())
            } else if merge_ts_missing {
                (false, "merge_timestamp_unknown")
            } else if let Some(scan_since) = revert_scan.scanned_since_ts
                && merged_commits
                    .iter()
                    .any(|c| c.merged_at > 0 && c.merged_at < scan_since)
            {
                (false, "git_scan_window_incomplete")
            } else {
                (true, revert_scan.reason.as_str())
            };

            let reverts_input = if effective_scan_available {
                revert_scan.reverts.as_slice()
            } else {
                &[]
            };
            let mut metrics = compute_metrics_with_extras(
                &events_in_window,
                &merged_commits,
                reverts_input,
                &item_costs,
                MetricsExtras {
                    resolved_inbox_items,
                    revise_rounds: None,
                },
            );
            if !effective_scan_available {
                metrics.revert_rate_14d = None;
            } else {
                for commit in &merged_commits {
                    let was_reverted = revert_scan.reverts.iter().any(|rev| {
                        let delta = rev.reverted_at.saturating_sub(commit.merged_at);
                        shas_match(&commit.merge_sha, &rev.reverted_sha)
                            && (0..=REVERT_WINDOW_SECONDS).contains(&delta)
                    });
                    if was_reverted {
                        reverted_item_ids.insert(commit.item_id.clone());
                    }
                }
            }
            let reverted_count = i64::try_from(reverted_item_ids.len()).unwrap_or(i64::MAX);
            for item in &mut finished_summaries {
                if item.is_first_pass && reverted_item_ids.contains(&item.item_id) {
                    item.is_first_pass = false;
                }
                if item.is_first_pass {
                    first_pass += 1;
                }
            }
            let cost_usd =
                ((cost_breakdown.total_usd + unledgered_cost_usd) * 1e9).round() / 1e9;

            let [builder_rows, reviewer_rows, pair_rows] = [
                ScorecardRowGrouping::Builders,
                ScorecardRowGrouping::Reviewers,
                ScorecardRowGrouping::Pairs,
            ]
            .map(|grouping| {
                build_scorecard_rows(
                    &finished_summaries,
                    &reverted_item_ids,
                    &resolved_merge_ts_by_item,
                    grouping,
                )
            });

            let finished_ids: Vec<String> = finished_summaries
                .iter()
                .map(|item| item.item_id.clone())
                .collect();
            let stage_durations = crate::factory_duration::compute_scorecard_stage_durations(
                &finished_ids,
                &raw_events_by_item,
                &raw_items_by_id,
                Utc::now().timestamp_millis(),
            );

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
                "pairs": pair_rows,
                "stageDurations": stage_durations,
                "metrics": serde_json::to_value(&metrics)?,
                "revertScan": {
                    "available": effective_scan_available,
                    "reason": effective_scan_reason,
                    "scannedCommits": revert_scan.scanned_commits,
                    "revertsDetected": revert_scan.reverts.len(),
                    "within14dCount": metrics.reverted_within_14d_count
                },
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
                    "reviewers": reviewer_rows,
                    "pairs": pair_rows,
                    "stageDurations": stage_durations
                }
            }))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryRevertScan {
    pub available: bool,
    pub reason: String,
    pub reverts: Vec<RevertCommit>,
    pub scanned_commits: usize,
    pub scanned_since_ts: Option<i64>,
    pub merge_commit_timestamps: BTreeMap<String, i64>,
}

impl FactoryRevertScan {
    fn make(
        available: bool,
        reason: impl Into<String>,
        reverts: Vec<RevertCommit>,
        scanned_commits: usize,
        scanned_since_ts: Option<i64>,
    ) -> Self {
        Self {
            available,
            reason: reason.into(),
            reverts,
            scanned_commits,
            scanned_since_ts,
            merge_commit_timestamps: BTreeMap::new(),
        }
    }

    pub fn ok(reverts: Vec<RevertCommit>, scanned_commits: usize) -> Self {
        Self::make(true, "ok", reverts, scanned_commits, None)
    }

    pub fn ok_since(reverts: Vec<RevertCommit>, scanned_commits: usize, since: i64) -> Self {
        Self::make(true, "ok", reverts, scanned_commits, Some(since))
    }

    pub fn empty(reason: impl Into<String>) -> Self {
        Self::make(true, reason, Vec::new(), 0, None)
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::make(false, reason, Vec::new(), 0, None)
    }

    pub fn with_merge_timestamps(mut self, timestamps: BTreeMap<String, i64>) -> Self {
        self.merge_commit_timestamps = timestamps
            .into_iter()
            .filter_map(|(s, ts)| {
                (!s.trim().is_empty()).then(|| (s.trim().to_ascii_lowercase(), ts))
            })
            .collect();
        self
    }

    pub fn merge_commit_timestamp(&self, merge_sha: &str) -> Option<i64> {
        let norm = merge_sha.trim().to_ascii_lowercase();
        if norm.len() < 7 || !norm.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if let Some(&ts) = self.merge_commit_timestamps.get(&norm) {
            return (ts > 0).then_some(ts);
        }
        let mut matched: Option<i64> = None;
        for (k, &ts) in &self.merge_commit_timestamps {
            if k.len() >= 7 && ts > 0 && (k.starts_with(&norm) || norm.starts_with(k.as_str())) {
                if matched.is_some() && matched != Some(ts) {
                    return None;
                }
                matched = Some(ts);
            }
        }
        matched
    }
}

type AgentSpec = (String, Option<String>);

struct ScorecardFinishedItem {
    item_id: String,
    builder: Option<AgentSpec>,
    reviewer: Option<AgentSpec>,
    is_merged: bool,
    is_first_pass: bool,
    revise_rounds: i64,
    spot_checked: i64,
    spot_problems: i64,
    cost_usd: f64,
    estimated_usd: f64,
    unpriced_turns: i64,
    intake_at: Option<i64>,
}

#[derive(Clone, Copy)]
enum ScorecardRowGrouping {
    Builders,
    Reviewers,
    Pairs,
}

#[derive(Default)]
struct ScorecardRowAccum {
    builder: Option<AgentSpec>,
    reviewer: Option<AgentSpec>,
    finished: i64,
    merged: i64,
    failed: i64,
    first_pass: i64,
    revise_rounds: i64,
    reverted: i64,
    spot_checked: i64,
    spot_problems: i64,
    cost_usd: f64,
    estimated_usd: f64,
    unpriced_turns: i64,
    merge_durations_ms: Vec<i64>,
}

fn extract_item_merge_sha(parsed: &Value, core_state: Option<&ItemState>) -> Option<String> {
    core_state
        .and_then(|s| match &s.data {
            StageData::Merged { merge_sha } | StageData::Watching { merge_sha, .. } => {
                Some(merge_sha.clone())
            }
            _ => None,
        })
        .or_else(|| {
            parsed
                .get("mergeSha")
                .or_else(|| parsed.get("merge_sha"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn is_valid_provider_id(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn parse_scorecard_agent(
    parsed: &Value,
    p_keys: &[&str],
    m_keys: &[&str],
    nested_key: &str,
) -> Option<AgentSpec> {
    let nested = parsed.get(nested_key);
    let raw_p = p_keys
        .iter()
        .find_map(|k| parsed.get(*k).and_then(Value::as_str))
        .or_else(|| {
            nested
                .and_then(|n| n.get("provider"))
                .and_then(Value::as_str)
        })?;
    let p = raw_p.trim().to_ascii_lowercase();
    if p == "unassigned" || !is_valid_provider_id(&p) {
        return None;
    }
    let m = m_keys
        .iter()
        .find_map(|k| parsed.get(*k).and_then(Value::as_str))
        .or_else(|| nested.and_then(|n| n.get("model")).and_then(Value::as_str))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some((p, m))
}

type ScorecardRowsVec = Vec<(String, String, String, String, String, String)>;
type ScorecardEventsVec = Vec<(String, i64, String, String)>;

struct ScorecardWindow {
    clamped_days: i64,
    since: String,
    since_ts: i64,
    rows: ScorecardRowsVec,
    raw_events: ScorecardEventsVec,
    window_item_ids: BTreeSet<String>,
}

fn load_scorecard_window(
    conn: &rusqlite::Connection,
    project_id: &str,
    days: i64,
) -> Result<ScorecardWindow, DbError> {
    let clamped_days = days.clamp(1, 365);
    let since_dt = Utc::now() - chrono::Duration::days(clamped_days);
    let since = since_dt.to_rfc3339_opts(SecondsFormat::Secs, true);
    let since_ts = since_dt.timestamp();
    let rows: ScorecardRowsVec = conn
        .prepare("SELECT id, stage, work_key, item, updated_at, created_at FROM factory_items WHERE project_id = ?1")?
        .query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let raw_events: ScorecardEventsVec = conn
        .prepare("SELECT item_id, seq, event, at FROM factory_item_events WHERE project_id = ?1 ORDER BY item_id ASC, seq ASC")?
        .query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut window_item_ids: BTreeSet<String> = rows
        .iter()
        .filter(|(_, _, _, _, updated_at, _)| {
            is_timestamp_at_or_after(updated_at, since_ts, &since)
        })
        .map(|(id, ..)| id.clone())
        .collect();
    for (id, _, _, at_str) in &raw_events {
        if is_timestamp_at_or_after(at_str, since_ts, &since) {
            window_item_ids.insert(id.clone());
        }
    }
    Ok(ScorecardWindow {
        clamped_days,
        since,
        since_ts,
        rows,
        raw_events,
        window_item_ids,
    })
}

fn agent_key_part(agent: Option<&AgentSpec>) -> String {
    match agent {
        Some((p, Some(m))) => format!("{p}:{m}"),
        Some((p, None)) => p.clone(),
        None => "none".to_string(),
    }
}

fn agent_to_json(agent: Option<&AgentSpec>) -> Value {
    match agent {
        Some((p, m)) => json!({ "provider": p, "model": m }),
        None => Value::Null,
    }
}

fn round_usd_nonneg(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else {
        (v * 1e9).round() / 1e9
    }
}

fn build_scorecard_rows(
    items: &[ScorecardFinishedItem],
    reverted_item_ids: &BTreeSet<String>,
    resolved_merge_ts_by_item: &BTreeMap<String, i64>,
    grouping: ScorecardRowGrouping,
) -> Vec<Value> {
    let mut groups: BTreeMap<String, ScorecardRowAccum> = BTreeMap::new();
    for item in items {
        let (key, builder, reviewer) = match grouping {
            ScorecardRowGrouping::Builders => (
                agent_key_part(item.builder.as_ref()),
                item.builder.clone(),
                None,
            ),
            ScorecardRowGrouping::Reviewers => (
                agent_key_part(item.reviewer.as_ref()),
                None,
                item.reviewer.clone(),
            ),
            ScorecardRowGrouping::Pairs => {
                if item.builder.is_none() && item.reviewer.is_none() {
                    continue;
                }
                let k = format!(
                    "{}->{}",
                    agent_key_part(item.builder.as_ref()),
                    agent_key_part(item.reviewer.as_ref())
                );
                (k, item.builder.clone(), item.reviewer.clone())
            }
        };
        let entry = groups.entry(key).or_insert_with(|| ScorecardRowAccum {
            builder,
            reviewer,
            ..ScorecardRowAccum::default()
        });
        entry.finished += 1;
        if item.is_merged {
            entry.merged += 1;
            if let (Some(intake), Some(merged)) =
                (item.intake_at, resolved_merge_ts_by_item.get(&item.item_id))
            {
                entry
                    .merge_durations_ms
                    .push(merged.saturating_sub(intake).max(0).saturating_mul(1000));
            }
        } else {
            entry.failed += 1;
        }
        entry.first_pass += i64::from(item.is_first_pass);
        entry.revise_rounds += item.revise_rounds;
        entry.reverted += i64::from(reverted_item_ids.contains(&item.item_id));
        entry.spot_checked += item.spot_checked;
        entry.spot_problems += item.spot_problems;
        entry.cost_usd += item.cost_usd;
        entry.estimated_usd += item.estimated_usd;
        entry.unpriced_turns += item.unpriced_turns;
    }

    let mut ordered: Vec<(String, ScorecardRowAccum)> = groups.into_iter().collect();
    ordered.sort_by(|(ka, a), (kb, b)| {
        b.finished
            .cmp(&a.finished)
            .then_with(|| b.merged.cmp(&a.merged))
            .then_with(|| ka.cmp(kb))
    });
    ordered
        .into_iter()
        .map(|(key, mut g)| {
            g.merge_durations_ms.sort_unstable();
            let n = g.merge_durations_ms.len();
            let median_merge_ms = if n == 0 {
                None
            } else if n % 2 == 1 {
                Some(g.merge_durations_ms[n / 2] as f64)
            } else {
                Some((g.merge_durations_ms[n / 2 - 1] as f64 + g.merge_durations_ms[n / 2] as f64) / 2.0)
            };
            let cost_usd = round_usd_nonneg(g.cost_usd);
            json!({
                "key": key,
                "builder": agent_to_json(g.builder.as_ref()),
                "reviewer": agent_to_json(g.reviewer.as_ref()),
                "finished": g.finished,
                "merged": g.merged,
                "failed": g.failed,
                "firstPass": g.first_pass,
                "reviseRounds": g.revise_rounds,
                "reverted": g.reverted,
                "medianMergeMs": median_merge_ms,
                "costUsd": cost_usd,
                "costPerMergeUsd": (g.merged > 0).then(|| round_usd_nonneg(cost_usd / (g.merged as f64))),
                "estimatedUsd": round_usd_nonneg(g.estimated_usd),
                "unpricedTurns": g.unpriced_turns,
                "apiEquivalent": false,
                "spotChecked": g.spot_checked,
                "spotProblems": g.spot_problems
            })
        })
        .collect()
}

fn parse_factory_timestamp_secs(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .ok()
        .map(|dt| dt.timestamp())
        .or_else(|| trimmed.parse::<i64>().ok())
}

fn is_timestamp_at_or_after(raw: &str, since_ts: i64, since_iso: &str) -> bool {
    match parse_factory_timestamp_secs(raw) {
        Some(ts) => ts >= since_ts,
        None => raw >= since_iso,
    }
}

fn insert_factory_item_conflict(err: rusqlite::Error, item_id: &str, work_key: &str) -> DbError {
    match err {
        rusqlite::Error::SqliteFailure(e, _)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY =>
        {
            DbError::Conflict {
                code: "factory_item_exists",
                message: format!("Factory item {item_id} already exists in this project"),
            }
        }
        other => work_key_conflict(other, work_key),
    }
}

fn work_key_conflict(err: rusqlite::Error, work_key: &str) -> DbError {
    match err {
        rusqlite::Error::SqliteFailure(e, _)
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            DbError::Conflict {
                code: "factory_item_work_key_exists",
                message: format!("A factory item for {work_key} already exists in this project"),
            }
        }
        other => other.into(),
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

        let state = db
            .get_factory_project_state(&proj.id)
            .expect("factory state");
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
        assert!(
            checks
                .iter()
                .all(|c| c["prNumber"] != 10 && c["prNumber"] != 11)
        );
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

        db.set_project_factory_mode(&proj.id, "autopilot", Some(&json!({ "maxConcurrent": 3 })))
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
                .create_project(
                    &json!({ "name": "Legacy Restricted", "path": dir.display().to_string() }),
                )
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
        let migrated = reopened
            .get_project(&proj_id)
            .expect("load migrated project");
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

    #[test]
    fn set_project_factory_mode_null_limits_clears_without_fallback_to_prior_limits() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Clear Limits", "path": "/tmp/clear-limits" }))
            .expect("create project");

        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0, "maxConcurrent": 2 })),
            1_764_892_800,
        )
        .expect("set initial limits");
        db.merge_factory_loop_state(
            &proj.id,
            "paused",
            &json!({ "pausedReason": "daily_budget_required" }),
        )
        .expect("seed pausedReason");

        let cleared = db
            .set_project_factory_mode_at(
                &proj.id,
                "software_factory",
                Some(&Value::Null),
                1_764_892_900,
            )
            .expect("clear limits with null");
        assert_eq!(cleared["factoryLimits"], Value::Null);
        assert!(cleared["loop"].get("limits").is_none());
        assert_eq!(cleared["loop"]["pausedReason"], "daily_budget_required");

        let reloaded = db.get_project(&proj.id).expect("reload project");
        assert_eq!(reloaded.factory_limits, None);
        let state = db.get_factory_project_state(&proj.id).expect("state");
        assert!(state["loop"]["loop"].get("limits").is_none());
        assert_eq!(
            state["loop"]["loop"]["pausedReason"],
            "daily_budget_required"
        );
    }

    #[test]
    fn resume_project_factory_clears_kill_switch_and_resumes_only_resume_required_items() {
        use af_factory_core::{IssueRef, WorkType, admit_issue};

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Resume Proj", "path": "/tmp/resume-proj" }))
            .expect("create project");
        db.set_project_kill_switch(&proj.id, true)
            .expect("activate kill switch");
        db.merge_factory_loop_state(
            &proj.id,
            "stopped",
            &json!({ "pausedReason": " failures ", "consecutiveFailures": 3 }),
        )
        .expect("seed failure pause");

        let queued_aborted = admit_issue(
            "item-ks",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 1,
                title: "Kill aborted".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_764_892_800,
            },
            true,
            WorkType::Bug,
            Some("req-1".to_string()),
        )
        .expect("admit 1");
        let building = next_factory_item_state(&queued_aborted, ItemEvent::StartInitiated)
            .expect("start initiated");
        let ks_requeued = next_factory_item_state(
            &building,
            ItemEvent::KillSwitchAborted {
                next_request_id: "req-2".to_string(),
            },
        )
        .expect("kill switch aborted");
        db.insert_factory_item_from_issue(
            &proj.id,
            &ks_requeued,
            &ItemEvent::KillSwitchAborted {
                next_request_id: "req-2".to_string(),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert ks item");

        let plain_queued = admit_issue(
            "item-plain",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 2,
                title: "Plain queued".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_764_892_801,
            },
            true,
            WorkType::Chore,
            Some("req-plain".to_string()),
        )
        .expect("admit 2");
        db.insert_factory_item_from_issue(
            &proj.id,
            &plain_queued,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Chore,
                request_id: Some("req-plain".to_string()),
            },
            "2025-12-05T00:00:01Z",
        )
        .expect("insert plain item");

        let res = db.resume_project_factory(&proj.id).expect("resume factory");
        assert_eq!(res["killSwitch"], false);
        assert_eq!(res["project"]["killSwitch"], false);
        assert!(
            !db.get_project(&proj.id)
                .expect("reload project")
                .kill_switch
        );
        assert_eq!(res["state"], "idle");
        assert_eq!(res["resumedItems"], 1);
        assert_eq!(res["loop"]["pausedReason"], Value::Null);
        assert_eq!(res["loop"]["consecutiveFailures"], 0);
        assert_eq!(
            db.get_factory_loop_row(&proj.id)
                .expect("loop row after idle resume")
                .expect("loop row present")
                .state,
            "idle"
        );

        let ks_row = db
            .get_factory_item_state(&proj.id, "item-ks")
            .expect("load ks")
            .expect("ks row");
        assert_eq!(
            ks_row.state.data,
            StageData::Queued {
                request_id: "req-2".to_string(),
                resume_required: false,
            }
        );
        assert_eq!(ks_row.rev, 2);

        let plain_row = db
            .get_factory_item_state(&proj.id, "item-plain")
            .expect("load plain")
            .expect("plain row");
        assert_eq!(plain_row.rev, 1);

        let events = db
            .list_factory_item_events(&proj.id, "item-ks")
            .expect("ks events");
        assert_eq!(events.last().expect("last event").1["type"], "resume");

        db.merge_factory_loop_state(
            &proj.id,
            "paused",
            &json!({ "pausedReason": "daily_budget" }),
        )
        .expect("seed daily_budget pause");
        let after_budget = db
            .resume_project_factory(&proj.id)
            .expect("resume preserves daily_budget");
        assert_eq!(after_budget["resumedItems"], 0);
        assert_eq!(after_budget["state"], "paused");
        assert_eq!(after_budget["loop"]["pausedReason"], "daily_budget");
        assert_eq!(
            db.get_factory_loop_row(&proj.id)
                .expect("loop row after budget resume")
                .expect("loop row present")
                .state,
            "paused"
        );

        let cur_seq = after_budget["loop"]["resumeSeq"]
            .as_u64()
            .expect("resumeSeq");
        assert!(cur_seq >= 2);
        let merged_stale = db
            .merge_factory_loop_state_checking_resume(
                &proj.id,
                cur_seq - 1,
                "paused",
                &json!({ "pausedReason": "failures", "consecutiveFailures": 3 }),
                "paused",
                &json!({ "pausedReason": "daily_budget", "consecutiveFailures": 0 }),
            )
            .expect("checking resume picks resumed fallback");
        assert_eq!(merged_stale["loop"]["pausedReason"], "daily_budget");
        assert_eq!(merged_stale["loop"]["consecutiveFailures"], 0);
        assert_eq!(merged_stale["loop"]["resumeSeq"], cur_seq);

        let merged_fresh = db
            .merge_factory_loop_state_checking_resume(
                &proj.id,
                cur_seq,
                "idle",
                &json!({ "pausedReason": Value::Null, "consecutiveFailures": 0 }),
                "paused",
                &json!({ "pausedReason": "daily_budget", "consecutiveFailures": 0 }),
            )
            .expect("matching seq writes normal patch");
        assert_eq!(merged_fresh["state"], "idle");
        assert_eq!(merged_fresh["loop"]["pausedReason"], Value::Null);
    }

    #[test]
    fn factory_review_gate_report_and_inbox_notice_round_trip() {
        use af_factory_core::{HeldReason, InboxKind, IssueRef, WorkType, admit_issue};

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Gate Inbox", "path": "/tmp/gate-inbox" }))
            .expect("create project");
        let item = admit_issue(
            "item-s7-db",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 7,
                title: "Verify gates".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: 1_764_892_800,
            },
            true,
            WorkType::Bug,
            Some("req-s7".to_string()),
        )
        .expect("admit");
        db.insert_factory_item_from_issue(
            &proj.id,
            &item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-s7".to_string()),
            },
            "2025-12-05T00:00:00Z",
        )
        .expect("insert item");

        let manifest_v1 =
            json!({ "schema": "af-review-manifest/1", "head_sha": "aaa", "ok": false });
        let id1 = db
            .upsert_factory_review_gate_report(&FactoryReviewGateReportInput {
                project_id: &proj.id,
                item_id: &item.id,
                run_id: "run-1",
                head_sha: "aaa",
                manifest_sha256: "deadbeef1",
                report_json: &manifest_v1,
                mode: "enforce",
                created_at: "2025-12-05T00:01:00Z",
            })
            .expect("upsert 1");
        let manifest_v1b =
            json!({ "schema": "af-review-manifest/1", "head_sha": "aaa", "ok": true });
        let id1b = db
            .upsert_factory_review_gate_report(&FactoryReviewGateReportInput {
                project_id: &proj.id,
                item_id: &item.id,
                run_id: "run-1",
                head_sha: "aaa",
                manifest_sha256: "deadbeef2",
                report_json: &manifest_v1b,
                mode: "enforce",
                created_at: "2025-12-05T00:02:00Z",
            })
            .expect("upsert 1b");
        assert_eq!(id1, id1b);

        let reports = db
            .list_factory_review_gate_reports(&proj.id, &item.id)
            .expect("list reports");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0]["manifestSha256"], "deadbeef2");
        assert_eq!(reports[0]["report"]["ok"], true);

        let raised = db
            .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
                project_id: &proj.id,
                item_id: &item.id,
                core_kind: &InboxKind::ReadyToMerge,
                wire_kind: "pr_review",
                priority: "normal",
                title: "병합 대기: #7 Verify gates",
                body: Some("PR #12"),
                pr: None,
            })
            .expect("raise ready");
        assert_eq!(raised.status, "open");
        assert_eq!(raised.kind, "pr_review");
        assert_eq!(raised.notify, "needs_you");
        assert_eq!(raised.issue, None);
        assert_eq!(
            raised
                .resolution
                .as_ref()
                .and_then(|r| r.get("factoryInboxKind")),
            Some(&json!({ "kind": "ready_to_merge" }))
        );
        assert_eq!(raised.attempts, 1);
        assert_eq!(
            db.get_open_factory_inbox_kind(&proj.id, &item.id)
                .expect("open kind"),
            Some(InboxKind::ReadyToMerge)
        );

        let idem = db
            .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
                project_id: &proj.id,
                item_id: &item.id,
                core_kind: &InboxKind::ReadyToMerge,
                wire_kind: "pr_review",
                priority: "normal",
                title: "병합 대기: #7 Verify gates",
                body: Some("PR #12"),
                pr: None,
            })
            .expect("idempotent raise");
        assert_eq!(idem.attempts, 1);

        assert!(
            db.resolve_factory_inbox_notice(&proj.id, &item.id)
                .expect("resolve")
        );
        assert!(
            !db.resolve_factory_inbox_notice(&proj.id, &item.id)
                .expect("resolve second")
        );
        assert_eq!(
            db.get_open_factory_inbox_kind(&proj.id, &item.id)
                .expect("closed kind"),
            None
        );

        let reopened = db
            .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
                project_id: &proj.id,
                item_id: &item.id,
                core_kind: &InboxKind::Held {
                    reason: HeldReason::ProtectedPath,
                },
                wire_kind: "conflict",
                priority: "normal",
                title: "확인 필요 (보호 경로 수정): #7 Verify gates",
                body: Some("auth/login.rs"),
                pr: None,
            })
            .expect("reopen held");
        assert_eq!(reopened.status, "open");
        assert_eq!(reopened.kind, "conflict");
        assert_eq!(reopened.issue, None);
        assert_eq!(reopened.attempts, 2);
        assert_eq!(
            db.get_open_factory_inbox_kind(&proj.id, &item.id)
                .expect("held kind"),
            Some(InboxKind::Held {
                reason: HeldReason::ProtectedPath
            })
        );
    }

    #[test]
    fn factory_scorecard_with_reverts_computes_metrics_interventions_and_missing_repo_honesty() {
        use af_factory_core::{
            BoardRunCheck, CiStatus, DiffIntegrity, GatePolicy, GateReport, IssueRef, PrRef,
            WorkType, admit_issue,
        };

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Scorecard", "path": "/tmp/sc" }))
            .expect("create project");
        let now_ts = Utc::now().timestamp();
        let at_iso = |offset_secs: i64| -> String {
            chrono::DateTime::<Utc>::from_timestamp(now_ts + offset_secs, 0)
                .expect("ts")
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        };

        let i1_init = admit_issue(
            "sc-i1",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 1,
                title: "First try".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: now_ts - 600,
            },
            true,
            WorkType::Bug,
            Some("req-sc-1".to_string()),
        )
        .expect("i1");
        let r1 = db
            .insert_factory_item_from_issue(
                &proj.id,
                &i1_init,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-sc-1".to_string()),
                },
                &at_iso(-500),
            )
            .expect("insert i1");
        let r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::StartInitiated,
                &at_iso(-480),
            )
            .expect("i1 start init");
        let r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::StartAccepted {
                    run: "run-sc-1".to_string(),
                },
                &at_iso(-470),
            )
            .expect("i1 start accepted");
        let r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::RunDone {
                    sha: "1111111111111111111111111111111111111111".to_string(),
                },
                &at_iso(-400),
            )
            .expect("i1 done");
        let r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::Published {
                    pr: PrRef {
                        number: 101,
                        url: "https://example.invalid/pr/101".to_string(),
                        head_sha: "1111111111111111111111111111111111111111".to_string(),
                    },
                },
                &at_iso(-380),
            )
            .expect("i1 pub");
        let r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::GatesEvaluated {
                    report: GateReport {
                        passed: true,
                        head_sha: "1111111111111111111111111111111111111111".to_string(),
                        reviewable_lines: 42,
                        reviewable_files: 2,
                        protected_paths: vec![],
                        diff_integrity: DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: vec![],
                    },
                    at: now_ts - 350,
                },
                &at_iso(-350),
            )
            .expect("i1 gates");
        let r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::CiObserved {
                    status: CiStatus::Green,
                },
                &at_iso(-300),
            )
            .expect("i1 ci");
        let merge_sha_1 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let _r1 = db
            .apply_item_event(
                &proj.id,
                &r1.id,
                r1.rev,
                &ItemEvent::MergedObserved {
                    sha: merge_sha_1.to_string(),
                    watch_main_ci: false,
                    at: now_ts - 200,
                },
                &at_iso(-200),
            )
            .expect("i1 merged");

        let i2_init = admit_issue(
            "sc-i2",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 2,
                title: "Admitted and retried".to_string(),
                author: "stranger".to_string(),
                labels: vec![],
                created_at: now_ts - 900,
            },
            false,
            WorkType::Feature,
            None,
        )
        .expect("i2");
        let r2 = db
            .insert_factory_item_from_issue(
                &proj.id,
                &i2_init,
                &ItemEvent::IssueSeen {
                    trusted: false,
                    work_type: WorkType::Feature,
                    request_id: None,
                },
                &at_iso(-850),
            )
            .expect("insert i2");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::Admitted {
                    by: "owner".to_string(),
                    work_type: WorkType::Feature,
                    request_id: "req-sc-2".to_string(),
                },
                &at_iso(-800),
            )
            .expect("i2 admitted");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::StartInitiated,
                &at_iso(-750),
            )
            .expect("i2 start");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::RunEnded {
                    outcome: af_factory_core::RunEndOutcome::Failed,
                    code: Some("review_limit".to_string()),
                },
                &at_iso(-700),
            )
            .expect("i2 failed");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::Retry {
                    new_request_id: "req-sc-2b".to_string(),
                    board_check: BoardRunCheck::Unchecked,
                },
                &at_iso(-650),
            )
            .expect("i2 retry");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::StartInitiated,
                &at_iso(-620),
            )
            .expect("i2 restart before ks");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::KillSwitchAborted {
                    next_request_id: "req-sc-2c".to_string(),
                },
                &at_iso(-600),
            )
            .expect("i2 ks");
        let r2 = db
            .apply_item_event(&proj.id, &r2.id, r2.rev, &ItemEvent::Resume, &at_iso(-550))
            .expect("i2 resume");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::StartInitiated,
                &at_iso(-500),
            )
            .expect("i2 restart");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::StartAccepted {
                    run: "run-sc-2".to_string(),
                },
                &at_iso(-480),
            )
            .expect("i2 accepted");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::RunDone {
                    sha: "2222222222222222222222222222222222222222".to_string(),
                },
                &at_iso(-420),
            )
            .expect("i2 done");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::Published {
                    pr: PrRef {
                        number: 102,
                        url: "https://example.invalid/pr/102".to_string(),
                        head_sha: "2222222222222222222222222222222222222222".to_string(),
                    },
                },
                &at_iso(-410),
            )
            .expect("i2 pub");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::GatesEvaluated {
                    report: GateReport {
                        passed: true,
                        head_sha: "2222222222222222222222222222222222222222".to_string(),
                        reviewable_lines: 18,
                        reviewable_files: 1,
                        protected_paths: vec![],
                        diff_integrity: DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: vec![],
                    },
                    at: now_ts - 405,
                },
                &at_iso(-405),
            )
            .expect("i2 gates");
        let r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::CiObserved {
                    status: CiStatus::NoneAfterGrace,
                },
                &at_iso(-400),
            )
            .expect("i2 ci");
        let _r2 = db
            .apply_item_event(
                &proj.id,
                &r2.id,
                r2.rev,
                &ItemEvent::MergedObserved {
                    sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                    watch_main_ci: false,
                    at: now_ts - 100,
                },
                &at_iso(-100),
            )
            .expect("i2 merged");

        let inbox = db
            .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
                project_id: &proj.id,
                item_id: "sc-i2",
                core_kind: &InboxKind::ReadyToMerge,
                wire_kind: "pr_review",
                priority: "normal",
                title: "Ready PR #102",
                body: None,
                pr: None,
            })
            .expect("raise inbox");
        let resolved = db
            .mutate_inbox_items(
                &[inbox.id],
                "resolved",
                Some(&json!({ "note": "human merged" })),
            )
            .expect("resolve inbox by human");
        assert_eq!(resolved, 1);

        let auto_inbox = db
            .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
                project_id: &proj.id,
                item_id: "sc-i1",
                core_kind: &InboxKind::ReadyToMerge,
                wire_kind: "pr_review",
                priority: "normal",
                title: "Ready PR #101",
                body: None,
                pr: None,
            })
            .expect("raise auto inbox");
        assert!(
            db.resolve_factory_inbox_notice(&proj.id, "sc-i1")
                .expect("factory auto resolve")
        );
        let _ = auto_inbox;

        let _unused = GatePolicy::default();

        let merge_ts_map = BTreeMap::from([
            (merge_sha_1.to_string(), now_ts - 200),
            (
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                now_ts - 100,
            ),
        ]);
        let scan_ok = FactoryRevertScan::ok(
            vec![RevertCommit {
                reverted_sha: merge_sha_1.to_string(),
                reverted_at: now_ts - 50,
            }],
            4,
        )
        .with_merge_timestamps(merge_ts_map);
        let sc = db
            .factory_scorecard_with_reverts(&proj.id, 30, &scan_ok)
            .expect("scorecard ok");
        assert_eq!(sc["merged"], 2);
        assert_eq!(sc["finished"], 2);
        assert_eq!(sc["firstPass"], 0);
        assert_eq!(sc["scorecard"]["firstPass"], 0);
        assert_eq!(sc["reviseRounds"], 0);
        assert_eq!(sc["reverted"], 1);
        assert_eq!(sc["revertScan"]["available"], true);
        assert_eq!(sc["revertScan"]["scannedCommits"], 4);
        assert_eq!(sc["revertScan"]["within14dCount"], 1);
        assert_eq!(sc["metrics"]["merged_count"], 2);
        assert_eq!(sc["metrics"]["reverted_within_14d_count"], 1);
        assert_eq!(sc["metrics"]["revert_rate_14d"], 0.5);
        assert_eq!(sc["metrics"]["first_try_ready_count"], 1);
        assert_eq!(sc["metrics"]["first_try_pass_rate"], 0.5);
        assert_eq!(sc["metrics"]["resolved_inbox_items"], 1);
        assert_eq!(sc["metrics"]["human_interventions"], 4);
        assert_eq!(sc["metrics"]["total_reviewable_lines"], 60);
        assert_eq!(sc["metrics"]["total_reviewable_files"], 3);
        assert_eq!(sc["metrics"]["revise_rounds"], Value::Null);
        assert_eq!(sc["metrics"]["median_intake_to_ready_seconds"], 325);

        let scan_no_ts = FactoryRevertScan::ok(
            vec![RevertCommit {
                reverted_sha: merge_sha_1.to_string(),
                reverted_at: now_ts - 50,
            }],
            4,
        );
        let sc_unknown_ts = db
            .factory_scorecard_with_reverts(&proj.id, 30, &scan_no_ts)
            .expect("scorecard missing merge timestamp");
        assert_eq!(sc_unknown_ts["reverted"], 0);
        assert_eq!(sc_unknown_ts["revertScan"]["available"], false);
        assert_eq!(
            sc_unknown_ts["revertScan"]["reason"],
            "merge_timestamp_unknown"
        );
        assert_eq!(sc_unknown_ts["metrics"]["revert_rate_14d"], Value::Null);

        let scan_missing = FactoryRevertScan::unavailable("repo_missing");
        let sc_missing = db
            .factory_scorecard_with_reverts(&proj.id, 30, &scan_missing)
            .expect("scorecard missing");
        assert_eq!(sc_missing["reverted"], 0);
        assert_eq!(sc_missing["revertScan"]["available"], false);
        assert_eq!(sc_missing["revertScan"]["reason"], "repo_missing");
        assert_eq!(sc_missing["metrics"]["revert_rate_14d"], Value::Null);
    }

    #[test]
    fn factory_scorecard_sums_multi_run_ledger_costs_excludes_out_of_window_and_guards_corrupt_inbox_json()
     {
        use af_factory_core::{BoardRunCheck, IssueRef, WorkType, admit_issue};

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Cost MultiRun", "path": "/tmp/cmr" }))
            .expect("create project");
        let now_ts = Utc::now().timestamp();
        let at_iso = |offset_secs: i64| -> String {
            chrono::DateTime::<Utc>::from_timestamp(now_ts + offset_secs, 0)
                .expect("ts")
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        };

        let active_init = admit_issue(
            "cmr-active",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 10,
                title: "Retried multi-run".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: now_ts - 500,
            },
            true,
            WorkType::Bug,
            Some("req-cmr-1".to_string()),
        )
        .expect("active");
        let r = db
            .insert_factory_item_from_issue(
                &proj.id,
                &active_init,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Bug,
                    request_id: Some("req-cmr-1".to_string()),
                },
                &at_iso(-400),
            )
            .expect("insert active");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::StartInitiated,
                &at_iso(-380),
            )
            .expect("start 1");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::StartAccepted {
                    run: "run-cmr-1".to_string(),
                },
                &at_iso(-370),
            )
            .expect("accept 1");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::RunEnded {
                    outcome: af_factory_core::RunEndOutcome::Failed,
                    code: Some("review_limit".to_string()),
                },
                &at_iso(-350),
            )
            .expect("end 1");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::Retry {
                    new_request_id: "req-cmr-2".to_string(),
                    board_check: BoardRunCheck::Unchecked,
                },
                &at_iso(-320),
            )
            .expect("retry");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::StartInitiated,
                &at_iso(-300),
            )
            .expect("start 2");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::StartAccepted {
                    run: "run-cmr-2".to_string(),
                },
                &at_iso(-290),
            )
            .expect("accept 2");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::RunDone {
                    sha: "1111111111111111111111111111111111111111".to_string(),
                },
                &at_iso(-250),
            )
            .expect("done");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::Published {
                    pr: af_factory_core::PrRef {
                        number: 201,
                        url: "https://example.invalid/pr/201".to_string(),
                        head_sha: "1111111111111111111111111111111111111111".to_string(),
                    },
                },
                &at_iso(-240),
            )
            .expect("published");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::GatesEvaluated {
                    report: af_factory_core::GateReport {
                        passed: true,
                        head_sha: "1111111111111111111111111111111111111111".to_string(),
                        reviewable_lines: 10,
                        reviewable_files: 1,
                        protected_paths: vec![],
                        diff_integrity: af_factory_core::DiffIntegrity::Complete,
                        failure_reason: None,
                        comment_policy_violations: 0,
                        comment_policy_summary: vec![],
                    },
                    at: now_ts - 230,
                },
                &at_iso(-230),
            )
            .expect("gates");
        let r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::CiObserved {
                    status: af_factory_core::CiStatus::Green,
                },
                &at_iso(-220),
            )
            .expect("ci");
        let _r = db
            .apply_item_event(
                &proj.id,
                &r.id,
                r.rev,
                &ItemEvent::MergedObserved {
                    sha: "cccccccccccccccccccccccccccccccccccccccc".to_string(),
                    watch_main_ci: false,
                    at: now_ts - 200,
                },
                &at_iso(-200),
            )
            .expect("merged");

        let old_ts = at_iso(-40 * 86_400);
        let old_init = admit_issue(
            "cmr-old",
            IssueRef {
                repo: "acme/demo".to_string(),
                number: 99,
                title: "Old out of window".to_string(),
                author: "maintainer".to_string(),
                labels: vec![],
                created_at: now_ts - 45 * 86_400,
            },
            true,
            WorkType::Chore,
            Some("req-cmr-old".to_string()),
        )
        .expect("old");
        let ro = db
            .insert_factory_item_from_issue(
                &proj.id,
                &old_init,
                &ItemEvent::IssueSeen {
                    trusted: true,
                    work_type: WorkType::Chore,
                    request_id: Some("req-cmr-old".to_string()),
                },
                &old_ts,
            )
            .expect("insert old");
        let ro = db
            .apply_item_event(
                &proj.id,
                &ro.id,
                ro.rev,
                &ItemEvent::StartInitiated,
                &old_ts,
            )
            .expect("old start");
        let _ro = db
            .apply_item_event(
                &proj.id,
                &ro.id,
                ro.rev,
                &ItemEvent::StartAccepted {
                    run: "run-cmr-old".to_string(),
                },
                &old_ts,
            )
            .expect("old accept");

        db.with_conn(|conn| {
            let now_s = at_iso(-100);
            for (sid, work_key, af_run) in [
                ("sess-1", "", Some("run-cmr-1")),
                ("sess-2", &active_init.work_key(), Some("run-cmr-2")),
                ("sess-old", &old_init.work_key(), Some("run-cmr-old")),
            ] {
                conn.execute(
                    "INSERT INTO sessions (
                        id, project_id, role, started_by, purpose, work_key, scope, provider,
                        autonomy, status, cwd, created_at, updated_at, af_run
                    ) VALUES (?1, ?2, 'builder', 'factory', 'build', ?3, 'write', 'claude', 'full', 'done', '/tmp/cmr', ?4, ?4, ?5)",
                    params![sid, proj.id, work_key, now_s, af_run],
                )?;
            }
            for (sid, tid, usd) in [
                ("sess-1", "turn-1", 1.25f64),
                ("sess-2", "turn-1", 2.50f64),
                ("sess-old", "turn-1", 9.00f64),
            ] {
                conn.execute(
                    "INSERT INTO usage_ledger (
                        session_id, turn_id, thread_id, project_id, provider, model, role, source,
                        reported_cost_usd, ts, updated_at
                    ) VALUES (?1, ?2, 'th-1', ?3, 'claude', 'claude-sonnet-4-5', 'builder', 'factory', ?4, ?5, ?5)",
                    params![sid, tid, proj.id, usd, now_s],
                )?;
            }
            conn.execute(
                "INSERT INTO inbox_items (
                    id, kind, status, priority, title, project_id, item_id, created_at, updated_at, resolved_at, resolution
                ) VALUES (?1, 'pr_review', 'resolved', 'normal', 'Legacy bad json', ?2, ?3, ?4, ?4, ?4, 'not-valid-json')",
                params![
                    format!("factory:{}:{}", proj.id, active_init.id),
                    proj.id,
                    active_init.id,
                    now_s
                ],
            )?;
            Ok(())
        })
        .expect("seed ledger and corrupt inbox");

        let cmr_ts = BTreeMap::from([(
            "cccccccccccccccccccccccccccccccccccccccc".to_string(),
            now_ts - 200,
        )]);
        let scan_ok = FactoryRevertScan::ok_since(vec![], 2, now_ts - 10_000)
            .with_merge_timestamps(cmr_ts.clone());
        let sc = db
            .factory_scorecard_with_reverts(&proj.id, 7, &scan_ok)
            .expect("scorecard multi-run");
        assert_eq!(sc["metrics"]["total_items"], 1);
        assert_eq!(sc["metrics"]["resolved_inbox_items"], 1);
        assert_eq!(sc["metrics"]["human_interventions"], 2);
        let item_total_cost = sc["metrics"]["total_cost_usd"]
            .as_f64()
            .expect("total_cost_usd");
        assert!(
            (item_total_cost - 3.75).abs() < 1e-9,
            "expected 3.75 (1.25 + 2.50 without double-counting or old item), got {item_total_cost}"
        );
        let project_cost = sc["costUsd"].as_f64().expect("costUsd");
        assert!(
            (project_cost - 12.75).abs() < 1e-9,
            "expected 12.75 project effective cost, got {project_cost}"
        );

        let incomplete_scan =
            FactoryRevertScan::ok_since(vec![], 2, now_ts - 100).with_merge_timestamps(cmr_ts);
        let sc_inc = db
            .factory_scorecard_with_reverts(&proj.id, 7, &incomplete_scan)
            .expect("scorecard incomplete scan");
        assert_eq!(sc_inc["revertScan"]["available"], false);
        assert_eq!(sc_inc["revertScan"]["reason"], "git_scan_window_incomplete");
        assert_eq!(sc_inc["metrics"]["revert_rate_14d"], Value::Null);
    }

    #[test]
    fn factory_scorecard_populates_contract_rows_and_merge_targets() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Rows Parity", "path": "/tmp/rp" }))
            .expect("create project");
        let now_ts = Utc::now().timestamp();
        let sha1 = "1111111111111111111111111111111111111111";
        let sha2 = "2222222222222222222222222222222222222222";

        db.upsert_factory_item(
            &proj.id,
            Some("rp-1"),
            "merged",
            "issue-1",
            &json!({
                "id": "rp-1",
                "workKey": "issue-1",
                "stage": "merged",
                "mergeSha": sha1,
                "builderProvider": "claude",
                "builderModel": "claude-sonnet-4-5",
                "reviewerProvider": "codex",
                "reviewerModel": "gpt-5",
                "attempts": 0,
                "costUsd": 1.5,
                "spotCheck": { "state": "looks_good", "note": "ok" }
            }),
        )
        .expect("seed rp-1");
        db.upsert_factory_item(
            &proj.id,
            Some("rp-2"),
            "merged",
            "issue-2",
            &json!({
                "id": "rp-2",
                "workKey": "issue-2",
                "stage": "merged",
                "mergeSha": sha2,
                "builderProvider": "claude",
                "builderModel": "claude-sonnet-4-5",
                "reviewerProvider": "codex",
                "reviewerModel": "gpt-5",
                "attempts": 0,
                "costUsd": 2.5,
                "spotCheck": { "state": "problem", "note": "reverted" }
            }),
        )
        .expect("seed rp-2");
        db.upsert_factory_item(
            &proj.id,
            Some("rp-3"),
            "merged",
            "issue-3",
            &json!({
                "id": "rp-3",
                "workKey": "issue-3",
                "stage": "merged",
                "builderProvider": "codex",
                "reviewerProvider": "claude",
                "attempts": 2,
                "costUsd": 1.0
            }),
        )
        .expect("seed rp-3");

        let targets = db
            .factory_scorecard_merge_targets(&proj.id, 30)
            .expect("merge targets");
        assert_eq!(targets, vec![sha1.to_string(), sha2.to_string()]);

        let scan = FactoryRevertScan::ok_since(
            vec![RevertCommit {
                reverted_sha: sha2.to_string(),
                reverted_at: now_ts - 86_400,
            }],
            4,
            now_ts - 700_000,
        )
        .with_merge_timestamps(BTreeMap::from([
            (sha1.to_string(), now_ts + 200),
            (sha2.to_string(), now_ts - 172_800),
        ]));
        let sc = db
            .factory_scorecard_with_reverts(&proj.id, 30, &scan)
            .expect("scorecard rows");
        assert_eq!(sc["firstPass"], 1);
        assert_eq!(sc["scorecard"]["firstPass"], 1);
        let builders = sc["builders"].as_array().expect("builders");
        let reviewers = sc["reviewers"].as_array().expect("reviewers");
        let pairs = sc["pairs"].as_array().expect("pairs");
        assert_eq!(builders.len(), 2);
        assert_eq!(reviewers.len(), 2);
        assert_eq!(pairs.len(), 2);

        let row = &pairs[0];
        assert_eq!(row["builder"]["provider"], "claude");
        assert_eq!(row["builder"]["model"], "claude-sonnet-4-5");
        assert_eq!(row["reviewer"]["provider"], "codex");
        assert_eq!(row["reviewer"]["model"], "gpt-5");
        assert_eq!(builders[0]["reviewer"], Value::Null);
        assert_eq!(reviewers[0]["builder"], Value::Null);
        assert_eq!(row["finished"], 2);
        assert_eq!(row["merged"], 2);
        assert_eq!(row["failed"], 0);
        assert_eq!(row["firstPass"], 1);
        assert_eq!(row["reviseRounds"], 0);
        assert_eq!(row["reverted"], 1);
        assert!(row["medianMergeMs"].as_f64().is_some_and(|v| v >= 0.0));
        assert_eq!(row["costUsd"], 4.0);
        assert_eq!(row["costPerMergeUsd"], 2.0);
        assert_eq!(row["estimatedUsd"], 0.0);
        assert_eq!(row["unpricedTurns"], 0);
        assert_eq!(row["apiEquivalent"], false);
        assert_eq!(row["spotChecked"], 2);
        assert_eq!(row["spotProblems"], 1);
        assert_eq!(pairs[1]["reviseRounds"], 2);
        assert_eq!(pairs[1]["firstPass"], 0);
    }

    #[test]
    fn watched_spot_check_keeps_decisions_and_drops_reverted_pending_samples() {
        use af_factory_core::{IssueRef, PrRef, TrustKind, WorkType};
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).unwrap();
        let (p, _) = db
            .create_project(&json!({"name":"Watch","path":"/tmp/spot-watch"}))
            .unwrap();
        db.set_project_factory_mode_and_sampling_at(
            &p.id,
            "software_factory",
            None,
            Some(Some(10)),
            0,
        )
        .unwrap();
        let ts = "2026-12-08T00:00:00Z";
        for (n, (complete, decided)) in [(true, false), (true, true), (false, false), (false, true)]
            .into_iter()
            .enumerate()
        {
            let mut state = ItemState::candidate(
                format!("watch-{n}"),
                IssueRef {
                    repo: "acme/demo".into(),
                    number: n as u64 + 1,
                    title: "Watch".into(),
                    author: "outside".into(),
                    labels: vec![],
                    created_at: 0,
                },
            );
            state.trust = Some(TrustKind::Admitted);
            state.data = StageData::Ready {
                run: "run".into(),
                done_sha: "abc".into(),
                head_sha: "abc".into(),
                pr: PrRef {
                    number: 8,
                    url: "https://github.com/acme/demo/pull/8".into(),
                    head_sha: "abc".into(),
                },
            };
            let initial = db
                .insert_factory_item_from_issue(
                    &p.id,
                    &state,
                    &ItemEvent::IssueSeen {
                        trusted: false,
                        work_type: WorkType::Bug,
                        request_id: None,
                    },
                    ts,
                )
                .unwrap();
            let watched = db
                .apply_item_event(
                    &p.id,
                    &initial.id,
                    initial.rev,
                    &ItemEvent::MergedObserved {
                        sha: "abc".into(),
                        watch_main_ci: true,
                        at: 0,
                    },
                    ts,
                )
                .unwrap();
            let read =
                || db.get_factory_item(&p.id, &initial.id).unwrap()["item"]["spotCheck"].clone();
            assert_eq!(read()["state"], "pending");
            if decided {
                db.record_factory_spot_check(
                    &p.id,
                    &initial.id,
                    SpotCheckVerdict::Problem,
                    Some("watch finding"),
                )
                .unwrap();
            }
            let before = read();
            let event = if complete {
                ItemEvent::WatchingCompleted
            } else {
                ItemEvent::RevertedObserved { revert_pr: 11 }
            };
            db.apply_item_event(&p.id, &initial.id, watched.rev, &event, ts)
                .unwrap();
            if complete || decided {
                assert_eq!(read(), before);
            } else {
                assert!(read().is_null());
            }
        }
    }

    #[test]
    fn spot_check_summary_counts_every_item_beyond_the_listed_window() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "SpotSummary", "path": "/tmp/spot-summary" }))
            .expect("create project");
        let recent_at = (Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let old_at = (Utc::now() - chrono::Duration::days(40)).to_rfc3339();
        for (id, stage, spot) in [
            (
                "problem-early",
                "merged",
                json!({ "state": "problem", "reason": "sampled", "sampledAt": "2026-12-01T00:00:00Z", "checkedAt": recent_at, "note": "bug", "issue": null }),
            ),
            (
                "pending-live",
                "merged",
                json!({ "state": "pending", "reason": "large_change", "sampledAt": "2026-12-02T00:00:00Z" }),
            ),
            (
                "pending-reverted",
                "reverted",
                json!({ "state": "pending", "reason": "sampled", "sampledAt": "2026-12-03T00:00:00Z" }),
            ),
            (
                "pending-bad-time",
                "merged",
                json!({ "state": "pending", "reason": "sampled", "sampledAt": "invalid" }),
            ),
            (
                "checked-old",
                "merged",
                json!({ "state": "looks_good", "reason": "sampled", "sampledAt": "2026-10-01T00:00:00Z", "checkedAt": old_at }),
            ),
        ] {
            db.upsert_factory_item(
                &proj.id,
                Some(id),
                stage,
                &format!("issue:{id}"),
                &json!({ "id": id, "title": id, "spotCheck": spot }),
            )
            .unwrap();
        }
        for n in 0..205 {
            let id = format!("filler-{n}");
            db.upsert_factory_item(
                &proj.id,
                Some(&id),
                "merged",
                &format!("issue:{id}"),
                &json!({ "id": id }),
            )
            .unwrap();
        }
        let state = db.get_factory_project_state(&proj.id).unwrap();
        assert_eq!(state["items"].as_array().unwrap().len(), 200);
        let summary = &state["spotCheckSummary"];
        assert_eq!(summary["outstanding"], 1);
        assert_eq!(summary["checked30d"], 1);
        assert_eq!(summary["problems30d"], 1);
        assert_eq!(summary["pending"][0]["id"], "pending-live");
        assert_eq!(summary["recent"][0]["id"], "problem-early");
        assert_eq!(summary["recent"][0]["item"]["spotCheck"]["note"], "bug");
    }

    #[test]
    fn spot_check_db_rejects_bom_notes_and_persists_publication_state() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "SpotDb", "path": "/tmp/spot-db" }))
            .expect("create project");
        let pending = json!({
            "state": "pending",
            "reason": "sampled",
            "sampledAt": "2026-12-08T00:00:00Z"
        });
        db.upsert_factory_item(
            &proj.id,
            Some("item-bom"),
            "merged",
            "issue:1",
            &json!({ "id": "item-bom", "spotCheck": pending }),
        )
        .unwrap();
        for blank in ["", " \t ", "\u{FEFF}", "\u{FEFF}\u{200B} "] {
            let err = db
                .record_factory_spot_check(
                    &proj.id,
                    "item-bom",
                    SpotCheckVerdict::Problem,
                    Some(blank),
                )
                .unwrap_err();
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_request",
                    ..
                }
            ));
            let err2 = db
                .record_factory_spot_check_and_reserve_issue(&proj.id, "item-bom", Some(blank))
                .unwrap_err();
            assert!(matches!(
                err2,
                DbError::InvalidInput {
                    code: "invalid_request",
                    ..
                }
            ));
        }

        db.upsert_factory_item(
            &proj.id,
            Some("legacy-bom"),
            "merged",
            "issue:2",
            &json!({
                "id": "legacy-bom",
                "spotCheck": {
                    "state": "problem",
                    "reason": "sampled",
                    "sampledAt": "2026-12-08T00:00:00Z",
                    "note": "\u{FEFF}",
                    "issue": null
                }
            }),
        )
        .unwrap();
        let legacy_err = db
            .reserve_factory_spot_check_issue_filing(&proj.id, "legacy-bom", true)
            .unwrap_err();
        assert!(matches!(
            legacy_err,
            DbError::InvalidInput {
                code: "invalid_request",
                ..
            }
        ));

        for (id, spot) in [
            (
                "legacy-no-sample",
                json!({ "state": "problem", "note": "real problem" }),
            ),
            (
                "legacy-no-reason",
                json!({ "state": "problem", "sampledAt": "2026-12-08T00:00:00Z", "note": "real problem" }),
            ),
            (
                "legacy-bad-sample",
                json!({ "state": "problem", "reason": "sampled", "sampledAt": "invalid", "note": "real problem" }),
            ),
            (
                "legacy-empty-sample",
                json!({ "state": "problem", "reason": "sampled", "sampledAt": "", "note": "real problem" }),
            ),
        ] {
            db.upsert_factory_item(
                &proj.id,
                Some(id),
                "merged",
                &format!("issue:{id}"),
                &json!({ "id": id, "spotCheck": spot }),
            )
            .unwrap();
            let err = db
                .reserve_factory_spot_check_issue_filing(&proj.id, id, true)
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: "spot_check_not_problem",
                        ..
                    }
                ),
                "{id}: {err:?}"
            );
        }

        let res = db
            .record_factory_spot_check_and_reserve_issue(
                &proj.id,
                "item-bom",
                Some("\u{FEFF} retry fails \u{FEFF}"),
            )
            .expect("atomic record and reserve");
        assert_eq!(res.note, "retry fails");
        assert_eq!(res.item["spotCheck"]["state"], "problem");
        assert_eq!(res.item["spotCheck"]["note"], "retry fails");

        let dup_while_filing = db
            .reserve_factory_spot_check_issue_filing(&proj.id, "item-bom", true)
            .unwrap();
        assert!(dup_while_filing.reconcile_since.is_some());
        assert_eq!(dup_while_filing.attempt_token, res.attempt_token);

        db.release_factory_spot_check_issue_filing(
            &proj.id,
            "item-bom",
            &res.sample_key,
            &res.attempt_token,
            true,
            "rate limit",
        )
        .expect("release definite failure");
        let retry = db
            .reserve_factory_spot_check_issue_filing(&proj.id, "item-bom", true)
            .expect("retry after definite failure");
        let completed = db
            .complete_factory_spot_check_issue_filing(
                &proj.id,
                "item-bom",
                &retry.sample_key,
                &retry.attempt_token,
                &json!({ "number": 402, "url": "https://github.com/acme/demo/issues/402" }),
            )
            .expect("complete filing");
        assert_eq!(completed["spotCheck"]["issue"]["number"], 402);
        let replay = |token: &str| {
            db.complete_factory_spot_check_issue_filing(
                &proj.id,
                "item-bom",
                &retry.sample_key,
                token,
                &completed["spotCheck"]["issue"],
            )
        };
        assert_eq!(replay(&retry.attempt_token).unwrap(), completed);
        assert!(matches!(
            replay(&res.attempt_token),
            Err(DbError::Conflict { .. })
        ));

        let after_filed = db
            .reserve_factory_spot_check_issue_filing(&proj.id, "item-bom", true)
            .unwrap_err();
        assert!(matches!(
            after_filed,
            DbError::Conflict {
                code: "spot_check_issue_filed",
                ..
            }
        ));

        db.upsert_factory_item(
            &proj.id,
            Some("item-uncertain"),
            "merged",
            "issue:3",
            &json!({ "id": "item-uncertain", "spotCheck": pending }),
        )
        .unwrap();
        let u_res = db
            .record_factory_spot_check_and_reserve_issue(
                &proj.id,
                "item-uncertain",
                Some("timeout"),
            )
            .expect("reserve uncertain");
        db.release_factory_spot_check_issue_filing(
            &proj.id,
            "item-uncertain",
            &u_res.sample_key,
            &u_res.attempt_token,
            false,
            "timed out",
        )
        .expect("mark uncertain");
        let recovery = db
            .reserve_factory_spot_check_issue_filing(&proj.id, "item-uncertain", true)
            .unwrap();
        assert!(recovery.reconcile_since.is_some());
        assert_eq!(recovery.attempt_token, u_res.attempt_token);
    }

    #[test]
    fn spot_check_complete_filing_does_not_contaminate_resampled_item() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "Resample", "path": "/tmp/spot-resample" }))
            .expect("create project");
        let old_at = "2026-12-08T00:00:00Z";
        let new_at = "2026-12-09T00:00:00Z";
        db.upsert_factory_item(
            &proj.id,
            Some("item-rs"),
            "merged",
            "issue:rs-1",
            &json!({
                "id": "item-rs",
                "spotCheck": { "state": "pending", "reason": "sampled", "sampledAt": old_at }
            }),
        )
        .unwrap();
        let res = db
            .record_factory_spot_check_and_reserve_issue(&proj.id, "item-rs", Some("first bug"))
            .expect("reserve old sample");

        db.upsert_factory_item(
            &proj.id,
            Some("item-rs"),
            "merged",
            "issue:rs-1",
            &json!({
                "id": "item-rs",
                "spotCheck": {
                    "state": "pending",
                    "reason": "sampled",
                    "sampledAt": new_at,
                    "issue": null
                }
            }),
        )
        .unwrap();

        let err = db
            .complete_factory_spot_check_issue_filing(
                &proj.id,
                "item-rs",
                &res.sample_key,
                &res.attempt_token,
                &json!({ "number": 402, "url": "https://github.com/acme/demo/issues/402" }),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "spot_check_not_problem",
                ..
            }
        ));

        let current = db.get_factory_item(&proj.id, "item-rs").unwrap();
        assert_eq!(current["item"]["spotCheck"]["state"], "pending");
        assert_eq!(current["item"]["spotCheck"]["sampledAt"], new_at);
        assert!(current["item"]["spotCheck"]["issue"].is_null());

        let (pub_status, pub_num): (String, Option<i64>) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, issue_number FROM factory_spot_check_publications \
                     WHERE project_id = ?1 AND item_id = ?2 AND sampled_at = ?3",
                    params![proj.id, "item-rs", old_at],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(DbError::from)
            })
            .unwrap();
        assert_eq!(pub_status, "filed");
        assert_eq!(pub_num, Some(402));
    }

    #[test]
    fn spot_check_complete_filing_does_not_contaminate_non_problem_state() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let (proj, _) = db
            .create_project(&json!({ "name": "NonProblem", "path": "/tmp/spot-np" }))
            .expect("create project");
        let sampled_at = "2026-12-08T00:00:00Z";
        db.upsert_factory_item(
            &proj.id,
            Some("item-np"),
            "merged",
            "issue:np-1",
            &json!({
                "id": "item-np",
                "spotCheck": { "state": "pending", "reason": "sampled", "sampledAt": sampled_at }
            }),
        )
        .unwrap();
        let res = db
            .record_factory_spot_check_and_reserve_issue(&proj.id, "item-np", Some("transient"))
            .expect("reserve problem");

        db.upsert_factory_item(
            &proj.id,
            Some("item-np"),
            "merged",
            "issue:np-1",
            &json!({
                "id": "item-np",
                "spotCheck": {
                    "state": "looks_good",
                    "reason": "sampled",
                    "sampledAt": sampled_at,
                    "issue": null
                }
            }),
        )
        .unwrap();

        let err = db
            .complete_factory_spot_check_issue_filing(
                &proj.id,
                "item-np",
                &res.sample_key,
                &res.attempt_token,
                &json!({ "number": 403, "url": "https://github.com/acme/demo/issues/403" }),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "spot_check_not_problem",
                ..
            }
        ));

        let current = db.get_factory_item(&proj.id, "item-np").unwrap();
        assert_eq!(current["item"]["spotCheck"]["state"], "looks_good");
        assert!(current["item"]["spotCheck"]["issue"].is_null());

        let (pub_status, pub_num): (String, Option<i64>) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, issue_number FROM factory_spot_check_publications \
                     WHERE project_id = ?1 AND item_id = ?2 AND sampled_at = ?3",
                    params![proj.id, "item-np", sampled_at],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(DbError::from)
            })
            .unwrap();
        assert_eq!(pub_status, "filed");
        assert_eq!(pub_num, Some(403));
    }
}
