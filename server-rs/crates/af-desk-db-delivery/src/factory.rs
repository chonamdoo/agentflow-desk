use std::collections::{BTreeMap, BTreeSet};

use af_factory_core::{
    EventRecord, InboxKind, IssueRef, ItemCostRecord, ItemEvent, ItemState, MergedCommit,
    MetricsExtras, REVERT_WINDOW_SECONDS, RevertCommit, SpecApprovalRecord, SpecApprovalState,
    SpecDecision, StageData, TrustKind, WorkType, compute_metrics_with_extras,
    next as next_factory_item_state, shas_match,
};
use af_protocol::factory::{
    SpotCheckVerdict, filter_known_factory_limit_keys, filter_known_factory_tuning_keys,
    pending_spot_check_sample,
};
use af_redact::{MarkerStyle, redact_spans};
use chrono::{DateTime, Local, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::post_merge_watch::{LimitsWriter, expose_post_merge, limits_to_store};
use af_desk_db_core::DbError;
use af_desk_db_core::get_project_on_conn;
use af_desk_db_core::{InboxItemRecord, ProjectRecord};
use af_desk_db_core::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

pub fn ensure_factory_spot_check_schema(conn: &Connection) -> Result<(), DbError> {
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
    max_fix_attempts: u32,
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
        prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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
    pending.sort_by_key(|a| std::cmp::Reverse(a.0));
    recent.sort_by_key(|a| std::cmp::Reverse(a.0));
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

fn derive_item_step(stage: &str, item: &Value) -> String {
    let substage = item.pointer("/data/substage").and_then(Value::as_str);
    af_factory_core::step_for_stage(stage, substage).to_string()
}

fn effective_max_fix_attempts_from_limits(raw: Option<&str>) -> u32 {
    raw.and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|val| val.get("maxFixAttempts").and_then(Value::as_u64))
        .map(|n| {
            u32::try_from(n)
                .unwrap_or(af_factory_core::MAX_FACTORY_FIX_ATTEMPTS)
                .min(af_factory_core::MAX_FACTORY_FIX_ATTEMPTS)
        })
        .unwrap_or(af_factory_core::DEFAULT_MAX_FIX_ATTEMPTS)
}

fn project_max_fix_attempts_on_conn(conn: &Connection, project_id: &str) -> Result<u32, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT factory_limits FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(effective_max_fix_attempts_from_limits(raw.as_deref()))
}

