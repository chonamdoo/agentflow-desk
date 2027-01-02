use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::SessionsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::{now_iso, with_write_tx};

pub const PREVIOUS_CLI_UNVERIFIED_CODE: &str = "previous_cli_unverified";
pub const PREVIOUS_CLI_UNVERIFIED_MESSAGE: &str = "Nara가 이전에 띄운 CLI가 아직 살아 있는지 확인하지 못해 새 턴을 막았습니다. 이전 CLI가 끝난 뒤 다시 시도해 주세요.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FamilyTie {
    Cli,
    Descendant,
    SameGroup,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliFamilyProcess {
    pub pid: u32,
    pub pgid: u32,
    pub start_time: String,
    pub name: String,
    pub tie: FamilyTie,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftProcess {
    pub pid: i64,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessGuide {
    BlockedTurn,
    StopLeft,
}

pub fn left_processes(rows: &[SessionCliProcessRecord]) -> Vec<LeftProcess> {
    let mut left: Vec<LeftProcess> = Vec::new();
    for row in rows {
        let mut add = |pid: i64, name: &str| {
            if !left.iter().any(|known| known.pid == pid) {
                left.push(LeftProcess {
                    pid,
                    name: name.to_string(),
                });
            }
        };
        if row.family.is_empty() {
            add(row.cli_pid, "cli");
        }
        for process in &row.family {
            add(i64::from(process.pid), &process.name);
        }
    }
    left
}

pub fn left_process_guide(kind: ProcessGuide, left: &[LeftProcess]) -> String {
    let opening = match kind {
        ProcessGuide::BlockedTurn => PREVIOUS_CLI_UNVERIFIED_MESSAGE,
        ProcessGuide::StopLeft => "아직 끝나지 않은 프로세스가 있어 멈췄다고 확인하지 못했습니다.",
    };
    if left.is_empty() {
        return opening.to_string();
    }
    let shown = left
        .iter()
        .map(|process| format!("PID {}({})", process.pid, process.name))
        .collect::<Vec<_>>()
        .join(", ");
    let pids = left
        .iter()
        .map(|process| process.pid.to_string())
        .collect::<Vec<_>>();
    format!(
        "{opening} 남은 프로세스: {shown}. 터미널에서 `ps -p {}`로 같은 프로그램인지 본 뒤 `kill {spaced}`로 끝내 주세요. 그래도 남으면 `kill -9 {spaced}`를 실행하고 다시 확인해 주세요.",
        pids.join(","),
        spaced = pids.join(" "),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCliProcessRecord {
    pub session_id: String,
    pub turn_id: String,
    pub cli_pid: i64,
    pub cli_pgid: i64,
    pub cli_start_time: Option<String>,
    pub cli_boot_id: Option<String>,
    pub unverified_at: Option<String>,
    pub family: Vec<CliFamilyProcess>,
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

const ROW_COLUMNS: &str = "p.session_id, p.turn_id, p.cli_pid, p.cli_pgid, p.cli_start_time, \
                           p.cli_boot_id, p.unverified_at, p.family";

fn blocked_by(rows: &[SessionCliProcessRecord]) -> Result<(), DbError> {
    if rows.is_empty() {
        return Ok(());
    }
    Err(DbError::Conflict {
        code: PREVIOUS_CLI_UNVERIFIED_CODE,
        message: left_process_guide(ProcessGuide::BlockedTurn, &left_processes(rows)),
    })
}

fn select_rows(
    conn: &Connection,
    condition: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<SessionCliProcessRecord>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {ROW_COLUMNS} FROM session_cli_processes p WHERE {condition} \
         ORDER BY p.created_at ASC, p.session_id ASC, p.turn_id ASC"
    ))?;
    Ok(stmt
        .query_map(args, map_row)?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn ensure_no_unverified_cli_process_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<(), DbError> {
    blocked_by(&select_rows(
        conn,
        "p.session_id = ?1 AND p.unverified_at IS NOT NULL",
        [session_id],
    )?)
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
    blocked_by(&select_rows(
        conn,
        "p.session_id = ?1 AND substr(p.turn_id, 1, length(?2)) = ?2",
        params![session_id, prefix],
    )?)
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
        family: serde_json::from_str(&row.get::<_, String>(7)?).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(err))
        })?,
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
                       family = '[]', \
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

    pub fn list_stopping_cli_processes(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionCliProcessRecord>, DbError> {
        self.with_conn(|conn| {
            select_rows(
                conn,
                "p.session_id = ?1 AND (p.unverified_at IS NOT NULL OR EXISTS \
                 (SELECT 1 FROM turns t WHERE t.id = p.turn_id \
                  AND t.status IN ('interrupted', 'failed', 'completed')))",
                [session_id],
            )
        })
    }

    pub fn save_session_cli_family(
        &self,
        session_id: &str,
        turn_id: &str,
        cli_pid: i64,
        family: &[CliFamilyProcess],
    ) -> Result<(), DbError> {
        let family = serde_json::to_string(family)?;
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE session_cli_processes SET family = ?4, updated_at = ?5 \
                 WHERE session_id = ?1 AND turn_id = ?2 AND cli_pid = ?3 AND family <> ?4",
                params![session_id, turn_id, cli_pid, family, now_iso()],
            )?;
            Ok(())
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
        self.with_conn(|conn| match session_id {
            Some(sid) => select_rows(conn, "p.session_id = ?1", [sid]),
            None => select_rows(conn, "1 = 1", []),
        })
    }
}
