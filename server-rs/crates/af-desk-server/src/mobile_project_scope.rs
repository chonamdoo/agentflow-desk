use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use af_desk_db::{
    AutomationRecord, BotOwned, DbError, DeskDb, EventRecord, InboxItemRecord, RunnerRecord,
};
use serde_json::{Value, json};

use crate::af_inbox_id::{AF_INBOX_FRAME_DB_LIMIT, is_af_inbox_id};
use crate::event_hub::EphemeralEvent;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::recall_scope::RecallProjectScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileReadScopePolicy {
    DeniedForMobile,
    DeniedWhenProjectScoped,
    OwnerOnlyInHandler,
    ProjectScopedFilter,
    ProjectScopedResource,
    GlobalSafeNoProjectData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MobileReadRoutePolicy {
    pub pattern: &'static str,
    pub sample_path: &'static str,
    pub policy: MobileReadScopePolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealtimeEventScopePolicy {
    GlobalSafe,
    OwnerOnly,
    PayloadProjectId(&'static [&'static str]),
    PayloadProjectIdNoMobileReadonly(&'static [&'static str]),
    FilterProjectIdList(&'static str),
    SessionBound,
    ArtifactBound,
    InboxBound,
    AutomationBound,
    QaBound,
    BotOrRoomBound,
    BotGenUiBound,
    ScheduleBound,
    FilterAutomationIdList,
    FilterSettings(&'static str),
    FilterHostResources,
    ChannelTicketBound,
    ConflictBound,
    RunnerBound,
    RecordedProject(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsEventViewer {
    pub owner: bool,
    pub mobile_readonly: bool,
}

impl WsEventViewer {
    pub fn needs_event_filter(self, scope: &RecallProjectScope) -> bool {
        scope.is_restricted() || !self.owner || self.mobile_readonly
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RealtimeEventPolicyEntry {
    pub event_type: &'static str,
    pub policy: RealtimeEventScopePolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealtimeFrameScopePolicy {
    GlobalSafe,
    PayloadProjectId(&'static str),
    PayloadSessionOwner,
    ScopedInboxItems,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RealtimeFramePolicyEntry {
    pub frame_type: &'static str,
    pub policy: RealtimeFrameScopePolicy,
}

const fn route_policy(
    pattern: &'static str,
    sample_path: &'static str,
    policy: MobileReadScopePolicy,
) -> MobileReadRoutePolicy {
    MobileReadRoutePolicy {
        pattern,
        sample_path,
        policy,
    }
}

const fn event_policy(
    event_type: &'static str,
    policy: RealtimeEventScopePolicy,
) -> RealtimeEventPolicyEntry {
    RealtimeEventPolicyEntry { event_type, policy }
}

pub const MOBILE_READ_ROUTE_POLICIES: &[MobileReadRoutePolicy] = &[
    route_policy(
        "/api/qa/browser",
        "/api/qa/browser",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/qa/browser/**",
        "/api/qa/browser/sessions",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/qa/mobile",
        "/api/qa/mobile",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/qa/mobile/devices/*/*/screenshot",
        "/api/qa/mobile/devices/android/emulator-5554/screenshot",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/mobile/devices/*/*/hierarchy",
        "/api/qa/mobile/devices/android/emulator-5554/hierarchy",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/mobile/devices/*/*/element-action",
        "/api/qa/mobile/devices/android/emulator-5554/element-action",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/mobile/devices/*/*/compare",
        "/api/qa/mobile/devices/android/emulator-5554/compare",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/mobile/**",
        "/api/qa/mobile/devices",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/qa-node/**",
        "/api/qa-node/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/workers",
        "/api/workers",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/workers/**",
        "/api/workers/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/cloud-web",
        "/api/cloud-web",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/cloud-web/**",
        "/api/cloud-web/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/remote-work",
        "/api/remote-work",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/remote-work/**",
        "/api/remote-work/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/network",
        "/api/network",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/network/**",
        "/api/network/devices",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/secrets",
        "/api/secrets",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/secrets/**",
        "/api/secrets/key-1",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/external-bots",
        "/api/external-bots",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/external-bots/**",
        "/api/external-bots/muse-ai",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/files",
        "/api/files",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/files/**",
        "/api/files/walkthrough",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/directories",
        "/api/directories",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/directories/**",
        "/api/directories/list",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/fs/**",
        "/api/fs/list",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/agent-config",
        "/api/agent-config",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/agent-config/**",
        "/api/agent-config/files",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/sessions/*/agent-config/loaded",
        "/api/sessions/s1/agent-config/loaded",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/sessions/*/secret-requests",
        "/api/sessions/s1/secret-requests",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/skills/sync/trust-key",
        "/api/skills/sync/trust-key",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/skills/sync/trust-key/**",
        "/api/skills/sync/trust-key/1",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/bots/backups",
        "/api/bots/backups",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/bots/backups/**",
        "/api/bots/backups/latest",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/studios/backup",
        "/api/studios/backup",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/studios/backup/**",
        "/api/studios/backup/manifest",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/lsp",
        "/api/lsp",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/lsp/**",
        "/api/lsp/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/diagnostics/harness",
        "/api/diagnostics/harness",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/providers/*/update",
        "/api/providers/codex/update",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/providers/*/update/**",
        "/api/providers/codex/update/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/providers/runtime-settings",
        "/api/providers/runtime-settings",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/providers/runtime-settings/**",
        "/api/providers/runtime-settings/validate",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/providers/*/history",
        "/api/providers/codex/history",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/providers/*/history/**",
        "/api/providers/codex/history/hide",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/provider-accounts/active-env",
        "/api/provider-accounts/active-env",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/provider-accounts/*/impact",
        "/api/provider-accounts/acc-1/impact",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/webhooks",
        "/api/webhooks",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/webhooks/**",
        "/api/webhooks/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/shutdown",
        "/api/shutdown",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/runner/**",
        "/runner/status",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/settings/feature-status",
        "/api/settings/feature-status",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/settings/install-origin/recovery",
        "/api/settings/install-origin/recovery",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/conflicts",
        "/api/conflicts",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/conflicts/**",
        "/api/conflicts/c1",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/bots/*/direct-api-budget",
        "/api/bots/b1/direct-api-budget",
        MobileReadScopePolicy::OwnerOnlyInHandler,
    ),
    route_policy(
        "/api/health",
        "/api/health",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/host/status",
        "/api/host/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/readyz",
        "/readyz",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/.well-known/afdesk/environment",
        "/.well-known/afdesk/environment",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/auth/status",
        "/api/auth/status",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/settings",
        "/api/settings",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/execution/backends",
        "/api/execution/backends",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/images/engines",
        "/api/images/engines",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/projects/config-schema",
        "/api/projects/config-schema",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/providers",
        "/api/providers",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/providers/models",
        "/api/providers/models",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/providers/contracts",
        "/api/providers/contracts",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/provider-accounts",
        "/api/provider-accounts",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/provider-accounts/*",
        "/api/provider-accounts/acc-1",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/setup/status",
        "/api/setup/status",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/setup/claude-sdk",
        "/api/setup/claude-sdk",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/updates",
        "/api/updates",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/updates/deployment",
        "/api/updates/deployment",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/updates/notes",
        "/api/updates/notes",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/github/connection",
        "/api/github/connection",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/automations/templates",
        "/api/automations/templates",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/automations/power-gate",
        "/api/automations/power-gate",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/create-options",
        "/api/bots/create-options",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/hosts",
        "/api/bots/hosts",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/templates",
        "/api/bots/templates",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/role-packs",
        "/api/bots/role-packs",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/packs",
        "/api/bots/packs",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/packs/**",
        "/api/bots/packs/p1",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/provider-bindings",
        "/api/bots/provider-bindings",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/knowledge-folders",
        "/api/bots/knowledge-folders",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/knowledge-folders/*",
        "/api/bots/knowledge-folders/kf-1",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/bots/estop",
        "/api/bots/estop",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/mobile/devices",
        "/api/mobile/devices",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/mcp-marketplace/catalog",
        "/api/mcp-marketplace/catalog",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/mcp-marketplace/installs",
        "/api/mcp-marketplace/installs",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/voice/voices",
        "/api/voice/voices",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/voice/local",
        "/api/voice/local",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/voice/local/**",
        "/api/voice/local/models",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/voice/readAloud/engine",
        "/api/voice/readAloud/engine",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/af/review/status",
        "/api/af/review/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/af/diagnostics",
        "/api/af/diagnostics",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/computer/status",
        "/api/computer/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/browser/dev-servers",
        "/api/browser/dev-servers",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/sessions/*/live-surfaces",
        "/api/sessions/s1/live-surfaces",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/live-surfaces/*",
        "/api/live-surfaces/surf-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/decision-metrics/summary",
        "/api/decision-metrics/summary",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/usage/limits",
        "/api/usage/limits",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/usage/budgets",
        "/api/usage/budgets",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/usage/settings",
        "/api/usage/settings",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/personal-assist/**",
        "/api/personal-assist/drafts",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/personal-connections/**",
        "/api/personal-connections/management",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/channels/ingress",
        "/api/channels/ingress",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/channels/status",
        "/api/channels/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/channels/connectors",
        "/api/channels/connectors",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/connections/capabilities",
        "/api/connections/capabilities",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/remote-image/*",
        "/api/remote-image/grant-1",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/skills/sync/**",
        "/api/skills/sync/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/search/transcripts",
        "/api/search/transcripts",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/snapshot",
        "/api/snapshot",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/activity",
        "/api/activity",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/af/state",
        "/api/af/state",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/commands",
        "/api/commands",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/mcp/preview",
        "/api/mcp/preview",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/projects",
        "/api/projects",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/sessions",
        "/api/sessions",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/sessions/resumable",
        "/api/sessions/resumable",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/inbox",
        "/api/inbox",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/inbox/counts",
        "/api/inbox/counts",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/artifacts",
        "/api/artifacts",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/qa-evidence",
        "/api/qa-evidence",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/qa/requests",
        "/api/qa/requests",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/qa/nodes",
        "/api/qa/nodes",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/harness-progress",
        "/api/harness-progress",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/automations",
        "/api/automations",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/automations/upcoming",
        "/api/automations/upcoming",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/automations/runs",
        "/api/automations/runs",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/automations/export",
        "/api/automations/export",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/tool-approvals",
        "/api/tool-approvals",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/orchestration/orchestrator",
        "/api/orchestration/orchestrator",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/orchestration/orchestrator/**",
        "/api/orchestration/orchestrator/start-fresh",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/orchestration/overview",
        "/api/orchestration/overview",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/orchestration/roles",
        "/api/orchestration/roles",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/orchestration/notices",
        "/api/orchestration/notices",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots",
        "/api/bots",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/board",
        "/api/bots/board",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/status",
        "/api/bots/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/library",
        "/api/bots/library",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/approvals",
        "/api/bots/approvals",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/workflows",
        "/api/bots/workflows",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/watches",
        "/api/bots/watches",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/health-summary",
        "/api/bots/health-summary",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/hill-climb-runs",
        "/api/bots/hill-climb-runs",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/rooms",
        "/api/rooms",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/schedules/calendar",
        "/api/schedules/calendar",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/session-schedules",
        "/api/session-schedules",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/studios",
        "/api/studios",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/studios/**",
        "/api/studios/studio-1",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/af/compositions",
        "/api/af/compositions",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/af/incidents",
        "/api/af/incidents",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/af/incidents/**",
        "/api/af/incidents/drafts/inc-1",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/af/retro/**",
        "/api/af/retro/incidents",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/usage/report",
        "/api/usage/report",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/usage/breakdown",
        "/api/usage/breakdown",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/usage/export.csv",
        "/api/usage/export.csv",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/recall/audit",
        "/api/recall/audit",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/recall/memories",
        "/api/recall/memories",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/oncall/repro-runs",
        "/api/oncall/repro-runs",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/channels/pairings",
        "/api/channels/pairings",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/channels/tickets",
        "/api/channels/tickets",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/connectors",
        "/api/connectors",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/factory",
        "/api/factory",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/factory/**",
        "/api/factory/status",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/prs/**",
        "/api/prs/proj-a:7",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/projects/*",
        "/api/projects/proj-a",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/projects/*/**",
        "/api/projects/proj-a/files",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/sessions/*",
        "/api/sessions/sess-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/sessions/*/**",
        "/api/sessions/sess-1/snapshot",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/inbox/*",
        "/api/inbox/inb-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/artifacts/*",
        "/api/artifacts/art-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/artifacts/*/meta",
        "/api/artifacts/art-1/meta",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/qa-evidence/*",
        "/api/qa-evidence/qa-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/qa-evidence/*/image",
        "/api/qa-evidence/qa-1/image",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/qa/requests/*",
        "/api/qa/requests/req-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/qa/requests/*/**",
        "/api/qa/requests/req-1/jobs/android/1/artifacts/log.json",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/harness-progress/*",
        "/api/harness-progress/run-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/automations/*",
        "/api/automations/auto-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/automations/*/export",
        "/api/automations/auto-1/export",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/automations/runs/*",
        "/api/automations/runs/run-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/usage/projects/*",
        "/api/usage/projects/proj-a",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/usage/sessions/*",
        "/api/usage/sessions/sess-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/bots/tool-output/*",
        "/api/bots/tool-output/blob-1",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/bots/*",
        "/api/bots/bot-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/bots/*/**",
        "/api/bots/bot-1/messages",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/rooms/*",
        "/api/rooms/room-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/rooms/*/**",
        "/api/rooms/room-1/messages",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/connectors/bots/*/bindings",
        "/api/connectors/bots/bot-1/bindings",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/recall/memories/**",
        "/api/recall/memories/mem-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/af/compositions/*",
        "/api/af/compositions/comp-1",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/orchestration/projects/*/**",
        "/api/orchestration/projects/proj-a/status",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
    route_policy(
        "/api/ag-ui/bots/*/stream",
        "/api/ag-ui/bots/bot-1/stream",
        MobileReadScopePolicy::ProjectScopedResource,
    ),
];

pub const REALTIME_EVENT_POLICIES: &[RealtimeEventPolicyEntry] = &[
    event_policy("bots.estop.updated", RealtimeEventScopePolicy::GlobalSafe),
    event_policy("providers.updated", RealtimeEventScopePolicy::GlobalSafe),
    event_policy(
        "settings.updated",
        RealtimeEventScopePolicy::FilterSettings("/settings"),
    ),
    event_policy(
        "personal_assist.capability_changed",
        RealtimeEventScopePolicy::GlobalSafe,
    ),
    event_policy(
        "host.resources.changed",
        RealtimeEventScopePolicy::FilterHostResources,
    ),
    event_policy(
        "project.created",
        RealtimeEventScopePolicy::PayloadProjectId(&["/project/id", "/projectId"]),
    ),
    event_policy(
        "project.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/project/id", "/projectId"]),
    ),
    event_policy(
        "project.archived",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/project/id"]),
    ),
    event_policy(
        "project.removed",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/project/id"]),
    ),
    event_policy(
        "project.github_disconnected",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "projects.reordered",
        RealtimeEventScopePolicy::FilterProjectIdList("/projectIds"),
    ),
    event_policy(
        "factory.digest.created",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "factory.item.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "factory.lesson.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "factory.loop.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.harness_issue",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.impossible.duplicate_reported",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.impossible.recorded",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.lesson.created",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.lesson.forgotten",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.proposal.reviewed",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.proposal.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.proposals.refreshed",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.replay.prepared",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "self_improvement.rollback.recorded",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "af.delegation.created",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "af.delegation.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy("artifact.created", RealtimeEventScopePolicy::ArtifactBound),
    event_policy("session.archived", RealtimeEventScopePolicy::SessionBound),
    event_policy("session.created", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "session.deleted",
        RealtimeEventScopePolicy::RecordedProject("/projectId"),
    ),
    event_policy(
        "session.queue.added",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.queue.sent_now",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.queue.deleted",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.queue.updated",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.queue.attachment_unavailable",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.request.responded",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.resume_recovery",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("session.finished", RealtimeEventScopePolicy::SessionBound),
    event_policy("session.failed", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "session.needs_input",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.flow.updated",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.pr_feedback",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.secret_request.updated",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.todo_plan.changed",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.tool_approval.requested",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.tool_approval.resolved",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("session.updated", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "session.work_items.updated",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "agent.item.completed",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("agent.item.started", RealtimeEventScopePolicy::SessionBound),
    event_policy("agent.item.updated", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "agent.thread.started",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "agent.turn.cancelled",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "agent.turn.completed",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("agent.turn.failed", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "agent.turn.progress",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("agent.turn.started", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "agent.usage.updated",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("message.dequeued", RealtimeEventScopePolicy::SessionBound),
    event_policy("message.edited", RealtimeEventScopePolicy::SessionBound),
    event_policy("message.queued", RealtimeEventScopePolicy::SessionBound),
    event_policy("checkpoint.created", RealtimeEventScopePolicy::SessionBound),
    event_policy("conflict.resolved", RealtimeEventScopePolicy::ConflictBound),
    event_policy(
        "triage.already_running",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "provider.limit_reached",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("provider.failover", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "provider.model_telemetry",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("inbox.created", RealtimeEventScopePolicy::InboxBound),
    event_policy("inbox.retried", RealtimeEventScopePolicy::InboxBound),
    event_policy("inbox.updated", RealtimeEventScopePolicy::InboxBound),
    event_policy(
        "automation.created",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.deleted",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.guard.decision",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.guard.denied",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.reservation.released",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.admitted",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.cancelled",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.completed",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.failed",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.started",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.updated",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.run.waiting",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy(
        "automation.updated",
        RealtimeEventScopePolicy::AutomationBound,
    ),
    event_policy("qa.attempt.queued", RealtimeEventScopePolicy::QaBound),
    event_policy("qa.attempt.rerun", RealtimeEventScopePolicy::QaBound),
    event_policy("qa.evidence.submitted", RealtimeEventScopePolicy::QaBound),
    event_policy("qa.result", RealtimeEventScopePolicy::QaBound),
    event_policy(
        "bot.approval.approved",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.approval.consumed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.approval.created",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.approval.denied",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.binding.changed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.binding.switched",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.browser.screenshot",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.browser.step", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("bot.browser.wall", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.browser.wall_resolved",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.capability.deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.capability.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.channel_binding.deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.chat.conversation_deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.chat.message", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.chat.progress",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.created", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.dashboard.confirmed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.dashboard.deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.dashboard.previewed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.dashboard.restored",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.knowledge_folder.binding_deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.knowledge_folder.binding_updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.knowledge_folder.created",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "bot.knowledge_folder.deleted",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "bot.knowledge_folder.note_written",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.knowledge_folder.updated",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "bot.dashboard.revoked",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "deliverable.sealed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "improvement.candidate.selected",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.genui_block", RealtimeEventScopePolicy::BotGenUiBound),
    event_policy(
        "bot.mcp_connector.registered",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.memory.changed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.memory.expired",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.memory.forgotten",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.page_updated", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.route_steps.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.routine.created",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.routine.deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.routine.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.routine.wake_claimed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.run.cancelled",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.run.completed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.run.created", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("bot.run.failed", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("bot.run.estopped", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.run.needs_you",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.run.started", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("bot.run.updated", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.skill.activated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.skill.installed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.skill.pinned", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.skill.unpinned",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.tone.removed", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("bot.tone.updated", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.tool.recorded",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.updated", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "bot.watch.upserted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot.worktree.force_deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot_run.needs_you.cancelled",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot_run.needs_you.resumed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot_ticket.dispatched",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "bot_ticket.issued",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "room.card_created",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "room.card_settled",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "room.card_updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "room.chain_cancelled",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "room.chain_completed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("room.completed", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("room.halted", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "room.halted_budget",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("room.halted_loop", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("room.message", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy(
        "room.policy_stopped",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("room.progress", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("room.updated", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("schedule.updated", RealtimeEventScopePolicy::ScheduleBound),
    event_policy(
        "workflow.definition.created",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.definition.deleted",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.definition.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.delegation.verified",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.handoff.completed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.model_handoff.claimed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.model_handoff.failed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.model_handoff.needs_you",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.model_handoff.succeeded",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.run.cancelled",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.run.completed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.run.created",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.run.failed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.run.needs_you",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.step.completed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.step.failed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.step.timed_out",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.trigger.self_loop_rejected",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "workflow.trial.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "af.compositions.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "automation.imported",
        RealtimeEventScopePolicy::FilterAutomationIdList,
    ),
    event_policy(
        "channel_ticket.consumed",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.created",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.delivery_claimed",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.delivery_completed",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.delivered",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.delivery_indeterminate",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.delivery_failed",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy(
        "channel_ticket.revoked",
        RealtimeEventScopePolicy::ChannelTicketBound,
    ),
    event_policy("connector.created", RealtimeEventScopePolicy::GlobalSafe),
    event_policy("connector.deleted", RealtimeEventScopePolicy::GlobalSafe),
    event_policy("connector.disabled", RealtimeEventScopePolicy::GlobalSafe),
    event_policy("connector.enabled", RealtimeEventScopePolicy::GlobalSafe),
    event_policy(
        "connector.send_executed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "connector.send_failed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "connector.send_requested",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "connector.sync_failed",
        RealtimeEventScopePolicy::GlobalSafe,
    ),
    event_policy("connector.synced", RealtimeEventScopePolicy::GlobalSafe),
    event_policy(
        "connector.test_failed",
        RealtimeEventScopePolicy::GlobalSafe,
    ),
    event_policy("connector.tested", RealtimeEventScopePolicy::GlobalSafe),
    event_policy("connector.updated", RealtimeEventScopePolicy::GlobalSafe),
    event_policy("connector.upserted", RealtimeEventScopePolicy::GlobalSafe),
    event_policy(
        "policy.shadow_mismatch",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("qa.mobile.activity", RealtimeEventScopePolicy::GlobalSafe),
    event_policy(
        "policy.shadow.mismatch",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy("runner.connected", RealtimeEventScopePolicy::RunnerBound),
    event_policy(
        "webhook.bot_wake.enqueued",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "webhook.bot_wake.failed",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("webhook.verified", RealtimeEventScopePolicy::GlobalSafe),
    event_policy(
        "network.devices.updated",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "network.tailscale.updated",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy("git.updated", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "github.updated",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId"]),
    ),
    event_policy(
        "issue.opened",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/issue/projectId"]),
    ),
    event_policy(
        "issue.labeled",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/issue/projectId"]),
    ),
    event_policy(
        "issue.commented",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/issue/projectId"]),
    ),
    event_policy(
        "pr.opened",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/pr/projectId"]),
    ),
    event_policy(
        "pr.merged",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/pr/projectId"]),
    ),
    event_policy(
        "pr.checks_failed",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/pr/projectId"]),
    ),
    event_policy(
        "pr.review_requested",
        RealtimeEventScopePolicy::PayloadProjectId(&["/projectId", "/pr/projectId"]),
    ),
    event_policy(
        "bot.dashboard.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "channel_pairing.requested",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "channel_pairing.confirmed",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "channel_pairing.revoked",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "remote.work_lease.result",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "remote.work_lease.expired",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "remote.work_lease.unknown",
        RealtimeEventScopePolicy::OwnerOnly,
    ),
    event_policy(
        "bot.channel_binding.updated",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy(
        "recall.memory.approved",
        RealtimeEventScopePolicy::PayloadProjectIdNoMobileReadonly(&["/projectId"]),
    ),
    event_policy(
        "recall.memory.revoked",
        RealtimeEventScopePolicy::PayloadProjectIdNoMobileReadonly(&["/projectId"]),
    ),
];

pub const REALTIME_EVENT_PREFIX_POLICIES: &[RealtimeEventPolicyEntry] = &[
    event_policy("personal_action.", RealtimeEventScopePolicy::BotOrRoomBound),
    event_policy("runner.", RealtimeEventScopePolicy::BotOrRoomBound),
];

pub const REALTIME_FRAME_POLICIES: &[RealtimeFramePolicyEntry] = &[
    RealtimeFramePolicyEntry {
        frame_type: "resync",
        policy: RealtimeFrameScopePolicy::GlobalSafe,
    },
    RealtimeFramePolicyEntry {
        frame_type: "swarm_batch",
        policy: RealtimeFrameScopePolicy::PayloadProjectId("/projectId"),
    },
    RealtimeFramePolicyEntry {
        frame_type: "work_tasks",
        policy: RealtimeFrameScopePolicy::PayloadProjectId("/projectId"),
    },
    RealtimeFramePolicyEntry {
        frame_type: "session_schedules",
        policy: RealtimeFrameScopePolicy::PayloadProjectId("/projectId"),
    },
    RealtimeFramePolicyEntry {
        frame_type: "session_agents",
        policy: RealtimeFrameScopePolicy::PayloadSessionOwner,
    },
    RealtimeFramePolicyEntry {
        frame_type: "inbox",
        policy: RealtimeFrameScopePolicy::ScopedInboxItems,
    },
];

pub fn classify_mobile_read_route(path: &str) -> Option<&'static MobileReadRoutePolicy> {
    MOBILE_READ_ROUTE_POLICIES
        .iter()
        .find(|entry| crate::capability::path_matches(entry.pattern, path))
}

pub fn realtime_event_policy(event_type: &str) -> Option<RealtimeEventScopePolicy> {
    if let Some(entry) = REALTIME_EVENT_POLICIES
        .iter()
        .find(|entry| entry.event_type == event_type)
    {
        return Some(entry.policy);
    }
    REALTIME_EVENT_PREFIX_POLICIES
        .iter()
        .find(|entry| event_type.starts_with(entry.event_type))
        .map(|entry| entry.policy)
}

pub fn realtime_frame_policy(frame_type: &str) -> Option<RealtimeFrameScopePolicy> {
    REALTIME_FRAME_POLICIES
        .iter()
        .find(|entry| entry.frame_type == frame_type)
        .map(|entry| entry.policy)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    Visible,
    Foreign,
    Projectless,
    Missing,
}

impl Binding {
    fn of_project(
        project_id: Option<&str>,
        aliases: &Registry,
        scope: &RecallProjectScope,
    ) -> Self {
        match project_id.map(str::trim).filter(|id| !id.is_empty()) {
            None if scope.allows_projectless() => Self::Projectless,
            None => Self::Missing,
            Some(id) if scope.allows(Some(id), aliases) => Self::Visible,
            Some(_) => Self::Foreign,
        }
    }

    pub(crate) fn permits(self) -> bool {
        matches!(self, Self::Visible | Self::Projectless)
    }

    pub fn of_item(in_scope: Option<bool>) -> Self {
        match in_scope {
            Some(true) => Self::Visible,
            Some(false) => Self::Foreign,
            None => Self::Missing,
        }
    }

    pub fn or(self, other: Self) -> Self {
        [Self::Foreign, Self::Visible, Self::Projectless]
            .into_iter()
            .find(|kind| [self, other].contains(kind))
            .unwrap_or(Self::Missing)
    }

    fn of_owners(
        owners: impl IntoIterator<Item = Self>,
        aliases: &Registry,
        scope: &RecallProjectScope,
    ) -> Self {
        owners.into_iter().fold(
            Self::of_project(None, aliases, scope),
            |left, right| match (left, right) {
                (Self::Foreign, _) | (_, Self::Foreign) => Self::Foreign,
                (Self::Visible, _) | (_, Self::Visible) => Self::Visible,
                _ => left,
            },
        )
    }

    fn all_permit(owners: &[Self]) -> bool {
        !owners.contains(&Self::Foreign) && owners.iter().any(|owner| owner.permits())
    }
}

pub fn found<T>(res: Result<T, DbError>) -> Result<Option<T>, DbError> {
    match res {
        Ok(value) => Ok(Some(value)),
        Err(DbError::NotFound { .. }) => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn project_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    project_id: &str,
) -> Result<Binding, DbError> {
    if scope.allows(Some(project_id), aliases) {
        return Ok(Binding::Visible);
    }
    let mut stored = project_id.to_string();
    aliases.storage_id(&mut stored);
    Ok(match found(db.get_project(&stored))? {
        Some(_) => Binding::Foreign,
        None => Binding::Missing,
    })
}

pub fn session_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: &str,
) -> Result<Binding, DbError> {
    Ok(match found(db.get_session(session_id))? {
        Some(session) => Binding::of_project(session.project_id.as_deref(), aliases, scope),
        None => Binding::Missing,
    })
}

pub fn bot_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    bot_id: &str,
) -> Result<Binding, DbError> {
    Ok(match found(db.get_bot(bot_id))? {
        Some(bot) => {
            Binding::of_project(bot.get("projectId").and_then(Value::as_str), aliases, scope)
        }
        None => Binding::Missing,
    })
}

pub fn room_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    room_id: &str,
) -> Result<Binding, DbError> {
    let Some(detail) = found(db.room_detail(room_id, false))? else {
        return Ok(Binding::Missing);
    };
    let members = detail.get("members").and_then(Value::as_array);
    let bindings = members
        .into_iter()
        .flatten()
        .filter_map(|member| {
            member
                .get("botId")
                .or_else(|| member.get("id"))
                .and_then(Value::as_str)
                .or_else(|| member.as_str())
                .map(str::trim)
                .filter(|id| !id.is_empty())
        })
        .map(|bot_id| bot_binding(db, aliases, scope, bot_id))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Binding::of_owners(bindings, aliases, scope))
}

pub fn automation_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    automation_id: &str,
) -> Result<Binding, DbError> {
    match found(db.get_automation(automation_id))? {
        Some(automation) => automation_record_binding(db, aliases, scope, &automation),
        None => Ok(Binding::Missing),
    }
}

fn automation_record_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    automation: &AutomationRecord,
) -> Result<Binding, DbError> {
    let own = Binding::of_project(automation.target["projectId"].as_str(), aliases, scope);
    if own != Binding::Projectless {
        return Ok(own);
    }
    let owners = ForeignOwners::new(db, aliases, scope);
    let names_foreign =
        owners.named_in(&automation.target)? || owners.named_in(&automation.action)?;
    Ok(if names_foreign { Binding::Foreign } else { own })
}

pub fn retain_automations(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    automations: &mut Vec<AutomationRecord>,
) -> Result<(), DbError> {
    if !scope.is_restricted() {
        return Ok(());
    }
    let mut kept = Vec::with_capacity(automations.len());
    for automation in automations.drain(..) {
        if automation_record_binding(db, aliases, scope, &automation)?.permits() {
            kept.push(automation);
        }
    }
    *automations = kept;
    Ok(())
}

pub fn automation_run_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    run_id: &str,
) -> Result<Binding, DbError> {
    let Some(owners) = db.automation_run_project_ids(run_id)? else {
        return Ok(Binding::Missing);
    };
    let owners = owners
        .iter()
        .map(|project_id| Binding::of_project(Some(project_id), aliases, scope));
    Ok(Binding::of_owners(owners, aliases, scope))
}

pub fn automation_run_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    run_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted() || automation_run_binding(db, aliases, scope, run_id)?.permits())
}

pub fn default_project_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
) -> Result<String, DbError> {
    db.list_projects(false)?
        .into_iter()
        .map(|project| project.id)
        .find(|id| scope.allows(Some(id), aliases))
        .ok_or_else(|| DbError::NotFound {
            code: "project_not_found",
            message: "No project is available to this session".to_string(),
        })
}

pub fn keep_automation_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    automation: &mut Value,
) -> Result<(), DbError> {
    if !scope.is_restricted()
        || !crate::automation_scope::runs_in_every_project(&automation["target"])
    {
        return Ok(());
    }
    let project_id = default_project_in_scope(db, aliases, scope)?;
    if let Some(fields) = automation.as_object_mut() {
        fields.insert(
            "target".to_string(),
            json!({ "type": "project", "projectId": project_id }),
        );
    }
    Ok(())
}

pub fn check_settings_projects(
    aliases: &Registry,
    scope: &RecallProjectScope,
    settings: &Value,
) -> Result<(), DbError> {
    let Value::Object(fields) = settings else {
        return Ok(());
    };
    for (key, child) in fields {
        if key == "projects"
            && let Value::Object(by_project) = child
            && let Some(id) = by_project
                .keys()
                .find(|id| !scope.allows(Some(id), aliases))
        {
            return Err(DbError::NotFound {
                code: "project_not_found",
                message: format!("No project {id}"),
            });
        }
        check_settings_projects(aliases, scope, child)?;
    }
    Ok(())
}

pub fn owner_bot_in_scope(
    db: &DeskDb,
    scope: &RecallProjectScope,
    kind: BotOwned,
    id: &str,
) -> Result<bool, DbError> {
    if !scope.is_restricted() {
        return Ok(true);
    }
    let Some(bot_id) = db.owning_bot_id(kind, id)? else {
        return Ok(false);
    };
    bot_in_scope(db, &Registry::aliases(db)?, scope, &bot_id)
}

pub fn session_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted() || session_binding(db, aliases, scope, session_id)?.permits())
}

pub fn bot_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    bot_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted() || bot_binding(db, aliases, scope, bot_id)?.permits())
}

pub fn room_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    room_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted() || room_binding(db, aliases, scope, room_id)?.permits())
}

pub(crate) fn row_project_id(row: &Value) -> Option<&str> {
    ["/projectId", "/project_id", "/project", "/target/projectId"]
        .into_iter()
        .find_map(|pointer| non_empty_pointer(row, pointer))
}

fn row_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    row: &Value,
) -> Result<bool, DbError> {
    if let Some(project_id) = row_project_id(row) {
        return Ok(scope.allows(Some(project_id), aliases));
    }
    if let Some(bot_id) = non_empty_pointer(row, "/botId") {
        return bot_in_scope(db, aliases, scope, bot_id);
    }
    match non_empty_pointer(row, "/sessionId") {
        Some(session_id) => session_in_scope(db, aliases, scope, session_id),
        None => Ok(scope.allows_projectless()),
    }
}

pub fn retain_rows_in_scope(
    db: &DeskDb,
    scope: &RecallProjectScope,
    rows: &mut Vec<Value>,
) -> Result<(), DbError> {
    if !scope.is_restricted() {
        return Ok(());
    }
    let aliases = Registry::aliases(db)?;
    let mut kept = Vec::with_capacity(rows.len());
    for row in rows.drain(..) {
        if row_in_scope(db, &aliases, scope, &row)? {
            kept.push(row);
        }
    }
    *rows = kept;
    Ok(())
}

pub fn filter_settings_value(aliases: &Registry, scope: &RecallProjectScope, settings: &mut Value) {
    if !scope.is_restricted() {
        return;
    }
    match settings {
        Value::Object(fields) => {
            for (key, child) in fields.iter_mut() {
                if key == "projects"
                    && let Value::Object(by_project) = child
                {
                    by_project.retain(|project_id, _| scope.allows(Some(project_id), aliases));
                }
                filter_settings_value(aliases, scope, child);
            }
        }
        Value::Array(items) => {
            items.retain(|item| {
                row_project_id(item)
                    .is_none_or(|project_id| scope.allows(Some(project_id), aliases))
            });
            for item in items {
                filter_settings_value(aliases, scope, item);
            }
        }
        _ => {}
    }
}

pub fn keep_hidden_budgets(
    aliases: &Registry,
    scope: &RecallProjectScope,
    stored: &Value,
    change: &mut Value,
) {
    if !scope.is_restricted() {
        return;
    }
    let Some(budgets) = change.get_mut("budgets").and_then(Value::as_array_mut) else {
        return;
    };
    let sent: BTreeSet<&str> = budgets
        .iter()
        .filter_map(|budget| non_empty_pointer(budget, "/id"))
        .collect();
    let mut hidden: Vec<Value> = stored["budgets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|budget| row_project_id(budget).is_some_and(|id| !scope.allows(Some(id), aliases)))
        .cloned()
        .collect();
    for budget in &mut hidden {
        if non_empty_pointer(budget, "/id").is_some_and(|id| sent.contains(id)) {
            budget["id"] = json!(format!("budget-{}", uuid::Uuid::new_v4().simple()));
        }
    }
    budgets.extend(hidden);
}

fn non_empty_pointer<'a>(payload: &'a Value, pointer: &str) -> Option<&'a str> {
    payload
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn payload_first_project_id<'a>(payload: &'a Value, pointers: &[&str]) -> Option<&'a str> {
    pointers
        .iter()
        .find_map(|ptr| non_empty_pointer(payload, ptr))
}

fn named_ids<'a>(
    explicit: Option<&'a str>,
    payload: &'a Value,
    pointers: &[&str],
) -> BTreeSet<&'a str> {
    explicit
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .into_iter()
        .chain(
            pointers
                .iter()
                .filter_map(|pointer| non_empty_pointer(payload, pointer)),
        )
        .collect()
}

fn check_session_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: Option<&str>,
    payload: &Value,
) -> bool {
    if let Some(pid) = payload_first_project_id(
        payload,
        &[
            "/session/projectId",
            "/projectId",
            "/session/scope/projectId",
        ],
    ) {
        return scope.allows(Some(pid), aliases);
    }
    let sid = session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| non_empty_pointer(payload, "/sessionId"))
        .or_else(|| non_empty_pointer(payload, "/session/id"));
    let Some(sid) = sid else {
        return false;
    };
    match session_binding(db, aliases, scope, sid) {
        Ok(Binding::Visible) => true,
        Ok(Binding::Projectless) => ForeignOwners::new(db, aliases, scope)
            .named_in(payload)
            .is_ok_and(|foreign| !foreign),
        _ => false,
    }
}

pub fn inbox_item_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    item: &InboxItemRecord,
) -> Result<bool, DbError> {
    if !scope.is_restricted() {
        return Ok(true);
    }
    let own_project = item
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let Some(project_id) = own_project else {
        return Ok(false);
    };
    if !scope.allows(Some(project_id), aliases) {
        return Ok(false);
    }
    if let Some(session_id) = item.session_id.as_deref()
        && session_binding(db, aliases, scope, session_id)? == Binding::Foreign
    {
        return Ok(false);
    }
    Ok(true)
}

pub fn record_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    project_id: Option<&str>,
    session_id: Option<&str>,
) -> Result<bool, DbError> {
    let own_project = project_id.map(str::trim).filter(|id| !id.is_empty());
    match (own_project, session_id) {
        (Some(project_id), _) => Ok(scope.allows(Some(project_id), aliases)),
        (None, Some(session_id)) => Ok(scope.allows_projectless()
            && session_binding(db, aliases, scope, session_id)? != Binding::Foreign),
        (None, None) => Ok(scope.allows_projectless()),
    }
}

fn check_artifact_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    event_session_id: Option<&str>,
    payload: &Value,
) -> Result<bool, DbError> {
    let project_id = payload_first_project_id(payload, &["/artifact/projectId", "/projectId"]);
    let session_id = non_empty_pointer(payload, "/artifact/sessionId")
        .or_else(|| non_empty_pointer(payload, "/sessionId"))
        .or_else(|| event_session_id.map(str::trim).filter(|s| !s.is_empty()));
    let in_scope = record_in_scope(db, aliases, scope, project_id, session_id)?;
    if !in_scope {
        return Ok(false);
    }
    if project_id.is_some()
        && let Some(sid) = session_id
    {
        return Ok(session_binding(db, aliases, scope, sid)? != Binding::Foreign);
    }
    Ok(true)
}

fn check_inbox_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: Option<&str>,
    payload: &Value,
) -> bool {
    let linked_sessions = named_ids(session_id, payload, &["/item/sessionId", "/sessionId"]);
    if let Some(pid) = payload_first_project_id(payload, &["/item/projectId", "/projectId"]) {
        if !scope.allows(Some(pid), aliases) {
            return false;
        }
        return linked_sessions.into_iter().all(|sid| {
            session_binding(db, aliases, scope, sid)
                .is_ok_and(|binding| binding != Binding::Foreign)
        });
    }
    if payload.pointer("/item/projectId").is_some() || payload.pointer("/projectId").is_some() {
        return false;
    }
    if let Some(item_id) = non_empty_pointer(payload, "/item/id")
        .or_else(|| non_empty_pointer(payload, "/inboxId"))
        .or_else(|| non_empty_pointer(payload, "/id"))
        && let Ok(item) = db.get_inbox_item(item_id)
    {
        return inbox_item_in_scope(db, aliases, scope, &item).unwrap_or(false)
            && linked_sessions.into_iter().all(|sid| {
                session_binding(db, aliases, scope, sid)
                    .is_ok_and(|binding| binding != Binding::Foreign)
            });
    }
    if !linked_sessions.is_empty() {
        let bindings: Vec<_> = linked_sessions
            .into_iter()
            .map(|sid| session_binding(db, aliases, scope, sid))
            .collect();
        return bindings
            .iter()
            .all(|binding| matches!(binding, Ok(binding) if *binding != Binding::Foreign))
            && bindings
                .iter()
                .any(|binding| matches!(binding, Ok(Binding::Visible)));
    }
    false
}

fn check_automation_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: Option<&str>,
    payload: &Value,
) -> Result<bool, DbError> {
    let mut owners: Vec<Binding> = [
        "/projectId",
        "/automation/target/projectId",
        "/target/projectId",
    ]
    .into_iter()
    .filter_map(|pointer| non_empty_pointer(payload, pointer))
    .map(|project_id| Binding::of_project(Some(project_id), aliases, scope))
    .collect();
    for pointer in ["/runId", "/skippedRunId"] {
        if let Some(run_id) = non_empty_pointer(payload, pointer) {
            owners.push(automation_run_binding(db, aliases, scope, run_id)?);
        }
    }
    for pointer in ["/automationId", "/automation/id"] {
        if let Some(automation_id) = non_empty_pointer(payload, pointer) {
            owners.push(automation_binding(db, aliases, scope, automation_id)?);
        }
    }
    for session_id in named_ids(session_id, payload, &["/sessionId"]) {
        owners.push(session_binding(db, aliases, scope, session_id)?);
    }
    Ok(Binding::all_permit(&owners))
}

fn check_qa_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    payload: &Value,
) -> bool {
    if let Some(pid) = payload_first_project_id(payload, &["/projectId", "/request/projectId"]) {
        return scope.allows(Some(pid), aliases);
    }
    if let Some(req_id) = non_empty_pointer(payload, "/requestId")
        && let Ok(req) = db.get_qa_request(req_id)
    {
        return scope.allows_or_projectless(req.get("projectId").and_then(Value::as_str), aliases);
    }
    if let Some(ev_id) = non_empty_pointer(payload, "/evidenceId")
        && let Ok(Some(rec)) = db.get_qa_evidence(ev_id)
    {
        return scope.allows_or_projectless(rec.get("projectId").and_then(Value::as_str), aliases);
    }
    false
}

fn check_bot_or_room_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    bot_id: Option<&str>,
    session_id: Option<&str>,
    payload: &Value,
) -> Result<bool, DbError> {
    let mut owners = Vec::new();
    for bot_id in named_ids(bot_id, payload, &["/botId", "/bot/botId", "/bot/id"]) {
        owners.push(bot_binding(db, aliases, scope, bot_id)?);
    }
    if let Some(run_id) = non_empty_pointer(payload, "/workflowRunId")
        && let Some(bot_id) = db.owning_bot_id(BotOwned::WorkflowRun, run_id)?
    {
        owners.push(bot_binding(db, aliases, scope, &bot_id)?);
    }
    for room_id in named_ids(None, payload, &["/roomId", "/room/roomId"]) {
        owners.push(room_binding(db, aliases, scope, room_id)?);
    }
    if let Some(project_id) = payload_first_project_id(payload, &["/projectId", "/bot/projectId"]) {
        owners.push(Binding::of_project(Some(project_id), aliases, scope));
    }
    for session_id in named_ids(session_id, payload, &["/sessionId"]) {
        owners.push(match session_binding(db, aliases, scope, session_id)? {
            Binding::Missing => project_binding(db, aliases, scope, session_id)?,
            owner => owner,
        });
    }
    if owners.is_empty() {
        for (pointer, kind) in [
            ("/approvalId", BotOwned::Approval),
            ("/actionId", BotOwned::PersonalAction),
            ("/deliveryKey", BotOwned::WebhookWake),
            ("/workflowId", BotOwned::Workflow),
        ] {
            if let Some(id) = non_empty_pointer(payload, pointer)
                && let Some(bot_id) = db.owning_bot_id(kind, id)?
            {
                owners.push(bot_binding(db, aliases, scope, &bot_id)?);
            }
        }
    }
    Ok(Binding::all_permit(&owners)
        && (owners.contains(&Binding::Visible)
            || !ForeignOwners::new(db, aliases, scope).named_in(payload)?))
}

fn check_bot_genui_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    bot_id: Option<&str>,
    session_id: Option<&str>,
    payload: &Value,
) -> Result<bool, DbError> {
    Ok(
        check_bot_or_room_bound(db, aliases, scope, bot_id, session_id, payload)?
            && !ForeignOwners::new(db, aliases, scope).named_in(payload)?,
    )
}

fn check_schedule_updated(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    bot_id: Option<&str>,
    session_id: Option<&str>,
    payload: &Value,
) -> Result<bool, DbError> {
    if bot_id.is_none()
        && session_id.is_none()
        && non_empty_pointer(payload, "/action") == Some("estop")
        && non_empty_pointer(payload, "/botId").is_none()
        && non_empty_pointer(payload, "/projectId").is_none()
        && non_empty_pointer(payload, "/automationId").is_none()
    {
        return Ok(!ForeignOwners::new(db, aliases, scope).named_in(payload)?);
    }
    if non_empty_pointer(payload, "/projectId") == Some("_global")
        && let Some(automation_id) = non_empty_pointer(payload, "/automationId")
    {
        if bot_id.is_some_and(|id| {
            matches!(
                bot_binding(db, aliases, scope, id),
                Ok(Binding::Foreign) | Err(_)
            )
        }) || session_id.is_some_and(|id| {
            let resolved = match session_binding(db, aliases, scope, id) {
                Ok(Binding::Missing) => project_binding(db, aliases, scope, id),
                other => other,
            };
            matches!(resolved, Ok(Binding::Foreign) | Err(_))
        }) {
            return Ok(false);
        }
        let binding = automation_binding(db, aliases, scope, automation_id)?;
        if !binding.permits() {
            return Ok(false);
        }
        let mut scrubbed = payload.clone();
        if let Some(obj) = scrubbed.as_object_mut() {
            obj.remove("projectId");
        }
        return Ok(!ForeignOwners::new(db, aliases, scope).named_in(&scrubbed)?);
    }
    if let Some(automation_id) = non_empty_pointer(payload, "/automationId")
        && automation_binding(db, aliases, scope, automation_id)? == Binding::Foreign
    {
        return Ok(false);
    }
    check_bot_or_room_bound(db, aliases, scope, bot_id, session_id, payload)
}

fn check_channel_ticket_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    payload: &Value,
) -> Result<bool, DbError> {
    if let Some(project_id) = non_empty_pointer(payload, "/project") {
        return Ok(scope.allows(Some(project_id), aliases));
    }
    let Some(action_id) = non_empty_pointer(payload, "/actionId") else {
        return Ok(false);
    };
    Ok(db
        .get_channel_ticket_with_status(action_id)?
        .is_some_and(|(ticket, _)| scope.allows_or_projectless(Some(&ticket.project), aliases)))
}

fn check_conflict_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    payload: &Value,
) -> Result<bool, DbError> {
    let Some(conflict_id) = non_empty_pointer(payload, "/conflictId") else {
        return Ok(false);
    };
    match db.conflict_with_project(conflict_id)? {
        Some(conflict) => Ok(scope.allows_projectless()
            && !ForeignOwners::new(db, aliases, scope).named_in(&conflict)?),
        None => Ok(false),
    }
}

