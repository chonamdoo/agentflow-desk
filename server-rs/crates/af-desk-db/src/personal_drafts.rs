use crate::personal_assist::{SignalOutcome, record_on_conn};
use crate::{DbError, DeskDb};
use rusqlite::{Connection, OptionalExtension, params};

pub mod style;

pub const DRAFT_LIFETIME_MS: i64 = 600_000;

#[derive(Clone, PartialEq, Eq)]
pub struct DraftScope {
    pub account_id: String,
    pub session_id: String,
    pub grant_generation: String,
    pub account_generation: String,
    pub feature_generation: String,
}

#[derive(Clone)]
pub struct DraftJob {
    pub request_id: String,
    pub scope: DraftScope,
    pub created_at_ms: i64,
}

pub enum DraftResult {
    Start(DraftJob),
    Pending,
    Conflict,
    NotFound,
    Cancelled,
    Failed,
    Expired,
    StoreFailed,
    Success {
        request_id: String,
        draft: String,
        expires_at_ms: i64,
    },
}

pub enum DraftCompletion {
    Success(String),
    Failed,
    Cancelled,
}

impl DraftCompletion {
    fn has_text(&self) -> bool {
        matches!(self, Self::Success(text) if !text.trim().is_empty())
    }
}

pub(crate) fn close_work(conn: &Connection, pending_status: &str) -> Result<(), DbError> {
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "UPDATE main.personal_styled_drafts SET status='store_failed',generation=NULL WHERE status='pending'",
        [],
    )?;
    conn.execute(EXPIRE, [])?;
    conn.execute(
        "UPDATE main.personal_reply_drafts SET status=?1,input_mac=NULL,closed_at_ms=?2 WHERE status='pending'",
        params![pending_status, now],
    )?;
    crate::personal_assist::invalidate_all_open_suggestions_on_conn(conn, now)?;
    Ok(())
}

pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS personal_reply_drafts (
        account_id TEXT NOT NULL,
        request_id TEXT NOT NULL,
        client_request_id TEXT NOT NULL,
        session_id TEXT NOT NULL,
        task_kind TEXT NOT NULL CHECK (task_kind = 'personal_reply'),
        grant_generation TEXT,
        account_generation TEXT,
        feature_generation TEXT,
        created_at_ms INTEGER,
        closed_at_ms INTEGER,
        input_mac TEXT,
        status TEXT NOT NULL CHECK(status IN ('pending','succeeded','failed','cancelled','store_failed','expired')),
        draft TEXT,
        CHECK ((status='succeeded') = (draft IS NOT NULL)),
        CHECK (status IN ('pending','succeeded') OR input_mac IS NULL),
        PRIMARY KEY(account_id,request_id),
        UNIQUE(account_id,client_request_id)
    );
    CREATE INDEX IF NOT EXISTS draft_result_expiry ON personal_reply_drafts(closed_at_ms) WHERE status='succeeded';")?;
    style::schema(conn)
}

const EXPIRE: &str = "UPDATE main.personal_reply_drafts SET status='expired', draft=NULL, input_mac=NULL,
        created_at_ms=NULL, closed_at_ms=NULL, account_generation=NULL, feature_generation=NULL, grant_generation=NULL
        WHERE status='succeeded'";

fn store_error() -> DbError {
    DbError::Conflict {
        code: "draft_store_failed",
        message: "Could not store draft".into(),
    }
}

fn update_pending(
    conn: &Connection,
    job: &DraftJob,
    state: &str,
    at: i64,
    text: Option<&str>,
) -> Result<(), DbError> {
    let changed = conn.execute(
        "UPDATE personal_reply_drafts SET status=?1,closed_at_ms=?2,draft=?3,
           input_mac=CASE WHEN ?1='succeeded' THEN input_mac ELSE NULL END
         WHERE account_id=?4 AND request_id=?5 AND session_id=?6 AND status='pending'
           AND grant_generation=?7 AND account_generation=?8 AND feature_generation=?9
           AND task_kind='personal_reply' AND created_at_ms=?10",
        params![
            state,
            at,
            text,
            job.scope.account_id,
            job.request_id,
            job.scope.session_id,
            job.scope.grant_generation,
            job.scope.account_generation,
            job.scope.feature_generation,
            job.created_at_ms
        ],
    )?;
    if changed != 1 {
        return Err(store_error());
    }
    Ok(())
}

