use std::collections::BTreeSet;

use af_desk_db::{DbError, DeskDb, EventRecord};
use serde_json::Value;

use crate::approved_recall::RecallProjectScope;
use crate::event_hub::EphemeralEvent;
use crate::features::af_cli::attach_inbox::{AF_INBOX_FRAME_DB_LIMIT, is_af_inbox_id};
use crate::features::read_api::registry::Registry;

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
    PayloadProjectId(&'static [&'static str]),
    FilterProjectIdList(&'static str),
    SessionBound,
    InboxBound,
    AutomationBound,
    QaBound,
    BotOrRoomBound,
    DropWhenProjectScoped,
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
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/browser/**",
        "/api/qa/browser/sessions",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/mobile",
        "/api/qa/mobile",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa/mobile/**",
        "/api/qa/mobile/devices",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/qa-node/**",
        "/api/qa-node/status",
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
        "/api/providers/*/history",
        "/api/providers/codex/history",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/providers/*/history/**",
        "/api/providers/codex/history/hide",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/provider-accounts/active-env",
        "/api/provider-accounts/active-env",
        MobileReadScopePolicy::DeniedForMobile,
    ),
    route_policy(
        "/api/provider-accounts/*/impact",
        "/api/provider-accounts/acc-1/impact",
        MobileReadScopePolicy::DeniedForMobile,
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
        MobileReadScopePolicy::GlobalSafeNoProjectData,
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
        MobileReadScopePolicy::GlobalSafeNoProjectData,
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
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/computer/status",
        "/api/computer/status",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/browser/dev-servers",
        "/api/browser/dev-servers",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/decision-metrics/summary",
        "/api/decision-metrics/summary",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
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
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/channels/status",
        "/api/channels/status",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/channels/connectors",
        "/api/channels/connectors",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/remote-image/*",
        "/api/remote-image/grant-1",
        MobileReadScopePolicy::GlobalSafeNoProjectData,
    ),
    route_policy(
        "/api/skills/sync/**",
        "/api/skills/sync/status",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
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
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/orchestration/orchestrator/**",
        "/api/orchestration/orchestrator/start-fresh",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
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
        "/api/studios",
        "/api/studios",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/studios/**",
        "/api/studios/studio-1",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/af/compositions",
        "/api/af/compositions",
        MobileReadScopePolicy::ProjectScopedFilter,
    ),
    route_policy(
        "/api/af/incidents",
        "/api/af/incidents",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/af/incidents/**",
        "/api/af/incidents/drafts/inc-1",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
    ),
    route_policy(
        "/api/af/retro/**",
        "/api/af/retro/incidents",
        MobileReadScopePolicy::DeniedWhenProjectScoped,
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
        MobileReadScopePolicy::DeniedWhenProjectScoped,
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
        MobileReadScopePolicy::DeniedWhenProjectScoped,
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
        "personal_assist.capability_changed",
        RealtimeEventScopePolicy::GlobalSafe,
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
    event_policy("session.archived", RealtimeEventScopePolicy::SessionBound),
    event_policy("session.created", RealtimeEventScopePolicy::SessionBound),
    event_policy(
        "session.queue.added",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.queue.sent_now",
        RealtimeEventScopePolicy::SessionBound,
    ),
    event_policy(
        "session.queue.updated",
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
    event_policy(
        "session.pr_feedback",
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
    event_policy("conflict.resolved", RealtimeEventScopePolicy::SessionBound),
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
        "bot.dashboard.revoked",
        RealtimeEventScopePolicy::BotOrRoomBound,
    ),
    event_policy("bot.genui_block", RealtimeEventScopePolicy::BotOrRoomBound),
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
    event_policy("schedule.updated", RealtimeEventScopePolicy::BotOrRoomBound),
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
        "af.compositions.updated",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "automation.imported",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "channel_ticket.consumed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "channel_ticket.created",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "channel_ticket.delivery_claimed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "channel_ticket.delivery_completed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "channel_ticket.delivery_failed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "channel_ticket.revoked",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.created",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.deleted",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.disabled",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.enabled",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.send_executed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.send_failed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.send_requested",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.updated",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "connector.upserted",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "policy.shadow.mismatch",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "runner.connected",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "webhook.bot_wake.enqueued",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "webhook.bot_wake.failed",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
    event_policy(
        "webhook.verified",
        RealtimeEventScopePolicy::DropWhenProjectScoped,
    ),
];

pub const REALTIME_EVENT_PREFIX_POLICIES: &[RealtimeEventPolicyEntry] = &[event_policy(
    "personal_action.",
    RealtimeEventScopePolicy::DropWhenProjectScoped,
)];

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
pub(crate) enum Binding {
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
            None => Self::Projectless,
            Some(id) if scope.allows(Some(id), aliases) => Self::Visible,
            Some(_) => Self::Foreign,
        }
    }

    fn combine(all: impl IntoIterator<Item = Self>) -> Self {
        all.into_iter()
            .reduce(|left, right| match (left, right) {
                (Self::Foreign, _) | (_, Self::Foreign) => Self::Foreign,
                (Self::Visible, Self::Visible) => Self::Visible,
                _ => Self::Projectless,
            })
            .unwrap_or(Self::Projectless)
    }
}

fn found<T>(res: Result<T, DbError>) -> Result<Option<T>, DbError> {
    match res {
        Ok(value) => Ok(Some(value)),
        Err(DbError::NotFound { .. }) => Ok(None),
        Err(err) => Err(err),
    }
}

pub(crate) fn project_binding(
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

pub(crate) fn session_binding(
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

pub(crate) fn bot_binding(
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

pub(crate) fn room_binding(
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
    Ok(Binding::combine(bindings))
}

fn automation_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    automation_id: &str,
) -> Result<Binding, DbError> {
    Ok(match found(db.get_automation(automation_id))? {
        Some(automation) => {
            Binding::of_project(automation.target["projectId"].as_str(), aliases, scope)
        }
        None => Binding::Missing,
    })
}

fn automation_run_binding(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    run_id: &str,
) -> Result<Binding, DbError> {
    let Some(owners) = db.automation_run_project_ids(run_id)? else {
        return Ok(Binding::Missing);
    };
    Ok(Binding::combine(owners.iter().map(|project_id| {
        Binding::of_project(Some(project_id), aliases, scope)
    })))
}

pub(crate) fn automation_run_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    run_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted()
        || automation_run_binding(db, aliases, scope, run_id)? == Binding::Visible)
}

pub(crate) fn owner_bot_in_scope(
    db: &DeskDb,
    scope: &RecallProjectScope,
    owner: impl FnOnce(&DeskDb) -> Result<Option<String>, DbError>,
) -> Result<bool, DbError> {
    if !scope.is_restricted() {
        return Ok(true);
    }
    let Some(bot_id) = owner(db)? else {
        return Ok(false);
    };
    bot_in_scope(db, &Registry::aliases(db)?, scope, &bot_id)
}

pub(crate) fn session_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted()
        || session_binding(db, aliases, scope, session_id)? == Binding::Visible)
}

pub(crate) fn bot_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    bot_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted() || bot_binding(db, aliases, scope, bot_id)? == Binding::Visible)
}

pub(crate) fn room_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    room_id: &str,
) -> Result<bool, DbError> {
    Ok(!scope.is_restricted() || room_binding(db, aliases, scope, room_id)? == Binding::Visible)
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
        None => Ok(false),
    }
}

pub(crate) fn retain_rows_in_scope(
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

pub(crate) fn filter_settings_value(
    aliases: &Registry,
    scope: &RecallProjectScope,
    settings: &mut Value,
) {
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
    session_in_scope(db, aliases, scope, sid).unwrap_or(false)
}

fn check_inbox_bound(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    session_id: Option<&str>,
    payload: &Value,
) -> bool {
    if let Some(pid) = payload_first_project_id(payload, &["/item/projectId", "/projectId"]) {
        return scope.allows(Some(pid), aliases);
    }
    if let Some(sid) = session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| non_empty_pointer(payload, "/item/sessionId"))
        .or_else(|| non_empty_pointer(payload, "/sessionId"))
    {
        return session_in_scope(db, aliases, scope, sid).unwrap_or(false);
    }
    if let Some(item_id) = non_empty_pointer(payload, "/item/id")
        .or_else(|| non_empty_pointer(payload, "/inboxId"))
        .or_else(|| non_empty_pointer(payload, "/id"))
        && let Ok(item) = db.get_inbox_item(item_id)
    {
        return scope.allows(item.project_id.as_deref(), aliases);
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
    Ok(!owners.contains(&Binding::Foreign) && owners.contains(&Binding::Visible))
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
        return scope.allows(req.get("projectId").and_then(Value::as_str), aliases);
    }
    if let Some(ev_id) = non_empty_pointer(payload, "/evidenceId")
        && let Ok(Some(rec)) = db.get_qa_evidence(ev_id)
    {
        return scope.allows(rec.get("projectId").and_then(Value::as_str), aliases);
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
    let named_project = payload_first_project_id(payload, &["/projectId", "/bot/projectId"]);
    let mut bots = Vec::new();
    for bot_id in named_ids(bot_id, payload, &["/botId", "/bot/botId", "/bot/id"]) {
        bots.push(bot_binding(db, aliases, scope, bot_id)?);
    }
    if let Some(run_id) = non_empty_pointer(payload, "/workflowRunId")
        && let Some(bot_id) = db.get_workflow_run_bot_id(run_id)?
    {
        bots.push(bot_binding(db, aliases, scope, &bot_id)?);
    }
    let mut rooms = Vec::new();
    for room_id in named_ids(None, payload, &["/roomId", "/room/roomId"]) {
        rooms.push(room_binding(db, aliases, scope, room_id)?);
    }
    if rooms.contains(&Binding::Projectless)
        || (named_project.is_none() && bots.contains(&Binding::Projectless))
    {
        return Ok(false);
    }
    let mut owners = bots;
    owners.append(&mut rooms);
    if let Some(project_id) = named_project {
        owners.push(Binding::of_project(Some(project_id), aliases, scope));
    }
    for session_id in named_ids(session_id, payload, &["/sessionId"]) {
        owners.push(session_binding(db, aliases, scope, session_id)?);
    }
    Ok(!owners.contains(&Binding::Foreign) && owners.contains(&Binding::Visible))
}

pub(crate) fn filter_persisted_ws_event(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    event: &mut EventRecord,
) -> bool {
    if !scope.is_restricted() {
        return true;
    }
    let Some(policy) = realtime_event_policy(&event.event_type) else {
        return false;
    };
    match policy {
        RealtimeEventScopePolicy::GlobalSafe => true,
        RealtimeEventScopePolicy::DropWhenProjectScoped => false,
        RealtimeEventScopePolicy::PayloadProjectId(pointers) => {
            payload_first_project_id(&event.payload, pointers)
                .is_some_and(|pid| scope.allows(Some(pid), aliases))
        }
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
        RealtimeEventScopePolicy::SessionBound => check_session_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        ),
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
    }
}

pub(crate) fn filter_ephemeral_ws_event(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    event: &EphemeralEvent,
) -> bool {
    if !scope.is_restricted() {
        return true;
    }
    let Some(policy) = realtime_event_policy(&event.event_type) else {
        return false;
    };
    match policy {
        RealtimeEventScopePolicy::GlobalSafe => true,
        RealtimeEventScopePolicy::DropWhenProjectScoped => false,
        RealtimeEventScopePolicy::PayloadProjectId(pointers) => {
            payload_first_project_id(&event.payload, pointers)
                .is_some_and(|pid| scope.allows(Some(pid), aliases))
        }
        RealtimeEventScopePolicy::FilterProjectIdList(_) => false,
        RealtimeEventScopePolicy::SessionBound => check_session_bound(
            db,
            aliases,
            scope,
            event.session_id.as_deref(),
            &event.payload,
        ),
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
    }
}

pub(crate) fn filter_raw_ws_frame(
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
        RealtimeFrameScopePolicy::ScopedInboxItems => {
            let mut items = db
                .list_inbox_for_session(
                    Some("open"),
                    None,
                    None,
                    scope.allowed_ids(None, aliases).as_deref(),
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

pub(crate) fn filter_af_state_value(
    aliases: &Registry,
    scope: &RecallProjectScope,
    af: &mut Value,
) {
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
}
