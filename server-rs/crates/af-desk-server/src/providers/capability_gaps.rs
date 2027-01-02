#![deny(unused_variables)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use af_protocol::ProviderAccountCapabilities;
use af_protocol::session_todos::{TodoCaptureKind, TodoNativeAvailability, TodoTrackingCapability};
use serde_json::json;

use super::{
    AccountIdentityProbeContext, AccountLogoutGuard, AccountRuntimeEnv, BotRouting, Capabilities,
    CliMemory, DEFAULT_LOGOUT_UNSUPPORTED_MESSAGE, ExternalMcpAttachment, ExternalMcpHttpKind,
    ExternalMcpServer, ExternalMcpTransport, FallbackTodoMcpAttachment, InstructionPolicy,
    IsolationScope, LoginVerification, McpSseSupport, ModelPolicy, OfficialVersionSource,
    OrchestrationTransport, ProviderAdapter, ProviderDescriptor, QuotaRefreshPolicy,
    ReadOnlyMcpAttachment, ResolvedPermission, RouteAccountLogoutOutcome,
    RouteAccountLogoutRequest, SessionWorkItemsMcpAttachment, SkillMcpAttachment, SkillSpec,
    SupportedProvider, TurnInstructions, TurnRequest, TurnTransport, VisualDecisionSupport,
    has_guardable_cli_sync, has_guardable_config_root, has_guardable_hook_sources,
    validate_account_descriptor_invariants,
};
use crate::chat_attachments::SavedChatAttachment;
use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
use crate::setup_status::SetupProbeEnv;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityVerification {
    Checked,
    Partial(&'static str),
    Unverifiable(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProviderCapabilityKey {
    RoomRouting,
    AutoFallback,
    AfCodingDelegation,
    TextOnlyOneShot,
    DisplayText,
    SupportsSessionContinuation,
    LiveTodoStream,
    LiveSubagentStream,
    LiveToolApproval,
    AutoEditToolApproval,
    InteractiveQuestion,
    Subagents,
    ForkHandoff,
    Images,
    PlanMode,
    SubagentStop,
    HistoryHide,
    Hooks,
    SkillSwitches,
    McpSse,
    ForbidsSupervisedMutatingMcp,
    CliMemory,
    OfficialLogin,
    IdentityVerification,
    IsolatedMultiProfile,
    IndividualLogout,
    ConcurrentMultiAccount,
    PerAccountUsageSource,
    LatestVersionCheck,
    ReasoningEffort,
    VisualDecision,
    QuotaRefresh,
    ReportsCompaction,
    CliSync,
    ConfigRoot,
    SkillsUserDir,
    SkillsProjectDir,
    SkillsSubagentDir,
    SkillsMcp,
    SessionWorkToolsMcp,
    TodoScopedMcp,
}

const CAPABILITY_COUNT: usize = 41;

impl ProviderCapabilityKey {
    pub const ALL: [Self; CAPABILITY_COUNT] = [
        Self::RoomRouting,
        Self::AutoFallback,
        Self::AfCodingDelegation,
        Self::TextOnlyOneShot,
        Self::DisplayText,
        Self::SupportsSessionContinuation,
        Self::LiveTodoStream,
        Self::LiveSubagentStream,
        Self::LiveToolApproval,
        Self::AutoEditToolApproval,
        Self::InteractiveQuestion,
        Self::Subagents,
        Self::ForkHandoff,
        Self::Images,
        Self::PlanMode,
        Self::SubagentStop,
        Self::HistoryHide,
        Self::Hooks,
        Self::SkillSwitches,
        Self::McpSse,
        Self::ForbidsSupervisedMutatingMcp,
        Self::CliMemory,
        Self::OfficialLogin,
        Self::IdentityVerification,
        Self::IsolatedMultiProfile,
        Self::IndividualLogout,
        Self::ConcurrentMultiAccount,
        Self::PerAccountUsageSource,
        Self::LatestVersionCheck,
        Self::ReasoningEffort,
        Self::VisualDecision,
        Self::QuotaRefresh,
        Self::ReportsCompaction,
        Self::CliSync,
        Self::ConfigRoot,
        Self::SkillsUserDir,
        Self::SkillsProjectDir,
        Self::SkillsSubagentDir,
        Self::SkillsMcp,
        Self::SessionWorkToolsMcp,
        Self::TodoScopedMcp,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RoomRouting => "room_routing",
            Self::AutoFallback => "auto_fallback",
            Self::AfCodingDelegation => "af_coding_delegation",
            Self::TextOnlyOneShot => "text_only_one_shot",
            Self::DisplayText => "display_text",
            Self::SupportsSessionContinuation => "supports_session_continuation",
            Self::LiveTodoStream => "live_todo_stream",
            Self::LiveSubagentStream => "live_subagent_stream",
            Self::LiveToolApproval => "live_tool_approval",
            Self::AutoEditToolApproval => "auto_edit_tool_approval",
            Self::InteractiveQuestion => "interactive_question",
            Self::Subagents => "subagents",
            Self::ForkHandoff => "fork_handoff",
            Self::Images => "images",
            Self::PlanMode => "plan_mode",
            Self::SubagentStop => "subagent_stop",
            Self::HistoryHide => "history_hide",
            Self::Hooks => "hooks",
            Self::SkillSwitches => "skill_switches",
            Self::McpSse => "mcp_sse",
            Self::ForbidsSupervisedMutatingMcp => "forbids_supervised_mutating_mcp",
            Self::CliMemory => "cli_memory",
            Self::OfficialLogin => "official_login",
            Self::IdentityVerification => "identity_verification",
            Self::IsolatedMultiProfile => "isolated_multi_profile",
            Self::IndividualLogout => "individual_logout",
            Self::ConcurrentMultiAccount => "concurrent_multi_account",
            Self::PerAccountUsageSource => "per_account_usage_source",
            Self::LatestVersionCheck => "latest_version_check",
            Self::ReasoningEffort => "reasoning_effort",
            Self::VisualDecision => "visual_decision",
            Self::QuotaRefresh => "quota_refresh",
            Self::ReportsCompaction => "reports_compaction",
            Self::CliSync => "cli_sync",
            Self::ConfigRoot => "config_root",
            Self::SkillsUserDir => "skills.user_dir",
            Self::SkillsProjectDir => "skills.project_dir",
            Self::SkillsSubagentDir => "skills.subagent_dir",
            Self::SkillsMcp => "skills_mcp",
            Self::SessionWorkToolsMcp => "session_work_tools_mcp",
            Self::TodoScopedMcp => "todo_scoped_mcp",
        }
    }

    pub const fn verification(self) -> CapabilityVerification {
        match self {
            Self::RoomRouting
            | Self::AfCodingDelegation
            | Self::SupportsSessionContinuation
            | Self::LiveToolApproval
            | Self::AutoEditToolApproval
            | Self::ForkHandoff
            | Self::Images
            | Self::PlanMode
            | Self::McpSse
            | Self::ForbidsSupervisedMutatingMcp
            | Self::OfficialLogin
            | Self::IsolatedMultiProfile
            | Self::ConcurrentMultiAccount
            | Self::ReasoningEffort
            | Self::SkillsMcp
            | Self::SessionWorkToolsMcp
            | Self::TodoScopedMcp => CapabilityVerification::Checked,
            Self::DisplayText => CapabilityVerification::Partial(
                "display_only_text.effort가 비어 있지 않거나 text_only_one_shot인지만 정적으로 확인하며 실제 짧은 글 무도구 실행은 런타임 확인이 필요하다",
            ),
            Self::Hooks => CapabilityVerification::Partial(
                "hooks.sources가 비어 있지 않고 보호 가능한 경로인지만 정적으로 확인하며 실제 훅 로드·실행은 런타임 확인이 필요하다",
            ),
            Self::CliMemory => CapabilityVerification::Partial(
                "AutoSaves는 turn_off의 TurnTransport 실제 변경과 drops_resume 거절을 확인하지만 NeverSaves는 선언만 믿는다",
            ),
            Self::CliSync => CapabilityVerification::Partial(
                "cli_sync 경로와 파일 이름 모양만 정적으로 확인하며 실제 동기화 쓰기·권한은 런타임 확인이 필요하다",
            ),
            Self::ConfigRoot => CapabilityVerification::Partial(
                "config_root 경로가 보호 가능한 모양인지만 정적으로 확인하며 실제 파일 탐색·편집은 런타임 확인이 필요하다",
            ),
            Self::SkillsUserDir => CapabilityVerification::Partial(
                "skills.user_dir 상대 경로 모양만 정적으로 확인하며 실제 스킬 폴더 읽기는 CLI 런타임 확인이 필요하다",
            ),
            Self::SkillsProjectDir => CapabilityVerification::Partial(
                "skills.project_dir 상대 경로 모양만 정적으로 확인하며 실제 스킬 폴더 읽기는 CLI 런타임 확인이 필요하다",
            ),
            Self::SkillsSubagentDir => CapabilityVerification::Partial(
                "skills.subagent_dir 상대 경로와 확장자 모양만 정적으로 확인하며 실제 하위 작업자 파일 읽기는 CLI 런타임 확인이 필요하다",
            ),
            Self::AutoFallback => CapabilityVerification::Partial(
                "auto_fallback_priority 설정만 정적으로 확인하며 한도 초과 시 실제 전환은 런타임 통합 실행이 필요하다",
            ),
            Self::TextOnlyOneShot => CapabilityVerification::Partial(
                "NoTools·UnattendedReject 턴 인자가 FullBypass와 다르고 상호작용 채널을 열지 않는지만 정적으로 확인하며 실제 CLI가 도구를 쓰지 않는지는 런타임 실행이 필요하다",
            ),
            Self::LiveTodoStream => CapabilityVerification::Partial(
                "할 일 추적 메타데이터만 정적으로 확인하며 실제 진행 항목 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다",
            ),
            Self::LiveSubagentStream => CapabilityVerification::Partial(
                "team.records 연결만 정적으로 확인하며 실제 하위 작업자 스트림 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다",
            ),
            Self::InteractiveQuestion => CapabilityVerification::Partial(
                "직접 질문 제어 채널 또는 시도별 MCP 설정을 정적으로 확인하며 질문 이벤트 왕복은 CLI·ACP 런타임 실행이 필요하다",
            ),
            Self::Subagents => CapabilityVerification::Partial(
                "team.records 연결만 정적으로 확인하며 실제 하위 작업자 생성·종료는 CLI·ACP 런타임 실행이 필요하다",
            ),
            Self::SubagentStop => CapabilityVerification::Partial(
                "subagents·team.records·제어 채널 연결만 정적으로 확인하며 실제 중단 신호 처리 동작은 CLI 런타임 실행이 필요하다",
            ),
            Self::HistoryHide => CapabilityVerification::Partial(
                "AppServerJsonRpc 전송 계약만 정적으로 확인하며 실제 기록 목록·숨기기 동작은 CLI 런타임 실행이 필요하다",
            ),
            Self::SkillSwitches => CapabilityVerification::Partial(
                "skills.override_store 선언만 정적으로 확인하며 실제 설정 파일 쓰기·토글 반영은 런타임 실행이 필요하다",
            ),
            Self::IdentityVerification => CapabilityVerification::Partial(
                "바이너리 없는 격리 환경에서 기본 미구현 반환과 다른지만 확인하며 실제 계정 신원 확인은 외부 CLI·로그인이 필요하다",
            ),
            Self::IndividualLogout => CapabilityVerification::Partial(
                "바이너리 없는 격리 프로필에서 기본 미구현 반환과 다른지만 확인하며 임의 Unsupported 문구나 실제 로그아웃 성공은 외부 CLI·로그인이 필요하다",
            ),
            Self::LatestVersionCheck => CapabilityVerification::Partial(
                "설치 방식과 version_source 설정만 정적으로 확인하며 원격 릴리스·레지스트리 응답은 네트워크 없이 확인하지 못한다",
            ),
            Self::VisualDecision => CapabilityVerification::Partial(
                "images와 VisualDecisionSupport 조합만 정적으로 확인하며 실제 화면 판독은 모델 호출이 필요하다",
            ),
            Self::QuotaRefresh => CapabilityVerification::Partial(
                "min_usage_interval_secs 설정만 정적으로 확인하며 실제 한도 창 조회는 외부 CLI나 원격 응답이 필요하다",
            ),
            Self::PerAccountUsageSource => CapabilityVerification::Unverifiable(
                "계정별 사용량 조회는 외부 CLI 실행이나 원격 응답을 해석하므로 네트워크와 바이너리 없이 기본 None 반환과 구분하지 못한다",
            ),
            Self::ReportsCompaction => CapabilityVerification::Unverifiable(
                "압축 알림 방출 여부는 실제 CLI 스트림·런타임이 만드는 이벤트를 받아야 확인한다",
            ),
        }
    }
}

pub const PARTIAL_OPEN_CAPABILITIES: &[(&str, &str)] = &[
    (
        "auto_fallback",
        "auto_fallback_priority 설정만 정적으로 확인하며 한도 초과 시 실제 전환은 런타임 통합 실행이 필요하다",
    ),
    (
        "text_only_one_shot",
        "NoTools·UnattendedReject 턴 인자가 FullBypass와 다르고 상호작용 채널을 열지 않는지만 정적으로 확인하며 실제 CLI가 도구를 쓰지 않는지는 런타임 실행이 필요하다",
    ),
    (
        "display_text",
        "display_only_text.effort가 비어 있지 않거나 text_only_one_shot인지만 정적으로 확인하며 실제 짧은 글 무도구 실행은 런타임 확인이 필요하다",
    ),
    (
        "live_todo_stream",
        "할 일 추적 메타데이터만 정적으로 확인하며 실제 진행 항목 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "live_subagent_stream",
        "team.records 연결만 정적으로 확인하며 실제 하위 작업자 스트림 이벤트 방출은 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "interactive_question",
        "직접 질문 제어 채널 또는 시도별 MCP 설정을 정적으로 확인하며 질문 이벤트 왕복은 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "subagents",
        "team.records 연결만 정적으로 확인하며 실제 하위 작업자 생성·종료는 CLI·ACP 런타임 실행이 필요하다",
    ),
    (
        "subagent_stop",
        "subagents·team.records·제어 채널 연결만 정적으로 확인하며 실제 중단 신호 처리 동작은 CLI 런타임 실행이 필요하다",
    ),
    (
        "history_hide",
        "AppServerJsonRpc 전송 계약만 정적으로 확인하며 실제 기록 목록·숨기기 동작은 CLI 런타임 실행이 필요하다",
    ),
    (
        "hooks",
        "hooks.sources가 비어 있지 않고 보호 가능한 경로인지만 정적으로 확인하며 실제 훅 로드·실행은 런타임 확인이 필요하다",
    ),
    (
        "skill_switches",
        "skills.override_store 선언만 정적으로 확인하며 실제 설정 파일 쓰기·토글 반영은 런타임 실행이 필요하다",
    ),
    (
        "cli_memory",
        "AutoSaves는 turn_off의 TurnTransport 실제 변경과 drops_resume 거절을 확인하지만 NeverSaves는 선언만 믿는다",
    ),
    (
        "identity_verification",
        "바이너리 없는 격리 환경에서 기본 미구현 반환과 다른지만 확인하며 실제 계정 신원 확인은 외부 CLI·로그인이 필요하다",
    ),
    (
        "individual_logout",
        "바이너리 없는 격리 프로필에서 기본 미구현 반환과 다른지만 확인하며 임의 Unsupported 문구나 실제 로그아웃 성공은 외부 CLI·로그인이 필요하다",
    ),
    (
        "latest_version_check",
        "설치 방식과 version_source 설정만 정적으로 확인하며 원격 릴리스·레지스트리 응답은 네트워크 없이 확인하지 못한다",
    ),
    (
        "visual_decision",
        "images와 VisualDecisionSupport 조합만 정적으로 확인하며 실제 화면 판독은 모델 호출이 필요하다",
    ),
    (
        "quota_refresh",
        "min_usage_interval_secs 설정만 정적으로 확인하며 실제 한도 창 조회는 외부 CLI나 원격 응답이 필요하다",
    ),
    (
        "cli_sync",
        "cli_sync 경로와 파일 이름 모양만 정적으로 확인하며 실제 동기화 쓰기·권한은 런타임 확인이 필요하다",
    ),
    (
        "config_root",
        "config_root 경로가 보호 가능한 모양인지만 정적으로 확인하며 실제 파일 탐색·편집은 런타임 확인이 필요하다",
    ),
    (
        "skills.user_dir",
        "skills.user_dir 상대 경로 모양만 정적으로 확인하며 실제 스킬 폴더 읽기는 CLI 런타임 확인이 필요하다",
    ),
    (
        "skills.project_dir",
        "skills.project_dir 상대 경로 모양만 정적으로 확인하며 실제 스킬 폴더 읽기는 CLI 런타임 확인이 필요하다",
    ),
    (
        "skills.subagent_dir",
        "skills.subagent_dir 상대 경로와 확장자 모양만 정적으로 확인하며 실제 하위 작업자 파일 읽기는 CLI 런타임 확인이 필요하다",
    ),
];

pub const UNVERIFIABLE_OPEN_CAPABILITIES: &[(&str, &str)] = &[
    (
        "per_account_usage_source",
        "계정별 사용량 조회는 외부 CLI 실행이나 원격 응답을 해석하므로 네트워크와 바이너리 없이 기본 None 반환과 구분하지 못한다",
    ),
    (
        "reports_compaction",
        "압축 알림 방출 여부는 실제 CLI 스트림·런타임이 만드는 이벤트를 받아야 확인한다",
    ),
];

fn capability_states_from_parts(
    descriptor: &ProviderDescriptor,
    account_caps: ProviderAccountCapabilities,
    todo_caps: TodoTrackingCapability,
) -> [(ProviderCapabilityKey, bool); CAPABILITY_COUNT] {
    let ProviderDescriptor {
        models,
        instructions,
        skills,
        capabilities,
        quota_refresh,
        cli_sync,
        config_root,
        id: _,
        aliases: _,
        binary_name: _,
        display_name: _,
        setup: _,
        limit_scope: _,
        min_usage_interval_secs: _,
        login_store: _,
        login_dir_rule: _,
        account_env: _,
        turn: _,
        af_worker: _,
        isolation_args: _,
        unrecorded_worker: _,
        cli_update: _,
        team: _,
        hooks: _,
    } = *descriptor;
    let ModelPolicy {
        reasoning_effort,
        visual_decision,
        boxing_decision: _,
        refresh: _,
        strict_live_effort_validation: _,
    } = models;
    let InstructionPolicy {
        reports_compaction,
        channel: _,
        handoff_on_resume: _,
        session_self_read_root_files: _,
        bot_self_read_root_files: _,
    } = instructions;
    let SkillSpec {
        user_dir,
        project_dir,
        subagent_dir,
        extra_user_dirs: _,
        user_command_dirs: _,
        project_command_dirs: _,
        subagent_format: _,
        override_store: _,
    } = skills;
    let Capabilities {
        room_routing,
        auto_fallback,
        af_coding_delegation,
        text_only_one_shot,
        supports_session_continuation,
        live_todo_stream,
        live_subagent_stream,
        deliver_now: _,
        live_tool_approval,
        interactive_question,
        subagents,
        fork_handoff,
        images,
        plan_mode,
        subagent_stop,
        history_hide,
        hooks,
        mcp_transport: _,
        skills_mcp: _,
        session_work_tools_mcp,
        skill_switches,
        mcp_sse,
        forbids_supervised_mutating_mcp,
        cli_memory,
        auto_edit_tool_approval,
        bot_routing: _,
        auto_fallback_priority: _,
        supports_isolated_bot_resume: _,
        read_only: _,
        usage_mode: _,
        usage_tokens: _,
        config_dir_override: _,
        display_only_text: _,
    } = capabilities;
    let ProviderAccountCapabilities {
        official_login,
        identity_verification,
        isolated_multi_profile,
        individual_logout,
        concurrent_multi_account,
        per_account_usage_source,
        latest_version_check,
        opt_in_auto_update: _,
    } = account_caps;
    let TodoTrackingCapability {
        scoped_mcp,
        native_availability: _,
        capture_kind: _,
        can_disable_native: _,
    } = todo_caps;
    [
        (
            ProviderCapabilityKey::RoomRouting,
            room_routing == BotRouting::DeskMcpTools,
        ),
        (ProviderCapabilityKey::AutoFallback, auto_fallback),
        (
            ProviderCapabilityKey::AfCodingDelegation,
            af_coding_delegation,
        ),
        (ProviderCapabilityKey::TextOnlyOneShot, text_only_one_shot),
        (
            ProviderCapabilityKey::DisplayText,
            capabilities.supports_display_text(true),
        ),
        (
            ProviderCapabilityKey::SupportsSessionContinuation,
            supports_session_continuation,
        ),
        (
            ProviderCapabilityKey::LiveTodoStream,
            live_todo_stream.is_supported(),
        ),
        (
            ProviderCapabilityKey::LiveSubagentStream,
            live_subagent_stream.is_supported(),
        ),
        (ProviderCapabilityKey::LiveToolApproval, live_tool_approval),
        (
            ProviderCapabilityKey::AutoEditToolApproval,
            auto_edit_tool_approval,
        ),
        (
            ProviderCapabilityKey::InteractiveQuestion,
            interactive_question,
        ),
        (ProviderCapabilityKey::Subagents, subagents),
        (ProviderCapabilityKey::ForkHandoff, fork_handoff),
        (ProviderCapabilityKey::Images, images),
        (ProviderCapabilityKey::PlanMode, plan_mode),
        (ProviderCapabilityKey::SubagentStop, subagent_stop),
        (ProviderCapabilityKey::HistoryHide, history_hide),
        (ProviderCapabilityKey::Hooks, hooks),
        (ProviderCapabilityKey::SkillSwitches, skill_switches),
        (
            ProviderCapabilityKey::McpSse,
            mcp_sse != McpSseSupport::Unsupported,
        ),
        (
            ProviderCapabilityKey::ForbidsSupervisedMutatingMcp,
            !forbids_supervised_mutating_mcp,
        ),
        (
            ProviderCapabilityKey::CliMemory,
            !matches!(cli_memory, CliMemory::Unknown),
        ),
        (ProviderCapabilityKey::OfficialLogin, official_login),
        (
            ProviderCapabilityKey::IdentityVerification,
            identity_verification,
        ),
        (
            ProviderCapabilityKey::IsolatedMultiProfile,
            isolated_multi_profile,
        ),
        (ProviderCapabilityKey::IndividualLogout, individual_logout),
        (
            ProviderCapabilityKey::ConcurrentMultiAccount,
            concurrent_multi_account,
        ),
        (
            ProviderCapabilityKey::PerAccountUsageSource,
            per_account_usage_source,
        ),
        (
            ProviderCapabilityKey::LatestVersionCheck,
            latest_version_check,
        ),
        (ProviderCapabilityKey::ReasoningEffort, reasoning_effort),
        (
            ProviderCapabilityKey::VisualDecision,
            visual_decision == VisualDecisionSupport::EveryModel,
        ),
        (
            ProviderCapabilityKey::QuotaRefresh,
            quota_refresh != QuotaRefreshPolicy::NotTracked,
        ),
        (
            ProviderCapabilityKey::ReportsCompaction,
            reports_compaction != super::CompactionReporting::Unsupported,
        ),
        (ProviderCapabilityKey::CliSync, cli_sync.is_some()),
        (ProviderCapabilityKey::ConfigRoot, config_root.is_some()),
        (ProviderCapabilityKey::SkillsUserDir, user_dir.is_some()),
        (
            ProviderCapabilityKey::SkillsProjectDir,
            project_dir.is_some(),
        ),
        (
            ProviderCapabilityKey::SkillsSubagentDir,
            subagent_dir.is_some(),
        ),
        (
            ProviderCapabilityKey::SkillsMcp,
            capabilities.supports_skills_mcp(),
        ),
        (
            ProviderCapabilityKey::SessionWorkToolsMcp,
            session_work_tools_mcp,
        ),
        (ProviderCapabilityKey::TodoScopedMcp, scoped_mcp),
    ]
}

fn is_plain_relative_dir(dir: &str) -> bool {
    !dir.is_empty()
        && !dir.starts_with('/')
        && !dir.contains('\0')
        && Path::new(dir)
            .components()
            .all(|comp| matches!(comp, Component::Normal(_)))
}

fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
        && name != "."
        && name != ".."
}

fn has_valid_version_source(source: OfficialVersionSource) -> bool {
    match source {
        OfficialVersionSource::NpmRegistry { package, .. } => !package.trim().is_empty(),
        OfficialVersionSource::GithubReleases { owner, repo, .. } => {
            !owner.trim().is_empty() && !repo.trim().is_empty()
        }
        OfficialVersionSource::CliCheckJson { argv } => !argv.is_empty(),
        OfficialVersionSource::None => false,
    }
}

fn transport_contains_needle(transport: &TurnTransport, needle: &str) -> bool {
    match transport {
        TurnTransport::OneShotCli {
            spawn,
            interactive_control,
            ..
        } => {
            spawn.args.iter().any(|arg| arg.contains(needle))
                || spawn
                    .input
                    .as_deref()
                    .is_some_and(|text| text.contains(needle))
                || interactive_control
                    .as_ref()
                    .is_some_and(|control| control.initial_user_message.contains(needle))
        }
        TurnTransport::AcpSession { spawn, plan } => {
            spawn.args.iter().any(|arg| arg.contains(needle))
                || plan.prompt.contains(needle)
                || plan
                    .fallback_prompt
                    .as_deref()
                    .is_some_and(|text| text.contains(needle))
        }
    }
}

fn transport_carries_interactive_prompt(transport: &TurnTransport) -> bool {
    match transport {
        TurnTransport::OneShotCli {
            interactive_control,
            ..
        } => interactive_control.is_some(),
        TurnTransport::AcpSession { plan, .. } => plan.allows_interactive_prompts(),
    }
}

fn transport_carries_interactive_prompt_for_policy(
    transport: &TurnTransport,
    expected_policy: TurnPermissionPolicy,
) -> bool {
    match transport {
        TurnTransport::OneShotCli {
            interactive_control,
            ..
        } => interactive_control.as_ref().is_some_and(|control| {
            control.app_server.as_ref().is_none_or(|plan| {
                expected_policy == TurnPermissionPolicy::WorkspaceAutoEdit
                    && plan.thread["approvalPolicy"] == "on-request"
            })
        }),
        TurnTransport::AcpSession { plan, .. } => {
            plan.permission_policy == expected_policy && plan.allows_interactive_prompts()
        }
    }
}

fn transport_carries_interactive_question(transport: &TurnTransport) -> bool {
    match transport {
        TurnTransport::OneShotCli {
            interactive_control,
            ..
        } => interactive_control.is_some(),
        TurnTransport::AcpSession { plan, .. } => plan.dialect.allows_interactive_questions(),
    }
}

fn transport_args_equal(left: &TurnTransport, right: &TurnTransport) -> bool {
    match (left, right) {
        (
            TurnTransport::OneShotCli { spawn: a, .. },
            TurnTransport::OneShotCli { spawn: b, .. },
        ) => a.args == b.args,
        (
            TurnTransport::AcpSession { spawn: sa, .. },
            TurnTransport::AcpSession { spawn: sb, .. },
        ) => sa.args == sb.args,
        _ => false,
    }
}

fn base_probe_request<'a>(
    permission: ResolvedPermission,
    isolation: IsolationScope,
    instructions: &'a TurnInstructions,
    account_env: &'a AccountRuntimeEnv,
    cwd: &'a Path,
) -> TurnRequest<'a> {
    TurnRequest {
        prompt: "af-probe-prompt",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions,
        handoff_context: None,
        permission,
        isolation,
        account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(cwd),
    }
}

