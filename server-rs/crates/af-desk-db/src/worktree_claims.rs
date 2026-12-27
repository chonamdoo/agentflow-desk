use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_core::models::SessionRecord;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::worktree_claims::*;

impl DeskDb {
    pub fn has_open_session_in_run_workspace(
        &self,
        run: &str,
        folder: &str,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).has_open_session_in_run_workspace(run, folder)
    }

    pub fn ensure_session_worktree_available(&self, session_id: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).ensure_session_worktree_available(session_id)
    }

    pub fn worktree_was_replaced(&self, session: &SessionRecord) -> Result<bool, DbError> {
        SessionsDb(&self.handle).worktree_was_replaced(session)
    }

    pub fn get_session_worktree_origin(&self, session_id: &str) -> Result<WorktreeOrigin, DbError> {
        SessionsDb(&self.handle).get_session_worktree_origin(session_id)
    }

    pub fn get_session_worktree_retire_state(
        &self,
        session_id: &str,
    ) -> Result<WorktreeRetireState, DbError> {
        SessionsDb(&self.handle).get_session_worktree_retire_state(session_id)
    }

    pub fn get_session_worktree_identity(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Option<String>, DbError> {
        SessionsDb(&self.handle).get_session_worktree_identity(session_id, worktree_path)
    }

    pub fn begin_worktree_retirement_sweep(&self, cutoff_iso: &str) -> Result<bool, DbError> {
        SessionsDb(&self.handle).begin_worktree_retirement_sweep(cutoff_iso)
    }

    pub fn list_pending_worktree_retirements(
        &self,
        limit: usize,
    ) -> Result<Vec<PendingWorktreeRetirement>, DbError> {
        SessionsDb(&self.handle).list_pending_worktree_retirements(limit)
    }

    pub fn complete_pending_worktree_retirement(
        &self,
        session_id: &str,
        project_id: &str,
        worktree_path: &str,
        outcome: WorktreeRetireState,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).complete_pending_worktree_retirement(
            session_id,
            project_id,
            worktree_path,
            outcome,
        )
    }

    pub fn claim_worktree_retirement_for(
        &self,
        session_id: &str,
        worktree_path: &str,
        intent: RetirementIntent<'_>,
    ) -> Result<WorktreeRetirementClaim, DbError> {
        SessionsDb(&self.handle).claim_worktree_retirement_for(
            session_id,
            worktree_path,
            intent,
            |sid, wt| self.find_sessions_referencing_worktree(sid, wt),
        )
    }

    pub fn worktree_publication(
        &self,
        claim: &WorktreeRetirementClaim,
    ) -> Result<WorktreePublication, DbError> {
        SessionsDb(&self.handle).worktree_publication(claim)
    }

    pub fn claim_worktree_retirement(
        &self,
        session_id: &str,
        worktree_path: &str,
        stale_cutoff: Option<&str>,
    ) -> Result<Option<WorktreeRetirementClaim>, DbError> {
        let intent = match stale_cutoff {
            Some(cutoff) => RetirementIntent::Ttl { cutoff },
            None => RetirementIntent::Archive,
        };
        match self.claim_worktree_retirement_for(session_id, worktree_path, intent) {
            Ok(claim) => Ok(Some(claim)),
            Err(DbError::Conflict { .. } | DbError::NotFound { .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub fn recheck_worktree_retirement(
        &self,
        claim: &WorktreeRetirementClaim,
    ) -> Result<(), DbError> {
        SessionsDb(&self.handle).recheck_worktree_retirement(claim)
    }

    pub fn finish_worktree_retirement(
        &self,
        claim: &WorktreeRetirementClaim,
    ) -> Result<SessionRecord, DbError> {
        SessionsDb(&self.handle).finish_worktree_retirement(claim)
    }

    pub fn record_absent_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
    ) -> Result<Option<SessionRecord>, DbError> {
        SessionsDb(&self.handle).record_absent_worktree(session_id, worktree_path)
    }

    pub fn record_replaced_worktree(
        &self,
        session_id: &str,
        worktree_path: &str,
        claim: Option<&WorktreeRetirementClaim>,
    ) -> Result<SessionRecord, DbError> {
        SessionsDb(&self.handle).record_replaced_worktree(session_id, worktree_path, claim)
    }
}
