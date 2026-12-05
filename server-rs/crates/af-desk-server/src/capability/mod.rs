mod bots;
mod channels;
mod github;
mod misc;
mod mobile;
mod sessions;
mod studio;

use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::computer_use::ComputerUseManager;
use crate::qa_browser::QaBrowserManager;
use crate::routes_wave0::{ErrorBody, ErrorEnvelope, json_response_opts};

pub const CAPABILITIES_SCHEMA: u32 = 1;
pub const CAPABILITY_UNAVAILABLE_CODE: &str = "capability_unavailable";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    SessionsSideChat,
    SessionsReview,
    SessionsHandoff,
    SessionsPromote,
    SessionsCheckpoints,
    WorkbenchBrowser,
    VoiceSpeech,
    VoiceLocalStt,
    StudiosBackupVerify,
    StudiosBotCommand,
    BotsBrowser,
    BotsComputerControl,
    BotsWorkflowDefinitions,
    BotsTemplates,
    BotsActionTickets,
    BotsBackupRestore,
    BotsLibraryIndex,
    BotsOnboarding,
    MobileBiometric,
    MobilePush,
    ChannelsDelivery,
    ConnectorsRuntime,
    GithubSync,
    GithubPrMerge,
    FactorySetType,
    FactoryFollowUps,
    ImagesRemoteFetch,
    ImagesConnectionTest,
    AppSelfUpdate,
    QaSummaryModel,
    AutomationsImport,
    AutomationsStarter,
    AutomationsTemplates,
    AutomationsUpcoming,
    AutomationsPowerGate,
    AgentConfigDiff,
    McpMarketplacePreview,
    SetupClaudeSdk,
    ProvidersHistory,
    BotsWorkspaceScan,
    BotsMediaSlots,
    McpMarketplaceInstallTest,
    QaHeadlessBrowser,
    QaMobileTooling,
    QaIosSimulatorInput,
    OncallRepro,
    AfGcRun,
}

