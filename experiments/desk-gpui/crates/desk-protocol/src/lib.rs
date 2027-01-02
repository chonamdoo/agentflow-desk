#![forbid(unsafe_code)]

//! Loopback-authenticated protocol and client crate for AgentFlow Desk.
//!
//! Mirrors `@codeden/contracts` without introducing a second state core:
//! - [`DeskConfig`] validates loopback hosts and bearer token formatting.
//! - [`DeskClient`] executes authenticated `GET /api/snapshot` and `POST /api/sessions/:id/diff`.
//! - [`RealtimeClient`] synchronizes `/ws` (`hello` -> `subscribe` -> `events` / `resync`).
//! - [`PtyClient`] attaches strictly to existing `/ws/pty` terminals and detaches on drop.
//! - [`PtyBindingStore`] manages optional non-secret client-side slot-to-`ptyId` bindings.
//! - [`diff`] parses unified patches into structured hunks and virtualized UI rows.

pub mod a2ui;
pub mod a2ui_card;
pub mod af_ops;
pub mod agent_config;
pub mod approval_outcomes;
pub mod auth;
pub mod automations;
pub mod bindings;
pub mod bot_approval_states;
pub mod bot_guard;
pub mod bot_pages;
pub mod bot_subagent_edit;
pub mod bots;
pub mod client;
pub mod computer;
pub mod config;
pub mod connections;
pub mod connectors;
pub mod decision_evidence;
pub mod diff;
mod digest;
pub use digest::sha256_hex;
pub mod discovery;
pub mod error;
pub mod file_evidence;
pub mod file_viewer;
pub mod genui;
pub mod health_studio;
pub mod inbox;
pub mod incident_approvals;
pub mod inline_genui;
pub mod inline_report;
mod live_game;
pub mod live_surface;
pub mod liveness;
pub mod lsp;
pub mod mcp;
pub mod mcp_marketplace;
pub mod network;
pub mod oauth_callback_listener;
pub mod ops_studios;
pub mod orchestration;
pub mod parity;
pub mod personal_assist;
pub mod personal_connections;
pub mod pm_work_tasks;
pub mod policy;
pub mod provider_accounts;
pub mod provider_cli_update;
pub mod pty;
pub mod qa;
pub mod qa_browser;
pub mod realtime;
pub mod recall;
pub mod remote_continuity;
pub mod remote_continuity_lifecycle;
pub mod resilience;
pub mod rooms;
pub mod routine_framing;
pub mod schedule;
pub mod schedule_words;
pub mod search;
pub mod secret_requests;
pub mod session_agents;
pub mod session_question;
pub mod session_schedules;
pub mod sessions;
pub mod sessions_promote;
pub mod settings_ext;
pub mod setup;
pub mod starter_issues;
pub mod state;
pub mod subagents;
pub mod tool_approvals;
pub mod tool_search;
pub mod transcript;
pub mod transcript_repair;
pub mod types;
pub mod usage;
pub mod usage_edit;
pub mod workflows;

