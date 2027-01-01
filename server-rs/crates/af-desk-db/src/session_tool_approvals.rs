use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_tool_approvals::*;

impl DeskDb {
    #[cfg(any(test, feature = "test-support"))]
    pub fn create_session_tool_approval(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
    ) -> Result<SessionToolApprovalRecord, DbError> {
        SessionsDb(&self.handle).create_session_tool_approval(input)
    }

    pub fn create_session_tool_approval_unless_estopped(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
    ) -> Result<(SessionToolApprovalRecord, i64), DbError> {
        SessionsDb(&self.handle).create_session_tool_approval_unless_estopped(input)
    }

    pub fn get_session_tool_approval(
        &self,
        approval_id: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).get_session_tool_approval(approval_id)
    }

    pub fn list_session_tool_approvals(
        &self,
        session_id: Option<&str>,
        status: Option<&str>,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).list_session_tool_approvals(session_id, status, now_rfc3339)
    }

    pub fn list_session_tool_approvals_in_projects(
        &self,
        session_id: Option<&str>,
        status: Option<&str>,
        allowed_project_ids: Option<&[String]>,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).list_session_tool_approvals_in_projects(
            session_id,
            status,
            allowed_project_ids,
            now_rfc3339,
        )
    }

    pub fn decide_session_tool_approval(
        &self,
        input: &DecideSessionToolApprovalInput<'_>,
    ) -> Result<SessionToolApprovalRecord, DbError> {
        SessionsDb(&self.handle).decide_session_tool_approval(input)
    }

    pub fn expire_session_tool_approval(
        &self,
        approval_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).expire_session_tool_approval(approval_id, reason, now_rfc3339)
    }

    pub fn expire_unconsumed_session_tool_approval(
        &self,
        approval_id: &str,
        reason: &str,
        decided_by: &str,
        now_rfc3339: &str,
    ) -> Result<Option<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).expire_unconsumed_session_tool_approval(
            approval_id,
            reason,
            decided_by,
            now_rfc3339,
        )
    }

    pub fn expire_pending_session_tool_approvals_for_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).expire_pending_session_tool_approvals_for_turn(
            session_id,
            turn_id,
            reason,
            now_rfc3339,
        )
    }

    pub fn expire_pending_session_tool_approvals(
        &self,
        non_af_only: bool,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).expire_pending_session_tool_approvals(
            non_af_only,
            reason,
            now_rfc3339,
        )
    }

    pub fn consume_approved_session_tool_action(
        &self,
        input: &ConsumeSessionToolApprovalInput<'_>,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).consume_approved_session_tool_action(input)
    }
}
