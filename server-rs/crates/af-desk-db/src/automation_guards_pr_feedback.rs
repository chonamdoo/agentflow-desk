use std::collections::BTreeSet;

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read::get_inbox_item_on_conn;
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

pub const AUTOMATION_ADMISSION_WAITING: &str = "waiting";
pub const AUTOMATION_ADMISSION_RESERVED: &str = "reserved";
pub const AUTOMATION_ADMISSION_RELEASED: &str = "released";
pub const MAX_PR_FEEDBACK_NOTIFICATIONS_PER_PR: i64 = 3;

const MS_PER_UTC_DAY: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationGuardDenyReason {
    Disabled,
    DuplicateSlot,
    Overlap,
    MaxConcurrent,
    MaxPerDay,
    QuietHours,
}

impl AutomationGuardDenyReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::DuplicateSlot => "duplicate_slot",
            Self::Overlap => "overlap",
            Self::MaxConcurrent => "max_concurrent",
            Self::MaxPerDay => "max_per_day",
            Self::QuietHours => "quiet_hours",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationAdmissionMode {
    ReserveSlot,
    EnqueueWait,
}

#[derive(Debug, Clone)]
pub struct AutomationAdmissionRequest<'a> {
    pub automation_id: &'a str,
    pub project_id: Option<&'a str>,
    pub triggered_by: &'a str,
    pub slot_key: Option<&'a str>,
    pub work_key_override: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub now_ms: i64,
    pub max_concurrent: i64,
    pub max_per_day: Option<i64>,
    pub quiet_hours_active: bool,
    pub overlap_policy_skip: bool,
    pub force: bool,
    pub allow_when_disabled: bool,
    pub mode: AutomationAdmissionMode,
    pub promote_run_id: Option<&'a str>,
    pub record_skip_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationAdmissionAudit {
    pub reason: AutomationGuardDenyReason,
    pub limit: Option<i64>,
    pub observed: Option<i64>,
    pub skipped_run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomationAdmissionOutcome {
    Admitted {
        run_id: String,
        admission_state: String,
        active_concurrent: i64,
        used_today: i64,
        promoted: bool,
    },
    Denied(AutomationAdmissionAudit),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationScheduleCursorRecord {
    pub automation_id: String,
    pub project_scope_key: String,
    pub schedule_version: String,
    pub evaluated_through_ms: i64,
    pub last_claimed_slot_ms: Option<i64>,
    pub pending_slot_ms: Option<i64>,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct AdvanceAutomationCursorRequest<'a> {
    pub automation_id: &'a str,
    pub project_scope_key: &'a str,
    pub schedule_version: &'a str,
    pub now_ms: i64,
    pub missed_slots_ms: &'a [i64],
    pub catch_up_missed: bool,
    pub claim_slot_ms: Option<i64>,
    pub clear_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvanceAutomationCursorResult {
    pub cursor: AutomationScheduleCursorRecord,
    pub schedule_reset: bool,
    pub initialized: bool,
    pub candidate_slot_ms: Option<i64>,
    pub skipped_missed_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPrFeedbackCategory {
    CiFailure,
    ChangesRequested,
    MergeConflict,
}

impl SessionPrFeedbackCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CiFailure => "ci_failure",
            Self::ChangesRequested => "changes_requested",
            Self::MergeConflict => "merge_conflict",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPrLinkRecord {
    pub session_id: String,
    pub repository: String,
    pub pr_number: i64,
    pub created_at: String,
    pub closed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPrFeedbackDeliveryRecord {
    pub session_id: String,
    pub repository: String,
    pub pr_number: i64,
    pub head_sha: String,
    pub inbox_item_id: String,
    pub category: String,
    pub summary_json: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct BindSessionPrLinkInput<'a> {
    pub session_id: &'a str,
    pub repository: &'a str,
    pub pr_number: i64,
    pub server_verified: bool,
}

#[derive(Debug, Clone)]
pub struct SessionPrFeedbackInput<'a> {
    pub session_id: &'a str,
    pub repository: &'a str,
    pub pr_number: i64,
    pub head_sha: &'a str,
    pub category: SessionPrFeedbackCategory,
    pub project_id: Option<&'a str>,
    pub title: &'a str,
    pub body: Option<&'a str>,
    pub pr_json: &'a Value,
    pub summary_json: &'a Value,
    pub max_notifications_per_pr: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionPrFeedbackOutcome {
    Created {
        delivery: SessionPrFeedbackDeliveryRecord,
        inbox_item_id: String,
        notification_count: i64,
    },
    UpdatedExistingHead {
        delivery: SessionPrFeedbackDeliveryRecord,
        inbox_item_id: String,
        notification_count: i64,
    },
    CapReached {
        notification_count: i64,
        limit: i64,
    },
    LinkNotActive,
}

pub trait AutomationGuardAdmissionStore {
    fn try_admit_automation_run(
        &self,
        req: &AutomationAdmissionRequest<'_>,
    ) -> Result<AutomationAdmissionOutcome, DbError>;

    fn load_or_advance_automation_cursor(
        &self,
        req: &AdvanceAutomationCursorRequest<'_>,
    ) -> Result<AdvanceAutomationCursorResult, DbError>;
}

pub trait SessionPrFeedbackStore {
    fn bind_session_verified_pr(
        &self,
        input: &BindSessionPrLinkInput<'_>,
    ) -> Result<SessionPrLinkRecord, DbError>;

    fn list_active_session_pr_links(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<SessionPrLinkRecord>, DbError>;

    fn mark_session_pr_closed(
        &self,
        session_id: &str,
        repository: &str,
        pr_number: i64,
    ) -> Result<bool, DbError>;

    fn record_session_pr_feedback_once(
        &self,
        input: &SessionPrFeedbackInput<'_>,
    ) -> Result<SessionPrFeedbackOutcome, DbError>;
}

fn utc_calendar_day_bounds_ms(now_ms: i64) -> (i64, i64) {
    let day_start = now_ms.div_euclid(MS_PER_UTC_DAY) * MS_PER_UTC_DAY;
    (day_start, day_start.saturating_add(MS_PER_UTC_DAY))
}

fn format_millis_rfc3339(ms: i64) -> Result<String, DbError> {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.to_rfc3339())
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_timestamp",
            message: format!("Timestamp millis out of range: {ms}"),
        })
}

fn require_non_empty<'a>(
    raw: &'a str,
    code: &'static str,
    label: &str,
) -> Result<&'a str, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidInput {
            code,
            message: format!("{label} must be non-empty"),
        });
    }
    Ok(trimmed)
}

fn validate_pr_number(pr_number: i64) -> Result<i64, DbError> {
    if pr_number <= 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_pr_number",
            message: format!("PR number must be positive: {pr_number}"),
        });
    }
    Ok(pr_number)
}

fn has_duplicate_slot(
    tx: &Connection,
    automation_id: &str,
    slot_key: &str,
    project_id: Option<&str>,
    exclude_run_id: Option<&str>,
) -> Result<bool, DbError> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM automation_runs
         WHERE automation_id = ?1
           AND work_key = ?2
           AND (?3 IS NULL OR project_id = ?3 OR project_id IS NULL)
           AND (?4 IS NULL OR id != ?4)",
        params![automation_id, slot_key, project_id, exclude_run_id],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

fn count_active_concurrent_slots(
    tx: &Connection,
    automation_id: &str,
    exclude_run_id: Option<&str>,
) -> Result<i64, DbError> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM automation_runs
         WHERE automation_id = ?1
           AND status IN ('queued', 'running')
           AND admission_state = 'reserved'
           AND (?2 IS NULL OR id != ?2)",
        params![automation_id, exclude_run_id],
        |row| row.get(0),
    )?;
    Ok(count)
}

