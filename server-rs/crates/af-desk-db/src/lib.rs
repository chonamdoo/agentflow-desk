#![forbid(unsafe_code)]

pub mod af_attach_worker_sessions;
pub mod af_delegations;
pub mod approved_recall;
pub mod archived_turns;
pub mod automation_guards_pr_feedback;
pub mod automations_schedule;
pub mod bot_answer_source;
pub mod bot_approvals;
pub mod bot_browser_db;
pub mod bot_dashboard;
pub mod bot_genui;
pub mod bot_home_skills;
pub mod bot_knowledge_folders;
pub mod bot_policy;
pub mod bot_restart_continue;
pub mod bot_result_checklists;
pub mod bot_skill_health;
pub mod bot_skills_tone;
pub mod bot_templates;
pub mod bot_turn_context;
pub mod bot_workflows;
pub mod budget_alerts;
pub mod workflow_trials;
pub use af_desk_db_usage::budget_periods;
pub mod channel_pairings;
pub mod channel_tickets;
pub mod completion_checks;
pub mod connectors;
pub mod context_handoff;
pub mod conversation_quotes;
pub mod conversation_recall;
pub mod decision_metrics;
pub mod derived_sessions;
pub mod direct_api_binding;
pub mod direct_api_ledger;
pub mod doctor_probe;
pub mod estop_retirement;
pub mod external_paired_bots;
pub mod factory;
pub mod factory_duration;
pub mod held_queue;
pub mod history_paging;
pub mod human_checks;
pub mod idle_compaction;
pub mod limit_resume;
pub mod lsp_install_intents;
pub mod material_refs;
pub mod memory_restore_review;
pub mod memory_scope;
pub mod migrate;
pub mod mobile_push;
pub mod secret_requests;
pub use af_desk_db_core::models;
pub mod multi_account;
pub mod outbound_send_outcomes;
mod personal_access;
pub mod personal_assist;
pub mod personal_connections;
pub mod personal_drafts;
pub mod personal_host;
pub mod personal_oauth;
pub mod personal_safety;
pub mod personal_web_sessions;
pub mod pm_swarm;
pub mod pm_wake;
pub mod post_merge_watch;
pub mod project_brief_read;
pub use af_desk_db_base::project_config;
pub mod projection;
pub mod projection_writer;
pub mod qa_nodes_leases;
pub mod qa_oncall_repro;
pub mod qa_summary_read;
pub mod read;
pub mod read_bots;
pub mod remote_trust;
pub mod restart_continue;
mod restart_cut;
mod role_sessions;
pub mod room_summary;
pub mod rooms;
pub use af_desk_db_core::search_index;
pub mod self_improvement;
pub mod session_cli_processes;
pub mod session_flow;
pub mod session_lifecycle;
pub mod session_purge;
pub use af_desk_db_sessions::session_schedules;
pub mod session_team;
pub mod session_todos;
pub mod session_tool_approvals;
#[path = "settings_facade.rs"]
pub mod settings;
pub mod team_budget;
pub(crate) use af_desk_db_base::settings_contract;
pub(crate) mod settings_names;
pub mod skill_release;
pub mod skill_script_approvals;
pub mod starter_issues;
pub mod storage_maintenance;
pub mod subagent_stop;
pub mod telegram_receive;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod tool_call_items;
pub mod tool_schema;
pub mod turn_results;
pub use af_desk_db_core::types;
pub use af_desk_db_core::validation;
#[cfg(test)]
mod af_delegations_tests;
#[cfg(test)]
mod bot_workflows_tests;
#[cfg(test)]
mod personal_assist_tests;
#[cfg(test)]
mod personal_connections_actions_tests;
#[cfg(test)]
mod personal_safety_tests;
#[cfg(test)]
mod session_lifecycle_tests;
#[cfg(test)]
mod session_purge_tests;
#[cfg(test)]
mod session_tool_approvals_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod starter_issues_tests;
#[cfg(test)]
mod tool_call_items_tests;
pub mod work_board;
pub mod work_items;
#[cfg(test)]
mod work_items_tests;
pub mod workflow_routine_webhook;
pub mod worktree_claims;
#[cfg(test)]
mod worktree_claims_tests;
pub mod write;
pub mod write_bots;
pub mod write_realtime;
pub mod write_sessions;
pub mod write_usage;

