use std::collections::BTreeSet;

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::BotsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::{append_event_on_conn, new_uuid, now_iso, with_write_tx};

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

impl AutomationGuardAdmissionStore for BotsDb<'_> {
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

impl SessionPrFeedbackStore for BotsDb<'_> {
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
                        let item = (self.deps.get_inbox_item)(tx, &existing.inbox_item_id)?;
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
                    let item = (self.deps.get_inbox_item)(tx, &replacement_id)?;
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
                let item = (self.deps.get_inbox_item)(tx, &inbox_item_id)?;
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
