use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

use crate::SessionsDb;
use af_desk_db_core::DbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentStopState {
    InFlight,
    Requested,
    Unknown,
}

impl SubagentStopState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InFlight => "in_flight",
            Self::Requested => "requested",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "in_flight" => Some(Self::InFlight),
            "requested" => Some(Self::Requested),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentStopRecord {
    pub session_id: String,
    pub item_id: String,
    pub child_thread_id: String,
    pub turn_id: String,
    pub task_id: String,
    pub state: SubagentStopState,
    pub control_id_sha256: String,
    pub principal_key: String,
    pub request_id: String,
    pub created_at: String,
    pub updated_at: String,
}

pub struct InsertSubagentStopParams<'a> {
    pub session_id: &'a str,
    pub item_id: &'a str,
    pub child_thread_id: &'a str,
    pub turn_id: &'a str,
    pub task_id: &'a str,
    pub control_id_sha256: &'a str,
    pub principal_key: &'a str,
    pub request_id: &'a str,
}

pub fn ensure_subagent_stop_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS subagent_stop_requests (
            session_id TEXT NOT NULL,
            item_id TEXT NOT NULL,
            child_thread_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('in_flight', 'requested', 'unknown')),
            control_id_sha256 TEXT NOT NULL,
            principal_key TEXT NOT NULL,
            request_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (session_id, item_id, turn_id, task_id)
        );
        CREATE INDEX IF NOT EXISTS idx_subagent_stop_requests_state
            ON subagent_stop_requests (state);
        CREATE INDEX IF NOT EXISTS idx_subagent_stop_requests_item
            ON subagent_stop_requests (session_id, item_id);",
    )?;
    Ok(())
}

pub fn reconcile_subagent_stop_requests_on_boot(conn: &Connection) -> Result<usize, DbError> {
    let now = Utc::now().to_rfc3339();
    let changed = conn.execute(
        "UPDATE subagent_stop_requests
         SET state = 'unknown', updated_at = ?1
         WHERE state IN ('in_flight', 'requested')",
        [&now],
    )?;
    Ok(changed)
}

fn map_stop_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SubagentStopRecord> {
    let raw_state: String = r.get(5)?;
    let state = SubagentStopState::parse(&raw_state).unwrap_or(SubagentStopState::Unknown);
    Ok(SubagentStopRecord {
        session_id: r.get(0)?,
        item_id: r.get(1)?,
        child_thread_id: r.get(2)?,
        turn_id: r.get(3)?,
        task_id: r.get(4)?,
        state,
        control_id_sha256: r.get(6)?,
        principal_key: r.get(7)?,
        request_id: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

impl SessionsDb<'_> {
    pub fn get_subagent_stop_request_for_generation(
        &self,
        session_id: &str,
        item_id: &str,
        turn_id: &str,
        task_id: &str,
    ) -> Result<Option<SubagentStopRecord>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT session_id, item_id, child_thread_id, turn_id, task_id,
                            state, control_id_sha256, principal_key, request_id,
                            created_at, updated_at
                     FROM subagent_stop_requests
                     WHERE session_id = ?1 AND item_id = ?2 AND turn_id = ?3 AND task_id = ?4
                     LIMIT 1",
                    params![session_id, item_id, turn_id, task_id],
                    map_stop_row,
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn get_subagent_stop_request(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<Option<SubagentStopRecord>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT session_id, item_id, child_thread_id, turn_id, task_id,
                            state, control_id_sha256, principal_key, request_id,
                            created_at, updated_at
                     FROM subagent_stop_requests
                     WHERE session_id = ?1 AND item_id = ?2
                     ORDER BY rowid DESC
                     LIMIT 1",
                    params![session_id, item_id],
                    map_stop_row,
                )
                .optional()?;
            Ok(row)
        })
    }

    pub fn list_subagent_stop_generations_for_session(
        &self,
        session_id: &str,
    ) -> Result<HashSet<(String, String, String)>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT item_id, turn_id, task_id FROM subagent_stop_requests WHERE session_id = ?1",
            )?;
            let rows = stmt.query_map([session_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            let mut out = HashSet::new();
            for row in rows {
                out.insert(row?);
            }
            Ok(out)
        })
    }

    pub fn insert_subagent_stop_in_flight(
        &self,
        p: InsertSubagentStopParams<'_>,
    ) -> Result<bool, DbError> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let current_binding: Option<bool> = tx
                .query_row(
                    "SELECT i.status = 'in_progress' AND EXISTS (
                         SELECT 1 FROM threads child
                         WHERE child.session_id = i.session_id
                           AND child.id = json_extract(i.data, '$.childThreadId')
                           AND child.parent_thread_id = i.thread_id
                           AND child.parent_item_id = i.id
                     )
                     FROM items i
                     WHERE i.session_id = ?1 AND i.id = ?2 AND i.kind = 'subagent'",
                    params![p.session_id, p.item_id],
                    |row| row.get(0),
                )
                .optional()?;
            match current_binding {
                None => {
                    return Err(DbError::NotFound {
                        code: "subagent_not_found",
                        message: "Subagent not found".to_string(),
                    });
                }
                Some(false) => {
                    return Err(DbError::Conflict {
                        code: "subagent_stale",
                        message: "Subagent is no longer active".to_string(),
                    });
                }
                Some(true) => {}
            }
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO subagent_stop_requests (
                     session_id, item_id, child_thread_id, turn_id, task_id,
                     state, control_id_sha256, principal_key, request_id,
                     created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'in_flight', ?6, ?7, ?8, ?9, ?9)",
                params![
                    p.session_id,
                    p.item_id,
                    p.child_thread_id,
                    p.turn_id,
                    p.task_id,
                    p.control_id_sha256,
                    p.principal_key,
                    p.request_id,
                    now,
                ],
            )?;
            tx.commit()?;
            Ok(inserted == 1)
        })
    }

    pub fn settle_subagent_stop_request(
        &self,
        session_id: &str,
        item_id: &str,
        request_id: &str,
        next_state: SubagentStopState,
    ) -> Result<bool, DbError> {
        let now = Utc::now().to_rfc3339();
        self.with_conn(|conn| {
            let updated = conn.execute(
                "UPDATE subagent_stop_requests
                 SET state = ?4, updated_at = ?5
                 WHERE session_id = ?1 AND item_id = ?2 AND request_id = ?3 AND state = 'in_flight'",
                params![session_id, item_id, request_id, next_state.as_str(), now],
            )?;
            Ok(updated == 1)
        })
    }
}
