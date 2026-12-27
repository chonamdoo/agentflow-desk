use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::secret_requests::*;

impl DeskDb {
    pub fn create_secret_request(
        &self,
        input: &CreateSecretRequestInput,
    ) -> Result<(SecretRequestRecord, bool), DbError> {
        SessionsDb(&self.handle).create_secret_request(input)
    }

    pub fn get_secret_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<SecretRequestRecord>, DbError> {
        SessionsDb(&self.handle).get_secret_request(session_id, request_id)
    }

    pub fn list_secret_requests(
        &self,
        session_id: &str,
    ) -> Result<Vec<SecretRequestRecord>, DbError> {
        SessionsDb(&self.handle).list_secret_requests(session_id)
    }

    pub fn transition_secret_request_cas(
        &self,
        input: &TransitionSecretRequestInput<'_>,
    ) -> Result<SecretRequestTransitionOutcome, DbError> {
        SessionsDb(&self.handle).transition_secret_request_cas(input)
    }

    pub fn cancel_pending_secret_requests_for_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).cancel_pending_secret_requests_for_turn(
            session_id,
            turn_id,
            reason,
            now_rfc3339,
        )
    }

    pub fn cancel_all_pending_secret_requests_on_boot(
        &self,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<usize, DbError> {
        SessionsDb(&self.handle).cancel_all_pending_secret_requests_on_boot(reason, now_rfc3339)
    }

    pub fn expire_pending_secret_requests(
        &self,
        now_ms: i64,
        now_rfc3339: &str,
    ) -> Result<Vec<(String, String)>, DbError> {
        SessionsDb(&self.handle).expire_pending_secret_requests(now_ms, now_rfc3339)
    }

    pub fn record_secret_refs(&self, refs: &[SecretRefRecord]) -> Result<(), DbError> {
        SessionsDb(&self.handle).record_secret_refs(refs)
    }

    pub fn consume_secret_ref_cas(
        &self,
        handle: &str,
        session_id: &str,
        project_id: Option<&str>,
        now_ms: i64,
        now_rfc3339: &str,
    ) -> Result<Option<SecretRefRecord>, DbError> {
        SessionsDb(&self.handle).consume_secret_ref_cas(
            handle,
            session_id,
            project_id,
            now_ms,
            now_rfc3339,
        )
    }

    pub fn list_expired_or_session_secret_ref_files(
        &self,
        session_id: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<(String, String)>, DbError> {
        SessionsDb(&self.handle).list_expired_or_session_secret_ref_files(session_id, now_ms)
    }

    pub fn clear_secret_ref_files(&self, handles: &[String]) -> Result<(), DbError> {
        SessionsDb(&self.handle).clear_secret_ref_files(handles)
    }

    pub fn set_secret_ref_file_path(&self, handle: &str, file_path: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).set_secret_ref_file_path(handle, file_path)
    }

    pub fn save_secret_request_with_refs_cas(
        &self,
        input: &TransitionSecretRequestInput<'_>,
        refs: &[SecretRefRecord],
    ) -> Result<SecretRequestTransitionOutcome, DbError> {
        SessionsDb(&self.handle).save_secret_request_with_refs_cas(input, refs)
    }

    pub fn list_secret_refs_for_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Vec<SecretRefRecord>, DbError> {
        SessionsDb(&self.handle).list_secret_refs_for_request(session_id, request_id)
    }

    pub fn cancel_pending_secret_requests_for_session(
        &self,
        session_id: &str,
        reason: &str,
        now_rfc3339: &str,
    ) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).cancel_pending_secret_requests_for_session(
            session_id,
            reason,
            now_rfc3339,
        )
    }

    pub fn list_session_secret_ref_vault_keys(
        &self,
        session_id: &str,
    ) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).list_session_secret_ref_vault_keys(session_id)
    }

    pub fn list_expired_secret_ref_vault_keys(&self, now_ms: i64) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).list_expired_secret_ref_vault_keys(now_ms)
    }
}
