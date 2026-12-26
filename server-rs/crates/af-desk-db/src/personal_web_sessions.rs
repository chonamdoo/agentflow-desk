pub use af_desk_db_access::personal_web_sessions::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn create_personal_web_session(
        &self,
        spec: &NewPersonalWebSession,
    ) -> Result<PersonalWebSessionRow, crate::DbError> {
        AccessDb(&self.handle).create_personal_web_session(spec)
    }

    pub fn get_personal_web_session(
        &self,
        owner: &str,
        session_id: &str,
    ) -> Result<Option<PersonalWebSessionRow>, crate::DbError> {
        AccessDb(&self.handle).get_personal_web_session(owner, session_id)
    }

    pub fn mark_personal_web_session_status(
        &self,
        owner: &str,
        session_id: &str,
        status: &str,
    ) -> Result<Option<PersonalWebSessionRow>, crate::DbError> {
        AccessDb(&self.handle).mark_personal_web_session_status(owner, session_id, status)
    }

    pub fn revoke_personal_web_sessions_for_account(
        &self,
        owner: &str,
        origin: &str,
        account_id: &str,
    ) -> Result<Vec<PersonalWebSessionRow>, crate::DbError> {
        AccessDb(&self.handle).revoke_personal_web_sessions_for_account(owner, origin, account_id)
    }

    pub fn reap_stale_web_sessions_on_boot(
        &self,
        current_boot_id: &str,
    ) -> Result<std::collections::BTreeSet<String>, crate::DbError> {
        AccessDb(&self.handle).reap_stale_web_sessions_on_boot(current_boot_id)
    }
}
