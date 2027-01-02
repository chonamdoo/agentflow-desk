use std::collections::HashSet;
use std::path::Path;

use af_desk_db_core::DbError;
use af_desk_db_core::types::{BotConversationResumeLease, BotMessagePhase, BotResumeRotation};
use rusqlite::Connection;
use serde_json::{Value, json};

pub use af_desk_db_bots::document_drafts::{
    CreateDocumentDraftInput, DOC_DRAFT_COMPOSITION, DocumentDraftApprovalMeta,
    DocumentDraftResult, SealDocumentDraftInput, StaleDocDraftPage, VerifiedDocumentDraftTarget,
    check_project_mode_allows_doc_draft_rel_path, document_draft_idempotency_key,
    document_draft_payload_sha256, document_draft_sealed_sha256,
};
pub use af_desk_db_bots::project_improvement::{
    ApplyHostRefutationDbInput, CreateImprovementCandidateDbInput, CreateImprovementReportDbInput,
    CreateImprovementReportDbOutcome, DenyImprovementApprovalDbInput,
    ExecuteGeneralImprovementApprovalDbInput, FailImprovementRefutationDbInput,
    ImprovementCandidateHandoffInfo, ImprovementCandidateRecord, ImprovementReportRecord,
    ImprovementSelectionRecord, ImprovementSourceMessageRow, MAX_IMPROVEMENT_CANDIDATES_PER_REPORT,
    REFUTATION_LEASE_TIMEOUT_MS, SelectImprovementCandidateDbInput,
    SelectImprovementCandidateDbOutcome, StartRefutationDbInput, StartRefutationDbOutcome,
};
pub use af_desk_db_bots::write_bots::*;

use crate::bot_answer_source::{BindingWriteMode, BotAnswerChange};
use crate::migrate::DeskDb;
use crate::settings::{
    DefaultProviderKind, default_settings_json, is_provider_disabled, read_disabled_providers,
    read_settings_json, resolve_default_provider_for_kind,
};

pub(crate) fn ensure_open_channel_bindings_allow_disabled_providers_on_conn(
    conn: &Connection,
    next_disabled: &[String],
    newly_disabled: &[String],
) -> Result<(), DbError> {
    af_desk_db_bots::write_bots::ensure_open_channel_bindings_allow_disabled_providers_with_on_conn(
        conn,
        next_disabled,
        newly_disabled,
        is_provider_disabled,
    )
}

pub(crate) fn ensure_open_channel_bindings_for_account_change_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
    account_id: &str,
    include_auto_pool: bool,
    account_is_direct_api: bool,
) -> Result<(), DbError> {
    af_desk_db_bots::write_bots::ensure_open_channel_bindings_for_account_change_with_on_conn(
        conn,
        data_dir,
        account_id,
        include_auto_pool,
        account_is_direct_api,
        is_provider_disabled,
        read_disabled_providers,
    )
}

pub(crate) fn persist_provider_binding_on_tx(
    tx: &Connection,
    data_dir: Option<&Path>,
    input: &ProviderBindingWrite<'_>,
    now: i64,
) -> Result<Vec<String>, DbError> {
    af_desk_db_bots::write_bots::persist_provider_binding_with_on_tx(
        tx,
        data_dir,
        input,
        now,
        is_provider_disabled,
        read_disabled_providers,
    )
}

pub(crate) fn backfill_subscription_bot_channel_bindings_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
) -> Result<(), DbError> {
    af_desk_db_bots::write_bots::backfill_subscription_bot_channel_bindings_with_on_conn(
        conn,
        data_dir,
        is_provider_disabled,
        read_disabled_providers,
    )
}

impl DeskDb {
    pub fn get_estop(&self) -> Result<(bool, i64), DbError> {
        self.bots().get_estop()
    }

    pub fn get_estop_epoch(&self) -> Result<i64, DbError> {
        self.bots().get_estop_epoch()
    }

    pub fn get_estop_state(&self) -> Result<(bool, i64, i64), DbError> {
        self.bots().get_estop_state()
    }

    pub fn set_estop_with_expired_approvals(
        &self,
        enabled: bool,
    ) -> Result<(Value, Vec<String>), DbError> {
        self.bots().set_estop_with_expired_approvals(enabled)
    }

