use crate::agy_sandbox_support::{AgyPmSandboxSupport, AgyPmSandboxUnsupportedReason};

use super::{
    Capability, ProbeCtx, Reason, Row, State, Verb, automations_power_gate, available, disabled,
    host_managed_coding_worker, host_mobile_qa, live_android_state, live_chrome_state,
    live_ios_state, live_remote_control_state, live_surface_state, oncall_repro,
    qa_headless_browser, qa_ios_simulator_input, qa_mobile_tooling, route,
};

pub fn agy_pm_sandbox_capability_state_for(support: AgyPmSandboxSupport) -> State {
    match support {
        AgyPmSandboxSupport::Supported => State::Available,
        AgyPmSandboxSupport::Unsupported(
            AgyPmSandboxUnsupportedReason::OptInDisabled
            | AgyPmSandboxUnsupportedReason::ClassBDisabled,
        ) => State::Unavailable(Reason::Disabled),
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::UnsupportedPlatform) => {
            State::Unavailable(Reason::UnsupportedPlatform)
        }
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing) => {
            State::Unavailable(Reason::MissingDependency)
        }
    }
}

#[cfg(test)]
pub fn agy_pm_sandbox_capability_state() -> State {
    agy_pm_sandbox_capability_state_for(
        crate::agy_sandbox_support::agy_pm_sandbox_effective_support(),
    )
}

fn providers_agy_read_only(probe: &ProbeCtx<'_>) -> State {
    use crate::agy_sandbox_support::{
        agy_pm_sandbox_support_for_desk, agy_pm_sandbox_support_for_settings,
    };
    agy_pm_sandbox_capability_state_for(match probe.settings {
        Some(settings) => agy_pm_sandbox_support_for_settings(Some(settings)),
        None => agy_pm_sandbox_support_for_desk(probe.data_dir),
    })
}

pub(crate) const LSP_ENABLED_ENV: &str = "AFDESK_LSP_ENABLED";
pub(crate) const LSP_DIRECT_DOWNLOAD_ENV: &str = "AFDESK_LSP_DIRECT_DOWNLOAD";
pub const UNSHIP_TRIGGER: &str = "Remove lsp.manager and lsp.bridge capability gates when server-rs/crates/af-desk-server/src/lsp_manager/ is unshipped under ADR-0002 §2.3.";

fn parse_env_opt_in_flag(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("1")
}

pub fn is_lsp_off_flag() -> bool {
    parse_env_opt_in_flag(std::env::var("AFDESK_LSP_OFF").ok().as_deref())
}

fn is_lsp_env_disabled() -> bool {
    crate::mcp_schema_compat::is_class_b_off() || is_lsp_off_flag()
}

pub const MULTI_ACCOUNT_LOGIN_PREREQUISITES_VERIFIED: bool = true;

pub fn resolve_explicit_bool_setting(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
    pointer: &str,
) -> Option<bool> {
    if let Some(s) = settings {
        return s.pointer(pointer).and_then(serde_json::Value::as_bool);
    }
    let dir = data_dir?;
    match af_desk_db::settings::try_read_settings_json(dir) {
        Ok(s) => s.pointer(pointer).and_then(serde_json::Value::as_bool),
        Err(_) => Some(false),
    }
}

pub(crate) fn resolve_bool_setting_with_env_raw(
    explicit: Option<bool>,
    env_raw: Option<&str>,
) -> (bool, af_protocol::feature_discovery::FeatureSettingSource) {
    use af_protocol::feature_discovery::FeatureSettingSource;
    if let Some(val) = explicit {
        return (val, FeatureSettingSource::Settings);
    }
    if let Some(raw) = env_raw {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return (trimmed == "1", FeatureSettingSource::Environment);
        }
    }
    (false, FeatureSettingSource::Default)
}

pub(crate) fn resolve_bool_setting_with_env(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
    pointer: &str,
    env_var: &str,
) -> (bool, af_protocol::feature_discovery::FeatureSettingSource) {
    let explicit = resolve_explicit_bool_setting(data_dir, settings, pointer);
    let env_raw = std::env::var(env_var).ok();
    resolve_bool_setting_with_env_raw(explicit, env_raw.as_deref())
}