pub use a2ui::{
    A2UI_ALLOWED_COMPONENTS, A2UI_CLIENT_EVENT_TYPES, A2UI_REJECTED_CATALOG_COMPONENTS,
    A2UI_SERVER_MESSAGE_TYPES, A2UI_SPEC_VERSION, A2UiActionEvent, A2UiActionPayload,
    A2UiCheckFailure, A2UiChecksOutcome, A2UiComponentNode, A2UiExpressionError, A2UiRejectionCode,
    A2UiSurface, A2UiTextItem, A2UiValidatedBlock, A2UiValidationError, build_a2ui_messages_json,
    coerce_a2ui_string, evaluate_a2ui_checks, evaluate_a2ui_expression, extract_a2ui_surface,
    is_a2ui_call_expression, is_a2ui_path_binding, reduce_a2ui_messages, reevaluate_a2ui_surface,
    resolve_bound_value, resolve_json_pointer, sanitize_a2ui_live_text, set_json_pointer,
    validate_and_classify_a2ui_surface,
};
pub use a2ui_card::{
    A2UI_REFUSAL_LINE, A2UiBreakdownRow, A2UiButtonState, A2UiCardReply, A2UiCardState,
    A2UiCardView, A2UiComposedCard, A2UiFold, A2UiMediaKind, is_refused_a2ui_source,
};
pub use af_ops::{
    AbortTarget, AfAbortOutcome, AfAttachRetryCleared, AfAttachRetryRequest, AfAttachRetryResponse,
    AfCheckCompositionRequest, AfCheckCompositionResponse, AfCompositionDetailResponse,
    AfCompositionDisposition, AfCompositionExpandedEdge, AfCompositionExpandedNode,
    AfCompositionFinding, AfCompositionItem, AfCompositionKitStatus, AfCompositionListResponse,
    AfCompositionNodeSummary, AfCompositionSource, AfDeleteCompositionResponse, AfKitSummary,
    AfOperationResult, AfProjectRef, AfProjectRegistration, AfProjectRemoveOutcome,
    AfReviewApiError, AfReviewDeclaredConfig, AfReviewDeclaredSlot, AfReviewModelOption,
    AfReviewMutationResponse, AfReviewPreflightSummary, AfReviewStatusResponse, AfReviewUnit,
    AfSaveCompositionOutcome, AfSaveCompositionRequest, AfSaveCompositionResponse,
    AfStartRefusalDiagnostic, AfStartRunOutcome, AfStartRunRequest, AfTeamCompositionPin,
    AfTeamPinConflict, CloneProjectResponse, ProjectAddFailure, ProjectRemoveBlocker,
    ProjectRemoveErrorCode, UpdateAfReviewConfigRequest, UpdateAfReviewFloorRequest,
    UpdateAfReviewPolicyRequest, V1RegistrationDiagnostic, classify_project_remove_blocker,
    classify_project_remove_op, find_card_attach_blocked, find_run_attach_blocked,
    format_attach_blocked_reason, format_attach_retry_cleared, format_attach_retry_error,
    parse_af_abort_outcome, parse_project_remove_error_code, parse_project_remove_http_blocker,
    parse_v1_registration_refusal, project_busy_error_message_ko, validate_composition_id,
    validate_project_id,
};
pub use af_protocol::bots::{BotDirectWriteScope, BotEffectiveWriteScope, BotWriteScopeReason};
pub use af_protocol::host_mode::EXIT_UNKNOWN_MIGRATIONS;
pub use af_protocol::policy::normalize_provider_key;
pub use af_protocol::review_policy::{
    AFDESK_AGY_REVIEW_CAPABILITY, AFDESK_PARALLEL_REVIEW_POLICY_CAPABILITY,
    AFDESK_REVIEW_CAPABILITY, DEFAULT_ACCOUNT_ID, DEFAULT_REVIEW_ROUNDS, MAX_REVIEW_ROUNDS,
    MIN_REVIEW_ROUNDS, ReviewCandidate, ReviewFloor, ReviewPolicy, ReviewPolicyErrorCode,
    ReviewSlot, StackReviewPolicySnapshot, effective_max_parallel,
};
pub use agent_config::{
    AgentConfigDiffResponse, AgentConfigFileContent, AgentConfigFileDescriptor,
    AgentConfigFilesResponse, AgentConfigHooksResponse, AgentConfigMcpResponse,
    AgentConfigSkillsResponse, AgentConfigSyncCliRequest, AgentConfigSyncCliResponse,
    AgentHookItem, AgentMcpServerItem, AgentSkillItem, BiometricChallengeResponse,
    BotTicketActionResponse, ChannelActionTicket, ChannelIngressResponse, ChannelOkResponse,
    ChannelPairingRecord, ChannelPairingsResponse, ChannelTicketsResponse, CliSyncTargetOutcome,
    ConfirmChannelPairingBody, ConfirmChannelPairingResponse, CreateChannelTicketRequest,
    InboundEmailPreviewRequest, InboundEmailPreviewResponse, InboundTestRequest,
    InboundTestResponse, LoadedSessionAgentConfig, PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
    ProjectSkillApproval, ProjectSkillCandidate, ProjectSkillCatalogIssue,
    ProjectSkillTrustCatalog, RequestChannelPairingBody, RequestChannelPairingResponse,
    WriteAgentConfigFileRequest, WriteAgentConfigFileResponse,
};
pub use approval_outcomes::{
    ApprovalOutcome, FoldedApprovalDecision, FoldedApprovalRecord,
    contains_model_instruction_leakage,
};
pub use auth::{DeviceExchangeRequest, DeviceExchangeResponse, SshSessionIssueOutput};
pub use automations::{
    AUTOMATION_EVENT_KINDS, AUTOMATION_OVERLAP_POLICIES, AutomationEventFilter,
    AutomationGuardsConfig, AutomationItemRecord, AutomationQuietHours, AutomationTriagePolicy,
    DEFAULT_AUTOMATION_EVENT, canonical_automation_event_name, event_filter_fields,
    format_comma_filter_list, is_valid_hhmm, parse_comma_filter_list,
};
pub use bindings::{PtyBinding, PtyBindingStore};
pub use bot_guard::{
    BotMemoryRecord, BotResponseStreamCleaner, DEFAULT_MAX_PROMPT_GROWTH_CHARS, LeakageFinding,
    LeakageKind, MAX_MEMORY_RECORDS_PER_TURN, MEMORY_NOTES_HEADER, MEMORY_NOTES_NOTICE,
    MemoryCategory, MemoryImportance, MemoryLifecycle, PromptBudgetVerdict, UntrustedWebSnippet,
    check_prompt_budget, clean_bot_response, detect_artifact_leakage,
    extract_structured_memory_records, extract_untrusted_web_snippets,
    format_memory_notes_reference_block, scrub_legacy_brand,
};
pub use bots::{
    BotApprovalAction, BotApprovalCard, BotApprovalDescriptor, BotApprovalExecuteRequest,
    BotBrowserScreenshotEvent, BotBrowserStepEvent, BotBrowserWallEvent,
    BotBrowserWallResolveRequest, BotBrowserWallResolveResponse, BotBundlePreviewRequest,
    BotCapability, BotCapabilityInput, BotChatMessage, BotChatSendRequest, BotChatSendResponse,
    BotChatWorkRef, BotCreateImportCandidate, BotCreateOptionsResponse, BotDelegateAfRequest,
    BotDeliverableSummary, BotDetail, BotEphemeralSession, BotExecHostOption, BotGuard,
    BotImportPreviewMeta, BotImportPreviewResponse, BotIntegrationAuthKind, BotIntegrationRecord,
    BotIntegrationsResponse, BotLinkPreviewRequest, BotMemoryNote, BotMessagePhase,
    BotMessagesPage, BotPatchRequest, BotProviderBinding, BotProviderPreference, BotRolePack,
    BotRolePackSkillSummary, BotRoutineDryRunPreview, BotRoutineDryRunResponse, BotRoutineSummary,
    BotRunRequest, BotRunSummary, BotSkillItem, BotSkillScriptFile, BotSkillScriptInfo,
    BotSkillWithdrawn, BotSummary, BotTemplateBundledSkill, BotTemplateCategory,
    BotTemplateIntegration, BotTemplateListing, BotTemplatePreviewRequest,
    BotTemplatePreviewResponse, BotTemplateTrigger, BotTemplatesResponse, BotToneFile,
    BotUsageSummary, BotVaultCredentialRef, BotsStatus, CommitPackInstallRequest,
    CommitPackInstallResponse, CreateBotRequest, CreateBotRoutineRequest,
    CreateInstallApprovalRequest, DelegateAfOutcome, DelegateAfResponse, EffectiveWriteScopeView,
    ForcedInstallDefaults, ImportBotSkillZipRequest, ImportBotSkillZipResponse, ImportBundleFile,
    InstallApprovalApproveResponse, InstallApprovalCreateResponse, InstallApprovalRecord,
    InstallBotSkillReleaseRequest, InstallBotSkillReleaseResponse, InstallIntentPreview,
    InstallLossReport, InstallPackPreviewPayload, InstallPreviewFinding, McpSlotMapping,
    PatchBotRoutineRequest, RemoveBotToneResponse, RoomDelegateAfRequest, RoutineQuietHours,
    SplitAgentPreview, ToolOutputBlobResponse, UnpinBotSkillResponse, UploadBotToneRequest,
    UploadBotToneResult, WorkBoardBotSummary, WorkBoardBucket, WorkBoardQuery, WorkBoardRow,
    WorkBoardSnapshot, WorkBoardStopReason, is_final_phase,
    merge_bot_chat_messages_preserving_revision, should_replace_bot_message,
};
pub use client::{
    ArtifactHtmlPreviewResponse, DeskClient, FactorySettings, SelfImprovementLesson,
    SelfImprovementProjectState, SelfImprovementProposal, SelfImprovementProposalExport,
    SelfImprovementSettings, SessionArtifactRecord, SessionFlowResponse, SessionFlowStep,
    SessionGithubIssueRef, SessionGithubResponse, SessionTranscriptExport,
    is_attributed_html_turn_artifact,
};
pub use computer::{
    ActiveComputerSessionDto, BotComputerEventStream, BotComputerStreamEvent,
    ComputerHelperSigning, ComputerStatusDto, ComputerStopResponse, ComputerTakeoverRequest,
    ComputerTakeoverResponse, OpenComputerPermissionsRequest, OpenComputerPermissionsResponse,
    PermissionProbeState, ResetComputerPermissionsRequest, ResetComputerPermissionsResponse,
};
pub use config::{AuthCredential, DeskConfig, SessionGate};
pub use connections::{
    ChannelCapabilities, ConnectionsCapabilitiesResponse, ExternalBotCapabilityCatalogEntry,
    ExternalBotSecurityLocks, ExternalBotTokenPairResponse, ExternalBotsCapabilities,
    ExternalPairedBotView, ExternalPairedBotsResponse, IssueExternalBotPairingCodeRequest,
    IssuedExternalBotPairingCodeResponse, McpConnectionsCapabilities, PairExternalBotRequest,
    PairedBotAvailability, PairedBotGrantType, PairedBotToolPolicy, PairedBotWriteMode,
    RevokeExternalBotResponse,
};
pub use connectors::{
    BotChannelBinding, BotChannelBindingMode, ChannelAllowlistRule, ConnectorGateState,
    ConnectorTestResult, ConnectorTransportMode, ExternalConnectorKind, ExternalConnectorState,
    ExternalConnectorStatus, McpConnectorSummary, OAuthCompleteRequest, OAuthStartRequest,
    OAuthStartResponse, OutboundSendPreview, OutboundSendPreviewInput, OutboundSendRequestBody,
    OutboundSendRequestResponse, SendExecuteRequest, UnifiedConnectorsResponse,
    UpsertBotBindingRequest, UpsertConnectorRequest,
};
pub use decision_evidence::{
    CardEvidence, CardTriangulation, EVIDENCE_OUTPUT_DISPLAY_LINES, EVIDENCE_REJECTED_TEXT,
    EvidenceClaim, EvidenceItem, EvidenceNormalizationSummary, HIDDEN_BIDI_NOTICE_KO,
    MAX_AGENT_UNVERIFIED_ITEMS, MAX_BLOCK_CLAIMS, MAX_BLOCK_EVIDENCE_BYTES, MAX_CLAIM_TEXT_CHARS,
    MAX_CLAIMS_PER_LIST, MAX_EVIDENCE_COMMAND_CHARS, MAX_EVIDENCE_JSON_BYTES, MAX_EVIDENCE_LINE,
    MAX_EVIDENCE_METRIC_CHARS, MAX_EVIDENCE_NOTE_CHARS, MAX_EVIDENCE_OUTPUT_CHARS,
    MAX_EVIDENCE_PATH_CHARS, MAX_EVIDENCE_PER_CLAIM, MAX_EVIDENCE_TITLE_CHARS,
    MAX_EVIDENCE_URL_CHARS, MAX_EVIDENCE_VALUE_CHARS, MAX_OPTIONS_JSON_BYTES,
    MAX_RECOMMENDATION_EVIDENCE, MAX_RECOMMENDATION_REASON_CHARS, MAX_UNVERIFIED_ITEMS,
    NormalizedDecisionEvidence, OptionClaims, Recommendation, RecommendationOutcome,
    TRIANGULATION_BUTTON_LABEL, TRIANGULATION_FORBIDDEN_WORDS, TriangulationEvidenceCheck,
    TriangulationIndependence, TriangulationMode, TriangulationOutcome, TriangulationVote,
    UnverifiedItem, contains_forbidden_triangulation_wording, contains_visible_bidi_or_invisible,
    evidence_rejected_card, format_visible_bidi_and_invisible, is_bidi_or_invisible_control,
    is_valid_stored_evidence_item, normalize_genui_block_agent_input,
    normalize_genui_container_in_place, normalize_room_evidence_agent_input,
    normalize_stored_decision, parse_claims_lossy, trim_ascii_whitespace, validate_file_line_path,
    validate_readonly_web_url, visualize_bidi_and_invisible_chars,
};
pub use diff::{
    DiffHunk, DiffLine, DiffLineKind, ParsedFilePatch, VirtualDiffRow, flatten_diff,
    parse_diff_file, parse_diff_result, parse_unified_patch,
};
pub use discovery::{
    DiscoveredDesk, ProcessIdentity, discover_local_desk, inspect_process, resolve_desk_home,
    resolve_desk_home_with,
};
pub use error::DeskError;
pub use genui::{
    BotGenUiTriangulateResult, BotGenUiWsEvent, GENUI_ACTIVITY_TYPE, GENUI_ALLOWED_KINDS,
    GENUI_FORBIDDEN_KINDS, GENUI_NOT_ASKED_MESSAGE, GENUI_NOT_DRAWN_MESSAGE, GenUiBlock,
    GenUiField, GenUiKind, GenUiOption, GenUiPreview, GenUiProgressItem, GenUiStepCall,
    GenUiSubmitResponse, GenUiTable, GenUiToggleItem, answered_too_early, drawn_too_early,
    drawn_too_early_answer, is_block_left_out_of_transcript, is_decision_genui_tool,
    is_forbidden_genui_kind, is_forbidden_submit_label, is_forbidden_title,
    is_genui_component_call, is_secret_field_hint, is_settled_tool_result, is_unsettled_value,
    left_out_of_transcript, parse_bot_genui_ws_event, safe_submit_label, settled_args,
};
pub use health_studio::{
    BotHealthEntryDto, BotHealthStatusDto, BotSkillHealthSummaryDto, BotSkillHealthTotalsDto,
    CreateOncallReproPlanRequest, HEALTH_STUDIO_DEFAULT_WINDOW_DAYS, HEALTH_STUDIO_MAX_HILL_ROUNDS,
    HealthStudioSnapshot, HillClimbRoundSummaryDto, HillClimbRunSummaryDto,
    HillClimbRunsResponseDto, IncidentSeverityDto, OncallReproPlanDto, OncallReproPlanEnvelope,
    OncallReproRunsResponseDto, ParsedIncidentSignalsDto, ReproApprovalStatusDto,
    ReproEvidenceReceiptDto, ReproStepSpecDto, ReproSurfaceDto, SkillHealthEntryDto,
    StartHillClimbRequest, StartHillClimbResponse, is_class_b_off_value, is_oncall_repro_disabled,
    normalize_hill_climb_verdict,
};
pub use inbox::{
    AF_INBOX_READ_ONLY_CODE, ApprovalDecider, ApprovalDecision, DismissInboxResponse, InboxItem,
    InboxItemKind, InboxItemStatus, InboxNotify, InboxPriority, RuntimeResponse,
    extract_plan_body_from_text, extract_plan_body_from_tool_input, is_empty_plan_body,
};
pub use inline_genui::{
    CHOICE_SELECTED_POINTER, CHOICE_SUBMIT_ACTION, CoreChoiceSurface, InlineGenUiBlock,
    TargetFence, extract_target_fences, is_fence_close, is_target_fence_info, parse_fence_open,
};
pub use inline_report::{
    INLINE_REPORT_MAX_CELL_CHARS, INLINE_REPORT_MAX_COLUMN_CHARS,
    INLINE_REPORT_MAX_COMPARISON_ITEMS, INLINE_REPORT_MAX_COMPILED_BYTES,
    INLINE_REPORT_MAX_COMPONENTS, INLINE_REPORT_MAX_INPUT_BYTES, INLINE_REPORT_MAX_KPIS,
    INLINE_REPORT_MAX_LABEL_CHARS, INLINE_REPORT_MAX_NUMBER, INLINE_REPORT_MAX_PROGRESS_ITEMS,
    INLINE_REPORT_MAX_PROGRESS_VALUE, INLINE_REPORT_MAX_SOURCE_CHARS,
    INLINE_REPORT_MAX_TABLE_COLUMNS, INLINE_REPORT_MAX_TABLE_ROWS, INLINE_REPORT_MAX_TITLE_CHARS,
    INLINE_REPORT_MAX_UNIT_CHARS, INLINE_REPORT_MIN_COMPARISON_ITEMS, INLINE_REPORT_PRESENTATION,
    INLINE_REPORT_PRESENTATION_PREFIX, INLINE_REPORT_SCHEMA, INLINE_REPORT_VERSION,
    InlineReportError, InlineReportErrorCode, InlineReportRole, MAX_GENUI_BLOCKS_PER_MESSAGE,
    MAX_GENUI_BLOCKS_TOTAL_BYTES, ParsedInlineReportBlock, ParsedInlineReportEntry,
    ParsedReportComparisonItem, ParsedReportData, ParsedReportFallbackTable, ParsedReportKpiItem,
    ParsedReportProgressItem, ParsedReportTable, REPORT_BAR_BPS_MAX, ReportFallbackReason,
    bar_bps_fraction, clamp_bar_bps, compile_inline_report_json, compile_inline_report_value,
    compute_comparison_bar_bps, compute_progress_bar_bps, extract_inline_report_entries,
    format_progress_percent, format_report_number, format_report_value_unit, format_signed_delta,
    format_signed_delta_pct, has_inline_report_secret, inline_report_compact_json_bytes,
    is_decision_inline_block, is_inline_report_entry, is_inline_report_family,
    is_inline_report_presentation, message_has_decision_inline_block, parse_inline_report_entry,
};
pub use liveness::{
    BotWorkloadScope, BrokenStreamKind, NON_CODING_MAX_RECOVERY_ATTEMPTS, PROBE_INTERVAL_MS,
    QUIET_RUN_MS, QuietRunAction, QuietRunWatcher, RecoveryDecision, RecoveryEscalationReason,
    RecoveryFailureKind, RecoveryPolicy, SessionLiveness, UNANSWERED_TRIES, classify_broken_stream,
    is_broken_stream, project_bot_liveness,
};
pub use mcp::{
    McpDegradedReport, McpDiscoveredTool, McpErrorSurface, McpFailedServer, McpLifecyclePhase,
    McpPreviewResponse, McpPreviewServer, McpPreviewStatus, McpServerConfig,
    McpServerDiscoveryOutcome, McpToolDiscoveryReport, McpTransportConfig, mcp_server_signature,
    mcp_tool_name, mcp_tool_prefix, normalize_name_for_mcp, redact_mcp_url,
    sanitize_mcp_error_message, scoped_mcp_config_hash,
};
pub use mcp_marketplace::{
    McpCatalogEntry, McpCustomInstallRequest, McpCustomPreviewTestRequest,
    McpMarketplaceCatalogResponse, McpMarketplaceCategory, McpMarketplaceCommandTemplate,
    McpMarketplaceConfigField, McpMarketplaceHostCompat, McpMarketplaceHostKind,
    McpMarketplaceInstallEnvelope, McpMarketplaceInstallRequest, McpMarketplaceInstallView,
    McpMarketplaceInstallsResponse, McpMarketplacePinnedPackage, McpMarketplacePreviewRequest,
    McpMarketplacePreviewResponse, McpMarketplacePreviewTestRequest, McpMarketplaceProviderTarget,
    McpMarketplaceRequiredSecret, McpMarketplaceRiskTier, McpMarketplaceTestInstallResponse,
    McpMarketplaceTestServerInfo, McpMarketplaceToggleRequest, McpMarketplaceTransport,
    McpMarketplaceTrustTier, McpOAuthAuthStatus, McpOAuthMetadata, McpOAuthRefreshEnvelope,
    McpOAuthSaveTokenRequest, McpOAuthTokenEnvelope, McpOAuthTokenPayload, McpServerSpec,
    McpServerTestResult, McpTestTool, McpVaultWarning, is_valid_mcp_install_id,
    is_valid_mcp_secret_key,
};
pub use network::{
    DeviceRevokeResponse, MobilePairCandidate, MobilePairRequest, MobilePairResponse, MobileScope,
    NetworkAddress, NetworkAddressKind, NetworkListeningMode, NetworkStatus, RemoteDevice,
    SetNetworkAccessRequest, SetNetworkPasswordRequest, SetNetworkPasswordResponse,
    TailscaleActivePairing, TailscaleEnableRequest, TailscaleLastError, TailscalePairRequest,
    TailscalePairResponse, TailscaleServeState, TailscaleStatus, TailscaleVpnProbe,
    build_mobile_pair_deeplink,
};
pub use oauth_callback_listener::{
    CapturedLoopbackCallback, LoopbackCallbackListener, LoopbackHostKind, LoopbackListenerError,
    LoopbackTarget, is_safe_non_root_callback_path, parse_expected_loopback_target,
};
pub use ops_studios::{
    AutomationExportFile, AutomationRecord, AutomationRunRecord, CreateAutomationRequest,
    DEFAULT_MAX_CONCURRENT_BUILDS, DEFAULT_MAX_FIX_ATTEMPTS, FactoryAdmitRequest,
    FactoryAutonomyMode, FactoryDigestRecord, FactoryItemRecord, FactoryLessonRecord,
    FactoryLoopRecord, FactoryProjectState, FactoryScorecard, FactoryScorecardStageDuration,
    FactorySpecApproval, FactorySpecDecisionRequest, FactoryStartThrottle, FactoryThrottleReason,
    FactoryTuningSettings, FactoryWorkerRefusal, FactoryWorkerStatus, GitCommitRequest,
    GitCommitResponse, GitPushRequest, GitPushResponse, GithubConnectionStatus, GithubIssueRecord,
    GithubIssuesResponse, GithubPrRecord, GithubPrsResponse, GithubSyncStatusRecord,
    IncidentActionResponse, IncidentRecordEntry, IncidentsStoreResponse, MAX_FACTORY_FIX_ATTEMPTS,
    MergeGithubPrResponse, PostMergeHumanReason, PostMergeResult, PostMergeRevert,
    PostMergeRevertCheck, PostMergeSignalSource, PostMergeState, PostMergeWatchSettings,
    ProjectAutomationSettings, ProjectVisionResponse, ProjectVisionSave, RunAutomationOutcome,
    ScorecardParticipantRow, SkippedAutomation, StartThinkSessionRequest, StudioDeliverableRecord,
    StudioRecipeRecord, StudioRecord, UpdateAutomationRequest, UpsertGithubIssueRequest,
    build_factory_autonomy_patch, parse_vision_conflict, sanitize_factory_limits_payload,
};
pub use orchestration::{
    ConfirmHomeProjectRequestBody, HomeProjectCandidate, HomeProjectRequestBody,
    HomeProjectRequestResponse, SwarmBatchDecisionAction, SwarmBatchDecisionResponse,
    SwarmBatchDetail, SwarmBatchDispatchError, SwarmBatchIntegration, SwarmBatchListResponse,
    SwarmBatchRealtimeEvent, SwarmBatchRetryResponse, SwarmBatchReviseRequest,
    SwarmBatchReviseResponse, SwarmBatchReviseSliceRequest, SwarmBatchScope, SwarmBatchSliceDetail,
    SwarmBatchSliceOutcome, SwarmBatchSliceStatus, SwarmBatchState, SwarmBatchStateFilter,
    SwarmBatchWarning, SwarmDecision, normalize_retry_slice_refs,
};
pub use personal_connections::{
    PersonalAffectedLink, PersonalBotSummary, PersonalChatAnswer, PersonalChatItem,
    PersonalChatResult, PersonalCleanupPending, PersonalConnection, PersonalConnectionRow,
    PersonalGrant, PersonalGrantKey, PersonalLinkResponse, PersonalMailTarget,
    PersonalManagementResponse, PersonalOAuthCompleteResponse, PersonalOAuthStartResponse,
    PersonalRequestGuard, PersonalRevokePreviewResponse, PersonalRevokeResponse, PersonalService,
    PersonalWorkflowDefinition, PersonalWorkflowOutcome, PersonalWorkflowRunResponse,
    PersonalWorkflowStep, PersonalWorkflowSummary, accept_verified_personal_response,
    personal_connection_is_current, personal_connector_id, personal_error_label_ko,
    personal_error_reason, validate_google_authorize_url, validate_personal_alias,
};
pub use pm_work_tasks::{
    WORK_TASK_SESSION_PURPOSE, WORK_TASKS_SCHEMA, WorkTaskAttempt, WorkTaskChildCounts,
    WorkTaskChildItem, WorkTaskDetailResponse, WorkTaskItem, WorkTaskListResponse,
    WorkTaskMutationResponse, WorkTaskOption, WorkTaskPmSummary, WorkTaskRequestDetail,
    WorkTaskRequestSummary, WorkTaskResult, WorkTaskSendContent, WorkTaskSkillEvidence,
    WorkTaskSkillEvidenceItem, WorkTaskStatus, WorkTaskTeamSummary, WorkTaskTodo,
    WorkTaskWaitTarget, WorkTasksRealtimeEvent, is_blocked_work_task_reason,
    is_pm_work_tasks_available,
};
pub use policy::{
    INSTALL_ORIGIN_UNKNOWN_CODE, InstallOriginRecoveryConfirmRequest, InstallOriginRecoveryCounts,
    InstallOriginRecoveryErrorKind, InstallOriginRecoveryInspection, InstallOriginRecoveryReport,
    PolicyAutonomyLevel, PolicyAutonomyRestriction, PolicyAutonomyRestrictionReason,
    PolicyAutonomySource, PolicyEvaluateRequest, PolicyEvaluateResponse, PolicySurface,
    classify_install_origin_recovery_error,
};
pub use provider_accounts::{
    AccountAuthState, AccountIdentitySource, AccountIsolationStatus, AccountLoginCommandResponse,
    AccountQuotaSnapshot, AccountUsageMeta, AccountVerificationState, AutoFailoverScopes,
    BILLING_INACTIVE_FAILURE_CLASS, CreateProviderAccountRequest, FailoverModelRef,
    HostCompatibility, HostDeploymentKind, ProfileIsolation, ProviderAccount,
    ProviderAccountAuthMode, ProviderAccountCapabilities, ProviderAccountImpactAutomation,
    ProviderAccountImpactBlockingWork, ProviderAccountImpactCapabilities,
    ProviderAccountImpactPreservedRecords, ProviderAccountImpactProject,
    ProviderAccountImpactResponse, ProviderAccountImpactScheduledJob,
    ProviderAccountLogoutResponse, ProviderAccountStatus, ProviderAccountWithStatus,
    ProviderAccountsListResponse, ProviderFailoverEndpoint, ProviderFailoverEvent,
    ProviderLoginAttemptState, ProviderLoginCallbackRelayRequest,
    ProviderLoginCallbackRelayResponse, ProviderLoginCommandRequest, ProviderLoginInteraction,
    ProviderLoginSessionResponse, ProviderLoginVerificationState, RateLimitWindow,
    RateLimitsResponse, UpdateProviderAccountRequest, format_login_session_summary,
    is_billing_inactive_failure_class, parse_provider_failover_event,
};
pub use provider_cli_update::{
    ProviderCliAutoUpdateSaveOutcome, ProviderCliAutoUpdateStatus, ProviderCliPostUpdateCheck,
    ProviderCliPostUpdateCheckStatus, ProviderCliUpdateCheckStatus, ProviderCliUpdateDeferReason,
    ProviderCliUpdateFailureClass, ProviderCliUpdateOutcome, ProviderCliUpdateOutcomeDetail,
    ProviderCliUpdateRecord, ProviderCliUpdateState, ProviderCliUpdateStatus,
    ProviderCliUpdateSummaryDisplayState, ProviderCliUpdateSummaryItem, ProviderCliUpdateTrigger,
    format_provider_cli_update_error, format_provider_cli_update_error_body,
};
pub use pty::{
    AttachedPtyInfo, OutputOrigin, ParsedPtyFrame, PtyClient, PtyClientCommand, PtyControlFrame,
    PtyEvent, ScrollbackTracker, TERMINAL_CONTROL_PREFIX, build_pty_ws_path, parse_pty_text_frame,
};
pub use qa::{
    CreateQaRequestBody, QaArtifact, QaAttempt, QaBindingChain, QaJobResult, QaJobState,
    QaNodeRecord, QaNodeSimulator, QaNodesResponse, QaPlatform, QaRequest, QaRequestState,
    QaTestOutcome, QaVerdict,
};
pub use realtime::{
    BotChatPhase, BotChatProgress, RealtimeClient, RealtimeHandle, RealtimeNotice, RealtimeOptions,
    RoomProgressEvent, classify_realtime_event_notices, parse_bot_chat_phase,
};
pub use remote_continuity::{
    CandidateRoute, ConsumedResumeTicket, CursorStore, DEFAULT_LAN_DWELL_MS,
    DEFAULT_MAX_CONSUMED_TICKETS, DEFAULT_MAX_PENDING_TICKETS, DEFAULT_REKEY_AFTER_MS,
    DEFAULT_RESUME_TICKET_TTL_MS, DeviceTrustState, DisconnectEffects, DisconnectKind,
    HOST_FINGERPRINT_DOMAIN, HOST_ROTATE_DOMAIN, HostIdentityKey, HostKeyPin, HostKeyPinStore,
    HostKeyRotationRole, HostNoiseKey, HostSignatureVerifier, LogicalSessionState, ParsedSseCursor,
    PersistedResumeTicketState, PhysicalSocketState, RekeyReason, RemoteContinuityAdapter,
    RemoteContinuityConfig, RemoteContinuityError, RemoteRequestKind, ResumeExpectation,
    ResumeTicketRecord, ResumeTicketStore, RouteController, RoutePathKind,
    SEC1_UNCOMPRESSED_PREFIX, ServerWorkState, can_auto_retry, format_ag_ui_cursor,
    format_global_cursor, host_key_rotation_transcript, parse_strict_sse_cursor,
};
pub use remote_continuity_lifecycle::{
    BackgroundReturnOutcome, BackgroundReturnReason, DisconnectLifecycleOutcome,
    LifecycleRequestToken, MutationRegistrationResult, MutationRejectionReason,
    NetworkChangeLifecycleOutcome, REMOTE_ENCRYPTED_CAPABILITY_ID, ReadRecoveryPlan,
    RemoteContinuityLifecycle, RemoteContinuityLifecycleSnapshot, RemoteNetworkLifecycleKind,
    RemoteRelayLifecycleState, ResponseDisposition, ResponseRejectionReason,
    RevocationLifecycleOutcome, is_encrypted_remote_capability_available,
    is_encrypted_remote_exposure_allowed,
};
pub use resilience::{
    CacheClassification, CacheObservation, CacheSection, CacheUsage, PromptCacheMonitor,
    RequestFingerprints, TimeoutConfig, jittered_backoff_for_attempt, parse_retry_after,
    parse_retry_after_at, splitmix64,
};
pub use rooms::{
    AdvanceRoomRequest, CommitRoomCardRequest, CreateRoomRequest, RoomActionKind,
    RoomActionProposalOption, RoomActionProposalOptionWithClaims, RoomCardCommitResult,
    RoomCardEvidenceState, RoomCardTriangulateResult, RoomChainSummaryResponse, RoomDetail,
    RoomMemberRef, RoomMessage, RoomMessagesPage, RoomMode, RoomOwnerCard, RoomOwnerCardStatus,
    RoomQueueItem, RoomReplyTarget, RoomSendMode, RoomSummary, SendRoomMessageRequest,
    UpdateRoomRequest, merge_room_messages_page,
};
pub use routine_framing::{
    ALLOWED_IMAGE_MIMES, FIRING_FRAME, MOST_PARTS, OpenPart, SanitizedAttachmentPart,
    allowed_image_mime, frame_firing, label_slack_mentions, open_parts, read_firing, routine_parts,
    sanitize_attachment_mime, sanitize_user_content_parts, slack_mentions_as_names,
};
pub use schedule::{
    ScheduleCalendarResponse, ScheduleOccurrenceItem, SchedulePreviewRequest,
    SchedulePreviewResponse, ScheduleRoutineItem, ScheduleUpcomingItem,
};
pub use search::{
    SnippetPart, TranscriptSearchHit, TranscriptSearchQuery, TranscriptSearchResponse,
    TranscriptSearchRole,
};
pub use secret_requests::{
    SECRET_VALUE_MAX_BYTES, SecretRequest, SecretRequestAnswer, SecretRequestAnswered,
    SecretRequestField, SecretRequestStatus, SecretRequestValues,
};
pub use session_agents::{
    AGENTS_CURSOR_STALE_CODE, INVALID_CURSOR_CODE, SESSION_AGENTS_SCHEMA,
    SESSIONS_AGENTS_CAPABILITY_ID, SessionAgentItem, SessionAgentTarget, SessionAgentsCounts,
    SessionAgentsObservation, SessionAgentsRealtimeEvent, SessionAgentsResponse,
    SessionAgentsScope, format_agent_reason_label, is_session_agents_available,
};
pub use session_question::{
    MAX_SESSION_QUESTION_ANSWER_BYTES, MAX_SESSION_QUESTION_ANSWER_VALUES,
    MAX_SESSION_QUESTION_COUNT, MAX_SESSION_QUESTION_ID_LEN, SessionQuestionValidationError,
    SessionRequestRespondReceipt, UserQuestionOption, UserQuestionPrompt,
    VerifiedSessionQuestionTarget, validate_question_schema, validate_session_question_answers,
    validate_session_question_identifier, verify_session_question_target,
};
pub use session_schedules::{
    ConfirmSessionScheduleDraftRequest, CreateSessionScheduleDraftRequest,
    SESSION_SCHEDULES_SCHEMA, SessionScheduleAccess, SessionScheduleActionRequest,
    SessionScheduleDraft, SessionScheduleItem, SessionScheduleListResponse,
    SessionScheduleMutationResponse, SessionScheduleQuestion, SessionScheduleRun,
    SessionSchedulesRealtimeEvent, is_session_schedules_available,
};
pub use sessions::{
    ArchiveSessionRequest, ArchiveSessionResponse, CONTEXT_HANDOFF_NOTICE_CODE,
    ContextHandoffBlockReason, ContextHandoffGuardInput, ContextHandoffHop, FileAttachmentSource,
    ImageAttachmentSource, MAX_PINNED_SKILLS, MessageAttachment, ResumableSessionEntry,
    ResumableSessionsResponse, ResumeRecoveryResponse, SendMessageModelSelection,
    SessionContextHandoff, SessionContextHandoffNoticeData, SessionContextHandoffRequest,
    SessionContextHandoffResponse, StartSessionIssueRef, StartSessionOutcome, StartSessionRequest,
    UnarchiveSessionResponse, UpdateSessionRequest, WorkSummary, WorktreeCleanupOutcome,
    WorktreeCleanupStatus, can_revert_session_to_host_default, check_context_handoff_guard,
    format_context_handoff_error_ko, is_host_default_account_sentinel,
    is_session_handoff_available, is_session_status_blocking_handoff, normalize_handoff_account_id,
    parse_context_handoff_notice,
};
pub use sessions_promote::{PromoteSessionRequest, PromoteSessionResponse, PromoteSessionTarget};
pub use settings_ext::{
    ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT, ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT, ActiveImageEngine,
    AppearanceSettings, AutomationsSettings, AutonomySettings, CompactionSettings,
    CustomModelEntry, DeleteSecretResponse, DictationSettings, FavoriteModelEntry,
    FollowupsSettings, GitHubConnectionResponse, IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT,
    IDLE_COMPACTION_MIN_USED_PERCENT_CEILING, IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR,
    ImageArtifactRef, ImageEngineInfo, ImageEnginesResponse, ImageGenerationOverride,
    ImageGenerationSettings, ImageTestError, ImageTestResponse, ImageUsageSummary,
    InstalledVersionInfo, KillSwitchResponse, LimitResumeMode, LocalDictationSettings,
    LocalVoiceModel, MAX_RESPONSE_STYLE_CUSTOM_CHARS, MobileSettings, ModelPickerSettings,
    NetworkPutRequest, NetworkSettingsResponse, NotificationCategories, NotificationSettings,
    PROACTIVE_SWITCH_PRESET_PCTS, ProjectPatchResult, ProjectSettingsPatch,
    ProviderAccountFailoverPolicy, ProvidersSettings, PutSecretResponse, QuietHoursWindow,
    RESPONSE_STYLE_PRESETS, ReadAloudSettings, RefreshProviderModelsResponse,
    ResponseStyleSettings, RoleDefaults, SecretEntryStatus, SecretsListResponse,
    SessionBehaviorSettings, SettingsDocument, TokenSaverLevel, TokenSaverProjectOverride,
    TokenSaverRoleDefaults, TokenSaverSettings, UpdateActionResponse, UpdateMode,
    UpdateModeSettings, UpdateNotesResponse, UpdateStatusResponse, UtilityJobsSettings,
    UtilityModelSettings, VoiceEntry, VoiceInventoryResponse, VoiceSettings, WorktreeSettings,
    build_account_failover_proactive_pct_patch, build_account_failover_settings_patch,
    is_valid_account_failover_provider_key, is_valid_http_endpoint_host,
    is_valid_proactive_switch_remaining_pct, validate_network_password, validate_secret_key,
};
pub use setup::{
    BrokenExecutable, BrokenExecutableCode, SetupCheck, SetupCheckState, SetupCommand,
    SetupCompleteResponse, SetupLoginCommandResponse, SetupSettings, SetupStatusResponse,
    SetupWarning, is_setup_completed_in_settings,
};
pub use starter_issues::{
    DEFAULT_STARTER_ISSUES_LIMIT, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
    MAX_STARTER_ISSUE_TITLE_CHARS, MAX_STARTER_ISSUES_LIMIT, StarterIssueItem,
    StarterIssueLinkSource, StarterIssueReasonKind, StarterIssueRevalidationResponse,
    StarterIssueRevalidationStatus, StarterIssuesApiError, StarterIssuesErrorKind,
    StarterIssuesListResponse, StarterIssuesStatus, normalize_starter_issue_revalidation,
    normalize_starter_issues_list, sanitize_starter_field, sanitize_starter_plain_text,
};
pub use state::{AppliedEvent, ConnectionState, DeskState, apply_domain_event, sort_projects};
pub use subagents::{
    SubagentAutonomyLevel, SubagentChildProjection, SubagentChildToolSummary,
    SubagentControlCapability, SubagentControlCoordinator, SubagentParentProjection,
    SubagentReturnBreadcrumb, SubagentStopContext, SubagentStopDenial, SubagentStopPlan,
    clamp_child_autonomy,
};
pub use tool_approvals::{
    SessionToolApprovalRecord, ToolApprovalDecisionRequest, ToolApprovalDecisionResponse,
    ToolApprovalRiskLevel, ToolApprovalStatus, ToolApprovalsListResponse,
};
pub use tool_search::{
    MODEL_TOOL_LIMIT, ToolLimitCheck, ToolSearchEntry, ToolSearchIndex, ToolSearchMatch,
    ToolSearchOutput, check_model_tool_limit, check_tool_limit_with,
};
pub use transcript::{
    AssistantMessageFields, DeleteQueuedMessageResponse, EditQueuedMessageResponse,
    ErrorItemFields, FollowupSuggestion, Item, ItemRecord, ItemStatus, MAX_FOLLOWUP_SUGGESTIONS,
    NoticeItemFields, QueuedMessageRecord, QueuedMessagesResponse, ReasoningItemFields,
    SendMessageResponse, SendMessageStatus, SendNowQueuedMessageResponse, SessionFollowups,
    SessionSnapshot, SessionWorkItem, SessionWorkItemDoneReport, SessionWorkItemHistoryEntry,
    SessionWorkItemHistoryResponse, SessionWorkItemsResponse, SideChatDelivery, SubagentItemFields,
    SubagentStats, TextItemFields, Thread, ToolCallItemFields, ToolKind, ToolOutput,
    TranscriptUserInput, Turn, TurnStatus, UserMessageFields, UserQuestionItemFields, WhenBusy,
    latest_followups_from_snapshot, new_review_client_message_id, strip_side_chat_header,
};
pub use transcript_repair::{
    INTERRUPTED_TOOL_CALL_MESSAGE, TranscriptBlock, TranscriptMessage, TranscriptRole,
    UNANSWERED_TOOL_CALL_MESSAGE, absorb_parallel_tool_results, compact_boundary_walk_back,
    format_compact_summary, get_compact_continuation_message, is_waiting_placeholder_message,
    merge_compact_summaries, repair_unanswered_tool_calls, unanswered_tool_calls,
    with_stored_answers, without_waiting_placeholders,
};
pub use types::ArchivedSession;
pub use types::{
    AfAttachBlocked, AfAttachState, AfAttempt, AfBoardRunReview, AfBoardRunReviewSlot, AfCard,
    AfHoldState, AfPrRow, AfProjectState, AfRequestRow, AfRun, AfRunLock, AfRunWaiting, AfState,
    BOTS_WORKFLOW_TRIALS_CAPABILITY_ID, CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE,
    Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableError,
    CapabilityUnavailableErrorBody, CapabilityUnavailableReason, CompletionCheckFailure,
    CompletionCheckItem, CompletionCheckTone, DiffAgainst, DiffChange, DiffFile, DiffResult,
    DiffScope, DiffTurn, DroppedModelEntry, DroppedModelsSummary, ForkOrigin, GitHubRepo,
    HealthResponse, HostLocalServer, HostMode, HostModeChangedPayload, HostPressureKind,
    HostResourcesChangedPayload, HostResourcesSnapshot, HostResumeResponse, HostServerSource,
    HostStatusResponse, IngressKind, LimitNotification, LimitNotificationState, LimitResume,
    LimitResumeChangeMode, LimitResumeMutationErrorKind, LimitResumeMutationResponse,
    LimitResumeState, LiveStreamSupport, ModelRefreshDto, OmittedModelReasonSummary,
    PROJECTS_MODES_CAPABILITY_ID, Project, ProviderCapabilitiesDto, ProviderDescriptorDto,
    ProviderInfo, ProviderRegistry, RawEventEnvelope, RestoreFilesRequest, RestoreFilesResponse,
    ResyncReason, RunnerConnectionStatus, RunnerRecord, RunnerState,
    SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID, SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID,
    ServerErrorInfo, ServiceTierOption, Session, SessionScope, SessionStatus, SlashCommand,
    SlashCommandKind, Snapshot, SnapshotFeatures, StartSideChatRequest, StartSideChatResponse,
    WsClientMessage, WsServerMessage, filter_af_efforts, is_bots_workflow_trials_available,
    is_capability_available, is_limit_resume_split_available, is_projects_modes_available,
    is_remote_encrypted_available, is_sessions_limit_reset_notify_available,
    is_sessions_limit_resume_policy_available, resolve_capability_state,
};
pub use usage::{
    AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow, QuotaOrigin, QuotaScope,
    ServerTranscriptSearchHit, ServerTranscriptSearchQuery, ServerTranscriptSearchResponse,
    SessionCheckUsageSummary, SessionCompactionPolicySummary, SessionContextUsageSummary,
    TokenCountsSummary, UsageAccountBucket, UsageBreakdownDimension, UsageBreakdownRequest,
    UsageBreakdownResponse, UsageBucket, UsageBudget, UsageBudgetEntry, UsageBudgetsResponse,
    UsageDailyAccountRow, UsageLimitsResponse, UsageModelPrice, UsageProjectSummary,
    UsageRateLimitWindowRecord, UsageReportQuery, UsageReportResponse, UsageSeriesRecord,
    UsageSessionSummary, UsageSettings, UsageSettingsResponse, highlight_snippet_parts,
};
pub use workflows::{
    AdoptWorkflowTrialRequest, ConfirmWorkflowTrialRequest, CreateBotWorkflowRequest,
    CreateWorkflowTrialRequest, PatchBotWorkflowRequest, WorkflowDefinitionBody,
    WorkflowDefinitionRecord, WorkflowDryRunResponse, WorkflowHandoffRecord, WorkflowPlannedStep,
    WorkflowRunRecord, WorkflowRunSnapshot, WorkflowRunSnapshotNode, WorkflowRunStepsResponse,
    WorkflowStepExecutionRecord, WorkflowStepKind, WorkflowTrialAdoptResponse,
    WorkflowTrialDeleteResponse, WorkflowTrialEffect, WorkflowTrialReceipt,
    WorkflowTrialReceiptEvidence, WorkflowTrialRecord, WorkflowTrialSource, WorkflowTrialStep,
    WorkflowTrialToolCatalog, WorkflowTrialToolEntry, WorkflowTrialUpdatedPayload,
    WorkflowTrialUsage, WorkflowTriggerSpec,
};