fn record_draft_outcome(
    tx: &mut rusqlite::Transaction<'_>,
    account: &str,
    request: &str,
    outcome: SignalOutcome,
    at: i64,
) -> Result<(), DbError> {
    let mut signals = tx.savepoint()?;
    if record_on_conn(&signals, account, request, outcome, at, at).is_err() {
        signals.rollback()?;
    }
    signals.commit()?;
    Ok(())
}

struct Stored {
    request_id: String,
    session_id: String,
    status: String,
    generations_match: bool,
    created_at: i64,
    closed_at: i64,
    mac: Option<String>,
}

impl DeskDb {
    fn draft_transaction<T>(
        &self,
        action: impl FnOnce(&mut rusqlite::Transaction<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        if !self.personal_assist_ready() {
            return Err(store_error());
        }
        let mut conn = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        crate::personal_safety::without_new_examples(&mut conn, action)
    }

    fn released_transaction<T>(
        &self,
        action: impl FnOnce(&mut rusqlite::Transaction<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.draft_transaction(|tx| {
            crate::personal_safety::require_clear(tx)?;
            action(tx)
        })
    }

    pub fn reserve_personal_draft(
        &self,
        scope: &DraftScope,
        client_id: &str,
        input_mac: Option<&str>,
        at: i64,
        running: impl FnOnce(&str) -> bool,
    ) -> Result<DraftResult, DbError> {
        if [
            scope.session_id.as_str(),
            scope.account_id.as_str(),
            scope.account_generation.as_str(),
            scope.grant_generation.as_str(),
            scope.feature_generation.as_str(),
            client_id,
        ]
        .iter()
        .any(|id| id.trim().is_empty())
        {
            return Err(store_error());
        }
        self.released_transaction(|tx| {
            let stored = tx
                .query_row(
                    "SELECT request_id,session_id,status,
                    coalesce(grant_generation=?3 AND account_generation=?4 AND feature_generation=?5
                        AND task_kind='personal_reply',0),created_at_ms,closed_at_ms,input_mac
                FROM personal_reply_drafts WHERE account_id=?1 AND client_request_id=?2",
                    params![
                        scope.account_id,
                        client_id,
                        scope.grant_generation,
                        scope.account_generation,
                        scope.feature_generation
                    ],
                    |r| {
                        Ok(Stored {
                            request_id: r.get(0)?,
                            session_id: r.get(1)?,
                            status: r.get(2)?,
                            generations_match: r.get(3)?,
                            created_at: r.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                            closed_at: r.get::<_, Option<i64>>(5)?.unwrap_or_default(),
                            mac: r.get(6)?,
                        })
                    },
                )
                .optional()?;
            let Some(row) = stored else {
                let Some(mac) = input_mac.filter(|mac| !mac.is_empty()) else {
                    return Ok(DraftResult::Conflict);
                };
                let job = DraftJob {
                    scope: scope.clone(),
                    request_id: uuid::Uuid::new_v4().to_string(),
                    created_at_ms: at,
                };
                let changed = tx.execute(
                    "INSERT INTO personal_reply_drafts(account_id,request_id,client_request_id,session_id,
                  grant_generation,account_generation,feature_generation,task_kind,status,created_at_ms,input_mac)
                  VALUES (?1,?2,?3,?4,?5,?6,?7,'personal_reply','pending',?8,?9)",
                    params![
                        scope.account_id,
                        job.request_id,
                        client_id,
                        scope.session_id,
                        scope.grant_generation,
                        scope.account_generation,
                        scope.feature_generation,
                        at,
                        mac
                    ],
                )?;
                if changed != 1 {
                    return Err(store_error());
                }
                return Ok(DraftResult::Start(job));
            };
            if row.session_id != scope.session_id {
                return Ok(DraftResult::NotFound);
            }
            match row.status.as_str() {
                "store_failed" => return Ok(DraftResult::StoreFailed),
                "failed" => return Ok(DraftResult::Failed),
                "cancelled" => return Ok(DraftResult::Cancelled),
                "expired" => return Ok(DraftResult::Expired),
                "pending" => {
                    let active = running(&row.request_id);
                    let timed_out = at >= row.created_at.saturating_add(DRAFT_LIFETIME_MS);
                    if !active || !row.generations_match || timed_out {
                        let status = if active { "cancelled" } else { "store_failed" };
                        if tx
                            .execute("UPDATE personal_reply_drafts SET status=?1,closed_at_ms=?2,input_mac=NULL
                         WHERE account_id=?3 AND request_id=?4 AND status='pending'", params![status, at, scope.account_id, row.request_id])?
                            != 1
                        {
                            return Err(store_error());
                        }
                        if active && row.generations_match && timed_out {
                            record_draft_outcome(
                                tx,
                                &scope.account_id,
                                &row.request_id,
                                SignalOutcome::Cancelled,
                                at,
                            )?;
                        }
                        return Ok(if active {
                            DraftResult::Cancelled
                        } else {
                            DraftResult::StoreFailed
                        });
                    }
                }
                "succeeded" => {
                    if !row.generations_match
                        || at >= row.closed_at.saturating_add(DRAFT_LIFETIME_MS)
                    {
                        let _ = tx.execute(
                            &format!("{EXPIRE} AND account_id=?1 AND request_id=?2"),
                            params![scope.account_id, row.request_id],
                        );
                        return Ok(DraftResult::Expired);
                    }
                }
                _ => return Err(store_error()),
            }
            if input_mac.is_none() || row.mac.as_deref() != input_mac {
                return Ok(DraftResult::Conflict);
            }
            if row.status == "pending" {
                return Ok(DraftResult::Pending);
            }
            let draft = tx.query_row("SELECT draft FROM personal_reply_drafts WHERE account_id=?1 AND request_id=?2 AND status='succeeded'", params![scope.account_id, row.request_id], |r| {
                r.get(0)
            })?;
            Ok(DraftResult::Success {
                request_id: row.request_id,
                draft,
                expires_at_ms: row.closed_at.saturating_add(DRAFT_LIFETIME_MS),
            })
        })
    }

    pub fn finish_personal_draft(
        &self,
        job: &DraftJob,
        outcome: DraftCompletion,
        at: i64,
        mut still_current: impl FnMut() -> bool,
    ) -> Result<DraftResult, DbError> {
        let result = self.released_transaction(|tx| {
            let status: Option<String> = tx
                .query_row(
                    "SELECT status FROM personal_reply_drafts WHERE account_id=?1 AND request_id=?2",
                    params![job.scope.account_id, job.request_id],
                    |row| row.get(0),
                )
                .optional()?;
            match status.as_deref() {
                Some("pending") => {}
                Some("succeeded" | "expired") if outcome.has_text() => {
                    return Err(crate::personal_safety::duplicate_execution());
                }
                Some("store_failed") => return Ok(DraftResult::StoreFailed),
                _ => return Ok(DraftResult::Cancelled),
            }
            if !still_current() {
                update_pending(tx, job, "cancelled", at, None)?;
                return Ok(DraftResult::Cancelled);
            }
            let (kind, text) = match outcome {
                _ if at >= job.created_at_ms.saturating_add(DRAFT_LIFETIME_MS) => {
                    (SignalOutcome::Cancelled, None)
                }
                DraftCompletion::Success(text) if !text.trim().is_empty() => {
                    (SignalOutcome::Succeeded, Some(text))
                }
                DraftCompletion::Cancelled => (SignalOutcome::Cancelled, None),
                _ => (SignalOutcome::Failed, None),
            };
            update_pending(tx, job, kind.as_str(), at, text.as_deref())?;
            record_draft_outcome(tx, &job.scope.account_id, &job.request_id, kind, at)?;
            if !still_current() {
                return Err(DbError::Forbidden {
                    code: "owner_required",
                    message: "Access changed".into(),
                });
            }
            Ok(match text {
                Some(draft) => DraftResult::Success {
                    request_id: job.request_id.clone(),
                    draft,
                    expires_at_ms: at.saturating_add(DRAFT_LIFETIME_MS),
                },
                None if kind == SignalOutcome::Cancelled => DraftResult::Cancelled,
                _ => DraftResult::Failed,
            })
        });
        if let Err(error) = result {
            if crate::personal_safety::is_safety_error(&error) {
                return Err(error);
            }
            let cancelled = matches!(error, DbError::Forbidden { .. });
            let status = if cancelled {
                "cancelled"
            } else {
                "store_failed"
            };
            if let Err(error) =
                self.draft_transaction(|tx| update_pending(tx, job, status, at, None))
            {
                if !cancelled {
                    return Err(error);
                }
                self.draft_transaction(|tx| update_pending(tx, job, "store_failed", at, None))?;
                return Ok(DraftResult::StoreFailed);
            }
            return Ok(if cancelled {
                DraftResult::Cancelled
            } else {
                DraftResult::StoreFailed
            });
        }
        result
    }

    pub fn expire_personal_drafts(&self, now: i64) -> Result<(), DbError> {
        self.draft_transaction(|tx| {
            let cutoff = now.saturating_sub(DRAFT_LIFETIME_MS);
            tx.execute(&format!("{EXPIRE} AND closed_at_ms<=?1"), [cutoff])?;
            let remaining: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_reply_drafts WHERE status='succeeded' AND closed_at_ms<=?1)",
                [cutoff],
                |row| row.get(0),
            )?;
            if remaining {
                return Err(store_error());
            }
            Ok(())
        })
    }

