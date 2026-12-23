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

type PromotedRunRow = (String, String, String, Option<String>, Option<String>);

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

    pub const fn contract_skip_reason(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::DuplicateSlot => "overlap",
            Self::Overlap => "overlap",
            Self::MaxConcurrent => "concurrency",
            Self::MaxPerDay => "daily_cap",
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
pub struct AutomationReservationReleaseReport {
    pub released_run_ids: Vec<String>,
    pub terminal_session_released: usize,
    pub expired_orphan_released: usize,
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
    UnchangedExistingHead {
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

    fn release_stale_automation_reservations(
        &self,
        automation_id: Option<&str>,
        stale_before_ms: i64,
        now_ms: i64,
    ) -> Result<AutomationReservationReleaseReport, DbError>;

    fn reconcile_orphaned_automation_runs_on_boot(&self) -> Result<usize, DbError>;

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

pub fn count_active_concurrent_slots_on_conn(
    conn: &Connection,
    automation_id: &str,
    project_id: Option<&str>,
    exclude_run_id: Option<&str>,
) -> Result<i64, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM automation_runs
         WHERE automation_id = ?1
           AND status IN ('queued', 'running')
           AND admission_state = 'reserved'
           AND (?2 IS NULL OR project_id IS NULL OR project_id = ?2)
           AND (?3 IS NULL OR id != ?3)",
        params![automation_id, project_id, exclude_run_id],
        |row| row.get(0),
    )?;
    Ok(count)
}

pub fn count_active_overlapping_slots_on_conn(
    conn: &Connection,
    automation_id: &str,
    work_key: &str,
    project_id: Option<&str>,
    exclude_run_id: Option<&str>,
) -> Result<i64, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*)
         FROM automation_runs r
         LEFT JOIN automations a ON a.id = r.automation_id
         WHERE r.status IN ('queued', 'running')
           AND r.admission_state = 'reserved'
           AND (
             r.automation_id = ?1
             OR r.work_key = ?2
             OR COALESCE(a.work_key, 'automation:' || r.automation_id) = ?2
           )
           AND (?3 IS NULL OR r.project_id IS NULL OR r.project_id = ?3)
           AND (?4 IS NULL OR r.id != ?4)",
        params![automation_id, work_key, project_id, exclude_run_id],
        |row| row.get(0),
    )?;
    Ok(count)
}

