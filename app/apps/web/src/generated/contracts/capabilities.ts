export type Capabilities = { schema: number, items: { [key in string]: CapabilityState }, };

export type CapabilityId = "sessions.side_chat" | "sessions.review" | "sessions.handoff" | "sessions.promote" | "sessions.checkpoints" | "workbench.browser" | "voice.speech" | "voice.local_stt" | "studios.backup_verify" | "studios.bot_command" | "bots.browser" | "bots.computer_control" | "bots.workflow_definitions" | "bots.templates" | "bots.action_tickets" | "bots.backup_restore" | "bots.library_index" | "bots.onboarding" | "mobile.biometric" | "mobile.push" | "channels.delivery" | "connectors.runtime" | "github.sync" | "github.pr_merge" | "factory.set_type" | "factory.follow_ups" | "images.remote_fetch" | "images.connection_test" | "app.self_update" | "qa.summary_model" | "automations.import" | "automations.starter" | "automations.templates" | "automations.upcoming" | "automations.power_gate" | "agent_config.diff" | "mcp_marketplace.preview" | "setup.claude_sdk" | "providers.history" | "mcp_marketplace.install_test" | "qa.headless_browser" | "qa.mobile_tooling" | "qa.ios_simulator_input" | "oncall.repro" | "af.gc_run" | "providers.agy_read_only" | "bots.workflow_handoff_steps" | "bots.workflow_triggers_skills" | "bots.routine_run_once_on_wake" | "automations.extended_guards" | "af.stage_models" | "af.parallel_review" | "af.effort_max" | "sessions.pr_feedback" | "settings.utility_model" | "channels.webhook_bot_wake" | "af.unverified_start_models" | "providers.cli_update" | "sessions.conversation_quote" | "sessions.approved_recall" | "sessions.starter_issues" | "projects.materials" | "sessions.material_ref_guard" | "bots.result_checklists" | "lsp.manager" | "lsp.bridge";

export type CapabilityState = { "state": "available" } | { "state": "unavailable", reason: CapabilityUnavailableReason, };

export type CapabilityUnavailableError = { error: CapabilityUnavailableErrorBody, };

export type CapabilityUnavailableErrorBody = { code: "capability_unavailable", message: string, capability: string, reason: CapabilityUnavailableReason, };

export type CapabilityUnavailableReason = "not_built" | "unsupported_platform" | "missing_dependency" | "disabled";