fn count_active_overlapping_slots(
    tx: &Connection,
    automation_id: &str,
    work_key: &str,
    project_id: Option<&str>,
    exclude_run_id: Option<&str>,
) -> Result<i64, DbError> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*)
         FROM automation_runs r
         JOIN automations a ON a.id = r.automation_id
         WHERE r.status IN ('queued', 'running')
           AND r.admission_state = 'reserved'
           AND (
             r.automation_id = ?1
             OR r.work_key = ?2
             OR COALESCE(a.work_key, 'automation:' || a.id) = ?2
           )
           AND (?3 IS NULL OR r.project_id IS NULL OR r.project_id = ?3)
           AND (?4 IS NULL OR r.id != ?4)",
        params![automation_id, work_key, project_id, exclude_run_id],
        |row| row.get(0),
    )?;
    Ok(count)
}

fn count_utc_day_runs(
    tx: &Connection,
    automation_id: &str,
    now_ms: i64,
    exclude_run_id: Option<&str>,
) -> Result<i64, DbError> {
    let (day_start_ms, next_day_start_ms) = utc_calendar_day_bounds_ms(now_ms);
    let mut stmt = tx.prepare(
        "SELECT status, admission_state, slot_started_at_ms, started_at, session_id
         FROM automation_runs
         WHERE automation_id = ?1
           AND status != 'skipped'
           AND admission_state = 'reserved'
           AND (?2 IS NULL OR id != ?2)",
    )?;
    let rows = stmt.query_map(params![automation_id, exclude_run_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<i64>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut count = 0_i64;
    for row in rows {
        let (status, admission_state, slot_started_at_ms, started_at, session_id) = row?;
        if admission_state == AUTOMATION_ADMISSION_WAITING
            || admission_state == AUTOMATION_ADMISSION_RELEASED
        {
            continue;
        }
        if status == "cancelled" && session_id.is_none() {
            continue;
        }
        let in_day = match slot_started_at_ms {
            Some(ms) => ms >= day_start_ms && ms < next_day_start_ms,
            None => DateTime::parse_from_rfc3339(&started_at)
                .map(|dt| {
                    let ms = dt.timestamp_millis();
                    ms >= day_start_ms && ms < next_day_start_ms
                })
                .unwrap_or(false),
        };
        if in_day {
            count += 1;
        }
    }
    Ok(count)
}

struct SkippedRunParams<'a> {
    automation_id: &'a str,
    automation_name: &'a str,
    project_id: Option<&'a str>,
    triggered_by: &'a str,
    work_key: &'a str,
    now_iso: &'a str,
    reason: AutomationGuardDenyReason,
    limit: Option<i64>,
    observed: Option<i64>,
    record_skip_run: bool,
}

fn deny_with_audit(
    tx: &Connection,
    params_in: SkippedRunParams<'_>,
) -> Result<AutomationAdmissionOutcome, DbError> {
    let started_by = if params_in.triggered_by == "manual" {
        r#"{"kind":"user"}"#
    } else {
        r#"{"kind":"automation"}"#
    };
    let skipped_run_id = if params_in.record_skip_run {
        let run_id = new_uuid();
        let scope_json = json!({ "projectId": params_in.project_id }).to_string();
        tx.execute(
            "INSERT INTO automation_runs (
                id, automation_id, project_id, status, triggered_by, started_by,
                purpose, work_key, scope, skip_reason, session_id,
                started_at, finished_at, admission_state, slot_started_at_ms
             ) VALUES (?1, ?2, ?3, 'skipped', ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?10, ?11, NULL)",
            params![
                run_id,
                params_in.automation_id,
                params_in.project_id,
                params_in.triggered_by,
                started_by,
                params_in.automation_name,
                params_in.work_key,
                scope_json,
                params_in.reason.as_str(),
                params_in.now_iso,
                AUTOMATION_ADMISSION_RELEASED,
            ],
        )?;
        Some(run_id)
    } else {
        None
    };
    let decision = if params_in.record_skip_run {
        "skipped"
    } else {
        "deferred"
    };
    append_event_on_conn(
        tx,
        None,
        "automation.guard.denied",
        &json!({
            "automationId": params_in.automation_id,
            "decision": decision,
            "reason": params_in.reason.as_str(),
            "limit": params_in.limit,
            "observed": params_in.observed,
            "skippedRunId": skipped_run_id,
        }),
    )?;
    Ok(AutomationAdmissionOutcome::Denied(
        AutomationAdmissionAudit {
            reason: params_in.reason,
            limit: params_in.limit,
            observed: params_in.observed,
            skipped_run_id,
        },
    ))
}

