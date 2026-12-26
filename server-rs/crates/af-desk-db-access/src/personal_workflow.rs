use af_desk_db_core::{DbError, DbHandle, ensure_bot_exec_host_local_ready_on_conn};
use rusqlite::{Connection, params};

use crate::personal_connections::{ReadPermit, ReadPrincipal};

#[derive(Clone, PartialEq, Eq)]
pub struct Attempt {
    pub(crate) workflow: String,
    run: String,
    generation: i64,
    boot: String,
}

impl Attempt {
    pub fn new(workflow: String, run: String, generation: i64, boot: String) -> Self {
        Self {
            workflow,
            run,
            generation,
            boot,
        }
    }

    pub fn workflow(&self) -> &str {
        &self.workflow
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    pub fn generation(&self) -> i64 {
        self.generation
    }

    pub fn boot(&self) -> &str {
        &self.boot
    }
}

pub fn workflow_changed_error() -> DbError {
    DbError::Conflict {
        code: "permission_changed",
        message: "Workflow or permission changed. Check the definition and start a new run.".into(),
    }
}

pub fn current(tx: &Connection, boot: &str) -> Result<(), DbError> {
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_workflow_server WHERE singleton=1 AND boot=?1)",
        [boot],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(workflow_changed_error());
    }
    Ok(())
}

pub fn check_attempt(
    tx: &Connection,
    a: &Attempt,
    p: &ReadPermit,
    who: &ReadPrincipal,
) -> Result<(), DbError> {
    current(tx, &a.boot)?;
    ensure_bot_exec_host_local_ready_on_conn(tx, &who.bot)?;
    let valid: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs r
         JOIN personal_workflow_attempts a ON a.run_id=r.workflow_run_id
         JOIN workflow_definitions d ON d.workflow_id=r.workflow_id AND d.bot_id=r.bot_id
         WHERE a.run_id=?1 AND a.boot=?2 AND a.connection_id=?3 AND a.permission_version=?4
         AND a.stop_epoch=?5 AND r.workflow_id=?6 AND r.bot_id=?7 AND r.state_seq=?8
         AND r.status='RUNNING' AND r.current_step_index=0 AND r.completed_steps=0
         AND d.enabled=1 AND r.definition_version=d.version AND r.definition_sha256=d.definition_sha256
         AND printf('local:%d:%s',d.version,d.definition_sha256)=?9)",
        params![
            a.run,
            a.boot,
            p.connection,
            p.version,
            p.stop_epoch,
            a.workflow,
            who.bot,
            a.generation,
            who.device
        ],
        |r| r.get(0),
    )?;
    if !valid {
        return Err(workflow_changed_error());
    }
    Ok(())
}

pub fn personal_workflow_available_on_handle(
    handle: &DbHandle,
    boot: &str,
) -> Result<bool, DbError> {
    handle.with_conn(|tx| {
        current(tx, boot)?;
        if af_desk_db_core::is_estop_on_conn(tx)? {
            return Ok(false);
        }
        Ok(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM personal_read_permissions p
             JOIN personal_connections c ON c.id=p.connection_id AND c.status='active'
             JOIN personal_assist_install_owner o ON o.singleton=1 AND o.account_id=c.owner AND o.binding_id=c.binding
             JOIN personal_oauth_sources s ON s.connector=c.connector AND s.owner=c.owner AND s.binding=c.binding
             JOIN workflow_definitions d ON d.bot_id=p.bot AND d.workflow_id=p.context_id AND d.enabled=1
             JOIN bots b ON b.bot_id=p.bot AND b.state='active' AND b.policy_epoch=p.policy_epoch AND b.binding_generation=p.binding_generation
             LEFT JOIN bot_exec_hosts h ON h.host_id=COALESCE(NULLIF(trim(b.exec_host_id),''),'local')
             WHERE ((h.kind='local' AND h.state='ready') OR
                (h.host_id IS NULL AND COALESCE(NULLIF(trim(b.exec_host_id),''),'local')='local'))
             AND p.context_kind='workflow' AND p.operation='mail.list' AND s.kind='gmail'
             AND p.device=printf('local:%d:%s',d.version,d.definition_sha256)
             AND NOT EXISTS(SELECT 1 FROM personal_oauth_suspended WHERE connection_id=c.id))",
            [],
            |r| r.get(0),
        )?)
    })
}
