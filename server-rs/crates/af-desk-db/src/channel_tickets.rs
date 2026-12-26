use crate::channel_pairings::PairedChannelRecord;
pub use af_desk_db_access::channel_tickets::*;
use serde_json::Value;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn list_channel_tickets(&self) -> Result<Vec<ChannelActionTicketRecord>, crate::DbError> {
        AccessDb(&self.handle).list_channel_tickets()
    }

    pub fn get_channel_ticket_with_status(
        &self,
        action_id: &str,
    ) -> Result<Option<(ChannelActionTicketRecord, String)>, crate::DbError> {
        AccessDb(&self.handle).get_channel_ticket_with_status(action_id)
    }

    pub fn create_channel_ticket(
        &self,
        input: &CreateChannelTicketInput,
    ) -> Result<ChannelActionTicketRecord, crate::DbError> {
        AccessDb(&self.handle).create_channel_ticket(input)
    }

    pub fn create_channel_ticket_scoped(
        &self,
        input: &CreateChannelTicketInput,
        connector_id: Option<&str>,
        require_existing_pairing: bool,
    ) -> Result<ChannelActionTicketRecord, crate::DbError> {
        AccessDb(&self.handle).create_channel_ticket_scoped(
            input,
            connector_id,
            require_existing_pairing,
        )
    }

    pub fn get_channel_ticket_bound_connector(
        &self,
        action_id: &str,
    ) -> Result<Option<String>, crate::DbError> {
        AccessDb(&self.handle).get_channel_ticket_bound_connector(action_id)
    }

    pub fn get_channel_ticket_delivery_receipt(
        &self,
        action_id: &str,
    ) -> Result<Option<Value>, crate::DbError> {
        AccessDb(&self.handle).get_channel_ticket_delivery_receipt(action_id)
    }

    pub fn consume_channel_ticket(
        &self,
        action_id: &str,
    ) -> Result<ChannelActionTicketRecord, crate::DbError> {
        AccessDb(&self.handle).consume_channel_ticket(action_id)
    }

    pub fn revoke_channel_ticket(&self, action_id: &str) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).revoke_channel_ticket(action_id)
    }

    pub fn find_active_channel_pairing(
        &self,
        provider: &str,
        sender_id: &str,
    ) -> Result<Option<PairedChannelRecord>, crate::DbError> {
        AccessDb(&self.handle).find_active_channel_pairing(provider, sender_id)
    }

    pub fn claim_channel_ticket_delivery(
        &self,
        action_id: &str,
        provider: &str,
        connector_id: &str,
    ) -> Result<ClaimedChannelTicketDelivery, crate::DbError> {
        AccessDb(&self.handle).claim_channel_ticket_delivery(action_id, provider, connector_id)
    }

    pub fn finalize_channel_ticket_delivery(
        &self,
        action_id: &str,
        connector_id: &str,
        delivery_attempt_id: &str,
        final_state: &str,
        external_message_id: Option<&str>,
        error_code: Option<&str>,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).finalize_channel_ticket_delivery(
            action_id,
            connector_id,
            delivery_attempt_id,
            final_state,
            external_message_id,
            error_code,
        )
    }

    pub fn signed_webhook_delivery_seen(
        &self,
        input: RecordSignedWebhookDeliveryInput<'_>,
        dedup_scope: &str,
        now_ms: i64,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).signed_webhook_delivery_seen(input, dedup_scope, now_ms)
    }

    pub fn record_signed_webhook_delivery(
        &self,
        input: RecordSignedWebhookDeliveryInput<'_>,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).record_signed_webhook_delivery(input)
    }

    pub fn delete_connector_atomic(
        &self,
        connector_id: &str,
        provider_hint: Option<&str>,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).delete_connector_atomic(connector_id, provider_hint)
    }

    pub fn upsert_bot_channel_binding_atomic(
        &self,
        bot_id: &str,
        connector_id: &str,
        mode: &str,
        owner_only: bool,
        allowlist: &serde_json::Value,
    ) -> Result<serde_json::Value, crate::DbError> {
        let (canonical_bot_id, base) = AccessDb(&self.handle).upsert_bot_channel_binding_atomic(
            bot_id,
            connector_id,
            mode,
            owner_only,
            allowlist,
            (
                crate::read_bots::get_bot_on_conn,
                crate::read_bots::bot_owner_only_reason_on_conn,
            ),
        )?;
        let bindings = self.list_bot_channel_bindings(&canonical_bot_id)?;
        if let Some(found) = bindings.into_iter().find(|b| {
            b.get("connectorId").and_then(serde_json::Value::as_str) == Some(connector_id)
        }) {
            return Ok(found);
        }
        Ok(base)
    }

    pub fn delete_bot_channel_binding_atomic(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).delete_bot_channel_binding_atomic(bot_id, connector_id)
    }

    pub fn verify_bot_connector_send_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).verify_bot_connector_send_binding(bot_id, connector_id)
    }

    pub fn issue_bot_action_ticket(
        &self,
        input: &IssueBotActionTicketInput,
    ) -> Result<BotActionTicketRecord, crate::DbError> {
        AccessDb(&self.handle).issue_bot_action_ticket(input)
    }

    pub fn load_bot_action_ticket(
        &self,
        ticket_id: &str,
    ) -> Result<Option<BotActionTicketRecord>, crate::DbError> {
        AccessDb(&self.handle).load_bot_action_ticket(ticket_id)
    }

    pub fn consume_bot_action_ticket(
        &self,
        ticket_id: &str,
        presented_mac: &str,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<Value, crate::DbError> {
        AccessDb(&self.handle).consume_bot_action_ticket(ticket_id, presented_mac, actor, reason)
    }

    pub fn answer_needs_you_bot_run(
        &self,
        input: &AnswerNeedsYouRunInput,
    ) -> Result<serde_json::Value, crate::DbError> {
        AccessDb(&self.handle).answer_needs_you_bot_run(
            input,
            crate::bot_approvals::lookup_approval_question_options_on_conn,
        )
    }
}
