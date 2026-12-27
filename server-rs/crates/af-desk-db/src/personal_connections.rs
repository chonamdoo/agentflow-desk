use crate::bot_workflows::personal::WorkflowServer;
use crate::personal_oauth::Link;
use actions::{
    ApplyReconcilePersonalActionInput, ClaimPersonalActionInput, ClaimedPersonalAction,
    DecidePersonalActionInput, EditPersonalActionInput, FinalizePersonalActionInput,
    PersonalActionActor, PersonalActionAuditRecord, PersonalActionKind, PersonalActionSummary,
    ProposePersonalActionInput, ReconcileTarget, RejectPersonalActionInput,
};
pub use af_desk_db_access::personal_connections::{
    ImapLinkCheck, ImapLinkSnapshot, ReadContext, ReadPermit, ReadPrincipal, actions, chat, device,
    reply_drafts,
};
pub(crate) use af_desk_db_access::personal_connections::{
    ensure_schema, read_permit, verify_connector_owner,
};
use chat::{Operation, Slot};
use device::DeviceQueryPermit;
use reply_drafts::{
    CreatePersonalReplyDraftInput, EditPersonalReplyDraftInput, PersonalReplyDraftSummary,
    RequestReplyDraftSendInput,
};
use serde_json::Value;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn link_verified_personal_account(
        &self,
        owner: &str,
        connector: &str,
        account: &str,
    ) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).link_verified_personal_account(owner, connector, account)
    }

    pub fn imap_link_snapshot(
        &self,
        connector: &str,
    ) -> Result<Option<ImapLinkSnapshot>, crate::DbError> {
        AccessDb(&self.handle).imap_link_snapshot(connector)
    }

    pub fn link_verified_imap_account(
        &self,
        owner: &str,
        connector: &str,
        account: &str,
        check: &ImapLinkCheck<'_>,
    ) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).link_verified_imap_account(owner, connector, account, check)
    }

    pub fn set_personal_read_permission(
        &self,
        id: &str,
        who: &ReadPrincipal,
        operation: &str,
        allow: bool,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).set_personal_read_permission(id, who, operation, allow)
    }

    pub fn with_personal_read<T>(
        &self,
        id: &str,
        who: &ReadPrincipal,
        operation: &str,
        expected: Option<&ReadPermit>,
        commit: impl FnOnce(ReadPermit) -> T,
    ) -> Result<T, crate::DbError> {
        AccessDb(&self.handle).with_personal_read(id, who, operation, expected, commit)
    }

    pub fn revoke_personal_connection(
        &self,
        owner: &str,
        id: &str,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).revoke_personal_connection(owner, id)
    }

    pub fn personal_connection_kind(
        &self,
        owner: &str,
        id: &str,
    ) -> Result<Option<String>, crate::DbError> {
        AccessDb(&self.handle).personal_connection_kind(owner, id)
    }

    pub fn personal_connection_imap_source(
        &self,
        owner: &str,
        id: &str,
    ) -> Result<Option<(String, String)>, crate::DbError> {
        AccessDb(&self.handle).personal_connection_imap_source(owner, id)
    }

    pub fn finish_personal_cleanup(&self, owner: &str, id: &str) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).finish_personal_cleanup(owner, id)
    }

    pub fn is_personal_connector(&self, connector_id: &str) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).is_personal_connector(connector_id)
    }

    pub fn set_personal_action_permission(
        &self,
        connection_id: &str,
        owner: &str,
        bot_id: &str,
        conversation_id: &str,
        action_kind: PersonalActionKind,
        allow: bool,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).set_personal_action_permission(
            connection_id,
            owner,
            bot_id,
            conversation_id,
            action_kind,
            allow,
        )
    }

    pub fn personal_action_available(
        &self,
        server: &WorkflowServer,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).personal_action_available(server.boot_id())
    }

    pub fn propose_personal_action(
        &self,
        input: ProposePersonalActionInput,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).propose_personal_action(input)
    }

    pub fn edit_personal_action(
        &self,
        input: EditPersonalActionInput,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).edit_personal_action(input)
    }

    pub fn personal_approval_device_scope(
        &self,
        approval_id: &str,
    ) -> Result<Option<String>, crate::DbError> {
        AccessDb(&self.handle).personal_approval_device_scope(approval_id)
    }

    pub fn request_personal_action_approval(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        action_id: &str,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).request_personal_action_approval(owner, actor, action_id)
    }

    pub fn approve_personal_action(
        &self,
        input: DecidePersonalActionInput,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).approve_personal_action(input)
    }

    pub fn reject_personal_action(
        &self,
        input: RejectPersonalActionInput,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).reject_personal_action(input)
    }

    pub fn claim_personal_action_lease(
        &self,
        input: ClaimPersonalActionInput,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<ClaimedPersonalAction, crate::DbError> {
        AccessDb(&self.handle).claim_personal_action_lease(input, is_lease_active)
    }

    pub fn revalidate_and_mark_dispatch_attempted(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        boot_id: &str,
        action_id: &str,
        lease_id: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle)
            .revalidate_and_mark_dispatch_attempted(owner, actor, boot_id, action_id, lease_id)
    }

    pub fn finalize_personal_action_outcome(
        &self,
        input: FinalizePersonalActionInput<'_>,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).finalize_personal_action_outcome(input)
    }

    pub fn load_personal_action_for_reconcile(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        boot_id: &str,
        action_id: &str,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<ReconcileTarget, crate::DbError> {
        AccessDb(&self.handle).load_personal_action_for_reconcile(
            owner,
            actor,
            boot_id,
            action_id,
            is_lease_active,
        )
    }

    pub fn apply_personal_action_reconcile(
        &self,
        input: ApplyReconcilePersonalActionInput<'_>,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).apply_personal_action_reconcile(input)
    }

    pub fn verify_personal_action_scope_active(
        &self,
        owner: &str,
        connection_id: &str,
        bot_id: &str,
        conversation_id: &str,
        action_kind: PersonalActionKind,
    ) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).verify_personal_action_scope_active(
            owner,
            connection_id,
            bot_id,
            conversation_id,
            action_kind,
        )
    }

    pub fn get_personal_action(
        &self,
        owner: &str,
        boot_id: &str,
        action_id: &str,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<PersonalActionSummary, crate::DbError> {
        AccessDb(&self.handle).get_personal_action(owner, boot_id, action_id, is_lease_active)
    }

    pub fn list_personal_actions(
        &self,
        owner: &str,
        boot_id: &str,
        is_lease_active: impl Fn(&str) -> bool,
    ) -> Result<Vec<PersonalActionSummary>, crate::DbError> {
        AccessDb(&self.handle).list_personal_actions(owner, boot_id, is_lease_active)
    }

    pub fn list_personal_action_audit(
        &self,
        owner: &str,
        action_id: &str,
    ) -> Result<Vec<PersonalActionAuditRecord>, crate::DbError> {
        AccessDb(&self.handle).list_personal_action_audit(owner, action_id)
    }

    pub fn personal_connector_available(
        &self,
        server: &WorkflowServer,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).personal_connector_available(server.boot_id())
    }

    pub fn reserve_personal_chat(
        &self,
        server: &WorkflowServer,
    ) -> Result<chat::Slot, crate::DbError> {
        AccessDb(&self.handle).reserve_personal_chat(server.boot_id())
    }

    pub fn begin_personal_chat(
        &self,
        slot: Slot,
        id: &str,
        bot: &str,
        conversation: &str,
        operation: Operation,
    ) -> Result<ReadPrincipal, crate::DbError> {
        AccessDb(&self.handle).begin_personal_chat(slot, id, bot, conversation, operation)
    }

    pub fn interrupt_personal_chat(&self, server: &WorkflowServer) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).interrupt_personal_chat(server.boot_id())
    }

    pub fn finish_personal_chat<T>(
        &self,
        who: &ReadPrincipal,
        publish: impl FnOnce() -> T,
    ) -> Result<T, crate::DbError> {
        AccessDb(&self.handle).finish_personal_chat(who, publish)
    }

    pub fn set_personal_device_permission(
        &self,
        owner: &str,
        device_id: &str,
        bot_id: &str,
        conversation_id: &str,
        query_kind: &str,
        allow: bool,
    ) -> Result<i64, crate::DbError> {
        AccessDb(&self.handle).set_personal_device_permission(
            owner,
            device_id,
            bot_id,
            conversation_id,
            query_kind,
            allow,
        )
    }

    pub fn revoke_personal_device_permissions(
        &self,
        device_id: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).revoke_personal_device_permissions(device_id)
    }

    pub fn revoke_all_personal_device_permissions(&self) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).revoke_all_personal_device_permissions()
    }

    pub fn verify_personal_device_permit(
        &self,
        owner: &str,
        device_id: &str,
        bot_id: &str,
        conversation_id: &str,
        query_kind: &str,
        expected: Option<&DeviceQueryPermit>,
    ) -> Result<DeviceQueryPermit, crate::DbError> {
        AccessDb(&self.handle).verify_personal_device_permit(
            owner,
            device_id,
            bot_id,
            conversation_id,
            query_kind,
            expected,
        )
    }

    pub fn device_answer_inserted(
        &self,
        bot_id: &str,
        request_id: &str,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).device_answer_inserted(bot_id, request_id)
    }

    pub fn conversation_holds_device_answer(
        &self,
        conversation_id: &str,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).conversation_holds_device_answer(conversation_id)
    }

    pub fn personal_device_query_available_for_devices(
        &self,
        live_device_ids: &std::collections::HashSet<String>,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).personal_device_query_available_for_devices(live_device_ids)
    }

    pub fn personal_management<T>(
        &self,
        inspect: impl Fn(&Link, bool, Option<(Value, Value)>) -> Value,
        finish: impl FnOnce(Vec<Value>) -> T,
    ) -> Result<T, crate::DbError> {
        AccessDb(&self.handle).personal_management(inspect, finish)
    }

    pub fn set_personal_alias(
        &self,
        id: &str,
        version: i64,
        alias: &str,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).set_personal_alias(id, version, alias)
    }

    pub fn personal_reply_draft_available(
        &self,
        server: &WorkflowServer,
    ) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).personal_reply_draft_available(server.boot_id())
    }

    pub fn create_personal_reply_draft(
        &self,
        input: CreatePersonalReplyDraftInput,
    ) -> Result<PersonalReplyDraftSummary, crate::DbError> {
        AccessDb(&self.handle).create_personal_reply_draft(input)
    }

    pub fn get_personal_reply_draft(
        &self,
        owner: &str,
        draft_id: &str,
    ) -> Result<PersonalReplyDraftSummary, crate::DbError> {
        AccessDb(&self.handle).get_personal_reply_draft(owner, draft_id)
    }

    pub fn list_personal_reply_drafts(
        &self,
        owner: &str,
    ) -> Result<Vec<PersonalReplyDraftSummary>, crate::DbError> {
        AccessDb(&self.handle).list_personal_reply_drafts(owner)
    }

    pub fn edit_personal_reply_draft(
        &self,
        input: EditPersonalReplyDraftInput,
    ) -> Result<PersonalReplyDraftSummary, crate::DbError> {
        AccessDb(&self.handle).edit_personal_reply_draft(input)
    }

    pub fn cancel_personal_reply_draft(
        &self,
        owner: &str,
        actor: &PersonalActionActor,
        draft_id: &str,
    ) -> Result<PersonalReplyDraftSummary, crate::DbError> {
        AccessDb(&self.handle).cancel_personal_reply_draft(owner, actor, draft_id)
    }

    pub fn request_personal_reply_draft_send(
        &self,
        input: RequestReplyDraftSendInput,
    ) -> Result<(PersonalReplyDraftSummary, PersonalActionSummary), crate::DbError> {
        AccessDb(&self.handle).request_personal_reply_draft_send(input)
    }
}