fn read_cursor_row(
    tx: &Connection,
    automation_id: &str,
    project_scope_key: &str,
) -> Result<Option<AutomationScheduleCursorRecord>, DbError> {
    tx.query_row(
        "SELECT automation_id, project_scope_key, schedule_version, evaluated_through_ms, last_claimed_slot_ms, pending_slot_ms, updated_at
         FROM automation_schedule_cursors
         WHERE automation_id = ?1 AND project_scope_key = ?2
         LIMIT 1",
        params![automation_id, project_scope_key],
        |row| {
            Ok(AutomationScheduleCursorRecord {
                automation_id: row.get(0)?,
                project_scope_key: row.get(1)?,
                schedule_version: row.get(2)?,
                evaluated_through_ms: row.get(3)?,
                last_claimed_slot_ms: row.get(4)?,
                pending_slot_ms: row.get(5)?,
                updated_at: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

fn read_pr_link_row(
    tx: &Connection,
    session_id: &str,
    repository: &str,
    pr_number: i64,
) -> Result<SessionPrLinkRecord, DbError> {
    tx.query_row(
        "SELECT session_id, repository, pr_number, created_at, closed_at
         FROM session_pr_links
         WHERE session_id = ?1 AND repository = ?2 AND pr_number = ?3
         LIMIT 1",
        params![session_id, repository, pr_number],
        |row| {
            Ok(SessionPrLinkRecord {
                session_id: row.get(0)?,
                repository: row.get(1)?,
                pr_number: row.get(2)?,
                created_at: row.get(3)?,
                closed_at: row.get(4)?,
            })
        },
    )
    .map_err(Into::into)
}

fn read_delivery_row(
    tx: &Connection,
    session_id: &str,
    repository: &str,
    pr_number: i64,
    head_sha: &str,
) -> Result<Option<SessionPrFeedbackDeliveryRecord>, DbError> {
    tx.query_row(
        "SELECT session_id, repository, pr_number, head_sha, inbox_item_id, category, summary_json, created_at, updated_at
         FROM session_pr_feedback_deliveries
         WHERE session_id = ?1 AND repository = ?2 AND pr_number = ?3 AND head_sha = ?4
         LIMIT 1",
        params![session_id, repository, pr_number, head_sha],
        |row| {
            Ok(SessionPrFeedbackDeliveryRecord {
                session_id: row.get(0)?,
                repository: row.get(1)?,
                pr_number: row.get(2)?,
                head_sha: row.get(3)?,
                inbox_item_id: row.get(4)?,
                category: row.get(5)?,
                summary_json: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

impl AutomationGuardAdmissionStore for DeskDb {
    fn try_admit_automation_run(
        &self,
        req: &AutomationAdmissionRequest<'_>,
    ) -> Result<AutomationAdmissionOutcome, DbError> {
        let automation_id =
            require_non_empty(req.automation_id, "invalid_request", "automation_id")?;
        if req.max_concurrent < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_guard",
                message: format!("max_concurrent must be >= 1, got {}", req.max_concurrent),
            });
        }
        if let Some(limit) = req.max_per_day
            && limit < 0
        {
            return Err(DbError::InvalidInput {
                code: "invalid_guard",
                message: format!("max_per_day must be >= 0, got {limit}"),
            });
        }
        if req.mode == AutomationAdmissionMode::EnqueueWait && req.promote_run_id.is_some() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "promote_run_id cannot be used with EnqueueWait".to_string(),
            });
        }
        let now_str = format_millis_rfc3339(req.now_ms)?;
        let triggered_by = require_non_empty(req.triggered_by, "invalid_request", "triggered_by")?;
        let slot_key = req.slot_key.map(str::trim).filter(|s| !s.is_empty());
        let project_id = req.project_id.map(str::trim).filter(|s| !s.is_empty());
        let work_key_override = req
            .work_key_override
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let promote_run_id = req.promote_run_id.map(str::trim).filter(|s| !s.is_empty());
        let session_id = req.session_id.map(str::trim).filter(|s| !s.is_empty());

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (auto_name, auto_enabled, auto_work_key): (String, i64, Option<String>) = tx
                    .query_row(
                        "SELECT name, enabled, work_key FROM automations WHERE id = ?1 LIMIT 1",
                        [automation_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "automation_not_found",
                        message: format!("No automation {automation_id}"),
                    })?;

                let fallback_work_key = format!("automation:{automation_id}");
                let base_work_key = work_key_override
                    .or(auto_work_key.as_deref())
                    .unwrap_or(&fallback_work_key);
                let run_work_key = slot_key.unwrap_or(base_work_key);

                if let Some(pid) = promote_run_id {
                    let row: Option<(String, String, String)> = tx
                        .query_row(
                            "SELECT automation_id, status, admission_state
                             FROM automation_runs
                             WHERE id = ?1
                             LIMIT 1",
                            [pid],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    let Some((row_auto_id, row_status, row_admission_state)) = row else {
                        return Err(DbError::NotFound {
                            code: "automation_run_not_found",
                            message: format!("No automation run {pid}"),
                        });
                    };
                    if row_auto_id != automation_id {
                        return Err(DbError::InvalidInput {
                            code: "invalid_request",
                            message: "promote_run_id belongs to a different automation".to_string(),
                        });
                    }
                    if row_status != "queued" || row_admission_state != AUTOMATION_ADMISSION_WAITING
                    {
                        return Err(DbError::Conflict {
                            code: "invalid_admission_state",
                            message: format!(
                                "Cannot promote run {pid} from status={row_status}, admission_state={row_admission_state}"
                            ),
                        });
                    }
                }

                if auto_enabled == 0 && !req.allow_when_disabled {
                    return deny_with_audit(
                        tx,
                        SkippedRunParams {
                            automation_id,
                            automation_name: &auto_name,
                            project_id,
                            triggered_by,
                            work_key: run_work_key,
                            now_iso: &now_str,
                            reason: AutomationGuardDenyReason::Disabled,
                            limit: None,
                            observed: None,
                            record_skip_run: false,
                        },
                    );
                }

                if let Some(slot) = slot_key
                    && has_duplicate_slot(tx, automation_id, slot, project_id, promote_run_id)?
                {
                    return deny_with_audit(
                        tx,
                        SkippedRunParams {
                            automation_id,
                            automation_name: &auto_name,
                            project_id,
                            triggered_by,
                            work_key: slot,
                            now_iso: &now_str,
                            reason: AutomationGuardDenyReason::DuplicateSlot,
                            limit: None,
                            observed: None,
                            record_skip_run: false,
                        },
                    );
                }

                let active_concurrent =
                    count_active_concurrent_slots(tx, automation_id, promote_run_id)?;
                let used_today = count_utc_day_runs(tx, automation_id, req.now_ms, promote_run_id)?;

                if req.mode == AutomationAdmissionMode::EnqueueWait {
                    let run_id = new_uuid();
                    let started_by = if triggered_by == "manual" {
                        r#"{"kind":"user"}"#
                    } else {
                        r#"{"kind":"automation"}"#
                    };
                    let scope_json = json!({ "projectId": project_id }).to_string();
                    tx.execute(
                        "INSERT INTO automation_runs (
                            id, automation_id, project_id, status, triggered_by, started_by,
                            purpose, work_key, scope, skip_reason, session_id,
                            started_at, finished_at, admission_state, slot_started_at_ms
                         ) VALUES (?1, ?2, ?3, 'queued', ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, NULL, ?11, NULL)",
                        params![
                            run_id,
                            automation_id,
                            project_id,
                            triggered_by,
                            started_by,
                            auto_name,
                            run_work_key,
                            scope_json,
                            session_id,
                            now_str,
                            AUTOMATION_ADMISSION_WAITING,
                        ],
                    )?;
                    append_event_on_conn(
                        tx,
                        session_id,
                        "automation.run.waiting",
                        &json!({
                            "runId": run_id,
                            "automationId": automation_id,
                            "admissionState": AUTOMATION_ADMISSION_WAITING,
                            "triggeredBy": triggered_by,
                            "sessionId": session_id,
                        }),
                    )?;
                    return Ok(AutomationAdmissionOutcome::Admitted {
                        run_id,
                        admission_state: AUTOMATION_ADMISSION_WAITING.to_string(),
                        active_concurrent,
                        used_today,
                        promoted: false,
                    });
                }

                if req.quiet_hours_active {
                    return deny_with_audit(
                        tx,
                        SkippedRunParams {
                            automation_id,
                            automation_name: &auto_name,
                            project_id,
                            triggered_by,
                            work_key: run_work_key,
                            now_iso: &now_str,
                            reason: AutomationGuardDenyReason::QuietHours,
                            limit: None,
                            observed: None,
                            record_skip_run: req.record_skip_run,
                        },
                    );
                }

                if active_concurrent >= req.max_concurrent {
                    return deny_with_audit(
                        tx,
                        SkippedRunParams {
                            automation_id,
                            automation_name: &auto_name,
                            project_id,
                            triggered_by,
                            work_key: run_work_key,
                            now_iso: &now_str,
                            reason: AutomationGuardDenyReason::MaxConcurrent,
                            limit: Some(req.max_concurrent),
                            observed: Some(active_concurrent),
                            record_skip_run: req.record_skip_run,
                        },
                    );
                }

                if req.overlap_policy_skip && !req.force {
                    let overlap_count = count_active_overlapping_slots(
                        tx,
                        automation_id,
                        base_work_key,
                        project_id,
                        promote_run_id,
                    )?;
                    if overlap_count > 0 {
                        return deny_with_audit(
                            tx,
                            SkippedRunParams {
                                automation_id,
                                automation_name: &auto_name,
                                project_id,
                                triggered_by,
                                work_key: run_work_key,
                                now_iso: &now_str,
                                reason: AutomationGuardDenyReason::Overlap,
                                limit: Some(0),
                                observed: Some(overlap_count),
                                record_skip_run: req.record_skip_run,
                            },
                        );
                    }
                }

                if let Some(daily_limit) = req.max_per_day
                    && used_today >= daily_limit
                {
                    return deny_with_audit(
                        tx,
                        SkippedRunParams {
                            automation_id,
                            automation_name: &auto_name,
                            project_id,
                            triggered_by,
                            work_key: run_work_key,
                            now_iso: &now_str,
                            reason: AutomationGuardDenyReason::MaxPerDay,
                            limit: Some(daily_limit),
                            observed: Some(used_today),
                            record_skip_run: req.record_skip_run,
                        },
                    );
                }

                if let Some(wait_run_id) = promote_run_id {
                    let updated = tx.execute(
                        "UPDATE automation_runs
                         SET status = 'queued',
                             admission_state = ?1,
                             slot_started_at_ms = ?2,
                             started_at = ?3,
                             session_id = COALESCE(?4, session_id)
                         WHERE id = ?5 AND admission_state = ?6",
                        params![
                            AUTOMATION_ADMISSION_RESERVED,
                            req.now_ms,
                            now_str,
                            session_id,
                            wait_run_id,
                            AUTOMATION_ADMISSION_WAITING,
                        ],
                    )?;
                    if updated != 1 {
                        return Err(DbError::Conflict {
                            code: "invalid_admission_state",
                            message: format!("Failed to promote waiting run {wait_run_id}"),
                        });
                    }
                    append_event_on_conn(
                        tx,
                        session_id,
                        "automation.run.admitted",
                        &json!({
                            "runId": wait_run_id,
                            "automationId": automation_id,
                            "admissionState": AUTOMATION_ADMISSION_RESERVED,
                            "promoted": true,
                            "sessionId": session_id,
                        }),
                    )?;
                    return Ok(AutomationAdmissionOutcome::Admitted {
                        run_id: wait_run_id.to_string(),
                        admission_state: AUTOMATION_ADMISSION_RESERVED.to_string(),
                        active_concurrent: active_concurrent + 1,
                        used_today: used_today + 1,
                        promoted: true,
                    });
                }

                let run_id = new_uuid();
                let started_by = if triggered_by == "manual" {
                    r#"{"kind":"user"}"#
                } else {
                    r#"{"kind":"automation"}"#
                };
                let scope_json = json!({ "projectId": project_id }).to_string();
                tx.execute(
                    "INSERT INTO automation_runs (
                        id, automation_id, project_id, status, triggered_by, started_by,
                        purpose, work_key, scope, skip_reason, session_id,
                        started_at, finished_at, admission_state, slot_started_at_ms
                     ) VALUES (?1, ?2, ?3, 'queued', ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, NULL, ?11, ?12)",
                    params![
                        run_id,
                        automation_id,
                        project_id,
                        triggered_by,
                        started_by,
                        auto_name,
                        run_work_key,
                        scope_json,
                        session_id,
                        now_str,
                        AUTOMATION_ADMISSION_RESERVED,
                        req.now_ms,
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    session_id,
                    "automation.run.started",
                    &json!({
                        "runId": run_id,
                        "automationId": automation_id,
                        "status": "queued",
                        "admissionState": AUTOMATION_ADMISSION_RESERVED,
                        "triggeredBy": triggered_by,
                        "sessionId": session_id,
                    }),
                )?;
                Ok(AutomationAdmissionOutcome::Admitted {
                    run_id,
                    admission_state: AUTOMATION_ADMISSION_RESERVED.to_string(),
                    active_concurrent: active_concurrent + 1,
                    used_today: used_today + 1,
                    promoted: false,
                })
            })
        })
    }

    fn load_or_advance_automation_cursor(
        &self,
        req: &AdvanceAutomationCursorRequest<'_>,
    ) -> Result<AdvanceAutomationCursorResult, DbError> {
        let automation_id =
            require_non_empty(req.automation_id, "invalid_request", "automation_id")?;
        let project_scope_key = require_non_empty(
            req.project_scope_key,
            "invalid_request",
            "project_scope_key",
        )?;
        let schedule_version =
            require_non_empty(req.schedule_version, "invalid_request", "schedule_version")?;
        let updated_at = format_millis_rfc3339(req.now_ms)?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(existing) = read_cursor_row(tx, automation_id, project_scope_key)? else {
                    tx.execute(
                        "INSERT INTO automation_schedule_cursors (
                            automation_id, project_scope_key, schedule_version,
                            evaluated_through_ms, last_claimed_slot_ms, pending_slot_ms, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)",
                        params![
                            automation_id,
                            project_scope_key,
                            schedule_version,
                            req.now_ms,
                            req.claim_slot_ms,
                            updated_at,
                        ],
                    )?;
                    let cursor = AutomationScheduleCursorRecord {
                        automation_id: automation_id.to_string(),
                        project_scope_key: project_scope_key.to_string(),
                        schedule_version: schedule_version.to_string(),
                        evaluated_through_ms: req.now_ms,
                        last_claimed_slot_ms: req.claim_slot_ms,
                        pending_slot_ms: None,
                        updated_at,
                    };
                    return Ok(AdvanceAutomationCursorResult {
                        cursor,
                        schedule_reset: false,
                        initialized: true,
                        candidate_slot_ms: None,
                        skipped_missed_count: 0,
                    });
                };

                if existing.schedule_version != schedule_version {
                    tx.execute(
                        "UPDATE automation_schedule_cursors
                         SET schedule_version = ?1,
                             evaluated_through_ms = ?2,
                             last_claimed_slot_ms = ?3,
                             pending_slot_ms = NULL,
                             updated_at = ?4
                         WHERE automation_id = ?5 AND project_scope_key = ?6",
                        params![
                            schedule_version,
                            req.now_ms,
                            req.claim_slot_ms,
                            updated_at,
                            automation_id,
                            project_scope_key,
                        ],
                    )?;
                    let cursor = AutomationScheduleCursorRecord {
                        automation_id: automation_id.to_string(),
                        project_scope_key: project_scope_key.to_string(),
                        schedule_version: schedule_version.to_string(),
                        evaluated_through_ms: req.now_ms,
                        last_claimed_slot_ms: req.claim_slot_ms,
                        pending_slot_ms: None,
                        updated_at,
                    };
                    return Ok(AdvanceAutomationCursorResult {
                        cursor,
                        schedule_reset: true,
                        initialized: false,
                        candidate_slot_ms: None,
                        skipped_missed_count: 0,
                    });
                }

                let mut eligible: BTreeSet<i64> = BTreeSet::new();
                for &slot_ms in req.missed_slots_ms {
                    if slot_ms > existing.evaluated_through_ms
                        && slot_ms <= req.now_ms
                        && existing
                            .last_claimed_slot_ms
                            .is_none_or(|last| slot_ms > last)
                    {
                        eligible.insert(slot_ms);
                    }
                }
                let latest_new = eligible.iter().next_back().copied();
                let unclaimed_pending = existing
                    .pending_slot_ms
                    .filter(|p| existing.last_claimed_slot_ms.is_none_or(|last| *p > last));

                let (mut candidate_slot_ms, skipped_missed_count) = if req.catch_up_missed {
                    let chosen = match (unclaimed_pending, latest_new) {
                        (Some(p), Some(n)) => Some(p.max(n)),
                        (Some(p), None) => Some(p),
                        (None, Some(n)) => Some(n),
                        (None, None) => None,
                    };
                    let mut skipped = eligible
                        .len()
                        .saturating_sub(usize::from(latest_new.is_some()));
                    if let (Some(p), Some(n)) = (unclaimed_pending, latest_new)
                        && n > p
                    {
                        skipped += 1;
                    }
                    (chosen, skipped)
                } else {
                    (None, eligible.len())
                };

                let mut new_last_claimed = existing.last_claimed_slot_ms;
                let mut new_pending = if req.catch_up_missed && !req.clear_pending {
                    candidate_slot_ms
                } else {
                    None
                };

                if let Some(claimed) = req.claim_slot_ms {
                    if new_last_claimed.is_none_or(|prev| claimed >= prev) {
                        new_last_claimed = Some(claimed);
                    }
                    if new_pending.is_some_and(|p| p <= claimed) {
                        new_pending = None;
                    }
                    if candidate_slot_ms.is_some_and(|c| c <= claimed) {
                        candidate_slot_ms = None;
                    }
                }

                let new_evaluated_through = existing.evaluated_through_ms.max(req.now_ms);
                tx.execute(
                    "UPDATE automation_schedule_cursors
                     SET evaluated_through_ms = ?1,
                         last_claimed_slot_ms = ?2,
                         pending_slot_ms = ?3,
                         updated_at = ?4
                     WHERE automation_id = ?5 AND project_scope_key = ?6",
                    params![
                        new_evaluated_through,
                        new_last_claimed,
                        new_pending,
                        updated_at,
                        automation_id,
                        project_scope_key,
                    ],
                )?;

                let cursor = AutomationScheduleCursorRecord {
                    automation_id: automation_id.to_string(),
                    project_scope_key: project_scope_key.to_string(),
                    schedule_version: schedule_version.to_string(),
                    evaluated_through_ms: new_evaluated_through,
                    last_claimed_slot_ms: new_last_claimed,
                    pending_slot_ms: new_pending,
                    updated_at,
                };
                Ok(AdvanceAutomationCursorResult {
                    cursor,
                    schedule_reset: false,
                    initialized: false,
                    candidate_slot_ms,
                    skipped_missed_count,
                })
            })
        })
    }
}

