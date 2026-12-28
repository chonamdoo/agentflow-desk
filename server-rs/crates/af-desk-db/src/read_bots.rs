use std::path::{Path, PathBuf};

use af_desk_db_core::DbError;
use af_desk_db_core::OwnerOnlyReason;
use rusqlite::Connection;
use serde_json::Value;

pub use af_desk_db_bots::read_bots::{
    BotOwned, BotProviderPreference, BotSubagentConfig, BotSubagentSpec, MEMORY_INJECT_MAX_BYTES,
    MEMORY_INJECT_MAX_NOTES, REWRITE_AND_EXECUTE, SINGLE_PASS, SUBAGENT_DEFAULT_MAX_CONCURRENCY,
    SUBAGENT_MAX_SLOTS, SUBAGENT_MODE_AUTO, SUBAGENT_MODE_MANUAL, SUBAGENT_MODE_OFF,
    StoredProviderPreference, WorkflowDelegationProgress,
    attach_workflow_delegation_progress_on_conn, bot_flag_on_conn,
    bot_owner_only_reason_with_disabled_on_conn, bot_provider_preference_on_conn,
    bot_references_account_on_conn, bot_uses_auto_or_failover_pool_on_conn, bot_write_mode,
    canonical_approval_mode, format_memory_pack_entry, get_bot_on_conn, harness_is_direct_api,
    is_room_eligible_bot_fields, is_schedule_only_bot_fields, list_bot_chat_messages_on_conn,
    parse_bot_subagent_config_str, provider_account_is_direct_api_on_conn,
    row_to_workflow_run_json, stored_provider_preference_on_conn,
    validate_bot_exec_host_assignment_on_conn, wrap_untrusted_memory_pack,
};
pub use af_desk_db_core::ensure_bot_exec_host_local_ready_on_conn;

use crate::bot_turn_context::MemoryDeduperAdapter;
use crate::memory_scope::PriorInstructionUnit;
use crate::migrate::DeskDb;
use crate::projection::ProjectionReader;
use crate::settings::{
    DefaultProviderKind, default_settings_json, is_provider_disabled, read_disabled_providers,
    read_settings_json, resolve_default_provider_for_kind,
};

pub(crate) fn bot_owner_only_reason_on_conn(
    conn: &Connection,
    data_dir: Option<&Path>,
    bot_id: &str,
) -> Result<Option<OwnerOnlyReason>, DbError> {
    af_desk_db_bots::read_bots::bot_owner_only_reason_on_conn(
        conn,
        data_dir,
        bot_id,
        is_provider_disabled,
        read_disabled_providers,
    )
}

impl DeskDb {
    pub fn list_bots(&self) -> Result<Vec<Value>, DbError> {
        self.bots().list_bots()
    }

    pub fn list_bots_with_archived(&self, include_archived: bool) -> Result<Vec<Value>, DbError> {
        self.bots().list_bots_with_archived(include_archived)
    }

