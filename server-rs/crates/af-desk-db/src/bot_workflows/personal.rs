use super::*;
use crate::personal_connections::{ReadContext, ReadPrincipal, read_permit};

pub use af_desk_db_access::personal_workflow::Attempt;
pub(crate) use af_desk_db_access::personal_workflow::{current, workflow_changed_error as changed};

#[derive(Clone)]
pub struct WorkflowServer(pub(crate) String);

impl WorkflowServer {
    pub fn boot_id(&self) -> &str {
        &self.0
    }
}

pub fn device(def: &Value) -> String {
    format!("local:{}:{}", def["version"], jstr(def, "definitionSha256"))
}

pub(crate) fn invalidate_definition(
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
        af_desk_db_access::personal_workflow::personal_workflow_available_on_handle(
            &self.handle,
            server.boot_id(),
        )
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
                    params![server.0, rid, id, p.permission_version(), p.stop_epoch()],
                )? != 1
                {
                    return Err(changed());
                }
                state.save(tx, "RUNNING", 0, 0, now)?;
                state.seq + 1
            } else {
                let raw_def_json: String = tx.query_row(
                    "SELECT definition_json FROM workflow_definitions WHERE workflow_id=?1 AND bot_id=?2 LIMIT 1",
                    params![wf, who.bot],
                    |r| r.get(0),
                )?;
                let _ = record_workflow_definition_version_on_conn(
                    tx,
                    &wf,
                    &who.bot,
                    ver,
                    sha,
                    &def["definition"],
                    &raw_def_json,
                    now,
                )?;
                let run_number = next_workflow_run_number_on_conn(tx, &wf)?;
                tx.execute(
                    "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,
                    step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at,run_number)
                    VALUES (?1,?2,?3,?4,?5,'RUNNING',2,0,0,0,'{}',?6,1,1,?7,?8,?8,?9)",
                    params![rid, wf, ver, sha, who.bot, sha256_lower_hex(b"{}"), ep, now, run_number],
                )?;
                tx.execute(
                    "INSERT INTO personal_workflow_attempts(run_id,boot,connection_id,permission_version,stop_epoch)
                    VALUES(?1,?2,?3,?4,?5)",
                    params![rid, server.0, id, p.permission_version(), p.stop_epoch()],
                )?;
                append_event_on_conn(tx, None, "workflow.run.created", &json!({"workflowRunId":rid,"botId":who.bot,"workflowId":wf,"status":"RUNNING"}))?;
                0
            };
            who.context = ReadContext::Attempt(Attempt::new(
                wf,
                rid,
                generation,
                server.0.clone(),
            ));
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
            current(tx, a.boot())?;
            let (run, state) = RunState::load(tx, a.run())?;
            if state.seq != a.generation() || run["status"] != "RUNNING" || state.cur != 0 || state.comp != 0 {
                return Err(changed());
            }
            let now = now_millis();
            let Some((read, filtered)) = counts else {
                state.save(tx, "FAILED", 0, 0, now)?;
                append_event_on_conn(tx,None,"workflow.run.failed",&json!({"workflowRunId":a.run(),"workflowId":a.workflow(),"botId":state.bot_id,"status":"FAILED"}))?;
                return Ok(Value::Null);
            };
            read_permit(tx, id, who, "mail.list", None)?;
            for (i, (kind, count)) in [("connector_read", read), ("tabular_query", filtered)].into_iter().enumerate() {
                let step_input_sha = compute_handoff_input_sha256(&json!({
                    "workflowId": a.workflow(),
                    "connectionId": id,
                    "stepIndex": i,
                    "kind": kind,
                    "state": state.state,
                }));
                state.rec(tx, i, kind, "succeeded", &step_input_sha, &json!({"count":count,"untrusted":true}), (0, now, now))?;
            }
            state.save(tx, "SUCCEEDED", 2, 2, now)?;
            append_event_on_conn(tx,None,"workflow.run.completed",&json!({"workflowRunId":a.run(),"workflowId":a.workflow(),"botId":state.bot_id,"status":"SUCCEEDED"}))?;
            let result = RunState::load(tx, a.run())?.0;
            Ok(json!({"workflowRun":result,"outcome":{"run":result,"totalLlmCalls":0,"readCount":read,"filteredCount":filtered,"untrusted":true}}))
        })
    }
}