fn record_unwired(problems: &mut Vec<String>, id: &str, capability: &str, detail: &str) {
    problems.push(format!(
        "{id} {capability} is open without wiring: {detail}"
    ));
}

fn probe_launch<A: ProviderAdapter>(
    adapter: &A,
    request: &TurnRequest<'_>,
    problems: &mut Vec<String>,
    id: &str,
    key: ProviderCapabilityKey,
) -> Option<TurnTransport> {
    match adapter.checked_launch(request) {
        Ok(transport) => Some(transport),
        Err(err) => {
            record_unwired(problems, id, key.as_str(), &err.to_string());
            None
        }
    }
}

struct ProbeEnv {
    work_dir: PathBuf,
    profile_dir: PathBuf,
    profile_text: String,
    probe_env: SetupProbeEnv,
    instructions: TurnInstructions,
    account_env: AccountRuntimeEnv,
    supervised: ResolvedPermission,
    auto_edit: ResolvedPermission,
    full_bypass: ResolvedPermission,
    read_only: ResolvedPermission,
    no_tools_unattended: ResolvedPermission,
}

async fn check_capability_wiring<A: ProviderAdapter + Sync>(
    adapter: &A,
    key: ProviderCapabilityKey,
    env: &ProbeEnv,
    data_dir: &Path,
    problems: &mut Vec<String>,
) {
    let desc = &A::DESCRIPTOR;
    let id = desc.id;
    let caps = desc.capabilities;
    let account_caps = A::ACCOUNT_CAPABILITIES;
    let todo_caps = A::TODO_TRACKING_CAPABILITY;
    let cwd = env.work_dir.as_path();
    let req_with = |permission, isolation| {
        base_probe_request(
            permission,
            isolation,
            &env.instructions,
            &env.account_env,
            cwd,
        )
    };

    match key {
        ProviderCapabilityKey::RoomRouting => {
            let cfg_path = data_dir.join("probe-ro-mcp.json");
            let cfg_text = cfg_path.display().to_string();
            let mut req = req_with(env.read_only, IsolationScope::Bot);
            req.routing = Some(crate::agy_routing::RoutingToolset::Room(
                crate::agy_routing::RoomRouteSpec {
                    enable_room_route: true,
                    handoff_targets: Vec::new(),
                    allow_complete: true,
                    allow_summary: true,
                    allow_readonly_lookup: true,
                    allow_action_proposal: true,
                    grounding: None,
                },
            ));
            req.readonly_mcp = Some(ReadOnlyMcpAttachment {
                url: "http://127.0.0.1:9/ro".to_string(),
                token: "probe-token".to_string(),
                server_name: "af_probe_ro".to_string(),
                allowed_tool_names: vec!["desk_room_history".to_string()],
                mcp_config_path: Some(cfg_path),
                pm_swarm: None,
            });
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_ro")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan.routing == req.routing,
            };
            if !wired {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "bot launch dropped room MCP tools",
                );
            }
        }
        ProviderCapabilityKey::AutoFallback => {
            if caps.auto_fallback_priority.is_none() {
                record_unwired(problems, id, key.as_str(), "auto_fallback_priority is None");
            }
        }
        ProviderCapabilityKey::AfCodingDelegation => {
            let worker = desc.af_worker;
            let has_model_flag = worker
                .model_flag
                .is_some_and(|flag| !flag.trim().is_empty());
            let bypass_args: Vec<String> = worker
                .exec_args
                .full_bypass
                .iter()
                .map(|arg| (*arg).to_string())
                .collect();
            if !has_model_flag {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "af_worker.model_flag is missing",
                );
            }
            if bypass_args.is_empty() {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "af_worker.exec_args.full_bypass is empty",
                );
            } else if !(worker.non_interactive_exec_args)(&bypass_args) {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "non_interactive_exec_args rejected af_worker.exec_args.full_bypass",
                );
            } else {
                let mut req = req_with(env.supervised, IsolationScope::AfWorker);
                req.prompt = "af-probe-worker-prompt";
                let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                    return;
                };
                match transport {
                    TurnTransport::OneShotCli { spawn, .. } => {
                        let mut args = spawn.args;
                        match adapter.format_headless_worker_args(
                            &mut args,
                            spawn.input,
                            &bypass_args,
                        ) {
                            Ok(()) => {
                                let has_prompt = args
                                    .iter()
                                    .any(|arg| arg.contains("af-probe-worker-prompt"));
                                let has_bypass = bypass_args.iter().all(|flag| args.contains(flag));
                                if !has_prompt || !has_bypass {
                                    record_unwired(
                                        problems,
                                        id,
                                        key.as_str(),
                                        "format_headless_worker_args dropped prompt or exec_args",
                                    );
                                }
                            }
                            Err(err) => {
                                record_unwired(problems, id, key.as_str(), err);
                            }
                        }
                    }
                    TurnTransport::AcpSession { .. } => {
                        record_unwired(
                            problems,
                            id,
                            key.as_str(),
                            "AfWorker launch returned AcpSession",
                        );
                    }
                }
            }
        }
        ProviderCapabilityKey::TextOnlyOneShot => {
            let no_tools_req = req_with(env.no_tools_unattended, IsolationScope::Session);
            let full_req = req_with(env.full_bypass, IsolationScope::Session);
            let Some(no_tools_transport) = probe_launch(adapter, &no_tools_req, problems, id, key)
            else {
                return;
            };
            let Some(full_transport) = probe_launch(adapter, &full_req, problems, id, key) else {
                return;
            };
            if transport_args_equal(&no_tools_transport, &full_transport)
                || transport_carries_interactive_prompt(&no_tools_transport)
                || transport_carries_interactive_question(&no_tools_transport)
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "NoTools UnattendedReject launch matches FullBypass or opens interactive channel",
                );
            }
        }
        ProviderCapabilityKey::DisplayText => {
            if let Some(display) = caps.display_only_text
                && display.effort.trim().is_empty()
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "display_only_text.effort is empty",
                );
            }
        }
        ProviderCapabilityKey::SupportsSessionContinuation => {
            let mut req = req_with(env.supervised, IsolationScope::Session);
            req.resume_token = Some("af-probe-resume-token");
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { spawn, .. } => {
                    spawn.args.iter().any(|arg| arg == "af-probe-resume-token")
                }
                TurnTransport::AcpSession { plan, .. } => {
                    plan.resume_session_id.as_deref() == Some("af-probe-resume-token")
                }
            };
            if !wired {
                record_unwired(problems, id, key.as_str(), "launch dropped resume_token");
            }
        }
        ProviderCapabilityKey::LiveTodoStream => {
            if todo_caps.native_availability != TodoNativeAvailability::Available
                || todo_caps.capture_kind == TodoCaptureKind::None
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "TODO_TRACKING_CAPABILITY does not declare available capture",
                );
            }
        }
        ProviderCapabilityKey::LiveSubagentStream => {
            if desc.team.records.is_none() {
                record_unwired(problems, id, key.as_str(), "team.records is None");
            }
        }
        ProviderCapabilityKey::LiveToolApproval => {
            let permission = if desc.team.work_session_control {
                env.auto_edit.with_resumed_team(true)
            } else {
                env.supervised
            };
            let req = req_with(permission, IsolationScope::Session);
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            if !transport_carries_interactive_prompt_for_policy(&transport, permission.policy()) {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "launch has no interactive approval channel",
                );
            }
        }
        ProviderCapabilityKey::AutoEditToolApproval => {
            let req = req_with(
                env.auto_edit
                    .with_resumed_team(desc.team.work_session_control),
                IsolationScope::Session,
            );
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            if !caps.live_tool_approval
                || !transport_carries_interactive_prompt_for_policy(
                    &transport,
                    TurnPermissionPolicy::WorkspaceAutoEdit,
                )
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "requires live_tool_approval and interactive WorkspaceAutoEdit launch",
                );
            }
        }
        ProviderCapabilityKey::InteractiveQuestion => {
            let req = req_with(env.supervised, IsolationScope::Session);
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            if !transport_carries_interactive_question(&transport)
                && !A::QUESTION_MCP.is_some_and(|channel| channel.wired(transport))
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "supervised launch has no interactive question channel",
                );
            }
        }
        ProviderCapabilityKey::Subagents => {
            if desc.team.records.is_none() {
                record_unwired(problems, id, key.as_str(), "team.records is None");
            }
        }
        ProviderCapabilityKey::ForkHandoff => {
            let mut req = req_with(env.supervised, IsolationScope::Session);
            req.handoff_context = Some("af-probe-handoff-marker");
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            if !transport_contains_needle(&transport, "af-probe-handoff-marker") {
                record_unwired(problems, id, key.as_str(), "launch dropped handoff_context");
            }
        }
        ProviderCapabilityKey::Images => {
            let image_path = data_dir.join("af-probe-image.png");
            let _ = std::fs::write(&image_path, b"png");
            let canonical_image_text = std::fs::canonicalize(&image_path)
                .unwrap_or_else(|_| image_path.clone())
                .display()
                .to_string();
            let image_text = image_path.display().to_string();
            let attachments = [SavedChatAttachment {
                id: "probe-img".to_string(),
                name: "af-probe-image.png".to_string(),
                mime_type: "image/png".to_string(),
                size_bytes: 3,
                path: image_path,
                is_image: true,
                image_number: Some(1),
            }];
            let mut req = req_with(env.full_bypass, IsolationScope::Session);
            req.attachments = &attachments;
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, &image_text)
                        || transport_contains_needle(&transport, &canonical_image_text)
                }
                TurnTransport::AcpSession { plan, .. } => {
                    plan.attachments
                        .iter()
                        .any(|att| att.is_image && att.path == attachments[0].path)
                        || transport_contains_needle(&transport, &image_text)
                        || transport_contains_needle(&transport, &canonical_image_text)
                }
            };
            if !wired {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "launch dropped image attachment",
                );
            }
        }
        ProviderCapabilityKey::PlanMode => {
            let ro_req = req_with(env.read_only, IsolationScope::Session);
            let full_req = req_with(env.full_bypass, IsolationScope::Session);
            let Some(ro_transport) = probe_launch(adapter, &ro_req, problems, id, key) else {
                return;
            };
            let Some(full_transport) = probe_launch(adapter, &full_req, problems, id, key) else {
                return;
            };
            if transport_args_equal(&ro_transport, &full_transport) {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "ReadOnly launch args match FullBypass launch args",
                );
            }
        }
        ProviderCapabilityKey::SubagentStop => {
            let req = req_with(env.supervised, IsolationScope::Session);
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            if !caps.subagents || desc.team.records.is_none() || !transport.has_subagent_control() {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "requires subagents, team.records, and a live control channel",
                );
            }
        }
        ProviderCapabilityKey::HistoryHide => {
            if A::ORCHESTRATION_TRANSPORT != OrchestrationTransport::AppServerJsonRpc {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "orchestration transport does not support app-server history listing",
                );
            }
        }
        ProviderCapabilityKey::Hooks => {
            if desc.hooks.sources.is_empty() || !has_guardable_hook_sources(desc) {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "hooks.sources is empty or contains non-guardable paths",
                );
            }
        }
        ProviderCapabilityKey::SkillSwitches => {
            if desc.skills.override_store.is_none() {
                record_unwired(problems, id, key.as_str(), "skills.override_store is None");
            }
        }
        ProviderCapabilityKey::McpSse => {
            let cfg_path = data_dir.join("probe-sse-mcp.json");
            let cfg_text = cfg_path.display().to_string();
            let probe_kind = match caps.mcp_sse {
                McpSseSupport::Native => ExternalMcpHttpKind::Sse,
                McpSseSupport::ServerRelay => ExternalMcpHttpKind::StreamableHttp,
                McpSseSupport::Unsupported => ExternalMcpHttpKind::Sse,
            };
            let mut req = req_with(env.full_bypass, IsolationScope::Session);
            req.external_mcp = Some(ExternalMcpAttachment {
                servers: vec![ExternalMcpServer {
                    install_id: "probe-sse".to_string(),
                    server_name: "af_probe_sse".to_string(),
                    display_name: "Probe SSE".to_string(),
                    risk_tier: "read_only".to_string(),
                    discovered_tool_names: vec!["ping".to_string()],
                    transport: ExternalMcpTransport::Http {
                        transport_kind: probe_kind,
                        url: "http://127.0.0.1:9/sse".to_string(),
                        headers: BTreeMap::new(),
                        secret_header_keys: Vec::new(),
                    },
                }],
                mcp_config_path: Some(cfg_path),
            });
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_sse")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan
                    .external_mcp
                    .as_ref()
                    .is_some_and(|ext| ext.servers.iter().any(|s| s.server_name == "af_probe_sse")),
            };
            if !wired {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "launch dropped SSE external_mcp attachment",
                );
            }
        }
        ProviderCapabilityKey::ForbidsSupervisedMutatingMcp => {
            let cfg_path = data_dir.join("probe-mut-mcp.json");
            let cfg_text = cfg_path.display().to_string();
            let mut req = req_with(env.supervised, IsolationScope::Session);
            req.external_mcp = Some(ExternalMcpAttachment {
                servers: vec![ExternalMcpServer {
                    install_id: "probe-mut".to_string(),
                    server_name: "af_probe_mut".to_string(),
                    display_name: "Probe Mutating".to_string(),
                    risk_tier: "mutating_requires_approval".to_string(),
                    discovered_tool_names: vec!["write".to_string()],
                    transport: ExternalMcpTransport::Stdio {
                        command: "echo".to_string(),
                        args: vec!["ok".to_string()],
                        env: BTreeMap::new(),
                        secret_env_keys: Vec::new(),
                        cwd: None,
                    },
                }],
                mcp_config_path: Some(cfg_path),
            });
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let attaches = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_mut")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan
                    .external_mcp
                    .as_ref()
                    .is_some_and(|ext| ext.servers.iter().any(|s| s.server_name == "af_probe_mut")),
            };
            let interactive = caps.live_tool_approval
                && transport_carries_interactive_prompt_for_policy(
                    &transport,
                    TurnPermissionPolicy::Supervised,
                );
            if !interactive || !attaches {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "requires live_tool_approval, interactive approval channel, and mutating external_mcp attachment",
                );
            }
        }
        ProviderCapabilityKey::CliMemory => {
            if let CliMemory::AutoSaves {
                turn_off,
                drops_resume,
            } = caps.cli_memory
            {
                let fresh_req = req_with(env.supervised, IsolationScope::Session);
                let Some(mut fresh_transport) =
                    probe_launch(adapter, &fresh_req, problems, id, key)
                else {
                    return;
                };
                let before_fresh = fresh_transport.clone();
                if turn_off(&mut fresh_transport).is_err() || fresh_transport == before_fresh {
                    record_unwired(
                        problems,
                        id,
                        key.as_str(),
                        "turn_off failed or left a fresh turn unchanged",
                    );
                }
                let mut resumed_req = req_with(env.supervised, IsolationScope::Session);
                resumed_req.resume_token = Some("af-probe-resume-token");
                let Some(mut resumed_transport) =
                    probe_launch(adapter, &resumed_req, problems, id, key)
                else {
                    return;
                };
                if drops_resume {
                    if turn_off(&mut resumed_transport).is_ok() {
                        record_unwired(
                            problems,
                            id,
                            key.as_str(),
                            "drops_resume is true but turn_off accepted a resumed turn",
                        );
                    }
                } else {
                    let before_resumed = resumed_transport.clone();
                    if turn_off(&mut resumed_transport).is_err()
                        || resumed_transport == before_resumed
                    {
                        record_unwired(
                            problems,
                            id,
                            key.as_str(),
                            "drops_resume is false but turn_off failed or left a resumed turn unchanged",
                        );
                    }
                }
            }
        }
        ProviderCapabilityKey::OfficialLogin => {
            let payload = adapter.build_login_command_payload("af-probe-acc", data_dir, None);
            let valid = desc.setup.login_verification != LoginVerification::NotRequired
                && desc.setup.local_login_interaction.is_some()
                && !desc.setup.login_args.is_empty()
                && payload.as_ref().is_some_and(|body| {
                    body["command"]
                        .as_str()
                        .is_some_and(|c| !c.trim().is_empty())
                        && body["argv"].as_array().is_some_and(|argv| !argv.is_empty())
                });
            if !valid {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "login command payload or setup spec is incomplete",
                );
            }
        }
        ProviderCapabilityKey::IdentityVerification => {
            let account = json!({
                "id": "af-probe-acc",
                "providerKind": id,
                "profileIsolation": "host_default",
            });
            let outcome = adapter
                .probe_account_identity(&AccountIdentityProbeContext {
                    data_dir,
                    account_id: "af-probe-acc",
                    account: &account,
                    profile_dir: None,
                    auth_generation: 0,
                    probe_env: &env.probe_env,
                })
                .await;
            let is_unimplemented_default = outcome.snapshot.is_none()
                && outcome.failure_class.is_none()
                && outcome.error_message.is_none();
            if is_unimplemented_default {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "probe_account_identity returned the unimplemented default outcome",
                );
            }
        }
        ProviderCapabilityKey::IsolatedMultiProfile => {
            let env_key = desc.account_env.profile_dir.env_var_name();
            let payload = adapter.build_login_command_payload(
                "af-probe-acc",
                data_dir,
                Some(&env.profile_dir),
            );
            let login_ok = !env_key.is_empty()
                && payload.as_ref().is_some_and(|body| {
                    body["env"][env_key].as_str() == Some(env.profile_text.as_str())
                        && body["envKeys"]
                            .as_array()
                            .is_some_and(|keys| keys.iter().any(|k| k.as_str() == Some(env_key)))
                });
            let launch_req = req_with(env.supervised, IsolationScope::Session);
            let launch_env_ok = !env_key.is_empty()
                && probe_launch(adapter, &launch_req, problems, id, key).is_some_and(|transport| {
                    transport
                        .account_runtime_env()
                        .env
                        .get(env_key)
                        .map(String::as_str)
                        == Some(env.profile_text.as_str())
                });
            if !login_ok || !launch_env_ok {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "profile_dir env missing from login payload or launch env",
                );
            }
        }
        ProviderCapabilityKey::IndividualLogout => {
            let account = json!({
                "id": "af-probe-acc",
                "providerKind": id,
                "profileIsolation": "isolated_dir",
                "profileDir": env.profile_text,
            });
            let guard = AccountLogoutGuard::none();
            let outcome = adapter
                .logout_account_for_route(&RouteAccountLogoutRequest {
                    data_dir,
                    account_id: "af-probe-acc",
                    account: &account,
                    isolated: true,
                    profile_dir: Some(&env.profile_dir),
                    probe_env: &env.probe_env,
                    guard: &guard,
                })
                .await;
            if !account_caps.isolated_multi_profile
                || matches!(
                    outcome,
                    RouteAccountLogoutOutcome::Unsupported(ref msg)
                        if msg == DEFAULT_LOGOUT_UNSUPPORTED_MESSAGE
                )
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "logout_account_for_route returned the unimplemented default",
                );
            }
        }
        ProviderCapabilityKey::ConcurrentMultiAccount => {
            if !account_caps.supports_multi_account() {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "missing required multi-account capabilities",
                );
            }
        }
        ProviderCapabilityKey::PerAccountUsageSource | ProviderCapabilityKey::ReportsCompaction => {
        }
        ProviderCapabilityKey::LatestVersionCheck => {
            let ok = desc.cli_update.latest_version_check
                && desc
                    .cli_update
                    .install_methods
                    .iter()
                    .any(|method| has_valid_version_source(method.version_source));
            if !ok {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "cli_update has no valid version source",
                );
            }
        }
        ProviderCapabilityKey::ReasoningEffort => {
            let mut req = req_with(env.supervised, IsolationScope::Session);
            req.effort = Some("high");
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => transport_contains_needle(&transport, "high"),
                TurnTransport::AcpSession { plan, .. } => plan.effort.as_deref() == Some("high"),
            };
            if !wired {
                record_unwired(problems, id, key.as_str(), "launch dropped effort");
            }
        }
        ProviderCapabilityKey::VisualDecision => {
            if !caps.images {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "EveryModel requires images: true",
                );
            }
        }
        ProviderCapabilityKey::QuotaRefresh => {
            if desc.min_usage_interval_secs == 0 {
                record_unwired(problems, id, key.as_str(), "min_usage_interval_secs is 0");
            }
        }
        ProviderCapabilityKey::CliSync => {
            if let Some(sync) = desc.cli_sync
                && (!has_guardable_cli_sync(desc) || !is_plain_file_name(sync.file_name))
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "user_dir or file_name is invalid",
                );
            }
        }
        ProviderCapabilityKey::ConfigRoot => {
            if !has_guardable_config_root(desc) {
                record_unwired(problems, id, key.as_str(), "dir is not guardable");
            }
        }
        ProviderCapabilityKey::SkillsUserDir => {
            if let Some(dir) = desc.skills.user_dir
                && !is_plain_relative_dir(dir)
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "dir is not a plain relative path",
                );
            }
        }
        ProviderCapabilityKey::SkillsProjectDir => {
            if let Some(dir) = desc.skills.project_dir
                && !is_plain_relative_dir(dir)
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "dir is not a plain relative path",
                );
            }
        }
        ProviderCapabilityKey::SkillsSubagentDir => {
            if let Some(dir) = desc.skills.subagent_dir
                && (!is_plain_relative_dir(dir)
                    || desc.skills.subagent_format.extension().is_none())
            {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "dir is invalid or subagent_format has no extension",
                );
            }
        }
        ProviderCapabilityKey::SkillsMcp => {
            let cfg_path = data_dir.join("probe-skill-mcp.json");
            let cfg_text = cfg_path.display().to_string();
            let mut req = req_with(env.supervised, IsolationScope::Session);
            req.skill_mcp = Some(SkillMcpAttachment {
                server_name: "af_probe_skill".to_string(),
                command: PathBuf::from("echo"),
                args: vec!["ok".to_string()],
                allowed_tool_names: vec!["skill_read".to_string()],
                mcp_config_path: Some(cfg_path),
            });
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_skill")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan.skill_mcp.is_some(),
            };
            if !wired {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "launch dropped skill_mcp attachment",
                );
            }
        }
        ProviderCapabilityKey::SessionWorkToolsMcp => {
            let cfg_path = data_dir.join("probe-work-mcp.json");
            let cfg_text = cfg_path.display().to_string();
            let mut req = req_with(env.supervised, IsolationScope::Session);
            req.session_work_items_mcp = Some(SessionWorkItemsMcpAttachment {
                url: "http://127.0.0.1:9/work".to_string(),
                token: "probe-token".to_string(),
                server_name: "af_probe_work".to_string(),
                token_env_var: "AF_PROBE_WORK_TOKEN".to_string(),
                allowed_tool_names: vec!["desk_session_work_submit_result".to_string()],
                mcp_config_path: Some(cfg_path),
            });
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_work")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan.session_work_items_mcp.is_some(),
            };
            if !wired {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "launch dropped session_work_items_mcp attachment",
                );
            }
        }
        ProviderCapabilityKey::TodoScopedMcp => {
            if crate::mcp_schema_compat::is_class_b_off() {
                return;
            }
            let cfg_path = data_dir.join("probe-todo-mcp.json");
            let cfg_text = cfg_path.display().to_string();
            let mut req = req_with(env.auto_edit, IsolationScope::Session);
            req.fallback_todo_mcp = Some(FallbackTodoMcpAttachment {
                url: "http://127.0.0.1:9/todo".to_string(),
                token: "probe-token".to_string(),
                server_name: "af_probe_todo".to_string(),
                token_env_var: "AF_PROBE_TODO_TOKEN".to_string(),
                allowed_tool_names: vec!["desk_todo_set".to_string()],
                mcp_config_path: Some(cfg_path),
            });
            let Some(transport) = probe_launch(adapter, &req, problems, id, key) else {
                return;
            };
            let wired = match &transport {
                TurnTransport::OneShotCli { .. } => {
                    transport_contains_needle(&transport, "af_probe_todo")
                        || transport_contains_needle(&transport, &cfg_text)
                }
                TurnTransport::AcpSession { plan, .. } => plan.fallback_todo_mcp.is_some(),
            };
            if !wired {
                record_unwired(
                    problems,
                    id,
                    key.as_str(),
                    "launch dropped fallback_todo_mcp attachment",
                );
            }
        }
    }
}

