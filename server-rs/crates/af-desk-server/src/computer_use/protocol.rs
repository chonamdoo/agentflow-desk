use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const HELPER_BUNDLE_ID: &str = "com.agentflow.desk.computer-use";

pub const SUPPORTED_COMPUTER_METHODS: [&str; 12] = [
    "ping",
    "permissions_status",
    "list_apps",
    "list_windows",
    "get_app_state",
    "click",
    "set_value",
    "type_text",
    "press_key",
    "scroll",
    "activate_app",
    "launch_app",
];

pub fn is_supported_computer_method(method: &str) -> bool {
    SUPPORTED_COMPUTER_METHODS.contains(&method)
}

pub fn is_read_computer_method(method: &str) -> bool {
    matches!(
        method,
        "ping" | "permissions_status" | "list_apps" | "list_windows" | "get_app_state"
    )
}

pub fn extract_bundle_id(params: &Value) -> Option<&str> {
    params
        .get("bundleId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperAuthRequest {
    pub auth: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperRpcError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperAuthResponse {
    pub ok: bool,
    #[serde(default)]
    pub ready: Option<bool>,
    #[serde(default)]
    pub error: Option<HelperRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperRpcRequest {
    pub id: String,
    pub method: String,
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperRpcResponse {
    pub id: String,
    pub ok: bool,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<HelperRpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HelperPermissionsStatus {
    pub accessibility: bool,
    pub screen_recording: bool,
    pub session_locked: bool,
    pub platform: String,
    #[serde(default)]
    pub signing: Option<HelperSigning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperSigning {
    Adhoc,
    DeveloperId,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AxNodeSnapshot {
    pub ref_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub redacted: bool,
    #[serde(default)]
    pub depth: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveComputerSessionDto {
    pub bot_id: String,
    pub takeover_state: String,
    pub arbiter_owner: String,
    pub active_app: Option<String>,
    pub last_action_summary: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionProbeState {
    Granted,
    Denied,
    #[default]
    Unverifiable,
}

impl PermissionProbeState {
    pub const fn from_probe(granted: bool) -> Self {
        if granted { Self::Granted } else { Self::Denied }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerStatusResponse {
    pub platform: String,
    pub helper_available: bool,
    pub helper_path: Option<String>,
    pub accessibility_granted: bool,
    pub screen_recording_granted: bool,
    #[serde(default)]
    pub permissions_verified: bool,
    #[serde(default)]
    pub accessibility_state: PermissionProbeState,
    #[serde(default)]
    pub screen_recording_state: PermissionProbeState,
    pub session_locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<HelperSigning>,
    pub active_sessions: Vec<ActiveComputerSessionDto>,
    pub estop_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPane {
    Accessibility,
    ScreenRecording,
}

impl PermissionPane {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accessibility => "accessibility",
            Self::ScreenRecording => "screen_recording",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenPermissionsRequest {
    pub pane: PermissionPane,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenPermissionsResponse {
    pub ok: bool,
    pub pane: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionResetScope {
    Accessibility,
    ScreenRecording,
    #[default]
    All,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResetPermissionsRequest {
    #[serde(default)]
    pub scope: Option<PermissionResetScope>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResetPermissionsResponse {
    pub ok: bool,
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputerActionRequest {
    pub method: String,
    #[serde(default = "default_params_object")]
    pub params: Value,
    #[serde(default)]
    pub approval_id: Option<String>,
}

fn default_params_object() -> Value {
    Value::Object(serde_json::Map::new())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerActionResponse {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree_diff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untrusted: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TakeoverMode {
    UserTakeover,
    ReleaseToBot,
    Stop,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComputerTakeoverRequest {
    pub mode: TakeoverMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerTakeoverResponse {
    pub bot_id: String,
    pub takeover_state: String,
    pub arbiter_owner: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ComputerStopResponse {
    pub bot_id: String,
    pub stopped: bool,
    pub takeover_state: String,
    pub arbiter_owner: String,
}
