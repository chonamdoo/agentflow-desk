use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::lsp_install_intents::*;

impl DeskDb {
    pub fn store_lsp_install_intent(
        &self,
        record: &StoredLspInstallIntent,
        now_ms: u64,
    ) -> Result<(), DbError> {
        SessionsDb(&self.handle).store_lsp_install_intent(record, now_ms)
    }

    pub fn consume_lsp_install_intent_cas(
        &self,
        input: &ConsumeLspInstallCasInput<'_>,
    ) -> Result<LspInstallCasOutcome, DbError> {
        SessionsDb(&self.handle).consume_lsp_install_intent_cas(input)
    }

    pub fn delete_lsp_install_intent(
        &self,
        approval_id: &str,
    ) -> Result<Option<StoredLspInstallIntent>, DbError> {
        SessionsDb(&self.handle).delete_lsp_install_intent(approval_id)
    }

    pub fn get_lsp_install_intent(
        &self,
        approval_id: &str,
    ) -> Result<Option<StoredLspInstallIntent>, DbError> {
        SessionsDb(&self.handle).get_lsp_install_intent(approval_id)
    }
}