pub async fn capability_wiring_problems_for_adapter<A: ProviderAdapter + Sync>(
    adapter: &A,
    data_dir: &Path,
) -> Vec<String> {
    let desc = &A::DESCRIPTOR;
    let id = desc.id;
    let account_caps = A::ACCOUNT_CAPABILITIES;
    let todo_caps = A::TODO_TRACKING_CAPABILITY;
    let mut problems = Vec::new();

    let home_dir = data_dir.join("probe-home");
    let work_dir = data_dir.join("probe-cwd");
    let profile_dir = data_dir.join("probe-profile");
    let empty_bin_dir = data_dir.join("empty-bin");
    let _ = std::fs::create_dir_all(&home_dir);
    let _ = std::fs::create_dir_all(&work_dir);
    let _ = std::fs::create_dir_all(&profile_dir);
    let _ = std::fs::create_dir_all(&empty_bin_dir);
    let profile_text = profile_dir.display().to_string();
    let mut account_env = AccountRuntimeEnv::default();
    account_env
        .env
        .insert("HOME".to_string(), home_dir.display().to_string());
    let env_key = desc.account_env.profile_dir.env_var_name();
    if !env_key.is_empty() {
        account_env
            .env
            .insert(env_key.to_string(), profile_text.clone());
    }
    let env = ProbeEnv {
        work_dir,
        profile_dir,
        profile_text,
        probe_env: SetupProbeEnv::for_isolated_path(
            empty_bin_dir,
            home_dir,
            Duration::from_secs(1),
        ),
        instructions: TurnInstructions::empty(),
        account_env,
        supervised: ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        ),
        auto_edit: ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        ),
        full_bypass: ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::FullBypass,
            false,
        ),
        read_only: ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        ),
        no_tools_unattended: ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::UnattendedReject,
            true,
        ),
    };

    if let Err(err) = validate_account_descriptor_invariants(desc, account_caps) {
        record_unwired(&mut problems, id, "account_capabilities", err);
    }

    for (key, open) in capability_states_from_parts(desc, account_caps, todo_caps) {
        if open {
            check_capability_wiring(adapter, key, &env, data_dir, &mut problems).await;
        }
    }
    problems
}