    pub fn personal_draft_pending(&self, job: &DraftJob) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_reply_drafts WHERE account_id=?1 AND request_id=?2
             AND status='pending' AND session_id=?3 AND grant_generation=?4 AND account_generation=?5
             AND feature_generation=?6 AND task_kind='personal_reply' AND created_at_ms=?7)",
                params![
                    job.scope.account_id,
                    job.request_id,
                    job.scope.session_id,
                    job.scope.grant_generation,
                    job.scope.account_generation,
                    job.scope.feature_generation,
                    job.created_at_ms
                ],
                |row| row.get(0),
            )?)
        })
    }

    pub fn purge_personal_draft_scope(&self, scope: &DraftScope) -> Result<(), DbError> {
        self.draft_transaction(|tx| {
            let predicate = " AND account_id=?1 AND session_id=?2 AND grant_generation=?3
               AND account_generation=?4 AND feature_generation=?5";
            let values = params![
                scope.account_id,
                scope.session_id,
                scope.grant_generation,
                scope.account_generation,
                scope.feature_generation
            ];
            tx.execute(&format!("{EXPIRE}{predicate}"), values)?;
            tx.execute(
                &format!(
                    "UPDATE personal_reply_drafts SET status='cancelled',input_mac=NULL,
                   closed_at_ms=unixepoch()*1000 WHERE status='pending'{predicate}"
                ),
                values,
            )?;
            Ok(())
        })
    }

    pub fn purge_personal_draft_session(
        &self,
        account: &str,
        session: &str,
    ) -> Result<(), DbError> {
        self.draft_transaction(|tx| {
            tx.execute(
                &format!("{EXPIRE} AND account_id=?1 AND session_id=?2"),
                params![account, session],
            )?;
            tx.execute(
                "UPDATE personal_reply_drafts SET status='cancelled',input_mac=NULL,closed_at_ms=?1
             WHERE account_id=?2 AND session_id=?3 AND status='pending'",
                params![chrono::Utc::now().timestamp_millis(), account, session],
            )?;
            Ok(())
        })
    }

    #[cfg(test)]
    pub(crate) fn delete_personal_draft_account(&self, account: &str) -> Result<(), DbError> {
        self.draft_transaction(|tx| {
            tx.execute(
                "DELETE FROM personal_style_versions WHERE account_id=?1",
                [account],
            )?;
            tx.execute(
                "DELETE FROM personal_reply_drafts WHERE account_id=?1",
                [account],
            )?;
            Ok(())
        })
    }

    pub fn start_personal_drafts(&mut self) {
        if self.personal_assist_ready {
            if self.recover_personal_drafts().is_ok() {
                self.personal_boot_cleanup_done = true;
            } else {
                self.personal_assist_ready = false;
                self.personal_boot_cleanup_done = false;
            }
        }
    }

    pub fn personal_boot_cleanup_done(&self) -> bool {
        self.personal_assist_ready && self.personal_boot_cleanup_done
    }

    pub fn recover_personal_drafts(&self) -> Result<(), DbError> {
        self.close_personal_assist_work("store_failed")
    }

    pub fn disable_personal_assist_work(&self) -> Result<(), DbError> {
        self.close_personal_assist_work("cancelled")
    }

    fn close_personal_assist_work(&self, pending_status: &str) -> Result<(), DbError> {
        let mut conn = self.recovery_conn()?;
        crate::personal_safety::without_new_examples(&mut conn, |tx| close_work(tx, pending_status))
    }
}

#[cfg(test)]
mod tests;
