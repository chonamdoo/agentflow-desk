use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_tool_approvals::*;

#[derive(Default)]
pub struct ApprovalAttempt {
    closed: std::sync::atomic::AtomicBool,
    pending: std::sync::OnceLock<PendingRequests>,
}

struct PendingRequests {
    approvals: std::collections::HashSet<String>,
    questions: std::collections::HashSet<String>,
}

impl ApprovalAttempt {
    pub fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn mark_closed(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn close(&self, db: &DeskDb, session_id: &str, turn_id: &str) -> Result<(), DbError> {
        db.with_conn(|conn| {
            self.mark_closed();
            if self.pending.get().is_some() {
                return Ok(());
            }
            let ids = |sql: &str| -> Result<_, DbError> {
                Ok(conn.prepare(sql)?.query_map([session_id, turn_id], |r| r.get::<_, String>(0))?
                    .collect::<Result<std::collections::HashSet<_>, _>>()?)
            };
            let pending = PendingRequests {
                approvals: ids("SELECT approval_id FROM session_tool_approvals
                    WHERE session_id = ?1 AND turn_id = ?2 AND status = 'pending'")?,
                questions: ids("SELECT i.id FROM inbox_items i JOIN items t
                    ON t.session_id = i.session_id AND t.id = i.item_id
                    WHERE i.session_id = ?1 AND t.turn_id = ?2 AND i.kind = 'question' AND i.status = 'open'")?,
            };
            let _ = self.pending.set(pending);
            Ok(())
        })
    }

    pub fn has_pending_approvals(&self) -> bool {
        self.pending.get().is_none_or(|p| !p.approvals.is_empty())
    }

    pub fn has_pending_questions(&self) -> bool {
        self.pending.get().is_none_or(|p| !p.questions.is_empty())
    }

    pub fn includes_approval(&self, id: &str) -> bool {
        !self.is_closed() || self.pending.get().is_some_and(|p| p.approvals.contains(id))
    }

    pub fn includes_question(&self, id: &str) -> bool {
        !self.is_closed() || self.pending.get().is_some_and(|p| p.questions.contains(id))
    }
}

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

    pub fn create_session_tool_approval_unless_closed(
        &self,
        input: &CreateSessionToolApprovalInput<'_>,
        is_closed: impl FnOnce() -> bool,
    ) -> Result<(SessionToolApprovalRecord, i64), DbError> {
        SessionsDb(&self.handle).create_session_tool_approval_unless_closed(input, is_closed)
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

    pub fn expire_pending_session_tool_approvals_for_turn_matching(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        now_rfc3339: &str,
        includes: impl Fn(&str) -> bool,
    ) -> Result<Vec<SessionToolApprovalRecord>, DbError> {
        SessionsDb(&self.handle).expire_pending_session_tool_approvals_for_turn_matching(
            session_id,
            turn_id,
            reason,
            now_rfc3339,
            includes,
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
