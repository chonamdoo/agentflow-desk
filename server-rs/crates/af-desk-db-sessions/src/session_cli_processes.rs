use rusqlite::{Connection, OptionalExtension, params};

use crate::SessionsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::{now_iso, with_write_tx};

pub const PREVIOUS_CLI_UNVERIFIED_CODE: &str = "previous_cli_unverified";
pub const PREVIOUS_CLI_UNVERIFIED_MESSAGE: &str = "Nara가 이전에 띄운 CLI가 아직 살아 있는지 확인하지 못해 새 턴을 막았습니다. 이전 CLI가 끝난 뒤 다시 시도해 주세요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCliProcessRecord {
    pub session_id: String,
    pub turn_id: String,
    pub cli_pid: i64,
    pub cli_pgid: i64,
    pub cli_start_time: Option<String>,
    pub cli_boot_id: Option<String>,
    pub unverified_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSessionCliProcessInput<'a> {
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub cli_pid: u32,
    pub cli_pgid: u32,
    pub cli_start_time: Option<&'a str>,
    pub cli_boot_id: Option<&'a str>,
}

pub fn ensure_no_unverified_cli_process_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    let blocked: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM session_cli_processes \
             WHERE session_id = ?1 AND unverified_at IS NOT NULL \
             LIMIT 1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    if blocked.is_some() {
        return Err(DbError::Conflict {
            code: PREVIOUS_CLI_UNVERIFIED_CODE,
            message: PREVIOUS_CLI_UNVERIFIED_MESSAGE.to_string(),
        });
    }
    Ok(())
}

pub fn is_session_stopping_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    match ensure_no_unverified_cli_process_on_conn(conn, session_id) {
        Ok(()) => Ok(false),
        Err(DbError::Conflict { .. }) => Ok(true),
        Err(err) => Err(err),
    }
}

pub fn ensure_no_unverified_cli_process_for_prefix_on_conn(
    conn: &Connection,
    session_id: &str,
    turn_id_prefix: &str,
) -> Result<(), DbError> {
    if turn_id_prefix.is_empty() {
        return Err(DbError::Conflict {
            code: PREVIOUS_CLI_UNVERIFIED_CODE,
            message: PREVIOUS_CLI_UNVERIFIED_MESSAGE.to_string(),
        });
    }
    let prefix = format!("{turn_id_prefix}:");
    let blocked: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM session_cli_processes \
             WHERE session_id = ?1 \
               AND substr(turn_id, 1, length(?2)) = ?2 \
             LIMIT 1",
            params![session_id, prefix],
            |r| r.get(0),
        )
        .optional()?;
    if blocked.is_some() {
        return Err(DbError::Conflict {
            code: PREVIOUS_CLI_UNVERIFIED_CODE,
            message: PREVIOUS_CLI_UNVERIFIED_MESSAGE.to_string(),
        });
    }
    Ok(())
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionCliProcessRecord> {
    Ok(SessionCliProcessRecord {
        session_id: row.get(0)?,
        turn_id: row.get(1)?,
        cli_pid: row.get(2)?,
        cli_pgid: row.get(3)?,
        cli_start_time: row.get(4)?,
        cli_boot_id: row.get(5)?,
        unverified_at: row.get(6)?,
    })
}

impl SessionsDb<'_> {
    pub fn record_session_cli_process(
        &self,
        input: &RecordSessionCliProcessInput<'_>,
    ) -> Result<(), DbError> {
        let sid = input.session_id.to_string();
        let tid = input.turn_id.to_string();
        let pid = i64::from(input.cli_pid);
        let pgid = i64::from(input.cli_pgid);
        let start_time = input.cli_start_time.map(ToString::to_string);
        let boot_id = input.cli_boot_id.map(ToString::to_string);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "INSERT INTO session_cli_processes \
                     (session_id, turn_id, cli_pid, cli_pgid, cli_start_time, cli_boot_id, unverified_at, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?7) \
                     ON CONFLICT(session_id, turn_id) DO UPDATE SET \
                       cli_pid = excluded.cli_pid, \
                       cli_pgid = excluded.cli_pgid, \
                       cli_start_time = excluded.cli_start_time, \
                       cli_boot_id = excluded.cli_boot_id, \
                       unverified_at = NULL, \
                       updated_at = excluded.updated_at \
                     WHERE session_cli_processes.unverified_at IS NULL",
                    params![sid, tid, pid, pgid, start_time, boot_id, now],
                )?;
                if changed == 0 {
                    return Err(DbError::Conflict {
                        code: PREVIOUS_CLI_UNVERIFIED_CODE,
                        message: PREVIOUS_CLI_UNVERIFIED_MESSAGE.to_string(),
                    });
                }
                Ok(())
            })
        })
    }

    pub fn clear_session_cli_process(
        &self,
        session_id: &str,
        turn_id: &str,
        cli_pid: Option<u32>,
    ) -> Result<usize, DbError> {
        let sid = session_id.to_string();
        let tid = turn_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let deleted = match cli_pid {
                    Some(pid) => tx.execute(
                        "DELETE FROM session_cli_processes \
                         WHERE session_id = ?1 AND turn_id = ?2 AND cli_pid = ?3",
                        params![sid, tid, i64::from(pid)],
                    )?,
                    None => tx.execute(
                        "DELETE FROM session_cli_processes \
                         WHERE session_id = ?1 AND turn_id = ?2",
                        params![sid, tid],
                    )?,
                };
                Ok(deleted)
            })
        })
    }

    pub fn is_session_stopping(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_session_stopping_on_conn(conn, session_id))
    }

    pub fn mark_session_cli_process_unverified(
        &self,
        session_id: &str,
        turn_id: &str,
        cli_pid: u32,
    ) -> Result<bool, DbError> {
        let sid = session_id.to_string();
        let tid = turn_id.to_string();
        let pid = i64::from(cli_pid);
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE session_cli_processes \
                     SET unverified_at = COALESCE(unverified_at, ?3), updated_at = ?3 \
                     WHERE session_id = ?1 AND turn_id = ?2 AND cli_pid = ?4",
                    params![sid, tid, now, pid],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn list_session_cli_processes(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<SessionCliProcessRecord>, DbError> {
        let sid = session_id.map(ToString::to_string);
        self.with_conn(|conn| {
            if let Some(sid) = sid {
                let mut stmt = conn.prepare(
                    "SELECT session_id, turn_id, cli_pid, cli_pgid, cli_start_time, cli_boot_id, \
                            unverified_at \
                     FROM session_cli_processes \
                     WHERE session_id = ?1 \
                     ORDER BY created_at ASC, turn_id ASC",
                )?;
                let rows = stmt
                    .query_map([sid], map_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            } else {
                let mut stmt = conn.prepare(
                    "SELECT session_id, turn_id, cli_pid, cli_pgid, cli_start_time, cli_boot_id, \
                            unverified_at \
                     FROM session_cli_processes \
                     ORDER BY created_at ASC, session_id ASC, turn_id ASC",
                )?;
                let rows = stmt
                    .query_map([], map_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            }
        })
    }
}
