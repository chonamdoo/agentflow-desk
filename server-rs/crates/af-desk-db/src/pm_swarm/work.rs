pub use af_desk_db_sessions::pm_swarm::work::*;
#[path = "attempts.rs"]
pub mod attempts;
use super::{PmSwarmPlan, PmSwarmSlice};
use crate::migrate::DeskDb;
use crate::write_sessions::TeamCommandSource;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
use std::collections::HashSet;

impl DeskDb {
    pub fn create_pm_work_plan(
        &self,
        input: &PmWorkPlanInput<'_>,
    ) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle).create_pm_work_plan(input, super::validate_pinned_provider)
    }

    pub fn create_pm_team_command_task(
        &self,
        input: &PmWorkPlanInput<'_>,
        auto_approve: bool,
        role_guard: Option<&super::RoleTurnGuard>,
        request_body: &serde_json::Value,
        source: TeamCommandSource<'_>,
    ) -> Result<(Option<PmWorkTask>, serde_json::Value), DbError> {
        let verbatim_prompt = crate::write_sessions::extract_message_text(request_body);
        let client_message_id = crate::write_sessions::extract_client_message_id(request_body)?;
        let sid = input.parent_session_id;
        SessionsDb(&self.handle).create_pm_team_command_task(
            input,
            auto_approve,
            super::validate_pinned_provider,
            |tx| {
                let Some(cid) = client_message_id.as_deref() else {
                    return Ok(None);
                };
                let Some(existing) =
                    crate::write_sessions::find_turn_by_client_message_id_on_conn(tx, sid, cid)?
                else {
                    return Ok(None);
                };
                crate::conversation_recall::check_client_message_idempotency(
                    &existing.data_raw,
                    &verbatim_prompt,
                    request_body,
                )?;
                let parsed: serde_json::Value =
                    serde_json::from_str(&existing.data_raw)?;
                let task_id = parsed
                    .get("teamCommandTaskId")
                    .and_then(serde_json::Value::as_str);
                let mut val = serde_json::json!({
                    "sessionId": sid,
                    "threadId": existing.thread_id,
                    "turnId": existing.turn_id,
                    "itemId": existing.item_id,
                    "status": existing.status,
                    "duplicate": true,
                    "pmModelCalls": 0,
                });
                if let Some(tid) = task_id {
                    val["taskId"] = serde_json::Value::String(tid.to_string());
                    val["teamCommand"] = serde_json::Value::Bool(true);
                }
                Ok(Some(val))
            },
            |tx, task| {
                af_desk_db_sessions::worktree_claims::ensure_session_worktree_available_on_conn(tx, sid)?;
                crate::session_cli_processes::ensure_no_unverified_cli_process_on_conn(tx, sid)?;
                super::guard_role_turn_on_conn(tx, sid, "pm", role_guard)?;
                let session = af_desk_db_sessions::session_read::get_session_on_conn(tx, sid)?;
                let sender_device = match &source {
                    TeamCommandSource::Initial(initial) => {
                        initial.check(tx, sid)?;
                        None
                    }
                    TeamCommandSource::Message(sender) => *sender,
                };
                let thread_id = session.root_thread_id.as_deref().unwrap_or(sid);
                let turn_id = crate::write::new_uuid();
                let item_id = crate::write::new_uuid();
                let now = af_desk_db_core::now_iso();
                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM items WHERE session_id = ?1",
                    [sid],
                    |r| r.get(0),
                )?;
                let (device_id, device_name) = match sender_device {
                    Some(dev) => (Some(dev.device_id.as_str()), dev.device_name.as_deref()),
                    None => (None, None),
                };
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind, sender_device_id, sender_device_name) \
                     VALUES (?1, ?2, ?3, 'completed', ?4, ?4, 'pm_team_command', ?5, ?6)",
                    rusqlite::params![sid, turn_id, thread_id, now, device_id, device_name],
                )?;
                let mut item_json = serde_json::json!({
                    "id": item_id,
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "kind": "user_message",
                    "status": "completed",
                    "input": { "text": verbatim_prompt, "origin": "owner" },
                    "teamCommandTaskId": task.slice.slice_id,
                });
                if let Some(cid) = client_message_id.as_deref() {
                    item_json["clientMessageId"] = serde_json::Value::String(cid.to_string());
                }
                tx.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'user_message', 'completed', ?6, ?7, ?7)",
                    rusqlite::params![
                        sid,
                        item_id,
                        thread_id,
                        turn_id,
                        next_pos,
                        serde_json::to_string(&item_json)?,
                        now
                    ],
                )?;
                crate::write_sessions::upsert_item_search_on_conn(
                    tx,
                    sid,
                    &item_id,
                    "user_message",
                    &item_json,
                )?;
                tx.execute(
                    "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
                    rusqlite::params![sid, now],
                )?;
                crate::write::append_event_on_conn(
                    tx, Some(sid), "agent.item.completed",
                    &serde_json::json!({
                        "type":"item.completed", "sessionId":sid, "threadId":thread_id,
                        "turnId":turn_id, "itemId":item_id, "bodyOmitted":true
                    }),
                )?;
                let updated = af_desk_db_sessions::session_read::get_session_on_conn(tx, sid)?;
                let seq = crate::write::append_event_on_conn(
                    tx, Some(sid), "session.updated",
                    &serde_json::json!({"session":crate::models::serialize_session_record_value(&updated)?}),
                )?;
                let seq = match &source {
                    TeamCommandSource::Initial(initial) => initial.finish(tx, &updated, request_body, seq)?,
                    TeamCommandSource::Message(_) => seq,
                };
                Ok(serde_json::json!({
                    "seq":seq,
                    "sessionId": sid,
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "itemId": item_id,
                    "status": "completed",
                    "taskId": task.slice.slice_id,
                    "planId": task.slice.plan_id,
                    "approved": auto_approve,
                    "teamCommand": true,
                    "pmModelCalls": 0,
                }))
            },
        )
    }

    pub fn revise_pm_work_plan(
        &self,
        input: &PmWorkPlanInput<'_>,
        expected_plan_sha: Option<&str>,
    ) -> Result<(PmSwarmPlan, Vec<PmSwarmSlice>), DbError> {
        SessionsDb(&self.handle).revise_pm_work_plan(
            input,
            expected_plan_sha,
            super::validate_pinned_provider,
        )
    }

    pub fn pm_work_task_ids(
        &self,
        parent: &str,
        task_id: Option<&str>,
    ) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).pm_work_task_ids(parent, task_id)
    }

    pub fn list_pm_work_tasks(&self, parent_session_id: &str) -> Result<Vec<PmWorkTask>, DbError> {
        SessionsDb(&self.handle).list_pm_work_tasks(parent_session_id)
    }

    pub fn read_agent_facts(
        &self,
        session_id: &str,
        holds_work: impl FnOnce(&crate::models::SessionRecord) -> bool,
    ) -> Result<agent_facts::AgentFacts, DbError> {
        SessionsDb(&self.handle).read_agent_facts(session_id, holds_work, |tx, id| {
            self.waits_for_team_slot_on_conn(tx, id)
        })
    }

    pub fn pm_work_session_notes(&self, session_id: &str) -> Result<WorkSessionNotes, DbError> {
        SessionsDb(&self.handle).pm_work_session_notes(session_id)
    }

    pub fn latest_pm_work_skill_telemetry(
        &self,
        parent_session_id: &str,
        project_id: &str,
        task_id: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Option<serde_json::Value>, DbError> {
        SessionsDb(&self.handle).latest_pm_work_skill_telemetry(
            parent_session_id,
            project_id,
            task_id,
            session_id,
            turn_id,
        )
    }

    pub fn pm_answer_summary(&self, session_id: &str) -> Result<PmAnswerSummary, DbError> {
        SessionsDb(&self.handle).pm_answer_summary(session_id)
    }

    pub fn list_pm_work_send_channels(&self) -> Result<Vec<WorkSendChannel>, DbError> {
        SessionsDb(&self.handle).list_pm_work_send_channels()
    }

    pub fn list_pm_work_parents(&self) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).list_pm_work_parents()
    }

    pub fn pause_spent_pm_teams(&self, parent_session_id: &str) -> Result<usize, DbError> {
        SessionsDb(&self.handle).pause_spent_pm_teams(parent_session_id)
    }

    pub fn pm_work_plan_parent(&self, plan_id: &str) -> Result<Option<String>, DbError> {
        SessionsDb(&self.handle).pm_work_plan_parent(plan_id)
    }

    pub fn pm_work_parent_for_run(
        &self,
        project_id: &str,
        run_id: &str,
        origin: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<Option<PmWorkParentTarget>, DbError> {
        SessionsDb(&self.handle).pm_work_parent_for_run(project_id, run_id, origin, request_id)
    }

    pub fn list_archived_parent_run_failed(
        &self,
        board_json: Option<&serde_json::Value>,
    ) -> Result<Vec<PmWorkRunFailedItem>, DbError> {
        SessionsDb(&self.handle).list_archived_parent_run_failed(board_json)
    }

    pub fn set_pm_work_failure_seen(
        &self,
        targets: &[WorkRunFailedTarget],
        dismiss: bool,
        allowed_project_ids: Option<&[String]>,
        board_json: Option<&serde_json::Value>,
    ) -> Result<(usize, Vec<String>), DbError> {
        SessionsDb(&self.handle).set_pm_work_failure_seen(
            targets,
            dismiss,
            allowed_project_ids,
            board_json,
        )
    }

    pub fn accepted_pm_work_slices(&self, plan_id: &str) -> Result<HashSet<String>, DbError> {
        SessionsDb(&self.handle).accepted_pm_work_slices(plan_id)
    }

    pub fn get_pm_work_task(&self, task_id: &str) -> Result<Option<PmWorkTask>, DbError> {
        SessionsDb(&self.handle).get_pm_work_task(task_id)
    }

    pub fn pm_work_task_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<PmWorkTask>, DbError> {
        SessionsDb(&self.handle).pm_work_task_for_session(session_id)
    }

    pub fn has_pm_work_request_for_turn(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).has_pm_work_request_for_turn(session_id, turn_id)
    }

    pub fn is_open_approved_pm_work_session(&self, session_id: &str) -> Result<bool, DbError> {
        SessionsDb(&self.handle).is_open_approved_pm_work_session(session_id)
    }

    pub fn note_pm_slice_start_failure(
        &self,
        slice_id: &str,
        code: &str,
        detail: &str,
    ) -> Result<(), DbError> {
        SessionsDb(&self.handle).note_pm_slice_start_failure(slice_id, code, detail)
    }

    pub fn refuse_pm_slice_start(
        &self,
        slice_id: &str,
        code: &str,
        detail: &str,
        reach: RefusalReach,
    ) -> Result<(), DbError> {
        SessionsDb(&self.handle).refuse_pm_slice_start(slice_id, code, detail, reach)
    }

    pub fn claim_pm_work_run(
        &self,
        task_id: &str,
        done_checks: &[String],
    ) -> Result<PmSwarmSlice, DbError> {
        SessionsDb(&self.handle).claim_pm_work_run(task_id, done_checks)
    }

    pub fn start_pm_work_session(
        &self,
        task_id: &str,
        done_checks: &[String],
        first_message: &str,
    ) -> Result<PmWorkTask, DbError> {
        SessionsDb(&self.handle).start_pm_work_session(
            task_id,
            done_checks,
            first_message,
            crate::write_sessions::create_session_on_conn_with_data_dir,
        )
    }

    pub fn finish_pm_work_message(&self, task_id: &str, key: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).finish_pm_work_message(task_id, key)
    }

    pub fn fail_pm_work_message(&self, task_id: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).fail_pm_work_message(task_id)
    }

    pub fn open_pm_work_request(
        &self,
        session_id: &str,
        input: &NewWorkRequest,
    ) -> Result<WorkRequest, DbError> {
        SessionsDb(&self.handle).open_pm_work_request(
            session_id,
            input,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn open_pm_work_request_with_token_hash(
        &self,
        session_id: &str,
        token_hash: &str,
        input: &NewWorkRequest,
    ) -> Result<WorkRequest, DbError> {
        SessionsDb(&self.handle).open_pm_work_request_with_token_hash(
            session_id,
            token_hash,
            input,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn begin_pm_work_send(&self, task_id: &str) -> Result<Option<WorkRequest>, DbError> {
        SessionsDb(&self.handle).begin_pm_work_send(task_id, crate::read::get_inbox_item_on_conn)
    }

    pub fn finish_pm_work_send(
        &self,
        task_id: &str,
        outcome: &WorkSendOutcome,
    ) -> Result<(), DbError> {
        SessionsDb(&self.handle).finish_pm_work_send(
            task_id,
            outcome,
            crate::read::get_inbox_item_on_conn,
        )
    }

    pub fn pause_pm_work_task(&self, task_id: &str) -> Result<PmWorkTask, DbError> {
        SessionsDb(&self.handle)
            .pause_pm_work_task(task_id, crate::limit_resume::end_limit_resume_on_conn)
    }

    pub fn record_pm_work_stop(
        &self,
        parents: &[String],
        task_ids: &[String],
    ) -> Result<RecordedPmStop, DbError> {
        SessionsDb(&self.handle).record_pm_work_stop(
            parents,
            task_ids,
            crate::limit_resume::end_limit_resume_on_conn,
        )
    }

    pub fn take_back_pm_stop(&self, recorded: &RecordedPmStop) -> Result<(), DbError> {
        SessionsDb(&self.handle).take_back_pm_stop(recorded)
    }

    pub fn list_open_pm_conversations(&self, project_id: &str) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).list_open_pm_conversations(project_id)
    }

    pub fn check_pm_work_task_delivery(&self, task_id: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).check_pm_work_task_delivery(task_id)
    }

    pub fn check_pm_work_task_resumable(&self, task_id: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).check_pm_work_task_resumable(task_id)
    }

    pub fn resume_pm_work_task(&self, task_id: &str) -> Result<PmWorkTask, DbError> {
        SessionsDb(&self.handle).resume_pm_work_task(task_id)
    }

    pub fn note_interrupted_pm_work_turns(&self) -> Result<usize, DbError> {
        SessionsDb(&self.handle).note_interrupted_pm_work_turns()
    }

    pub fn recover_pm_work_tasks_on_restart(&self) -> Result<Vec<PmSwarmSlice>, DbError> {
        SessionsDb(&self.handle)
            .recover_pm_work_tasks_on_restart(crate::read::get_inbox_item_on_conn)
    }

    pub fn active_pm_work_sessions(&self) -> Result<Vec<(String, String)>, DbError> {
        SessionsDb(&self.handle).active_pm_work_sessions()
    }

    pub fn pm_work_session_provider(&self, slice_id: &str) -> Result<Option<String>, DbError> {
        SessionsDb(&self.handle).pm_work_session_provider(slice_id)
    }
}
