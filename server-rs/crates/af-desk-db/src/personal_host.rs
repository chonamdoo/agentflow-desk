use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::write::now_millis;
use crate::write_bots::is_estop_on_conn;
use crate::{DbError, DeskDb};

pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    crate::write::with_write_tx(conn, |tx| {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS personal_host_lease (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                owner TEXT NOT NULL,
                owner_binding TEXT NOT NULL,
                active_host_id TEXT,
                host_kind TEXT CHECK (host_kind IS NULL OR host_kind IN ('mac', 'dedicated_vm')),
                host_epoch INTEGER NOT NULL DEFAULT 1 CHECK (host_epoch >= 1),
                restore_paused INTEGER NOT NULL DEFAULT 0 CHECK (restore_paused IN (0, 1)),
                updated_at_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS personal_scheduled_reads (
                job_id TEXT PRIMARY KEY NOT NULL,
                owner TEXT NOT NULL,
                owner_binding TEXT NOT NULL,
                bot_id TEXT NOT NULL,
                workflow_id TEXT NOT NULL,
                connection_id TEXT NOT NULL REFERENCES personal_connections(id) ON DELETE CASCADE,
                operation TEXT NOT NULL CHECK (operation IN ('mail.list', 'calendar.availability', 'channel.history', 'web.read')),
                interval_secs INTEGER NOT NULL CHECK (interval_secs >= 60),
                missed_run_policy TEXT NOT NULL DEFAULT 'skip' CHECK (missed_run_policy IN ('skip', 'run_once_on_wake')),
                enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
                paused_reason TEXT,
                last_slot_key TEXT,
                last_host_id TEXT,
                last_host_epoch INTEGER,
                last_run_at_ms INTEGER,
                updated_at_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS personal_scheduled_read_runs (
                job_id TEXT NOT NULL REFERENCES personal_scheduled_reads(job_id) ON DELETE CASCADE,
                slot_key TEXT NOT NULL,
                host_id TEXT NOT NULL,
                host_epoch INTEGER NOT NULL,
                status TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed', 'cancelled', 'reconciled')),
                started_at_ms INTEGER NOT NULL,
                completed_at_ms INTEGER,
                error_code TEXT,
                PRIMARY KEY (job_id, slot_key)
            );
            CREATE INDEX IF NOT EXISTS personal_scheduled_read_runs_status_idx
                ON personal_scheduled_read_runs(status, job_id);",
        )?;
        Ok(())
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalHostLeaseRow {
    pub active_host_id: Option<String>,
    pub host_kind: Option<String>,
    pub host_epoch: i64,
    pub restore_paused: bool,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalScheduledReadRow {
    pub job_id: String,
    pub bot_id: String,
    pub workflow_id: String,
    pub connection_id: String,
    pub operation: String,
    pub interval_secs: i64,
    pub missed_run_policy: String,
    pub enabled: bool,
    pub paused_reason: Option<String>,
    pub last_slot_key: Option<String>,
    pub last_host_id: Option<String>,
    pub last_host_epoch: Option<i64>,
    pub last_run_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalScheduledReadRunRow {
    pub job_id: String,
    pub slot_key: String,
    pub host_id: String,
    pub host_epoch: i64,
    pub status: String,
    pub started_at_ms: i64,
    pub completed_at_ms: Option<i64>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalHostStateSnapshot {
    pub lease: PersonalHostLeaseRow,
    pub in_flight_runs: u64,
    pub uncertain_effects: u64,
    pub jobs: Vec<PersonalScheduledReadRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalHostReconcileReport {
    pub reconciled_runs: u64,
    pub remaining_in_flight_runs: u64,
    pub remaining_uncertain_effects: u64,
}

#[derive(Debug, Clone)]
pub struct UpsertScheduledReadInput {
    pub owner: String,
    pub job_id: String,
    pub bot_id: String,
    pub workflow_id: String,
    pub connection_id: String,
    pub operation: String,
    pub interval_secs: i64,
    pub missed_run_policy: String,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct BeginScheduledReadRunInput {
    pub owner: String,
    pub job_id: String,
    pub slot_key: String,
    pub host_id: String,
    pub host_epoch: i64,
    pub chrome_available: bool,
}

#[derive(Debug, Clone)]
pub struct ResumeAfterRestoreInput {
    pub owner: String,
    pub host_id: String,
    pub host_kind: String,
    pub confirm_owner: bool,
    pub resume_job_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeAfterRestoreReport {
    pub lease: PersonalHostLeaseRow,
    pub resumed_job_ids: Vec<String>,
    pub still_paused_job_ids: Vec<String>,
}

fn valid_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 96
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn owner_binding(conn: &Connection, owner: &str) -> Result<String, DbError> {
    conn.query_row(
        "SELECT binding_id FROM personal_assist_install_owner
         WHERE singleton = 1 AND account_id = ?1",
        [owner],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| DbError::Forbidden {
        code: "owner_required",
        message: "Local install owner required".into(),
    })
}

fn count_in_flight_runs(conn: &Connection, owner: &str, binding: &str) -> Result<u64, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM personal_scheduled_read_runs r
         JOIN personal_scheduled_reads j ON j.job_id = r.job_id
         WHERE j.owner = ?1 AND j.owner_binding = ?2 AND r.status = 'running'",
        params![owner, binding],
        |r| r.get(0),
    )?;
    Ok(count.max(0) as u64)
}

fn count_uncertain_effects(conn: &Connection, owner: &str, binding: &str) -> Result<u64, DbError> {
    let has_table: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'personal_action_approvals')",
        [],
        |r| r.get(0),
    )?;
    if has_table == 0 {
        return Ok(0);
    }
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM personal_action_approvals
         WHERE owner = ?1 AND binding = ?2 AND state IN ('claimed', 'outcome_uncertain')",
        params![owner, binding],
        |r| r.get(0),
    )?;
    Ok(count.max(0) as u64)
}

fn is_post_restore_personal_paused(conn: &Connection) -> Result<bool, DbError> {
    let has_table: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'desk_flags')",
        [],
        |r| r.get(0),
    )?;
    if has_table == 0 {
        return Ok(false);
    }
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'post_restore_personal_paused'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val.as_deref() == Some("1"))
}

fn read_lease(
    conn: &Connection,
    owner: &str,
    binding: &str,
) -> Result<Option<PersonalHostLeaseRow>, DbError> {
    let flag_paused = is_post_restore_personal_paused(conn)?;
    conn.query_row(
        "SELECT active_host_id, host_kind, host_epoch, restore_paused, updated_at_ms
         FROM personal_host_lease
         WHERE singleton = 1 AND owner = ?1 AND owner_binding = ?2",
        params![owner, binding],
        |r| {
            Ok(PersonalHostLeaseRow {
                active_host_id: r.get(0)?,
                host_kind: r.get(1)?,
                host_epoch: r.get(2)?,
                restore_paused: r.get::<_, i64>(3)? != 0 || flag_paused,
                updated_at_ms: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(DbError::from)
}

fn map_job(r: &rusqlite::Row<'_>) -> rusqlite::Result<PersonalScheduledReadRow> {
    Ok(PersonalScheduledReadRow {
        job_id: r.get(0)?,
        bot_id: r.get(1)?,
        workflow_id: r.get(2)?,
        connection_id: r.get(3)?,
        operation: r.get(4)?,
        interval_secs: r.get(5)?,
        missed_run_policy: r.get(6)?,
        enabled: r.get::<_, i64>(7)? != 0,
        paused_reason: r.get(8)?,
        last_slot_key: r.get(9)?,
        last_host_id: r.get(10)?,
        last_host_epoch: r.get(11)?,
        last_run_at_ms: r.get(12)?,
    })
}

fn list_jobs(
    conn: &Connection,
    owner: &str,
    binding: &str,
) -> Result<Vec<PersonalScheduledReadRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT job_id, bot_id, workflow_id, connection_id, operation, interval_secs,
                missed_run_policy, enabled, paused_reason, last_slot_key, last_host_id,
                last_host_epoch, last_run_at_ms
         FROM personal_scheduled_reads
         WHERE owner = ?1 AND owner_binding = ?2
         ORDER BY job_id ASC",
    )?;
    let rows = stmt.query_map(params![owner, binding], map_job)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn parse_utc_slot_key_ms(slot_key: &str) -> Result<i64, DbError> {
    if !slot_key.ends_with('Z') {
        return Err(DbError::InvalidInput {
            code: "invalid_slot_key",
            message: "Slot key must be an RFC3339 UTC timestamp ending in 'Z'".into(),
        });
    }
    chrono::DateTime::parse_from_rfc3339(slot_key)
        .map(|dt| dt.timestamp_millis())
        .map_err(|_| DbError::InvalidInput {
            code: "invalid_slot_key",
            message: "Slot key must be a valid RFC3339 UTC timestamp".into(),
        })
}

impl DeskDb {
    pub fn get_personal_host_state(
        &self,
        owner: &str,
    ) -> Result<PersonalHostStateSnapshot, DbError> {
        self.with_conn(|conn| {
            let binding = owner_binding(conn, owner)?;
            let flag_paused = is_post_restore_personal_paused(conn)?;
            let lease = read_lease(conn, owner, &binding)?.unwrap_or(PersonalHostLeaseRow {
                active_host_id: None,
                host_kind: None,
                host_epoch: 0,
                restore_paused: flag_paused,
                updated_at_ms: 0,
            });
            let in_flight_runs = count_in_flight_runs(conn, owner, &binding)?;
            let uncertain_effects = count_uncertain_effects(conn, owner, &binding)?;
            let jobs = list_jobs(conn, owner, &binding)?;
            Ok(PersonalHostStateSnapshot {
                lease,
                in_flight_runs,
                uncertain_effects,
                jobs,
            })
        })
    }

    pub fn get_personal_scheduled_read(
        &self,
        owner: &str,
        job_id: &str,
    ) -> Result<Option<PersonalScheduledReadRow>, DbError> {
        self.with_conn(|conn| {
            let binding = owner_binding(conn, owner)?;
            conn.query_row(
                "SELECT job_id, bot_id, workflow_id, connection_id, operation, interval_secs,
                        missed_run_policy, enabled, paused_reason, last_slot_key, last_host_id,
                        last_host_epoch, last_run_at_ms
                 FROM personal_scheduled_reads
                 WHERE job_id = ?1 AND owner = ?2 AND owner_binding = ?3",
                params![job_id, owner, binding],
                map_job,
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    pub fn claim_personal_host(
        &self,
        owner: &str,
        host_id: &str,
        host_kind: &str,
    ) -> Result<PersonalHostLeaseRow, DbError> {
        if !valid_id(host_id) {
            return Err(DbError::InvalidInput {
                code: "invalid_host_id",
                message: "Host ID must be 1..=96 safe identifier characters".into(),
            });
        }
        if !matches!(host_kind, "mac" | "dedicated_vm") {
            return Err(DbError::InvalidInput {
                code: "invalid_host_kind",
                message: "Host kind must be 'mac' or 'dedicated_vm'".into(),
            });
        }
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            let flag_paused = is_post_restore_personal_paused(tx)?;
            let existing = read_lease(tx, owner, &binding)?;
            if flag_paused || existing.as_ref().is_some_and(|cur| cur.restore_paused) {
                return Err(DbError::Conflict {
                    code: "restore_paused",
                    message: "Automation is paused after backup restore; reconcile and confirm resume first".into(),
                });
            }
            if let Some(ref cur) = existing
                && cur.active_host_id.as_deref() == Some(host_id)
                && cur.host_kind.as_deref() == Some(host_kind)
            {
                return Ok(cur.clone());
            }
            let in_flight = count_in_flight_runs(tx, owner, &binding)?;
            let uncertain = count_uncertain_effects(tx, owner, &binding)?;
            if in_flight > 0 || uncertain > 0 {
                return Err(DbError::Conflict {
                    code: "host_handoff_reconcile_required",
                    message: format!(
                        "Reconcile {in_flight} in-flight runs and {uncertain} uncertain effects before switching host"
                    ),
                });
            }
            let next_epoch = existing.as_ref().map_or(1, |cur| cur.host_epoch + 1);
            tx.execute(
                "INSERT INTO personal_host_lease(
                    singleton, owner, owner_binding, active_host_id, host_kind,
                    host_epoch, restore_paused, updated_at_ms
                 ) VALUES (1, ?1, ?2, ?3, ?4, ?5, 0, ?6)
                 ON CONFLICT(singleton) DO UPDATE SET
                    owner = excluded.owner,
                    owner_binding = excluded.owner_binding,
                    active_host_id = excluded.active_host_id,
                    host_kind = excluded.host_kind,
                    host_epoch = excluded.host_epoch,
                    restore_paused = 0,
                    updated_at_ms = excluded.updated_at_ms",
                params![owner, binding, host_id, host_kind, next_epoch, now],
            )?;
            Ok(PersonalHostLeaseRow {
                active_host_id: Some(host_id.to_owned()),
                host_kind: Some(host_kind.to_owned()),
                host_epoch: next_epoch,
                restore_paused: false,
                updated_at_ms: now,
            })
        })
    }

    pub fn reconcile_personal_host_inflight(
        &self,
        owner: &str,
    ) -> Result<PersonalHostReconcileReport, DbError> {
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, owner)?;
            let reconciled = tx.execute(
                "UPDATE personal_scheduled_read_runs
                 SET status = 'reconciled', completed_at_ms = ?1, error_code = 'reconciled_by_owner'
                 WHERE status = 'running'
                   AND job_id IN (
                       SELECT job_id FROM personal_scheduled_reads
                       WHERE owner = ?2 AND owner_binding = ?3
                   )",
                params![now, owner, binding],
            )?;
            let remaining_in_flight_runs = count_in_flight_runs(tx, owner, &binding)?;
            let remaining_uncertain_effects = count_uncertain_effects(tx, owner, &binding)?;
            Ok(PersonalHostReconcileReport {
                reconciled_runs: reconciled as u64,
                remaining_in_flight_runs,
                remaining_uncertain_effects,
            })
        })
    }

    pub fn upsert_personal_scheduled_read(
        &self,
        input: UpsertScheduledReadInput,
    ) -> Result<PersonalScheduledReadRow, DbError> {
        if !valid_id(&input.job_id) || !valid_id(&input.bot_id) || !valid_id(&input.workflow_id) {
            return Err(DbError::InvalidInput {
                code: "invalid_schedule_input",
                message: "Invalid schedule identifier".into(),
            });
        }
        if !matches!(
            input.operation.as_str(),
            "mail.list" | "calendar.availability" | "channel.history" | "web.read"
        ) {
            return Err(DbError::InvalidInput {
                code: "read_only_schedule_required",
                message: "Only approved read-only personal operations may run on schedule".into(),
            });
        }
        if input.interval_secs < 60 {
            return Err(DbError::InvalidInput {
                code: "invalid_schedule_interval",
                message: "Interval must be at least 60 seconds".into(),
            });
        }
        if !matches!(
            input.missed_run_policy.as_str(),
            "skip" | "run_once_on_wake"
        ) {
            return Err(DbError::InvalidInput {
                code: "invalid_missed_run_policy",
                message: "Missed-run policy must be 'skip' or 'run_once_on_wake'".into(),
            });
        }
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, &input.owner)?;
            let conn_status: Option<String> = tx
                .query_row(
                    "SELECT status FROM personal_connections
                     WHERE id = ?1 AND owner = ?2 AND binding = ?3",
                    params![input.connection_id, input.owner, binding],
                    |r| r.get(0),
                )
                .optional()?;
            match conn_status.as_deref() {
                None => {
                    return Err(DbError::NotFound {
                        code: "personal_connection_not_found",
                        message: "Personal connection not found".into(),
                    });
                }
                Some("active") => {}
                Some(_) => {
                    return Err(DbError::Conflict {
                        code: "connection_revoked",
                        message: "Personal connection is revoked or inactive".into(),
                    });
                }
            }
            if input.operation != "web.read" {
                let permitted: i64 = tx.query_row(
                    "SELECT EXISTS(
                        SELECT 1 FROM personal_read_permissions
                        WHERE connection_id = ?1 AND bot = ?2
                          AND context_kind = 'workflow' AND context_id = ?3
                          AND operation = ?4
                    )",
                    params![
                        input.connection_id,
                        input.bot_id,
                        input.workflow_id,
                        input.operation
                    ],
                    |r| r.get(0),
                )?;
                if permitted == 0 {
                    return Err(DbError::Forbidden {
                        code: "personal_read_denied",
                        message: "Workflow read permission is required before scheduling".into(),
                    });
                }
            }
            let restore_paused =
                read_lease(tx, &input.owner, &binding)?.is_some_and(|lease| lease.restore_paused);
            let paused_reason: Option<&str> = restore_paused.then_some("restore_paused");
            tx.execute(
                "INSERT INTO personal_scheduled_reads(
                    job_id, owner, owner_binding, bot_id, workflow_id, connection_id,
                    operation, interval_secs, missed_run_policy, enabled, paused_reason,
                    updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(job_id) DO UPDATE SET
                    bot_id = excluded.bot_id,
                    workflow_id = excluded.workflow_id,
                    connection_id = excluded.connection_id,
                    operation = excluded.operation,
                    interval_secs = excluded.interval_secs,
                    missed_run_policy = excluded.missed_run_policy,
                    enabled = excluded.enabled,
                    updated_at_ms = excluded.updated_at_ms
                 WHERE personal_scheduled_reads.owner = excluded.owner
                   AND personal_scheduled_reads.owner_binding = excluded.owner_binding",
                params![
                    input.job_id,
                    input.owner,
                    binding,
                    input.bot_id,
                    input.workflow_id,
                    input.connection_id,
                    input.operation,
                    input.interval_secs,
                    input.missed_run_policy,
                    i64::from(input.enabled),
                    paused_reason,
                    now,
                ],
            )?;
            tx.query_row(
                "SELECT job_id, bot_id, workflow_id, connection_id, operation, interval_secs,
                        missed_run_policy, enabled, paused_reason, last_slot_key, last_host_id,
                        last_host_epoch, last_run_at_ms
                 FROM personal_scheduled_reads
                 WHERE job_id = ?1 AND owner = ?2 AND owner_binding = ?3",
                params![input.job_id, input.owner, binding],
                map_job,
            )
            .map_err(DbError::from)
        })
    }

    pub fn begin_personal_scheduled_read_run(
        &self,
        input: BeginScheduledReadRunInput,
    ) -> Result<(PersonalScheduledReadRow, PersonalScheduledReadRunRow), DbError> {
        if !valid_id(&input.job_id) || !valid_id(&input.slot_key) || !valid_id(&input.host_id) {
            return Err(DbError::InvalidInput {
                code: "invalid_schedule_run_input",
                message: "Invalid scheduled read run parameters".into(),
            });
        }
        let slot_ms = parse_utc_slot_key_ms(&input.slot_key)?;
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, &input.owner)?;
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Emergency stop is active".into(),
                });
            }
            let Some(lease) = read_lease(tx, &input.owner, &binding)? else {
                return Err(DbError::Conflict {
                    code: "host_lock_mismatch",
                    message: "No active automation host lease".into(),
                });
            };
            if lease.restore_paused {
                return Err(DbError::Conflict {
                    code: "restore_paused",
                    message: "Automation is paused after backup restore".into(),
                });
            }
            if lease.active_host_id.as_deref() != Some(input.host_id.as_str())
                || lease.host_epoch != input.host_epoch
            {
                return Err(DbError::Conflict {
                    code: "host_lock_mismatch",
                    message: "Host does not hold the active automation lock".into(),
                });
            }
            let job = tx
                .query_row(
                    "SELECT job_id, bot_id, workflow_id, connection_id, operation, interval_secs,
                            missed_run_policy, enabled, paused_reason, last_slot_key, last_host_id,
                            last_host_epoch, last_run_at_ms
                     FROM personal_scheduled_reads
                     WHERE job_id = ?1 AND owner = ?2 AND owner_binding = ?3",
                    params![input.job_id, input.owner, binding],
                    map_job,
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound {
                    code: "scheduled_job_not_found",
                    message: "Scheduled read job not found".into(),
                })?;
            if job.paused_reason.as_deref() == Some("restore_paused") {
                return Err(DbError::Conflict {
                    code: "job_restore_paused",
                    message: "Scheduled job remains paused after restore until owner resumes it"
                        .into(),
                });
            }
            if !job.enabled {
                return Err(DbError::Conflict {
                    code: "scheduled_job_disabled",
                    message: "Scheduled job is disabled".into(),
                });
            }
            let conn_status: Option<String> = tx
                .query_row(
                    "SELECT status FROM personal_connections
                     WHERE id = ?1 AND owner = ?2 AND binding = ?3",
                    params![job.connection_id, input.owner, binding],
                    |r| r.get(0),
                )
                .optional()?;
            if conn_status.as_deref() != Some("active") {
                return Err(DbError::Conflict {
                    code: "connection_revoked",
                    message: "Personal connection is revoked or inactive".into(),
                });
            }
            if job.operation != "web.read" {
                let permitted: i64 = tx.query_row(
                    "SELECT EXISTS(
                        SELECT 1 FROM personal_read_permissions
                        WHERE connection_id = ?1 AND bot = ?2
                          AND context_kind = 'workflow' AND context_id = ?3
                          AND operation = ?4
                    )",
                    params![
                        job.connection_id,
                        job.bot_id,
                        job.workflow_id,
                        job.operation
                    ],
                    |r| r.get(0),
                )?;
                if permitted == 0 {
                    return Err(DbError::Forbidden {
                        code: "personal_read_denied",
                        message: "Workflow read permission was revoked".into(),
                    });
                }
            }
            if job.operation == "web.read" && !input.chrome_available {
                return Err(DbError::Conflict {
                    code: "chrome_missing",
                    message: "Headless Chrome is unavailable for web.read schedule".into(),
                });
            }
            let earlier: Option<(String, Option<String>)> = tx
                .query_row(
                    "SELECT status, error_code FROM personal_scheduled_read_runs
                     WHERE job_id = ?1 AND slot_key = ?2",
                    params![job.job_id, input.slot_key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((status, error_code)) = earlier {
                let reason = error_code
                    .map(|code| format!(" ({code})"))
                    .unwrap_or_default();
                return Err(DbError::Conflict {
                    code: "duplicate_scheduled_read",
                    message: if std::env::var_os("AF_REVERT")
                        .is_some_and(|v| v.to_str() == Some("2669"))
                    {
                        "Scheduled read slot already executed or running".into()
                    } else {
                        format!("Scheduled read slot is already recorded as {status}{reason}")
                    },
                });
            }
            if job.missed_run_policy == "skip" {
                let stale = now.saturating_sub(slot_ms) > job.interval_secs.saturating_mul(1000);
                let older_than_last = job
                    .last_slot_key
                    .as_deref()
                    .and_then(|s| parse_utc_slot_key_ms(s).ok())
                    .is_some_and(|last_ms| slot_ms < last_ms);
                if stale || older_than_last {
                    return Err(DbError::Conflict {
                        code: "missed_slot_skipped",
                        message: "Backlogged slot skipped under 'skip' missed-run policy".into(),
                    });
                }
            }
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO personal_scheduled_read_runs(
                    job_id, slot_key, host_id, host_epoch, status, started_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, 'running', ?5)",
                params![
                    job.job_id,
                    input.slot_key,
                    input.host_id,
                    input.host_epoch,
                    now
                ],
            )?;
            if inserted == 0 {
                return Err(DbError::Conflict {
                    code: "duplicate_scheduled_read",
                    message: "Scheduled read slot already executed or running".into(),
                });
            }
            tx.execute(
                "UPDATE personal_scheduled_reads
                 SET last_slot_key = ?1, last_host_id = ?2, last_host_epoch = ?3,
                     last_run_at_ms = ?4, updated_at_ms = ?4
                 WHERE job_id = ?5",
                params![
                    input.slot_key,
                    input.host_id,
                    input.host_epoch,
                    now,
                    job.job_id
                ],
            )?;
            let run = PersonalScheduledReadRunRow {
                job_id: job.job_id.clone(),
                slot_key: input.slot_key,
                host_id: input.host_id,
                host_epoch: input.host_epoch,
                status: "running".into(),
                started_at_ms: now,
                completed_at_ms: None,
                error_code: None,
            };
            Ok((job, run))
        })
    }

    pub fn finish_personal_scheduled_read_run(
        &self,
        job_id: &str,
        slot_key: &str,
        host_id: &str,
        host_epoch: i64,
        status: &str,
        error_code: Option<&str>,
    ) -> Result<bool, DbError> {
        if !matches!(status, "completed" | "failed" | "cancelled") {
            return Err(DbError::InvalidInput {
                code: "invalid_run_status",
                message: "Unsupported scheduled read run terminal status".into(),
            });
        }
        let now = now_millis();
        self.with_write_tx(|tx| {
            let changed = tx.execute(
                "UPDATE personal_scheduled_read_runs
                 SET status = ?1, completed_at_ms = ?2, error_code = ?3
                 WHERE job_id = ?4 AND slot_key = ?5 AND host_id = ?6
                   AND host_epoch = ?7 AND status = 'running'",
                params![
                    status, now, error_code, job_id, slot_key, host_id, host_epoch
                ],
            )?;
            Ok(changed > 0)
        })
    }

    pub fn resume_personal_host_after_restore(
        &self,
        input: ResumeAfterRestoreInput,
    ) -> Result<ResumeAfterRestoreReport, DbError> {
        if !input.confirm_owner {
            return Err(DbError::InvalidInput {
                code: "owner_confirmation_required",
                message: "Explicit owner confirmation is required to resume after restore".into(),
            });
        }
        if !valid_id(&input.host_id) {
            return Err(DbError::InvalidInput {
                code: "invalid_host_id",
                message: "Host ID must be 1..=96 safe identifier characters".into(),
            });
        }
        if !matches!(input.host_kind.as_str(), "mac" | "dedicated_vm") {
            return Err(DbError::InvalidInput {
                code: "invalid_host_kind",
                message: "Host kind must be 'mac' or 'dedicated_vm'".into(),
            });
        }
        let now = now_millis();
        self.with_write_tx(|tx| {
            let binding = owner_binding(tx, &input.owner)?;
            if is_estop_on_conn(tx)? {
                return Err(DbError::Conflict {
                    code: "estop_active",
                    message: "Clear emergency stop before resuming automation".into(),
                });
            }
            let in_flight = count_in_flight_runs(tx, &input.owner, &binding)?;
            let uncertain = count_uncertain_effects(tx, &input.owner, &binding)?;
            if in_flight > 0 || uncertain > 0 {
                return Err(DbError::Conflict {
                    code: "reconcile_required",
                    message: format!(
                        "Reconcile {in_flight} in-flight runs and {uncertain} uncertain external effects before resuming"
                    ),
                });
            }
            let flag_paused = is_post_restore_personal_paused(tx)?;
            let existing = read_lease(tx, &input.owner, &binding)?;
            if !flag_paused && !existing.as_ref().is_some_and(|cur| cur.restore_paused) {
                return Err(DbError::Conflict {
                    code: "not_restore_paused",
                    message: "Host is not in restore_paused state".into(),
                });
            }
            let next_epoch = existing.as_ref().map_or(1, |cur| cur.host_epoch + 1);

            let mut seen = std::collections::BTreeSet::new();
            let mut resumed_job_ids = Vec::new();
            for job_id in &input.resume_job_ids {
                if !seen.insert(job_id.clone()) {
                    continue;
                }
                let conn_status: Option<String> = tx
                    .query_row(
                        "SELECT c.status
                         FROM personal_scheduled_reads j
                         JOIN personal_connections c ON c.id = j.connection_id
                         WHERE j.job_id = ?1 AND j.owner = ?2 AND j.owner_binding = ?3",
                        params![job_id, input.owner, binding],
                        |r| r.get(0),
                    )
                    .optional()?;
                match conn_status.as_deref() {
                    None => {
                        return Err(DbError::NotFound {
                            code: "scheduled_job_not_found",
                            message: format!("Scheduled job '{job_id}' not found"),
                        });
                    }
                    Some("active") => {}
                    Some(_) => {
                        return Err(DbError::Conflict {
                            code: "connection_revoked",
                            message: format!(
                                "Cannot resume job '{job_id}': underlying connection is revoked"
                            ),
                        });
                    }
                }
                tx.execute(
                    "UPDATE personal_scheduled_reads
                     SET paused_reason = NULL, updated_at_ms = ?1
                     WHERE job_id = ?2 AND owner = ?3 AND owner_binding = ?4",
                    params![now, job_id, input.owner, binding],
                )?;
                resumed_job_ids.push(job_id.clone());
            }

            tx.execute(
                "INSERT INTO personal_host_lease(
                    singleton, owner, owner_binding, active_host_id, host_kind,
                    host_epoch, restore_paused, updated_at_ms
                 ) VALUES (1, ?1, ?2, ?3, ?4, ?5, 0, ?6)
                 ON CONFLICT(singleton) DO UPDATE SET
                    owner = excluded.owner,
                    owner_binding = excluded.owner_binding,
                    active_host_id = excluded.active_host_id,
                    host_kind = excluded.host_kind,
                    host_epoch = excluded.host_epoch,
                    restore_paused = 0,
                    updated_at_ms = excluded.updated_at_ms",
                params![
                    input.owner,
                    binding,
                    input.host_id,
                    input.host_kind,
                    next_epoch,
                    now
                ],
            )?;

            let has_desk_flags: i64 = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'desk_flags')",
                [],
                |r| r.get(0),
            )?;
            if has_desk_flags != 0 {
                tx.execute(
                    "UPDATE desk_flags SET value = '0' WHERE key = 'post_restore_personal_paused'",
                    [],
                )?;
            }

            let mut still_stmt = tx.prepare(
                "SELECT job_id FROM personal_scheduled_reads
                 WHERE owner = ?1 AND owner_binding = ?2 AND paused_reason IS NOT NULL
                 ORDER BY job_id ASC",
            )?;
            let still_rows = still_stmt.query_map(params![input.owner, binding], |r| {
                r.get::<_, String>(0)
            })?;
            let mut still_paused_job_ids = Vec::new();
            for row in still_rows {
                still_paused_job_ids.push(row?);
            }

            Ok(ResumeAfterRestoreReport {
                lease: PersonalHostLeaseRow {
                    active_host_id: Some(input.host_id),
                    host_kind: Some(input.host_kind),
                    host_epoch: next_epoch,
                    restore_paused: false,
                    updated_at_ms: now,
                },
                resumed_job_ids,
                still_paused_job_ids,
            })
        })
    }
}
