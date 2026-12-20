use super::*;
use crate::personal_connections::{ReadContext, ReadPermit, ReadPrincipal, read_permit};

#[derive(Clone)]
pub struct WorkflowServer(pub(crate) String);

impl WorkflowServer {
    pub fn boot_id(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Attempt {
    pub(crate) workflow: String,
    run: String,
    generation: i64,
    boot: String,
}

fn changed() -> DbError {
    cf(
        "permission_changed",
        "Workflow or permission changed. Check the definition and start a new run.".into(),
    )
}

pub fn device(def: &Value) -> String {
    format!("local:{}:{}", def["version"], jstr(def, "definitionSha256"))
}

pub(super) fn invalidate_definition(
    tx: &Connection,
    bot: &str,
    wf: &str,
    sha: Option<&str>,
) -> Result<(), DbError> {
    tx.execute(
        "DELETE FROM personal_read_permissions WHERE bot=?1 AND context_kind='workflow'
        AND context_id=?2 AND device GLOB 'local:*' AND (?3 IS NULL OR device NOT GLOB 'local:*:'||?3)",
        params![bot, wf, sha],
    )?;
    Ok(())
}

pub(crate) fn current(tx: &Connection, boot: &str) -> Result<(), DbError> {
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_workflow_server WHERE singleton=1 AND boot=?1)",
        [boot],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(changed());
    }
    Ok(())
}

pub(crate) fn check_attempt(
    tx: &Connection,
    a: &Attempt,
    p: &ReadPermit,
    who: &ReadPrincipal,
) -> Result<(), DbError> {
    current(tx, &a.boot)?;
    crate::read_bots::ensure_bot_exec_host_local_ready_on_conn(tx, &who.bot)?;
    let valid: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs r
         JOIN personal_workflow_attempts a ON a.run_id=r.workflow_run_id
         JOIN workflow_definitions d ON d.workflow_id=r.workflow_id AND d.bot_id=r.bot_id
         WHERE a.run_id=?1 AND a.boot=?2 AND a.connection_id=?3 AND a.permission_version=?4
         AND a.stop_epoch=?5 AND r.workflow_id=?6 AND r.bot_id=?7 AND r.state_seq=?8
         AND r.status='RUNNING' AND r.current_step_index=0 AND r.completed_steps=0
         AND d.enabled=1 AND r.definition_version=d.version AND r.definition_sha256=d.definition_sha256
         AND printf('local:%d:%s',d.version,d.definition_sha256)=?9)",
        params![a.run, a.boot, p.connection, p.version, p.stop_epoch, a.workflow, who.bot, a.generation, who.device],
        |r| r.get(0),
    )?;
    if !valid {
        return Err(changed());
    }
    Ok(())
}

impl DeskDb {
    pub fn start_personal_workflow_server(&self) -> Result<WorkflowServer, DbError> {
        self.with_write_tx(|tx| {
            let boot = new_uuid();
            tx.execute(
                "INSERT INTO personal_workflow_server(singleton,boot) VALUES(1,?1)
                ON CONFLICT(singleton) DO UPDATE SET boot=excluded.boot",
                [&boot],
            )?;
            tx.execute(
                "UPDATE workflow_runs SET status='PENDING', state_seq=state_seq+1, updated_at=?1
                    WHERE status='RUNNING' AND workflow_run_id IN (SELECT run_id FROM personal_workflow_attempts)",
                [now_millis()],
            )?;
            crate::personal_connections::actions::recover_personal_actions_on_boot_on_tx(tx, &boot)?;
            Ok(WorkflowServer(boot))
        })
    }

