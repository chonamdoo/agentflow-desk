use std::path::Path;

use af_desk_db::{BotOwned, DbError, DeskDb};
use http::{Method, StatusCode};
use serde_json::Value;

use crate::approved_recall::RecallProjectScope;
use crate::auth::try_decode_uri_component;
pub use crate::automation_scope::runs_in_every_project;
use crate::features::read_api::registry::Registry;
use crate::mobile_project_guard::BoundResource;
use crate::mobile_project_scope::{
    Binding, OwnerKind, automation_binding, automation_run_binding, bot_in_scope, found,
    inbox_item_in_scope, project_binding, session_in_scope,
};
use crate::phone_send::is_send_execute;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileWriteScopePolicy {
    DeniedForMobile,
    DeniedByDefaultMobileOptIn,
    DeniedWhenProjectScoped,
    OwnerOnlyInHandler,
    ProjectScopedGuard,
    GlobalSafeNoProjectData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MobileWriteRoutePolicy {
    pub pattern: &'static str,
    pub sample_path: &'static str,
    pub policy: MobileWriteScopePolicy,
}

const fn write_policy(
    pattern: &'static str,
    sample_path: &'static str,
    policy: MobileWriteScopePolicy,
) -> MobileWriteRoutePolicy {
    MobileWriteRoutePolicy {
        pattern,
        sample_path,
        policy,
    }
}

pub const MOBILE_WRITE_ROUTE_POLICIES: &[MobileWriteRoutePolicy] = &[
    write_policy(
        "/api/factory/kill-switch",
        "/api/factory/kill-switch",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/host/resume",
        "/api/host/resume",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/conflicts/**",
        "/api/conflicts/sample-id/resolve",
        MobileWriteScopePolicy::OwnerOnlyInHandler,
    ),
    write_policy(
        "/api/remote-image",
        "/api/remote-image",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/projects",
        "/api/projects",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/projects/**",
        "/api/projects/proj-alpha/factory/items",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/sessions",
        "/api/sessions",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/sessions/*/secret-requests/*/answer",
        "/api/sessions/sess-alpha/secret-requests/sr-1/answer",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/sessions/*/limit-resume/cancel",
        "/api/sessions/sess-alpha/limit-resume/cancel",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/sessions/*/limit-resume/change",
        "/api/sessions/sess-alpha/limit-resume/change",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/sessions/**",
        "/api/sessions/sess-alpha/messages",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/rooms",
        "/api/rooms",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/rooms/**",
        "/api/rooms/room-alpha",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/bots/backups",
        "/api/bots/backups",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/bots/backups/**",
        "/api/bots/backups/restore",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/external-bots",
        "/api/external-bots",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/external-bots/**",
        "/api/external-bots/pairing-codes",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/bots/import/**",
        "/api/bots/import/sample/preview",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/bots/packs",
        "/api/bots/packs",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/bots/packs/**",
        "/api/bots/packs/sample",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/bots/templates/**",
        "/api/bots/templates/sample/preview",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/bots",
        "/api/bots",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/bots/**",
        "/api/bots/tickets/issue",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/tool-approvals/**",
        "/api/tool-approvals/approval-1/decision",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/automations",
        "/api/automations",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/automations/**",
        "/api/automations/auto-1/run",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/inbox",
        "/api/inbox",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/inbox/**",
        "/api/inbox/item-1/resolve",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/orchestration/**",
        "/api/orchestration/home/project-request",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/prs/**",
        "/api/prs/owner/repo/1/merge",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/qa/**",
        "/api/qa/requests",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/qa-node/**",
        "/api/qa-node/register",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/workers",
        "/api/workers",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/workers/**",
        "/api/workers/register",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/cloud-web",
        "/api/cloud-web",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/cloud-web/**",
        "/api/cloud-web/register",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/remote-work",
        "/api/remote-work",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/remote-work/**",
        "/api/remote-work/leases/sweep",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/qa-evidence",
        "/api/qa-evidence",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/qa-evidence/**",
        "/api/qa-evidence/sample",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/af/**",
        "/api/af/gc",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/recall/memories",
        "/api/recall/memories",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/recall/memories/**",
        "/api/recall/memories/mem-1",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/connectors/*/send-execute",
        "/api/connectors/slack-1/send-execute",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/connectors/**",
        "/api/connectors/slack-1/test",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/channels/**",
        "/api/channels/inbound",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/webhooks/**",
        "/api/webhooks/sample",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/webhooks*/**",
        "/api/webhooks/sample",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/mcp-marketplace/**",
        "/api/mcp-marketplace/preview",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/lsp/**",
        "/api/lsp/query",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/network/**",
        "/api/network/password",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/secrets/**",
        "/api/secrets/key",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/shutdown",
        "/api/shutdown",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/files/**",
        "/api/files/read",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/directories/**",
        "/api/directories/list",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/fs/**",
        "/api/fs/list",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/agent-config/**",
        "/api/agent-config/save",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/skills/sync/trust-key",
        "/api/skills/sync/trust-key",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/providers/*/update*",
        "/api/providers/sample-provider/update",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/providers/*/history/hide",
        "/api/providers/sample-provider/history/hide",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/providers/runtime-settings",
        "/api/providers/runtime-settings",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/providers/runtime-settings/**",
        "/api/providers/runtime-settings/validate",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/providers/**",
        "/api/providers/sample-provider/refresh-models",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/provider-accounts",
        "/api/provider-accounts",
        MobileWriteScopePolicy::DeniedByDefaultMobileOptIn,
    ),
    write_policy(
        "/api/provider-accounts/**",
        "/api/provider-accounts/acc-1",
        MobileWriteScopePolicy::DeniedByDefaultMobileOptIn,
    ),
    write_policy(
        "/api/studios/backup/**",
        "/api/studios/backup/verify",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/studios",
        "/api/studios",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/studios/**",
        "/api/studios/bot/command",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/updates/deployment",
        "/api/updates/deployment",
        MobileWriteScopePolicy::DeniedForMobile,
    ),
    write_policy(
        "/api/updates/**",
        "/api/updates/install",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/settings",
        "/api/settings",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/settings/**",
        "/api/settings/mobile",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/usage/**",
        "/api/usage/settings",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/personal-connections/**",
        "/api/personal-connections/read",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/personal-assist/**",
        "/api/personal-assist/drafts",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/computer/**",
        "/api/computer/permissions/reset",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/setup/**",
        "/api/setup/claude-sdk/install",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/oncall/**",
        "/api/oncall/repro",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/live-surfaces/**",
        "/api/live-surfaces/surf-1/ticket",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/browser/**",
        "/api/browser/session",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/mobile/push-token",
        "/api/mobile/push-token",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/mobile/devices/**",
        "/api/mobile/devices/current",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/auth/**",
        "/api/auth/ws-ticket",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/policy/evaluate",
        "/api/policy/evaluate",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/images/**",
        "/api/images/test",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/schedules/**",
        "/api/schedules/parse",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/stt",
        "/api/stt",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/tts",
        "/api/tts",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/utility/**",
        "/api/utility/speech-summary",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/voice/**",
        "/api/voice/local",
        MobileWriteScopePolicy::GlobalSafeNoProjectData,
    ),
    write_policy(
        "/api/ag-ui/**",
        "/api/ag-ui/bots/bot-alpha/run",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/factory/**",
        "/api/factory/status",
        MobileWriteScopePolicy::ProjectScopedGuard,
    ),
    write_policy(
        "/api/notifications/**",
        "/api/notifications/test",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/mcp/**",
        "/api/mcp/servers",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
    write_policy(
        "/api/skills/**",
        "/api/skills/sync/run",
        MobileWriteScopePolicy::DeniedWhenProjectScoped,
    ),
];

pub fn classify_mobile_write_route(path: &str) -> Option<&'static MobileWriteRoutePolicy> {
    MOBILE_WRITE_ROUTE_POLICIES
        .iter()
        .find(|entry| crate::capability::path_matches(entry.pattern, path))
}

pub fn is_denied_when_project_scoped(method: &Method, path: &str) -> bool {
    !matches!(*method, Method::GET | Method::HEAD)
        && classify_mobile_write_route(path)
            .is_some_and(|entry| entry.policy == MobileWriteScopePolicy::DeniedWhenProjectScoped)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    pub(crate) fn missing(code: &'static str, message: String) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message,
        }
    }

    pub(crate) fn project_forbidden() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "project_forbidden",
            message: "This session is not permitted to access this project.".to_string(),
        }
    }

    fn unknown_room_member(id: &str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "room_member_not_found",
            message: format!("Unknown room member {id}; replace the room roster"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WriteCheck {
    Allowed,
    Missing(Refusal),
    Refused(Refusal),
    QuotedCreate {
        project_id: String,
        refusal: Refusal,
    },
}

const FIXED_PATH_WORDS: [&str; 31] = [
    "backups",
    "board",
    "clone",
    "config-schema",
    "create-options",
    "draft",
    "empty",
    "estop",
    "events",
    "export",
    "health-summary",
    "hill-climb-runs",
    "hosts",
    "import",
    "library",
    "order",
    "packs",
    "power-gate",
    "precheck",
    "propose",
    "provider-bindings",
    "reload",
    "report",
    "resumable",
    "role-packs",
    "status",
    "templates",
    "tickets",
    "triage",
    "upcoming",
    "watches",
];

pub(crate) fn is_fixed_path_word(id: &str) -> bool {
    FIXED_PATH_WORDS.contains(&id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Automation,
    AutomationRun,
    BotOwned(BotOwned),
    Inbox,
    Ticket,
    ToolApproval,
}

struct NamedItem {
    item: Item,
    id: String,
    refusal: Refusal,
}

impl NamedItem {
    pub fn new(item: Item, id: &str, code: &'static str, message: String) -> Self {
        Self {
            item,
            id: id.to_string(),
            refusal: Refusal::missing(code, message),
        }
    }

    fn from_path(path: &str) -> Option<Self> {
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').skip(2).collect();
        Some(match parts.as_slice() {
            ["automations", "runs", id, ..] => Self::new(
                Item::AutomationRun,
                id,
                "automation_run_not_found",
                format!("No automation run {id}"),
            ),
            ["automations", "triage", id, ..] => Self::new(
                Item::Inbox,
                id,
                "inbox_not_found",
                format!("No inbox item {id}"),
            ),
            ["automations", id, ..] => Self::new(
                Item::Automation,
                id,
                "automation_not_found",
                format!("No automation {id}"),
            ),
            ["tool-approvals", id, ..] => Self::new(
                Item::ToolApproval,
                id,
                "tool_approval_not_found",
                format!("Tool approval {id} not found"),
            ),
            ["bots", "approvals", id, ..] => Self::new(
                Item::BotOwned(BotOwned::Approval),
                id,
                "approval_not_found",
                "Approval not found".to_string(),
            ),
            ["bots", "workflows", run, "handoffs", id, ..] => Self::new(
                Item::BotOwned(BotOwned::WorkflowRun),
                run,
                "handoff_not_found",
                format!("Handoff {id} not found"),
            ),
            ["bots", "workflows", id, ..] => Self::new(
                Item::BotOwned(BotOwned::WorkflowRun),
                id,
                "workflow_run_not_found",
                format!("Workflow run {id} not found"),
            ),
            ["personal-connections", "actions", id, ..] => Self::new(
                Item::BotOwned(BotOwned::PersonalAction),
                id,
                "personal_action_not_found",
                "Personal action not found".to_string(),
            ),
            _ => return None,
        })
    }

    fn from_body(path: &str, body: &Value) -> Vec<Self> {
        let named = |pointer: &str| {
            body.pointer(pointer)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
        };
        match path.trim_end_matches('/') {
            "/api/bots/watches" => ["/watchId", "/spec/watchId"]
                .into_iter()
                .filter_map(named)
                .map(|id| {
                    Self::new(
                        Item::BotOwned(BotOwned::Watch),
                        id,
                        "watch_not_found",
                        format!("Watch cursor {id} not found"),
                    )
                })
                .collect(),
            "/api/bots/tickets/issue" => named("/approvalId")
                .map(|id| {
                    Self::new(
                        Item::BotOwned(BotOwned::Approval),
                        id,
                        "approval_not_found",
                        "Bot approval not found".to_string(),
                    )
                })
                .into_iter()
                .collect(),
            "/api/bots/tickets/dispatch" => named("/ticket/ticketId")
                .map(|id| {
                    Self::new(
                        Item::Ticket,
                        id,
                        "ticket_not_found",
                        "Action ticket not found".to_string(),
                    )
                })
                .into_iter()
                .collect(),
            "/api/bots/tickets/biometric-challenge" => named("/ticketId")
                .map(|id| {
                    Self::new(
                        Item::Ticket,
                        id,
                        "approval_ticket_not_found",
                        "Approval action ticket was not found.".to_string(),
                    )
                })
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }
}

struct WriteScope<'a> {
    db: &'a DeskDb,
    aliases: &'a Registry,
    scope: &'a RecallProjectScope,
    starts_held: bool,
}

impl WriteScope<'_> {
    fn hides(&self, binding: Binding) -> bool {
        binding == Binding::Foreign || (self.starts_held && binding == Binding::Missing)
    }

    fn bot_item(&self, bot_id: Option<String>) -> Result<Binding, DbError> {
        let in_scope = bot_id
            .map(|bot_id| bot_in_scope(self.db, self.aliases, self.scope, &bot_id))
            .transpose()?;
        Ok(Binding::of_item(in_scope))
    }

    fn item_binding(&self, item: Item, id: &str) -> Result<Binding, DbError> {
        let (db, aliases, scope) = (self.db, self.aliases, self.scope);
        let in_scope = match item {
            Item::Automation => return automation_binding(db, aliases, scope, id),
            Item::AutomationRun => return automation_run_binding(db, aliases, scope, id),
            Item::BotOwned(kind) => return self.bot_item(db.owning_bot_id(kind, id)?),
            Item::Ticket => {
                let ticket = db.load_bot_action_ticket(id)?;
                return self.bot_item(ticket.map(|ticket| ticket.bot_id));
            }
            Item::Inbox => found(db.get_inbox_item(id))?
                .map(|row| inbox_item_in_scope(db, aliases, scope, &row))
                .transpose()?,
            Item::ToolApproval => db
                .get_session_tool_approval(id)?
                .map(|row| session_in_scope(db, aliases, scope, &row.session_id))
                .transpose()?,
        };
        Ok(Binding::of_item(in_scope))
    }

    fn named_binding(&self, named: &NamedItem) -> Result<Binding, DbError> {
        let mut binding = self.item_binding(named.item, &named.id)?;
        let decoded = try_decode_uri_component(&named.id);
        if decoded != named.id {
            binding = binding.or(self.item_binding(named.item, &decoded)?);
        }
        let trimmed = decoded.trim();
        if !trimmed.is_empty() && trimmed != named.id && trimmed != decoded {
            binding = binding.or(self.item_binding(named.item, trimmed)?);
        }
        Ok(binding)
    }

    fn shared_automation_refusal(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<Option<Refusal>, DbError> {
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').skip(2).collect();
        let ["automations", id, action @ ..] = parts.as_slice() else {
            return Ok(None);
        };
        let names_a_project = body["projectId"]
            .as_str()
            .is_some_and(|project| !project.trim().is_empty());
        if matches!(action, ["run" | "duplicate"]) || (!action.is_empty() && names_a_project) {
            return Ok(None);
        }
        let Some(automation) = found(self.db.get_automation(id))? else {
            return Ok(None);
        };
        let reaches_others = runs_in_every_project(&automation.target)
            && self
                .db
                .list_projects(false)?
                .iter()
                .any(|project| !self.scope.allows(Some(&project.id), self.aliases));
        Ok(reaches_others
            .then(|| Refusal::missing("automation_not_found", format!("No automation {id}"))))
    }

    fn shared_binding_refusal(&self, path: &str) -> Result<Option<Refusal>, DbError> {
        let Some(rest) = path.strip_prefix("/api/bots/provider-bindings/") else {
            return Ok(None);
        };
        for binding_id in std::iter::once(rest).chain(rest.strip_suffix("/preview")) {
            for bot_id in self.db.provider_binding_bot_ids(binding_id.trim())? {
                if !bot_in_scope(self.db, self.aliases, self.scope, &bot_id)? {
                    return Ok(Some(Refusal::project_forbidden()));
                }
            }
        }
        Ok(None)
    }

    fn foreign_quoted_project(&self, path: &str, body: &Value) -> Option<String> {
        let quotes = body["quoteRefs"]
            .as_array()
            .is_some_and(|refs| !refs.is_empty());
        if path != "/api/sessions" || !quotes {
            return None;
        }
        body["projectId"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !self.scope.allows(Some(id), self.aliases))
            .map(str::to_string)
    }

    fn owner_refusal(&self, resource: &BoundResource) -> Result<Option<Refusal>, DbError> {
        let binding = resource.binding(self.db, self.aliases, self.scope)?;
        Ok(self.hides(binding).then(|| resource.not_found()))
    }

    fn folder_is_foreign(&self, folder: &str) -> Result<bool, DbError> {
        if !Path::new(folder).is_absolute() && !folder.contains("..") {
            return Ok(false);
        }
        Ok(self
            .db
            .project_id_covering_path(folder)?
            .is_some_and(|project| !self.scope.allows(Some(&project), self.aliases)))
    }

    fn value_refusal(
        &self,
        key: &str,
        id: &str,
        exact_project: bool,
    ) -> Result<Option<Refusal>, DbError> {
        let owned = id.to_string();
        let resource = match OwnerKind::of_key(key) {
            Some(OwnerKind::Project) => {
                let refused = if exact_project {
                    !self.scope.allows(Some(id), self.aliases)
                } else {
                    self.hides(project_binding(self.db, self.aliases, self.scope, id)?)
                };
                return Ok(refused.then(|| BoundResource::Project(owned).not_found()));
            }
            Some(OwnerKind::NamedProject) => BoundResource::Project(owned),
            Some(OwnerKind::Session) => BoundResource::Session(owned),
            Some(OwnerKind::Bot) => BoundResource::Bot(owned),
            Some(OwnerKind::Room) => BoundResource::Room(owned),
            None if key == "members" => {
                let refused = !bot_in_scope(self.db, self.aliases, self.scope, id)?;
                return Ok(refused.then(|| Refusal::unknown_room_member(id)));
            }
            None if names_folder(key) => {
                let refused = self.folder_is_foreign(id)?;
                return Ok(refused.then(|| BoundResource::Project(owned).not_found()));
            }
            None => return Ok(None),
        };
        self.owner_refusal(&resource)
    }

    fn body_refusal(&self, body: &Value, exact_project: bool) -> Result<Option<Refusal>, DbError> {
        if let Value::Array(rows) = body {
            for row in rows {
                if let Some(refusal) = self.body_refusal(row, false)? {
                    return Ok(Some(refusal));
                }
            }
        }
        let Value::Object(fields) = body else {
            return Ok(None);
        };
        for (key, value) in fields {
            if matches!(key.as_str(), "quoteRefs" | "materialRef") || key.starts_with("coordinator")
            {
                continue;
            }
            let named = value
                .as_array()
                .map_or(std::slice::from_ref(value), Vec::as_slice)
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty());
            for id in named {
                if let Some(refusal) = self.value_refusal(key, id, exact_project)? {
                    return Ok(Some(refusal));
                }
            }
            if let Some(refusal) = self.body_refusal(value, key == "target")? {
                return Ok(Some(refusal));
            }
        }
        Ok(None)
    }
}

fn names_folder(key: &str) -> bool {
    let key = key.replace('_', "").to_ascii_lowercase();
    matches!(key.as_str(), "cwd" | "worktree" | "directory") || key.ends_with("path")
}

fn field_checked_by_handler(path: &str, body: &Value) -> Option<&'static str> {
    let merge = path
        .strip_prefix("/api/prs/")
        .is_some_and(|rest| rest.ends_with("/merge"));
    if merge && body["projectId"].is_string() {
        return Some("projectId");
    }
    (path == "/api/projects/order" && body["projectIds"].is_array()).then_some("projectIds")
}

fn handler_checks_named_owners(path: &str) -> bool {
    is_send_execute(&Method::POST, path)
        || ["/api/af", "/api/recall", "/api/qa", "/api/inbox"]
            .into_iter()
            .filter_map(|prefix| path.strip_prefix(prefix))
            .any(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn is_static_automation_write_route(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').skip(2).collect();
    matches!(
        (method, parts.as_slice()),
        (&Method::POST, ["automations", "events" | "import"])
            | (&Method::POST, ["automations", "import", "preview" | "link"])
            | (&Method::POST, ["automations", "triage", "report"])
    )
}

pub(crate) fn foreign_write_refusal(
    db: &DeskDb,
    scope: &RecallProjectScope,
    method: &Method,
    path: &str,
    query: Value,
    body: &[u8],
    starts_held: bool,
) -> Result<WriteCheck, DbError> {
    if handler_checks_named_owners(path) {
        return Ok(WriteCheck::Allowed);
    }
    let aliases = Registry::aliases(db)?;
    let writes = WriteScope {
        db,
        aliases: &aliases,
        scope,
        starts_held,
    };
    let mut body = serde_json::from_slice::<Value>(body).unwrap_or(Value::Null);
    if let Some(field) = field_checked_by_handler(path, &body)
        && let Some(fields) = body.as_object_mut()
    {
        fields.remove(field);
    }
    let mut check = WriteCheck::Allowed;
    let mut missing_path_refusal: Option<Refusal> = None;
    if let Some(named) = NamedItem::from_path(path) {
        check = match writes.named_binding(&named)? {
            Binding::Foreign => return Ok(WriteCheck::Refused(named.refusal)),
            Binding::Missing => {
                let refusal = named.refusal;
                if !is_static_automation_write_route(method, path) {
                    missing_path_refusal = Some(refusal.clone());
                }
                if !is_fixed_path_word(&named.id) {
                    WriteCheck::Missing(refusal)
                } else {
                    check
                }
            }
            _ => check,
        };
    }
    for named in NamedItem::from_body(path, &body) {
        let binding = writes.named_binding(&named)?;
        let may_be_new = named.item == Item::BotOwned(BotOwned::Watch);
        if binding == Binding::Foreign || (!may_be_new && writes.hides(binding)) {
            return Ok(WriteCheck::Refused(
                missing_path_refusal.unwrap_or(named.refusal),
            ));
        }
    }
    if let Some(refusal) = writes.shared_automation_refusal(path, &body)? {
        return Ok(WriteCheck::Refused(missing_path_refusal.unwrap_or(refusal)));
    }
    if let Some(refusal) = writes.shared_binding_refusal(path)? {
        return Ok(WriteCheck::Refused(missing_path_refusal.unwrap_or(refusal)));
    }
    for named in [&query, &body] {
        if let Some(refusal) = writes.body_refusal(named, true)? {
            if let Some(path_refusal) = missing_path_refusal {
                return Ok(WriteCheck::Refused(path_refusal));
            }
            return Ok(match writes.foreign_quoted_project(path, &body) {
                Some(project_id) => WriteCheck::QuotedCreate {
                    project_id,
                    refusal,
                },
                None => WriteCheck::Refused(refusal),
            });
        }
    }
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_paths_name_the_item_they_change() {
        for (path, expected) in [
            ("/api/automations/a1", Some((Item::Automation, "a1"))),
            ("/api/automations/a1/run", Some((Item::Automation, "a1"))),
            (
                "/api/automations/runs/r1/cancel",
                Some((Item::AutomationRun, "r1")),
            ),
            (
                "/api/automations/triage/i1/accept",
                Some((Item::Inbox, "i1")),
            ),
            (
                "/api/tool-approvals/t1/decision",
                Some((Item::ToolApproval, "t1")),
            ),
            (
                "/api/bots/approvals/p1/deny",
                Some((Item::BotOwned(BotOwned::Approval), "p1")),
            ),
            (
                "/api/bots/workflows/w1/cancel",
                Some((Item::BotOwned(BotOwned::WorkflowRun), "w1")),
            ),
            (
                "/api/bots/workflows/w1/handoffs/h1/complete",
                Some((Item::BotOwned(BotOwned::WorkflowRun), "w1")),
            ),
            (
                "/api/personal-connections/actions/x1/approve",
                Some((Item::BotOwned(BotOwned::PersonalAction), "x1")),
            ),
            ("/api/automations", None),
            ("/api/sessions/s1", None),
        ] {
            let named = NamedItem::from_path(path).map(|named| (named.item, named.id));
            let expected = expected.map(|(item, id)| (item, id.to_string()));
            assert_eq!(named, expected, "{path}");
        }
    }

    #[test]
    fn only_routes_with_their_own_owner_check_skip_the_body_check() {
        for (path, expected) in [
            ("/api/af/start", true),
            ("/api/recall/memories", true),
            ("/api/qa/requests", true),
            ("/api/inbox/ack", true),
            ("/api/connectors/slack-1/send-execute", true),
            ("/api/connectors/slack-1/send-request", false),
            ("/api/afterwards", false),
            ("/api/sessions", false),
            ("/api/projects/order", false),
        ] {
            assert_eq!(handler_checks_named_owners(path), expected, "{path}");
        }
    }

    #[test]
    fn folder_fields_are_told_apart_from_plain_text_fields() {
        for (key, expected) in [
            ("cwd", true),
            ("worktreePath", true),
            ("worktree_path", true),
            ("path", true),
            ("title", false),
            ("pathology", false),
        ] {
            assert_eq!(names_folder(key), expected, "{key}");
        }
    }

    #[test]
    fn named_binding_trims_padded_item_ids_before_scope_lookup() {
        let root = std::env::temp_dir().join(format!("af-named-trim-{}", uuid::Uuid::new_v4()));
        let dir_a = root.join("alpha");
        let dir_b = root.join("bravo");
        std::fs::create_dir_all(&dir_a).expect("mkdir alpha");
        std::fs::create_dir_all(&dir_b).expect("mkdir bravo");
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("in-memory db");
        db.create_project(&serde_json::json!({"id": "proj-alpha", "name": "Alpha", "path": dir_a}))
            .expect("create alpha");
        db.create_project(&serde_json::json!({"id": "proj-bravo", "name": "Bravo", "path": dir_b}))
            .expect("create bravo");
        for (bot, project) in [("bot-alpha", "proj-alpha"), ("bot-bravo", "proj-bravo")] {
            db.create_bot_with_actor(
                &serde_json::json!({
                    "botId": bot,
                    "slug": bot,
                    "displayName": bot,
                    "projectId": project
                }),
                "desktop_owner:local-human",
            )
            .expect("create bot");
        }
        db.with_conn(|conn| {
            for (approval_id, bot_id) in [
                ("approval-alpha", "bot-alpha"),
                ("approval-bravo", "bot-bravo"),
            ] {
                conn.execute(
                    "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
                     reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
                     VALUES (?1, ?2, 'run-1', 'act-1', 'write_external', 0, 1, \
                     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1, 'pending', 1, 9999999999999)",
                    [approval_id, bot_id],
                )?;
            }
            Ok(())
        })
        .expect("seed approvals");
        let aliases = Registry::aliases(&db).expect("aliases");
        let scope = RecallProjectScope::from_allowed(Some(vec!["proj-alpha".to_string()]));
        let writes = WriteScope {
            db: &db,
            aliases: &aliases,
            scope: &scope,
            starts_held: false,
        };
        for foreign in [
            "approval-bravo",
            "approval-bravo ",
            "approval-bravo%20",
            "%20approval-bravo%20",
        ] {
            let named = NamedItem::new(
                Item::BotOwned(BotOwned::Approval),
                foreign,
                "approval_not_found",
                format!("Approval {foreign} not found"),
            );
            assert_eq!(
                writes.named_binding(&named).expect("named binding"),
                Binding::Foreign,
                "{foreign}"
            );
        }
        for allowed in ["approval-alpha", "approval-alpha ", "approval-alpha%20"] {
            let named = NamedItem::new(
                Item::BotOwned(BotOwned::Approval),
                allowed,
                "approval_not_found",
                format!("Approval {allowed} not found"),
            );
            assert_eq!(
                writes.named_binding(&named).expect("named binding"),
                Binding::Visible,
                "{allowed}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