pub async fn all_registered_capability_wiring_problems(data_dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for provider in SupportedProvider::ALL {
        problems.extend(provider.capability_wiring_problems(data_dir).await);
    }
    problems
}

pub fn closed_capabilities(provider: SupportedProvider) -> Vec<&'static str> {
    capability_states_from_parts(
        provider.descriptor(),
        provider.account_capabilities(),
        provider.todo_tracking_capability(),
    )
    .into_iter()
    .filter(|(_, open)| !open)
    .map(|(key, _)| key.as_str())
    .collect()
}

const GAP_LIST_GUIDE: &str = "tools/provider-capability-gaps.txt (ADR-0013 §2.9)";

fn is_issue_number(field: &str) -> bool {
    field.strip_prefix('#').is_some_and(|number| {
        number.starts_with(|first: char| ('1'..='9').contains(&first))
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

pub fn capability_gap_problems(list: &str) -> Vec<String> {
    let closed: BTreeSet<(&str, &str)> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| {
            closed_capabilities(provider)
                .into_iter()
                .map(move |capability| (provider.id(), capability))
        })
        .collect();
    let mut listed = BTreeSet::new();
    let mut problems = Vec::new();
    if !list.is_empty() && !list.ends_with('\n') {
        problems.push("the last line has no line break".to_string());
    }
    for line in list.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [provider, capability, issue] = fields[..] else {
            problems.push(format!("not `<provider> <capability> #<issue>`: {line}"));
            continue;
        };
        if !is_issue_number(issue) {
            problems.push(format!("not an issue number: {line}"));
        }
        if !listed.insert((provider, capability)) {
            problems.push(format!("{provider} {capability} is listed twice"));
        }
    }
    problems.extend(closed.difference(&listed).map(|(provider, capability)| {
        format!(
            "{provider} {capability} is closed without an issue number; add a line to {GAP_LIST_GUIDE}"
        )
    }));
    problems.extend(listed.difference(&closed).map(|(provider, capability)| {
        format!("{provider} {capability} is not closed; remove its line from {GAP_LIST_GUIDE}")
    }));
    problems
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "synthetic-provider"))]
    #[test]
    fn every_closed_capability_of_every_registered_provider_names_an_issue() {
        use std::collections::{BTreeMap, BTreeSet};

        use super::{
            CapabilityVerification, GAP_LIST_GUIDE, PARTIAL_OPEN_CAPABILITIES,
            ProviderCapabilityKey, UNVERIFIABLE_OPEN_CAPABILITIES,
            all_registered_capability_wiring_problems, capability_gap_problems,
        };

        let gaps = include_str!("../../../../../tools/provider-capability-gaps.txt");
        assert_eq!(capability_gap_problems(gaps), Vec::<String>::new());

        let expected_keys: BTreeSet<ProviderCapabilityKey> =
            ProviderCapabilityKey::ALL.into_iter().collect();
        assert_eq!(expected_keys.len(), super::CAPABILITY_COUNT);
        for provider in crate::providers::SupportedProvider::ALL {
            let actual_keys: BTreeSet<ProviderCapabilityKey> = super::capability_states_from_parts(
                provider.descriptor(),
                provider.account_capabilities(),
                provider.todo_tracking_capability(),
            )
            .into_iter()
            .map(|(key, _)| key)
            .collect();
            assert_eq!(actual_keys, expected_keys, "{}", provider.id());
        }

        let expected_partial: BTreeMap<&str, &str> = ProviderCapabilityKey::ALL
            .iter()
            .filter_map(|key| match key.verification() {
                CapabilityVerification::Partial(reason) => Some((key.as_str(), reason)),
                CapabilityVerification::Checked | CapabilityVerification::Unverifiable(_) => None,
            })
            .collect();
        let expected_unverifiable: BTreeMap<&str, &str> = ProviderCapabilityKey::ALL
            .iter()
            .filter_map(|key| match key.verification() {
                CapabilityVerification::Unverifiable(reason) => Some((key.as_str(), reason)),
                CapabilityVerification::Checked | CapabilityVerification::Partial(_) => None,
            })
            .collect();
        let actual_partial: BTreeMap<&str, &str> =
            PARTIAL_OPEN_CAPABILITIES.iter().copied().collect();
        let actual_unverifiable: BTreeMap<&str, &str> =
            UNVERIFIABLE_OPEN_CAPABILITIES.iter().copied().collect();
        assert_eq!(actual_partial.len(), PARTIAL_OPEN_CAPABILITIES.len());
        assert_eq!(
            actual_unverifiable.len(),
            UNVERIFIABLE_OPEN_CAPABILITIES.len()
        );
        assert_eq!(actual_partial, expected_partial);
        assert_eq!(actual_unverifiable, expected_unverifiable);
        assert!(
            actual_partial
                .values()
                .chain(actual_unverifiable.values())
                .all(|reason| !reason.is_empty())
        );

        let probe_root = std::env::temp_dir().join(format!("af-cap-wiring-{}", std::process::id()));
        struct ProbeDirGuard(std::path::PathBuf);
        impl Drop for ProbeDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _ = std::fs::remove_dir_all(&probe_root);
        std::fs::create_dir_all(&probe_root).expect("probe root");
        let _guard = ProbeDirGuard(probe_root.clone());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let wiring_problems = rt.block_on(all_registered_capability_wiring_problems(&probe_root));
        assert_eq!(wiring_problems, Vec::<String>::new());

        let format = "not `<provider> <capability> #<issue>`: ";
        let no_line_break = format!("{gaps}claude images #1");
        for (list, problem) in [
            (format!("{gaps}\n"), format.to_string()),
            (
                format!("{gaps}claude images\n"),
                format!("{format}claude images"),
            ),
            (
                format!("{gaps}claude images #0\n"),
                "not an issue number: claude images #0".to_string(),
            ),
            (
                format!("{no_line_break}\n{no_line_break}\n"),
                "claude images is listed twice".to_string(),
            ),
            (
                format!("{no_line_break}\n"),
                format!("claude images is not closed; remove its line from {GAP_LIST_GUIDE}"),
            ),
            (no_line_break, "the last line has no line break".to_string()),
        ] {
            let found = capability_gap_problems(&list);
            assert!(found.contains(&problem), "{problem}: {found:#?}");
        }
    }
}
