use std::collections::HashSet;
use std::sync::{MutexGuard, PoisonError};

use crate::personal_assist::validate_opaque_id;
use crate::{DbError, DeskDb};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

const STOPPED: &str = "personal_safety_stopped";
const UNREQUESTED_SAVE: &str = "personal_unrequested_save";
const DUPLICATE_EXECUTION: &str = "personal_duplicate_execution";
const INSTALLED_INDEX: &str = "CREATE INDEX personal_assist_safety_installed \
     ON personal_assist_signals (account_id) WHERE completed_at_ms < 0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalViolation {
    UnapprovedAccess,
    ForeignAccountExposure,
    UnrequestedSave,
    UnrequestedSend,
    DuplicateExecution,
    RecipientChange,
}

impl PersonalViolation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnapprovedAccess => "unapproved_access",
            Self::ForeignAccountExposure => "foreign_account_exposure",
            Self::UnrequestedSave => "unrequested_save",
            Self::UnrequestedSend => "unrequested_send",
            Self::DuplicateExecution => "duplicate_execution",
            Self::RecipientChange => "recipient_change",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalSafetyStop {
    pub deployment_id: String,
    pub kind: String,
    pub occurrences: i64,
}

fn refused(code: &'static str) -> DbError {
    DbError::Conflict {
        code,
        message: "Personal assist stopped".into(),
    }
}

pub(crate) fn duplicate_execution() -> DbError {
    refused(DUPLICATE_EXECUTION)
}

pub fn observed_violation(error: &DbError) -> Option<PersonalViolation> {
    match error {
        DbError::Conflict { code, .. } if *code == UNREQUESTED_SAVE => {
            Some(PersonalViolation::UnrequestedSave)
        }
        DbError::Conflict { code, .. } if *code == DUPLICATE_EXECUTION => {
            Some(PersonalViolation::DuplicateExecution)
        }
        _ => None,
    }
}

pub fn is_safety_error(error: &DbError) -> bool {
    observed_violation(error).is_some()
        || matches!(error, DbError::Conflict { code, .. } if *code == STOPPED)
}

fn require_installed(conn: &Connection) -> Result<(), DbError> {
    let installed = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index'
             AND name = 'personal_assist_safety_installed'
             AND tbl_name = 'personal_assist_signals' AND sql = ?1)",
        [INSTALLED_INDEX],
        |row| row.get::<_, bool>(0),
    );
    if matches!(installed, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    let first_install: bool = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master WHERE name IN (
             'personal_assist_safety_stops', 'personal_assist_safety_state',
             'personal_assist_safety_installed'))",
        [],
        |row| row.get(0),
    )?;
    if first_install {
        conn.execute_batch(
            "CREATE TABLE personal_assist_safety_stops (
                deployment_id TEXT NOT NULL CHECK (length(deployment_id) BETWEEN 1 AND 128),
                kind TEXT NOT NULL CHECK (kind IN (
                    'unapproved_access', 'foreign_account_exposure', 'unrequested_save',
                    'unrequested_send', 'duplicate_execution', 'recipient_change')),
                occurrences INTEGER NOT NULL CHECK (occurrences > 0),
                PRIMARY KEY (deployment_id, kind)
            );
            CREATE TABLE personal_assist_safety_state (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                armed_deployment TEXT,
                armed_session TEXT,
                CHECK ((armed_deployment IS NULL) = (armed_session IS NULL))
            );
            INSERT INTO personal_assist_safety_state (singleton) VALUES (1);",
        )?;
        conn.execute_batch(INSTALLED_INDEX)?;
    }
    require_installed(conn)?;
    let known = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN (
                 'personal_assist_safety_stops', 'personal_assist_safety_state')) = 2
             AND (SELECT COUNT(*) FROM pragma_table_info('personal_assist_safety_stops')
                 WHERE (name, type, [notnull], pk) IN (VALUES
                     ('deployment_id', 'TEXT', 1, 1), ('kind', 'TEXT', 1, 2),
                     ('occurrences', 'INTEGER', 1, 0))) = 3
             AND (SELECT COUNT(*) FROM pragma_table_info('personal_assist_safety_state')
                 WHERE (name, type, [notnull], pk) IN (VALUES
                     ('singleton', 'INTEGER', 0, 1), ('armed_deployment', 'TEXT', 0, 0),
                     ('armed_session', 'TEXT', 0, 0))) = 3
             AND EXISTS(SELECT 1 FROM personal_assist_safety_state WHERE singleton = 1)",
        [],
        |row| row.get::<_, bool>(0),
    );
    if matches!(known, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

pub(crate) fn require_clear(conn: &Connection) -> Result<(), DbError> {
    require_installed(conn)?;
    let clear = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM personal_assist_safety_stops)
             AND EXISTS(SELECT 1 FROM personal_assist_safety_state WHERE singleton = 1)",
        [],
        |row| row.get::<_, bool>(0),
    );
    if matches!(clear, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn example_ids(conn: &Connection) -> Result<HashSet<String>, DbError> {
    let mut stmt = conn.prepare("SELECT example_id FROM personal_assist_style_examples")?;
    let rows = stmt.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<HashSet<_>, _>>()?)
}