impl SessionPrFeedbackStore for DeskDb {
    fn bind_session_verified_pr(
        &self,
        input: &BindSessionPrLinkInput<'_>,
    ) -> Result<SessionPrLinkRecord, DbError> {
        if !input.server_verified {
            return Err(DbError::Forbidden {
                code: "pr_link_unverified",
                message: "PR binding requires server verification".to_string(),
            });
        }
        let session_id = require_non_empty(input.session_id, "invalid_request", "session_id")?;
        let repository = require_non_empty(input.repository, "invalid_request", "repository")?;
        let pr_number = validate_pr_number(input.pr_number)?;
        let now = now_iso();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let session_exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM sessions WHERE id = ?1 LIMIT 1",
                        [session_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if session_exists.is_none() {
                    return Err(DbError::NotFound {
                        code: "session_not_found",
                        message: format!("No session {session_id}"),
                    });
                }
                tx.execute(
                    "INSERT INTO session_pr_links (session_id, repository, pr_number, created_at, closed_at)
                     VALUES (?1, ?2, ?3, ?4, NULL)
                     ON CONFLICT(session_id, repository, pr_number) DO UPDATE SET
                       closed_at = NULL",
                    params![session_id, repository, pr_number, now],
                )?;
                read_pr_link_row(tx, session_id, repository, pr_number)
            })
        })
    }

    fn list_active_session_pr_links(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<SessionPrLinkRecord>, DbError> {
        let sid = session_id.map(str::trim).filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            let mut stmt = match sid {
                Some(_) => conn.prepare(
                    "SELECT l.session_id, l.repository, l.pr_number, l.created_at, l.closed_at
                     FROM session_pr_links l
                     INNER JOIN sessions s ON s.id = l.session_id
                     WHERE l.closed_at IS NULL
                       AND s.archived_at IS NULL
                       AND s.ended_at IS NULL
                       AND s.status NOT IN ('archived', 'closed', 'ended', 'cancelled')
                       AND l.session_id = ?1
                     ORDER BY l.created_at ASC, l.repository ASC, l.pr_number ASC",
                )?,
                None => conn.prepare(
                    "SELECT l.session_id, l.repository, l.pr_number, l.created_at, l.closed_at
                     FROM session_pr_links l
                     INNER JOIN sessions s ON s.id = l.session_id
                     WHERE l.closed_at IS NULL
                       AND s.archived_at IS NULL
                       AND s.ended_at IS NULL
                       AND s.status NOT IN ('archived', 'closed', 'ended', 'cancelled')
                     ORDER BY l.created_at ASC, l.repository ASC, l.pr_number ASC",
                )?,
            };
            let mapper = |row: &rusqlite::Row<'_>| {
                Ok(SessionPrLinkRecord {
                    session_id: row.get(0)?,
                    repository: row.get(1)?,
                    pr_number: row.get(2)?,
                    created_at: row.get(3)?,
                    closed_at: row.get(4)?,
                })
            };
            let rows = match sid {
                Some(s) => stmt.query_map([s], mapper)?,
                None => stmt.query_map([], mapper)?,
            };
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn mark_session_pr_closed(
        &self,
        session_id: &str,
        repository: &str,
        pr_number: i64,
    ) -> Result<bool, DbError> {
        let session_id = require_non_empty(session_id, "invalid_request", "session_id")?;
        let repository = require_non_empty(repository, "invalid_request", "repository")?;
        let pr_number = validate_pr_number(pr_number)?;
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE session_pr_links
                     SET closed_at = COALESCE(closed_at, ?1)
                     WHERE session_id = ?2 AND repository = ?3 AND pr_number = ?4",
                    params![now, session_id, repository, pr_number],
                )?;
                Ok(updated > 0)
            })
        })
    }

    fn record_session_pr_feedback_once(
        &self,
        input: &SessionPrFeedbackInput<'_>,
    ) -> Result<SessionPrFeedbackOutcome, DbError> {
        let session_id = require_non_empty(input.session_id, "invalid_request", "session_id")?;
        let repository = require_non_empty(input.repository, "invalid_request", "repository")?;
        let pr_number = validate_pr_number(input.pr_number)?;
        let head_sha = require_non_empty(input.head_sha, "invalid_request", "head_sha")?;
        let title = require_non_empty(input.title, "invalid_request", "title")?;
        let project_id = input.project_id.map(str::trim).filter(|s| !s.is_empty());
        let summary_json = serde_json::to_string(input.summary_json)?;
        let pr_json = serde_json::to_string(input.pr_json)?;
        let limit = input
            .max_notifications_per_pr
            .unwrap_or(MAX_PR_FEEDBACK_NOTIFICATIONS_PER_PR)
            .clamp(1, MAX_PR_FEEDBACK_NOTIFICATIONS_PER_PR);
        let now = now_iso();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let link_active: Option<i64> = tx
                    .query_row(
                        "SELECT 1
                         FROM session_pr_links l
                         INNER JOIN sessions s ON s.id = l.session_id
                         WHERE l.session_id = ?1
                           AND l.repository = ?2
                           AND l.pr_number = ?3
                           AND l.closed_at IS NULL
                           AND s.archived_at IS NULL
                           AND s.ended_at IS NULL
                           AND s.status NOT IN ('archived', 'closed', 'ended', 'cancelled')
                         LIMIT 1",
                        params![session_id, repository, pr_number],
                        |row| row.get(0),
                    )
                    .optional()?;
                if link_active.is_none() {
                    return Ok(SessionPrFeedbackOutcome::LinkNotActive);
                }

                let notification_count: i64 = tx.query_row(
                    "SELECT COUNT(*)
                     FROM session_pr_feedback_deliveries
                     WHERE session_id = ?1 AND repository = ?2 AND pr_number = ?3",
                    params![session_id, repository, pr_number],
                    |row| row.get(0),
                )?;

                if let Some(existing) =
                    read_delivery_row(tx, session_id, repository, pr_number, head_sha)?
                {
                    let updated_inbox = tx.execute(
                        "UPDATE inbox_items
                         SET title = ?1,
                             body = ?2,
                             pr = ?3,
                             attempts = attempts + 1,
                             updated_at = ?4
                         WHERE id = ?5",
                        params![title, input.body, pr_json, now, existing.inbox_item_id],
                    )?;
                    let (inbox_item_id, event_type) = if updated_inbox == 0 {
                        let replacement_id = new_uuid();
                        tx.execute(
                            "INSERT INTO inbox_items (
                                id, kind, status, priority, notify, title, body,
                                project_id, session_id, pr, attempts, created_at, updated_at
                             ) VALUES (?1, 'pr_feedback', 'open', 'normal', 'needs_you', ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
                            params![
                                replacement_id,
                                title,
                                input.body,
                                project_id,
                                session_id,
                                pr_json,
                                now,
                            ],
                        )?;
                        (replacement_id, "inbox.created")
                    } else {
                        (existing.inbox_item_id.clone(), "inbox.updated")
                    };
                    tx.execute(
                        "UPDATE session_pr_feedback_deliveries
                         SET inbox_item_id = ?1,
                             category = ?2,
                             summary_json = ?3,
                             updated_at = ?4
                         WHERE session_id = ?5 AND repository = ?6 AND pr_number = ?7 AND head_sha = ?8",
                        params![
                            inbox_item_id,
                            input.category.as_str(),
                            summary_json,
                            now,
                            session_id,
                            repository,
                            pr_number,
                            head_sha,
                        ],
                    )?;
                    let item = get_inbox_item_on_conn(tx, &inbox_item_id)?;
                    append_event_on_conn(
                        tx,
                        Some(session_id),
                        event_type,
                        &json!({ "item": item, "category": input.category.as_str(), "headSha": head_sha }),
                    )?;
                    let updated = SessionPrFeedbackDeliveryRecord {
                        inbox_item_id: inbox_item_id.clone(),
                        category: input.category.as_str().to_string(),
                        summary_json,
                        updated_at: now,
                        ..existing
                    };
                    return Ok(SessionPrFeedbackOutcome::UpdatedExistingHead {
                        inbox_item_id,
                        delivery: updated,
                        notification_count,
                    });
                }

                if notification_count >= limit {
                    return Ok(SessionPrFeedbackOutcome::CapReached {
                        notification_count,
                        limit,
                    });
                }

                let inbox_item_id = new_uuid();
                tx.execute(
                    "INSERT INTO inbox_items (
                        id, kind, status, priority, notify, title, body,
                        project_id, session_id, pr, attempts, created_at, updated_at
                     ) VALUES (?1, 'pr_feedback', 'open', 'normal', 'needs_you', ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
                    params![
                        inbox_item_id,
                        title,
                        input.body,
                        project_id,
                        session_id,
                        pr_json,
                        now,
                    ],
                )?;
                tx.execute(
                    "INSERT INTO session_pr_feedback_deliveries (
                        session_id, repository, pr_number, head_sha, inbox_item_id,
                        category, summary_json, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    params![
                        session_id,
                        repository,
                        pr_number,
                        head_sha,
                        inbox_item_id,
                        input.category.as_str(),
                        summary_json,
                        now,
                    ],
                )?;
                let item = get_inbox_item_on_conn(tx, &inbox_item_id)?;
                append_event_on_conn(
                    tx,
                    Some(session_id),
                    "inbox.created",
                    &json!({ "item": item, "category": input.category.as_str(), "headSha": head_sha }),
                )?;
                let delivery = SessionPrFeedbackDeliveryRecord {
                    session_id: session_id.to_string(),
                    repository: repository.to_string(),
                    pr_number,
                    head_sha: head_sha.to_string(),
                    inbox_item_id: inbox_item_id.clone(),
                    category: input.category.as_str().to_string(),
                    summary_json,
                    created_at: now.clone(),
                    updated_at: now,
                };
                Ok(SessionPrFeedbackOutcome::Created {
                    delivery,
                    inbox_item_id,
                    notification_count: notification_count + 1,
                })
            })
        })
    }
}