fn check_runner_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    payload: &Value,
) -> Result<bool, DbError> {
    let Some(runner_id) = non_empty_pointer(payload, "/id") else {
        return Ok(false);
    };
    let runners = db.list_runners()?;
    match runners.iter().find(|runner| runner.id == runner_id) {
        Some(runner) => runner_in_scope(db, aliases, scope, runner),
        None => Ok(false),
    }
}

pub fn runner_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    runner: &RunnerRecord,
) -> Result<bool, DbError> {
    let project = Binding::of_project(runner.project_id.as_deref(), aliases, scope);
    let Some(session_id) = runner.session_id.as_deref() else {
        return Ok(project.permits());
    };
    let session = session_binding(db, aliases, scope, session_id)?;
    Ok(match (project, session) {
        (_, Binding::Foreign) | (Binding::Projectless, Binding::Missing) => false,
        _ => project.permits(),
    })
}

pub fn filter_runners_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    runners: Vec<RunnerRecord>,
) -> Result<Vec<RunnerRecord>, DbError> {
    let mut seen = std::collections::HashSet::new();
    let mut session_ids = Vec::new();
    for runner in &runners {
        if let Some(sid) = runner.session_id.as_deref()
            && seen.insert(sid.to_string())
        {
            session_ids.push(sid.to_string());
        }
    }
    let session_projects = db.session_project_ids_by_id(&session_ids)?;
    let mut visible = Vec::with_capacity(runners.len());
    for runner in runners {
        let project = Binding::of_project(runner.project_id.as_deref(), aliases, scope);
        let permitted = match runner.session_id.as_deref() {
            None => project.permits(),
            Some(sid) => {
                let session = match session_projects.get(sid) {
                    Some(pid) => Binding::of_project(pid.as_deref(), aliases, scope),
                    None => Binding::Missing,
                };
                !matches!(
                    (project, session),
                    (_, Binding::Foreign) | (Binding::Projectless, Binding::Missing)
                ) && project.permits()
            }
        };
        if permitted {
            visible.push(runner);
        }
    }
    Ok(visible)
}

