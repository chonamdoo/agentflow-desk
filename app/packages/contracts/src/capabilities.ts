import { z } from "zod";

export const CAPABILITIES_SCHEMA = 1;
export const CAPABILITY_UNAVAILABLE_CODE = "capability_unavailable";

export const CapabilityId = z.enum([
  "sessions.side_chat",
  "sessions.review",
  "sessions.handoff",
  "sessions.promote",
  "sessions.checkpoints",
  "sessions.delete",
  "workbench.browser",
  "voice.speech",
  "voice.local_stt",
  "voice.stt_explicit_engine",
  "studios.backup_verify",
  "studios.bot_command",
  "bots.browser",
  "bots.computer_control",
  "bots.workflow_definitions",
  "bots.templates",
  "bots.action_tickets",
  "bots.backup_restore",
  "bots.library_index",
  "bots.onboarding",
  "mobile.biometric",
  "mobile.push",
  "channels.delivery",
  "connectors.runtime",
  "github.sync",
  "github.pr_merge",
  "factory.set_type",
  "factory.follow_ups",
  "factory.regression_watch",
  "images.remote_fetch",
  "images.connection_test",
  "app.self_update",
  "updates.server_deployment",
  "qa.summary_model",
  "automations.import",
  "automations.starter",
  "automations.templates",
  "automations.upcoming",
  "automations.power_gate",
  "agent_config.diff",
  "agent_config.hooks_skills_write",
  "mcp_marketplace.preview",
  "setup.claude_sdk",
  "providers.history",
  "mcp_marketplace.install_test",
  "qa.headless_browser",
  "qa.mobile_tooling",
  "qa.ios_simulator_input",
  "qa.ios_simulator_advanced",
  "oncall.repro",
  "oncall.repro_mobile_lease",
  "af.gc_run",
  "af.incident_publish",
  "providers.agy_read_only",
  "bots.workflow_handoff_steps",
  "bots.workflow_triggers_skills",
  "bots.routine_run_once_on_wake",
  "automations.extended_guards",
  "af.stage_models",
  "af.parallel_review",
  "af.effort_max",
  "sessions.pr_feedback",
  "settings.utility_model",
  "channels.webhook_bot_wake",
  "af.unverified_start_models",
  "providers.cli_update",
  "providers.cli_auto_update",
  "sessions.conversation_quote",
  "sessions.approved_recall",
  "sessions.starter_issues",
  "projects.materials",
  "projects.modes",
  "sessions.material_ref_guard",
  "bots.result_checklists",
  "lsp.manager",
  "lsp.bridge",
  "providers.anthropic_messages",
  "providers.openai_responses",
  "providers.google_generate_content",
  "bots.memory_restore_review",
  "bots.project_improvement",
  "bots.project_improvement_handoff",
  "personal_assist.connector_read",
  "personal_assist.web_read",
  "personal_assist.web_handoff",
  "personal_assist.device_query",
  "personal_assist.action",
  "personal_assist.reply_style",
  "providers.multi_account_login",
  "skills.sync",
  "sessions.pm_work_tasks",
  "sessions.limit_resume_policy",
  "sessions.limit_reset_notify",
  "sessions.schedules",
  "sessions.agents",
  "sessions.completion_checks",
  "sessions.inline_reports",
  "sessions.results",
  "sessions.human_checks",
  "sessions.limit_resume_policy",
  "sessions.limit_reset_notify",
  "host.managed_coding_worker",
  "host.mobile_qa",
  "live.surface",
  "live.android",
  "live.ios",
  "live.chrome",
  "live.remote_control",
  "remote.encrypted",
  "notifications.turn_completed_category",
  "bots.workflow_trials",
  "bots.workflow_trial_repair",
  "bots.workflow_bounded_repair",
]);
export type CapabilityId = z.infer<typeof CapabilityId>;

export const CapabilityUnavailableReason = z.enum([
  "not_built",
  "unsupported_platform",
  "missing_dependency",
  "disabled",
]);
export type CapabilityUnavailableReason = z.infer<typeof CapabilityUnavailableReason>;

export const CapabilityState = z.discriminatedUnion("state", [
  z.object({ state: z.literal("available") }),
  z.object({ state: z.literal("unavailable"), reason: CapabilityUnavailableReason }),
]);
export type CapabilityState = z.infer<typeof CapabilityState>;

const UNKNOWN_CAPABILITY: CapabilityState = { state: "unavailable", reason: "not_built" };

export const Capabilities = z.object({
  schema: z.int().positive(),
  items: z.record(z.string(), CapabilityState.catch(UNKNOWN_CAPABILITY)),
  os: z.string().optional(),
  arch: z.string().optional(),
  sshAttachEnabled: z.boolean().optional(),
});
export type Capabilities = z.infer<typeof Capabilities>;

export const CapabilityUnavailableError = z.object({
  error: z.object({
    code: z.literal(CAPABILITY_UNAVAILABLE_CODE),
    message: z.string(),
    capability: z.string(),
    reason: CapabilityUnavailableReason,
  }),
});
export type CapabilityUnavailableError = z.infer<typeof CapabilityUnavailableError>;

export function capabilityState(
  capabilities: Capabilities | undefined,
  id: CapabilityId,
): CapabilityState {
  if (capabilities?.schema !== CAPABILITIES_SCHEMA) return UNKNOWN_CAPABILITY;
  return capabilities.items[id] ?? UNKNOWN_CAPABILITY;
}