    pub fn get_bot(&self, bot_id: &str) -> Result<Value, DbError> {
        self.bots().get_bot(bot_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn bot_requires_owner_only_chat(&self, bot_id: &str) -> Result<bool, DbError> {
        self.bots().bot_requires_owner_only_chat(bot_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn get_bot_instructions_md(&self, bot_id: &str) -> Result<Option<String>, DbError> {
        self.bots().get_bot_instructions_md(bot_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn get_bot_execution_mode(&self, bot_id: &str) -> Result<String, DbError> {
        self.bots().get_bot_execution_mode(bot_id)
    }

    pub fn get_bot_provider_preference(
        &self,
        bot_id: &str,
    ) -> Result<Option<BotProviderPreference>, DbError> {
        self.bots().get_bot_provider_preference(bot_id)
    }

    pub fn get_bot_subagent_config(
        &self,
        bot_id: &str,
    ) -> Result<Option<BotSubagentConfig>, DbError> {
        self.bots().get_bot_subagent_config(bot_id)
    }

    pub fn get_bot_detail_payload(&self, bot_id: &str) -> Result<Value, DbError> {
        self.bots().get_bot_detail_payload(bot_id)
    }

    pub fn resolve_bot_project_dir(&self, bot_id: &str) -> Result<Option<PathBuf>, DbError> {
        self.bots().resolve_bot_project_dir(bot_id)
    }

    pub fn bot_owns_conversation(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<bool, DbError> {
        self.bots().bot_owns_conversation(bot_id, conversation_id)
    }

    pub fn list_prior_bot_chat_messages(
        &self,
        bot_id: &str,
        conversation_id: &str,
        before_seq: i64,
        limit: i64,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_prior_bot_chat_messages(bot_id, conversation_id, before_seq, limit)
    }

    pub fn list_bot_approvals(&self, bot_id: Option<&str>) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_approvals(bot_id)
    }

    pub fn list_bot_approvals_in_projects(
        &self,
        bot_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_bot_approvals_in_projects(bot_id, allowed_project_ids)
    }

    pub fn list_provider_bindings(&self) -> Result<Vec<Value>, DbError> {
        self.bots().list_provider_bindings()
    }

    pub fn list_bot_runs(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_runs(bot_id)
    }

    pub fn list_bot_pages(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_pages(bot_id)
    }

    pub fn get_bot_page(&self, bot_id: &str, page_id: &str) -> Result<Value, DbError> {
        self.bots().get_bot_page(bot_id, page_id)
    }

    pub fn list_bot_worktrees(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_worktrees(bot_id)
    }

    pub fn list_bot_skills(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_skills(bot_id)
    }

    pub fn list_bot_playbooks(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_playbooks(bot_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_bot_chat_messages(
        &self,
        bot_id: &str,
        conv_id: Option<&str>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_chat_messages(bot_id, conv_id)
    }

    pub fn list_bot_route_steps(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_route_steps(bot_id)
    }

    pub fn get_workflow_run_bot_id(&self, run_id: &str) -> Result<Option<String>, DbError> {
        self.bots().get_workflow_run_bot_id(run_id)
    }

    pub fn owning_bot_id(&self, kind: BotOwned, id: &str) -> Result<Option<String>, DbError> {
        self.bots().owning_bot_id(kind, id)
    }

    pub fn list_workflow_runs(&self, bot_id: Option<&str>) -> Result<Vec<Value>, DbError> {
        self.bots().list_workflow_runs(bot_id)
    }

    pub fn list_workflow_runs_in_projects(
        &self,
        bot_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_workflow_runs_in_projects(bot_id, allowed_project_ids)
    }

    pub fn list_workflow_steps(&self, run_id: &str) -> Result<Value, DbError> {
        self.bots().list_workflow_steps(run_id)
    }

    pub fn list_bot_watch_cursors(&self, bot_id: Option<&str>) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_watch_cursors(bot_id)
    }

    pub fn list_bot_watch_cursors_in_projects(
        &self,
        bot_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_bot_watch_cursors_in_projects(bot_id, allowed_project_ids)
    }

    pub fn list_exec_hosts(&self) -> Result<Vec<Value>, DbError> {
        self.bots().list_exec_hosts()
    }

    pub fn ensure_bot_exec_host_local_ready(&self, bot_id: &str) -> Result<String, DbError> {
        self.bots().ensure_bot_exec_host_local_ready(bot_id)
    }

    pub fn list_bot_channel_bindings(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_channel_bindings(bot_id)
    }

    pub fn list_bot_channel_bindings_by_connector_id(
        &self,
        connector_id: &str,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_bot_channel_bindings_by_connector_id(connector_id)
    }

    fn projection_default_provider(&self) -> String {
        let settings = self
            .data_dir()
            .map(read_settings_json)
            .unwrap_or_else(default_settings_json);
        resolve_default_provider_for_kind(DefaultProviderKind::Bot, &settings)
    }

    fn mcp_entry_default_provider(&self, data_dir: Option<&Path>) -> String {
        let settings = data_dir
            .or_else(|| self.data_dir())
            .map(read_settings_json)
            .unwrap_or_else(default_settings_json);
        resolve_default_provider_for_kind(DefaultProviderKind::Session, &settings)
    }

    pub fn list_harness_progress(
        &self,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        let proj_conn = self
            .data_dir()
            .and_then(|dir| ProjectionReader::for_data_dir(dir).open_readonly());
        let default_provider = self.projection_default_provider();
        self.bots().list_harness_progress_with_projection(
            allowed_project_ids,
            proj_conn.as_ref(),
            &default_provider,
        )
    }

    pub fn get_harness_progress(
        &self,
        run_id: &str,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Value, DbError> {
        let proj_conn = self
            .data_dir()
            .and_then(|dir| ProjectionReader::for_data_dir(dir).open_readonly());
        let default_provider = self.projection_default_provider();
        self.bots().get_harness_progress_with_projection(
            run_id,
            allowed_project_ids,
            proj_conn.as_ref(),
            &default_provider,
        )
    }

    pub fn list_bot_routines(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_routines(bot_id)
    }

    pub fn list_all_bot_routines(&self) -> Result<Vec<Value>, DbError> {
        self.bots().list_all_bot_routines()
    }

    pub fn list_all_bot_routine_runs(
        &self,
        since_ms: i64,
        until_ms: i64,
        limit: usize,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_all_bot_routine_runs_in_projects(since_ms, until_ms, None, limit)
    }

    pub fn list_all_bot_routine_runs_in_projects(
        &self,
        since_ms: i64,
        until_ms: i64,
        allowed_project_ids: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<Value>, DbError> {
        self.bots().list_all_bot_routine_runs_in_projects(
            since_ms,
            until_ms,
            allowed_project_ids,
            limit,
        )
    }

    pub fn list_active_bot_routine_runs(
        &self,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_active_bot_routine_runs(allowed_project_ids)
    }

    pub fn has_active_bot_routine_run(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<bool, DbError> {
        self.bots().has_active_bot_routine_run(bot_id, routine_id)
    }

    pub fn list_qa_evidence(
        &self,
        project_id: Option<&str>,
        run_id: Option<&str>,
        layer: Option<&str>,
        project_visible: impl Fn(&str) -> bool,
    ) -> Result<Vec<Value>, DbError> {
        self.bots()
            .list_qa_evidence(project_id, run_id, layer, project_visible)
    }

    pub fn find_qa_evidence_id(
        &self,
        matches: impl Fn(&str) -> bool,
    ) -> Result<Option<String>, DbError> {
        self.bots().find_qa_evidence_id(matches)
    }

    pub fn get_qa_evidence(&self, evidence_id: &str) -> Result<Option<Value>, DbError> {
        self.bots().get_qa_evidence(evidence_id)
    }

    pub fn list_bot_memory_notes(
        &self,
        bot_id: &str,
        include_inactive: bool,
    ) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_memory_notes(bot_id, include_inactive)
    }

    pub fn build_bot_memory_pack(
        &self,
        bot_id: &str,
        now_override: Option<i64>,
        token_cap_override: Option<i64>,
    ) -> Result<Value, DbError> {
        let mut deduper = MemoryDeduperAdapter::new(&[]);
        self.bots()
            .build_bot_memory_pack(bot_id, now_override, token_cap_override, &mut deduper)
    }

    pub fn build_bot_memory_pack_scoped(
        &self,
        bot_id: &str,
        now_override: Option<i64>,
        token_cap_override: Option<i64>,
        allowed_scopes: Option<&std::collections::HashSet<String>>,
        prior_units: &[PriorInstructionUnit],
    ) -> Result<Value, DbError> {
        let mut deduper = MemoryDeduperAdapter::new(prior_units);
        self.bots().build_bot_memory_pack_scoped(
            bot_id,
            now_override,
            token_cap_override,
            allowed_scopes,
            &mut deduper,
        )
    }

    pub fn verify_bot_run_event_chain(&self, run_id: &str) -> Result<Value, DbError> {
        self.bots().verify_bot_run_event_chain(run_id)
    }

    pub fn list_bot_tool_intents(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_tool_intents(bot_id)
    }

    pub fn get_bot_tool_receipt(&self, call_id: &str) -> Result<Value, DbError> {
        self.bots().get_bot_tool_receipt(call_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_bot_skill_promotion_sources(
        &self,
        staging_id: &str,
    ) -> Result<Vec<String>, DbError> {
        self.bots().list_bot_skill_promotion_sources(staging_id)
    }

    pub fn list_bot_integrations(
        &self,
        bot_id: &str,
        data_dir: Option<&Path>,
    ) -> Result<Value, DbError> {
        let default_mcp_provider = self.mcp_entry_default_provider(data_dir);
        self.bots()
            .list_bot_integrations(bot_id, data_dir, &default_mcp_provider)
    }

    pub fn preview_mcp_servers(
        &self,
        data_dir: &Path,
        project_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<Vec<Value>, DbError> {
        let default_mcp_provider = self.mcp_entry_default_provider(Some(data_dir));
        self.bots()
            .preview_mcp_servers(data_dir, project_id, bot_id, &default_mcp_provider)
    }
}