    pub fn personal_workflow_available(&self, server: &WorkflowServer) -> Result<bool, DbError> {
        self.with_conn(|tx| {
            current(tx, &server.0)?;
            if crate::write_bots::is_estop_on_conn(tx)? {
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

    pub fn begin_personal_workflow(
        &self,
        server: &WorkflowServer,
        id: &str,
        mut who: ReadPrincipal,
        run: Option<&str>,
    ) -> Result<ReadPrincipal, DbError> {
        let ReadContext::Workflow(wf) = who.context.clone() else {
            return Err(changed());
        };
        let rid = match run {
            Some(v) => valid_id(v, "workflowRunId", 128, true)?,
            None => format!("wfr_{}", &new_uuid().replace('-', "")[..12]),
        };
        self.with_write_tx(|tx| {
            current(tx, &server.0)?;
            crate::read_bots::ensure_bot_exec_host_local_ready_on_conn(tx,&who.bot)?;
            let p = read_permit(tx, id, &who, "mail.list", None)?;
            let def = get_def_json(tx, &who.bot, &wf)?;
            if device(&def) != who.device || def["enabled"] != true || def["definition"]["steps"][0]["connectorId"] != id {
                return Err(changed());
            }
            let now = now_millis();
            let ep = effective_policy_epoch(tx, bot_info(tx, &who.bot)?.1)?;
            let ver = def["version"].as_i64().ok_or_else(changed)?;
            let sha = jstr(&def, "definitionSha256");
            let generation = if has_row(tx, "workflow_runs", "workflow_run_id", &rid)? {
                let (run, state) = RunState::load(tx, &rid)?;
                if run["status"] != "PENDING" {
                    return Err(cf("workflow_run_exists","This run is active or has ended. Start a new run.".into()));
                }
                if state.bot_id != who.bot
                    || state.wf_id != wf
                    || state.policy_epoch != ep
                    || run["definitionVersion"] != ver
                    || run["definitionSha256"] != sha
                    || state.comp != 0
                    || state.cur != 0
                {
                    return Err(changed());
                }
                if tx.execute(
                    "UPDATE personal_workflow_attempts SET boot=?1 WHERE run_id=?2 AND boot<>?1
                    AND connection_id=?3 AND permission_version=?4 AND stop_epoch=?5",
                    params![server.0, rid, id, p.version, p.stop_epoch],
                )? != 1
                {
                    return Err(changed());
                }
                state.save(tx, "RUNNING", 0, 0, now)?;
                state.seq + 1
            } else {
                tx.execute(
                    "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,
                    step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at)
                    VALUES (?1,?2,?3,?4,?5,'RUNNING',2,0,0,0,'{}',?6,1,1,?7,?8,?8)",
                    params![rid, wf, ver, sha, who.bot, sha256_lower_hex(b"{}"), ep, now],
                )?;
                tx.execute(
                    "INSERT INTO personal_workflow_attempts(run_id,boot,connection_id,permission_version,stop_epoch)
                    VALUES(?1,?2,?3,?4,?5)",
                    params![rid, server.0, id, p.version, p.stop_epoch],
                )?;
                append_event_on_conn(tx, None, "workflow.run.created", &json!({"workflowRunId":rid,"botId":who.bot,"workflowId":wf,"status":"RUNNING"}))?;
                0
            };
            who.context = ReadContext::Attempt(Attempt {
                workflow: wf,
                run: rid,
                generation,
                boot: server.0.clone(),
            });
            Ok(who)
        })
    }

    pub fn finish_personal_workflow(
        &self,
        id: &str,
        who: &ReadPrincipal,
        counts: Option<(usize, usize)>,
    ) -> Result<Value, DbError> {
        let ReadContext::Attempt(a) = &who.context else {
            return Err(changed());
        };
        self.with_write_tx(|tx| {
            current(tx, &a.boot)?;
            let (run, state) = RunState::load(tx, &a.run)?;
            if state.seq != a.generation || run["status"] != "RUNNING" || state.cur != 0 || state.comp != 0 {
                return Err(changed());
            }
            let now = now_millis();
            let Some((read, filtered)) = counts else {
                state.save(tx, "FAILED", 0, 0, now)?;
                append_event_on_conn(tx,None,"workflow.run.failed",&json!({"workflowRunId":a.run,"workflowId":a.workflow,"botId":state.bot_id,"status":"FAILED"}))?;
                return Ok(Value::Null);
            };
            read_permit(tx, id, who, "mail.list", None)?;
            for (i, (kind, count)) in [("connector_read", read), ("tabular_query", filtered)].into_iter().enumerate() {
                state.rec(tx, i, kind, "succeeded", &json!({"count":count,"untrusted":true}), (0, now, now))?;
            }
            state.save(tx, "SUCCEEDED", 2, 2, now)?;
            append_event_on_conn(tx,None,"workflow.run.completed",&json!({"workflowRunId":a.run,"workflowId":a.workflow,"botId":state.bot_id,"status":"SUCCEEDED"}))?;
            let result = RunState::load(tx, &a.run)?.0;
            Ok(json!({"workflowRun":result,"outcome":{"run":result,"totalLlmCalls":0,"readCount":read,"filteredCount":filtered,"untrusted":true}}))
        })
    }
}