pub(crate) fn lsp_capability_state_for(
    opt_in: bool,
    disabled: bool,
    policy_disabled: bool,
) -> State {
    if !opt_in || disabled || policy_disabled {
        return State::Unavailable(Reason::Disabled);
    }
    State::Available
}

pub fn lsp_opt_in_enabled(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
) -> bool {
    resolve_bool_setting_with_env(data_dir, settings, "/lsp/enabled", LSP_ENABLED_ENV).0
}

pub(crate) fn lsp_bridge_opt_in_enabled(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
    manager_opt_in: bool,
) -> bool {
    match resolve_explicit_bool_setting(data_dir, settings, "/lsp/bridgeEnabled") {
        Some(false) => false,
        Some(true) | None => manager_opt_in,
    }
}

pub fn lsp_direct_download_status(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
    runtime_disabled: bool,
    policy_disabled: bool,
) -> af_protocol::feature_discovery::FeatureSettingStatus {
    use af_protocol::feature_discovery::{FeatureSettingReason, FeatureSettingStatus};
    let (requested, source) = resolve_bool_setting_with_env(
        data_dir,
        settings,
        "/lsp/directDownload",
        LSP_DIRECT_DOWNLOAD_ENV,
    );
    if crate::mcp_schema_compat::is_class_b_off() {
        return FeatureSettingStatus {
            requested,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::ClassBOff),
        };
    }
    if is_lsp_off_flag() {
        return FeatureSettingStatus {
            requested,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::LspOff),
        };
    }
    if runtime_disabled || policy_disabled || !lsp_opt_in_enabled(data_dir, settings) {
        return FeatureSettingStatus {
            requested,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::Disabled),
        };
    }
    if !requested {
        return FeatureSettingStatus {
            requested: false,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::Disabled),
        };
    }
    FeatureSettingStatus {
        requested: true,
        effective: true,
        source,
        reason: None,
    }
}

pub(crate) const CLAUDE_LIVE_PREFLIGHT_ENV: &str = "AFDESK_CLAUDE_LIVE_PREFLIGHT";

pub fn claude_force_live_preflight_status(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
) -> af_protocol::feature_discovery::FeatureSettingStatus {
    let (requested, source) = resolve_bool_setting_with_env(
        data_dir,
        settings,
        "/providers/claudeForceLivePreflight",
        CLAUDE_LIVE_PREFLIGHT_ENV,
    );
    af_protocol::feature_discovery::FeatureSettingStatus {
        requested,
        effective: requested,
        source,
        reason: None,
    }
}

pub fn lsp_bridge_state_for_turn(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
    runtime_disabled: bool,
) -> State {
    let manager_opt_in = lsp_opt_in_enabled(data_dir, settings);
    let bridge_opt_in = lsp_bridge_opt_in_enabled(data_dir, settings, manager_opt_in);
    lsp_capability_state_for(bridge_opt_in, runtime_disabled, false)
}

fn lsp_manager_state(probe: &ProbeCtx<'_>) -> State {
    let opt_in = lsp_opt_in_enabled(probe.data_dir, probe.settings);
    let runtime_disabled = probe
        .lsp_runtime_disabled
        .unwrap_or_else(is_lsp_env_disabled);
    lsp_capability_state_for(opt_in, runtime_disabled, false)
}

fn lsp_bridge_state(probe: &ProbeCtx<'_>) -> State {
    let runtime_disabled = probe
        .lsp_runtime_disabled
        .unwrap_or_else(is_lsp_env_disabled);
    lsp_bridge_state_for_turn(probe.data_dir, probe.settings, runtime_disabled)
}

const REGRESSION_WATCH_BUILT: State = State::Unavailable(Reason::Disabled);

pub fn regression_watch_state_for(built: State, disabled: bool) -> State {
    if disabled {
        State::Unavailable(Reason::Disabled)
    } else {
        built
    }
}

pub fn regression_watch_state() -> State {
    regression_watch_state_for(
        REGRESSION_WATCH_BUILT,
        crate::mcp_schema_compat::is_class_b_off(),
    )
}

fn factory_regression_watch(_probe: &ProbeCtx<'_>) -> State {
    regression_watch_state()
}

pub(crate) const AF_INCIDENT_PUBLISH_STATE: State = State::Unavailable(Reason::Disabled);