fn retain_automations_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    payload: &mut Value,
) -> Result<bool, DbError> {
    let mut kept = Vec::new();
    for id in payload["ids"].as_array().into_iter().flatten() {
        if let Some(automation_id) = id.as_str()
            && automation_binding(db, aliases, scope, automation_id)?.permits()
        {
            kept.push(id.clone());
        }
    }
    let visible = !kept.is_empty();
    payload["count"] = kept.len().into();
    payload["ids"] = Value::Array(kept);
    Ok(visible)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnerKind {
    Project,
    NamedProject,
    Session,
    Bot,
    Room,
}

impl OwnerKind {
    pub fn of_key(key: &str) -> Option<Self> {
        let key = key.replace('_', "").to_ascii_lowercase();
        let key = key.strip_suffix('s').unwrap_or(&key);
        if key == "project" {
            return Some(Self::NamedProject);
        }
        [
            ("projectid", Self::Project),
            ("sessionid", Self::Session),
            ("botid", Self::Bot),
            ("roomid", Self::Room),
        ]
        .into_iter()
        .find_map(|(suffix, kind)| key.ends_with(suffix).then_some(kind))
    }
}

pub struct ForeignOwners<'a> {
    db: &'a DeskDb,
    aliases: &'a Registry,
    scope: &'a RecallProjectScope,
    seen: RefCell<HashMap<(OwnerKind, String), bool>>,
}

