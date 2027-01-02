use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};

use super::attempts::task_attempts_on_conn;
use super::{
    PmWorkTask, WorkSessionNotes, attach_session_facts, list_on_conn, work_session_notes_on_conn,
};
use crate::SessionsDb;
use crate::session_read::get_session_on_conn;
use crate::session_team::{SessionTeam, TeamScope, session_team_on_conn};
use af_desk_db_core::models::SessionRecord;
use af_desk_db_core::{DbError, estop_epoch_on_conn, is_estop_on_conn};

#[derive(Debug, Clone)]
pub struct WorkSessionFacts {
    pub provider: String,
    pub is_visible: bool,
    pub notes: WorkSessionNotes,
    pub team: SessionTeam,
    pub waits_for_team_slot: bool,
}

#[derive(Debug, Clone)]
pub struct EarlierAttempt {
    pub latest_task_id: String,
    pub task: PmWorkTask,
}

#[derive(Debug, Clone)]
pub struct WorkFacts {
    pub tasks: Vec<PmWorkTask>,
    pub earlier: Vec<EarlierAttempt>,
    pub sessions: HashMap<String, WorkSessionFacts>,
    pub estop: bool,
    pub estop_epoch: i64,
}

#[derive(Debug, Clone)]
pub struct AgentFacts {
    pub session: SessionRecord,
    pub team: SessionTeam,
    pub work: Option<WorkFacts>,
}

fn work_session_facts(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<WorkSessionFacts>, DbError> {
    let found: Option<(String, bool)> = conn
        .query_row(
            "SELECT provider, archived_at IS NULL FROM sessions \
             WHERE id = ?1 AND deleted_at IS NULL",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((provider, is_visible)) = found else {
        return Ok(None);
    };
    Ok(Some(WorkSessionFacts {
        provider,
        is_visible,
        notes: work_session_notes_on_conn(conn, session_id)?,
        team: session_team_on_conn(conn, session_id, TeamScope::AllTurns)?,
        waits_for_team_slot: false,
    }))
}

fn work_facts(conn: &Connection, parent_session_id: &str) -> Result<WorkFacts, DbError> {
    let tasks = list_on_conn(conn, parent_session_id)?;
    let mut earlier = Vec::new();
    for latest in &tasks {
        for mut task in task_attempts_on_conn(conn, latest)? {
            if task.slice.slice_id != latest.slice.slice_id {
                attach_session_facts(conn, &mut task)?;
                earlier.push(EarlierAttempt {
                    latest_task_id: latest.slice.slice_id.clone(),
                    task,
                });
            }
        }
    }
    let mut sessions = HashMap::new();
    let attempts = tasks.iter().chain(earlier.iter().map(|prior| &prior.task));
    for session_id in attempts.filter_map(|task| task.session_id.as_deref()) {
        if let Some(facts) = work_session_facts(conn, session_id)? {
            sessions.insert(session_id.to_string(), facts);
        }
    }
    Ok(WorkFacts {
        tasks,
        earlier,
        sessions,
        estop: is_estop_on_conn(conn)?,
        estop_epoch: estop_epoch_on_conn(conn)?,
    })
}

impl SessionsDb<'_> {
    pub fn read_agent_facts(
        &self,
        session_id: &str,
        holds_work: impl FnOnce(&SessionRecord) -> bool,
        waits: impl Fn(&Connection, &str) -> Result<bool, DbError>,
    ) -> Result<AgentFacts, DbError> {
        self.with_read_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let session = get_session_on_conn(&tx, session_id)?;
            let work = if holds_work(&session) {
                let mut work = work_facts(&tx, session_id)?;
                for task in work.tasks.iter().filter(|task| !task.is_accepted()) {
                    if let Some(id) = task.session_id.as_deref()
                        && let Some(session) = work.sessions.get_mut(id)
                    {
                        session.waits_for_team_slot = waits(&tx, id)?;
                    }
                }
                Some(work)
            } else {
                None
            };
            Ok(AgentFacts {
                team: session_team_on_conn(&tx, session_id, TeamScope::AllTurns)?,
                session,
                work,
            })
        })
    }
}
