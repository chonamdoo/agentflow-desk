mod bots;
pub use bots::UNSHIP_TRIGGER as WORKFLOW_TRIAL_REPAIR_UNSHIP_TRIGGER;
mod channels;
mod github;
pub mod misc;
pub use misc::UNSHIP_TRIGGER as LSP_CAPABILITY_UNSHIP_TRIGGER;
pub use misc::lsp_bridge_state_for_turn;
mod mobile;
mod sessions;
mod studio;

pub use sessions::{
    APPROVED_RECALL_PREREQUISITES_VERIFIED, approved_recall_state_for_data_dir,
    conversation_quote_state, conversation_quote_state_for_data_dir, inline_reports_state,
    pm_work_tasks_enabled, pm_work_tasks_enabled_for_data_dir,
};

pub use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId as Capability,
    CapabilityState, CapabilityUnavailableReason as Reason,
};
use bytes::Bytes;
use http::Method;
use http_body_util::Full;
use hyper::Response;
#[cfg(any(test, feature = "test-support"))]
use serde_json::Value;

pub use crate::capability_status::reason_status;
use crate::routes_wave0::{ErrorBody, ErrorEnvelope, json_response_opts};

fn reason_message(reason: Reason) -> &'static str {
    match reason {
        Reason::NotBuilt => "This feature is not available in this build.",
        Reason::UnsupportedPlatform => "This feature is not supported on this platform.",
        Reason::MissingDependency => "A component this feature needs is not installed.",
        Reason::Disabled => "This feature is turned off.",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Available,
    Unavailable(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureSupport {
    Supported,
    Unsupported,
    MissingDependency,
    ProbeFailed,
}

impl FeatureSupport {
    pub(crate) fn to_capability_state(self) -> State {
        match self {
            Self::Supported => State::Available,
            Self::Unsupported => State::Unavailable(Reason::Disabled),
            Self::MissingDependency | Self::ProbeFailed => {
                State::Unavailable(Reason::MissingDependency)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AfCliCapabilitySummary {
    pub gc_run: FeatureSupport,
    pub stage_models: FeatureSupport,
    pub parallel_review: FeatureSupport,
    pub effort_max: FeatureSupport,
    pub managed_cost_observation: FeatureSupport,
}

impl AfCliCapabilitySummary {
    pub fn has_probe_failure(self) -> bool {
        [
            self.gc_run,
            self.stage_models,
            self.parallel_review,
            self.effort_max,
            self.managed_cost_observation,
        ]
        .into_iter()
        .any(|s| {
            matches!(
                s,
                FeatureSupport::MissingDependency | FeatureSupport::ProbeFailed
            )
        })
    }
}

pub fn af_cli_available(caps: Option<AfCliCapabilitySummary>) -> bool {
    caps.is_some_and(|summary| !summary.has_probe_failure())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
    GetPost,
    GetPatch,
    GetPut,
    Delete,
    Any,
}

impl Verb {
    fn accepts(self, method: &Method) -> bool {
        match self {
            Verb::Any => true,
            Verb::Delete => *method == Method::DELETE,
            Verb::Get => *method == Method::GET || *method == Method::HEAD,
            Verb::Post => *method == Method::POST,
            Verb::GetPost => {
                *method == Method::GET || *method == Method::HEAD || *method == Method::POST
            }
            Verb::GetPatch => {
                *method == Method::GET || *method == Method::HEAD || *method == Method::PATCH
            }
            Verb::GetPut => {
                *method == Method::GET || *method == Method::HEAD || *method == Method::PUT
            }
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

pub trait ComputerUseHelper {
    fn helper_installed(&self) -> bool;
}

pub trait QaBrowserProbe {
    fn has_browser_binary(&self) -> bool;
}

type PersonalConnectorProbe<'a> = (
    &'a af_desk_db::DeskDb,
    &'a af_desk_db::bot_workflows::personal::WorkflowServer,
);

#[derive(Debug, Clone, Copy, Default)]
pub struct DirectApiCapabilityProbe {
    pub anthropic_impl_ready: bool,
    pub openai_impl_ready: bool,
    pub google_impl_ready: bool,
    pub anthropic_pricing_ready: bool,
    pub openai_pricing_ready: bool,
    pub google_pricing_ready: bool,
    pub schema_ready: bool,
    pub boot_reconciled: bool,
    pub vault_accessible: bool,
    pub anthropic_approved: bool,
    pub openai_approved: bool,
    pub google_approved: bool,
}

#[derive(Clone, Copy, Default)]
pub struct ProbeCtx<'a> {
    data_dir: Option<&'a std::path::Path>,
    settings: Option<&'a serde_json::Value>,
    computer_use: Option<&'a (dyn ComputerUseHelper + Sync)>,
    qa_browser: Option<&'a (dyn QaBrowserProbe + Sync)>,
    live_browser_available: bool,
    live_ios_available: Option<bool>,
    live_android_available: Option<bool>,
    live_idb_available: Option<bool>,
    lsp_runtime_disabled: Option<bool>,
    personal_reply_style: Option<State>,
    personal_connector_read: Option<PersonalConnectorProbe<'a>>,
    db: Option<&'a af_desk_db::DeskDb>,
    personal_device_query: Option<State>,
    cli_auto_update: Option<State>,
    af_cli_capabilities: Option<AfCliCapabilitySummary>,
    completion_checks_override: Option<State>,
    human_checks_override: Option<State>,
    inline_reports_override: Option<State>,
    project_improvement_handoff_override: Option<State>,
    direct_api: Option<DirectApiCapabilityProbe>,
    ssh_attach_enabled: bool,
    af_available: bool,
    landlock_abi: Option<u32>,
}

impl<'a> ProbeCtx<'a> {
    pub fn new(computer_use: Option<&'a (dyn ComputerUseHelper + Sync)>) -> Self {
        Self {
            data_dir: None,
            settings: None,
            computer_use,
            qa_browser: None,
            live_browser_available: false,
            live_ios_available: None,
            live_android_available: None,
            live_idb_available: None,
            lsp_runtime_disabled: None,
            personal_reply_style: None,
            personal_connector_read: None,
            db: None,
            personal_device_query: None,
            cli_auto_update: None,
            af_cli_capabilities: None,
            completion_checks_override: None,
            human_checks_override: None,
            inline_reports_override: None,
            project_improvement_handoff_override: None,
            direct_api: None,
            ssh_attach_enabled: false,
            af_available: false,
            landlock_abi: None,
        }
    }

    pub fn with_ssh_attach_enabled(self, enabled: bool) -> Self {
        Self {
            ssh_attach_enabled: enabled,
            ..self
        }
    }

    pub(crate) fn ssh_attach_enabled(&self) -> bool {
        self.ssh_attach_enabled
    }

    pub fn with_af_available(self, available: bool) -> Self {
        Self {
            af_available: available,
            ..self
        }
    }

    pub fn with_landlock_abi(self, abi: Option<u32>) -> Self {
        Self {
            landlock_abi: abi,
            ..self
        }
    }

    pub fn with_direct_api(self, direct_api: DirectApiCapabilityProbe) -> Self {
        Self {
            direct_api: Some(direct_api),
            ..self
        }
    }

    pub(crate) fn direct_api_probe(&self) -> Option<DirectApiCapabilityProbe> {
        self.direct_api
    }

    pub fn with_data_dir(self, data_dir: Option<&'a std::path::Path>) -> Self {
        Self { data_dir, ..self }
    }

    pub fn with_settings(self, settings: &'a serde_json::Value) -> Self {
        Self {
            settings: Some(settings),
            ..self
        }
    }

    pub fn with_qa_browser(self, qa_browser: Option<&'a (dyn QaBrowserProbe + Sync)>) -> Self {
        Self { qa_browser, ..self }
    }

    pub fn with_live_browser_available(self, available: bool) -> Self {
        Self {
            live_browser_available: available,
            ..self
        }
    }

    pub fn with_live_ios_available(self, available: bool) -> Self {
        Self {
            live_ios_available: Some(available),
            ..self
        }
    }

    pub fn with_live_android_available(self, available: bool) -> Self {
        Self {
            live_android_available: Some(available),
            ..self
        }
    }

    pub fn with_live_idb_available(self, available: bool) -> Self {
        Self {
            live_idb_available: Some(available),
            ..self
        }
    }

    pub fn with_lsp_runtime_disabled(self, disabled: bool) -> Self {
        Self {
            lsp_runtime_disabled: Some(disabled),
            ..self
        }
    }

    pub fn with_personal_connector_read(self, enabled: Option<PersonalConnectorProbe<'a>>) -> Self {
        Self {
            personal_connector_read: enabled,
            ..self
        }
    }

    pub fn with_db(self, db: Option<&'a af_desk_db::DeskDb>) -> Self {
        Self { db, ..self }
    }

    pub(crate) fn db(&self) -> Option<&'a af_desk_db::DeskDb> {
        self.db
    }

    pub fn with_personal_device_query(self, state: State) -> Self {
        Self {
            personal_device_query: Some(state),
            ..self
        }
    }

    pub(crate) fn personal_device_query_state(&self) -> State {
        self.personal_device_query
            .unwrap_or(State::Unavailable(Reason::Disabled))
    }

    pub fn with_personal_reply_style(self, state: State) -> Self {
        Self {
            personal_reply_style: Some(state),
            ..self
        }
    }

    pub fn personal_reply_style_state(&self) -> State {
        self.personal_reply_style
            .unwrap_or(State::Unavailable(Reason::Disabled))
    }

    pub fn with_cli_auto_update(self, state: State) -> Self {
        Self {
            cli_auto_update: Some(state),
            ..self
        }
    }

    pub(crate) fn cli_auto_update_state(&self) -> State {
        self.cli_auto_update
            .unwrap_or(State::Unavailable(Reason::Disabled))
    }

    pub fn with_af_cli_capabilities(self, caps: Option<AfCliCapabilitySummary>) -> Self {
        Self {
            af_cli_capabilities: caps,
            ..self
        }
    }

    pub(crate) fn af_cli_capabilities(&self) -> Option<AfCliCapabilitySummary> {
        self.af_cli_capabilities
    }

    pub fn with_completion_checks_state(self, state: State) -> Self {
        Self {
            completion_checks_override: Some(state),
            ..self
        }
    }

    pub(crate) fn completion_checks_override(&self) -> Option<State> {
        self.completion_checks_override
    }

    pub fn with_human_checks_state(self, state: State) -> Self {
        Self {
            human_checks_override: Some(state),
            ..self
        }
    }

    pub(crate) fn human_checks_override(&self) -> Option<State> {
        self.human_checks_override
    }

    pub fn with_inline_reports_state(self, state: State) -> Self {
        Self {
            inline_reports_override: Some(state),
            ..self
        }
    }

    pub(crate) fn inline_reports_override(&self) -> Option<State> {
        self.inline_reports_override
    }

    pub fn with_project_improvement_handoff_state(self, state: State) -> Self {
        Self {
            project_improvement_handoff_override: Some(state),
            ..self
        }
    }

    pub(crate) fn project_improvement_handoff_override(&self) -> Option<State> {
        self.project_improvement_handoff_override
    }

    pub(crate) fn data_dir_path(&self) -> Option<&'a std::path::Path> {
        self.data_dir
    }

    pub(crate) fn settings_value(&self) -> Option<&'a serde_json::Value> {
        self.settings
    }

    fn computer_use_helper_installed(&self) -> bool {
        self.computer_use
            .is_some_and(|helper| helper.helper_installed())
    }
}

const fn route(verb: Verb, pattern: &'static str) -> Route {
    Route { verb, pattern }
}

fn available(_: &ProbeCtx<'_>) -> State {
    State::Available
}

fn disabled(_: &ProbeCtx<'_>) -> State {
    State::Unavailable(Reason::Disabled)
}

fn live_browser_available(probe: &ProbeCtx<'_>) -> State {
    if probe.live_browser_available {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn qa_headless_browser(probe: &ProbeCtx<'_>) -> State {
    if probe
        .qa_browser
        .is_some_and(QaBrowserProbe::has_browser_binary)
    {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn qa_mobile_tooling(_: &ProbeCtx<'_>) -> State {
    if crate::qa_tooling::device_tooling_present() {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn qa_ios_simulator_input(_: &ProbeCtx<'_>) -> State {
    if !cfg!(target_os = "macos") {
        return State::Unavailable(Reason::UnsupportedPlatform);
    }
    if crate::qa_tooling::ios_input_tooling_present() {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn oncall_repro(_: &ProbeCtx<'_>) -> State {
    if crate::oncall_repro_switch::is_oncall_repro_disabled() {
        State::Unavailable(Reason::Disabled)
    } else {
        State::Available
    }
}

fn automations_power_gate_for_os(is_macos: bool) -> State {
    if is_macos {
        State::Available
    } else {
        State::Unavailable(Reason::UnsupportedPlatform)
    }
}

fn automations_power_gate(_: &ProbeCtx<'_>) -> State {
    automations_power_gate_for_os(cfg!(target_os = "macos"))
}

pub const MIN_MANAGED_WORKER_LANDLOCK_ABI: u32 = 6;
#[cfg(target_os = "linux")]
const LANDLOCK_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(target_os = "linux")]
static LANDLOCK_ABI_CACHED: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
#[cfg(target_os = "linux")]
static LANDLOCK_PREWARM_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "linux")]
fn probe_linux_landlock_abi() -> Option<u32> {
    let python = if std::path::Path::new("/usr/bin/python3").is_file() {
        "/usr/bin/python3"
    } else {
        "python3"
    };
    let mut child = std::process::Command::new(python)
        .current_dir("/")
        .args([
            "-I",
            "-c",
            "import ctypes; lib = ctypes.CDLL(None); print(lib.syscall(444, 0, 0, 1))",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let (status, buf) =
        crate::qa_tooling::wait_child_output_with_timeout(&mut child, LANDLOCK_PROBE_TIMEOUT)?;
    if !status.success() {
        return None;
    }
    let abi = String::from_utf8(buf).ok()?.trim().parse::<i64>().ok()?;
    if abi > 0 {
        u32::try_from(abi).ok()
    } else {
        None
    }
}

pub fn cached_linux_landlock_abi() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        if let Some(&cached) = LANDLOCK_ABI_CACHED.get() {
            return cached;
        }
        if LANDLOCK_PREWARM_ACTIVE.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        *LANDLOCK_ABI_CACHED.get_or_init(probe_linux_landlock_abi)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn prewarm_host_capability_probes() {
    #[cfg(target_os = "linux")]
    {
        if LANDLOCK_ABI_CACHED.get().is_none()
            && LANDLOCK_PREWARM_ACTIVE
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                )
                .is_ok()
        {
            let value = probe_linux_landlock_abi();
            let _ = LANDLOCK_ABI_CACHED.set(value);
            LANDLOCK_PREWARM_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
        }
    }
    crate::qa_tooling::prewarm_host_mobile_qa_tooling();
    crate::qa_tooling::prewarm_live_surface_tooling();
}

fn host_managed_coding_worker_for(
    is_linux: bool,
    af_available: bool,
    landlock_abi: Option<u32>,
) -> State {
    if !is_linux {
        return State::Unavailable(Reason::UnsupportedPlatform);
    }
    if af_available && landlock_abi.is_some_and(|abi| abi >= MIN_MANAGED_WORKER_LANDLOCK_ABI) {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn host_managed_coding_worker(probe: &ProbeCtx<'_>) -> State {
    let landlock_abi = if cfg!(target_os = "linux") {
        probe.landlock_abi.or_else(cached_linux_landlock_abi)
    } else {
        None
    };
    host_managed_coding_worker_for(cfg!(target_os = "linux"), probe.af_available, landlock_abi)
}

fn host_mobile_qa_for_os(is_macos: bool, tooling_present: bool) -> State {
    if !is_macos {
        return State::Unavailable(Reason::UnsupportedPlatform);
    }
    if tooling_present {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn host_mobile_qa(_: &ProbeCtx<'_>) -> State {
    host_mobile_qa_for_os(
        cfg!(target_os = "macos"),
        crate::qa_tooling::host_mobile_qa_tooling_present(),
    )
}

fn live_chrome_state(probe: &ProbeCtx<'_>) -> State {
    if probe.live_browser_available {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn live_ios_state_for(is_macos: bool, simctl_present: bool) -> State {
    if !is_macos {
        return State::Unavailable(Reason::UnsupportedPlatform);
    }
    if simctl_present {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn live_ios_state(probe: &ProbeCtx<'_>) -> State {
    live_ios_state_for(
        cfg!(target_os = "macos"),
        probe
            .live_ios_available
            .unwrap_or_else(crate::qa_tooling::ios_simctl_tooling_present_cached),
    )
}

fn live_android_state(probe: &ProbeCtx<'_>) -> State {
    let available = probe
        .live_android_available
        .unwrap_or_else(crate::qa_tooling::android_adb_tooling_present);
    if available {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn live_surface_state(probe: &ProbeCtx<'_>) -> State {
    if live_chrome_state(probe) == State::Available
        || live_ios_state(probe) == State::Available
        || live_android_state(probe) == State::Available
    {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
    }
}

fn live_remote_control_state(probe: &ProbeCtx<'_>) -> State {
    let ios_input = live_ios_state(probe) == State::Available
        && probe
            .live_idb_available
            .unwrap_or_else(crate::qa_tooling::ios_live_input_tooling_present);
    if live_chrome_state(probe) == State::Available
        || live_android_state(probe) == State::Available
        || ios_input
    {
        State::Available
    } else {
        State::Unavailable(Reason::MissingDependency)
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
    unavailable_response_with_message(
        capability,
        reason,
        reason_message(reason),
        csp_host,
        skip_csp,
    )
}

pub fn unavailable_response_with_message(
    capability: Capability,
    reason: Reason,
    message: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_response_opts(
        reason_status(reason),
        &ErrorEnvelope {
            error: ErrorBody {
                code: CAPABILITY_UNAVAILABLE_CODE,
                message,
                capability: Some(capability.id()),
                reason: Some(reason.as_str()),
                bot_id: None,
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

pub fn capability_state(capability: Capability, probe: &ProbeCtx<'_>) -> State {
    rows()
        .find(|row| row.capability == capability)
        .map_or(State::Unavailable(Reason::Disabled), |row| {
            (row.state)(probe)
        })
}

pub fn direct_api_runtime_unavailable_with_probe(
    raw: &str,
    probe: &ProbeCtx<'_>,
) -> Option<(Capability, Reason)> {
    let capability = Capability::for_direct_api_runtime(raw)?;
    match capability_state(capability, probe) {
        State::Available => None,
        State::Unavailable(reason) => Some((capability, reason)),
    }
}

pub fn snapshot_capabilities(probe: &ProbeCtx<'_>) -> Capabilities {
    let items = rows()
        .map(|row| {
            let state = match (row.state)(probe) {
                State::Available => CapabilityState::Available,
                State::Unavailable(reason) => CapabilityState::Unavailable { reason },
            };
            (row.capability.id().to_string(), state)
        })
        .collect();
    Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items,
        os: Some(std::env::consts::OS.to_string()),
        arch: Some(std::env::consts::ARCH.to_string()),
        ssh_attach_enabled: Some(probe.ssh_attach_enabled()),
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn snapshot_value(probe: &ProbeCtx<'_>) -> Value {
    serde_json::to_value(snapshot_capabilities(probe)).unwrap_or(Value::Null)
}

pub fn path_matches(pattern: &str, path: &str) -> bool {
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
    use http::StatusCode;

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

    #[test]
    fn providers_cli_update_matches_only_get_head_and_post() {
        for provider in ["claude", "codex", "agy", "unknown-cap-probe"] {
            let path = format!("/api/providers/{provider}/update");
            for method in [Method::GET, Method::HEAD, Method::POST] {
                assert_eq!(
                    match_route(&method, &path).map(|row| row.capability),
                    Some(Capability::ProvidersCliUpdate),
                    "{method} {path}"
                );
                assert!(gate(&method, &path, &ProbeCtx::default(), None, true).is_none());
            }
            for method in [
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
                Method::OPTIONS,
                Method::TRACE,
                Method::CONNECT,
            ] {
                assert!(
                    match_route(&method, &path).is_none(),
                    "{method} {path} must not match any capability row"
                );
                assert!(gate(&method, &path, &ProbeCtx::default(), None, true).is_none());
            }
        }
    }

    #[test]
    fn get_patch_verb_accepts_exactly_get_head_patch() {
        assert!(Verb::GetPatch.accepts(&Method::GET));
        assert!(Verb::GetPatch.accepts(&Method::HEAD));
        assert!(Verb::GetPatch.accepts(&Method::PATCH));
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            assert!(!Verb::GetPatch.accepts(&method), "{method}");
        }
    }

    #[tokio::test]
    async fn server_wire_envelopes_decode_into_af_protocol_dtos() {
        use af_protocol::host_mode::{
            HostMode, HostModeChangedPayload, HostResumeResponse, HostStatusResponse,
        };
        use af_protocol::settings::{AfAttachBackoffSettings, ResponseStylePreset, UiLanguage};
        use http::Method;
        use http_body_util::BodyExt;
        use std::sync::Arc;
        use std::time::Instant;

        let resp = unavailable_response(Capability::GithubSync, Reason::NotBuilt, None, true);
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let err_dto: af_protocol::CapabilityUnavailableError =
            serde_json::from_slice(&raw).expect("decode CapabilityUnavailableError");
        assert_eq!(err_dto.error.code, CAPABILITY_UNAVAILABLE_CODE);
        assert_eq!(err_dto.error.capability, Capability::GithubSync.id());
        assert_eq!(err_dto.error.reason, Reason::NotBuilt);
        assert!(!err_dto.error.message.is_empty());

        let caps = snapshot_capabilities(&ProbeCtx::default());
        let val = snapshot_value(&ProbeCtx::default());
        let decoded: Capabilities = serde_json::from_value(val).expect("decode Capabilities");
        assert_eq!(decoded, caps);

        let host_state = crate::routes_wave0::HostRuntimeState::new(HostMode::BootHold);
        let resume_handler: crate::routes_wave0::ResumeHandler = Arc::new(|| {
            Box::pin(async {
                Ok(HostResumeResponse {
                    ok: true,
                    mode: HostMode::Normal,
                    restarting: true,
                })
            })
        });
        let ctx = crate::routes_wave0::Wave0Context {
            version: "0.0.0-test",
            started_at: Instant::now(),
            instance_id: "inst-wire-1",
            host_state: &host_state,
            headless_host: true,
            resume_handler: Some(&resume_handler),
            csp_host: None,
            skip_csp: true,
            proxy_only: false,
            has_upstream: false,
            host_resources: None,
        };
        let status_resp =
            crate::routes_wave0::try_handle_wave0(&Method::GET, "/api/host/status", &ctx)
                .await
                .expect("status response");
        let status_bytes = status_resp
            .into_body()
            .collect()
            .await
            .expect("status body")
            .to_bytes();
        let status_val: serde_json::Value =
            serde_json::from_slice(&status_bytes).expect("status json");
        assert!(status_val.get("hostResources").is_none());
        assert!(status_val.get("servers").is_none());
        let status_dto: HostStatusResponse =
            serde_json::from_slice(&status_bytes).expect("decode HostStatusResponse");
        assert_eq!(status_dto.mode, HostMode::BootHold);
        assert!(status_dto.headless_host && status_dto.can_resume);
        assert_eq!(status_dto.instance_id, "inst-wire-1");
        assert!(status_dto.host_resources.is_none());
        assert!(status_dto.servers.is_none());

        let resume_resp =
            crate::routes_wave0::try_handle_wave0(&Method::POST, "/api/host/resume", &ctx)
                .await
                .expect("resume response");
        let resume_bytes = resume_resp
            .into_body()
            .collect()
            .await
            .expect("resume body")
            .to_bytes();
        let resume_val: serde_json::Value =
            serde_json::from_slice(&resume_bytes).expect("resume json");
        assert_eq!(
            resume_val,
            serde_json::json!({"ok": true, "mode": "normal", "restarting": true})
        );
        let resume_dto: HostResumeResponse =
            serde_json::from_slice(&resume_bytes).expect("decode HostResumeResponse");
        assert!(resume_dto.ok && resume_dto.restarting && resume_dto.mode == HostMode::Normal);

        let changed = HostModeChangedPayload {
            mode: HostMode::Normal,
            instance_id: "inst-wire-1".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&changed).expect("serialize HostModeChangedPayload"),
            serde_json::json!({"mode": "normal", "instanceId": "inst-wire-1"})
        );

        let defaults = af_desk_db::settings::default_settings_json();
        let attach: AfAttachBackoffSettings =
            serde_json::from_value(defaults["af"]["attach"].clone()).expect("decode af.attach");
        assert_eq!(
            attach,
            af_desk_db::settings::read_af_attach_settings(&defaults)
        );
        let preset: ResponseStylePreset =
            serde_json::from_value(defaults["responseStyle"]["preset"].clone())
                .expect("decode responseStyle.preset");
        assert_eq!(preset, ResponseStylePreset::Default);
        let locale: UiLanguage =
            serde_json::from_value(defaults["locale"].clone()).expect("decode locale");
        assert_eq!(locale, UiLanguage::Ko);
    }

    #[test]
    fn automations_power_gate_probe_matches_platform_support() {
        assert_eq!(automations_power_gate_for_os(true), State::Available);
        assert_eq!(
            automations_power_gate_for_os(false),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            reason_status(Reason::UnsupportedPlatform),
            StatusCode::NOT_IMPLEMENTED
        );
        let expected = if cfg!(target_os = "macos") {
            State::Available
        } else {
            State::Unavailable(Reason::UnsupportedPlatform)
        };
        assert_eq!(automations_power_gate(&ProbeCtx::default()), expected);
    }

    #[test]
    fn host_execution_capabilities_and_meta_reflect_platform_and_ssh_attach() {
        assert_eq!(
            host_managed_coding_worker_for(true, true, Some(6)),
            State::Available
        );
        assert_eq!(
            host_managed_coding_worker_for(true, true, Some(7)),
            State::Available
        );
        assert_eq!(
            host_managed_coding_worker_for(true, true, Some(5)),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            host_managed_coding_worker_for(true, true, None),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            host_managed_coding_worker_for(true, false, Some(6)),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            host_managed_coding_worker_for(false, true, Some(6)),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            host_managed_coding_worker_for(false, false, None),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(host_mobile_qa_for_os(true, true), State::Available);
        assert_eq!(
            host_mobile_qa_for_os(true, false),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            host_mobile_qa_for_os(false, true),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        let default_caps = snapshot_capabilities(&ProbeCtx::default());
        assert_eq!(default_caps.os.as_deref(), Some(std::env::consts::OS));
        assert_eq!(default_caps.arch.as_deref(), Some(std::env::consts::ARCH));
        assert_eq!(default_caps.ssh_attach_enabled, Some(false));
        let ssh_caps = snapshot_capabilities(
            &ProbeCtx::default()
                .with_ssh_attach_enabled(true)
                .with_af_available(true)
                .with_landlock_abi(Some(6)),
        );
        assert_eq!(ssh_caps.ssh_attach_enabled, Some(true));
        let expected_worker = if cfg!(target_os = "linux") {
            CapabilityState::Available
        } else {
            CapabilityState::Unavailable {
                reason: Reason::UnsupportedPlatform,
            }
        };
        assert_eq!(
            ssh_caps
                .items
                .get(Capability::HostManagedCodingWorker.id())
                .copied(),
            Some(expected_worker)
        );
        assert!(ssh_caps.items.contains_key(Capability::HostMobileQa.id()));
    }

    #[test]
    fn live_surface_capabilities_reflect_real_dependencies_and_platform() {
        assert_eq!(
            live_ios_state_for(false, true),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            live_ios_state_for(true, false),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(live_ios_state_for(true, true), State::Available);

        let none_ctx = ProbeCtx::new(None)
            .with_live_browser_available(false)
            .with_live_ios_available(false)
            .with_live_android_available(false);
        assert_eq!(
            capability_state(Capability::LiveChrome, &none_ctx),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            capability_state(Capability::LiveAndroid, &none_ctx),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            capability_state(Capability::LiveSurface, &none_ctx),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            capability_state(Capability::LiveRemoteControl, &none_ctx),
            State::Unavailable(Reason::MissingDependency)
        );

        let chrome_ctx = none_ctx.with_live_browser_available(true);
        assert_eq!(
            capability_state(Capability::LiveChrome, &chrome_ctx),
            State::Available
        );
        assert_eq!(
            capability_state(Capability::LiveSurface, &chrome_ctx),
            State::Available
        );
        assert_eq!(
            capability_state(Capability::LiveRemoteControl, &chrome_ctx),
            State::Available
        );

        let android_ctx = none_ctx.with_live_android_available(true);
        assert_eq!(
            capability_state(Capability::LiveAndroid, &android_ctx),
            State::Available
        );
        assert_eq!(
            capability_state(Capability::LiveSurface, &android_ctx),
            State::Available
        );
        assert_eq!(
            capability_state(Capability::LiveRemoteControl, &android_ctx),
            State::Available
        );

        let ios_ctx = none_ctx
            .with_live_ios_available(true)
            .with_live_idb_available(false);
        let expected_ios = if cfg!(target_os = "macos") {
            State::Available
        } else {
            State::Unavailable(Reason::UnsupportedPlatform)
        };
        assert_eq!(
            capability_state(Capability::LiveIos, &ios_ctx),
            expected_ios
        );
        assert_eq!(
            capability_state(Capability::LiveSurface, &ios_ctx),
            if cfg!(target_os = "macos") {
                State::Available
            } else {
                State::Unavailable(Reason::MissingDependency)
            }
        );
        assert_eq!(
            capability_state(Capability::LiveRemoteControl, &ios_ctx),
            State::Unavailable(Reason::MissingDependency)
        );
        let ios_with_idb = ios_ctx.with_live_idb_available(true);
        assert_eq!(
            capability_state(Capability::LiveRemoteControl, &ios_with_idb),
            if cfg!(target_os = "macos") {
                State::Available
            } else {
                State::Unavailable(Reason::MissingDependency)
            }
        );
    }

    #[test]
    fn af_cli_available_rejects_none_and_probe_failures() {
        let supported = AfCliCapabilitySummary {
            gc_run: FeatureSupport::Supported,
            stage_models: FeatureSupport::Supported,
            parallel_review: FeatureSupport::Supported,
            effort_max: FeatureSupport::Supported,
            managed_cost_observation: FeatureSupport::Supported,
        };
        let unsupported = AfCliCapabilitySummary {
            gc_run: FeatureSupport::Unsupported,
            ..supported
        };
        let missing_dep = AfCliCapabilitySummary {
            stage_models: FeatureSupport::MissingDependency,
            ..supported
        };
        let probe_failed = AfCliCapabilitySummary {
            managed_cost_observation: FeatureSupport::ProbeFailed,
            ..supported
        };
        assert!(!af_cli_available(None));
        assert!(!af_cli_available(Some(missing_dep)));
        assert!(!af_cli_available(Some(probe_failed)));
        assert!(af_cli_available(Some(supported)));
        assert!(af_cli_available(Some(unsupported)));
    }

    #[tokio::test]
    async fn bots_workflow_handoff_steps_is_available_and_unrouted() {
        use http_body_util::BodyExt;

        let row = rows()
            .find(|r| r.capability == Capability::BotsWorkflowHandoffSteps)
            .expect("BotsWorkflowHandoffSteps row");
        assert!(row.routes.is_empty());
        assert_eq!(
            capability_state(Capability::BotsWorkflowHandoffSteps, &ProbeCtx::default()),
            State::Available
        );
        assert_eq!(
            match_route(&Method::POST, "/api/bots/b1/workflows/w1/run").map(|r| r.capability),
            Some(Capability::BotsWorkflowDefinitions)
        );
        assert_eq!(
            capability_state(Capability::BotsWorkflowDefinitions, &ProbeCtx::default()),
            State::Available
        );
        assert!(
            match_route(&Method::POST, "/api/bots/workflows/r1/handoffs/h1/complete").is_none()
        );
        let resp = unavailable_response(
            Capability::BotsWorkflowHandoffSteps,
            Reason::Disabled,
            None,
            true,
        );
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let err_dto: af_protocol::CapabilityUnavailableError =
            serde_json::from_slice(&raw).expect("decode CapabilityUnavailableError");
        assert_eq!(err_dto.error.code, CAPABILITY_UNAVAILABLE_CODE);
        assert_eq!(
            err_dto.error.capability,
            Capability::BotsWorkflowHandoffSteps.id()
        );
        assert_eq!(err_dto.error.reason, Reason::Disabled);
    }
}