fn af_incident_publish_state(_probe: &ProbeCtx<'_>) -> State {
    AF_INCIDENT_PUBLISH_STATE
}

fn updates_server_deployment(_probe: &ProbeCtx<'_>) -> State {
    if crate::server_deployment::deployment_root().is_some() {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::FactorySetType,
        routes: &[route(Verb::Post, "/api/projects/*/factory/set-type")],
        state: available,
    },
    Row {
        capability: Capability::FactoryFollowUps,
        routes: &[
            route(Verb::Post, "/api/projects/*/factory/items/*/follow-ups/**"),
            route(
                Verb::Post,
                "/api/projects/*/factory/items/*/spot-check/file-issue",
            ),
        ],
        state: available,
    },
    Row {
        capability: Capability::FactoryRegressionWatch,
        routes: &[],
        state: factory_regression_watch,
    },
    Row {
        capability: Capability::ImagesRemoteFetch,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::ImagesConnectionTest,
        routes: &[route(Verb::Post, "/api/images/test")],
        state: available,
    },
    Row {
        capability: Capability::AppSelfUpdate,
        routes: &[
            route(Verb::Post, "/api/updates/install"),
            route(Verb::Post, "/api/updates/restart"),
            route(Verb::Post, "/api/updates/rollback"),
        ],
        state: disabled,
    },
    Row {
        capability: Capability::UpdatesServerDeployment,
        routes: &[route(Verb::Get, "/api/updates/deployment")],
        state: updates_server_deployment,
    },
    Row {
        capability: Capability::QaSummaryModel,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::AutomationsImport,
        routes: &[
            route(Verb::Post, "/api/automations/import"),
            route(Verb::Post, "/api/automations/import/preview"),
            route(Verb::Post, "/api/automations/import/link"),
            route(Verb::Post, "/api/automations/reload"),
        ],
        state: available,
    },
    Row {
        capability: Capability::AutomationsStarter,
        routes: &[route(Verb::Post, "/api/projects/*/automations/starter")],
        state: available,
    },
    Row {
        capability: Capability::AutomationsTemplates,
        routes: &[route(Verb::Get, "/api/automations/templates")],
        state: available,
    },
    Row {
        capability: Capability::AutomationsUpcoming,
        routes: &[route(Verb::Get, "/api/automations/upcoming")],
        state: available,
    },
    Row {
        capability: Capability::AutomationsPowerGate,
        routes: &[route(Verb::Get, "/api/automations/power-gate")],
        state: automations_power_gate,
    },
    Row {
        capability: Capability::AgentConfigDiff,
        routes: &[route(Verb::Get, "/api/agent-config/diff")],
        state: available,
    },
    Row {
        capability: Capability::AgentConfigHooksSkillsWrite,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::McpMarketplacePreview,
        routes: &[
            route(Verb::Post, "/api/mcp-marketplace/preview"),
            route(Verb::Post, "/api/mcp-marketplace/preview-test"),
        ],
        state: available,
    },
    Row {
        capability: Capability::McpMarketplaceInstallTest,
        routes: &[route(Verb::Post, "/api/mcp-marketplace/installs/**/test")],
        state: available,
    },
    Row {
        capability: Capability::SetupClaudeSdk,
        routes: &[
            route(Verb::Get, "/api/setup/claude-sdk"),
            route(Verb::Post, "/api/setup/claude-sdk/install"),
        ],
        state: available,
    },
    Row {
        capability: Capability::ProvidersHistory,
        routes: &[
            route(Verb::Get, "/api/providers/*/history"),
            route(Verb::Post, "/api/providers/*/history/hide"),
        ],
        state: available,
    },
    Row {
        capability: Capability::ProvidersCliUpdate,
        routes: &[route(Verb::GetPost, "/api/providers/*/update")],
        state: available,
    },
    Row {
        capability: Capability::ProvidersCliAutoUpdate,
        routes: &[],
        state: providers_cli_auto_update_state,
    },
    Row {
        capability: Capability::QaHeadlessBrowser,
        routes: &[],
        state: qa_headless_browser,
    },
    Row {
        capability: Capability::QaMobileTooling,
        routes: &[],
        state: qa_mobile_tooling,
    },
    Row {
        capability: Capability::QaIosSimulatorInput,
        routes: &[],
        state: qa_ios_simulator_input,
    },
    Row {
        capability: Capability::QaIosSimulatorAdvanced,
        routes: &[],
        state: |_| State::Unavailable(Reason::UnsupportedPlatform),
    },
    Row {
        capability: Capability::OncallRepro,
        routes: &[route(Verb::Any, "/api/oncall/**")],
        state: oncall_repro,
    },
    Row {
        capability: Capability::OncallReproMobileLease,
        routes: &[],
        state: oncall_repro,
    },
    Row {
        capability: Capability::AfGcRun,
        routes: &[route(Verb::Post, "/api/af/gc")],
        state: af_gc_run_state,
    },
    Row {
        capability: Capability::AfIncidentPublish,
        routes: &[],
        state: af_incident_publish_state,
    },
    Row {
        capability: Capability::ProvidersAgyReadOnly,
        routes: &[],
        state: providers_agy_read_only,
    },
    Row {
        capability: Capability::AutomationsExtendedGuards,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::AfStageModels,
        routes: &[],
        state: af_stage_models_state,
    },
    Row {
        capability: Capability::AfParallelReview,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::AfEffortMax,
        routes: &[],
        state: af_effort_max_state,
    },
    Row {
        capability: Capability::SettingsUtilityModel,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::AfUnverifiedStartModels,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::LspManager,
        routes: &[
            route(Verb::Post, "/api/lsp/query"),
            route(Verb::Post, "/api/lsp/document/verify"),
            route(Verb::Post, "/api/lsp/swarm-advisory"),
            route(Verb::Post, "/api/lsp/rediscover"),
            route(Verb::Post, "/api/lsp/install/preview"),
            route(Verb::Post, "/api/lsp/install/action"),
            route(Verb::Post, "/api/lsp/install/approve"),
            route(Verb::Post, "/api/lsp/install/cancel"),
        ],
        state: lsp_manager_state,
    },
    Row {
        capability: Capability::LspBridge,
        routes: &[],
        state: lsp_bridge_state,
    },
    Row {
        capability: Capability::ProvidersAnthropicMessages,
        routes: &[],
        state: anthropic_messages_state,
    },
    Row {
        capability: Capability::ProvidersOpenaiResponses,
        routes: &[],
        state: openai_responses_state,
    },
    Row {
        capability: Capability::ProvidersGoogleGenerateContent,
        routes: &[],
        state: google_generate_content_state,
    },
    Row {
        capability: Capability::PersonalAssistReplyStyle,
        routes: &[route(Verb::Any, "/api/personal-assist/**")],
        state: personal_reply_style_state,
    },
    Row {
        capability: Capability::ProvidersMultiAccountLogin,
        routes: &[],
        state: providers_multi_account_login_state,
    },
    Row {
        capability: Capability::SkillsSync,
        routes: &[],
        #[cfg(feature = "skills-sync")]
        state: available,
        #[cfg(not(feature = "skills-sync"))]
        state: disabled,
    },
    Row {
        capability: Capability::HostManagedCodingWorker,
        routes: &[],
        state: host_managed_coding_worker,
    },
    Row {
        capability: Capability::HostMobileQa,
        routes: &[],
        state: host_mobile_qa,
    },
    Row {
        capability: Capability::LiveSurface,
        routes: &[],
        state: live_surface_state,
    },
    Row {
        capability: Capability::LiveAndroid,
        routes: &[],
        state: live_android_state,
    },
    Row {
        capability: Capability::LiveIos,
        routes: &[],
        state: live_ios_state,
    },
    Row {
        capability: Capability::LiveChrome,
        routes: &[],
        state: live_chrome_state,
    },
    Row {
        capability: Capability::LiveRemoteControl,
        routes: &[],
        state: live_remote_control_state,
    },
    Row {
        capability: Capability::RemoteEncrypted,
        routes: &[],
        state: disabled,
    },
];

