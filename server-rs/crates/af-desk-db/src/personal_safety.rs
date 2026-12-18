use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};

use crate::personal_assist::validate_opaque_id;
use crate::{DbError, DeskDb};
use rusqlite::hooks::Action;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

const STOPPED: &str = "personal_safety_stopped";
const UNREQUESTED_SAVE: &str = "personal_unrequested_save";
const DUPLICATE_EXECUTION: &str = "personal_duplicate_execution";
const STYLE_EXAMPLES: &str = "personal_assist_style_examples";

struct Definition {
    kind: &'static str,
    name: &'static str,
    table: &'static str,
    sql: &'static str,
}

const STOPS: Definition = Definition {
    kind: "table",
    name: "personal_assist_safety_stops",
    table: "personal_assist_safety_stops",
    sql: "CREATE TABLE personal_assist_safety_stops (
                deployment_id TEXT NOT NULL CHECK (length(deployment_id) BETWEEN 1 AND 128),
                kind TEXT NOT NULL CHECK (kind IN (
                    'unapproved_access', 'foreign_account_exposure', 'unrequested_save',
                    'unrequested_send', 'duplicate_execution', 'recipient_change')),
                occurrences INTEGER NOT NULL CHECK (occurrences > 0),
                PRIMARY KEY (deployment_id, kind)
            )",
};
const STATE: Definition = Definition {
    kind: "table",
    name: "personal_assist_safety_state",
    table: "personal_assist_safety_state",
    sql: "CREATE TABLE personal_assist_safety_state (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                armed_deployment TEXT,
                armed_session TEXT,
                CHECK ((armed_deployment IS NULL) = (armed_session IS NULL))
            )",
};
const INSTALLED: Definition = Definition {
    kind: "index",
    name: "personal_assist_safety_installed",
    table: "personal_assist_signals",
    sql: "CREATE INDEX personal_assist_safety_installed \
          ON personal_assist_signals (account_id) WHERE completed_at_ms < 0",
};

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

fn require_definition(conn: &Connection, expected: &Definition) -> Result<(), DbError> {
    let exact = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
             WHERE type = ?1 AND name = ?2 AND tbl_name = ?3 AND sql = ?4)",
        params![expected.kind, expected.name, expected.table, expected.sql],
        |row| row.get::<_, bool>(0),
    );
    if matches!(exact, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_state(conn: &Connection) -> Result<(), DbError> {
    require_definition(conn, &STATE)?;
    let valid = conn.query_row(
        "SELECT COUNT(*) = 1 AND COALESCE(SUM(singleton = 1 AND (
                 (armed_deployment IS NULL AND armed_session IS NULL)
                 OR (typeof(armed_deployment) = 'text' AND typeof(armed_session) = 'text'
                     AND length(armed_deployment) BETWEEN 1 AND 128
                     AND length(armed_session) BETWEEN 1 AND 128
                     AND armed_deployment NOT GLOB '*[^A-Za-z0-9._:-]*'
                     AND armed_session NOT GLOB '*[^A-Za-z0-9._:-]*'))), 0) = 1
         FROM personal_assist_safety_state",
        [],
        |row| row.get::<_, bool>(0),
    );
    if matches!(valid, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_installed(conn: &Connection) -> Result<(), DbError> {
    require_definition(conn, &INSTALLED)?;
    require_definition(conn, &STOPS)?;
    require_state(conn)
}

struct Marker {
    armed: bool,
    owned: bool,
}

fn marker(conn: &Connection, deployment_id: &str, session: &str) -> Result<Marker, DbError> {
    require_state(conn)?;
    Ok(conn.query_row(
        "SELECT armed_session IS NOT NULL,
                COALESCE(armed_deployment = ?1 AND armed_session = ?2, 0)
         FROM personal_assist_safety_state WHERE singleton = 1",
        params![deployment_id, session],
        |row| {
            Ok(Marker {
                armed: row.get(0)?,
                owned: row.get(1)?,
            })
        },
    )?)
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
        for definition in [&STOPS, &STATE, &INSTALLED] {
            conn.execute_batch(definition.sql)?;
        }
        conn.execute(
            "INSERT INTO personal_assist_safety_state (singleton) VALUES (1)",
            [],
        )?;
    }
    require_installed(conn)
}

pub(crate) fn require_clear(conn: &Connection) -> Result<(), DbError> {
    require_installed(conn)?;
    let clear = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM personal_assist_safety_stops)",
        [],
        |row| row.get::<_, bool>(0),
    );
    if matches!(clear, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

struct ExampleWatch<'c> {
    conn: &'c mut Connection,
    written: Arc<AtomicBool>,
}

impl<'c> ExampleWatch<'c> {
    fn start(conn: &'c mut Connection) -> Result<Self, DbError> {
        let written = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&written);
        conn.update_hook(Some(
            move |action: Action, database: &str, table: &str, _: i64| {
                if matches!(action, Action::SQLITE_INSERT | Action::SQLITE_UPDATE)
                    && database == "main"
                    && table.eq_ignore_ascii_case(STYLE_EXAMPLES)
                {
                    seen.store(true, Ordering::Relaxed);
                }
            },
        ))?;
        Ok(Self { conn, written })
    }
}

impl Drop for ExampleWatch<'_> {
    fn drop(&mut self) {
        let _ = self.conn.update_hook(None::<fn(Action, &str, &str, i64)>);
    }
}

pub(crate) fn without_new_examples<T>(
    conn: &mut Connection,
    action: impl FnOnce(&mut Transaction<'_>) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let watch = ExampleWatch::start(conn)?;
    let mut tx = watch
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    drop(tx.prepare("SELECT rowid FROM personal_assist_style_examples LIMIT 0")?);
    let result = action(&mut tx);
    if watch.written.load(Ordering::Relaxed) {
        let _ = tx.rollback();
        return Err(refused(UNREQUESTED_SAVE));
    }
    let value = result?;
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

    pub fn owns_personal_safety_marker(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<bool, DbError> {
        let mut conn = self.recovery_conn()?;
        let tx = conn.transaction()?;
        Ok(marker(&tx, deployment_id, session)?.owned)
    }

    pub fn cleanup_personal_safety_work(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        let mut conn = self.recovery_conn()?;
        without_new_examples(&mut conn, |tx| {
            let marker = marker(tx, deployment_id, session)?;
            if marker.armed && !marker.owned {
                return Err(refused(STOPPED));
            }
            crate::personal_drafts::close_work(tx, "cancelled")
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
            if !marker(tx, deployment_id, session)?.owned {
                return Err(refused(STOPPED));
            }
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
        let mut conn = self.recovery_conn()?;
        keep_durable(&conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_definition(&tx, &STOPS)?;
        let saved = tx.execute(
            "INSERT INTO personal_assist_safety_stops (deployment_id, kind, occurrences)
             VALUES (?1, ?2, 1)
             ON CONFLICT (deployment_id, kind) DO UPDATE SET occurrences = occurrences + 1",
            params![deployment_id, violation.as_str()],
        )?;
        if saved != 1 {
            return Err(refused(STOPPED));
        }
        tx.commit()?;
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