#[cfg(test)]
mod automation_guards_pr_feedback_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::*;
    use crate::test_support::migrations_dir;

    fn temp_db_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-desk-db-g5-2363-{label}-{}-{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn seed_automation(db: &DeskDb, id: &str, enabled: bool, work_key: Option<&str>) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO automations (id, name, enabled, source, trigger, action, target, guards, work_key, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'user', '{}', '{}', '{}', '{}', ?4, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                params![id, format!("Auto {id}"), i64::from(enabled), work_key],
            )?;
            Ok(())
        })
        .expect("seed automation");
    }

    fn seed_session(db: &DeskDb, session_id: &str, project_id: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES (?1, 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                [project_id],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES (?1, ?2, 'agent', '{\"kind\":\"human\"}', 'PR test', 'wk:pr', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', '/tmp/alpha', '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                params![session_id, project_id],
            )?;
            Ok(())
        })
        .expect("seed session");
    }

    fn base_admission_req<'a>(
        automation_id: &'a str,
        now_ms: i64,
    ) -> AutomationAdmissionRequest<'a> {
        AutomationAdmissionRequest {
            automation_id,
            project_id: Some("p1"),
            triggered_by: "cron",
            slot_key: None,
            work_key_override: None,
            session_id: None,
            now_ms,
            max_concurrent: 1,
            max_per_day: None,
            quiet_hours_active: false,
            overlap_policy_skip: true,
            force: false,
            allow_when_disabled: false,
            mode: AutomationAdmissionMode::ReserveSlot,
            promote_run_id: None,
            record_skip_run: false,
        }
    }

    #[test]
    fn max_concurrent_admission_is_atomic_across_32_threads() {
        let dir = temp_db_dir("race-32");
        let db_path = dir.join("agentflow.db");
        let mig = migrations_dir();
        let seed_db = DeskDb::open(&db_path, Some(&mig)).expect("open seed db");
        seed_automation(&seed_db, "auto-race", true, Some("wk:race"));
        seed_db.close().expect("close seed db");
        drop(seed_db);

        let threads = 32_usize;
        let barrier = Arc::new(Barrier::new(threads));
        let now_ms = Utc
            .with_ymd_and_hms(2026, 12, 22, 12, 0, 0)
            .single()
            .expect("valid utc")
            .timestamp_millis();

        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            let path = db_path.clone();
            let mig_path = mig.clone();
            let gate = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let conn_db = DeskDb::open(&path, Some(&mig_path)).expect("open thread db");
                gate.wait();
                let mut req = base_admission_req("auto-race", now_ms);
                req.max_concurrent = 2;
                req.overlap_policy_skip = false;
                conn_db
                    .try_admit_automation_run(&req)
                    .expect("try_admit_automation_run")
            }));
        }

        let mut admitted = 0_usize;
        let mut denied_max_concurrent = 0_usize;
        for handle in handles {
            match handle.join().expect("thread join") {
                AutomationAdmissionOutcome::Admitted { .. } => admitted += 1,
                AutomationAdmissionOutcome::Denied(audit) => {
                    assert_eq!(audit.reason, AutomationGuardDenyReason::MaxConcurrent);
                    assert_eq!(audit.limit, Some(2));
                    denied_max_concurrent += 1;
                }
            }
        }

        assert_eq!(admitted, 2);
        assert_eq!(denied_max_concurrent, 30);

        let check_db = DeskDb::open(&db_path, Some(&mig)).expect("open check db");
        let reserved_count: i64 = check_db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM automation_runs WHERE automation_id = 'auto-race' AND status = 'queued' AND admission_state = 'reserved'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count reserved");
        assert_eq!(reserved_count, 2);
        check_db.close().expect("close check db");
        drop(check_db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_per_day_utc_boundary_force_and_wait_promotion() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        seed_automation(&db, "a1", true, Some("wk:shared"));
        seed_automation(&db, "a2", true, Some("wk:shared"));

        let day1_morning = Utc
            .with_ymd_and_hms(2026, 12, 22, 8, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();
        let day1_late = Utc
            .with_ymd_and_hms(2026, 12, 22, 23, 59, 59)
            .single()
            .expect("utc")
            .timestamp_millis();
        let day2_midnight = Utc
            .with_ymd_and_hms(2026, 12, 23, 0, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();

        let mut req1 = base_admission_req("a1", day1_morning);
        req1.max_concurrent = 2;
        req1.max_per_day = Some(2);
        req1.slot_key = Some("cron:a1:p1:2026-12-22T08:00");
        let run1_id = match db.try_admit_automation_run(&req1).expect("admit 1") {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };

        let dup = db.try_admit_automation_run(&req1).expect("dup slot");
        assert!(matches!(
            dup,
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::DuplicateSlot,
                ..
            })
        ));

        let mut quiet_req = base_admission_req("a1", day1_morning + 1_000);
        quiet_req.quiet_hours_active = true;
        quiet_req.force = true;
        quiet_req.record_skip_run = true;
        let quiet = db.try_admit_automation_run(&quiet_req).expect("quiet");
        assert!(matches!(
            quiet,
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::QuietHours,
                skipped_run_id: Some(_),
                ..
            })
        ));

        let mut wait_req = base_admission_req("a1", day1_morning + 2_000);
        wait_req.triggered_by = "manual";
        wait_req.mode = AutomationAdmissionMode::EnqueueWait;
        let wait_id = match db.try_admit_automation_run(&wait_req).expect("wait") {
            AutomationAdmissionOutcome::Admitted {
                run_id,
                admission_state,
                used_today,
                ..
            } => {
                assert_eq!(admission_state, AUTOMATION_ADMISSION_WAITING);
                assert_eq!(used_today, 1);
                run_id
            }
            other => panic!("expected waiting, got {other:?}"),
        };

        let mut wait_cancel_req = base_admission_req("a1", day1_morning + 3_000);
        wait_cancel_req.triggered_by = "manual";
        wait_cancel_req.mode = AutomationAdmissionMode::EnqueueWait;
        let cancelled_wait_id = match db
            .try_admit_automation_run(&wait_cancel_req)
            .expect("wait cancel")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting, got {other:?}"),
        };
        db.update_automation_run_state(&cancelled_wait_id, "cancelled", None, None, true)
            .expect("cancel pre-start wait");

        db.update_automation_run_state(&run1_id, "failed", None, None, true)
            .expect("fail run1");

        let mut pre_start_reserved_req = base_admission_req("a1", day1_morning + 5_000);
        pre_start_reserved_req.max_concurrent = 2;
        pre_start_reserved_req.max_per_day = Some(2);
        pre_start_reserved_req.session_id = None;
        let pre_start_reserved_id = match db
            .try_admit_automation_run(&pre_start_reserved_req)
            .expect("admit pre-start reserved")
        {
            AutomationAdmissionOutcome::Admitted {
                run_id, used_today, ..
            } => {
                assert_eq!(used_today, 2);
                run_id
            }
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&pre_start_reserved_id, "cancelled", None, None, true)
            .expect("cancel pre-start reserved without session");

        let mut promote_req = base_admission_req("a1", day1_morning + 10_000);
        promote_req.max_concurrent = 2;
        promote_req.max_per_day = Some(2);
        promote_req.session_id = Some("s-started");
        promote_req.promote_run_id = Some(&wait_id);
        let promoted = db.try_admit_automation_run(&promote_req).expect("promote");
        match promoted {
            AutomationAdmissionOutcome::Admitted {
                run_id,
                admission_state,
                used_today,
                promoted,
                ..
            } => {
                assert_eq!(run_id, wait_id);
                assert_eq!(admission_state, AUTOMATION_ADMISSION_RESERVED);
                assert_eq!(used_today, 2);
                assert!(promoted);
            }
            other => panic!("expected promoted, got {other:?}"),
        }

        db.update_automation_run_state(&wait_id, "cancelled", None, None, true)
            .expect("cancel after start");

        let mut force_day_req = base_admission_req("a1", day1_late);
        force_day_req.max_concurrent = 5;
        force_day_req.max_per_day = Some(2);
        force_day_req.force = true;
        force_day_req.overlap_policy_skip = false;
        let denied_day = db
            .try_admit_automation_run(&force_day_req)
            .expect("max per day");
        assert!(matches!(
            denied_day,
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxPerDay,
                limit: Some(2),
                observed: Some(2),
                ..
            })
        ));

        let mut day2_req = base_admission_req("a1", day2_midnight);
        day2_req.max_concurrent = 1;
        day2_req.max_per_day = Some(2);
        day2_req.slot_key = Some("cron:a1:p1:2026-12-23T00:00");
        let day2_run = match db.try_admit_automation_run(&day2_req).expect("day2 admit") {
            AutomationAdmissionOutcome::Admitted {
                run_id, used_today, ..
            } => {
                assert_eq!(used_today, 1);
                run_id
            }
            other => panic!("expected day2 admit, got {other:?}"),
        };

        let mut a2_overlap = base_admission_req("a2", day2_midnight + 1_000);
        a2_overlap.max_concurrent = 2;
        a2_overlap.overlap_policy_skip = true;
        a2_overlap.force = false;
        assert!(matches!(
            db.try_admit_automation_run(&a2_overlap).expect("overlap"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Overlap,
                ..
            })
        ));

        a2_overlap.force = true;
        assert!(matches!(
            db.try_admit_automation_run(&a2_overlap)
                .expect("force overlap"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));

        a2_overlap.max_concurrent = 1;
        assert!(matches!(
            db.try_admit_automation_run(&a2_overlap)
                .expect("force cannot bypass max_concurrent"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxConcurrent,
                limit: Some(1),
                observed: Some(1),
                ..
            })
        ));

        let mut disabled_check = base_admission_req("a1", day2_midnight + 2_000);
        db.with_conn(|conn| {
            conn.execute("UPDATE automations SET enabled = 0 WHERE id = 'a1'", [])?;
            Ok(())
        })
        .expect("disable a1");
        disabled_check.allow_when_disabled = false;
        assert!(matches!(
            db.try_admit_automation_run(&disabled_check)
                .expect("disabled"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Disabled,
                ..
            })
        ));

        let _ = day2_run;
    }

    #[test]
    fn schedule_cursor_coalesces_long_downtime_and_resets_on_edit() {
        let dir = temp_db_dir("cursor");
        let db_path = dir.join("agentflow.db");
        let mig = migrations_dir();

        let t0 = 1_797_897_600_000_i64;
        let missed: Vec<i64> = (1..=100).map(|i| t0 + i * 60_000).collect();
        let latest = *missed.last().expect("latest");

        {
            let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
            let init = db
                .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                    automation_id: "auto-c",
                    project_scope_key: "p1",
                    schedule_version: "v1",
                    now_ms: t0,
                    missed_slots_ms: &[],
                    catch_up_missed: true,
                    claim_slot_ms: None,
                    clear_pending: false,
                })
                .expect("init cursor");
            assert!(init.initialized);
            assert_eq!(init.candidate_slot_ms, None);

            let wake = db
                .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                    automation_id: "auto-c",
                    project_scope_key: "p1",
                    schedule_version: "v1",
                    now_ms: latest,
                    missed_slots_ms: &missed,
                    catch_up_missed: true,
                    claim_slot_ms: None,
                    clear_pending: false,
                })
                .expect("wake coalesce");
            assert_eq!(wake.candidate_slot_ms, Some(latest));
            assert_eq!(wake.skipped_missed_count, 99);
            assert_eq!(wake.cursor.pending_slot_ms, Some(latest));

            let claimed = db
                .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                    automation_id: "auto-c",
                    project_scope_key: "p1",
                    schedule_version: "v1",
                    now_ms: latest,
                    missed_slots_ms: &[],
                    catch_up_missed: true,
                    claim_slot_ms: Some(latest),
                    clear_pending: false,
                })
                .expect("claim latest");
            assert_eq!(claimed.cursor.last_claimed_slot_ms, Some(latest));
            assert_eq!(claimed.cursor.pending_slot_ms, None);
            db.close().expect("close");
        }

        let reopened = DeskDb::open(&db_path, Some(&mig)).expect("reopen db");
        let after_restart = reopened
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: "auto-c",
                project_scope_key: "p1",
                schedule_version: "v1",
                now_ms: latest + 10_000,
                missed_slots_ms: &missed,
                catch_up_missed: true,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("after restart");
        assert_eq!(after_restart.candidate_slot_ms, None);
        assert_eq!(after_restart.skipped_missed_count, 0);

        let edit_reset = reopened
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: "auto-c",
                project_scope_key: "p1",
                schedule_version: "v2",
                now_ms: latest + 300_000,
                missed_slots_ms: &[latest + 60_000, latest + 120_000],
                catch_up_missed: true,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("schedule edit reset");
        assert!(edit_reset.schedule_reset);
        assert_eq!(edit_reset.candidate_slot_ms, None);
        assert_eq!(edit_reset.cursor.schedule_version, "v2");
        assert_eq!(edit_reset.cursor.pending_slot_ms, None);
        assert_eq!(edit_reset.cursor.last_claimed_slot_ms, None);

        let no_catchup = reopened
            .load_or_advance_automation_cursor(&AdvanceAutomationCursorRequest {
                automation_id: "auto-c",
                project_scope_key: "p1",
                schedule_version: "v2",
                now_ms: latest + 600_000,
                missed_slots_ms: &[latest + 360_000, latest + 420_000],
                catch_up_missed: false,
                claim_slot_ms: None,
                clear_pending: false,
            })
            .expect("catchup false");
        assert_eq!(no_catchup.candidate_slot_ms, None);
        assert_eq!(no_catchup.skipped_missed_count, 2);

        reopened.close().expect("close reopened");
        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_pr_feedback_deduplicates_same_head_caps_at_three_and_excludes_closed() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        seed_session(&db, "s-pr", "p1");

        let unverified = db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-pr",
            repository: "owner/repo",
            pr_number: 42,
            server_verified: false,
        });
        assert!(matches!(unverified, Err(DbError::Forbidden { .. })));

        let invalid_pr = db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-pr",
            repository: "owner/repo",
            pr_number: 0,
            server_verified: true,
        });
        assert!(matches!(invalid_pr, Err(DbError::InvalidInput { .. })));

        let link = db
            .bind_session_verified_pr(&BindSessionPrLinkInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                server_verified: true,
            })
            .expect("bind verified pr");
        assert_eq!(link.pr_number, 42);
        assert!(link.closed_at.is_none());
        assert_eq!(
            db.list_active_session_pr_links(Some("s-pr"))
                .expect("list active")
                .len(),
            1
        );

        let pr_json = json!({ "number": 42, "url": "https://example.com/owner/repo/pull/42", "state": "open" });
        let first_inbox_id = match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "CI failed on #42",
                body: Some("check lint failed"),
                pr_json: &pr_json,
                summary_json: &json!({ "checks": 1 }),
                max_notifications_per_pr: Some(3),
            })
            .expect("first feedback")
        {
            SessionPrFeedbackOutcome::Created {
                inbox_item_id,
                notification_count,
                ..
            } => {
                assert_eq!(notification_count, 1);
                inbox_item_id
            }
            other => panic!("expected created, got {other:?}"),
        };

        match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "CI and review update on #42",
                body: Some("please fix edge case"),
                pr_json: &pr_json,
                summary_json: &json!({ "checks": 1, "reviews": 1 }),
                max_notifications_per_pr: Some(3),
            })
            .expect("same head feedback")
        {
            SessionPrFeedbackOutcome::UpdatedExistingHead {
                inbox_item_id,
                notification_count,
                delivery,
            } => {
                assert_eq!(inbox_item_id, first_inbox_id);
                assert_eq!(notification_count, 1);
                assert_eq!(delivery.category, "changes_requested");
            }
            other => panic!("expected updated existing head, got {other:?}"),
        }

        let item = db.get_inbox_item(&first_inbox_id).expect("read inbox item");
        assert_eq!(item.attempts, 2);
        assert_eq!(item.title, "CI and review update on #42");

        db.with_conn(|conn| {
            conn.execute("DELETE FROM inbox_items WHERE id = ?1", [&first_inbox_id])?;
            Ok(())
        })
        .expect("delete inbox item");

        let recreated_inbox_id = match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "Recreated after delete",
                body: Some("re-delivered"),
                pr_json: &pr_json,
                summary_json: &json!({ "recreated": true }),
                max_notifications_per_pr: Some(3),
            })
            .expect("recreate deleted inbox item")
        {
            SessionPrFeedbackOutcome::UpdatedExistingHead {
                inbox_item_id,
                notification_count,
                delivery,
            } => {
                assert_ne!(inbox_item_id, first_inbox_id);
                assert_eq!(delivery.inbox_item_id, inbox_item_id);
                assert_eq!(notification_count, 1);
                inbox_item_id
            }
            other => panic!("expected recreated updated existing head, got {other:?}"),
        };
        let recreated_item = db
            .get_inbox_item(&recreated_inbox_id)
            .expect("read recreated inbox item");
        assert_eq!(recreated_item.title, "Recreated after delete");
        assert_eq!(recreated_item.attempts, 1);

        for (sha, cat, expected_count) in [
            ("sha-2", SessionPrFeedbackCategory::MergeConflict, 2),
            ("sha-3", SessionPrFeedbackCategory::CiFailure, 3),
        ] {
            match db
                .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                    session_id: "s-pr",
                    repository: "owner/repo",
                    pr_number: 42,
                    head_sha: sha,
                    category: cat,
                    project_id: Some("p1"),
                    title: "PR update",
                    body: None,
                    pr_json: &pr_json,
                    summary_json: &json!({ "sha": sha }),
                    max_notifications_per_pr: Some(10),
                })
                .expect("head feedback")
            {
                SessionPrFeedbackOutcome::Created {
                    notification_count, ..
                } => assert_eq!(notification_count, expected_count),
                other => panic!("expected created, got {other:?}"),
            }
        }

        let capped = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-4",
                category: SessionPrFeedbackCategory::ChangesRequested,
                project_id: Some("p1"),
                title: "Fourth HEAD",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({ "sha": "sha-4" }),
                max_notifications_per_pr: Some(10),
            })
            .expect("capped feedback");
        assert_eq!(
            capped,
            SessionPrFeedbackOutcome::CapReached {
                notification_count: 3,
                limit: 3,
            }
        );

        let total_inbox: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM inbox_items WHERE kind = 'pr_feedback'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count inbox");
        assert_eq!(total_inbox, 3);

        assert!(
            db.mark_session_pr_closed("s-pr", "owner/repo", 42)
                .expect("close pr")
        );
        assert!(
            db.list_active_session_pr_links(Some("s-pr"))
                .expect("list active after close")
                .is_empty()
        );

        let closed_outcome = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-5",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "After close",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({}),
                max_notifications_per_pr: Some(3),
            })
            .expect("closed feedback");
        assert_eq!(closed_outcome, SessionPrFeedbackOutcome::LinkNotActive);

        seed_session(&db, "s-archived", "p1");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-archived",
            repository: "owner/repo",
            pr_number: 99,
            server_verified: true,
        })
        .expect("bind archived session pr");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET archived_at = '2026-12-22T01:00:00Z', status = 'archived' WHERE id = 's-archived'",
                [],
            )?;
            Ok(())
        })
        .expect("archive session");
        assert!(
            db.list_active_session_pr_links(Some("s-archived"))
                .expect("archived session excluded")
                .is_empty()
        );
        assert!(
            db.list_active_session_pr_links(None)
                .expect("all active links exclude archived")
                .is_empty()
        );
        assert_eq!(
            db.record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-archived",
                repository: "owner/repo",
                pr_number: 99,
                head_sha: "sha-arch",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "Archived session PR",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({}),
                max_notifications_per_pr: Some(3),
            })
            .expect("archived feedback"),
            SessionPrFeedbackOutcome::LinkNotActive
        );
    }
}
