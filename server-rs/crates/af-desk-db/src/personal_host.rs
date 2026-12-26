pub use af_desk_db_access::personal_host::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn get_personal_host_state(
        &self,
        owner: &str,
    ) -> Result<PersonalHostStateSnapshot, crate::DbError> {
        AccessDb(&self.handle).get_personal_host_state(owner)
    }

    pub fn claim_personal_host(
        &self,
        owner: &str,
        host_id: &str,
        host_kind: &str,
    ) -> Result<PersonalHostLeaseRow, crate::DbError> {
        AccessDb(&self.handle).claim_personal_host(owner, host_id, host_kind)
    }

    pub fn reconcile_personal_host_inflight(
        &self,
        owner: &str,
    ) -> Result<PersonalHostReconcileReport, crate::DbError> {
        AccessDb(&self.handle).reconcile_personal_host_inflight(owner)
    }

    pub fn upsert_personal_scheduled_read(
        &self,
        input: UpsertScheduledReadInput,
    ) -> Result<PersonalScheduledReadRow, crate::DbError> {
        AccessDb(&self.handle).upsert_personal_scheduled_read(input)
    }

    pub fn begin_personal_scheduled_read_run(
        &self,
        input: BeginScheduledReadRunInput,
    ) -> Result<(PersonalScheduledReadRow, PersonalScheduledReadRunRow), crate::DbError> {
        AccessDb(&self.handle).begin_personal_scheduled_read_run(input)
    }

    pub fn finish_personal_scheduled_read_run(
        &self,
        job_id: &str,
        slot_key: &str,
        host_id: &str,
        host_epoch: i64,
        status: &str,
        error_code: Option<&str>,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).finish_personal_scheduled_read_run(
            job_id, slot_key, host_id, host_epoch, status, error_code,
        )
    }

    pub fn resume_personal_host_after_restore(
        &self,
        input: ResumeAfterRestoreInput,
    ) -> Result<ResumeAfterRestoreReport, crate::DbError> {
        AccessDb(&self.handle).resume_personal_host_after_restore(input)
    }
}
