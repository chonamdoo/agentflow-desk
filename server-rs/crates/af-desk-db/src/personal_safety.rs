use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};

use crate::personal_assist::validate_opaque_id;
use crate::{DbError, DeskDb};
use rusqlite::hooks::Action;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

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

fn is_exact_opaque_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

fn exact_opaque_id(raw: &str, code: &'static str) -> Result<String, DbError> {
    validate_opaque_id(raw, code).and_then(|id| {
        if id == raw {
            Ok(id)
        } else {
            Err(DbError::InvalidInput {
                code,
                message: "Invalid identifier".into(),
            })
        }
    })
}

fn require_definition(conn: &Connection, expected: &Definition) -> Result<(), DbError> {
    let exact = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master
             WHERE type = ?1 AND name = ?2 AND tbl_name = ?3 AND sql = ?4)
         AND NOT EXISTS(SELECT 1 FROM sqlite_temp_master
             WHERE lower(name) = lower(?2))",
        params![expected.kind, expected.name, expected.table, expected.sql],
        |row| row.get::<_, bool>(0),
    );
    if matches!(exact, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_no_triggers(conn: &Connection, table: &str) -> Result<(), DbError> {
    let clear = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM main.sqlite_master
             WHERE type = 'trigger' AND lower(tbl_name) = lower(?1))
         AND NOT EXISTS(SELECT 1 FROM sqlite_temp_master
             WHERE type = 'trigger' AND lower(tbl_name) = lower(?1))",
        params![table],
        |row| row.get::<_, bool>(0),
    );
    if matches!(clear, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_examples_table(conn: &Connection) -> Result<(), DbError> {
    let valid = conn.query_row(
        "SELECT COUNT(*) = 1
             AND COALESCE(SUM(schema = 'main'
                 AND lower(name) = lower(?1)
                 AND type = 'table'
                 AND wr = 0), 0) = 1
         FROM pragma_table_list(?1)",
        params![STYLE_EXAMPLES],
        |row| row.get::<_, bool>(0),
    );
    if matches!(valid, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

enum StateRow {
    Clear,
    Armed { deployment: String, session: String },
}

fn read_state(conn: &Connection) -> Result<StateRow, DbError> {
    require_definition(conn, &STATE)?;
    require_no_triggers(conn, STATE.table)?;
    let mut stmt = conn
        .prepare(
            "SELECT singleton, armed_deployment, armed_session
             FROM main.personal_assist_safety_state LIMIT 2",
        )
        .map_err(|_| refused(STOPPED))?;
    let mut rows = stmt.query([]).map_err(|_| refused(STOPPED))?;
    let Some(first) = rows.next().map_err(|_| refused(STOPPED))? else {
        return Err(refused(STOPPED));
    };
    let singleton: Value = first.get(0).map_err(|_| refused(STOPPED))?;
    let deployment: Value = first.get(1).map_err(|_| refused(STOPPED))?;
    let session: Value = first.get(2).map_err(|_| refused(STOPPED))?;
    if rows.next().map_err(|_| refused(STOPPED))?.is_some() {
        return Err(refused(STOPPED));
    }
    if singleton != Value::Integer(1) {
        return Err(refused(STOPPED));
    }
    match (deployment, session) {
        (Value::Null, Value::Null) => Ok(StateRow::Clear),
        (Value::Text(deployment), Value::Text(session))
            if is_exact_opaque_id(&deployment) && is_exact_opaque_id(&session) =>
        {
            Ok(StateRow::Armed {
                deployment,
                session,
            })
        }
        _ => Err(refused(STOPPED)),
    }
}

fn require_installed(conn: &Connection) -> Result<StateRow, DbError> {
    require_definition(conn, &INSTALLED)?;
    require_definition(conn, &STOPS)?;
    require_no_triggers(conn, STOPS.table)?;
    require_examples_table(conn)?;
    read_state(conn)
}

struct Marker {
    armed: bool,
    owned: bool,
}

fn marker(conn: &Connection, deployment_id: &str, session: &str) -> Result<Marker, DbError> {
    match read_state(conn)? {
        StateRow::Clear => Ok(Marker {
            armed: false,
            owned: false,
        }),
        StateRow::Armed {
            deployment,
            session: armed,
        } => Ok(Marker {
            armed: true,
            owned: deployment == deployment_id && armed == session,
        }),
    }
}

pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    let first_install: bool = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM main.sqlite_master WHERE lower(name) IN (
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
            "INSERT INTO main.personal_assist_safety_state (singleton) VALUES (1)",
            [],
        )?;
    }
    require_installed(conn).map(|_| ())
}

fn require_clear_state(conn: &Connection) -> Result<StateRow, DbError> {
    let state = require_installed(conn)?;
    let clear = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM main.personal_assist_safety_stops)",
        [],
        |row| row.get::<_, bool>(0),
    );
    if matches!(clear, Ok(true)) {
        Ok(state)
    } else {
        Err(refused(STOPPED))
    }
}

