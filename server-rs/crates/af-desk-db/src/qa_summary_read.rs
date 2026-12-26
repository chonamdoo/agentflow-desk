pub use af_desk_db_delivery::qa_summary_read::*;
use af_skill_bundle::qa_summary::QaRequestSummary;

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    pub fn get_scoped_qa_request_summary_with_stats(
        &self,
        bot_id: &str,
        request_id: &str,
    ) -> Result<(Option<QaRequestSummary>, ScopedQaQueryStats), crate::DbError> {
        DeliveryDb(&self.handle).get_scoped_qa_request_summary_with_stats(bot_id, request_id)
    }

    pub fn get_active_bot_binding_harness(
        &self,
        bot_id: &str,
    ) -> Result<Option<String>, crate::DbError> {
        DeliveryDb(&self.handle).get_active_bot_binding_harness(bot_id)
    }
}
