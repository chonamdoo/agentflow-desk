pub use af_desk_db_access::outbound_send_outcomes::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn fail_outbound_send(
        &self,
        failed: &FailedOutboundSend,
    ) -> Result<OutboundSendDelivery, crate::DbError> {
        AccessDb(&self.handle).fail_outbound_send(failed)
    }

    pub fn started_outbound_send_delivery(
        &self,
        key: &OutboundSendKey,
    ) -> Result<Option<OutboundSendDelivery>, crate::DbError> {
        AccessDb(&self.handle).started_outbound_send_delivery(key)
    }

    pub fn closed_outbound_send_delivery(
        &self,
        key: &OutboundSendKey,
    ) -> Result<Option<OutboundSendDelivery>, crate::DbError> {
        AccessDb(&self.handle).closed_outbound_send_delivery(key)
    }

    pub fn outbound_send_owner(
        &self,
        approval_id: &str,
    ) -> Result<Option<(String, String)>, crate::DbError> {
        AccessDb(&self.handle).outbound_send_owner(approval_id)
    }
}
