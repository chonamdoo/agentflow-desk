pub use af_desk_db_access::personal_drafts::*;
use style::StyleResult;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn start_personal_drafts(&mut self) {
        if self.personal_assist_ready {
            if self.recover_personal_drafts().is_ok() {
                self.personal_boot_cleanup_done = true;
            } else {
                self.personal_assist_ready = false;
                self.personal_boot_cleanup_done = false;
            }
        }
    }

    pub fn personal_boot_cleanup_done(&self) -> bool {
        self.personal_assist_ready && self.personal_boot_cleanup_done
    }

    pub fn reserve_personal_draft(
        &self,

        scope: &DraftScope,
        client_id: &str,
        input_mac: Option<&str>,
        at: i64,
        running: impl FnOnce(&str) -> bool,
    ) -> Result<DraftResult, crate::DbError> {
        AccessDb(&self.handle).reserve_personal_draft(
            self.personal_assist_ready,
            scope,
            client_id,
            input_mac,
            at,
            running,
        )
    }

    pub fn finish_personal_draft(
        &self,

        job: &DraftJob,
        outcome: DraftCompletion,
        at: i64,
        still_current: impl FnMut() -> bool,
    ) -> Result<DraftResult, crate::DbError> {
        AccessDb(&self.handle).finish_personal_draft(
            self.personal_assist_ready,
            job,
            outcome,
            at,
            still_current,
        )
    }

    pub fn expire_personal_drafts(&self, now: i64) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).expire_personal_drafts(self.personal_assist_ready, now)
    }

    pub fn personal_draft_pending(&self, job: &DraftJob) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).personal_draft_pending(job)
    }

    pub fn purge_personal_draft_scope(&self, scope: &DraftScope) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).purge_personal_draft_scope(self.personal_assist_ready, scope)
    }

    pub fn purge_personal_draft_session(
        &self,

        account: &str,
        session: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).purge_personal_draft_session(
            self.personal_assist_ready,
            account,
            session,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn delete_personal_draft_account(&self, account: &str) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).delete_personal_draft_account(self.personal_assist_ready, account)
    }

    pub fn recover_personal_drafts(&self) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).recover_personal_drafts()
    }

    pub fn disable_personal_assist_work(&self) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).disable_personal_assist_work()
    }

    pub fn reserve_personal_style(
        &self,

        scope: &DraftScope,
        id: &str,
        at: i64,
        running: Option<&str>,
    ) -> Result<StyleResult, crate::DbError> {
        AccessDb(&self.handle).reserve_personal_style(
            self.personal_assist_ready,
            scope,
            id,
            at,
            running,
        )
    }

    pub fn read_personal_style(
        &self,

        scope: &DraftScope,
        id: &str,
        at: i64,
    ) -> Result<StyleResult, crate::DbError> {
        AccessDb(&self.handle).read_personal_style(self.personal_assist_ready, scope, id, at)
    }

    pub fn personal_style_pending(
        &self,

        job: &DraftJob,
        generation: &str,
        at: i64,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).personal_style_pending(
            self.personal_assist_ready,
            job,
            generation,
            at,
        )
    }

    pub fn finish_personal_style(
        &self,

        job: &DraftJob,
        generation: &str,
        completion: DraftCompletion,
        at: i64,
        valid: impl FnMut() -> bool,
    ) -> Result<StyleResult, crate::DbError> {
        AccessDb(&self.handle).finish_personal_style(
            self.personal_assist_ready,
            job,
            generation,
            completion,
            at,
            valid,
        )
    }
}
