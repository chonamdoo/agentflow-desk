#![forbid(unsafe_code)]

use std::ops::Deref;
use std::path::Path;

use af_desk_db_core::models::{InboxItemRecord, SessionRecord};
use af_desk_db_core::{BotRuntimeSelection, DbError, DbHandle, ProtectedLoginDirs};
use rusqlite::Connection;
use serde_json::Value;

use crate::bot_policy::{AutonomyLevel, PolicyDecision};

pub type GetInboxItemFn = fn(&Connection, &str) -> Result<InboxItemRecord, DbError>;
pub type GetSessionFn = fn(&Connection, &str) -> Result<SessionRecord, DbError>;
pub type BotRuntimeSelectionFn = fn(&Connection, &str) -> Result<BotRuntimeSelection, DbError>;
pub type IsProviderDisabledFn = fn(&str, &[String]) -> bool;
pub type ReadDisabledProvidersFn = fn(&Path) -> Vec<String>;
pub type RejectPersonalActionFn = fn(&Connection, &str, &str, i64) -> Result<(), DbError>;
pub type ApplyWorkAnswerFn = fn(&Connection, &str, &str, &Value) -> Result<(), DbError>;
pub type InvalidatePersonalDefinitionFn =
    fn(&Connection, &str, &str, Option<&str>) -> Result<(), DbError>;
pub type EvaluateAfDelegationPolicyFn =
    fn(&Connection, &str, &str, bool, Option<AutonomyLevel>) -> Result<PolicyDecision, DbError>;
pub type SpillOversizedToolEventsFn =
    fn(&Connection, &str, &str, &mut [Value]) -> Result<bool, DbError>;
pub type ExpireSessionToolApprovalsOnEstopFn =
    fn(&Connection, &str) -> Result<Vec<String>, DbError>;
pub type SyncItemSearchByIdFn = fn(&Connection, &str, &str) -> Result<(), DbError>;

#[derive(Clone, Copy)]
pub struct BotsDeps {
    pub get_inbox_item: GetInboxItemFn,
    pub get_session: GetSessionFn,
    pub bot_runtime_selection: BotRuntimeSelectionFn,
    pub is_provider_disabled: IsProviderDisabledFn,
    pub read_disabled_providers: ReadDisabledProvidersFn,
    pub tombstone_if_purging: fn(&Connection, &str) -> Result<bool, DbError>,
    pub reject_personal_action: RejectPersonalActionFn,
    pub apply_work_answer: ApplyWorkAnswerFn,
    pub work_request_prefix: &'static str,
    pub invalidate_personal_definition: InvalidatePersonalDefinitionFn,
    pub evaluate_af_delegation_policy: EvaluateAfDelegationPolicyFn,
    pub spill_oversized_tool_events: SpillOversizedToolEventsFn,
    pub stop_limit_resumes_on_estop: fn(&Connection) -> Result<(), DbError>,
    pub record_stop_for_estop: fn(&Connection, &str) -> Result<(), DbError>,
    pub revoke_pending_personal_actions_on_estop: fn(&Connection, i64) -> Result<(), DbError>,
    pub expire_pending_session_tool_approvals_on_estop: ExpireSessionToolApprovalsOnEstopFn,
    pub sync_item_search_by_id: SyncItemSearchByIdFn,
    pub verify_connector_owner: fn(&Connection, &str) -> Result<(), DbError>,
    pub protected_login_dirs: Option<ProtectedLoginDirs>,
}

pub struct BotsDb<'a> {
    pub handle: &'a DbHandle,
    pub deps: BotsDeps,
}

impl<'a> BotsDb<'a> {
    pub fn new(handle: &'a DbHandle, deps: BotsDeps) -> Self {
        Self { handle, deps }
    }
}

impl Deref for BotsDb<'_> {
    type Target = DbHandle;

    fn deref(&self) -> &DbHandle {
        self.handle
    }
}

pub struct BotMemoryNoteRef<'a> {
    pub bot_id: &'a str,
    pub note_id: &'a str,
    pub rev: i64,
    pub title: &'a str,
    pub body: &'a str,
    pub body_sha256: &'a str,
    pub provenance: &'a str,
    pub source_ref: Option<&'a str>,
    pub scope_ref: Option<&'a str>,
}

pub struct PreparedBotMemoryNote {
    pub title: String,
    pub body: String,
}

pub trait BotMemoryDeduper {
    fn prepare_note(&mut self, candidate: &BotMemoryNoteRef<'_>) -> Option<PreparedBotMemoryNote>;
    fn accept_note(&mut self, note: &PreparedBotMemoryNote);
}

pub mod af_delegations;
pub mod automation_guards_pr_feedback;
pub mod bot_answer_source;
pub mod bot_approvals;
pub mod bot_browser_db;
pub mod bot_capability_switches;
pub mod bot_dashboard;
pub mod bot_genui;
pub mod bot_home_skills;
pub mod bot_knowledge_folders;
pub mod bot_policy;
pub mod bot_restart_continue;
pub mod bot_result_checklists;
pub mod bot_skills_tone;
pub mod bot_templates;
pub mod bot_turn_context;
pub mod bot_workflows;
pub mod document_drafts;
pub mod project_improvement;
pub mod read_bots;
pub mod routine_failure_notice;
pub mod skill_release;
pub mod skill_script_approvals;
pub mod tool_schema;
pub mod work_board;
pub mod workflow_routine_webhook;
pub mod workflow_trials;
pub mod write_bots;

#[cfg(test)]
mod bot_policy_tests;