pub use af_delegations::{
    AF_DELEGATION_STATUS_CANCELLED, AF_DELEGATION_STATUS_DONE_VERIFIED,
    AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_NEEDS_YOU, AF_DELEGATION_STATUS_PENDING,
    AF_DELEGATION_STATUS_RUNNING, AF_DELEGATION_STATUS_SUBMITTED, AfDelegationApprovalConsume,
    AfDelegationCompletion, AfDelegationRecord, AfDelegationSubmitState, AfRunSeal,
    CreateAfDelegationInput, UpdateAfDelegationStatusInput, WorkflowAfCompletionEvidence,
    af_delegate_payload_sha256, is_terminal_af_delegation_status, is_valid_af_delegation_status,
};
pub use af_desk_db_core::DbError;
pub use af_desk_db_core::DbHandle;
pub use automation_guards_pr_feedback::{
    AUTOMATION_ADMISSION_RELEASED, AUTOMATION_ADMISSION_RESERVED, AUTOMATION_ADMISSION_WAITING,
    AdvanceAutomationCursorRequest, AdvanceAutomationCursorResult, AutomationAdmissionAudit,
    AutomationAdmissionMode, AutomationAdmissionOutcome, AutomationAdmissionRequest,
    AutomationGuardAdmissionStore, AutomationGuardDenyReason, AutomationReservationReleaseReport,
    AutomationScheduleCursorRecord, BindSessionPrLinkInput, MAX_PR_FEEDBACK_NOTIFICATIONS_PER_PR,
    SessionPrFeedbackCategory, SessionPrFeedbackDeliveryRecord, SessionPrFeedbackInput,
    SessionPrFeedbackOutcome, SessionPrFeedbackStore, SessionPrLinkRecord,
};
pub use bot_approvals::{
    AttachPendingApprovalMetaInput, BotApprovalCardsResult, ConsumeLiveSessionQuestionInput,
    ConsumedLiveSessionQuestion, CreateLiveSessionQuestionInput, DenyBotApprovalInput,
    LiveSessionQuestionCreated,
};
pub use bot_knowledge_folders::{
    BotKnowledgeFolderView, CreateKnowledgeFolderInput, ERR_INVALID_KNOWLEDGE_FOLDER,
    ERR_INVALID_KNOWLEDGE_FOLDER_ACCESS, ERR_KNOWLEDGE_FOLDER_CONFLICT,
    ERR_KNOWLEDGE_FOLDER_NOT_FOUND, KNOWLEDGE_ACCESS_NONE, KNOWLEDGE_ACCESS_READ_ONLY,
    KNOWLEDGE_ACCESS_READ_WRITE, KnowledgeFolderBindingRecord, KnowledgeFolderRecord,
    RecordKnowledgeFolderWriteEventInput, UpdateKnowledgeFolderInput,
    UpsertKnowledgeFolderBindingInput, is_valid_binding_access, is_valid_default_access,
    is_valid_knowledge_folder_id,
};
pub use bot_result_checklists::{
    BotResultChecklistItemRecord, BotResultChecklistResponse,
    ERR_CHECKLIST_APPROVAL_BLOCK_CONFLICT, ERR_CHECKLIST_CONVERSATION_MISMATCH,
    ERR_INVALID_CHECKLIST_INPUT, MAX_CHECKLIST_ID_LEN, MAX_CHECKLIST_ITEMS_PER_BLOCK,
    UpsertBotResultChecklistItemInput, is_valid_checklist_id,
};
pub use bot_skill_health::{
    BOT_SKILL_HEALTH_SCHEMA_VERSION, BotHealthEntry, BotHealthStatus, BotSkillHealthSummary,
    BotSkillHealthTotals, DEFAULT_HEALTH_WINDOW_DAYS, MAX_HEALTH_WINDOW_DAYS,
    MIN_HEALTH_WINDOW_DAYS, SkillHealthEntry, clamp_health_window_days, classify_bot_health,
    compute_cache_hit_ratio, load_bundled_skill_ids,
};
pub use bot_skills_tone::{BotToneFile, ImportBotSkillFile, ImportBotSkillInput};
pub use bot_workflows::{
    WorkflowAfDelegationInput, WorkflowAfDelegationLink, WorkflowAfDelegationStarted,
    WorkflowDelegationAdvance,
};
pub use channel_pairings::{
    CHANNEL_ALLOWED_SCOPES, CHANNEL_PROVIDERS, ChannelPairingsList, ConfirmChannelPairingInput,
    CreateChannelPairingRequestInput, DEFAULT_PAIRING_TOKEN_TTL_MS, DEFAULT_PENDING_PAIRING_TTL_MS,
    MAX_CONFIRM_ATTEMPTS, MAX_PAIRING_TOKEN_TTL_MS, MAX_PENDING_PAIRING_TTL_MS,
    MIN_PAIRING_TOKEN_TTL_MS, MIN_PENDING_PAIRING_TTL_MS, PairedChannelRecord,
    PendingChannelPairingRecord, ct_eq_hex_64,
};
pub use channel_tickets::{
    AnswerNeedsYouRunInput, BotActionTicketRecord, ChannelActionTicketRecord,
    CreateChannelTicketInput, DEFAULT_BOT_TICKET_TTL_MS, DEFAULT_CHANNEL_TICKET_TTL_MS,
    IssueBotActionTicketInput,
};
pub use completion_checks::{
    AutoTurnEnd, AutoTurnGate, BootReconcileReport, COMPLETION_CHECK_ITEM_KIND,
    COMPLETION_CHECK_MAX_RETURNS, COMPLETION_CHECK_TURN_KIND, COMPLETION_CHECK_USAGE_ORIGIN,
    CompletionCheckChainRecord, CompletionCheckClose, CompletionCheckFailureSummary,
    CompletionCheckLastResult, CompletionCheckPendingMeta, CompletionCheckSetting,
    CreateCompletionCheckChainInput, DETAIL_AUTO_RETRY_OFF, DETAIL_CHECK_GROUP_UNVERIFIED,
    DETAIL_ESTOP_ACTIVE, DETAIL_QUEUED_TURN_MISSING, DETAIL_UNATTENDED_WRITE_UNAVAILABLE,
    EnqueueRetryTurnInput, EnqueueRetryTurnOutcome, InterruptedCompletionCheck,
    QueuedAutoTurnRecovery, SessionRetryChoice, StoredCheckProcessIdentity,
    TryStartAutoTurnOutcome, TryStartCheckOutcome, build_completion_check_item_json,
    can_session_run_checks, check_command_str, check_effective_timeout_sec, compute_commands_hash,
    read_project_completion_checks_setting, session_retry_choice,
    validate_completion_checks_setting,
};
pub use connectors::{
    CONNECTOR_PLAIN_FIELDS, CONNECTOR_STATES, CONNECTOR_TRANSPORT_MODES, ClaimOutboundSendInput,
    ConnectorRuntimePatch, ConnectorRuntimeRecord, CreateOutboundSendApprovalInput,
    EXTERNAL_CONNECTOR_KINDS, OUTBOUND_APPROVAL_TTL_MS, OutboundSendApprovalRecord,
    OutboundSendPreviewData, compute_outbound_send_payload_sha256, default_transport_mode_for_kind,
    is_secret_key_name, is_valid_connector_id, is_valid_connector_kind, millis_to_iso_utc,
    normalize_connector_allowlist, scrub_secret_keys_from_value,
};
pub use direct_api_binding::{
    DirectApiBindingAuthorization, DirectApiBindingSnapshot, DirectApiBindingStore,
};
pub use direct_api_ledger::{
    DIRECT_API_BINDING_CHANGED, DIRECT_API_BUDGET_EXCEEDED, DIRECT_API_BUDGET_UNAVAILABLE,
    DIRECT_API_CALL_CONFLICT, DIRECT_API_INVALID_BUDGET, DIRECT_API_INVALID_INPUT,
    DIRECT_API_PRICING_UNAVAILABLE, DIRECT_API_RELEASE_FORBIDDEN, DIRECT_API_SETTLEMENT_CONFLICT,
    DirectApiBudgetSnapshot, DirectApiCallId, DirectApiCallLedger, DirectApiCallRecord,
    DirectApiCallStatus, DirectApiReleaseReason, DirectApiReservation, DirectApiReserveOutcome,
    DirectApiSendPermit, DirectApiSettleOutcome, DirectApiSettlement, DirectApiTokenRates,
    DirectApiTokenUsage, MICRO_USD_PER_USD,
};
pub use doctor_probe::{
    DbProbeReport, DoctorMetadataSnapshot, DoctorObservedTableCounts, DoctorStorageStats,
    DoctorTableCounts, probe_readonly,
};
pub use external_paired_bots::{
    EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID, EXTERNAL_PAIRED_BOT_STATUS_ACTIVE,
    EXTERNAL_PAIRED_BOT_STATUS_REVOKED, EXTERNAL_PAIRED_BOT_TOKEN_ACCESS,
    EXTERNAL_PAIRED_BOT_TOKEN_REFRESH, ExternalPairedBotCodeRow, ExternalPairedBotRow,
    ExternalPairedBotSnapshot, ExternalPairedBotTokenRow,
};
pub use factory::{
    FACTORY_AUTONOMY_MODES, is_factory_autonomy_mode, normalize_factory_autonomy_mode,
};
pub use held_queue::{
    HELD_MESSAGES_PENDING_CODE, HELD_REASON_PHONE_ACCESS_CHANGED, HELD_REASON_SESSION_ARCHIVED,
    HELD_STATE_ARCHIVED_LEFTOVER, HELD_STATE_HELD, OWNER_REQUIRED_BEHIND_HELD_MESSAGE,
    OWNER_REQUIRED_EDIT_MESSAGE, OWNER_REQUIRED_HELD_MESSAGE, PreStartTurnOutcome,
    QueuedTurnPosition, VerifiedSenderDevice, held_inbox_id, is_held_inbox_id,
};
pub use lsp_install_intents::{
    ConsumeLspInstallCasInput, LspInstallCasOutcome, StoredLspInstallIntent,
};
pub use migrate::{DeskDb, ProtectedLoginDirs};
pub use models::*;
pub use multi_account::{
    AccountAuditInput, AccountAuditRecord, AccountImpactAutomation, AccountImpactBlockingWork,
    AccountImpactCapabilities, AccountImpactPreservedRecords, AccountImpactProject,
    AccountImpactScheduledJob, AccountImpactSummary, MAX_ACCOUNT_DISPLAY_ALIAS_CHARS,
    default_account_display_label,
};
pub use pm_swarm::coordination::{
    ClaimPmCoordinationInput, DispatchPmCoordinationInput, PmCoordinationClaim,
    PmCoordinationClaimOutcome, PmCoordinationSettleOutcome, PmCoordinationStatus, PmCoordinator,
    SettlePmCoordinationInput,
};
pub use pm_swarm::work::{
    COMPOSITION_CHANGED, DeleteWork, NewPmWorkTask, NewWorkRequest, PAUSED_BY_BUDGET,
    PAUSED_BY_INTERRUPT, PAUSED_BY_RESTART, PAUSED_BY_USER, PmAnswerSummary, PmWorkParentTarget,
    PmWorkPlanInput, PmWorkRunFailedItem, PmWorkTask, RefusalReach, START_FAILED,
    TEAM_COMMAND_TASK_KIND, WORK_REQUEST_PREFIX, WORK_RUN_FAILED_SUFFIX, WORK_SESSION_PURPOSE,
    WorkCompletion, WorkMessage, WorkOption, WorkOwnerMessage, WorkRequest, WorkRequestPhase,
    WorkRequestType, WorkRunFailedTarget, WorkSendChannel, WorkSendOutcome, WorkSessionNotes,
    WorkTurn, parse_work_run_failed_inbox_id, work_run_failed_inbox_id,
};
pub use pm_swarm::{
    BindingStatus, ConsumedHomeBinding, HomeTargetBinding, NewHomeTargetBinding, NewPmSwarmSlice,
    PmSwarmNote, PmSwarmPlan, PmSwarmSlice, RoleTurnGuard, SliceMode, SliceProvenance, SliceState,
    plan_slice_request_id, slice_attempt_for_plan, slice_ref_for_plan,
};
pub use project_brief_read::{
    ProjectQaReadAccess, ScopedOpenInboxItem, ScopedProjectQaBrief, ScopedProjectQaOutcome,
    SealedAfRunReceiptInfo, resolve_bot_project_readable_ids,
};
pub use projection::{
    ProjectedNeedsYouRun, ProjectionPrShaLookup, ProjectionReader, state_roots_differ,
};
pub use projection_writer::{ProjectionApplyReport, ProjectionWriter};
pub use read::DEFAULT_USAGE_PRICES_AS_OF;
pub use read_bots::{BotOwned, WorkflowDelegationProgress};
pub use rusqlite;
pub use session_todos::{
    ERR_TODO_IDEMPOTENCY_MISMATCH, ERR_TODO_INVALID_INTEGER, ERR_TODO_INVALID_PERSISTED_STATE,
    ERR_TODO_PARENT_NOT_FOUND, ERR_TODO_PERMISSION_CHANGED, ERR_TODO_READ_DISABLED,
    ERR_TODO_REVISION_CONFLICT, ERR_TODO_SESSION_ARCHIVED, ERR_TODO_SINGLE_WRITER_CONFLICT,
    ERR_TODO_SPLIT_PARENT_CHILD_OVERLAP, ERR_TODO_TOO_MANY_ENTRIES, ERR_TODO_WRITE_DISABLED,
    SESSION_TODO_HISTORY_DEFAULT_LIMIT, SESSION_TODO_HISTORY_MAX_LIMIT, SessionTodoEntryTimestamps,
    SessionTodoHistoryEntry, SessionTodoState, SessionTodosStore, TodoPlanApplyOutcome,
    is_non_user_started_by,
};
pub use session_tool_approvals::{
    ConsumeSessionToolApprovalInput, CreateSessionToolApprovalInput,
    DecideSessionToolApprovalInput, SessionToolApprovalRecord, TOOL_APPROVAL_DECISION_APPROVE,
    TOOL_APPROVAL_DECISION_DENY, TOOL_APPROVAL_STATUS_APPROVED, TOOL_APPROVAL_STATUS_CONSUMED,
    TOOL_APPROVAL_STATUS_DENIED, TOOL_APPROVAL_STATUS_EXPIRED, TOOL_APPROVAL_STATUS_PENDING,
    ToolApprovalRiskLevel, compute_tool_action_hash,
};
pub use settings::{
    ACCOUNT_FAILOVER_MAX_BACKUPS, ACCOUNT_FAILOVER_PROVIDERS, AccountFailoverSettingsData,
    CLI_AUTO_UPDATE_PROVIDERS, CLI_DEFAULT_MODEL_TOKEN, DefaultProviderKind, KNOWN_PROVIDER_IDS,
    PROVIDER_ALLOWLIST_MAX_ENTRIES, ProviderAccountFailoverPolicy, ProviderAllowlistEntry,
    ProviderAllowlistTruncation, ProviderPolicySeed, ResolvedCompactionThreshold,
    SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY, SETTINGS_SCHEMA_VERSION,
    SelfImprovementSettingsData, SessionAutoCompactOverride, SessionsSettingsData, SettingsData,
    SettingsWriter, TokenSaverLevel, WorktreesSettingsData, check_endpoint_url_against_hosts,
    fair_share_provider_allowlist, is_known_provider_id, is_provider_disabled, is_setup_completed,
    is_valid_http_endpoint_host, normalize_autonomy_level, normalize_provider_id,
    parse_session_auto_compact_override, read_account_failover_settings,
    read_account_failover_settings_from_dir, read_automations_enabled, read_blackbox_models,
    read_desktop_keep_awake, read_disabled_providers, read_global_auto_compact_threshold_percent,
    read_http_endpoint_hosts, read_mcp_remote_registry_hosts, read_mobile_allow_account_management,
    read_mobile_allow_account_management_from_dir, read_mobile_allow_conversation_account_switch,
    read_mobile_allow_conversation_account_switch_from_dir, read_mobile_allow_secret_requests,
    read_mobile_allow_secret_requests_from_dir, read_owner_autonomy_cap,
    read_project_settings_entry, read_provider_allowlist, read_provider_cli_auto_update_enabled,
    read_provider_cli_auto_update_map, read_provider_default_model, read_provider_default_models,
    read_self_improvement_settings, read_sessions_settings, read_settings_json,
    read_settings_schema_version, read_theme_mode, read_token_saver_level, read_ui_locale,
    read_unattended_autonomy_cap, read_worktrees_settings, resolve_default_provider_for_kind,
    resolve_effective_compaction_threshold, resolve_enabled_provider,
    resolve_known_model_context_window, resolve_session_body_with_enabled_provider,
};
pub use settings_names::{validate_usage_budget, validate_usage_percent, validate_usage_price};
pub use starter_issues::{
    DEFAULT_STARTER_ISSUES_LIMIT, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
    MAX_STARTER_ISSUE_TITLE_CHARS, MAX_STARTER_ISSUES_LIMIT, StarterAfFailureSignal,
    StarterIssueItem, StarterIssueLinkSource, StarterIssueReasonKind,
    StarterIssueRevalidationResponse, StarterIssueRevalidationStatus, StarterIssuesListResponse,
    StarterIssuesStatus, sanitize_plain_text_title,
};
pub use subagent_stop::{InsertSubagentStopParams, SubagentStopRecord, SubagentStopState};
pub use types::{BotConversationResumeLease, BotMessagePhase, BotResumeRotation};
pub use validation::{
    MAX_CONCURRENT_JOBS_CAP, MAX_PAGE_LIMIT, build_utf8_safe_snippet, clamp_page_limit,
    truncate_preview_ellipsis, truncate_utf8_bytes, truncate_utf8_chars, validate_calendar_date,
    validate_clock_time, validate_schedule_payload_dates, validate_strict_datetime,
};
pub use work_items::{
    ERR_EVIDENCE_REQUIRED_FOR_COMPLETION, ERR_MCP_CONSTRAINT_IMMUTABLE,
    ERR_MCP_TERMINAL_STATUS_LOCKED, ERR_MCP_USER_CONFIRMED_FORBIDDEN, ERR_MCP_USER_ONLY_STATUS,
    ERR_SESSION_ARCHIVED, ERR_WORK_ITEM_CONSTRAINT_TOO_LONG, ERR_WORK_ITEM_EVIDENCE_TOO_LONG,
    ERR_WORK_ITEM_HUMAN_PROTECTED, ERR_WORK_ITEM_LIMIT_EXCEEDED, ERR_WORK_ITEM_REVISION_CONFLICT,
    ERR_WORK_ITEM_TITLE_TOO_LONG, ERR_WORK_ITEMS_BATCH_EMPTY, MAX_WORK_ITEMS_PER_SESSION,
    SessionWorkItemDoneReport, SessionWorkItemProtectionRecord, SessionWorkItemRecord,
    TransitionSessionWorkItemInput, UpsertSessionWorkItemInput, UpsertSessionWorkItemOutcome,
    WORK_ITEM_STATUS_BLOCKED, WORK_ITEM_STATUS_DROPPED_BY_USER, WORK_ITEM_STATUS_IN_PROGRESS,
    WORK_ITEM_STATUS_OPEN, WORK_ITEM_STATUS_VERIFIED_DONE, WORK_ITEM_USER_CONFIRMED_EVIDENCE,
    WorkItemActor,
};
pub use workflow_routine_webhook::{
    BotWorkflowModelHandoffStore, BotWorkflowTriggerDedupStore, ClaimPendingWebhookBotWakesInput,
    ClaimRoutineWakeSlotInput, ClaimWorkflowModelHandoffInput, ClaimWorkflowTriggerInput,
    ClaimedWorkflowModelHandoff, CompleteWebhookBotWakeInput, FailWebhookBotWakeInput,
    FailWorkflowModelHandoffInput, FinishWorkflowModelHandoffInput,
    FinishWorkflowModelHandoffOutcome, ModelHandoffKind, ModelHandoffReviewVerdict,
    RoutineCursorAdvance, RoutineWakeClaimOutcome, RoutineWakeCursorRecord, RoutineWakeCursorStore,
    WebhookBotWakeEnqueueOutcome, WebhookBotWakeJobRecord, WebhookBotWakeStore,
    WebhookDeliveryWakeInput, WorkflowModelHandoffClaimRecord, WorkflowTriggerClaimOutcome,
    WorkflowTriggerFiringRecord, WorkflowTriggerKind,
};

