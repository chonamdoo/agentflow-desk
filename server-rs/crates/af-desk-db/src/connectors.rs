pub use af_desk_db_access::connectors::*;
use serde_json::Value;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn upsert_connector_with_vault_meta(
        &self,
        input: &Value,
        vault_ref: Option<&str>,
        credential_fingerprint: Option<&str>,
        configured_secret_keys: Option<&[String]>,
    ) -> Result<ConnectorRuntimeRecord, crate::DbError> {
        AccessDb(&self.handle).upsert_connector_with_vault_meta(
            input,
            vault_ref,
            credential_fingerprint,
            configured_secret_keys,
        )
    }

    pub fn get_connector_runtime_record(
        &self,
        id: &str,
    ) -> Result<Option<ConnectorRuntimeRecord>, crate::DbError> {
        AccessDb(&self.handle).get_connector_runtime_record(id)
    }

    pub fn list_connectors_rich(&self) -> Result<Vec<ConnectorRuntimeRecord>, crate::DbError> {
        AccessDb(&self.handle).list_connectors_rich()
    }

    pub fn update_connector_runtime(
        &self,
        id: &str,
        patch: &ConnectorRuntimePatch,
    ) -> Result<ConnectorRuntimeRecord, crate::DbError> {
        AccessDb(&self.handle).update_connector_runtime(id, patch)
    }

    pub fn list_mcp_connector_summaries(&self) -> Result<Vec<Value>, crate::DbError> {
        AccessDb(&self.handle).list_mcp_connector_summaries()
    }

    pub fn create_outbound_send_approval(
        &self,
        input: &CreateOutboundSendApprovalInput,
    ) -> Result<(OutboundSendApprovalRecord, Value), crate::DbError> {
        AccessDb(&self.handle).create_outbound_send_approval(input)
    }

    pub fn load_outbound_send_approval(
        &self,
        approval_id: &str,
    ) -> Result<Option<OutboundSendApprovalRecord>, crate::DbError> {
        AccessDb(&self.handle).load_outbound_send_approval(approval_id)
    }

    pub fn claim_outbound_send_approval(
        &self,
        input: &ClaimOutboundSendInput,
    ) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).claim_outbound_send_approval(input)
    }

    pub fn finalize_outbound_send_success(
        &self,
        approval_id: &str,
        connector_id: &str,
        effect_id: &str,
        delivered_at_iso: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).finalize_outbound_send_success(
            approval_id,
            connector_id,
            effect_id,
            delivered_at_iso,
        )
    }

    pub fn withdraw_unsent_outbound_approval(
        &self,
        approval_id: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).withdraw_unsent_outbound_approval(approval_id)
    }
}