impl Capability {
    pub const ALL: &'static [Capability] = &[
        Capability::SessionsSideChat,
        Capability::SessionsReview,
        Capability::SessionsHandoff,
        Capability::SessionsPromote,
        Capability::SessionsCheckpoints,
        Capability::WorkbenchBrowser,
        Capability::VoiceSpeech,
        Capability::VoiceLocalStt,
        Capability::StudiosBackupVerify,
        Capability::StudiosBotCommand,
        Capability::BotsBrowser,
        Capability::BotsComputerControl,
        Capability::BotsWorkflowDefinitions,
        Capability::BotsTemplates,
        Capability::BotsActionTickets,
        Capability::BotsBackupRestore,
        Capability::BotsLibraryIndex,
        Capability::BotsOnboarding,
        Capability::MobileBiometric,
        Capability::MobilePush,
        Capability::ChannelsDelivery,
        Capability::ConnectorsRuntime,
        Capability::GithubSync,
        Capability::GithubPrMerge,
        Capability::FactorySetType,
        Capability::FactoryFollowUps,
        Capability::ImagesRemoteFetch,
        Capability::ImagesConnectionTest,
        Capability::AppSelfUpdate,
        Capability::QaSummaryModel,
        Capability::AutomationsImport,
        Capability::AutomationsStarter,
        Capability::AutomationsTemplates,
        Capability::AutomationsUpcoming,
        Capability::AutomationsPowerGate,
        Capability::AgentConfigDiff,
        Capability::McpMarketplacePreview,
        Capability::SetupClaudeSdk,
        Capability::ProvidersHistory,
        Capability::BotsWorkspaceScan,
        Capability::BotsMediaSlots,
        Capability::McpMarketplaceInstallTest,
        Capability::QaHeadlessBrowser,
        Capability::QaMobileTooling,
        Capability::QaIosSimulatorInput,
        Capability::OncallRepro,
        Capability::AfGcRun,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Capability::SessionsSideChat => "sessions.side_chat",
            Capability::SessionsReview => "sessions.review",
            Capability::SessionsHandoff => "sessions.handoff",
            Capability::SessionsPromote => "sessions.promote",
            Capability::SessionsCheckpoints => "sessions.checkpoints",
            Capability::WorkbenchBrowser => "workbench.browser",
            Capability::VoiceSpeech => "voice.speech",
            Capability::VoiceLocalStt => "voice.local_stt",
            Capability::StudiosBackupVerify => "studios.backup_verify",
            Capability::StudiosBotCommand => "studios.bot_command",
            Capability::BotsBrowser => "bots.browser",
            Capability::BotsComputerControl => "bots.computer_control",
            Capability::BotsWorkflowDefinitions => "bots.workflow_definitions",
            Capability::BotsTemplates => "bots.templates",
            Capability::BotsActionTickets => "bots.action_tickets",
            Capability::BotsBackupRestore => "bots.backup_restore",
            Capability::BotsLibraryIndex => "bots.library_index",
            Capability::BotsOnboarding => "bots.onboarding",
            Capability::MobileBiometric => "mobile.biometric",
            Capability::MobilePush => "mobile.push",
            Capability::ChannelsDelivery => "channels.delivery",
            Capability::ConnectorsRuntime => "connectors.runtime",
            Capability::GithubSync => "github.sync",
            Capability::GithubPrMerge => "github.pr_merge",
            Capability::FactorySetType => "factory.set_type",
            Capability::FactoryFollowUps => "factory.follow_ups",
            Capability::ImagesRemoteFetch => "images.remote_fetch",
            Capability::ImagesConnectionTest => "images.connection_test",
            Capability::AppSelfUpdate => "app.self_update",
            Capability::QaSummaryModel => "qa.summary_model",
            Capability::AutomationsImport => "automations.import",
            Capability::AutomationsStarter => "automations.starter",
            Capability::AutomationsTemplates => "automations.templates",
            Capability::AutomationsUpcoming => "automations.upcoming",
            Capability::AutomationsPowerGate => "automations.power_gate",
            Capability::AgentConfigDiff => "agent_config.diff",
            Capability::McpMarketplacePreview => "mcp_marketplace.preview",
            Capability::SetupClaudeSdk => "setup.claude_sdk",
            Capability::ProvidersHistory => "providers.history",
            Capability::BotsWorkspaceScan => "bots.workspace_scan",
            Capability::BotsMediaSlots => "bots.media_slots",
            Capability::McpMarketplaceInstallTest => "mcp_marketplace.install_test",
            Capability::QaHeadlessBrowser => "qa.headless_browser",
            Capability::QaMobileTooling => "qa.mobile_tooling",
            Capability::QaIosSimulatorInput => "qa.ios_simulator_input",
            Capability::OncallRepro => "oncall.repro",
            Capability::AfGcRun => "af.gc_run",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    NotBuilt,
    UnsupportedPlatform,
    MissingDependency,
    Disabled,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::NotBuilt => "not_built",
            Reason::UnsupportedPlatform => "unsupported_platform",
            Reason::MissingDependency => "missing_dependency",
            Reason::Disabled => "disabled",
        }
    }

    pub fn status(self) -> StatusCode {
        match self {
            Reason::NotBuilt | Reason::UnsupportedPlatform => StatusCode::NOT_IMPLEMENTED,
            Reason::MissingDependency | Reason::Disabled => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn message(self) -> &'static str {
        match self {
            Reason::NotBuilt => "This feature is not available in this build.",
            Reason::UnsupportedPlatform => "This feature is not supported on this platform.",
            Reason::MissingDependency => "A component this feature needs is not installed.",
            Reason::Disabled => "This feature is turned off.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Available,
    Unavailable(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
    Any,
}

impl Verb {
    fn accepts(self, method: &Method) -> bool {
        match self {
            Verb::Any => true,
            Verb::Get => *method == Method::GET || *method == Method::HEAD,
            Verb::Post => *method == Method::POST,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Route {
    pub verb: Verb,
    pub pattern: &'static str,
}

pub struct Row {
    pub capability: Capability,
    pub routes: &'static [Route],
    pub state: fn(&ProbeCtx<'_>) -> State,
}

#[derive(Clone, Copy, Default)]
pub struct ProbeCtx<'a> {
    computer_use: Option<&'a ComputerUseManager>,
    qa_browser: Option<&'a QaBrowserManager>,
}

impl<'a> ProbeCtx<'a> {
    pub fn new(computer_use: Option<&'a ComputerUseManager>) -> Self {
        Self {
            computer_use,
            qa_browser: None,
        }
    }

    pub(crate) fn with_qa_browser(self, qa_browser: Option<&'a QaBrowserManager>) -> Self {
        Self { qa_browser, ..self }
    }

    fn computer_use_helper_installed(&self) -> bool {
        self.computer_use
            .is_some_and(|manager| manager.helper_binary().is_some())
    }
}

const fn route(verb: Verb, pattern: &'static str) -> Route {
    Route { verb, pattern }
}

fn not_built(_: &ProbeCtx<'_>) -> State {
    State::Unavailable(Reason::NotBuilt)
}

fn disabled(_: &ProbeCtx<'_>) -> State {
    State::Unavailable(Reason::Disabled)
}

fn missing_dependency(_: &ProbeCtx<'_>) -> State {
    State::Unavailable(Reason::MissingDependency)
}

fn qa_headless_browser(probe: &ProbeCtx<'_>) -> State {
    if probe
        .qa_browser
        .is_some_and(QaBrowserManager::has_browser_binary)
    {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn qa_mobile_tooling(_: &ProbeCtx<'_>) -> State {
    if crate::qa_browser::mobile::device_tooling_present() {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn oncall_repro(_: &ProbeCtx<'_>) -> State {
    if crate::oncall_repro::is_oncall_repro_disabled() {
        State::Unavailable(Reason::Disabled)
    } else {
        State::Available
    }
}

fn computer_control(probe: &ProbeCtx<'_>) -> State {
    if !cfg!(target_os = "macos") {
        return State::Unavailable(Reason::UnsupportedPlatform);
    }
    if probe.computer_use_helper_installed() {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

pub fn rows() -> impl Iterator<Item = &'static Row> {
    sessions::ROWS
        .iter()
        .chain(studio::ROWS)
        .chain(bots::ROWS)
        .chain(mobile::ROWS)
        .chain(channels::ROWS)
        .chain(github::ROWS)
        .chain(misc::ROWS)
}

pub fn match_route(method: &Method, path: &str) -> Option<&'static Row> {
    rows().find(|row| {
        row.routes
            .iter()
            .any(|r| r.verb.accepts(method) && path_matches(r.pattern, path))
    })
}

pub fn unavailable_response(
    capability: Capability,
    reason: Reason,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    unavailable_response_with_message(capability, reason, reason.message(), csp_host, skip_csp)
}

pub fn unavailable_response_with_message(
    capability: Capability,
    reason: Reason,
    message: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_response_opts(
        reason.status(),
        &ErrorEnvelope {
            error: ErrorBody {
                code: CAPABILITY_UNAVAILABLE_CODE,
                message,
                capability: Some(capability.id()),
                reason: Some(reason.as_str()),
            },
        },
        csp_host,
        skip_csp,
    )
}

pub fn gate(
    method: &Method,
    path: &str,
    probe: &ProbeCtx<'_>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    let row = match_route(method, path)?;
    match (row.state)(probe) {
        State::Available => None,
        State::Unavailable(reason) => Some(unavailable_response(
            row.capability,
            reason,
            csp_host,
            skip_csp,
        )),
    }
}

pub fn snapshot_value(probe: &ProbeCtx<'_>) -> Value {
    let items: Map<String, Value> = rows()
        .map(|row| {
            let item = match (row.state)(probe) {
                State::Available => json!({ "state": "available" }),
                State::Unavailable(reason) => {
                    json!({ "state": "unavailable", "reason": reason.as_str() })
                }
            };
            (row.capability.id().to_string(), item)
        })
        .collect();
    json!({ "schema": CAPABILITIES_SCHEMA, "items": items })
}

fn path_matches(pattern: &str, path: &str) -> bool {
    segments_match(segments(pattern), segments(path))
}

fn segments(path: &str) -> Option<&str> {
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    let trimmed = trimmed.strip_suffix('/').unwrap_or(trimmed);
    (!trimmed.is_empty()).then_some(trimmed)
}

fn split_first(segments: Option<&str>) -> Option<(&str, Option<&str>)> {
    let joined = segments?;
    Some(match joined.split_once('/') {
        Some((head, rest)) => (head, Some(rest)),
        None => (joined, None),
    })
}

fn segments_match(pattern: Option<&str>, path: Option<&str>) -> bool {
    let Some((expected, pattern_rest)) = split_first(pattern) else {
        return path.is_none();
    };
    if expected == "**" {
        let mut remaining = path;
        loop {
            if segments_match(pattern_rest, remaining) {
                return true;
            }
            match split_first(remaining) {
                Some((_, rest)) => remaining = rest,
                None => return false,
            }
        }
    }
    let Some((actual, path_rest)) = split_first(path) else {
        return false;
    };
    segment_matches(expected, actual) && segments_match(pattern_rest, path_rest)
}

fn segment_matches(expected: &str, actual: &str) -> bool {
    match expected.strip_suffix('*') {
        Some(prefix) => actual.starts_with(prefix),
        None => expected == actual,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_matches_single_and_multi_segment_wildcards() {
        assert!(path_matches(
            "/api/sessions/*/review",
            "/api/sessions/s1/review"
        ));
        assert!(path_matches(
            "/api/sessions/*/review",
            "/api/sessions/s1/review/"
        ));
        assert!(path_matches(
            "/api/sessions/*/review",
            "/api/sessions//review"
        ));
        assert!(!path_matches(
            "/api/sessions/*/review",
            "/api/sessions/review"
        ));
        assert!(!path_matches(
            "/api/sessions/*/review",
            "/api/sessions/a/b/review"
        ));
        assert!(path_matches("/api/prs/**/merge", "/api/prs/o/r/7/merge"));
        assert!(path_matches("/api/prs/**/merge", "/api/prs/merge"));
        assert!(path_matches("/api/prs/**/merge", "/api/prs//merge"));
        assert!(path_matches("/api/prs/**", "/api/prs/"));
        assert!(path_matches("/api/bots/packs/**", "/api/bots/packs/x/y"));
        assert!(path_matches("/api/bots/packs/**", "/api/bots/packs"));
        assert!(path_matches("/api/webhooks*/**", "/api/webhooksx"));
        assert!(path_matches("/api/webhooks*/**", "/api/webhooks/a/b"));
        assert!(!path_matches("/api/webhooks*/**", "/api/webhook"));
        assert!(!path_matches(
            "/api/bots/*/workflows/*/**",
            "/api/bots/workflows/wf-1/handoffs/ho-1/complete"
        ));
        assert!(!path_matches(
            "/api/bots/*/workflows/*",
            "/api/bots/workflows/wf-1"
        ));
    }

    #[test]
    fn every_capability_has_exactly_one_row() {
        for cap in Capability::ALL {
            assert_eq!(
                rows().filter(|row| row.capability == *cap).count(),
                1,
                "{}",
                cap.id()
            );
        }
        assert_eq!(rows().count(), Capability::ALL.len());
    }

    #[test]
    fn no_route_pattern_belongs_to_two_rows() {
        let mut seen = std::collections::BTreeSet::new();
        for row in rows() {
            for r in row.routes {
                assert!(seen.insert(r.pattern), "{}", r.pattern);
            }
        }
    }
}