fn record_stop_for_estop_adapter(tx: &rusqlite::Connection, now_rfc: &str) -> Result<(), DbError> {
    completion_checks::record_stop_for_estop_on_conn(tx, now_rfc).map(|_| ())
}

fn expire_pending_session_tool_approvals_on_estop_adapter(
    tx: &rusqlite::Connection,
    now_rfc: &str,
) -> Result<Vec<String>, DbError> {
    let expired_rows = session_tool_approvals::expire_pending_session_tool_approvals_on_conn(
        tx,
        true,
        "estop_active",
        now_rfc,
    )?;
    let mut ids = Vec::with_capacity(expired_rows.len());
    for rec in &expired_rows {
        let payload = session_tool_approvals::session_tool_approval_resolved_event_payload(rec);
        af_desk_db_core::append_event_on_conn(
            tx,
            Some(&rec.session_id),
            "session.tool_approval.resolved",
            &payload,
        )?;
        ids.push(rec.approval_id.clone());
    }
    Ok(ids)
}

pub(crate) fn bots_deps(
    protected_login_dirs: Option<af_desk_db_core::ProtectedLoginDirs>,
) -> af_desk_db_bots::BotsDeps {
    af_desk_db_bots::BotsDeps {
        get_inbox_item: read::get_inbox_item_on_conn,
        get_session: af_desk_db_sessions::session_read::get_session_on_conn,
        bot_runtime_selection: direct_api_binding::bot_runtime_selection_on_conn,
        is_provider_disabled: settings::is_provider_disabled,
        read_disabled_providers: settings::read_disabled_providers,
        tombstone_if_purging: storage_maintenance::tombstone_if_bot_conversation_purging,
        reject_personal_action:
            personal_connections::actions::reject_personal_action_for_approval_on_tx,
        apply_work_answer: pm_swarm::work::apply_work_answer_on_conn,
        work_request_prefix: WORK_REQUEST_PREFIX,
        invalidate_personal_definition: bot_workflows::personal::invalidate_definition,
        evaluate_af_delegation_policy: rooms::evaluate_af_delegation_policy_on_conn,
        spill_oversized_tool_events: history_paging::spill_oversized_tool_events_on_conn,
        stop_limit_resumes_on_estop: limit_resume::stop_limit_resumes_on_estop_on_conn,
        record_stop_for_estop: record_stop_for_estop_adapter,
        revoke_pending_personal_actions_on_estop:
            personal_connections::actions::revoke_pending_personal_actions_on_estop_on_tx,
        expire_pending_session_tool_approvals_on_estop:
            expire_pending_session_tool_approvals_on_estop_adapter,
        sync_item_search_by_id: write_sessions::sync_item_search_by_id_on_conn,
        verify_connector_owner: personal_connections::verify_connector_owner,
        protected_login_dirs,
    }
}