pub fn count_utc_day_runs_on_conn(
    conn: &Connection,
    automation_id: &str,
    now_ms: i64,
    exclude_run_id: Option<&str>,
) -> Result<i64, DbError> {
    let (day_start_ms, next_day_start_ms) = utc_calendar_day_bounds_ms(now_ms);
    let mut stmt = conn.prepare(
        "SELECT status, admission_state, slot_started_at_ms, started_at, session_id
         FROM automation_runs
         WHERE automation_id = ?1
           AND status != 'skipped'
           AND admission_state != 'waiting'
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
        if admission_state == AUTOMATION_ADMISSION_WAITING {
            continue;
        }
        if status == "cancelled" && session_id.is_none() {
            continue;
        }
        if admission_state == AUTOMATION_ADMISSION_RELEASED && session_id.is_none() {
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
        let skip_reason = params_in.reason.contract_skip_reason();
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
                skip_reason,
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
            "skipReason": params_in.reason.contract_skip_reason(),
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

                let mut effective_project_id = project_id.map(ToString::to_string);
                let mut effective_session_id = session_id.map(ToString::to_string);
                if let Some(pid) = promote_run_id {
                    let row: Option<PromotedRunRow> = tx
                        .query_row(
                            "SELECT automation_id, status, admission_state, project_id, session_id
                             FROM automation_runs
                             WHERE id = ?1
                             LIMIT 1",
                            [pid],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                        )
                        .optional()?;
                    let Some((
                        row_auto_id,
                        row_status,
                        row_admission_state,
                        row_project_id,
                        row_session_id,
                    )) = row
                    else {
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
                    if row_project_id.is_some() {
                        effective_project_id = row_project_id;
                    }
                    if effective_session_id.is_none() {
                        effective_session_id = row_session_id;
                    }
                }
                let project_id = effective_project_id.as_deref();
                let session_id = effective_session_id.as_deref();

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

                let active_concurrent = count_active_concurrent_slots_on_conn(
                    tx,
                    automation_id,
                    project_id,
                    promote_run_id,
                )?;
                let used_today =
                    count_utc_day_runs_on_conn(tx, automation_id, req.now_ms, promote_run_id)?;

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
                    let overlap_count = count_active_overlapping_slots_on_conn(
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

    fn release_stale_automation_reservations(
        &self,
        automation_id: Option<&str>,
        stale_before_ms: i64,
        now_ms: i64,
    ) -> Result<AutomationReservationReleaseReport, DbError> {
        let now_str = format_millis_rfc3339(now_ms)?;
        let filter_auto_id = automation_id.map(str::trim).filter(|s| !s.is_empty());

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT r.id, r.automation_id, r.slot_started_at_ms, r.started_at, r.session_id,
                            s.status, s.archived_at, s.ended_at
                     FROM automation_runs r
                     LEFT JOIN sessions s ON s.id = r.session_id
                     WHERE r.status IN ('queued', 'running')
                       AND r.admission_state = 'reserved'
                       AND (?1 IS NULL OR r.automation_id = ?1)",
                )?;
                let rows = stmt.query_map(params![filter_auto_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                })?;

                let mut candidates = Vec::new();
                for row in rows {
                    candidates.push(row?);
                }
                drop(stmt);

                let mut to_release: Vec<(String, String, &'static str, bool)> = Vec::new();
                for (
                    run_id,
                    run_auto_id,
                    slot_started_at_ms,
                    started_at,
                    run_session_id,
                    sess_status,
                    sess_archived_at,
                    sess_ended_at,
                ) in candidates
                {
                    let started_ms = slot_started_at_ms.or_else(|| {
                        DateTime::parse_from_rfc3339(&started_at)
                            .ok()
                            .map(|dt| dt.timestamp_millis())
                    });

                    if let Some(sid) = run_session_id.as_deref() {
                        let is_terminal = sess_status.is_none()
                            || sess_archived_at.is_some()
                            || sess_ended_at.is_some()
                            || matches!(
                                sess_status.as_deref(),
                                Some("archived" | "stopped" | "completed" | "failed" | "cancelled")
                            );
                        if is_terminal {
                            let next_status = match sess_status.as_deref() {
                                Some("completed") => "completed",
                                Some("failed") => "failed",
                                _ => "cancelled",
                            };
                            to_release.push((run_id, run_auto_id, next_status, true));
                            continue;
                        }
                        if matches!(sess_status.as_deref(), Some("idle" | "interrupted"))
                            && started_ms.is_some_and(|ms| ms <= stale_before_ms)
                        {
                            let open_turns: i64 = tx.query_row(
                                "SELECT COUNT(*) FROM turns
                                 WHERE session_id = ?1
                                   AND status IN ('running', 'starting', 'queued')",
                                [sid],
                                |row| row.get(0),
                            )?;
                            if open_turns == 0 {
                                let last_turn_status: Option<String> = tx
                                    .query_row(
                                        "SELECT status FROM turns
                                         WHERE session_id = ?1
                                         ORDER BY rowid DESC
                                         LIMIT 1",
                                        [sid],
                                        |row| row.get(0),
                                    )
                                    .optional()?;
                                let next_status = match last_turn_status.as_deref() {
                                    Some("completed") => "completed",
                                    Some("failed") => "failed",
                                    _ => "cancelled",
                                };
                                to_release.push((run_id, run_auto_id, next_status, true));
                            }
                        }
                        continue;
                    }

                    if started_ms.is_some_and(|ms| ms <= stale_before_ms) {
                        to_release.push((run_id, run_auto_id, "cancelled", false));
                    }
                }

                let mut released_run_ids = Vec::with_capacity(to_release.len());
                let mut terminal_session_released = 0_usize;
                let mut expired_orphan_released = 0_usize;
                for (run_id, run_auto_id, next_status, is_terminal_session) in to_release {
                    let updated = tx.execute(
                        "UPDATE automation_runs
                         SET status = ?1,
                             admission_state = ?2,
                             finished_at = COALESCE(finished_at, ?3)
                         WHERE id = ?4
                           AND status IN ('queued', 'running')
                           AND admission_state = 'reserved'",
                        params![next_status, AUTOMATION_ADMISSION_RELEASED, now_str, run_id],
                    )?;
                    if updated == 1 {
                        if is_terminal_session {
                            terminal_session_released += 1;
                        } else {
                            expired_orphan_released += 1;
                        }
                        let reason = if is_terminal_session {
                            "terminal_session"
                        } else {
                            "expired_orphan"
                        };
                        append_event_on_conn(
                            tx,
                            None,
                            "automation.reservation.released",
                            &json!({
                                "runId": run_id,
                                "automationId": run_auto_id,
                                "status": next_status,
                                "reason": reason,
                            }),
                        )?;
                        released_run_ids.push(run_id);
                    }
                }

                Ok(AutomationReservationReleaseReport {
                    released_run_ids,
                    terminal_session_released,
                    expired_orphan_released,
                })
            })
        })
    }

    fn reconcile_orphaned_automation_runs_on_boot(&self) -> Result<usize, DbError> {
        let now_str = format_millis_rfc3339(Utc::now().timestamp_millis())?;
        let error_json = serde_json::to_string(&json!({
            "code": "interrupted_by_restart",
            "message": "서버가 다시 시작되어 자동화 턴을 시작하지 못했습니다.",
        }))?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(
                    "SELECT r.id, r.automation_id
                     FROM automation_runs r
                     WHERE r.status IN ('queued', 'running')
                       AND r.admission_state = 'reserved'
                       AND (
                         r.session_id IS NULL
                         OR NOT EXISTS (
                           SELECT 1 FROM turns t WHERE t.session_id = r.session_id
                         )
                       )",
                )?;
                let orphans: Vec<(String, String)> = stmt
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut reconciled = 0_usize;
                for (run_id, automation_id) in orphans {
                    let updated = tx.execute(
                        "UPDATE automation_runs
                         SET status = 'failed',
                             admission_state = ?1,
                             finished_at = COALESCE(finished_at, ?2),
                             error = COALESCE(error, ?3)
                         WHERE id = ?4
                           AND status IN ('queued', 'running')
                           AND admission_state = 'reserved'",
                        params![AUTOMATION_ADMISSION_RELEASED, now_str, error_json, run_id],
                    )?;
                    if updated == 1 {
                        reconciled += 1;
                        append_event_on_conn(
                            tx,
                            None,
                            "automation.reservation.released",
                            &json!({
                                "runId": run_id,
                                "automationId": automation_id,
                                "status": "failed",
                                "reason": "interrupted_by_restart",
                            }),
                        )?;
                    }
                }
                Ok(reconciled)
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
        let repository = require_non_empty(input.repository, "invalid_request", "repository")?
            .to_ascii_lowercase();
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
                    params![session_id, &repository, pr_number, now],
                )?;
                read_pr_link_row(tx, session_id, &repository, pr_number)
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
                       AND s.status NOT IN ('archived', 'stopped', 'completed', 'failed', 'cancelled')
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
                       AND s.status NOT IN ('archived', 'stopped', 'completed', 'failed', 'cancelled')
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
        let repository =
            require_non_empty(repository, "invalid_request", "repository")?.to_ascii_lowercase();
        let pr_number = validate_pr_number(pr_number)?;
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE session_pr_links
                     SET closed_at = COALESCE(closed_at, ?1)
                     WHERE session_id = ?2 AND repository = ?3 AND pr_number = ?4",
                    params![now, session_id, &repository, pr_number],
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
        let repository = require_non_empty(input.repository, "invalid_request", "repository")?
            .to_ascii_lowercase();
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
                           AND s.status NOT IN ('archived', 'stopped', 'completed', 'failed', 'cancelled')
                         LIMIT 1",
                        params![session_id, &repository, pr_number],
                        |row| row.get(0),
                    )
                    .optional()?;
                if link_active.is_none() {
                    return Ok(SessionPrFeedbackOutcome::LinkNotActive);
                }

                let notification_count: i64 = tx.query_row(
                    "SELECT COUNT(*)
                     FROM session_pr_feedback_deliveries
                     WHERE repository = ?1 AND pr_number = ?2",
                    params![&repository, pr_number],
                    |row| row.get(0),
                )?;

                if let Some(existing) =
                    read_delivery_row(tx, session_id, &repository, pr_number, head_sha)?
                {
                    let existing_inbox: Option<(String, String, Option<String>, Option<String>)> =
                        tx.query_row(
                            "SELECT kind, title, body, pr FROM inbox_items WHERE id = ?1 LIMIT 1",
                            [&existing.inbox_item_id],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                        )
                        .optional()?;

                    if let Some((cur_kind, cur_title, cur_body, cur_pr)) = existing_inbox {
                        if existing.category == input.category.as_str()
                            && existing.summary_json == summary_json
                            && cur_kind == "pr_review"
                            && cur_title == title
                            && cur_body.as_deref() == input.body
                            && cur_pr.as_deref() == Some(pr_json.as_str())
                        {
                            return Ok(SessionPrFeedbackOutcome::UnchangedExistingHead {
                                inbox_item_id: existing.inbox_item_id.clone(),
                                delivery: existing,
                                notification_count,
                            });
                        }
                        tx.execute(
                            "UPDATE inbox_items
                             SET kind = 'pr_review',
                                 status = 'open',
                                 title = ?1,
                                 body = ?2,
                                 pr = ?3,
                                 attempts = CASE WHEN status = 'open' THEN attempts ELSE attempts + 1 END,
                                 resolved_at = NULL,
                                 resolution = NULL,
                                 updated_at = ?4
                             WHERE id = ?5",
                            params![title, input.body, pr_json, now, existing.inbox_item_id],
                        )?;
                        tx.execute(
                            "UPDATE session_pr_feedback_deliveries
                             SET category = ?1,
                                 summary_json = ?2,
                                 updated_at = ?3
                             WHERE session_id = ?4 AND repository = ?5 AND pr_number = ?6 AND head_sha = ?7",
                            params![
                                input.category.as_str(),
                                summary_json,
                                now,
                                session_id,
                                &repository,
                                pr_number,
                                head_sha,
                            ],
                        )?;
                        let item = get_inbox_item_on_conn(tx, &existing.inbox_item_id)?;
                        append_event_on_conn(
                            tx,
                            Some(session_id),
                            "inbox.updated",
                            &json!({ "item": item, "category": input.category.as_str(), "headSha": head_sha }),
                        )?;
                        let updated = SessionPrFeedbackDeliveryRecord {
                            category: input.category.as_str().to_string(),
                            summary_json,
                            updated_at: now,
                            ..existing
                        };
                        return Ok(SessionPrFeedbackOutcome::UpdatedExistingHead {
                            inbox_item_id: updated.inbox_item_id.clone(),
                            delivery: updated,
                            notification_count,
                        });
                    }

                    let replacement_id = new_uuid();
                    tx.execute(
                        "INSERT INTO inbox_items (
                            id, kind, status, priority, notify, title, body,
                            project_id, session_id, pr, attempts, created_at, updated_at
                         ) VALUES (?1, 'pr_review', 'open', 'normal', 'needs_you', ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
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
                    tx.execute(
                        "UPDATE session_pr_feedback_deliveries
                         SET inbox_item_id = ?1,
                             category = ?2,
                             summary_json = ?3,
                             updated_at = ?4
                         WHERE session_id = ?5 AND repository = ?6 AND pr_number = ?7 AND head_sha = ?8",
                        params![
                            replacement_id,
                            input.category.as_str(),
                            summary_json,
                            now,
                            session_id,
                            &repository,
                            pr_number,
                            head_sha,
                        ],
                    )?;
                    let item = get_inbox_item_on_conn(tx, &replacement_id)?;
                    append_event_on_conn(
                        tx,
                        Some(session_id),
                        "inbox.created",
                        &json!({ "item": item, "category": input.category.as_str(), "headSha": head_sha }),
                    )?;
                    let updated = SessionPrFeedbackDeliveryRecord {
                        inbox_item_id: replacement_id.clone(),
                        category: input.category.as_str().to_string(),
                        summary_json,
                        updated_at: now,
                        ..existing
                    };
                    return Ok(SessionPrFeedbackOutcome::UpdatedExistingHead {
                        inbox_item_id: replacement_id,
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
                let next_count = notification_count + 1;

                let inbox_item_id = new_uuid();
                tx.execute(
                    "INSERT INTO inbox_items (
                        id, kind, status, priority, notify, title, body,
                        project_id, session_id, pr, attempts, created_at, updated_at
                     ) VALUES (?1, 'pr_review', 'open', 'normal', 'needs_you', ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7)",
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
                        &repository,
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
                let pr_url = input
                    .pr_json
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                    .unwrap_or("");
                let review_ids: Vec<Value> = input
                    .summary_json
                    .get("reviewIds")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|s| Value::String(s.to_string()))
                    .collect();
                let comment_ids: Vec<Value> = input
                    .summary_json
                    .get("commentIds")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|s| Value::String(s.to_string()))
                    .collect();
                append_event_on_conn(
                    tx,
                    Some(session_id),
                    "session.pr_feedback",
                    &json!({
                        "sessionId": session_id,
                        "projectId": project_id,
                        "repository": &repository,
                        "prNumber": pr_number,
                        "headSha": head_sha,
                        "category": input.category.as_str(),
                        "url": pr_url,
                        "inboxItemId": &inbox_item_id,
                        "reviewIds": review_ids,
                        "commentIds": comment_ids,
                        "untrustedExternal": true,
                    }),
                )?;
                let delivery = SessionPrFeedbackDeliveryRecord {
                    session_id: session_id.to_string(),
                    repository,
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
                    notification_count: next_count,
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
        assert_eq!(item.kind, "pr_review");
        assert_eq!(item.attempts, 1);
        assert_eq!(item.title, "CI and review update on #42");

        let events_before: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'inbox.updated'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count updated events before");

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE inbox_items SET status = 'resolved', resolved_at = '2026-12-22T02:00:00Z' WHERE id = ?1",
                [&first_inbox_id],
            )?;
            Ok(())
        })
        .expect("resolve inbox item");

        match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "Owner/Repo",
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
            .expect("unchanged same head feedback")
        {
            SessionPrFeedbackOutcome::UnchangedExistingHead {
                inbox_item_id,
                notification_count,
                ..
            } => {
                assert_eq!(inbox_item_id, first_inbox_id);
                assert_eq!(notification_count, 1);
            }
            other => panic!("expected unchanged existing head, got {other:?}"),
        }

        let still_resolved = db.get_inbox_item(&first_inbox_id).expect("still resolved");
        assert_eq!(still_resolved.status, "resolved");
        assert_eq!(still_resolved.attempts, 1);
        let events_after: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'inbox.updated'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count updated events after");
        assert_eq!(events_before, events_after);

        match db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr",
                repository: "owner/repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::MergeConflict,
                project_id: Some("p1"),
                title: "Conflict on #42",
                body: Some("rebase needed"),
                pr_json: &pr_json,
                summary_json: &json!({ "conflict": true }),
                max_notifications_per_pr: Some(3),
            })
            .expect("changed same head reopens")
        {
            SessionPrFeedbackOutcome::UpdatedExistingHead {
                inbox_item_id,
                notification_count,
                delivery,
            } => {
                assert_eq!(inbox_item_id, first_inbox_id);
                assert_eq!(notification_count, 1);
                assert_eq!(delivery.category, "merge_conflict");
            }
            other => panic!("expected reopened update, got {other:?}"),
        }
        let reopened_item = db.get_inbox_item(&first_inbox_id).expect("reopened item");
        assert_eq!(reopened_item.status, "open");
        assert!(reopened_item.resolved_at.is_none());
        assert_eq!(reopened_item.attempts, 2);
        assert_eq!(reopened_item.title, "Conflict on #42");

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

        seed_session(&db, "s-pr-2", "p1");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-pr-2",
            repository: "Owner/Repo",
            pr_number: 42,
            server_verified: true,
        })
        .expect("bind second session same pr");

        let capped_same_head = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr-2",
                repository: "Owner/Repo",
                pr_number: 42,
                head_sha: "sha-1",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "Second session same HEAD",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({ "sha": "sha-1", "session": "s-pr-2" }),
                max_notifications_per_pr: Some(10),
            })
            .expect("capped same head across sessions");
        assert_eq!(
            capped_same_head,
            SessionPrFeedbackOutcome::CapReached {
                notification_count: 3,
                limit: 3,
            }
        );

        let capped = db
            .record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-pr-2",
                repository: "Owner/Repo",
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
                    "SELECT COUNT(*) FROM inbox_items WHERE kind = 'pr_review'",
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

        seed_session(&db, "s-stopped", "p1");
        db.bind_session_verified_pr(&BindSessionPrLinkInput {
            session_id: "s-stopped",
            repository: "owner/repo",
            pr_number: 77,
            server_verified: true,
        })
        .expect("bind stopped session pr");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'stopped', ended_at = NULL WHERE id = 's-stopped'",
                [],
            )?;
            Ok(())
        })
        .expect("stop session");
        assert!(
            db.list_active_session_pr_links(Some("s-stopped"))
                .expect("stopped session excluded")
                .is_empty()
        );
        assert_eq!(
            db.record_session_pr_feedback_once(&SessionPrFeedbackInput {
                session_id: "s-stopped",
                repository: "owner/repo",
                pr_number: 77,
                head_sha: "sha-stop",
                category: SessionPrFeedbackCategory::CiFailure,
                project_id: Some("p1"),
                title: "Stopped session PR",
                body: None,
                pr_json: &pr_json,
                summary_json: &json!({}),
                max_notifications_per_pr: Some(3),
            })
            .expect("stopped feedback"),
            SessionPrFeedbackOutcome::LinkNotActive
        );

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
        let remaining_active = db
            .list_active_session_pr_links(None)
            .expect("all active links exclude archived and stopped");
        assert_eq!(remaining_active.len(), 1);
        assert_eq!(remaining_active[0].session_id, "s-pr-2");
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

    #[test]
    fn legacy_queued_backfill_contract_skip_reasons_stale_release_and_deleted_overlap() {
        let all_mig_dir = migrations_dir();
        let temp = temp_db_dir("legacy-and-recovery");
        let pre_mig_dir = temp.join("pre_migrations");
        fs::create_dir_all(&pre_mig_dir).expect("create pre_migrations");
        let target_mig = "20261222050000_automation_guards_pr_feedback";
        for entry in fs::read_dir(&all_mig_dir).expect("read migrations dir") {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
                continue;
            }
            let dst = pre_mig_dir.join(&name);
            fs::create_dir_all(&dst).expect("dst dir");
            fs::copy(
                entry.path().join("migration.sql"),
                dst.join("migration.sql"),
            )
            .expect("copy migration.sql");
        }

        let db_path = temp.join("agentflow.db");
        {
            let pre_db = DeskDb::open(&db_path, Some(&pre_mig_dir)).expect("open pre db");
            seed_automation(&pre_db, "a-legacy", true, Some("wk:legacy"));
            pre_db
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO automation_runs (
                            id, automation_id, project_id, status, triggered_by, started_by,
                            purpose, work_key, scope, session_id, started_at
                         ) VALUES ('legacy-wait', 'a-legacy', 'p1', 'queued', 'manual', '{\"kind\":\"user\"}',
                                   'Legacy wait', 'wk:legacy', '{\"projectId\":\"p1\"}', 's-legacy-wait', '2026-12-22T01:00:00Z')",
                        [],
                    )?;
                    Ok(())
                })
                .expect("seed legacy queued wait");
            pre_db.close().expect("close pre db");
        }

        let db = DeskDb::open(&db_path, Some(&all_mig_dir)).expect("upgrade db");
        let backfilled_state: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = 'legacy-wait'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read backfilled state");
        assert_eq!(backfilled_state, AUTOMATION_ADMISSION_WAITING);

        let created_wait = db
            .create_automation_run("a-legacy", Some("p1"))
            .expect("create legacy queued run");
        let created_wait_state: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT admission_state FROM automation_runs WHERE id = ?1",
                    [&created_wait.id],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read created wait state");
        assert_eq!(created_wait_state, AUTOMATION_ADMISSION_WAITING);

        let now_ms = Utc
            .with_ymd_and_hms(2026, 12, 22, 10, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();

        let mut admit_req = base_admission_req("a-legacy", now_ms);
        admit_req.max_concurrent = 1;
        admit_req.max_per_day = Some(2);
        admit_req.record_skip_run = true;
        let run1_id = match db
            .try_admit_automation_run(&admit_req)
            .expect("admit over legacy wait")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted over backfilled wait, got {other:?}"),
        };

        let conc_skip_id = match db
            .try_admit_automation_run(&admit_req)
            .expect("concurrency skip")
        {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxConcurrent);
                audit.skipped_run_id.expect("skipped id")
            }
            other => panic!("expected concurrency deny, got {other:?}"),
        };
        assert_eq!(
            db.get_automation_run(&conc_skip_id)
                .expect("read skip")
                .skip_reason
                .as_deref(),
            Some("concurrency")
        );

        let mut quiet_req = base_admission_req("a-legacy", now_ms + 1_000);
        quiet_req.quiet_hours_active = true;
        quiet_req.record_skip_run = true;
        let quiet_skip_id = match db.try_admit_automation_run(&quiet_req).expect("quiet skip") {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::QuietHours);
                audit.skipped_run_id.expect("skipped id")
            }
            other => panic!("expected quiet deny, got {other:?}"),
        };
        assert_eq!(
            db.get_automation_run(&quiet_skip_id)
                .expect("read quiet skip")
                .skip_reason
                .as_deref(),
            Some("quiet_hours")
        );

        let audit_payload: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT payload FROM events WHERE type = 'automation.guard.denied' ORDER BY seq ASC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read audit payload");
        let parsed_audit: Value = serde_json::from_str(&audit_payload).expect("parse audit");
        assert_eq!(parsed_audit["reason"], "max_concurrent");
        assert_eq!(parsed_audit["skipReason"], "concurrency");

        let report_orphan = db
            .release_stale_automation_reservations(Some("a-legacy"), now_ms - 1, now_ms + 10_000)
            .expect("fresh orphan not released");
        assert!(report_orphan.released_run_ids.is_empty());

        let report_released = db
            .release_stale_automation_reservations(Some("a-legacy"), now_ms, now_ms + 601_000)
            .expect("expired orphan released");
        assert_eq!(report_released.expired_orphan_released, 1);
        assert_eq!(report_released.terminal_session_released, 0);
        assert_eq!(report_released.released_run_ids, vec![run1_id]);

        seed_session(&db, "s-term", "p1");
        let mut started_req = base_admission_req("a-legacy", now_ms + 602_000);
        started_req.max_concurrent = 1;
        started_req.max_per_day = Some(1);
        started_req.session_id = Some("s-term");
        let started_id = match db
            .try_admit_automation_run(&started_req)
            .expect("admit started")
        {
            AutomationAdmissionOutcome::Admitted {
                run_id, used_today, ..
            } => {
                assert_eq!(used_today, 1);
                run_id
            }
            other => panic!("expected admitted after orphan release, got {other:?}"),
        };

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'stopped' WHERE id = 's-term'",
                [],
            )?;
            Ok(())
        })
        .expect("stop session");

        let report_term = db
            .release_stale_automation_reservations(Some("a-legacy"), now_ms, now_ms + 603_000)
            .expect("terminal session released");
        assert_eq!(report_term.terminal_session_released, 1);
        assert_eq!(report_term.released_run_ids, vec![started_id]);

        let mut daily_skip_req = base_admission_req("a-legacy", now_ms + 604_000);
        daily_skip_req.max_concurrent = 2;
        daily_skip_req.max_per_day = Some(1);
        daily_skip_req.record_skip_run = true;
        let daily_skip_id = match db
            .try_admit_automation_run(&daily_skip_req)
            .expect("daily cap skip")
        {
            AutomationAdmissionOutcome::Denied(audit) => {
                assert_eq!(audit.reason, AutomationGuardDenyReason::MaxPerDay);
                assert_eq!(audit.observed, Some(1));
                audit.skipped_run_id.expect("skipped id")
            }
            other => panic!("expected daily cap deny, got {other:?}"),
        };
        assert_eq!(
            db.get_automation_run(&daily_skip_id)
                .expect("read daily skip")
                .skip_reason
                .as_deref(),
            Some("daily_cap")
        );

        seed_automation(&db, "a-del-1", true, Some("wk:orphan-overlap"));
        seed_automation(&db, "a-del-2", true, Some("wk:orphan-overlap"));
        let mut del_req = base_admission_req("a-del-1", now_ms + 605_000);
        del_req.slot_key = Some("cron:a-del-1:p1:slot");
        assert!(matches!(
            db.try_admit_automation_run(&del_req).expect("admit del 1"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE automation_runs SET work_key = 'wk:orphan-overlap' WHERE automation_id = 'a-del-1'",
                [],
            )?;
            conn.execute("DELETE FROM automations WHERE id = 'a-del-1'", [])?;
            Ok(())
        })
        .expect("delete a-del-1");
        let mut del_check = base_admission_req("a-del-2", now_ms + 606_000);
        del_check.overlap_policy_skip = true;
        del_check.force = false;
        assert!(matches!(
            db.try_admit_automation_run(&del_check)
                .expect("overlap with deleted automation run"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Overlap,
                ..
            })
        ));

        let mut wait_proj_req = base_admission_req("a-del-2", now_ms + 607_000);
        wait_proj_req.project_id = Some("p1");
        wait_proj_req.session_id = Some("s-stored");
        wait_proj_req.mode = AutomationAdmissionMode::EnqueueWait;
        let wait_proj_id = match db
            .try_admit_automation_run(&wait_proj_req)
            .expect("wait proj")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected wait admitted, got {other:?}"),
        };
        let mut promote_mismatch = base_admission_req("a-del-2", now_ms + 608_000);
        promote_mismatch.project_id = Some("p2");
        promote_mismatch.session_id = None;
        promote_mismatch.promote_run_id = Some(&wait_proj_id);
        promote_mismatch.overlap_policy_skip = true;
        promote_mismatch.force = false;
        assert!(matches!(
            db.try_admit_automation_run(&promote_mismatch)
                .expect("promote uses stored project_id p1"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::Overlap,
                ..
            })
        ));

        let _ = db.close();
        drop(db);

        let boot_dir = temp_db_dir("boot-recovery");
        let boot_db_path = boot_dir.join("agentflow.db");
        let boot_run_id = {
            let boot_db = DeskDb::open(&boot_db_path, Some(&all_mig_dir)).expect("open boot db");
            seed_automation(&boot_db, "a-boot", true, Some("wk:boot"));
            seed_session(&boot_db, "s-boot", "p1");
            boot_db
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO threads (session_id, id, created_at) VALUES ('s-boot', 'th-boot', '2026-12-22T10:00:00Z')",
                        [],
                    )?;
                    conn.execute(
                        "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-boot', 'tu-boot', 'th-boot', 'running', '2026-12-22T10:00:01Z')",
                        [],
                    )?;
                    Ok(())
                })
                .expect("seed running turn");
            let mut boot_req = base_admission_req("a-boot", now_ms);
            boot_req.max_concurrent = 1;
            boot_req.max_per_day = Some(1);
            boot_req.session_id = Some("s-boot");
            let rid = match boot_db
                .try_admit_automation_run(&boot_req)
                .expect("admit boot run")
            {
                AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
                other => panic!("expected boot admitted, got {other:?}"),
            };
            boot_db
                .update_automation_run_state(&rid, "running", Some("s-boot"), None, false)
                .expect("mark running");
            boot_db.close().expect("close before simulated crash");
            rid
        };

        let reopened_db =
            DeskDb::open(&boot_db_path, Some(&all_mig_dir)).expect("reopen triggers boot recovery");
        let sess_after_boot: String = reopened_db
            .with_conn(|conn| {
                conn.query_row("SELECT status FROM sessions WHERE id = 's-boot'", [], |r| {
                    r.get(0)
                })
                .map_err(Into::into)
            })
            .expect("read s-boot status");
        assert!(
            matches!(sess_after_boot.as_str(), "idle" | "interrupted"),
            "expected idle/interrupted after boot recovery, got {sess_after_boot}"
        );

        let boot_release = reopened_db
            .release_stale_automation_reservations(Some("a-boot"), now_ms, now_ms + 601_000)
            .expect("release stale idle session run after boot");
        assert_eq!(boot_release.terminal_session_released, 1);
        assert_eq!(boot_release.released_run_ids, vec![boot_run_id.clone()]);

        let mut boot_day_cap = base_admission_req("a-boot", now_ms + 602_000);
        boot_day_cap.max_concurrent = 1;
        boot_day_cap.max_per_day = Some(1);
        assert!(matches!(
            reopened_db
                .try_admit_automation_run(&boot_day_cap)
                .expect("maxPerDay retains started recovered run"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxPerDay,
                limit: Some(1),
                observed: Some(1),
                ..
            })
        ));

        let mut next_boot_req = base_admission_req("a-boot", now_ms + 603_000);
        next_boot_req.max_concurrent = 1;
        next_boot_req.max_per_day = None;
        assert!(matches!(
            reopened_db
                .try_admit_automation_run(&next_boot_req)
                .expect("maxConcurrent unblocked after boot recovery"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));

        let _ = reopened_db.close();
        drop(reopened_db);
        let _ = fs::remove_dir_all(&boot_dir);
        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn max_concurrent_counts_per_effective_project() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        seed_automation(&db, "a-multi", true, Some("wk:multi"));
        let now_ms = Utc
            .with_ymd_and_hms(2026, 12, 22, 12, 0, 0)
            .single()
            .expect("utc")
            .timestamp_millis();

        let mut p1_req = base_admission_req("a-multi", now_ms);
        p1_req.project_id = Some("p1");
        p1_req.max_concurrent = 1;
        p1_req.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&p1_req).expect("admit p1"),
            AutomationAdmissionOutcome::Admitted { .. }
        ));

        let mut p1_second = base_admission_req("a-multi", now_ms + 1_000);
        p1_second.project_id = Some("p1");
        p1_second.max_concurrent = 1;
        p1_second.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&p1_second)
                .expect("deny p1 second"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxConcurrent,
                limit: Some(1),
                observed: Some(1),
                ..
            })
        ));

        let mut p2_req = base_admission_req("a-multi", now_ms + 2_000);
        p2_req.project_id = Some("p2");
        p2_req.max_concurrent = 1;
        p2_req.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&p2_req).expect("admit p2"),
            AutomationAdmissionOutcome::Admitted {
                active_concurrent: 1,
                ..
            }
        ));

        let mut global_req = base_admission_req("a-multi", now_ms + 3_000);
        global_req.project_id = None;
        global_req.max_concurrent = 1;
        global_req.overlap_policy_skip = false;
        assert!(matches!(
            db.try_admit_automation_run(&global_req)
                .expect("deny global when projects active"),
            AutomationAdmissionOutcome::Denied(AutomationAdmissionAudit {
                reason: AutomationGuardDenyReason::MaxConcurrent,
                limit: Some(1),
                observed: Some(2),
                ..
            })
        ));
    }

    #[test]
    fn reconcile_orphaned_automation_runs_marks_no_turn_runs_failed_with_reason() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
        let now_ms = 1_797_933_600_000_i64;
        seed_automation(&db, "a-orphan", true, Some("wk:orphan"));
        seed_session(&db, "s-no-turn", "p1");
        seed_session(&db, "s-with-turn", "p1");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-with-turn', 'th-1', '2026-12-22T10:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES ('s-with-turn', 'tu-1', 'th-1', 'interrupted', '2026-12-22T10:00:01Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed turn");

        let mut null_sess_req = base_admission_req("a-orphan", now_ms);
        null_sess_req.max_concurrent = 4;
        null_sess_req.overlap_policy_skip = false;
        let null_sess_id = match db
            .try_admit_automation_run(&null_sess_req)
            .expect("admit null session run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };

        let mut no_turn_req = base_admission_req("a-orphan", now_ms + 1_000);
        no_turn_req.max_concurrent = 4;
        no_turn_req.overlap_policy_skip = false;
        no_turn_req.session_id = Some("s-no-turn");
        let no_turn_id = match db
            .try_admit_automation_run(&no_turn_req)
            .expect("admit no-turn run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&no_turn_id, "running", Some("s-no-turn"), None, false)
            .expect("mark no-turn running");

        let mut with_turn_req = base_admission_req("a-orphan", now_ms + 2_000);
        with_turn_req.max_concurrent = 4;
        with_turn_req.overlap_policy_skip = false;
        with_turn_req.session_id = Some("s-with-turn");
        let with_turn_id = match db
            .try_admit_automation_run(&with_turn_req)
            .expect("admit with-turn run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&with_turn_id, "running", Some("s-with-turn"), None, false)
            .expect("mark with-turn running");

        let mut waiting_req = base_admission_req("a-orphan", now_ms + 3_000);
        waiting_req.max_concurrent = 4;
        waiting_req.mode = AutomationAdmissionMode::EnqueueWait;
        let waiting_id = match db
            .try_admit_automation_run(&waiting_req)
            .expect("enqueue waiting run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting admitted, got {other:?}"),
        };

        let reconciled = db
            .reconcile_orphaned_automation_runs_on_boot()
            .expect("reconcile on boot");
        assert_eq!(reconciled, 2);

        for rid in [&null_sess_id, &no_turn_id] {
            let rec = db.get_automation_run(rid).expect("load reconciled run");
            assert_eq!(rec.status, "failed");
            assert!(rec.finished_at.is_some());
            let err = rec.error.expect("restart failure reason");
            assert_eq!(err["code"], "interrupted_by_restart");
            assert!(
                err["message"]
                    .as_str()
                    .is_some_and(|m| !m.trim().is_empty()),
                "error message must not be empty: {err}"
            );
            let admission_state: String = db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT admission_state FROM automation_runs WHERE id = ?1",
                        [rid.as_str()],
                        |r| r.get(0),
                    )
                    .map_err(Into::into)
                })
                .expect("read admission state");
            assert_eq!(admission_state, AUTOMATION_ADMISSION_RELEASED);
        }

        let still_running = db.get_automation_run(&with_turn_id).expect("with-turn run");
        assert_eq!(still_running.status, "running");
        let still_waiting = db.get_automation_run(&waiting_id).expect("waiting run");
        assert_eq!(still_waiting.status, "queued");
    }
}
