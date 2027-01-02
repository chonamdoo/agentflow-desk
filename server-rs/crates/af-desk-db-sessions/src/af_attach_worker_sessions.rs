use rusqlite::{OptionalExtension, params};

use crate::SessionsDb;
use af_desk_db_core::DbError;
use af_desk_db_core::{now_iso, with_write_tx};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachWorkerState {
    Running,
    Ended,
}

impl AttachWorkerState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ended => "ended",
        }
    }

    fn from_db(raw: &str) -> Option<Self> {
        match raw {
            "running" => Some(Self::Running),
            "ended" => Some(Self::Ended),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachWorkerSupervisor {
    pub pid: i64,
    pub pgid: i64,
    pub start_time: Option<String>,
    pub boot_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachWorkerSession {
    pub worker: AttachWorkerStart,
    pub state: AttachWorkerState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachWorkerStart {
    pub run_id: String,
    pub owner_session_id: String,
    pub provider: String,
    pub supervisor: AttachWorkerSupervisor,
}

impl SessionsDb<'_> {
    pub fn record_attach_worker_running(&self, start: &AttachWorkerStart) -> Result<(), DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO af_attach_worker_sessions \
                     (run_id, owner_session_id, provider, state, supervisor_pid, supervisor_pgid, \
                      supervisor_start_time, supervisor_boot_id, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9) \
                     ON CONFLICT(run_id, owner_session_id) DO NOTHING",
                    params![
                        start.run_id,
                        start.owner_session_id,
                        start.provider,
                        AttachWorkerState::Running.as_str(),
                        start.supervisor.pid,
                        start.supervisor.pgid,
                        start.supervisor.start_time,
                        start.supervisor.boot_id,
                        now,
                    ],
                )?;
                Ok(())
            })
        })
    }

    pub fn mark_attach_worker_ended(&self, worker: &AttachWorkerStart) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "INSERT INTO af_attach_worker_sessions \
                     (run_id, owner_session_id, provider, state, supervisor_pid, supervisor_pgid, \
                      supervisor_start_time, supervisor_boot_id, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9) \
                     ON CONFLICT(run_id, owner_session_id) DO UPDATE \
                     SET state = excluded.state, updated_at = excluded.updated_at \
                     WHERE supervisor_pid = excluded.supervisor_pid",
                    params![
                        worker.run_id,
                        worker.owner_session_id,
                        worker.provider,
                        AttachWorkerState::Ended.as_str(),
                        worker.supervisor.pid,
                        worker.supervisor.pgid,
                        worker.supervisor.start_time,
                        worker.supervisor.boot_id,
                        now,
                    ],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn attach_worker_session(
        &self,
        run_id: &str,
        owner_session_id: &str,
    ) -> Result<Option<AttachWorkerSession>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT provider, state, supervisor_pid, supervisor_pgid, \
                            supervisor_start_time, supervisor_boot_id \
                     FROM af_attach_worker_sessions \
                     WHERE run_id = ?1 AND owner_session_id = ?2",
                    params![run_id, owner_session_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            AttachWorkerSupervisor {
                                pid: row.get(2)?,
                                pgid: row.get(3)?,
                                start_time: row.get(4)?,
                                boot_id: row.get(5)?,
                            },
                        ))
                    },
                )
                .optional()?;
            Ok(row.and_then(|(provider, state, supervisor)| {
                Some(AttachWorkerSession {
                    worker: AttachWorkerStart {
                        run_id: run_id.to_string(),
                        owner_session_id: owner_session_id.to_string(),
                        provider,
                        supervisor,
                    },
                    state: AttachWorkerState::from_db(&state)?,
                })
            }))
        })
    }
}