impl DeskDb {
    pub(crate) fn bots(&self) -> af_desk_db_bots::BotsDb<'_> {
        af_desk_db_bots::BotsDb::new(&self.handle, bots_deps(self.protected_login_dirs))
    }
}
pub use write::CreateQaRequestOutcome;
pub use write_sessions::{
    SessionCompactionCounts, is_history_excluded_failure_code, is_placeholder_session_cwd,
    is_resume_poisoning_failure_code, is_retryable_failure_code,
    resolve_leader_project_workspace_path, resolve_session_cwd_from_project,
    worktree_path_covers_cwd,
};
pub use write_usage::{
    RateLimitWriteScope, RecordRateLimitWindowInput, RecordTurnUsageInput, SessionUsageAttribution,
    ThreadOrigin, ThreadTotal, TokenCells, UsageInitiatorKind, UsageStage,
};

#[cfg(test)]
mod tests {
    use super::DeskDb;

    #[test]
    fn sqlite_compiles_without_default_memstatus() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        let options: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare("PRAGMA compile_options")?;
                let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .expect("query compile_options");
        assert!(
            options.iter().any(|opt| opt == "DEFAULT_MEMSTATUS=0"),
            "expected DEFAULT_MEMSTATUS=0 in PRAGMA compile_options, got: {options:?}"
        );
    }
}