fn direct_api_state(
    probe: &ProbeCtx<'_>,
    impl_ready: bool,
    pricing_ready: bool,
    approved: bool,
) -> State {
    let Some(data) = probe.direct_api_probe() else {
        return State::Unavailable(Reason::Disabled);
    };
    if !approved || !impl_ready || !pricing_ready {
        return State::Unavailable(Reason::Disabled);
    }
    if !data.schema_ready || !data.boot_reconciled || !data.vault_accessible {
        return State::Unavailable(Reason::MissingDependency);
    }
    State::Available
}

fn anthropic_messages_state(probe: &ProbeCtx<'_>) -> State {
    let Some(data) = probe.direct_api_probe() else {
        return State::Unavailable(Reason::Disabled);
    };
    direct_api_state(
        probe,
        data.anthropic_impl_ready,
        data.anthropic_pricing_ready,
        data.anthropic_approved,
    )
}

fn openai_responses_state(probe: &ProbeCtx<'_>) -> State {
    let Some(data) = probe.direct_api_probe() else {
        return State::Unavailable(Reason::Disabled);
    };
    direct_api_state(
        probe,
        data.openai_impl_ready,
        data.openai_pricing_ready,
        data.openai_approved,
    )
}

fn google_generate_content_state(probe: &ProbeCtx<'_>) -> State {
    let Some(data) = probe.direct_api_probe() else {
        return State::Unavailable(Reason::Disabled);
    };
    direct_api_state(
        probe,
        data.google_impl_ready,
        data.google_pricing_ready,
        data.google_approved,
    )
}