pub(crate) fn require_clear(conn: &Connection) -> Result<(), DbError> {
    require_clear_state(conn).map(|_| ())
}

fn stop_occurrences(
    conn: &Connection,
    deployment_id: &str,
    kind: &str,
) -> Result<Option<i64>, DbError> {
    let raw: Option<Value> = conn
        .query_row(
            "SELECT occurrences FROM main.personal_assist_safety_stops
             WHERE deployment_id = ?1 AND kind = ?2",
            params![deployment_id, kind],
            |row| row.get(0),
        )
        .optional()?;
    match raw {
        None => Ok(None),
        Some(Value::Integer(count)) if count > 0 => Ok(Some(count)),
        Some(_) => Err(refused(STOPPED)),
    }
}

fn total_changes(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row("SELECT total_changes()", [], |row| row.get(0))?)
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
    require_examples_table(&tx)?;
    let result = action(&mut tx);
    if watch.written.load(Ordering::Relaxed) {
        let _ = tx.rollback();
        return Err(refused(UNREQUESTED_SAVE));
    }
    let value = result?;
    require_examples_table(&tx)?;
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
        let deployment_id = exact_opaque_id(deployment_id, "invalid_deployment_id")?;
        let session = exact_opaque_id(session, "invalid_session_id")?;
        let mut conn = self.conn.lock().map_err(|_| DbError::Poisoned)?;
        self.touch_access_time();
        keep_durable(&conn)?;
        without_new_examples(&mut conn, |tx| {
            match require_clear_state(tx)? {
                StateRow::Clear => {}
                StateRow::Armed {
                    deployment,
                    session: armed,
                } if deployment == deployment_id && armed == session => return Ok(()),
                StateRow::Armed { .. } => return Err(refused(STOPPED)),
            }
            let changes_before = total_changes(tx)?;
            let armed = tx.execute(
                "UPDATE main.personal_assist_safety_state
                 SET armed_deployment = ?1, armed_session = ?2
                 WHERE singleton = 1 AND armed_session IS NULL",
                params![deployment_id, session],
            )?;
            let changes_after = total_changes(tx)?;
            if armed != 1
                || changes_after - changes_before != 1
                || !marker(tx, &deployment_id, &session)?.owned
            {
                return Err(refused(STOPPED));
            }
            Ok(())
        })
    }

    pub fn require_armed_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| match require_clear_state(conn)? {
            StateRow::Armed {
                deployment,
                session: armed,
            } if deployment == deployment_id && armed == session => Ok(()),
            _ => Err(refused(STOPPED)),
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
            let owned = matches!(
                require_clear_state(tx)?,
                StateRow::Armed {
                    deployment,
                    session: armed,
                } if deployment == deployment_id && armed == session
            );
            if !owned {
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
            let changes_before = total_changes(tx)?;
            let cleared = tx.execute(
                "UPDATE main.personal_assist_safety_state
                 SET armed_deployment = NULL, armed_session = NULL
                 WHERE singleton = 1 AND armed_deployment = ?1 AND armed_session = ?2",
                params![deployment_id, session],
            )?;
            let changes_after = total_changes(tx)?;
            if cleared != 1
                || changes_after - changes_before != 1
                || !matches!(require_clear_state(tx)?, StateRow::Clear)
            {
                return Err(refused(STOPPED));
            }
            Ok(())
        })
    }

    pub fn record_personal_safety_stop(
        &self,
        deployment_id: &str,
        violation: PersonalViolation,
    ) -> Result<(), DbError> {
        let deployment_id = exact_opaque_id(deployment_id, "invalid_deployment_id")?;
        let mut conn = self.recovery_conn()?;
        keep_durable(&conn)?;
        without_new_examples(&mut conn, |tx| {
            require_definition(tx, &STOPS)?;
            require_no_triggers(tx, STOPS.table)?;
            let before = stop_occurrences(tx, &deployment_id, violation.as_str())?;
            let expected = before
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| refused(STOPPED))?;
            let changes_before = total_changes(tx)?;
            let saved = tx.execute(
                "INSERT INTO main.personal_assist_safety_stops (deployment_id, kind, occurrences)
                 VALUES (?1, ?2, 1)
                 ON CONFLICT (deployment_id, kind) DO UPDATE SET occurrences = occurrences + 1",
                params![deployment_id, violation.as_str()],
            )?;
            let changes_after = total_changes(tx)?;
            let after = stop_occurrences(tx, &deployment_id, violation.as_str())?;
            if saved != 1 || changes_after - changes_before != 1 || after != Some(expected) {
                return Err(refused(STOPPED));
            }
            Ok(())
        })
    }

    pub fn personal_safety_stops(&self) -> Result<Vec<PersonalSafetyStop>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT deployment_id, kind, occurrences FROM main.personal_assist_safety_stops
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
