use af_desk_db_base::BaseDb;
pub use af_desk_db_base::write_realtime::{
    BotRunEventRecord, RUNNER_DIGEST_RETENTION_WINDOW, RealtimeReadiness, RunnerBotMeta,
    RunnerCommitOutcome, RunnerStructuredEventInput,
};
pub(crate) use af_desk_db_core::is_estop_on_conn as read_estop_flag_on_conn;
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};
use crate::models::EventRecord;

impl DeskDb {
    pub fn upsert_runner(
        &self,
        id: &str,
        backend: &str,
        is_home: bool,
        runner_id: Option<&str>,
        state: &str,
        version: Option<&str>,
    ) -> Result<Value, DbError> {
        BaseDb(&self.handle).upsert_runner(id, backend, is_home, runner_id, state, version)
    }

    pub fn touch_runner_heartbeat(&self, id: &str, state: Option<&str>) -> Result<bool, DbError> {
        BaseDb(&self.handle).touch_runner_heartbeat(id, state)
    }

    pub fn record_runner_ack(&self, runner_id: &str, last_acked_seq: i64) -> Result<i64, DbError> {
        BaseDb(&self.handle).record_runner_ack(runner_id, last_acked_seq)
    }

    pub fn get_runner_ack(&self, runner_id: &str) -> Result<i64, DbError> {
        BaseDb(&self.handle).get_runner_ack(runner_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn get_runner_stream_checkpoint(
        &self,
        runner_id: &str,
        stream_epoch: i64,
    ) -> Result<i64, DbError> {
        BaseDb(&self.handle).get_runner_stream_checkpoint(runner_id, stream_epoch)
    }

    pub fn commit_runner_structured_event(
        &self,
        input: RunnerStructuredEventInput<'_>,
    ) -> Result<RunnerCommitOutcome, DbError> {
        BaseDb(&self.handle).commit_runner_structured_event(input)
    }

    pub fn list_events_in_range(
        &self,
        after_seq: i64,
        up_to_seq: i64,
        limit: usize,
    ) -> Result<Vec<EventRecord>, DbError> {
        BaseDb(&self.handle).list_events_in_range(after_seq, up_to_seq, limit)
    }

    pub fn min_event_seq(&self) -> Result<Option<i64>, DbError> {
        BaseDb(&self.handle).min_event_seq()
    }

    pub fn head_bot_run_event_rowid(&self, bot_id: &str) -> Result<i64, DbError> {
        BaseDb(&self.handle).head_bot_run_event_rowid(bot_id)
    }

    pub fn list_bot_run_events_in_range(
        &self,
        bot_id: &str,
        after_rowid: i64,
        up_to_rowid: i64,
        limit: usize,
    ) -> Result<Vec<BotRunEventRecord>, DbError> {
        BaseDb(&self.handle).list_bot_run_events_in_range(bot_id, after_rowid, up_to_rowid, limit)
    }

    pub fn is_estop_active(&self) -> Result<bool, DbError> {
        BaseDb(&self.handle).is_estop_active()
    }

    pub fn check_realtime_readiness(&self) -> Result<RealtimeReadiness, DbError> {
        BaseDb(&self.handle).check_realtime_readiness()
    }

    pub fn issue_mcp_token(
        &self,
        raw_token: &str,
        role: &str,
        session_id: &str,
        project_id: Option<&str>,
    ) -> Result<Value, DbError> {
        BaseDb(&self.handle).issue_mcp_token(raw_token, role, session_id, project_id)
    }

    pub fn verify_mcp_token(&self, raw_token: &str) -> Result<Option<(String, String)>, DbError> {
        BaseDb(&self.handle).verify_mcp_token(raw_token)
    }

    pub fn revoke_mcp_token(&self, raw_token: &str) -> Result<bool, DbError> {
        BaseDb(&self.handle).revoke_mcp_token(raw_token)
    }

    pub fn revoke_all_session_work_items_tokens(&self) -> Result<usize, DbError> {
        BaseDb(&self.handle).revoke_all_session_work_items_tokens()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_bot_run_events_after(
        &self,
        bot_id: &str,
        after_rowid: i64,
    ) -> Result<Vec<Value>, DbError> {
        BaseDb(&self.handle).list_bot_run_events_after(bot_id, after_rowid)
    }
}
