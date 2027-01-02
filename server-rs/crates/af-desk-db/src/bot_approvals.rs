use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_approvals::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn list_bot_approval_cards(
        &self,
        bot_id: Option<&str>,
        status_filter: Option<&str>,
        default_pending_approvals: bool,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<BotApprovalCardsResult, DbError> {
        self.bots().list_bot_approval_cards(
            bot_id,
            status_filter,
            default_pending_approvals,
            allowed_project_ids,
        )
    }

    pub fn attach_pending_approval_meta(
        &self,
        input: &AttachPendingApprovalMetaInput<'_>,
    ) -> Result<(), DbError> {
        self.bots().attach_pending_approval_meta(input)
    }

    pub fn lookup_bot_approval_run_id(&self, approval_id: &str) -> Result<Option<String>, DbError> {
        self.bots().lookup_bot_approval_run_id(approval_id)
    }

    pub fn deny_bot_approval(&self, input: &DenyBotApprovalInput<'_>) -> Result<Value, DbError> {
        self.bots().deny_bot_approval(input)
    }

    pub fn deny_bot_approval_as(
        &self,
        input: &DenyBotApprovalInput<'_>,
        caller_is_owner: bool,
    ) -> Result<Value, DbError> {
        self.bots().deny_bot_approval_as(input, caller_is_owner)
    }

    pub fn settle_session_inbox_request(
        &self,
        session_id: &str,
        request_id: &str,
        response_payload: &Value,
    ) -> Result<Value, DbError> {
        self.bots()
            .settle_session_inbox_request(session_id, request_id, response_payload)
    }

    pub fn create_live_session_user_question_unless_estopped(
        &self,
        input: &CreateLiveSessionQuestionInput<'_>,
    ) -> Result<(LiveSessionQuestionCreated, i64), DbError> {
        self.bots()
            .create_live_session_user_question_unless_estopped(input)
    }

    pub fn create_live_session_user_question_unless_closed(
        &self,
        input: &CreateLiveSessionQuestionInput<'_>,
        is_closed: impl FnOnce() -> bool,
    ) -> Result<(LiveSessionQuestionCreated, i64), DbError> {
        self.bots()
            .create_live_session_user_question_unless_closed(input, is_closed)
    }

    pub fn consume_settled_live_session_question(
        &self,
        input: &ConsumeLiveSessionQuestionInput<'_>,
    ) -> Result<ConsumedLiveSessionQuestion, DbError> {
        self.bots().consume_settled_live_session_question(input)
    }

    pub fn expire_live_session_questions(
        &self,
        session_id: &str,
        turn_id: &str,
        request_id: Option<&str>,
        reason: &str,
    ) -> Result<Vec<String>, DbError> {
        self.bots()
            .expire_live_session_questions(session_id, turn_id, request_id, reason)
    }

    pub fn expire_live_session_questions_matching(
        &self,
        session_id: &str,
        turn_id: &str,
        request_id: Option<&str>,
        reason: &str,
        includes: impl Fn(&str) -> bool,
    ) -> Result<Vec<String>, DbError> {
        self.bots().expire_live_session_questions_matching(
            session_id, turn_id, request_id, reason, includes,
        )
    }

    pub fn expire_orphaned_live_session_questions_on_boot(
        &self,
        reason: &str,
    ) -> Result<Vec<String>, DbError> {
        self.bots()
            .expire_orphaned_live_session_questions_on_boot(reason)
    }
}