impl<'a> ForeignOwners<'a> {
    pub fn new(db: &'a DeskDb, aliases: &'a Registry, scope: &'a RecallProjectScope) -> Self {
        Self {
            db,
            aliases,
            scope,
            seen: RefCell::default(),
        }
    }

    fn is_foreign(&self, kind: OwnerKind, id: &str) -> Result<bool, DbError> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(false);
        }
        let key = (kind, id.to_string());
        if let Some(known) = self.seen.borrow().get(&key) {
            return Ok(*known);
        }
        let (db, aliases, scope) = (self.db, self.aliases, self.scope);
        let foreign = match kind {
            OwnerKind::Project => !scope.allows(Some(id), aliases),
            OwnerKind::NamedProject => project_binding(db, aliases, scope, id)? == Binding::Foreign,
            OwnerKind::Session => session_binding(db, aliases, scope, id)? == Binding::Foreign,
            OwnerKind::Bot => bot_binding(db, aliases, scope, id)? == Binding::Foreign,
            OwnerKind::Room => room_binding(db, aliases, scope, id)? == Binding::Foreign,
        };
        self.seen.borrow_mut().insert(key, foreign);
        Ok(foreign)
    }

    fn field_names_foreign(&self, key: &str, value: &Value) -> Result<bool, DbError> {
        let Some(kind) = OwnerKind::of_key(key) else {
            return Ok(false);
        };
        let ids = value
            .as_array()
            .map_or(std::slice::from_ref(value), Vec::as_slice);
        for id in ids.iter().filter_map(Value::as_str) {
            if self.is_foreign(kind, id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn named_in(&self, value: &Value) -> Result<bool, DbError> {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    if self.field_names_foreign(key, child)? || self.named_in(child)? {
                        return Ok(true);
                    }
                    if key.eq_ignore_ascii_case("bot")
                        && let Some(id) = child.get("id").and_then(Value::as_str)
                        && self.is_foreign(OwnerKind::Bot, id)?
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Value::Array(items) => {
                for item in items {
                    if self.named_in(item)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    pub fn retain(&self, rows: &mut Vec<Value>) -> Result<(), DbError> {
        if !self.scope.is_restricted() {
            return Ok(());
        }
        let mut kept = Vec::with_capacity(rows.len());
        for row in rows.drain(..) {
            if !self.named_in(&row)? {
                kept.push(row);
            }
        }
        *rows = kept;
        Ok(())
    }

    fn strip_scope_text(&self, value: &mut Value) -> Result<bool, DbError> {
        let Some(raw) = value.as_str() else {
            return self.strip_items(value);
        };
        let Ok(mut scope) = serde_json::from_str::<Value>(raw) else {
            return Ok(true);
        };
        let saved = scope.clone();
        let foreign = self.strip_items(&mut scope)?;
        if scope != saved {
            *value = Value::String(scope.to_string());
        }
        Ok(foreign)
    }

    fn strip_items(&self, value: &mut Value) -> Result<bool, DbError> {
        match value {
            Value::Object(fields) => {
                let mut foreign = false;
                for (key, child) in fields.iter_mut() {
                    foreign |= if key == "scopeJson" {
                        self.strip_scope_text(child)?
                    } else {
                        self.field_names_foreign(key, child)? || self.strip_items(child)?
                    };
                }
                Ok(foreign)
            }
            Value::Array(items) => {
                let mut kept = Vec::with_capacity(items.len());
                for mut item in items.drain(..) {
                    if !self.strip_items(&mut item)? {
                        kept.push(item);
                    }
                }
                *items = kept;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    pub fn strip_response(&self, body: &mut Value) -> Result<(), DbError> {
        let Value::Object(fields) = body else {
            self.strip_items(body)?;
            return Ok(());
        };
        for (key, child) in fields.iter_mut() {
            let is_resource = matches!(key.as_str(), "session" | "bot" | "room");
            if is_resource && let Value::Object(resource) = child {
                for (name, field) in resource.iter_mut() {
                    if self.field_names_foreign(name, field)? || self.strip_items(field)? {
                        *field = Value::Null;
                    }
                }
            } else if self.field_names_foreign(key, child)? || self.strip_items(child)? {
                *child = Value::Null;
            }
        }
        Ok(())
    }
}

pub fn filter_persisted_ws_event(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    event: &mut EventRecord,
) -> bool {
    filter_persisted_ws_event_for_viewer(
        db,
        aliases,
        scope,
        WsEventViewer {
            owner: !scope.is_restricted(),
            mobile_readonly: false,
        },
        event,
    )
}

pub fn filter_persisted_ws_event_for_viewer(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    viewer: WsEventViewer,
    event: &mut EventRecord,
) -> bool {
    if !viewer.needs_event_filter(scope) {
        return true;
    }
    let Some(policy) = realtime_event_policy(&event.event_type) else {
        return !scope.is_restricted();
    };
    match policy {
        RealtimeEventScopePolicy::OwnerOnly => viewer.owner,
        RealtimeEventScopePolicy::PayloadProjectIdNoMobileReadonly(pointers) => {
            !viewer.mobile_readonly
                && (!scope.is_restricted()
                    || payload_first_project_id(&event.payload, pointers)
                        .is_some_and(|pid| scope.allows(Some(pid), aliases)))
        }
        _ if !scope.is_restricted() => true,
        RealtimeEventScopePolicy::GlobalSafe => true,
        RealtimeEventScopePolicy::ChannelTicketBound => {
            check_channel_ticket_bound(db, aliases, scope, &event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::ConflictBound => {
            check_conflict_bound(db, aliases, scope, &event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::RunnerBound => {
            check_runner_bound(db, aliases, scope, &event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::PayloadProjectId(pointers) => {
            payload_first_project_id(&event.payload, pointers)
                .is_some_and(|pid| scope.allows(Some(pid), aliases))
        }
        RealtimeEventScopePolicy::RecordedProject(pointer) => event
            .payload
            .pointer(pointer)
            .filter(|value| value.is_null() || value.is_string())
            .is_some_and(|value| Binding::of_project(value.as_str(), aliases, scope).permits()),
        RealtimeEventScopePolicy::FilterProjectIdList(pointer) => {
            let Some(arr) = event
                .payload
                .pointer_mut(pointer)
                .and_then(Value::as_array_mut)
            else {
                return false;
            };
            arr.retain(|item| {
                item.as_str()
                    .is_some_and(|pid| scope.allows(Some(pid), aliases))
            });
            !arr.is_empty()
        }
        RealtimeEventScopePolicy::FilterAutomationIdList => {
            retain_automations_in_scope(db, aliases, scope, &mut event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::FilterSettings(pointer) => {
            let Some(settings) = event.payload.pointer_mut(pointer) else {
                return false;
            };
            filter_settings_value(aliases, scope, settings);
            true
        }
        RealtimeEventScopePolicy::FilterHostResources => {
            crate::host_resources::filter_host_resources_payload_value(
                &mut event.payload,
                scope,
                aliases,
            );
            true
        }
        RealtimeEventScopePolicy::SessionBound => check_session_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        ),
        RealtimeEventScopePolicy::ArtifactBound => check_artifact_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::InboxBound => check_inbox_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        ),
        RealtimeEventScopePolicy::AutomationBound => check_automation_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::QaBound => check_qa_bound(db, aliases, scope, &event.payload),
        RealtimeEventScopePolicy::BotOrRoomBound => check_bot_or_room_bound(
            db,
            aliases,
            scope,
            None,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::BotGenUiBound => check_bot_genui_bound(
            db,
            aliases,
            scope,
            None,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::ScheduleBound => check_schedule_updated(
            db,
            aliases,
            scope,
            None,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
    }
}

pub async fn filter_ephemeral_event_in_scope(
    db: &Arc<DeskDb>,
    scope: &RecallProjectScope,
    event: &mut EphemeralEvent,
) -> bool {
    filter_ephemeral_event_in_scope_for_viewer(
        db,
        scope,
        WsEventViewer {
            owner: !scope.is_restricted(),
            mobile_readonly: false,
        },
        event,
    )
    .await
}

pub async fn filter_ephemeral_event_in_scope_for_viewer(
    db: &Arc<DeskDb>,
    scope: &RecallProjectScope,
    viewer: WsEventViewer,
    event: &mut EphemeralEvent,
) -> bool {
    if !viewer.needs_event_filter(scope) {
        return true;
    }
    if realtime_event_policy(&event.event_type) == Some(RealtimeEventScopePolicy::OwnerOnly) {
        return viewer.owner;
    }
    let (scope, mut owned_event) = (scope.clone(), event.clone());
    match run_db(db, move |db| {
        let aliases = scope.aliases_in(db)?;
        let allowed =
            filter_ephemeral_ws_event_for_viewer(db, &aliases, &scope, viewer, &mut owned_event);
        Ok((allowed, owned_event))
    })
    .await
    {
        Ok((allowed, updated)) => {
            if allowed {
                event.payload = updated.payload;
            }
            allowed
        }
        Err(_) => false,
    }
}

#[cfg(test)]
fn filter_ephemeral_ws_event(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    event: &mut EphemeralEvent,
) -> bool {
    filter_ephemeral_ws_event_for_viewer(
        db,
        aliases,
        scope,
        WsEventViewer {
            owner: !scope.is_restricted(),
            mobile_readonly: false,
        },
        event,
    )
}

fn filter_ephemeral_ws_event_for_viewer(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    viewer: WsEventViewer,
    event: &mut EphemeralEvent,
) -> bool {
    if !viewer.needs_event_filter(scope) {
        return true;
    }
    let Some(policy) = realtime_event_policy(&event.event_type) else {
        return !scope.is_restricted();
    };
    match policy {
        RealtimeEventScopePolicy::OwnerOnly => viewer.owner,
        RealtimeEventScopePolicy::PayloadProjectIdNoMobileReadonly(pointers) => {
            !viewer.mobile_readonly
                && (!scope.is_restricted()
                    || payload_first_project_id(&event.payload, pointers)
                        .is_some_and(|pid| scope.allows(Some(pid), aliases)))
        }
        _ if !scope.is_restricted() => true,
        RealtimeEventScopePolicy::GlobalSafe => true,
        RealtimeEventScopePolicy::FilterHostResources => {
            crate::host_resources::filter_host_resources_payload_value(
                &mut event.payload,
                scope,
                aliases,
            );
            true
        }
        RealtimeEventScopePolicy::ChannelTicketBound => {
            check_channel_ticket_bound(db, aliases, scope, &event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::ConflictBound => {
            check_conflict_bound(db, aliases, scope, &event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::RunnerBound => {
            check_runner_bound(db, aliases, scope, &event.payload).unwrap_or(false)
        }
        RealtimeEventScopePolicy::PayloadProjectId(pointers) => {
            payload_first_project_id(&event.payload, pointers)
                .is_some_and(|pid| scope.allows(Some(pid), aliases))
        }
        RealtimeEventScopePolicy::FilterProjectIdList(_)
        | RealtimeEventScopePolicy::FilterAutomationIdList
        | RealtimeEventScopePolicy::FilterSettings(_)
        | RealtimeEventScopePolicy::RecordedProject(_) => false,
        RealtimeEventScopePolicy::SessionBound => check_session_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        ),
        RealtimeEventScopePolicy::ArtifactBound => check_artifact_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::InboxBound => check_inbox_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        ),
        RealtimeEventScopePolicy::AutomationBound => check_automation_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::QaBound => check_qa_bound(db, aliases, scope, &event.payload),
        RealtimeEventScopePolicy::BotOrRoomBound => check_bot_or_room_bound(
            db,
            aliases,
            scope,
            event.bot_id.as_deref(),
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::BotGenUiBound => check_bot_genui_bound(
            db,
            aliases,
            scope,
            event.bot_id.as_deref(),
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
        RealtimeEventScopePolicy::ScheduleBound => check_schedule_updated(
            db,
            aliases,
            scope,
            event.bot_id.as_deref(),
            event.session_id.as_deref(),
            &event.payload,
        )
        .unwrap_or(false),
    }
}

pub fn filter_raw_ws_frame(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    raw_text: &str,
) -> Option<String> {
    if !scope.is_restricted() {
        return Some(raw_text.to_string());
    }
    let mut parsed: Value = serde_json::from_str(raw_text).ok()?;
    let frame_type = parsed.get("type").and_then(Value::as_str)?;
    let policy = realtime_frame_policy(frame_type)?;
    match policy {
        RealtimeFrameScopePolicy::GlobalSafe => Some(raw_text.to_string()),
        RealtimeFrameScopePolicy::PayloadProjectId(pointer) => {
            let pid = non_empty_pointer(&parsed, pointer)?;
            scope
                .allows(Some(pid), aliases)
                .then(|| raw_text.to_string())
        }
        RealtimeFrameScopePolicy::PayloadSessionOwner => {
            let is_visible = match non_empty_pointer(&parsed, "/projectId") {
                Some(project_id) => scope.allows(Some(project_id), aliases),
                None => {
                    let session_id = non_empty_pointer(&parsed, "/sessionId")?;
                    scope.allows_projectless()
                        && session_in_scope(db, aliases, scope, session_id).ok()?
                }
            };
            is_visible.then(|| raw_text.to_string())
        }
        RealtimeFrameScopePolicy::ScopedInboxItems => {
            let mut items = db
                .list_inbox_for_session(
                    Some("open"),
                    None,
                    None,
                    scope.owned_ids(None, aliases).as_deref(),
                    AF_INBOX_FRAME_DB_LIMIT,
                )
                .ok()?;
            for project_id in items.iter_mut().filter_map(|item| item.project_id.as_mut()) {
                aliases.public_id(project_id);
            }
            let mut visible = serde_json::to_value(items).ok()?;
            let computed = parsed.get_mut("items")?.as_array_mut()?;
            computed.retain(|item| {
                non_empty_pointer(item, "/id").is_some_and(is_af_inbox_id)
                    && scope.allows(non_empty_pointer(item, "/projectId"), aliases)
            });
            visible.as_array_mut()?.append(computed);
            parsed["items"] = visible;
            Some(parsed.to_string())
        }
    }
}

pub fn filter_af_state_value(aliases: &Registry, scope: &RecallProjectScope, af: &mut Value) {
    if !scope.is_restricted() {
        return;
    }
    let Some(obj) = af.as_object_mut() else {
        return;
    };
    let allowed =
        |project_id: Option<&str>| project_id.is_some_and(|id| scope.allows(Some(id), aliases));
    if let Some(projects) = obj.get_mut("projects").and_then(Value::as_array_mut) {
        projects.retain(|entry| {
            allowed(non_empty_pointer(entry, "/id").or_else(|| row_project_id(entry)))
        });
    }
    for key in ["runs", "cards"] {
        if let Some(rows) = obj.get_mut(key).and_then(Value::as_array_mut) {
            rows.retain(|entry| allowed(row_project_id(entry)));
        }
    }
    if let Some(scopes) = obj.get_mut("unregistered_scopes") {
        *scopes = Value::Array(Vec::new());
    }
    let visible_runs: BTreeSet<String> = obj
        .get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| non_empty_pointer(entry, "/run").map(ToString::to_string))
        .collect();
    let Some(attach) = obj.get_mut("attach").and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(active) = attach.get_mut("active_runs").and_then(Value::as_array_mut) {
        active.retain(|run| run.as_str().is_some_and(|run| visible_runs.contains(run)));
    }
    if let Some(blocked) = attach.get_mut("blocked").and_then(Value::as_array_mut) {
        blocked.retain(|entry| match row_project_id(entry) {
            Some(project_id) => allowed(Some(project_id)),
            None => non_empty_pointer(entry, "/run").is_some_and(|run| visible_runs.contains(run)),
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn blocked_attach_entries_follow_their_project_or_a_visible_run() {
        let scope = RecallProjectScope::Projects(vec!["proj-alpha".to_string()]);
        let mut af = json!({
            "runs": [
                {"run": "run-alpha", "project": "proj-alpha"},
                {"run": "run-bravo", "project": "proj-bravo"}
            ],
            "attach": {
                "active_runs": ["run-alpha", "run-bravo"],
                "blocked": [
                    {"run": "run-alpha", "reason": "r1"},
                    {"run": "run-bravo", "reason": "r2"},
                    {"run": "run-other", "project": "proj-alpha"},
                    {"run": "run-alpha", "project": "proj-bravo"},
                    {"reason": "r3"}
                ]
            }
        });
        filter_af_state_value(&Registry::default(), &scope, &mut af);
        assert_eq!(af["attach"]["active_runs"], json!(["run-alpha"]));
        assert_eq!(
            af["attach"]["blocked"],
            json!([
                {"run": "run-alpha", "reason": "r1"},
                {"run": "run-other", "project": "proj-alpha"}
            ])
        );
    }

    #[test]
    fn schedule_updated_scope_allows_estop_and_visible_global_automations_without_foreign_leak() {
        let dir = std::env::temp_dir().join(format!("scope-3381-8-{}", uuid::Uuid::new_v4()));
        let alpha_repo = dir.join("alpha");
        let bravo_repo = dir.join("bravo");
        std::fs::create_dir_all(alpha_repo.join(".git")).expect("alpha git");
        std::fs::create_dir_all(bravo_repo.join(".git")).expect("bravo git");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("open db");

        let (alpha, _) = db
            .create_project(&json!({
                "name": "AlphaVisible",
                "path": alpha_repo.display().to_string()
            }))
            .expect("create alpha");
        let (bravo, _) = db
            .create_project(&json!({
                "name": "BravoSecret",
                "path": bravo_repo.display().to_string()
            }))
            .expect("create bravo");

        let auto_alpha = db
            .create_automation(&json!({
                "name": "Alpha Auto",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "alpha check" },
                "target": { "type": "project", "projectId": alpha.id }
            }))
            .expect("create auto alpha");
        let auto_bravo = db
            .create_automation(&json!({
                "name": "Bravo Auto",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "bravo check" },
                "target": { "type": "project", "projectId": bravo.id }
            }))
            .expect("create auto bravo");
        let auto_global_clean = db
            .create_automation(&json!({
                "name": "Global Auto",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": { "type": "start_session", "prompt": "general check" },
                "target": { "type": "all" }
            }))
            .expect("create global clean");
        let auto_global_foreign_mention = db
            .create_automation(&json!({
                "name": "Global Mentioning Foreign",
                "enabled": true,
                "trigger": { "type": "manual" },
                "action": {
                    "type": "start_session",
                    "prompt": "inspect repo",
                    "projectId": bravo.id
                },
                "target": { "type": "all" }
            }))
            .expect("create global foreign mention");

        let aliases = Registry::aliases(&db).expect("aliases");
        let scope = RecallProjectScope::Projects(vec![alpha.id.clone()]);
        let make_ev = |payload: Value| EventRecord {
            seq: 1,
            session_id: None,
            event_type: "schedule.updated".to_string(),
            payload,
            ts: "2026-12-25T00:00:00Z".to_string(),
        };

        let mut estop_ev = make_ev(json!({
            "action": "estop",
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "paused": Value::Null,
            "estop": true
        }));
        assert!(filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut estop_ev
        ));

        let mut global_alpha_ev = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_alpha.id,
            "projectId": "_global",
            "paused": true,
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut global_alpha_ev
        ));

        let mut global_clean_ev = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_global_clean.id,
            "projectId": "_global",
            "paused": false,
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut global_clean_ev
        ));

        let mut global_bravo_ev = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_bravo.id,
            "projectId": "_global",
            "paused": true,
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut global_bravo_ev
        ));

        let mut global_mention_ev = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_global_foreign_mention.id,
            "projectId": "_global",
            "paused": true,
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut global_mention_ev
        ));

        let mut proj_alpha_settings_ev = make_ev(json!({
            "action": "project_automation_settings_updated",
            "projectId": alpha.id,
            "enabled": false,
            "paused": true,
            "automationId": Value::Null,
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut proj_alpha_settings_ev
        ));

        let mut proj_bravo_settings_ev = make_ev(json!({
            "action": "project_automation_settings_updated",
            "projectId": bravo.id,
            "enabled": false,
            "paused": true,
            "automationId": Value::Null,
            "botId": Value::Null,
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut proj_bravo_settings_ev
        ));

        let mut scoped_estop_ev = EphemeralEvent {
            event_type: "schedule.updated".to_string(),
            bot_id: Some("bot-foreign".to_string()),
            session_id: None,
            payload: json!({
                "action": "estop",
                "botId": Value::Null,
                "routineId": Value::Null,
                "runId": Value::Null,
                "paused": Value::Null,
                "estop": true
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        let _ = db.create_bot(&json!({
            "botId": "bot-foreign",
            "displayName": "Foreign Bot",
            "role": "ops",
            "projectId": bravo.id
        }));
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut scoped_estop_ev
        ));

        let mut global_with_foreign_bot = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_global_clean.id,
            "projectId": "_global",
            "paused": false,
            "botId": "bot-foreign",
            "routineId": Value::Null,
            "runId": Value::Null,
            "estop": Value::Null
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut global_with_foreign_bot
        ));

        let (foreign_session, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": bravo_repo.display().to_string(),
                    "projectId": bravo.id
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create foreign session");

        let mut visible_global_foreign_bot_payload = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_alpha.id,
            "projectId": "_global",
            "paused": false,
            "botId": "bot-foreign"
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_foreign_bot_payload
        ));

        let mut visible_global_foreign_session_payload = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_alpha.id,
            "projectId": "_global",
            "paused": false,
            "sessionId": foreign_session.id
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_foreign_session_payload
        ));

        let mut visible_global_nested_foreign_project = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_alpha.id,
            "projectId": "_global",
            "paused": false,
            "target": { "projectId": bravo.id }
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_nested_foreign_project
        ));

        let mut visible_global_foreign_bot_envelope = EphemeralEvent {
            event_type: "schedule.updated".to_string(),
            bot_id: Some("bot-foreign".to_string()),
            session_id: None,
            payload: json!({
                "action": "automation_schedule_updated",
                "automationId": auto_alpha.id,
                "projectId": "_global",
                "paused": false
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_foreign_bot_envelope
        ));

        let mut visible_global_foreign_session_envelope = EphemeralEvent {
            event_type: "schedule.updated".to_string(),
            bot_id: None,
            session_id: Some(foreign_session.id.clone()),
            payload: json!({
                "action": "automation_schedule_updated",
                "automationId": auto_alpha.id,
                "projectId": "_global",
                "paused": false
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_foreign_session_envelope
        ));

        let mut projectless_foreign_bot_envelope = EphemeralEvent {
            event_type: "schedule.updated".to_string(),
            bot_id: Some("bot-foreign".to_string()),
            session_id: None,
            payload: json!({
                "action": "automation_schedule_updated",
                "automationId": auto_global_clean.id,
                "projectId": "_global",
                "paused": false
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut projectless_foreign_bot_envelope
        ));

        let mut projectless_foreign_session_envelope = EphemeralEvent {
            event_type: "schedule.updated".to_string(),
            bot_id: None,
            session_id: Some(foreign_session.id),
            payload: json!({
                "action": "automation_schedule_updated",
                "automationId": auto_global_clean.id,
                "projectId": "_global",
                "paused": false
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut projectless_foreign_session_envelope
        ));

        let mut visible_global_nested_foreign_bot_id = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_alpha.id,
            "projectId": "_global",
            "paused": false,
            "bot": { "id": "bot-foreign" }
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_nested_foreign_bot_id
        ));

        let mut visible_global_deep_foreign_bot_id = make_ev(json!({
            "action": "automation_schedule_updated",
            "automationId": auto_alpha.id,
            "projectId": "_global",
            "paused": false,
            "target": { "bot": { "id": "bot-foreign" } }
        }));
        assert!(!filter_persisted_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_deep_foreign_bot_id
        ));

        let mut visible_global_foreign_project_as_session_envelope = EphemeralEvent {
            event_type: "schedule.updated".to_string(),
            bot_id: None,
            session_id: Some(bravo.id.clone()),
            payload: json!({
                "action": "automation_schedule_updated",
                "automationId": auto_alpha.id,
                "projectId": "_global",
                "paused": false
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut visible_global_foreign_project_as_session_envelope
        ));

        db.create_bot(&json!({
            "botId": "bot-allowed",
            "slug": "bot-allowed",
            "displayName": "Allowed Bot",
            "role": "ops",
            "autonomyLevel": 1,
            "projectId": alpha.id
        }))
        .expect("create allowed bot");

        let mut allowed_bot_foreign_genui_top = EphemeralEvent {
            event_type: "bot.genui_block".to_string(),
            bot_id: Some("bot-allowed".to_string()),
            session_id: None,
            payload: json!({
                "blockId": "blk-foreign-top",
                "botId": "bot-allowed",
                "projectId": bravo.id,
                "status": "open",
                "content": {}
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut allowed_bot_foreign_genui_top
        ));

        let mut allowed_bot_foreign_genui_nested = EphemeralEvent {
            event_type: "bot.genui_block".to_string(),
            bot_id: Some("bot-allowed".to_string()),
            session_id: None,
            payload: json!({
                "blockId": "blk-foreign-nested",
                "botId": "bot-allowed",
                "status": "open",
                "content": { "payload": { "projectId": bravo.id } }
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(!filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut allowed_bot_foreign_genui_nested
        ));

        let mut allowed_bot_allowed_genui = EphemeralEvent {
            event_type: "bot.genui_block".to_string(),
            bot_id: Some("bot-allowed".to_string()),
            session_id: None,
            payload: json!({
                "blockId": "blk-allowed",
                "botId": "bot-allowed",
                "projectId": alpha.id,
                "status": "open",
                "content": {}
            }),
            ts: "2026-12-25T00:00:00Z".to_string(),
        };
        assert!(filter_ephemeral_ws_event(
            &db,
            &aliases,
            &scope,
            &mut allowed_bot_allowed_genui
        ));

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn realtime_event_policies_enforce_scope_and_audience() {
        let dir = std::env::temp_dir().join(format!("scope-events-{}", uuid::Uuid::new_v4()));
        let alpha_repo = dir.join("alpha");
        let bravo_repo = dir.join("bravo");
        std::fs::create_dir_all(alpha_repo.join(".git")).expect("alpha git");
        std::fs::create_dir_all(bravo_repo.join(".git")).expect("bravo git");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("open db");

        let (alpha, _) = db
            .create_project(&json!({
                "name": "Alpha",
                "path": alpha_repo.display().to_string()
            }))
            .expect("create alpha");
        let (bravo, _) = db
            .create_project(&json!({
                "name": "Bravo",
                "path": bravo_repo.display().to_string()
            }))
            .expect("create bravo");
        let (sess_alpha, _) = db
            .create_session(
                &json!({
                    "projectId": alpha.id,
                    "cwd": alpha_repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("alpha session");
        let (sess_bravo, _) = db
            .create_session(
                &json!({
                    "projectId": bravo.id,
                    "cwd": bravo_repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("bravo session");
        let bot_alpha = db
            .create_bot_with_actor(
                &json!({ "name": "Bot Alpha", "projectId": alpha.id }),
                "desktop_owner:local-human",
            )
            .expect("bot alpha");
        let bot_bravo = db
            .create_bot_with_actor(
                &json!({ "name": "Bot Bravo", "projectId": bravo.id }),
                "desktop_owner:local-human",
            )
            .expect("bot bravo");
        let bot_alpha_id = bot_alpha["botId"].as_str().expect("bot_alpha id");
        let bot_bravo_id = bot_bravo["botId"].as_str().expect("bot_bravo id");

        let aliases = Registry::aliases(&db).expect("aliases");
        let unrestricted = RecallProjectScope::Unrestricted;
        let restricted = RecallProjectScope::Projects(vec![alpha.id.clone()]);
        let viewers = [
            (
                "owner",
                &unrestricted,
                WsEventViewer {
                    owner: true,
                    mobile_readonly: false,
                },
            ),
            (
                "unrestricted_std",
                &unrestricted,
                WsEventViewer {
                    owner: false,
                    mobile_readonly: false,
                },
            ),
            (
                "unrestricted_ro",
                &unrestricted,
                WsEventViewer {
                    owner: false,
                    mobile_readonly: true,
                },
            ),
            (
                "restricted_std",
                &restricted,
                WsEventViewer {
                    owner: false,
                    mobile_readonly: false,
                },
            ),
            (
                "restricted_ro",
                &restricted,
                WsEventViewer {
                    owner: false,
                    mobile_readonly: true,
                },
            ),
        ];

        let cases: Vec<(&str, Option<&str>, Value, [bool; 5])> = vec![
            (
                "network.devices.updated",
                None,
                json!({ "action": "paired", "deviceId": "dev-1" }),
                [true, false, false, false, false],
            ),
            (
                "network.tailscale.updated",
                None,
                json!({ "enabled": true }),
                [true, false, false, false, false],
            ),
            (
                "channel_pairing.requested",
                None,
                json!({ "id": "pair-1", "provider": "slack", "status": "pending" }),
                [true, false, false, false, false],
            ),
            (
                "channel_pairing.confirmed",
                None,
                json!({ "id": "rec-1", "provider": "slack", "status": "confirmed" }),
                [true, false, false, false, false],
            ),
            (
                "channel_pairing.revoked",
                None,
                json!({ "id": "rec-1", "provider": "slack", "status": "revoked" }),
                [true, false, false, false, false],
            ),
            (
                "remote.work_lease.result",
                Some(sess_alpha.id.as_str()),
                json!({ "leaseId": "lease-1", "status": "reported", "isAfRunDone": false }),
                [true, false, false, false, false],
            ),
            (
                "remote.work_lease.expired",
                Some(sess_alpha.id.as_str()),
                json!({ "leaseId": "lease-2", "status": "unknown", "isAfRunDone": false }),
                [true, false, false, false, false],
            ),
            (
                "remote.work_lease.unknown",
                Some(sess_alpha.id.as_str()),
                json!({ "leaseId": "lease-3", "status": "unknown", "isAfRunDone": false }),
                [true, false, false, false, false],
            ),
            (
                "git.updated",
                Some(sess_alpha.id.as_str()),
                json!({
                    "projectId": alpha.id,
                    "sessionId": sess_alpha.id,
                    "action": "commit",
                    "branch": "main",
                    "commitSha": "abc123"
                }),
                [true, true, true, true, true],
            ),
            (
                "git.updated",
                Some(sess_bravo.id.as_str()),
                json!({
                    "projectId": bravo.id,
                    "sessionId": sess_bravo.id,
                    "action": "push",
                    "branch": "main",
                    "commitSha": "def456"
                }),
                [true, true, true, false, false],
            ),
            (
                "github.updated",
                None,
                json!({ "projectId": alpha.id, "kind": "sync", "number": Value::Null }),
                [true, true, true, true, true],
            ),
            (
                "github.updated",
                None,
                json!({ "projectId": bravo.id, "kind": "pr_merged", "number": 7 }),
                [true, true, true, false, false],
            ),
            (
                "bot.dashboard.updated",
                None,
                json!({ "botId": bot_alpha_id, "section": "metrics", "updatedAt": 1 }),
                [true, true, true, true, true],
            ),
            (
                "bot.dashboard.updated",
                None,
                json!({ "botId": bot_bravo_id, "section": "decisions", "updatedAt": 2 }),
                [true, true, true, false, false],
            ),
            (
                "bot.channel_binding.updated",
                None,
                json!({ "botId": bot_alpha_id, "connectorId": "c1", "mode": "owner_chat" }),
                [true, true, true, true, true],
            ),
            (
                "bot.channel_binding.updated",
                None,
                json!({ "botId": bot_bravo_id, "connectorId": "c1", "mode": "read_only" }),
                [true, true, true, false, false],
            ),
            (
                "recall.memory.approved",
                None,
                json!({
                    "memoryId": "mem-a",
                    "projectId": alpha.id,
                    "status": "active",
                    "updatedAt": "2026-12-25T00:00:00Z"
                }),
                [true, true, false, true, false],
            ),
            (
                "recall.memory.approved",
                None,
                json!({
                    "memoryId": "mem-b",
                    "projectId": bravo.id,
                    "status": "active",
                    "updatedAt": "2026-12-25T00:00:00Z"
                }),
                [true, true, false, false, false],
            ),
            (
                "recall.memory.revoked",
                None,
                json!({
                    "memoryId": "mem-a",
                    "projectId": alpha.id,
                    "status": "revoked",
                    "updatedAt": "2026-12-25T00:00:01Z"
                }),
                [true, true, false, true, false],
            ),
            (
                "recall.memory.revoked",
                None,
                json!({
                    "memoryId": "mem-b",
                    "projectId": bravo.id,
                    "status": "revoked",
                    "updatedAt": "2026-12-25T00:00:01Z"
                }),
                [true, true, false, false, false],
            ),
            (
                "unregistered.future.event",
                None,
                json!({ "projectId": alpha.id }),
                [true, true, true, false, false],
            ),
        ];

        for (event_type, sid, payload, expected) in cases {
            for (idx, (label, scope, viewer)) in viewers.iter().enumerate() {
                let mut persisted = EventRecord {
                    seq: 1,
                    session_id: sid.map(ToString::to_string),
                    event_type: event_type.to_string(),
                    payload: payload.clone(),
                    ts: "2026-12-25T00:00:00Z".to_string(),
                };
                assert_eq!(
                    filter_persisted_ws_event_for_viewer(
                        &db,
                        &aliases,
                        scope,
                        *viewer,
                        &mut persisted,
                    ),
                    expected[idx],
                    "persisted {event_type} for {label} ({payload})"
                );
                let mut ephemeral = EphemeralEvent {
                    event_type: event_type.to_string(),
                    bot_id: payload
                        .get("botId")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    session_id: sid.map(ToString::to_string),
                    payload: payload.clone(),
                    ts: "2026-12-25T00:00:00Z".to_string(),
                };
                assert_eq!(
                    filter_ephemeral_ws_event_for_viewer(
                        &db,
                        &aliases,
                        scope,
                        *viewer,
                        &mut ephemeral,
                    ),
                    expected[idx],
                    "ephemeral {event_type} for {label} ({payload})"
                );
            }
        }

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn filter_runners_in_scope_matches_runner_in_scope_parity() {
        let dir =
            std::env::temp_dir().join(format!("af-runner-batch-parity-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        let (proj_a, _) = db
            .create_project(&json!({ "name": "A", "path": dir.join("a").display().to_string() }))
            .expect("proj a");
        let (proj_b, _) = db
            .create_project(&json!({ "name": "B", "path": dir.join("b").display().to_string() }))
            .expect("proj b");
        let (sess_a, _) = db
            .create_session(
                &json!({ "projectId": proj_a.id, "cwd": dir.join("a").display().to_string() }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("sess a");
        let (sess_b, _) = db
            .create_session(
                &json!({ "projectId": proj_b.id, "cwd": dir.join("b").display().to_string() }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("sess b");
        let aliases = Registry::snapshot(&db, None).expect("registry");
        let scope = RecallProjectScope::from_allowed(Some(vec![proj_a.id.clone()]));
        let make = |id: &str, pid: Option<&str>, sid: Option<&str>| RunnerRecord {
            id: id.to_string(),
            backend: "local".to_string(),
            is_home: false,
            runner_id: Some(id.to_string()),
            sandbox_ref: None,
            project_id: pid.map(ToString::to_string),
            session_id: sid.map(ToString::to_string),
            state: "connected".to_string(),
            version: None,
            image_version: None,
            created_at: "2026-12-29T00:00:00Z".to_string(),
            last_seen_at: None,
            last_error: None,
        };
        let runners = vec![
            make("r-a", Some(&proj_a.id), Some(&sess_a.id)),
            make("r-b", Some(&proj_b.id), Some(&sess_b.id)),
            make("r-cross", Some(&proj_a.id), Some(&sess_b.id)),
            make("r-missing", None, Some("missing-sid")),
            make("r-plain", None, None),
        ];
        let expected: Vec<String> = runners
            .iter()
            .filter(|r| runner_in_scope(&db, &aliases, &scope, r).expect("single"))
            .map(|r| r.id.clone())
            .collect();
        let actual: Vec<String> = filter_runners_in_scope(&db, &aliases, &scope, runners)
            .expect("batch")
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(actual, expected);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn providers_models_route_policy_is_registered_global_safe() {
        let entry = MOBILE_READ_ROUTE_POLICIES
            .iter()
            .find(|p| p.pattern == "/api/providers/models")
            .expect("/api/providers/models policy registered");
        assert_eq!(entry.sample_path, "/api/providers/models");
        assert_eq!(entry.policy, MobileReadScopePolicy::GlobalSafeNoProjectData);
    }
}