    pub fn set_estop(&self, enabled: bool) -> Result<Value, DbError> {
        self.bots().set_estop(enabled)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_estop_at_for_test(&self, enabled: bool, now_ms: i64) -> Result<Value, DbError> {
        self.bots().set_estop_at_for_test(enabled, now_ms)
    }

    pub fn create_bot(&self, input: &Value) -> Result<Value, DbError> {
        self.bots().create_bot(input)
    }

    pub fn create_bot_with_actor(&self, input: &Value, actor: &str) -> Result<Value, DbError> {
        self.bots().create_bot_with_actor(input, actor)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot(&self, bot_id: &str, patch: &Value) -> Result<Value, DbError> {
        self.update_bot_with_actor(bot_id, patch, "desktop_owner:local", true)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_with_actor(
        &self,
        bot_id: &str,
        patch: &Value,
        actor: &str,
        is_owner: bool,
    ) -> Result<Value, DbError> {
        self.update_bot_with_actor_and_halted_rooms(bot_id, patch, actor, is_owner)
            .map(|(bot, _)| bot)
    }

    pub fn update_bot_with_actor_and_halted_rooms(
        &self,
        bot_id: &str,
        patch: &Value,
        actor: &str,
        is_owner: bool,
    ) -> Result<(Value, Vec<String>), DbError> {
        self.bots().update_bot_with_actor_and_on_archive(
            bot_id,
            patch,
            actor,
            is_owner,
            |tx, bid, now| {
                crate::rooms::halt_active_rooms_for_bot_tx(tx, bid, "room_member_unavailable", now)
            },
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn archive_bot(&self, bot_id: &str) -> Result<Value, DbError> {
        self.update_bot(bot_id, &json!({ "state": "archived" }))
    }

    pub fn archive_bot_and_halted_rooms(
        &self,
        bot_id: &str,
    ) -> Result<(Value, Vec<String>), DbError> {
        self.update_bot_with_actor_and_halted_rooms(
            bot_id,
            &json!({ "state": "archived" }),
            "desktop_owner:local",
            true,
        )
    }

    pub fn create_bot_run(
        &self,
        bot_id: &str,
        input: &Value,
        initiator_kind: af_desk_db_core::UsageInitiatorKind,
    ) -> Result<Value, DbError> {
        self.bots().create_bot_run(bot_id, input, initiator_kind)
    }

    pub fn create_bot_run_with_cursor_advance(
        &self,
        bot_id: &str,
        input: &Value,
        initiator_kind: af_desk_db_core::UsageInitiatorKind,
        cursor_advance: Option<af_desk_db_bots::workflow_routine_webhook::RoutineCursorAdvance>,
    ) -> Result<Value, DbError> {
        self.bots().create_bot_run_with_cursor_advance(
            bot_id,
            input,
            initiator_kind,
            cursor_advance,
        )
    }

    pub fn finish_bot_run(
        &self,
        run_id: &str,
        terminal_state: &str,
        error_summary: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots()
            .finish_bot_run(run_id, terminal_state, error_summary)
    }

    pub fn create_bot_approval(
        &self,
        bot_id: &str,
        run_id: &str,
        step_or_action_id: &str,
        action_class: &str,
        channel: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots()
            .create_bot_approval(bot_id, run_id, step_or_action_id, action_class, channel)
    }

    pub fn create_bot_approval_bound(
        &self,
        input: CreateBotApprovalBoundInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().create_bot_approval_bound(input)
    }

    pub fn consume_bot_approval_cas(
        &self,
        input: ConsumeBotApprovalInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().consume_bot_approval_cas(input)
    }

    pub fn evaluate_document_draft_policy(
        &self,
        bot_id: &str,
        source_rel_path: &str,
        tainted: bool,
    ) -> Result<
        (
            af_desk_db_bots::bot_policy::PolicyDecision,
            af_desk_db_bots::bot_policy::PolicyDecision,
            i64,
        ),
        DbError,
    > {
        self.bots()
            .evaluate_document_draft_policy(bot_id, source_rel_path, tainted)
    }

    pub fn verify_document_draft_target(
        &self,
        bot_id: &str,
        project_id: &str,
        conversation_id: &str,
    ) -> Result<VerifiedDocumentDraftTarget, DbError> {
        self.bots()
            .verify_document_draft_target(bot_id, project_id, conversation_id)
    }

    pub fn lookup_document_draft_by_idempotency(
        &self,
        bot_id: &str,
        conversation_id: &str,
        client_message_id: &str,
    ) -> Result<Option<DocumentDraftResult>, DbError> {
        self.bots()
            .lookup_document_draft_by_idempotency(bot_id, conversation_id, client_message_id)
    }

    pub fn create_document_draft(
        &self,
        input: &CreateDocumentDraftInput<'_>,
    ) -> Result<DocumentDraftResult, DbError> {
        self.bots().create_document_draft(input)
    }

    pub fn lookup_document_draft_by_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<DocumentDraftApprovalMeta>, DbError> {
        self.bots()
            .lookup_document_draft_by_approval(bot_id, approval_id)
    }

    pub fn is_signoff_or_doc_draft_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<bool>, DbError> {
        self.bots()
            .is_signoff_or_doc_draft_approval(bot_id, approval_id)
    }

    pub fn expire_and_check_doc_draft_terminal(
        &self,
        deliverable_id: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .expire_and_check_doc_draft_terminal(deliverable_id)
    }

    pub fn expire_stale_pending_doc_drafts(&self, limit: usize) -> Result<usize, DbError> {
        self.bots().expire_stale_pending_doc_drafts(limit)
    }

    pub fn list_stale_doc_draft_rel_paths_page(
        &self,
        after_deliverable_id: Option<&str>,
        limit: usize,
    ) -> Result<StaleDocDraftPage, DbError> {
        self.bots()
            .list_stale_doc_draft_rel_paths_page(after_deliverable_id, limit)
    }

    pub fn list_stale_doc_draft_rel_paths(&self, limit: usize) -> Result<Vec<String>, DbError> {
        self.bots().list_stale_doc_draft_rel_paths(limit)
    }

    pub fn seal_document_draft_approval(
        &self,
        input: &SealDocumentDraftInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().seal_document_draft_approval(input)
    }

    pub fn seal_document_draft_approval_with_verify(
        &self,
        input: &SealDocumentDraftInput<'_>,
        verify_unchanged: impl FnOnce() -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        self.bots()
            .seal_document_draft_approval_with_verify(input, verify_unchanged)
    }

    pub fn consume_bot_approval_cas_unsigned(
        &self,
        input: ConsumeBotApprovalInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().consume_bot_approval_cas_unsigned(input)
    }

    pub fn consume_bot_approval_with_intent(
        &self,
        input: ConsumeBotApprovalInput<'_>,
        intent_spec: Option<RecordToolIntentInput<'_>>,
    ) -> Result<Value, DbError> {
        self.bots()
            .consume_bot_approval_with_intent(input, intent_spec)
    }

    #[cfg(test)]
    pub(crate) fn consume_bot_approval_on_tx(
        tx: &Connection,
        input: &ConsumeBotApprovalInput<'_>,
        intent_spec: Option<&RecordToolIntentInput<'_>>,
        require_approved: bool,
    ) -> Result<Result<Value, DbError>, DbError> {
        af_desk_db_bots::BotsDb::consume_bot_approval_on_tx(
            tx,
            input,
            intent_spec,
            require_approved,
            true,
            crate::personal_connections::actions::reject_personal_action_for_approval_on_tx,
        )
    }

    pub fn approve_bot_approval_only(
        &self,
        bot_id: &str,
        approval_id: &str,
        actor: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .approve_bot_approval_only(bot_id, approval_id, actor)
    }

    pub fn approve_bot_approval_only_unsigned(
        &self,
        bot_id: &str,
        approval_id: &str,
        actor: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .approve_bot_approval_only_unsigned(bot_id, approval_id, actor)
    }

    pub fn consume_approved_bot_approval_once(
        &self,
        bot_id: &str,
        approval_id: &str,
        expected_action_class: &str,
        expected_payload_sha256: &str,
        expected_policy_epoch: i64,
        actor: &str,
    ) -> Result<Value, DbError> {
        self.bots().consume_approved_bot_approval_once(
            bot_id,
            approval_id,
            expected_action_class,
            expected_payload_sha256,
            expected_policy_epoch,
            actor,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_bot_chat_turn(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        self.bots().upsert_bot_chat_turn(bot_id, body)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_bot_chat_turn_with_initial_content(
        &self,
        bot_id: &str,
        body: &Value,
        initial_assistant_content: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots().upsert_bot_chat_turn_with_initial_content(
            bot_id,
            body,
            initial_assistant_content,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_checked_bot_chat_turn(
        &self,
        bot_id: &str,
        body: &Value,
        initial_assistant_content: Option<&str>,
        new_turn_admission: Result<(), DbError>,
    ) -> Result<Value, DbError> {
        self.bots().upsert_checked_bot_chat_turn(
            bot_id,
            body,
            initial_assistant_content,
            new_turn_admission,
        )
    }

    pub fn resolve_default_bot_conversation_id(&self, bot_id: &str) -> Result<String, DbError> {
        self.bots().resolve_default_bot_conversation_id(bot_id)
    }

    pub fn upsert_checked_bot_chat_turn_with_hook(
        &self,
        bot_id: &str,
        body: &Value,
        initial_assistant_content: Option<&str>,
        new_turn_admission: Result<(), DbError>,
        on_accept: impl FnOnce(&Connection, &str) -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        self.bots().upsert_checked_bot_chat_turn_with_hook(
            bot_id,
            body,
            initial_assistant_content,
            new_turn_admission,
            on_accept,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_chat_message_content(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
    ) -> Result<(), DbError> {
        self.bots()
            .update_bot_chat_message_content(message_id, content, phase)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_chat_message_content_with_phase(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
    ) -> Result<(), DbError> {
        self.bots()
            .update_bot_chat_message_content_with_phase(message_id, content, phase)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_chat_message_content_with_phase_and_tool_events(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
        tool_events: &[Value],
    ) -> Result<(), DbError> {
        self.bots()
            .update_bot_chat_message_content_with_phase_and_tool_events(
                message_id,
                content,
                phase,
                tool_events,
            )
    }

    pub fn update_bot_chat_message_with_phase_reason_and_tool_events(
        &self,
        message_id: &str,
        content: &str,
        phase: BotMessagePhase,
        reason_code: Option<&str>,
        tool_events: &[Value],
    ) -> Result<(), DbError> {
        self.bots()
            .update_bot_chat_message_with_phase_reason_and_tool_events(
                message_id,
                content,
                phase,
                reason_code,
                tool_events,
            )
    }

    pub fn consume_bot_conversation_resume_token(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<BotConversationResumeLease, DbError> {
        self.bots()
            .consume_bot_conversation_resume_token(bot_id, conversation_id)
    }

    pub fn complete_bot_chat_message_and_rotate_resume(
        &self,
        message_id: &str,
        content: &str,
        tool_events: &[Value],
        rotation: Option<BotResumeRotation<'_>>,
        expected_estop_epoch: i64,
    ) -> Result<bool, DbError> {
        self.bots().complete_bot_chat_message_and_rotate_resume(
            message_id,
            content,
            tool_events,
            rotation,
            expected_estop_epoch,
        )
    }

    pub fn abandon_open_bot_message(
        &self,
        message_id: &str,
        fallback_content: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .abandon_open_bot_message(message_id, fallback_content)
    }

    pub fn retract_pending_bot_chat_turn(
        &self,
        conversation_id: &str,
        user_seq: i64,
        assistant_message_id: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .retract_pending_bot_chat_turn(conversation_id, user_seq, assistant_message_id)
    }

    pub fn reconcile_orphaned_bot_messages_on_boot(&self) -> Result<usize, DbError> {
        self.bots().reconcile_orphaned_bot_messages_on_boot()
    }

    pub fn prepare_bot_page_upsert(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<PreparedBotPageUpsert, DbError> {
        self.bots().prepare_bot_page_upsert(bot_id, body)
    }

    pub fn commit_bot_page_upsert_with_publish<F>(
        &self,
        prepared: &PreparedBotPageUpsert,
        publish: F,
    ) -> Result<Value, DbError>
    where
        F: FnOnce() -> Result<(), DbError>,
    {
        self.bots()
            .commit_bot_page_upsert_with_publish(prepared, publish)
    }

    pub fn backfill_legacy_bot_page_hashes(
        &self,
        bot_id: &str,
        page_id: &str,
        expected_legacy_sha256: &str,
        hashes: &BotPageHashes,
    ) -> Result<Value, DbError> {
        self.bots()
            .backfill_legacy_bot_page_hashes(bot_id, page_id, expected_legacy_sha256, hashes)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn create_workflow_run(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        self.bots().create_workflow_run(bot_id, body)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_connector(&self, input: &Value) -> Result<Value, DbError> {
        self.bots().upsert_connector(input)
    }

    pub fn list_connectors(&self) -> Result<Vec<Value>, DbError> {
        self.bots().list_connectors()
    }

    pub fn delete_connector(&self, id: &str) -> Result<bool, DbError> {
        self.bots().delete_connector(id)
    }

    pub fn upsert_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
        mode: &str,
        owner_only: bool,
        allowlist: &Value,
    ) -> Result<Value, DbError> {
        self.bots()
            .upsert_bot_channel_binding(bot_id, connector_id, mode, owner_only, allowlist)
    }

    pub fn provider_binding_bot_ids(&self, binding_id: &str) -> Result<Vec<String>, DbError> {
        self.bots().provider_binding_bot_ids(binding_id)
    }

    fn default_binding_harness(&self) -> String {
        let settings = self
            .data_dir()
            .map(read_settings_json)
            .unwrap_or_else(default_settings_json);
        resolve_default_provider_for_kind(DefaultProviderKind::Bot, &settings)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn upsert_provider_binding(
        &self,
        binding_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let default_harness = self.default_binding_harness();
        self.bots()
            .upsert_provider_binding(binding_id, body, &default_harness)
    }

    pub fn upsert_provider_binding_as(
        &self,
        binding_id: &str,
        body: &Value,
        write_mode_actor: Option<&str>,
    ) -> Result<Value, DbError> {
        let default_harness = self.default_binding_harness();
        self.bots()
            .write_provider_binding(
                binding_id,
                body,
                write_mode_actor,
                BindingWriteMode::Save,
                &default_harness,
            )
            .map(|(binding, _)| binding)
    }

    pub fn write_provider_binding(
        &self,
        binding_id: &str,
        body: &Value,
        write_mode_actor: Option<&str>,
        mode: BindingWriteMode,
    ) -> Result<(Value, Vec<BotAnswerChange>), DbError> {
        let default_harness = self.default_binding_harness();
        self.bots().write_provider_binding(
            binding_id,
            body,
            write_mode_actor,
            mode,
            &default_harness,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn switch_bot_binding(
        &self,
        bot_id: &str,
        new_binding_id: &str,
        expected_binding_generation: i64,
    ) -> Result<Value, DbError> {
        self.bots()
            .switch_bot_binding(bot_id, new_binding_id, expected_binding_generation)
    }

    pub fn switch_bot_binding_as(
        &self,
        bot_id: &str,
        new_binding_id: &str,
        expected_binding_generation: i64,
        write_mode_actor: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots().switch_bot_binding_as(
            bot_id,
            new_binding_id,
            expected_binding_generation,
            write_mode_actor,
        )
    }

    pub fn upsert_exec_host(&self, body: &Value) -> Result<Value, DbError> {
        self.bots().upsert_exec_host(body)
    }

    pub fn revoke_bot_page(&self, bot_id: &str, page_id: &str) -> Result<Value, DbError> {
        self.bots().revoke_bot_page(bot_id, page_id)
    }

    pub fn force_delete_bot_worktree(
        &self,
        bot_id: &str,
        worktree_id: &str,
    ) -> Result<Value, DbError> {
        self.bots().force_delete_bot_worktree(bot_id, worktree_id)
    }

    pub fn replace_bot_route_steps(
        &self,
        bot_id: &str,
        routine_key: &str,
        steps: &[Value],
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .replace_bot_route_steps(bot_id, routine_key, steps)
    }

    pub fn cancel_workflow_run(&self, run_id: &str) -> Result<Value, DbError> {
        self.bots().cancel_workflow_run(run_id)
    }

    pub fn cancel_workflow_run_with_abort_targets(
        &self,
        run_id: &str,
    ) -> Result<
        (
            Value,
            Vec<af_desk_db_bots::write_bots::CancelWorkflowAbortTarget>,
        ),
        DbError,
    > {
        self.bots().cancel_workflow_run_with_abort_targets(run_id)
    }

    pub fn cancel_workflow_run_with_result(
        &self,
        run_id: &str,
    ) -> Result<af_desk_db_bots::write_bots::WorkflowCancelResult, DbError> {
        self.bots().cancel_workflow_run_with_result(run_id)
    }

    pub fn upsert_bot_watch_cursor(&self, body: &Value) -> Result<Value, DbError> {
        self.bots().upsert_bot_watch_cursor(body)
    }

    pub fn upsert_bot_watch_cursor_with_owner(
        &self,
        body: &Value,
        is_owner: bool,
    ) -> Result<Value, DbError> {
        self.bots()
            .upsert_bot_watch_cursor_with_owner(body, is_owner)
    }

    pub fn upsert_bot_watch_cursor_with_access(
        &self,
        body: &Value,
        is_owner: bool,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Value, DbError> {
        self.bots()
            .upsert_bot_watch_cursor_with_access(body, is_owner, allowed_project_ids)
    }

    pub fn record_bot_watch_poll_success(
        &self,
        watch_id: &str,
        expected_prev_digest: Option<&str>,
        new_digest: &str,
        now_ms: i64,
    ) -> Result<bool, DbError> {
        self.bots().record_bot_watch_poll_success(
            watch_id,
            expected_prev_digest,
            new_digest,
            now_ms,
        )
    }

    pub fn record_bot_watch_poll_error(&self, watch_id: &str) -> Result<(), DbError> {
        self.bots().record_bot_watch_poll_error(watch_id)
    }

    pub fn delete_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<bool, DbError> {
        self.bots().delete_bot_channel_binding(bot_id, connector_id)
    }

    pub fn create_bot_routine(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        self.bots().create_bot_routine(bot_id, body)
    }

    pub fn accept_first_chat_onboarding_routine(
        &self,
        bot_id: &str,
        routine_slug: &str,
        title: &str,
        prompt_md: &str,
        cron: &str,
        schedule_mode: &str,
        time_of_day: &str,
        days_of_week: &[&str],
    ) -> Result<Value, DbError> {
        self.bots().accept_first_chat_onboarding_routine(
            bot_id,
            routine_slug,
            title,
            prompt_md,
            cron,
            schedule_mode,
            time_of_day,
            days_of_week,
        )
    }

    pub fn upsert_bot_mcp_connection(
        &self,
        bot_id: &str,
        connector_id: &str,
        tool_manifest_sha256: &str,
        verified_read_only: bool,
        vault_ref: &str,
    ) -> Result<Value, DbError> {
        self.bots().upsert_bot_mcp_connection(
            bot_id,
            connector_id,
            tool_manifest_sha256,
            verified_read_only,
            vault_ref,
        )
    }

    pub fn patch_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        self.bots().patch_bot_routine(bot_id, routine_id, patch)
    }

    pub fn delete_bot_routine(&self, bot_id: &str, routine_id: &str) -> Result<Value, DbError> {
        self.bots().delete_bot_routine(bot_id, routine_id)
    }

    pub fn has_pending_first_chat_trigger(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .has_pending_first_chat_trigger(bot_id, routine_id)
    }

    pub fn get_bot_run_state(&self, run_id: &str) -> Result<Option<String>, DbError> {
        self.bots().get_bot_run_state(run_id)
    }

    pub fn get_first_chat_routine_status(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<(bool, bool), DbError> {
        self.bots()
            .get_first_chat_routine_status(bot_id, routine_id)
    }

    pub fn reconcile_orphaned_bot_routine_runs_on_boot(&self) -> Result<usize, DbError> {
        self.bots().reconcile_orphaned_bot_routine_runs_on_boot()
    }

    pub fn reconcile_orphaned_bot_routine_runs_on_boot_with_restart_policy(
        &self,
        restart_enabled: bool,
    ) -> Result<usize, DbError> {
        self.bots()
            .reconcile_orphaned_bot_routine_runs_on_boot_with_restart_policy(restart_enabled)
    }

    pub fn read_routine_precheck_state(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<Option<(RoutinePrecheckConfig, Option<String>)>, DbError> {
        self.bots().read_routine_precheck_state(bot_id, routine_id)
    }

    pub fn mark_bot_run_precheck(&self, run_id: &str) -> Result<bool, DbError> {
        self.bots().mark_bot_run_precheck(run_id)
    }

    pub fn mark_bot_run_running_after_precheck(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
        expected_config: &RoutinePrecheckConfig,
    ) -> Result<bool, DbError> {
        self.bots()
            .mark_bot_run_running_after_precheck(bot_id, routine_id, run_id, expected_config)
    }

    pub fn record_routine_precheck_quiet_skip(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
        expected_config: &RoutinePrecheckConfig,
        sha256: &str,
    ) -> Result<Value, DbError> {
        self.bots().record_routine_precheck_quiet_skip(
            bot_id,
            routine_id,
            run_id,
            expected_config,
            sha256,
        )
    }

    pub fn record_routine_precheck_changed(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
        expected_config: &RoutinePrecheckConfig,
        sha256: &str,
    ) -> Result<bool, DbError> {
        self.bots().record_routine_precheck_changed(
            bot_id,
            routine_id,
            run_id,
            expected_config,
            sha256,
        )
    }

    pub fn record_routine_precheck_failure(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
        expected_config: &RoutinePrecheckConfig,
        error_summary: &str,
    ) -> Result<Value, DbError> {
        self.bots().record_routine_precheck_failure(
            bot_id,
            routine_id,
            run_id,
            expected_config,
            error_summary,
        )
    }

    pub fn try_promote_queued_bot_run(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .try_promote_queued_bot_run(bot_id, routine_id, run_id)
    }

    pub fn list_ready_queued_routine_runs_excluding(
        &self,
        excluded_run_ids: &HashSet<String>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_ready_queued_routine_runs_excluding(excluded_run_ids)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn append_bot_run_event(
        &self,
        run_id: &str,
        event_type: &str,
        payload: &Value,
        at_override: Option<i64>,
    ) -> Result<Value, DbError> {
        self.bots()
            .append_bot_run_event(run_id, event_type, payload, at_override)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn append_bot_memory_note(
        &self,
        input: AppendMemoryNoteInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().append_bot_memory_note(input)
    }

    pub fn append_bot_memory_note_with_source(
        &self,
        input: AppendMemoryNoteInput<'_>,
        source_ref: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots()
            .append_bot_memory_note_with_source(input, source_ref)
    }

    pub fn propose_bot_memory_note(
        &self,
        input: ProposeMemoryNoteInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().propose_bot_memory_note(input)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn update_bot_memory_note(
        &self,
        input: UpdateMemoryNoteInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().update_bot_memory_note(input)
    }

    pub fn patch_bot_memory_note(
        &self,
        input: UpdateMemoryNotePatch<'_>,
    ) -> Result<Value, DbError> {
        self.bots().patch_bot_memory_note(input)
    }

    pub fn approve_bot_memory_proposal(
        &self,
        input: ApproveMemoryProposalInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().approve_bot_memory_proposal(input)
    }

    pub fn forget_bot_memory_note(
        &self,
        bot_id: &str,
        note_id: &str,
        expected_rev: i64,
    ) -> Result<Value, DbError> {
        self.bots()
            .forget_bot_memory_note(bot_id, note_id, expected_rev)
    }

    pub fn expire_bot_memory_notes(
        &self,
        bot_id: &str,
        now_override: Option<i64>,
    ) -> Result<Value, DbError> {
        self.bots().expire_bot_memory_notes(bot_id, now_override)
    }

    pub fn evaluate_and_gate_bot_tool_action(
        &self,
        input: ProposeBotToolInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().evaluate_and_gate_bot_tool_action(input)
    }

    pub fn evaluate_and_gate_bot_tool_action_with_schema(
        &self,
        input: ProposeBotToolInput<'_>,
        input_schema: Option<&Value>,
    ) -> Result<Value, DbError> {
        self.bots()
            .evaluate_and_gate_bot_tool_action_with_schema(input, input_schema)
    }

    pub fn evaluate_non_interactive_bot_tool_action_with_schema(
        &self,
        input: ProposeBotToolInput<'_>,
        input_schema: Option<&Value>,
    ) -> Result<Value, DbError> {
        self.bots()
            .evaluate_non_interactive_bot_tool_action_with_schema(input, input_schema)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_bot_tool_intent(
        &self,
        input: RecordToolIntentInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().record_bot_tool_intent(input)
    }

    pub fn record_bot_tool_receipt(
        &self,
        input: RecordToolReceiptInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().record_bot_tool_receipt(input)
    }

    pub fn pin_bot_skill(&self, input: PinBotSkillInput<'_>) -> Result<Value, DbError> {
        self.bots().pin_bot_skill(input)
    }

    pub fn record_bot_skill_promotion_sources(
        &self,
        bot_id: &str,
        staging_id: &str,
        step_ids: &[&str],
    ) -> Result<Value, DbError> {
        self.bots()
            .record_bot_skill_promotion_sources(bot_id, staging_id, step_ids)
    }

    pub fn list_bot_capabilities(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_capabilities(bot_id)
    }

    pub fn upsert_bot_capability(
        &self,
        bot_id: &str,
        capability: &str,
        scope: &Value,
    ) -> Result<Value, DbError> {
        self.bots().upsert_bot_capability(bot_id, capability, scope)
    }

    pub fn delete_bot_capability(&self, bot_id: &str, capability: &str) -> Result<Value, DbError> {
        self.bots().delete_bot_capability(bot_id, capability)
    }

    pub fn lookup_bot_chat_turn_duplicate(
        &self,
        bot_id: &str,
        client_message_id: &str,
    ) -> Result<Option<Value>, DbError> {
        self.bots()
            .lookup_bot_chat_turn_duplicate(bot_id, client_message_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn persist_host_controlled_chat_turn(
        &self,
        input: HostChatTurnInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().persist_host_controlled_chat_turn(input)
    }

    pub fn persist_host_controlled_chat_turn_with_hook(
        &self,
        input: HostChatTurnInput<'_>,
        on_accept: impl FnOnce(&Connection, &str) -> Result<(), DbError>,
    ) -> Result<Value, DbError> {
        self.bots()
            .persist_host_controlled_chat_turn_with_hook(input, on_accept)
    }

    pub fn create_improvement_report(
        &self,
        input: CreateImprovementReportDbInput<'_>,
    ) -> Result<CreateImprovementReportDbOutcome, DbError> {
        self.bots().create_improvement_report(input)
    }

    pub fn get_improvement_report(
        &self,
        project_id: &str,
        report_id: &str,
    ) -> Result<ImprovementReportRecord, DbError> {
        self.bots().get_improvement_report(project_id, report_id)
    }

    pub fn get_improvement_source_message(
        &self,
        bot_id: &str,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<Option<ImprovementSourceMessageRow>, DbError> {
        self.bots()
            .get_improvement_source_message(bot_id, conversation_id, message_id)
    }

    pub fn list_verified_tool_call_ids_for_project_conv(
        &self,
        bot_id: &str,
        conversation_id: &str,
        project_id: &str,
    ) -> Result<HashSet<String>, DbError> {
        self.bots().list_verified_tool_call_ids_for_project_conv(
            bot_id,
            conversation_id,
            project_id,
        )
    }

    pub fn has_verified_project_evidence_ref_for_check(
        &self,
        project_id: &str,
        bot_id: &str,
        conversation_id: &str,
        check_key: &str,
        evidence_ref: &str,
        commit_sha: Option<&str>,
    ) -> Result<bool, DbError> {
        self.bots().has_verified_project_evidence_ref_for_check(
            project_id,
            bot_id,
            conversation_id,
            check_key,
            evidence_ref,
            commit_sha,
        )
    }

    pub fn verify_improvement_measurement_evidence(
        &self,
        project_id: &str,
        bot_id: &str,
        conversation_id: &str,
        record: &af_protocol::project_improvement::ImprovementMeasurementRecord,
        commit_sha: Option<&str>,
    ) -> Result<bool, DbError> {
        self.bots().verify_improvement_measurement_evidence(
            project_id,
            bot_id,
            conversation_id,
            record,
            commit_sha,
        )
    }

    pub fn start_improvement_refutation(
        &self,
        input: StartRefutationDbInput<'_>,
    ) -> Result<StartRefutationDbOutcome, DbError> {
        self.bots().start_improvement_refutation(input)
    }

    pub fn apply_host_refutation_result(
        &self,
        input: ApplyHostRefutationDbInput<'_>,
    ) -> Result<ImprovementCandidateRecord, DbError> {
        self.bots().apply_host_refutation_result(input)
    }

    pub fn fail_improvement_refutation(
        &self,
        input: FailImprovementRefutationDbInput<'_>,
    ) -> Result<bool, DbError> {
        self.bots().fail_improvement_refutation(input)
    }

    pub fn select_improvement_candidate(
        &self,
        input: SelectImprovementCandidateDbInput<'_>,
    ) -> Result<SelectImprovementCandidateDbOutcome, DbError> {
        self.bots().select_improvement_candidate(input)
    }

    pub fn lookup_improvement_selection_by_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<ImprovementSelectionRecord>, DbError> {
        self.bots()
            .lookup_improvement_selection_by_approval(bot_id, approval_id)
    }

    pub fn is_improvement_approval(&self, approval_id: &str) -> Result<bool, DbError> {
        self.bots().is_improvement_approval(approval_id)
    }

    pub fn get_improvement_handoff_map(
        &self,
        report_id: &str,
        revision: u64,
    ) -> Result<std::collections::HashMap<String, ImprovementCandidateHandoffInfo>, DbError> {
        self.bots().get_improvement_handoff_map(report_id, revision)
    }

    pub fn deny_improvement_approval(
        &self,
        input: DenyImprovementApprovalDbInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().deny_improvement_approval(input)
    }

    pub fn execute_general_improvement_approval(
        &self,
        input: ExecuteGeneralImprovementApprovalDbInput<'_>,
    ) -> Result<Value, DbError> {
        self.bots().execute_general_improvement_approval(input)
    }

    pub fn mark_improvement_selection_handoff(
        &self,
        approval_id: &str,
        status: &str,
        delegation_id: Option<&str>,
        handoff_ref: Option<&str>,
    ) -> Result<(), DbError> {
        self.bots().mark_improvement_selection_handoff(
            approval_id,
            status,
            delegation_id,
            handoff_ref,
        )
    }
}
