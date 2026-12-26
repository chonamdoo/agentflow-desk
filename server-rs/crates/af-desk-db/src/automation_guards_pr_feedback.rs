use af_desk_db_core::DbError;

pub use af_desk_db_bots::automation_guards_pr_feedback::*;

use crate::migrate::DeskDb;

impl AutomationGuardAdmissionStore for DeskDb {
    fn try_admit_automation_run(
        &self,
        req: &AutomationAdmissionRequest<'_>,
    ) -> Result<AutomationAdmissionOutcome, DbError> {
        self.bots().try_admit_automation_run(req)
    }

    fn release_stale_automation_reservations(
        &self,
        automation_id: Option<&str>,
        stale_before_ms: i64,
        now_ms: i64,
    ) -> Result<AutomationReservationReleaseReport, DbError> {
        self.bots()
            .release_stale_automation_reservations(automation_id, stale_before_ms, now_ms)
    }

    fn reconcile_orphaned_automation_runs_on_boot(&self) -> Result<usize, DbError> {
        self.bots().reconcile_orphaned_automation_runs_on_boot()
    }

    fn load_or_advance_automation_cursor(
        &self,
        req: &AdvanceAutomationCursorRequest<'_>,
    ) -> Result<AdvanceAutomationCursorResult, DbError> {
        self.bots().load_or_advance_automation_cursor(req)
    }
}

impl SessionPrFeedbackStore for DeskDb {
    fn bind_session_verified_pr(
        &self,
        input: &BindSessionPrLinkInput<'_>,
    ) -> Result<SessionPrLinkRecord, DbError> {
        self.bots().bind_session_verified_pr(input)
    }

    fn list_active_session_pr_links(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<SessionPrLinkRecord>, DbError> {
        self.bots().list_active_session_pr_links(session_id)
    }

    fn mark_session_pr_closed(
        &self,
        session_id: &str,
        repository: &str,
        pr_number: i64,
    ) -> Result<bool, DbError> {
        self.bots()
            .mark_session_pr_closed(session_id, repository, pr_number)
    }

    fn record_session_pr_feedback_once(
        &self,
        input: &SessionPrFeedbackInput<'_>,
    ) -> Result<SessionPrFeedbackOutcome, DbError> {
        self.bots().record_session_pr_feedback_once(input)
    }
}