pub fn personal_reply_style_state(probe: &ProbeCtx<'_>) -> State {
    probe.personal_reply_style_state()
}

pub(crate) fn resolve_multi_account_login_with(
    explicit: Option<bool>,
    env_raw: Option<&str>,
    prerequisites_verified: bool,
) -> bool {
    if !prerequisites_verified {
        return false;
    }
    match explicit {
        Some(val) => val,
        None => env_raw.is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE")),
    }
}

pub fn is_multi_account_login_available(
    settings: Option<&serde_json::Value>,
    data_dir: Option<&std::path::Path>,
) -> bool {
    let explicit =
        resolve_explicit_bool_setting(data_dir, settings, "/providers/multiAccountLogin");
    let env_raw = std::env::var("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE").ok();
    resolve_multi_account_login_with(
        explicit,
        env_raw.as_deref(),
        MULTI_ACCOUNT_LOGIN_PREREQUISITES_VERIFIED,
    )
}

fn providers_multi_account_login_state(probe: &ProbeCtx<'_>) -> State {
    if is_multi_account_login_available(probe.settings, probe.data_dir) {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

fn providers_cli_auto_update_state(probe: &ProbeCtx<'_>) -> State {
    probe.cli_auto_update_state()
}

fn af_gc_run_state(probe: &ProbeCtx<'_>) -> State {
    match probe.af_cli_capabilities() {
        Some(caps) if caps.gc_run.to_capability_state() == State::Available => State::Available,
        _ => State::Unavailable(Reason::MissingDependency),
    }
}

fn af_stage_models_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .af_cli_capabilities()
        .map_or(State::Unavailable(Reason::Disabled), |caps| {
            caps.stage_models.to_capability_state()
        })
}

fn af_effort_max_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .af_cli_capabilities()
        .map_or(State::Unavailable(Reason::Disabled), |caps| {
            caps.effort_max.to_capability_state()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_pm_sandbox_capability_state_maps_all_support_variants() {
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Supported),
            State::Available
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::OptInDisabled
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::ClassBDisabled
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::UnsupportedPlatform
            )),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::SandboxExecMissing
            )),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state(),
            agy_pm_sandbox_capability_state_for(
                crate::agy_sandbox_support::agy_pm_sandbox_effective_support()
            )
        );
    }

    #[test]
    fn providers_agy_read_only_stays_fail_closed_without_opt_in_and_under_class_b_off() {
        use crate::agy_sandbox_support::agy_pm_sandbox_effective_support_with;

        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                None,
                AgyPmSandboxSupport::Supported
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("0"),
                AgyPmSandboxSupport::Supported
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Supported
            )),
            State::Available
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Unsupported(
                    AgyPmSandboxUnsupportedReason::UnsupportedPlatform
                )
            )),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing)
            )),
            State::Unavailable(Reason::MissingDependency)
        );
    }

    #[test]
    fn lsp_capabilities_default_disabled_and_respect_class_b_off_and_opt_in() {
        assert!(!UNSHIP_TRIGGER.is_empty());
        assert_eq!(
            lsp_capability_state_for(false, false, false),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_capability_state_for(true, true, false),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_capability_state_for(true, false, true),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_capability_state_for(true, false, false),
            State::Available
        );
    }

    #[test]
    fn lsp_bridge_inherits_manager_and_disables_independently() {
        let manager_on_bridge_absent = serde_json::json!({ "lsp": { "enabled": true } });
        assert!(lsp_bridge_opt_in_enabled(
            None,
            Some(&manager_on_bridge_absent),
            true
        ));
        assert_eq!(
            lsp_bridge_state_for_turn(None, Some(&manager_on_bridge_absent), false),
            State::Available
        );

        let manager_on_bridge_off =
            serde_json::json!({ "lsp": { "enabled": true, "bridgeEnabled": false } });
        assert!(!lsp_bridge_opt_in_enabled(
            None,
            Some(&manager_on_bridge_off),
            true
        ));
        assert_eq!(
            lsp_bridge_state_for_turn(None, Some(&manager_on_bridge_off), false),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_manager_state(&ProbeCtx::new(None).with_settings(&manager_on_bridge_off)),
            State::Available
        );

        let manager_off_bridge_on =
            serde_json::json!({ "lsp": { "enabled": false, "bridgeEnabled": true } });
        assert!(!lsp_bridge_opt_in_enabled(
            None,
            Some(&manager_off_bridge_on),
            false
        ));
        assert_eq!(
            lsp_bridge_state_for_turn(None, Some(&manager_off_bridge_on), false),
            State::Unavailable(Reason::Disabled)
        );
    }

    #[test]
    fn explicit_false_settings_override_without_env_fallthrough() {
        use af_protocol::feature_discovery::{FeatureSettingReason, FeatureSettingSource};
        let multi_off = serde_json::json!({ "providers": { "multiAccountLogin": false } });
        let multi_on = serde_json::json!({ "providers": { "multiAccountLogin": true } });
        assert!(!is_multi_account_login_available(Some(&multi_off), None));
        assert!(is_multi_account_login_available(Some(&multi_on), None));

        assert_eq!(
            crate::agy_sandbox_support::agy_pm_sandbox_support_for_opt_in_with(
                Some(false),
                Some("1"),
            ),
            AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled)
        );
        assert!(!resolve_multi_account_login_with(
            Some(false),
            Some("1"),
            true
        ));
        assert!(!resolve_multi_account_login_with(
            Some(true),
            Some("1"),
            false
        ));
        assert!(resolve_multi_account_login_with(None, Some("1"), true));
        assert!(!resolve_multi_account_login_with(None, Some("1"), false));
        assert_eq!(
            resolve_bool_setting_with_env_raw(Some(false), Some("1")),
            (false, FeatureSettingSource::Settings)
        );

        let corrupt_root =
            std::env::temp_dir().join(format!("af-corrupt-settings-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&corrupt_root).expect("mkdir");
        std::fs::write(corrupt_root.join("settings.json"), b"{invalid json").expect("write");
        assert_eq!(
            resolve_explicit_bool_setting(Some(&corrupt_root), None, "/lsp/enabled"),
            Some(false)
        );
        assert_eq!(
            resolve_bool_setting_with_env_raw(
                resolve_explicit_bool_setting(Some(&corrupt_root), None, "/lsp/enabled"),
                Some("1")
            ),
            (false, FeatureSettingSource::Settings)
        );
        let _ = std::fs::remove_dir_all(&corrupt_root);

        let dl_on_mgr_off =
            serde_json::json!({ "lsp": { "enabled": false, "directDownload": true } });
        let st_mgr_off = lsp_direct_download_status(None, Some(&dl_on_mgr_off), false, false);
        assert!(st_mgr_off.requested);
        assert!(!st_mgr_off.effective);
        assert_eq!(st_mgr_off.source, FeatureSettingSource::Settings);
        assert_eq!(st_mgr_off.reason, Some(FeatureSettingReason::Disabled));

        let dl_on_mgr_on =
            serde_json::json!({ "lsp": { "enabled": true, "directDownload": true } });
        let st_on = lsp_direct_download_status(None, Some(&dl_on_mgr_on), false, false);
        assert!(st_on.requested);
        assert!(st_on.effective);
        assert_eq!(st_on.source, FeatureSettingSource::Settings);
        assert_eq!(st_on.reason, None);
    }
}