fn expose_item_api_fields(item: &mut Value, stage: &str, max_fix_attempts: u32) {
    let Some(obj) = item.as_object_mut() else {
        return;
    };
    let fix_attempts = obj
        .get("fixAttempts")
        .or_else(|| obj.get("fix_attempts"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    obj.insert("fixAttempts".to_string(), Value::from(fix_attempts));
    if !obj.contains_key("attempts") {
        obj.insert("attempts".to_string(), Value::from(fix_attempts));
    }
    obj.insert(
        "maxFixAttempts".to_string(),
        Value::from(max_fix_attempts.min(af_factory_core::MAX_FACTORY_FIX_ATTEMPTS)),
    );
    if !obj.contains_key("workType")
        && let Some(wt) = obj.get("work_type").cloned()
    {
        obj.insert("workType".to_string(), wt);
    }
    let step = derive_item_step(stage, &Value::Object(obj.clone()));
    obj.insert("step".to_string(), Value::String(step));
}

fn prepare_item_for_api(item: &mut Value) {
    filter_closed_unmerged_merge_checks(item);
    expose_post_merge(item);
}

fn prepare_item_for_api_with_meta(item: &mut Value, stage: &str, max_fix_attempts: u32) {
    prepare_item_for_api(item);
    expose_item_api_fields(item, stage, max_fix_attempts);
}

fn filter_loop_limits_for_response(loop_obj: &Value) -> Value {
    let mut filtered = loop_obj.clone();
    if let Some(map) = filtered.as_object_mut() {
        map.remove("lessonVerdictKeys");
        if let Some(limits) = map.get_mut("limits") {
            *limits = filter_known_factory_limit_keys(limits);
        }
        if let Some(tuning) = map.get_mut("tuning") {
            *tuning = filter_known_factory_tuning_keys(tuning);
        }
    }
    filtered
}

pub const MAX_FACTORY_LESSON_CHARS: usize = 300;
pub const MAX_FACTORY_LESSONS_PER_VERDICT: usize = 3;
pub const DEFAULT_FACTORY_LESSONS_IN_BRIEF: usize = 20;
const MAX_RECORDED_LESSON_VERDICT_KEYS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryLessonInput {
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FactoryTuningPatch {
    pub spot_check_percent: Option<Option<u8>>,
    pub learn_from_reviews: Option<Option<bool>>,
}

fn factory_lesson_severity_rank(severity: &str) -> u8 {
    match severity.trim().to_ascii_lowercase().as_str() {
        "blocking" => 0,
        "major" => 1,
        "minor" => 2,
        _ => 3,
    }
}

fn existing_lesson_payload(
    raw_existing: &str,
    fallback_text: &str,
    now: &str,
) -> serde_json::Map<String, Value> {
    match serde_json::from_str::<Value>(raw_existing) {
        Ok(Value::Object(mut map)) => {
            let preserved = map
                .get("text")
                .or_else(|| map.get("lesson"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| fallback_text.to_string());
            map.entry("text".to_string())
                .or_insert_with(|| json!(preserved));
            map
        }
        Ok(Value::String(text)) => {
            let mut map = serde_json::Map::new();
            map.insert("text".to_string(), json!(text));
            map.insert("createdAt".to_string(), json!(now));
            map
        }
        _ => {
            let text = if raw_existing.trim().is_empty() {
                fallback_text
            } else {
                raw_existing
            };
            let mut map = serde_json::Map::new();
            map.insert("text".to_string(), json!(text));
            map.insert("createdAt".to_string(), json!(now));
            map
        }
    }
}

pub fn factory_learn_from_reviews_enabled(loop_obj: Option<&Value>) -> bool {
    loop_obj
        .and_then(|v| v.get("tuning"))
        .and_then(|t| t.get("learnFromReviews"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn normalize_factory_lesson_key(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(|ch: char| ch == '.' || ch == '!' || ch.is_whitespace())
        .to_lowercase()
}

fn sanitize_factory_lesson_text(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control() || ch.is_whitespace())
        .collect();
    let redacted = redact_spans(&cleaned, MarkerStyle::Static);
    let collapsed = redacted
        .as_str()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let capped = crate::self_improvement::truncate_preserving_redacted_markers(
        &collapsed,
        MAX_FACTORY_LESSON_CHARS,
    )
    .trim()
    .to_string();
    (!capped.is_empty()).then_some(capped)
}

fn extract_factory_lesson_text(raw: &str) -> Option<String> {
    let candidate = match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => map
            .get("text")
            .or_else(|| map.get("lesson"))
            .and_then(Value::as_str)
            .map(ToString::to_string)?,
        Ok(Value::String(text)) => text,
        Ok(_) => return None,
        Err(_) => raw.to_string(),
    };
    sanitize_factory_lesson_text(&candidate)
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

fn ensure_active_project_on_conn(
    conn: &Connection,
    project_id: &str,
) -> Result<ProjectRecord, DbError> {
    let project = get_project_on_conn(conn, project_id)?;
    if project.archived_at.is_some() {
        return Err(DbError::Conflict {
            code: "project_archived",
            message: "The project is archived".to_string(),
        });
    }
    Ok(project)
}

fn is_project_draining_on_conn(conn: &Connection, project_id: &str) -> Result<bool, DbError> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT state, loop FROM factory_loops WHERE project_id = ?1 LIMIT 1",
            [project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.is_some_and(|(state, raw)| {
        state == "draining"
            || parse_factory_drain(parse_existing_loop_object(Some(raw)).get("drain")).is_some()
    }))
}

fn validate_factory_control_on_conn(
    conn: &Connection,
    project_id: &str,
    action: &str,
) -> Result<ProjectRecord, DbError> {
    let project = ensure_active_project_on_conn(conn, project_id)?;
    if project.kill_switch {
        return Err(DbError::Conflict {
            code: "project_kill_switch_active",
            message: "Project kill-switch is active; resume the project factory first".to_string(),
        });
    }
    if action == "scout" && is_project_draining_on_conn(conn, project_id)? {
        return Err(DbError::Conflict {
            code: "draining",
            message: "Factory is draining; scout cannot start new work".to_string(),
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
        "loop": filter_loop_limits_for_response(&loop_obj),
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
        self.to_api_json_with_max_fix_attempts(af_factory_core::DEFAULT_MAX_FIX_ATTEMPTS)
    }

    pub fn to_api_json_with_max_fix_attempts(
        &self,
        max_fix_attempts: u32,
    ) -> Result<Value, DbError> {
        let mut item_val = factory_item_projection(&self.state)?;
        let stage = self.state.stage().as_str();
        prepare_item_for_api_with_meta(&mut item_val, stage, max_fix_attempts);
        Ok(json!({
            "id": self.id,
            "projectId": self.project_id,
            "stage": stage,
            "workKey": self.work_key,
            "rev": self.rev,
            "item": item_val,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryDrainRecord {
    pub started_at: String,
    pub item_ids: Vec<String>,
    pub deadline: Option<String>,
}

impl FactoryDrainRecord {
    pub fn deadline_ts(&self) -> Option<i64> {
        self.deadline
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
            .map(|dt| dt.timestamp())
    }

    pub fn to_loop_json(&self) -> Value {
        json!({
            "startedAt": self.started_at,
            "itemIds": self.item_ids,
            "deadline": self.deadline,
        })
    }

    pub fn status_json(&self, in_flight: usize) -> Value {
        json!({
            "since": self.started_at,
            "inFlight": in_flight,
            "total": self.item_ids.len().max(in_flight),
            "deadline": self.deadline,
        })
    }
}

#[derive(Debug, Clone)]
pub enum DrainCompletion {
    NotDraining,
    StillDraining { in_flight: usize, drain: Value },
    Stopped { expired: bool, value: Value },
}

pub fn is_item_in_flight_for_drain(state: &ItemState) -> bool {
    match &state.data {
        StageData::Building { run: Some(_), .. } => true,
        StageData::Building { run: None, .. } => !state.is_spec_blocking_build(),
        StageData::Verifying { .. } | StageData::Watching { .. } => true,
        _ => false,
    }
}

pub fn is_item_in_flight_for_drain_with_ids(
    state: &ItemState,
    drain_item_ids: &BTreeSet<String>,
) -> bool {
    match &state.data {
        StageData::Building { run: Some(_), .. }
        | StageData::Verifying { .. }
        | StageData::Watching { .. } => true,
        StageData::Building { run: None, .. } => {
            !state.is_spec_blocking_build() && drain_item_ids.contains(&state.id)
        }
        StageData::Queued {
            resume_required: false,
            ..
        } => drain_item_ids.contains(&state.id),
        _ => false,
    }
}

pub fn parse_factory_drain(raw: Option<&Value>) -> Option<FactoryDrainRecord> {
    let obj = raw?.as_object()?;
    let started_at = obj
        .get("startedAt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let item_ids = obj
        .get("itemIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let deadline = obj
        .get("deadline")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(FactoryDrainRecord {
        started_at,
        item_ids,
        deadline,
    })
}

fn format_drain_ts(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn list_in_flight_drain_item_ids_on_conn(
    conn: &Connection,
    project_id: &str,
    existing_drain_ids: Option<&BTreeSet<String>>,
) -> Result<Vec<String>, DbError> {
    let sql = if existing_drain_ids.is_some_and(|ids| !ids.is_empty()) {
        "SELECT id, item FROM factory_items \
         WHERE project_id = ?1 AND LOWER(stage) IN ('building', 'verifying', 'watching', 'queued') \
         ORDER BY id ASC"
    } else {
        "SELECT id, item FROM factory_items \
         WHERE project_id = ?1 AND LOWER(stage) IN ('building', 'verifying', 'watching') \
         ORDER BY id ASC"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for (id, raw_item) in rows {
        if let Ok(state) = serde_json::from_str::<ItemState>(&raw_item) {
            let in_flight = match existing_drain_ids {
                Some(ids) => is_item_in_flight_for_drain_with_ids(&state, ids),
                None => is_item_in_flight_for_drain(&state),
            };
            if in_flight {
                out.push(id);
            }
        }
    }
    Ok(out)
}

fn stop_project_with_kill_switch_on_conn(
    tx: &Connection,
    pid: &str,
    now: &str,
    set_stop_reason: bool,
    on_project_paused: impl FnOnce(&Connection, &str, &str) -> Result<(), DbError>,
) -> Result<Value, DbError> {
    tx.execute(
        "UPDATE projects SET kill_switch = 1, updated_at = ?1 WHERE id = ?2",
        params![now, pid],
    )?;
    on_project_paused(tx, pid, now)?;
    let existing_loop: Option<String> = tx
        .query_row(
            "SELECT loop FROM factory_loops WHERE project_id = ?1",
            [pid],
            |r| r.get(0),
        )
        .optional()?;
    let mut loop_obj = parse_existing_loop_object(existing_loop);
    if let Some(map) = loop_obj.as_object_mut() {
        map.insert("killSwitch".to_string(), Value::Bool(true));
        map.remove("drain");
        if set_stop_reason {
            map.insert(
                "reason".to_string(),
                Value::String("project_kill_switch".to_string()),
            );
        }
    }
    let loop_json = serde_json::to_string(&loop_obj)?;
    tx.execute(
        "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
         VALUES (?1, 'stopped', ?2, ?3) \
         ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
        params![pid, loop_json, now],
    )?;
    let updated_project = get_project_on_conn(tx, pid)?;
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
        &json!({ "projectId": pid, "state": "stopped", "killSwitch": true, "draining": false }),
    )?;
    Ok(json!({
        "ok": true,
        "projectId": pid,
        "on": true,
        "stoppedSessions": [],
        "draining": false,
        "inFlight": 0,
        "killSwitch": true,
        "state": "stopped",
        "drain": Value::Null,
        "loop": filter_loop_limits_for_response(&loop_obj),
        "updatedAt": now,
        "project": updated_project
    }))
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

fn spec_version_matches(current_requested_at: Option<&str>, expected_ms: i64) -> bool {
    current_requested_at
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|dt| dt.timestamp_millis() == expected_ms)
}

fn parse_legacy_issue_ref(work_key: &str, raw: &Value, created_at: &str) -> Option<IssueRef> {
    if let Some(issue_obj) = raw.get("issue")
        && let Ok(parsed) = serde_json::from_value::<IssueRef>(issue_obj.clone())
        && parsed.number > 0
        && !parsed.repo.trim().is_empty()
    {
        return Some(parsed);
    }
    let rest = work_key.strip_prefix("issue:")?;
    let (repo, number) = if let Some((repo_part, num_part)) = rest.split_once('#') {
        let repo_clean = repo_part.trim();
        let num = num_part.trim().parse::<u64>().ok()?;
        if repo_clean.is_empty() || num == 0 {
            return None;
        }
        (repo_clean.to_string(), num)
    } else {
        let num = rest.trim().parse::<u64>().ok()?;
        if num == 0 {
            return None;
        }
        ("local".to_string(), num)
    };
    let title = raw
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(work_key)
        .to_string();
    let author = raw
        .get("author")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("owner")
        .to_string();
    let created_ts = DateTime::parse_from_rfc3339(created_at.trim())
        .map(|dt| dt.timestamp())
        .unwrap_or(0);
    Some(IssueRef {
        repo,
        number,
        title,
        author,
        labels: Vec::new(),
        created_at: created_ts,
    })
}

fn build_item_state_from_legacy_spec(
    item_id: &str,
    work_key: &str,
    raw: &Value,
    created_at: &str,
    requested_at: Option<String>,
    feedback: Option<String>,
    rounds: u32,
) -> Option<ItemState> {
    let issue = parse_legacy_issue_ref(work_key, raw, created_at)?;
    let trust = raw
        .get("trust")
        .and_then(|v| serde_json::from_value::<TrustKind>(v.clone()).ok())?;
    let request_id = raw
        .get("requestId")
        .or_else(|| raw.get("request_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(new_uuid);
    let work_type = raw
        .get("workType")
        .or_else(|| raw.get("work_type"))
        .and_then(|v| serde_json::from_value::<WorkType>(v.clone()).ok());
    let provider = raw
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some(ItemState {
        id: item_id.to_string(),
        issue,
        work_type,
        trust: Some(trust),
        last_request_id: Some(request_id.clone()),
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        spec_approval: Some(SpecApprovalRecord {
            state: SpecApprovalState::Pending,
            requested_at,
            decided_at: None,
            by: None,
            feedback,
            rounds,
            sent_at: None,
        }),
        provider,
        post_merge: None,
        data: StageData::Building {
            request_id,
            run: None,
        },
    })
}

pub(crate) fn apply_item_event_on_conn(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
    expected_rev: i64,
    event: &ItemEvent,
    at: &str,
) -> Result<FactoryItemStateRow, DbError> {
    apply_item_event_with_spec_fallback_on_conn(
        tx,
        project_id,
        item_id,
        expected_rev,
        event,
        at,
        None,
    )
}

fn apply_item_event_with_spec_fallback_on_conn(
    tx: &Connection,
    project_id: &str,
    item_id: &str,
    expected_rev: i64,
    event: &ItemEvent,
    at: &str,
    fallback_requested_at: Option<&str>,
) -> Result<FactoryItemStateRow, DbError> {
    let existing: Option<(String, String, i64, String)> = tx
        .query_row(
            "SELECT work_key, item, rev, created_at FROM factory_items \
             WHERE id = ?1 AND project_id = ?2 LIMIT 1",
            params![item_id, project_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((work_key, raw_item, current_rev, created_at)) = existing else {
        return Err(DbError::NotFound {
            code: "item_not_found",
            message: format!("Factory item {item_id} not found"),
        });
    };
    if current_rev != expected_rev {
        return Err(DbError::Conflict {
            code: "factory_item_rev_mismatch",
            message: format!(
                "Factory item {item_id} revision mismatch: expected {expected_rev}, actual {current_rev}"
            ),
        });
    }
    let mut raw: Value = serde_json::from_str(&raw_item)?;
    let previous_sample = raw.as_object_mut().and_then(|obj| obj.remove("spotCheck"));
    let current_state: ItemState = serde_json::from_value(raw)?;
    let mut next_state =
        next_factory_item_state(&current_state, event.clone()).map_err(|rejected| {
            DbError::Conflict {
                code: "invalid_factory_transition",
                message: rejected.to_string(),
            }
        })?;
    if matches!(event, ItemEvent::StartAccepted { .. })
        && let Some(spec) = next_state.spec_approval.as_mut()
        && spec.state == SpecApprovalState::Approved
        && spec.sent_at.is_none()
    {
        spec.sent_at = Some(at.to_string());
    }
    if let Some(fallback_ts) = fallback_requested_at
        && let Some(spec) = next_state.spec_approval.as_mut()
        && spec.requested_at.is_none()
    {
        spec.requested_at = Some(fallback_ts.to_string());
    }
    let next_stage = next_state.stage().as_str().to_string();
    let next_rev = current_rev.saturating_add(1);
    let mut projection = factory_item_projection(&next_state)?;
    let sample = match event {
        ItemEvent::MergedObserved { .. } => {
            sample_observed_merge(tx, project_id, &current_state, at)?
        }
        ItemEvent::RevertedObserved { .. } => {
            previous_sample.filter(|sample| sample["state"] != "pending")
        }
        _ => previous_sample,
    };
    if let Some(sample) = sample {
        projection["spotCheck"] = sample;
    }
    let encoded = serde_json::to_string(&projection)?;
    let updated = tx.execute(
        "UPDATE factory_items SET stage = ?3, item = ?4, rev = ?5, updated_at = ?6 \
         WHERE id = ?1 AND project_id = ?2 AND rev = ?7",
        params![
            item_id,
            project_id,
            next_stage,
            encoded,
            next_rev,
            at,
            expected_rev
        ],
    )?;
    if updated != 1 {
        return Err(DbError::Conflict {
            code: "factory_item_rev_mismatch",
            message: format!("Factory item {item_id} changed concurrently"),
        });
    }
    append_factory_item_event_on_conn(tx, project_id, item_id, event, at)?;
    append_event_on_conn(
        tx,
        None,
        "factory.item.updated",
        &json!({ "projectId": project_id, "itemId": item_id, "stage": next_stage }),
    )?;
    Ok(FactoryItemStateRow {
        id: item_id.to_string(),
        project_id: project_id.to_string(),
        rev: next_rev,
        work_key,
        state: next_state,
        created_at,
        updated_at: at.to_string(),
    })
}

pub struct FactorySessionCostSlice {
    pub total_usd: f64,
    pub estimated_usd: f64,
    pub unpriced_turns: i64,
}

pub struct FactoryCostBreakdown {
    pub total_usd: f64,
    pub by_session_keys: BTreeMap<(Option<String>, Option<String>), FactorySessionCostSlice>,
}

pub(crate) fn raise_factory_inbox_notice_on_conn(
    tx: &Connection,
    input: &FactoryInboxNoticeInput<'_>,
    now: &str,
    get_inbox_item: impl FnOnce(&Connection, &str) -> Result<InboxItemRecord, DbError>,
) -> Result<InboxItemRecord, DbError> {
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
    let id = factory_inbox_row_id(input.project_id, input.item_id);
    let resolution_json = serde_json::to_string(&json!({ "factoryInboxKind": input.core_kind }))?;
    let pr_json = input.pr.map(serde_json::to_string).transpose()?;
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
    if let Some((st, k, prio, cur_title, cur_body, cur_issue, cur_pr, cur_resolution)) = existing {
        if st == "open"
            && k == input.wire_kind
            && prio == input.priority
            && cur_title == input.title
            && cur_body.as_deref() == input.body
            && cur_issue.is_none()
            && cur_pr == pr_json
            && cur_resolution.as_deref() == Some(resolution_json.as_str())
        {
            return get_inbox_item(tx, &id);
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
                input.wire_kind,
                input.priority,
                input.title,
                input.body,
                input.project_id,
                input.item_id,
                pr_json,
                resolution_json,
                now
            ],
        )?;
        let item = get_inbox_item(tx, &id)?;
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
            input.wire_kind,
            input.priority,
            input.title,
            input.body,
            input.project_id,
            input.item_id,
            pr_json,
            resolution_json,
            now
        ],
    )?;
    let item = get_inbox_item(tx, &id)?;
    append_event_on_conn(tx, None, "inbox.created", &json!({ "item": item }))?;
    Ok(item)
}

pub(crate) fn parse_existing_loop_object(raw: Option<String>) -> Value {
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

fn raise_factory_digest_notice_on_conn(
    tx: &Connection,
    project_id: &str,
    day: &str,
    digest: &Value,
    at: &str,
    get_inbox_item: impl FnOnce(&Connection, &str) -> Result<InboxItemRecord, DbError>,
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
    let item = get_inbox_item(tx, &id)?;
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

impl crate::DeliveryDb<'_> {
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
        self.set_project_factory_mode_and_sampling_at(
            project_id,
            mode,
            limits,
            None,
            enabled_at_ts,
            LimitsWriter::OWNER,
        )
    }

    pub fn set_project_factory_mode_and_sampling_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        spot_check_percent: Option<Option<u8>>,
        enabled_at_ts: i64,
        writer: LimitsWriter,
    ) -> Result<Value, DbError> {
        self.set_project_factory_mode_with_tuning_at(
            project_id,
            mode,
            limits,
            FactoryTuningPatch {
                spot_check_percent,
                learn_from_reviews: None,
            },
            enabled_at_ts,
            writer,
        )
    }

    pub fn set_project_factory_mode_with_tuning_at(
        &self,
        project_id: &str,
        mode: &str,
        limits: Option<&Value>,
        tuning_patch: FactoryTuningPatch,
        enabled_at_ts: i64,
        writer: LimitsWriter,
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
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current_project = ensure_active_project_on_conn(tx, &pid)?;
                let was_autonomous = matches!(
                    current_project.autonomy_mode.as_str(),
                    "software_factory" | "dark_factory"
                );
                let is_autonomous = matches!(canonical_mode, "software_factory" | "dark_factory");
                let new_limits = limits
                    .map(|requested| {
                        limits_to_store(current_project.factory_limits.as_ref(), requested, writer)
                    })
                    .transpose()?;
                tx.execute(
                    "UPDATE projects SET autonomy_mode = ?1, updated_at = ?2 WHERE id = ?3",
                    params![canonical_mode, now, pid],
                )?;
                if let Some(new_limits) = new_limits.as_ref() {
                    let encoded = new_limits.as_ref().map(serde_json::to_string).transpose()?;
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
                    if tuning_patch.spot_check_percent.is_some()
                        || tuning_patch.learn_from_reviews.is_some()
                    {
                        let tuning = map.entry("tuning").or_insert_with(|| json!({}));
                        if !tuning.is_object() {
                            *tuning = json!({});
                        }
                        if let Some(object) = tuning.as_object_mut() {
                            if let Some(percent) = tuning_patch.spot_check_percent {
                                object.insert("spotCheckPercent".into(), json!(percent));
                            }
                            if let Some(learn) = tuning_patch.learn_from_reviews {
                                match learn {
                                    Some(enabled) => {
                                        object.insert("learnFromReviews".into(), json!(enabled));
                                    }
                                    None => {
                                        object.remove("learnFromReviews");
                                    }
                                }
                            }
                        }
                    }
                    match new_limits {
                        None => {}
                        Some(None) => {
                            map.remove("limits");
                        }
                        Some(Some(new_limits)) => {
                            map.insert("limits".to_string(), new_limits);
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
                        map.remove("drain");
                    }
                }
                let is_draining = is_autonomous
                    && !current_project.kill_switch
                    && parse_factory_drain(loop_obj.get("drain")).is_some();
                let loop_state = if current_project.kill_switch {
                    "stopped"
                } else if is_draining {
                    "draining"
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
                    "factoryLimits": updated_project.factory_limits.as_ref().map(filter_known_factory_limit_keys),
                    "state": loop_state,
                    "loop": filter_loop_limits_for_response(&loop_obj),
                    "updatedAt": now,
                    "project": updated_project
                }))
            })
        })
    }

    pub fn set_project_kill_switch(
        &self,
        project_id: &str,
        active: bool,
        on_project_paused: impl FnOnce(&Connection, &str, &str) -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if active {
                    let _ = get_project_on_conn(tx, &pid)?;
                    return stop_project_with_kill_switch_on_conn(
                        tx,
                        &pid,
                        &now,
                        false,
                        on_project_paused,
                    );
                }
                let _ = ensure_active_project_on_conn(tx, &pid)?;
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
                    map.insert("killSwitch".to_string(), Value::Bool(false));
                    map.remove("drain");
                }
                let loop_json = serde_json::to_string(&loop_obj)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, 'idle', ?2, ?3) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, loop_json, now],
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
                    &json!({ "projectId": pid, "state": "idle", "killSwitch": false, "draining": false }),
                )?;
                Ok(json!({
                    "ok": true,
                    "projectId": pid,
                    "on": false,
                    "stoppedSessions": [],
                    "draining": false,
                    "inFlight": 0,
                    "killSwitch": false,
                    "state": "idle",
                    "drain": Value::Null,
                    "loop": filter_loop_limits_for_response(&loop_obj),
                    "updatedAt": now,
                    "project": updated_project
                }))
            })
        })
    }

    pub fn is_project_draining(&self, project_id: &str) -> Result<bool, DbError> {
        let pid = project_id.to_string();
        self.with_conn(|conn| is_project_draining_on_conn(conn, &pid))
    }

    pub fn can_start_item_during_drain(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<bool, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        self.with_conn(|conn| {
            let row: Option<String> = conn
                .query_row(
                    "SELECT loop FROM factory_loops WHERE project_id = ?1 LIMIT 1",
                    [&pid],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(drain) = parse_factory_drain(parse_existing_loop_object(row).get("drain"))
            else {
                return Ok(true);
            };
            Ok(drain.item_ids.iter().any(|id| id == &iid))
        })
    }

    pub fn start_project_drain(
        &self,
        project_id: &str,
        drain_limit_min: Option<Option<u64>>,
        now_ts: i64,
        on_project_paused: impl FnOnce(&Connection, &str, &str) -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let project = ensure_active_project_on_conn(tx, &pid)?;
                if !matches!(
                    project.autonomy_mode.as_str(),
                    "software_factory" | "dark_factory"
                ) {
                    return Err(DbError::Conflict {
                        code: "drain_unavailable",
                        message: "Project is not in a factory mode".to_string(),
                    });
                }
                if project.kill_switch {
                    return stop_project_with_kill_switch_on_conn(
                        tx,
                        &pid,
                        &now,
                        false,
                        on_project_paused,
                    );
                }
                let (existing_state, existing_loop) = read_factory_loop_row_on_conn(tx, &pid)?;
                let mut loop_obj = parse_existing_loop_object(existing_loop);
                let existing_drain = parse_factory_drain(loop_obj.get("drain"));
                let existing_ids: Option<BTreeSet<String>> = existing_drain
                    .as_ref()
                    .map(|prev| prev.item_ids.iter().cloned().collect());
                let in_flight_ids =
                    list_in_flight_drain_item_ids_on_conn(tx, &pid, existing_ids.as_ref())?;
                if in_flight_ids.is_empty() {
                    return stop_project_with_kill_switch_on_conn(
                        tx,
                        &pid,
                        &now,
                        true,
                        on_project_paused,
                    );
                }
                let deadline = drain_limit_min.flatten().map(|mins| {
                    format_drain_ts(now_ts.saturating_add((mins as i64).saturating_mul(60)))
                });
                let drain = match existing_drain {
                    Some(prev) => {
                        let mut merged_ids: BTreeSet<String> =
                            prev.item_ids.into_iter().collect();
                        for id in &in_flight_ids {
                            merged_ids.insert(id.clone());
                        }
                        FactoryDrainRecord {
                            started_at: prev.started_at,
                            item_ids: merged_ids.into_iter().collect(),
                            deadline,
                        }
                    }
                    None => FactoryDrainRecord {
                        started_at: format_drain_ts(now_ts),
                        item_ids: in_flight_ids.clone(),
                        deadline,
                    },
                };
                let in_flight = in_flight_ids.len();
                let drain_status = drain.status_json(in_flight);
                let next_state = if existing_state.as_deref() == Some("paused") {
                    "paused"
                } else {
                    "draining"
                };
                if let Some(map) = loop_obj.as_object_mut() {
                    map.insert("killSwitch".to_string(), Value::Bool(false));
                    map.insert("drain".to_string(), drain.to_loop_json());
                }
                let loop_json = serde_json::to_string(&loop_obj)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, next_state, loop_json, now],
                )?;
                let updated_project = get_project_on_conn(tx, &pid)?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({
                        "projectId": pid,
                        "state": next_state,
                        "killSwitch": false,
                        "draining": true,
                        "inFlight": in_flight,
                        "drain": drain_status,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "projectId": pid,
                    "on": false,
                    "stoppedSessions": [],
                    "draining": true,
                    "inFlight": in_flight,
                    "killSwitch": false,
                    "state": next_state,
                    "drain": drain_status,
                    "loop": filter_loop_limits_for_response(&loop_obj),
                    "updatedAt": now,
                    "project": updated_project
                }))
            })
        })
    }

    pub fn complete_project_drain_if_ready(
        &self,
        project_id: &str,
        now_ts: i64,
        on_project_paused: impl FnOnce(&Connection, &str, &str) -> Result<(), DbError>,
    ) -> Result<DrainCompletion, DbError> {
        let pid = project_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let project = get_project_on_conn(tx, &pid)?;
                let existing_loop: Option<String> = tx
                    .query_row(
                        "SELECT loop FROM factory_loops WHERE project_id = ?1",
                        [&pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let loop_obj = parse_existing_loop_object(existing_loop);
                let Some(drain) = parse_factory_drain(loop_obj.get("drain")) else {
                    return Ok(DrainCompletion::NotDraining);
                };
                if project.kill_switch {
                    let mut cleaned = loop_obj;
                    if let Some(map) = cleaned.as_object_mut() {
                        map.remove("drain");
                    }
                    let loop_json = serde_json::to_string(&cleaned)?;
                    tx.execute(
                        "UPDATE factory_loops SET state = 'stopped', loop = ?1, updated_at = ?2 WHERE project_id = ?3",
                        params![loop_json, now, pid],
                    )?;
                    return Ok(DrainCompletion::NotDraining);
                }
                let drain_ids: BTreeSet<String> = drain.item_ids.iter().cloned().collect();
                let in_flight =
                    list_in_flight_drain_item_ids_on_conn(tx, &pid, Some(&drain_ids))?.len();
                let expired = drain.deadline_ts().is_some_and(|dl| now_ts >= dl);
                if in_flight == 0 || expired {
                    let value = stop_project_with_kill_switch_on_conn(
                        tx,
                        &pid,
                        &now,
                        true,
                        on_project_paused,
                    )?;
                    return Ok(DrainCompletion::Stopped { expired, value });
                }
                Ok(DrainCompletion::StillDraining {
                    in_flight,
                    drain: drain.status_json(in_flight),
                })
            })
        })
    }

    pub fn resume_project_factory(&self, project_id: &str) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = ensure_active_project_on_conn(tx, &pid)?;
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
                    map.remove("drain");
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
                    "loop": filter_loop_limits_for_response(&loop_obj),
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
                let (existing_state, existing_loop) = read_factory_loop_row_on_conn(tx, &pid)?;
                let loop_obj = parse_existing_loop_object(existing_loop);
                let worker = extract_worker_status(Some(&loop_obj));
                let state = if parse_factory_drain(loop_obj.get("drain")).is_some() {
                    if existing_state.as_deref() == Some("paused") {
                        "paused"
                    } else {
                        "draining"
                    }
                } else {
                    "idle"
                };
                write_factory_control_record_on_conn(
                    tx,
                    &project,
                    loop_obj,
                    &FactoryPassOutcome {
                        action: act,
                        state: state.to_string(),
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
                let _ = ensure_active_project_on_conn(tx, &pid)?;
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

    pub fn apply_item_event_for_active_project(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, DbError> {
        self.with_write_tx(|tx| {
            let _ = ensure_active_project_on_conn(tx, project_id)?;
            apply_item_event_on_conn(tx, project_id, item_id, expected_rev, event, at)
        })
    }

    pub fn decide_factory_item_spec_for_active_project(
        &self,
        project_id: &str,
        item_id: &str,
        expected_version_ms: Option<i64>,
        event: &ItemEvent,
        at: &str,
    ) -> Result<Value, DbError> {
        self.with_write_tx(|tx| {
            let _ = ensure_active_project_on_conn(tx, project_id)?;
            let existing: Option<(String, String, i64, String, String, String)> = tx
                .query_row(
                    "SELECT work_key, item, rev, created_at, updated_at, stage FROM factory_items \
                     WHERE id = ?1 AND project_id = ?2 LIMIT 1",
                    params![item_id, project_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((work_key, raw_item, current_rev, created_at, updated_at, stage)) = existing
            else {
                return Err(DbError::NotFound {
                    code: "item_not_found",
                    message: format!("Factory item {item_id} not found"),
                });
            };
            let mut raw: Value = serde_json::from_str(&raw_item)?;
            let previous_sample = raw.as_object_mut().and_then(|obj| obj.remove("spotCheck"));
            let max_fix = project_max_fix_attempts_on_conn(tx, project_id)?;
            if let Ok(current_state) = serde_json::from_value::<ItemState>(raw.clone()) {
                if !current_state.is_spec_pending() {
                    return Err(DbError::Conflict {
                        code: "spec_not_pending",
                        message: format!("Item {item_id} has no spec waiting for approval"),
                    });
                }
                if let Some(expected_ms) = expected_version_ms {
                    let version_ref = current_state
                        .spec_approval
                        .as_ref()
                        .and_then(|s| s.requested_at.as_deref())
                        .or(Some(updated_at.as_str()));
                    if !spec_version_matches(version_ref, expected_ms) {
                        return Err(DbError::Conflict {
                            code: "spec_changed",
                            message: "The spec changed since it was shown: read the revised spec, then decide again".to_string(),
                        });
                    }
                }
                let fallback_requested_at = current_state
                    .spec_approval
                    .as_ref()
                    .and_then(|s| s.requested_at.is_none().then_some(updated_at.as_str()));
                let updated = apply_item_event_with_spec_fallback_on_conn(
                    tx,
                    project_id,
                    item_id,
                    current_rev,
                    event,
                    at,
                    fallback_requested_at,
                )?;
                return updated.to_api_json_with_max_fix_attempts(max_fix);
            }
            let existing_spec = raw.get("specApproval");
            let spec_state = existing_spec
                .and_then(|s| s.get("state"))
                .and_then(Value::as_str);
            if stage != "building" || spec_state != Some("pending") {
                return Err(DbError::Conflict {
                    code: "spec_not_pending",
                    message: format!("Item {item_id} has no spec waiting for approval"),
                });
            }
            let requested_at = existing_spec
                .and_then(|s| s.get("requestedAt"))
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if let Some(expected_ms) = expected_version_ms {
                let version_ref = requested_at.as_deref().or(Some(updated_at.as_str()));
                if !spec_version_matches(version_ref, expected_ms) {
                    return Err(DbError::Conflict {
                        code: "spec_changed",
                        message: "The spec changed since it was shown: read the revised spec, then decide again".to_string(),
                    });
                }
            }
            let ItemEvent::SpecDecided {
                decision,
                by,
                feedback,
                decided_at,
            } = event
            else {
                return Err(DbError::InvalidInput {
                    code: "invalid_request",
                    message: "expected spec_decided event".to_string(),
                });
            };
            let legacy_run = [raw.get("run"), raw.get("runId"), raw.pointer("/data/run")]
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .find(|s| !s.is_empty())
                .map(ToString::to_string);
            let prev_rounds = existing_spec
                .and_then(|s| s.get("rounds"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            let prev_feedback = existing_spec
                .and_then(|s| s.get("feedback"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(af_redact::redact_sensitive_text_untruncated);
            let effective_requested_at = requested_at.or_else(|| Some(updated_at.clone()));
            let next_rev = current_rev.saturating_add(1);
            let legacy_state = if legacy_run.is_none() {
                build_item_state_from_legacy_spec(
                    item_id,
                    &work_key,
                    &raw,
                    &created_at,
                    effective_requested_at.clone(),
                    prev_feedback.clone(),
                    prev_rounds,
                )
            } else {
                None
            };
            if let Some(legacy_state) = legacy_state {
                let next_state = next_factory_item_state(&legacy_state, event.clone()).map_err(
                    |rejected| DbError::Conflict {
                        code: "spec_not_pending",
                        message: rejected.to_string(),
                    },
                )?;
                let mut projection = factory_item_projection(&next_state)?;
                if let Some(sample) = previous_sample {
                    projection["spotCheck"] = sample;
                }
                let encoded = serde_json::to_string(&projection)?;
                let changed = tx.execute(
                    "UPDATE factory_items SET stage = ?3, item = ?4, rev = ?5, updated_at = ?6 \
                     WHERE id = ?1 AND project_id = ?2 AND rev = ?7",
                    params![
                        item_id,
                        project_id,
                        next_state.stage().as_str(),
                        encoded,
                        next_rev,
                        at,
                        current_rev
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "factory_item_rev_mismatch",
                        message: format!("Factory item {item_id} changed concurrently"),
                    });
                }
                if let Some(prior_fb) = prev_feedback.clone() {
                    let has_spec_decided: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM factory_item_events \
                         WHERE project_id = ?1 AND item_id = ?2 AND json_extract(event, '$.type') = 'spec_decided'",
                        params![project_id, item_id],
                        |r| r.get(0),
                    )?;
                    if has_spec_decided == 0 {
                        let prior_event = ItemEvent::SpecDecided {
                            decision: SpecDecision::ChangesRequested,
                            by: "user".to_string(),
                            feedback: Some(prior_fb),
                            decided_at: updated_at.clone(),
                        };
                        append_factory_item_event_on_conn(
                            tx,
                            project_id,
                            item_id,
                            &prior_event,
                            &updated_at,
                        )?;
                    }
                }
                append_factory_item_event_on_conn(tx, project_id, item_id, event, at)?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({
                        "projectId": project_id,
                        "itemId": item_id,
                        "stage": next_state.stage().as_str(),
                        "rev": next_rev,
                    }),
                )?;
                let row = FactoryItemStateRow {
                    id: item_id.to_string(),
                    project_id: project_id.to_string(),
                    rev: next_rev,
                    work_key,
                    state: next_state,
                    created_at,
                    updated_at: at.to_string(),
                };
                return row.to_api_json_with_max_fix_attempts(max_fix);
            }
            let (next_spec_state, next_rounds) = match decision {
                SpecDecision::Approve => ("approved", prev_rounds),
                SpecDecision::ChangesRequested => {
                    ("changes_requested", prev_rounds.saturating_add(1))
                }
            };
            let next_feedback = feedback
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(af_redact::redact_sensitive_text_untruncated)
                .or(prev_feedback.clone());
            if let Some(sample) = previous_sample {
                raw["spotCheck"] = sample;
            }
            raw["specApproval"] = json!({
                "state": next_spec_state,
                "requestedAt": effective_requested_at,
                "decidedAt": decided_at,
                "by": by,
                "feedback": next_feedback,
                "rounds": next_rounds,
                "sentAt": Value::Null
            });
            let encoded = serde_json::to_string(&raw)?;
            let changed = tx.execute(
                "UPDATE factory_items SET stage = ?3, item = ?4, rev = ?5, updated_at = ?6 \
                 WHERE id = ?1 AND project_id = ?2 AND rev = ?7",
                params![item_id, project_id, stage, encoded, next_rev, at, current_rev],
            )?;
            if changed != 1 {
                return Err(DbError::Conflict {
                    code: "factory_item_rev_mismatch",
                    message: format!("Factory item {item_id} changed concurrently"),
                });
            }
            if let Some(prior_fb) = prev_feedback {
                let has_spec_decided: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM factory_item_events \
                     WHERE project_id = ?1 AND item_id = ?2 AND json_extract(event, '$.type') = 'spec_decided'",
                    params![project_id, item_id],
                    |r| r.get(0),
                )?;
                if has_spec_decided == 0 {
                    let prior_event = ItemEvent::SpecDecided {
                        decision: SpecDecision::ChangesRequested,
                        by: "user".to_string(),
                        feedback: Some(prior_fb),
                        decided_at: updated_at.clone(),
                    };
                    append_factory_item_event_on_conn(
                        tx,
                        project_id,
                        item_id,
                        &prior_event,
                        &updated_at,
                    )?;
                }
            }
            append_factory_item_event_on_conn(tx, project_id, item_id, event, at)?;
            append_event_on_conn(
                tx,
                None,
                "factory.item.updated",
                &json!({ "projectId": project_id, "itemId": item_id, "stage": stage }),
            )?;
            prepare_item_for_api_with_meta(&mut raw, &stage, max_fix);
            Ok(json!({
                "id": item_id,
                "projectId": project_id,
                "stage": stage,
                "workKey": work_key,
                "rev": next_rev,
                "item": raw,
                "createdAt": created_at,
                "updatedAt": at
            }))
        })
    }

    pub fn list_factory_item_spec_feedback(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Vec<String>, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT event FROM factory_item_events \
                 WHERE project_id = ?1 AND item_id = ?2 ORDER BY seq ASC",
            )?;
            let rows = stmt
                .query_map(params![pid, iid], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            for raw in rows {
                if let Ok(ItemEvent::SpecDecided {
                    feedback: Some(fb), ..
                }) = serde_json::from_str::<ItemEvent>(&raw)
                {
                    let redacted = af_redact::redact_sensitive_text_untruncated(fb.trim());
                    let trimmed = redacted.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn apply_item_event(
        &self,
        project_id: &str,
        item_id: &str,
        expected_rev: i64,
        event: &ItemEvent,
        at: &str,
    ) -> Result<FactoryItemStateRow, DbError> {
        self.with_write_tx(|tx| {
            apply_item_event_on_conn(tx, project_id, item_id, expected_rev, event, at)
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

    pub fn factory_review_gate_reports_for_item(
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
        get_inbox_item: impl FnOnce(&Connection, &str) -> Result<InboxItemRecord, DbError>,
    ) -> Result<InboxItemRecord, DbError> {
        self.with_write_tx(|tx| {
            raise_factory_inbox_notice_on_conn(tx, input, &now_iso(), get_inbox_item)
        })
    }

    pub fn resolve_factory_inbox_notice(
        &self,
        project_id: &str,
        item_id: &str,
        get_inbox_item: impl FnOnce(&Connection, &str) -> Result<InboxItemRecord, DbError>,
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
                let item = get_inbox_item(tx, &id).ok();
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

    pub fn get_open_factory_inbox_body(
        &self,
        project_id: &str,
        item_id: &str,
    ) -> Result<Option<String>, DbError> {
        let id = factory_inbox_row_id(project_id, item_id);
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT body FROM inbox_items WHERE id = ?1 AND status = 'open' LIMIT 1",
                    [&id],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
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

    pub fn with_active_project_vision_write<T>(
        &self,
        project_id: &str,
        next_vision_path: Option<&str>,
        validate: impl FnOnce(&ProjectRecord) -> Result<(), DbError>,
        commit_file: impl FnOnce() -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let pid = project_id.to_string();
        let next_vp = next_vision_path.map(|vp| vp.trim().to_string());
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = ensure_active_project_on_conn(tx, &pid)?;
                validate(&current)?;
                if let Some(vp) = next_vp.as_deref()
                    && current.vision_path != vp
                {
                    tx.execute(
                        "UPDATE projects SET vision_path = ?1, updated_at = ?2 WHERE id = ?3",
                        params![vp, now, pid],
                    )?;
                }
                let result = commit_file()?;
                let updated = get_project_on_conn(tx, &pid)?;
                append_event_on_conn(tx, None, "project.updated", &json!({ "project": updated }))?;
                Ok(result)
            })
        })
    }

    pub fn get_factory_project_state(&self, project_id: &str) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        self.with_conn(|conn| {
            let max_fix_attempts = project_max_fix_attempts_on_conn(conn, &pid)?;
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
                prepare_item_for_api_with_meta(&mut item_val, &stage, max_fix_attempts);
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
                prepare_item_for_api_with_meta(&mut item_val, &stage, max_fix_attempts);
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
                let parsed = filter_loop_limits_for_response(&parsed);
                json!({
                    "projectId": pid,
                    "state": state,
                    "loop": parsed,
                    "updatedAt": updated_at
                })
            });
            let drain_status = match loop_val.as_ref().filter(|v| v["state"] != "stopped") {
                Some(v) => match parse_factory_drain(v.pointer("/loop/drain")) {
                    Some(drain) => {
                        let drain_ids: BTreeSet<String> = drain.item_ids.iter().cloned().collect();
                        let in_flight =
                            list_in_flight_drain_item_ids_on_conn(conn, &pid, Some(&drain_ids))?
                                .len();
                        drain.status_json(in_flight)
                    }
                    None => Value::Null,
                },
                None => Value::Null,
            };
            let worker = extract_worker_status(loop_val.as_ref().and_then(|v| v.get("loop")));
            let spot_check_summary =
                spot_check_summary_on_conn(conn, &pid, Utc::now(), max_fix_attempts)?;
            Ok(json!({
                "projectId": pid,
                "loop": loop_val,
                "drain": drain_status,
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
                        if k == "drain" && v.is_null() {
                            dst.remove(k);
                        } else {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                }
                let project_kill_switch = tx
                    .query_row(
                        "SELECT kill_switch FROM projects WHERE id = ?1 LIMIT 1",
                        [&pid],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                    .is_some_and(|v| v != 0);
                let final_state = if project_kill_switch {
                    if let Some(map) = merged.as_object_mut() {
                        map.insert("killSwitch".to_string(), Value::Bool(true));
                        map.remove("drain");
                    }
                    "stopped".to_string()
                } else if !matches!(chosen_state.as_str(), "stopped" | "paused")
                    && !chosen_patch.get("drain").is_some_and(Value::is_null)
                    && parse_factory_drain(merged.get("drain")).is_some()
                {
                    "draining".to_string()
                } else {
                    chosen_state
                };
                let loop_json = serde_json::to_string(&merged)?;
                tx.execute(
                    "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(project_id) DO UPDATE SET state = excluded.state, loop = excluded.loop, updated_at = excluded.updated_at",
                    params![pid, final_state, loop_json, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.loop.updated",
                    &json!({ "projectId": pid, "state": final_state }),
                )?;
                Ok(json!({ "projectId": pid, "state": final_state, "loop": merged, "updatedAt": now }))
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

    pub fn record_factory_review_lessons(
        &self,
        project_id: &str,
        item_id: &str,
        pr_number: Option<u64>,
        raw_lessons: &[String],
    ) -> Result<usize, DbError> {
        let inputs: Vec<FactoryLessonInput> = raw_lessons
            .iter()
            .map(|msg| FactoryLessonInput {
                severity: String::new(),
                message: msg.clone(),
            })
            .collect();
        self.record_factory_review_lessons_for_verdict(
            project_id, item_id, pr_number, None, &inputs,
        )
    }

    pub fn record_factory_review_lessons_for_verdict(
        &self,
        project_id: &str,
        item_id: &str,
        pr_number: Option<u64>,
        verdict_key: Option<&str>,
        inputs: &[FactoryLessonInput],
    ) -> Result<usize, DbError> {
        let mut ranked: Vec<(u8, usize, String, String)> = Vec::new();
        for (idx, input) in inputs.iter().enumerate() {
            let Some(text) = sanitize_factory_lesson_text(&input.message) else {
                continue;
            };
            let key = normalize_factory_lesson_key(&text);
            if key.is_empty() {
                continue;
            }
            ranked.push((
                factory_lesson_severity_rank(&input.severity),
                idx,
                key,
                text,
            ));
        }
        ranked.sort_by_key(|(rank, idx, _, _)| (*rank, *idx));
        let mut seen = std::collections::BTreeSet::new();
        let mut cleaned = Vec::new();
        for (_, _, key, text) in ranked {
            if seen.insert(key.clone()) {
                cleaned.push((key, text));
            }
        }
        if cleaned.is_empty() {
            return Ok(0);
        }
        let pid = project_id.to_string();
        let item = item_id.to_string();
        let vkey = verdict_key.map(ToString::to_string);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing_loop: Option<String> = tx
                    .query_row(
                        "SELECT loop FROM factory_loops WHERE project_id = ?1 LIMIT 1",
                        [&pid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let mut loop_obj = parse_existing_loop_object(existing_loop.clone());
                if !factory_learn_from_reviews_enabled(Some(&loop_obj)) {
                    return Ok(0);
                }
                if let Some(ref vk) = vkey
                    && loop_obj
                        .get("lessonVerdictKeys")
                        .and_then(Value::as_array)
                        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(vk.as_str())))
                {
                    return Ok(0);
                }
                let mut recorded = 0usize;
                for (key, text) in &cleaned {
                    if recorded >= MAX_FACTORY_LESSONS_PER_VERDICT {
                        break;
                    }
                    let existing: Option<(String, String, Option<String>)> = tx
                        .query_row(
                            "SELECT id, lesson, removed_at FROM factory_lessons \
                             WHERE project_id = ?1 AND key = ?2 LIMIT 1",
                            params![pid, key],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    match existing {
                        Some((_, _, Some(_))) => {}
                        Some((id, raw_existing, None)) => {
                            let mut payload = existing_lesson_payload(&raw_existing, text, &now);
                            let times = payload
                                .get("times")
                                .and_then(Value::as_u64)
                                .unwrap_or(1)
                                .saturating_add(1);
                            payload.insert("times".to_string(), json!(times));
                            payload
                                .entry("itemId".to_string())
                                .or_insert_with(|| json!(item));
                            if let Some(pr) = pr_number {
                                payload
                                    .entry("prNumber".to_string())
                                    .or_insert_with(|| json!(pr));
                            }
                            payload
                                .entry("createdAt".to_string())
                                .or_insert_with(|| json!(now));
                            let encoded = serde_json::to_string(&Value::Object(payload))?;
                            tx.execute(
                                "UPDATE factory_lessons SET lesson = ?2, last_seen_at = ?3 WHERE id = ?1",
                                params![id, encoded, now],
                            )?;
                            append_event_on_conn(
                                tx,
                                None,
                                "factory.lesson.updated",
                                &json!({ "projectId": pid, "lessonId": id, "removed": false }),
                            )?;
                            recorded += 1;
                        }
                        None => {
                            let id = new_uuid();
                            let encoded = serde_json::to_string(&json!({
                                "text": text,
                                "itemId": item,
                                "prNumber": pr_number,
                                "times": 1,
                                "createdAt": now,
                            }))?;
                            tx.execute(
                                "INSERT INTO factory_lessons (id, project_id, key, lesson, last_seen_at, removed_at) \
                                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                                params![id, pid, key, encoded, now],
                            )?;
                            append_event_on_conn(
                                tx,
                                None,
                                "factory.lesson.updated",
                                &json!({ "projectId": pid, "lessonId": id, "removed": false }),
                            )?;
                            recorded += 1;
                        }
                    }
                }
                if let Some(vk) = vkey
                    && let Some(map) = loop_obj.as_object_mut()
                {
                    let mut keys: Vec<Value> = map
                        .get("lessonVerdictKeys")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    keys.push(Value::String(vk));
                    if keys.len() > MAX_RECORDED_LESSON_VERDICT_KEYS {
                        let drop_count = keys.len() - MAX_RECORDED_LESSON_VERDICT_KEYS;
                        keys.drain(0..drop_count);
                    }
                    map.insert("lessonVerdictKeys".to_string(), Value::Array(keys));
                    let loop_json = serde_json::to_string(&loop_obj)?;
                    tx.execute(
                        "INSERT INTO factory_loops (project_id, state, loop, updated_at) \
                         VALUES (?1, 'idle', ?2, ?3) \
                         ON CONFLICT(project_id) DO UPDATE SET loop = excluded.loop, updated_at = excluded.updated_at",
                        params![pid, loop_json, now],
                    )?;
                }
                Ok(recorded)
            })
        })
    }

    pub fn list_factory_lessons_for_brief_if_enabled(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, DbError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let pid = project_id.to_string();
        let cap = i64::try_from(limit).unwrap_or(i64::MAX);
        self.with_conn(|conn| {
            let existing_loop: Option<String> = conn
                .query_row(
                    "SELECT loop FROM factory_loops WHERE project_id = ?1 LIMIT 1",
                    [&pid],
                    |r| r.get(0),
                )
                .optional()?;
            let loop_obj = parse_existing_loop_object(existing_loop);
            if !factory_learn_from_reviews_enabled(Some(&loop_obj)) {
                return Ok(Vec::new());
            }
            let mut stmt = conn.prepare(
                "SELECT lesson FROM factory_lessons \
                 WHERE project_id = ?1 AND removed_at IS NULL \
                 ORDER BY last_seen_at DESC, id DESC LIMIT ?2",
            )?;
            let raws = stmt
                .query_map(params![pid, cap], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(raws
                .into_iter()
                .filter_map(|raw| extract_factory_lesson_text(&raw))
                .collect())
        })
    }

    pub fn list_factory_lessons_for_brief(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, DbError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let pid = project_id.to_string();
        let cap = i64::try_from(limit).unwrap_or(i64::MAX);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT lesson FROM factory_lessons \
                 WHERE project_id = ?1 AND removed_at IS NULL \
                 ORDER BY last_seen_at DESC, id DESC LIMIT ?2",
            )?;
            let raws = stmt
                .query_map(params![pid, cap], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(raws
                .into_iter()
                .filter_map(|raw| extract_factory_lesson_text(&raw))
                .collect())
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
                let _ = ensure_active_project_on_conn(tx, &pid)?;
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
            let max_fix_attempts = project_max_fix_attempts_on_conn(conn, project_id)?;
            prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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
                let _ = ensure_active_project_on_conn(tx, project_id)?;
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
                let max_fix_attempts = project_max_fix_attempts_on_conn(tx, project_id)?;
                prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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
                let _ = ensure_active_project_on_conn(tx, project_id)?;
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
                let max_fix_attempts = project_max_fix_attempts_on_conn(tx, project_id)?;
                prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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
                let _ = ensure_active_project_on_conn(tx, project_id)?;
                let (stage, mut item) =
                    load_factory_item_for_spot_check_tx(tx, project_id, item_id)?;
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
                let max_fix_attempts = project_max_fix_attempts_on_conn(tx, project_id)?;
                prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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
                        let max_fix_attempts = project_max_fix_attempts_on_conn(tx, project_id)?;
                        prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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
                let max_fix_attempts = project_max_fix_attempts_on_conn(tx, project_id)?;
                prepare_item_for_api_with_meta(&mut item, &stage, max_fix_attempts);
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

    pub fn record_factory_follow_up_issue(
        &self,
        project_id: &str,
        item_id: &str,
        index: usize,
        issue_ref: &Value,
        filed_at: &str,
    ) -> Result<Value, DbError> {
        let pid = project_id.to_string();
        let iid = item_id.to_string();
        let issue_val = issue_ref.clone();
        let filed = filed_at.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT stage, work_key, item FROM factory_items WHERE id = ?1 AND project_id = ?2 LIMIT 1",
                        params![iid, pid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((stage, work_key, raw_item)) = existing else {
                    return Err(DbError::NotFound {
                        code: "item_not_found",
                        message: format!("Factory item {iid} not found"),
                    });
                };
                let mut item_obj: Value =
                    serde_json::from_str(&raw_item).unwrap_or_else(|_| json!({}));
                let list = item_obj
                    .get("followUps")
                    .and_then(Value::as_array)
                    .cloned()
                    .ok_or_else(|| DbError::NotFound {
                        code: "follow_up_not_found",
                        message: format!(
                            "Follow-up index {index} not found on factory item {iid}"
                        ),
                    })?;
                if index >= list.len() {
                    return Err(DbError::NotFound {
                        code: "follow_up_not_found",
                        message: format!(
                            "Follow-up index {index} not found on factory item {iid}"
                        ),
                    });
                }
                let mut cur_list = list;
                if cur_list[index].get("issue").is_some_and(|v| !v.is_null()) {
                    let max_fix_attempts = project_max_fix_attempts_on_conn(tx, &pid)?;
                    prepare_item_for_api_with_meta(&mut item_obj, &stage, max_fix_attempts);
                    return Ok(json!({
                        "id": iid,
                        "projectId": pid,
                        "stage": stage,
                        "workKey": work_key,
                        "item": item_obj,
                        "updatedAt": now
                    }));
                }
                if let Some(obj) = cur_list[index].as_object_mut() {
                    obj.insert("issue".to_string(), issue_val);
                    obj.insert("filedAt".to_string(), Value::String(filed));
                    obj.remove("dropped");
                }
                if let Some(dst) = item_obj.as_object_mut() {
                    dst.insert("followUps".to_string(), Value::Array(cur_list));
                    dst.insert("stage".to_string(), Value::String(stage.clone()));
                }
                let encoded = serde_json::to_string(&item_obj)?;
                tx.execute(
                    "UPDATE factory_items SET stage = ?3, item = ?4, updated_at = ?5 \
                     WHERE id = ?1 AND project_id = ?2",
                    params![iid, pid, stage, encoded, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "factory.item.updated",
                    &json!({ "projectId": pid, "itemId": iid, "stage": stage }),
                )?;
                let max_fix_attempts = project_max_fix_attempts_on_conn(tx, &pid)?;
                prepare_item_for_api_with_meta(&mut item_obj, &stage, max_fix_attempts);
                Ok(json!({
                    "id": iid,
                    "projectId": pid,
                    "stage": stage,
                    "workKey": work_key,
                    "item": item_obj,
                    "updatedAt": now
                }))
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
                let _ = ensure_active_project_on_conn(tx, &pid)?;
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
                let max_fix_attempts = project_max_fix_attempts_on_conn(tx, &pid)?;
                prepare_item_for_api_with_meta(&mut item_obj, &st, max_fix_attempts);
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

    pub fn create_factory_digest(
        &self,
        project_id: &str,
        body: &Value,
        get_inbox_item: impl FnOnce(&Connection, &str) -> Result<InboxItemRecord, DbError>,
    ) -> Result<Value, DbError> {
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
                let _ = ensure_active_project_on_conn(tx, &pid)?;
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
                raise_factory_digest_notice_on_conn(
                    tx,
                    &pid,
                    &day,
                    &digest_val,
                    &now,
                    get_inbox_item,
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
        sum_cost: impl FnOnce(
            &Connection,
            Option<&std::path::Path>,
            &str,
            &str,
        ) -> Result<FactoryCostBreakdown, DbError>,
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

            let cost_breakdown = sum_cost(conn, self.data_dir(), project_id, &since)?;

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
                let fix_attempts = core_state
                    .as_ref()
                    .map(|s| i64::from(s.fix_attempts))
                    .unwrap_or_else(|| {
                        parsed
                            .get("fixAttempts")
                            .or_else(|| parsed.get("fix_attempts"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                            .max(0)
                    });
                let item_revise = attempts
                    .max(fix_attempts)
                    .max(failed_gates_by_item.get(item_id).copied().unwrap_or(0));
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
    use super::*;

    #[test]
    fn known_factory_limit_keys_match_factory_limits_serialized_fields() {
        let serialized = serde_json::to_value(af_factory_core::FactoryLimits::default())
            .expect("serialize FactoryLimits");
        let actual: BTreeSet<&str> = serialized
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = af_protocol::factory::KNOWN_FACTORY_LIMIT_KEYS
            .into_iter()
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn filter_loop_limits_for_response_strips_unknown_and_auto_merge_true() {
        let raw = json!({
            "mode": "software_factory",
            "limits": {
                "dailyBudgetUsd": 25.0,
                "maxConcurrent": 2,
                "autoMerge": true
            },
            "tuning": {
                "spotCheckPercent": 15,
                "learnFromReviews": false,
                "watchTimeoutMin": 45
            },
            "lessonVerdictKeys": ["v:item-1:10:abc:1"]
        });
        assert_eq!(
            filter_loop_limits_for_response(&raw),
            json!({
                "mode": "software_factory",
                "limits": {
                    "dailyBudgetUsd": 25.0
                },
                "tuning": {
                    "spotCheckPercent": 15,
                    "learnFromReviews": false
                }
            })
        );
    }

    #[test]
    fn learn_from_reviews_defaults_true_and_sanitizes_lesson_keys_and_secrets() {
        assert!(factory_learn_from_reviews_enabled(None));
        assert!(factory_learn_from_reviews_enabled(Some(&json!({}))));
        assert!(factory_learn_from_reviews_enabled(Some(&json!({
            "tuning": { "spotCheckPercent": 20 }
        }))));
        assert!(factory_learn_from_reviews_enabled(Some(&json!({
            "tuning": { "learnFromReviews": null }
        }))));
        assert!(!factory_learn_from_reviews_enabled(Some(&json!({
            "tuning": { "learnFromReviews": false }
        }))));
        assert_eq!(
            normalize_factory_lesson_key("  Always   check inputs.! "),
            "always check inputs"
        );
        let sanitized = sanitize_factory_lesson_text(
            "Avoid hardcoded token sk-1234567890abcdef1234567890\n  in tests",
        )
        .expect("sanitized");
        assert!(!sanitized.contains("sk-1234567890abcdef1234567890"));
        assert!(!sanitized.contains('\n'));
        let long = "a".repeat(MAX_FACTORY_LESSON_CHARS + 50);
        assert_eq!(
            sanitize_factory_lesson_text(&long)
                .expect("capped")
                .chars()
                .count(),
            MAX_FACTORY_LESSON_CHARS
        );
        let sha_marker = "[REDACTED sha256:0123456789ab]";
        let prefix = "a".repeat(MAX_FACTORY_LESSON_CHARS - 6);
        let with_sha = format!("{prefix}{sha_marker} tail");
        let cut = crate::self_improvement::truncate_preserving_redacted_markers(
            &with_sha,
            MAX_FACTORY_LESSON_CHARS,
        );
        assert_eq!(cut, prefix);
        assert!(!cut.contains("[REDACTED sha256:"));
        let legacy_str = existing_lesson_payload("\"Legacy string lesson\"", "fallback", "t");
        assert_eq!(legacy_str.get("text"), Some(&json!("Legacy string lesson")));
        let legacy_obj = existing_lesson_payload(r#"{"lesson":"Legacy object lesson"}"#, "fb", "t");
        assert_eq!(legacy_obj.get("text"), Some(&json!("Legacy object lesson")));
        let legacy_raw = existing_lesson_payload("Raw non-json lesson", "fallback", "t");
        assert_eq!(legacy_raw.get("text"), Some(&json!("Raw non-json lesson")));
    }
}