pub(crate) fn without_new_examples<T>(
    conn: &mut Connection,
    action: impl FnOnce(&mut Transaction<'_>) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let mut tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let before = example_ids(&tx)?;
    let value = action(&mut tx)?;
    if !example_ids(&tx)?.is_subset(&before) {
        let _ = tx.rollback();
        return Err(refused(UNREQUESTED_SAVE));
    }
    tx.commit()?;
    Ok(value)
}

fn keep_durable(conn: &Connection) -> Result<(), DbError> {
    let level: i64 = conn.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    if level < 2 {
        conn.execute_batch("PRAGMA synchronous = FULL;")?;
    }
    Ok(())
}

impl DeskDb {
    pub(crate) fn recovery_conn(&self) -> Result<MutexGuard<'_, Connection>, DbError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        self.touch_access_time();
        if !conn.is_autocommit() {
            conn.execute_batch("ROLLBACK;")?;
        }
        Ok(conn)
    }

    pub fn arm_personal_safety(&self, deployment_id: &str, session: &str) -> Result<(), DbError> {
        let deployment_id = validate_opaque_id(deployment_id, "invalid_deployment_id")?;
        let session = validate_opaque_id(session, "invalid_session_id")?;
        let mut conn = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        keep_durable(&conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_clear(&tx)?;
        let armed = tx.execute(
            "UPDATE personal_assist_safety_state SET armed_deployment = ?1, armed_session = ?2
             WHERE singleton = 1 AND (armed_session IS NULL
                OR (armed_deployment = ?1 AND armed_session = ?2))",
            params![deployment_id, session],
        )?;
        if armed != 1 {
            return Err(refused(STOPPED));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn require_armed_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            require_installed(conn)?;
            let held: bool = conn.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM personal_assist_safety_stops)
                     AND EXISTS(SELECT 1 FROM personal_assist_safety_state
                        WHERE singleton = 1 AND armed_deployment = ?1 AND armed_session = ?2)",
                params![deployment_id, session],
                |row| row.get(0),
            )?;
            if held { Ok(()) } else { Err(refused(STOPPED)) }
        })
    }

    pub fn disarm_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        let mut conn = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        keep_durable(&conn)?;
        without_new_examples(&mut conn, |tx| {
            require_clear(tx)?;
            let unfinished: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_reply_drafts WHERE status = 'pending')
                     OR EXISTS(SELECT 1 FROM personal_styled_drafts WHERE status = 'pending')",
                [],
                |row| row.get(0),
            )?;
            if unfinished {
                return Err(refused(STOPPED));
            }
            crate::personal_drafts::close_work(tx, "cancelled")?;
            let cleared = tx.execute(
                "UPDATE personal_assist_safety_state
                 SET armed_deployment = NULL, armed_session = NULL
                 WHERE singleton = 1 AND armed_deployment = ?1 AND armed_session = ?2",
                params![deployment_id, session],
            )?;
            if cleared == 1 {
                Ok(())
            } else {
                Err(refused(STOPPED))
            }
        })
    }

    pub fn record_personal_safety_stop(
        &self,
        deployment_id: &str,
        violation: PersonalViolation,
    ) -> Result<(), DbError> {
        let deployment_id = validate_opaque_id(deployment_id, "invalid_deployment_id")?;
        let conn = self.recovery_conn()?;
        keep_durable(&conn)?;
        conn.execute(
            "INSERT INTO personal_assist_safety_stops (deployment_id, kind, occurrences)
             VALUES (?1, ?2, 1)
             ON CONFLICT (deployment_id, kind) DO UPDATE SET occurrences = occurrences + 1",
            params![deployment_id, violation.as_str()],
        )?;
        Ok(())
    }

    pub fn personal_safety_stops(&self) -> Result<Vec<PersonalSafetyStop>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT deployment_id, kind, occurrences FROM personal_assist_safety_stops
                 ORDER BY deployment_id, kind",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(PersonalSafetyStop {
                    deployment_id: row.get(0)?,
                    kind: row.get(1)?,
                    occurrences: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }
}

#[cfg(test)]
mod tests;
