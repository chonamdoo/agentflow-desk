use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const CAPABILITIES_SCHEMA: u32 = 1;
pub const CAPABILITY_UNAVAILABLE_CODE: &str = "capability_unavailable";

macro_rules! define_capability_ids {
    ($($variant:ident => $wire:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
        pub enum CapabilityId {
            $(#[serde(rename = $wire)] $variant,)*
        }

        impl CapabilityId {
            pub const ALL: &'static [CapabilityId] = &[$(CapabilityId::$variant,)*];

            pub const fn id(self) -> &'static str {
                match self {
                    $(CapabilityId::$variant => $wire,)*
                }
            }
        }
    };
}

define_capability_ids!(
    SessionsSideChat => "sessions.side_chat",
    SessionsReview => "sessions.review",
    SessionsHandoff => "sessions.handoff",
    SessionsPromote => "sessions.promote",
    SessionsCheckpoints => "sessions.checkpoints",
    SessionsDelete => "sessions.delete",
    WorkbenchBrowser => "workbench.browser",
    VoiceSpeech => "voice.speech",
    VoiceLocalStt => "voice.local_stt",
    VoiceSttExplicitEngine => "voice.stt_explicit_engine",
    StudiosBackupVerify => "studios.backup_verify",
    StudiosBotCommand => "studios.bot_command",
    BotsBrowser => "bots.browser",
    BotsComputerControl => "bots.computer_control",
    BotsWorkflowDefinitions => "bots.workflow_definitions",
    BotsTemplates => "bots.templates",
    BotsActionTickets => "bots.action_tickets",
    BotsBackupRestore => "bots.backup_restore",
    BotsLibraryIndex => "bots.library_index",
    BotsOnboarding => "bots.onboarding",
    MobileBiometric => "mobile.biometric",
    MobilePush => "mobile.push",
    ChannelsDelivery => "channels.delivery",
    ConnectorsRuntime => "connectors.runtime",
    GithubSync => "github.sync",
    GithubPrMerge => "github.pr_merge",
    FactorySetType => "factory.set_type",
    FactoryFollowUps => "factory.follow_ups",
    FactoryRegressionWatch => "factory.regression_watch",
    ImagesRemoteFetch => "images.remote_fetch",
    ImagesConnectionTest => "images.connection_test",
    AppSelfUpdate => "app.self_update",
    UpdatesServerDeployment => "updates.server_deployment",
    QaSummaryModel => "qa.summary_model",
    AutomationsImport => "automations.import",
    AutomationsStarter => "automations.starter",
    AutomationsTemplates => "automations.templates",
    AutomationsUpcoming => "automations.upcoming",
    AutomationsPowerGate => "automations.power_gate",
    AgentConfigDiff => "agent_config.diff",
    AgentConfigHooksSkillsWrite => "agent_config.hooks_skills_write",
    McpMarketplacePreview => "mcp_marketplace.preview",
    SetupClaudeSdk => "setup.claude_sdk",
    ProvidersHistory => "providers.history",
    McpMarketplaceInstallTest => "mcp_marketplace.install_test",
    QaHeadlessBrowser => "qa.headless_browser",
    QaMobileTooling => "qa.mobile_tooling",
    QaIosSimulatorInput => "qa.ios_simulator_input",
    QaIosSimulatorAdvanced => "qa.ios_simulator_advanced",
    OncallRepro => "oncall.repro",
    OncallReproMobileLease => "oncall.repro_mobile_lease",
    AfGcRun => "af.gc_run",
    AfIncidentPublish => "af.incident_publish",
    ProvidersAgyReadOnly => "providers.agy_read_only",
    BotsWorkflowHandoffSteps => "bots.workflow_handoff_steps",
    BotsWorkflowTriggersSkills => "bots.workflow_triggers_skills",
    BotsRoutineRunOnceOnWake => "bots.routine_run_once_on_wake",
    AutomationsExtendedGuards => "automations.extended_guards",
    AfStageModels => "af.stage_models",
    AfParallelReview => "af.parallel_review",
    AfEffortMax => "af.effort_max",
    SessionsPrFeedback => "sessions.pr_feedback",
    SettingsUtilityModel => "settings.utility_model",
    ChannelsWebhookBotWake => "channels.webhook_bot_wake",
    AfUnverifiedStartModels => "af.unverified_start_models",
    ProvidersCliUpdate => "providers.cli_update",
    ProvidersCliAutoUpdate => "providers.cli_auto_update",
    SessionsConversationQuote => "sessions.conversation_quote",
    SessionsApprovedRecall => "sessions.approved_recall",
    SessionsStarterIssues => "sessions.starter_issues",
    ProjectsMaterials => "projects.materials",
    ProjectsModes => "projects.modes",
    SessionsMaterialRefGuard => "sessions.material_ref_guard",
    BotsResultChecklists => "bots.result_checklists",
    LspManager => "lsp.manager",
    LspBridge => "lsp.bridge",
    ProvidersAnthropicMessages => "providers.anthropic_messages",
    ProvidersOpenaiResponses => "providers.openai_responses",
    ProvidersGoogleGenerateContent => "providers.google_generate_content",
    BotsMemoryRestoreReview => "bots.memory_restore_review",
    BotsProjectImprovement => "bots.project_improvement",
    BotsProjectImprovementHandoff => "bots.project_improvement_handoff",
    PersonalConnectorRead => "personal_assist.connector_read",
    PersonalWebRead => "personal_assist.web_read",
    PersonalWebHandoff => "personal_assist.web_handoff",
    PersonalDeviceQuery => "personal_assist.device_query",
    PersonalAssistAction => "personal_assist.action",
    PersonalAssistReplyStyle => "personal_assist.reply_style",
    ProvidersMultiAccountLogin => "providers.multi_account_login",
    SkillsSync => "skills.sync",
    SessionsPmWorkTasks => "sessions.pm_work_tasks",
    SessionsLimitResumePolicy => "sessions.limit_resume_policy",
    SessionsLimitResetNotify => "sessions.limit_reset_notify",
    SessionsSchedules => "sessions.schedules",
    SessionsAgents => "sessions.agents",
    SessionsCompletionChecks => "sessions.completion_checks",
    SessionsInlineReports => "sessions.inline_reports",
    SessionsResults => "sessions.results",
    SessionsHumanChecks => "sessions.human_checks",
    HostManagedCodingWorker => "host.managed_coding_worker",
    HostMobileQa => "host.mobile_qa",
    LiveSurface => "live.surface",
    LiveAndroid => "live.android",
    LiveIos => "live.ios",
    LiveChrome => "live.chrome",
    LiveRemoteControl => "live.remote_control",
    RemoteEncrypted => "remote.encrypted",
    NotificationsTurnCompletedCategory => "notifications.turn_completed_category",
    BotsWorkflowTrials => "bots.workflow_trials",
    BotsWorkflowTrialRepair => "bots.workflow_trial_repair",
    BotsWorkflowBoundedRepair => "bots.workflow_bounded_repair",
);

impl CapabilityId {
    pub const fn direct_api_runtime_id(self) -> Option<&'static str> {
        match self {
            Self::ProvidersAnthropicMessages => Some("anthropic-messages"),
            Self::ProvidersOpenaiResponses => Some("openai-responses"),
            Self::ProvidersGoogleGenerateContent => Some("google-generate-content"),
            _ => None,
        }
    }

    pub fn for_direct_api_runtime(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase().replace('_', "-");
        match key.as_str() {
            "anthropic-messages" => Some(Self::ProvidersAnthropicMessages),
            "openai-responses" => Some(Self::ProvidersOpenaiResponses),
            "google-generate-content" => Some(Self::ProvidersGoogleGenerateContent),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CapabilityUnavailableReason {
    NotBuilt,
    UnsupportedPlatform,
    MissingDependency,
    Disabled,
}

impl CapabilityUnavailableReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotBuilt => "not_built",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::MissingDependency => "missing_dependency",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CapabilityState {
    Available,
    Unavailable { reason: CapabilityUnavailableReason },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub schema: u32,
    pub items: BTreeMap<String, CapabilityState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub arch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub ssh_attach_enabled: Option<bool>,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::new(),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
pub struct CapabilityUnavailableErrorBody {
    #[cfg_attr(feature = "ts-gen", ts(type = "\"capability_unavailable\""))]
    pub code: String,
    pub message: String,
    pub capability: String,
    pub reason: CapabilityUnavailableReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
pub struct CapabilityUnavailableError {
    pub error: CapabilityUnavailableErrorBody,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_id_and_snapshot_roundtrip_json() {
        for &cap in CapabilityId::ALL {
            let encoded = serde_json::to_string(&cap).expect("encode id");
            assert_eq!(encoded, format!("\"{}\"", cap.id()));
            assert_eq!(
                serde_json::from_str::<CapabilityId>(&encoded).expect("decode id"),
                cap
            );
        }
        assert_eq!(
            serde_json::to_value(CapabilityState::Available).expect("available"),
            serde_json::json!({ "state": "available" })
        );
        let unavailable = CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::NotBuilt,
        };
        assert_eq!(
            serde_json::to_value(unavailable).expect("unavailable"),
            serde_json::json!({ "state": "unavailable", "reason": "not_built" })
        );
        let caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::ImagesRemoteFetch.id().to_string(),
                    CapabilityState::Available,
                ),
                (CapabilityId::GithubSync.id().to_string(), unavailable),
            ]),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        let encoded = serde_json::to_value(&caps).expect("encode caps");
        assert!(encoded.get("os").is_none());
        assert!(encoded.get("arch").is_none());
        assert!(encoded.get("sshAttachEnabled").is_none());
        assert_eq!(
            serde_json::from_value::<Capabilities>(encoded).expect("decode caps"),
            caps
        );
        let with_host = Capabilities {
            os: Some("macos".to_string()),
            arch: Some("aarch64".to_string()),
            ssh_attach_enabled: Some(true),
            ..caps
        };
        let host_encoded = serde_json::to_value(&with_host).expect("encode host caps");
        assert_eq!(host_encoded["os"], "macos");
        assert_eq!(host_encoded["arch"], "aarch64");
        assert_eq!(host_encoded["sshAttachEnabled"], true);
        assert_eq!(
            serde_json::from_value::<Capabilities>(host_encoded).expect("decode host caps"),
            with_host
        );
    }

    #[test]
    fn direct_api_runtime_ids_resolve_only_the_three_runtimes() {
        for (raw, expected) in [
            (
                "anthropic-messages",
                CapabilityId::ProvidersAnthropicMessages,
            ),
            (" OpenAI-Responses ", CapabilityId::ProvidersOpenaiResponses),
            (
                "google_generate_content",
                CapabilityId::ProvidersGoogleGenerateContent,
            ),
        ] {
            assert_eq!(CapabilityId::for_direct_api_runtime(raw), Some(expected));
            assert_eq!(
                expected
                    .direct_api_runtime_id()
                    .map(|id| id.replace('-', "_")),
                Some(raw.trim().to_ascii_lowercase().replace('-', "_"))
            );
        }
        for raw in ["claude", "gemini", "openai-compat", "anthropic", ""] {
            assert_eq!(CapabilityId::for_direct_api_runtime(raw), None, "{raw}");
        }
    }
}
