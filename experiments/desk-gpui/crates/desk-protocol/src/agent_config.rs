use std::collections::BTreeMap;

use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn validate_segment(raw: &str, label: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('\0')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
    {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a valid non-empty path segment"
        )));
    }
    Ok(trimmed.to_string())
}

/// Generic `{ ok, id, message }` acknowledgement returned by channel and config handlers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelOkResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub backup_path: Option<String>,
}

/// Paired or pending channel entry compatible with both `server-rs` in-memory entries and full records.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPairingRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub pairing_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub sender_id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub provenance: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub scopes: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub requested_scopes: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub allowed_projects: Vec<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<String>,
    #[serde(default)]
    pub payload: Option<Value>,
}

impl ChannelPairingRecord {
    pub fn effective_id(&self) -> &str {
        if !self.id.is_empty() {
            &self.id
        } else {
            self.pairing_id.as_deref().unwrap_or("")
        }
    }

    pub fn effective_provider(&self) -> String {
        self.provider
            .clone()
            .or_else(|| {
                self.payload
                    .as_ref()
                    .and_then(|v| v.get("provider"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "unknown".to_string())
    }

    pub fn effective_sender_id(&self) -> String {
        self.sender_id
            .clone()
            .or_else(|| {
                self.payload
                    .as_ref()
                    .and_then(|v| v.get("senderId"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default()
    }

    pub fn effective_display_name(&self) -> String {
        self.display_name
            .clone()
            .or_else(|| {
                self.payload
                    .as_ref()
                    .and_then(|v| v.get("displayName"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let sender = self.effective_sender_id();
                if sender.is_empty() {
                    self.effective_id().to_string()
                } else {
                    sender
                }
            })
    }

    pub fn effective_scopes(&self) -> Vec<String> {
        if !self.scopes.is_empty() {
            return self.scopes.clone();
        }
        if !self.requested_scopes.is_empty() {
            return self.requested_scopes.clone();
        }
        self.payload
            .as_ref()
            .and_then(|v| v.get("requestedScopes").or_else(|| v.get("scopes")))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn effective_allowed_projects(&self) -> Vec<String> {
        if !self.allowed_projects.is_empty() {
            return self.allowed_projects.clone();
        }
        self.payload
            .as_ref()
            .and_then(|v| v.get("allowedProjects"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn is_pending(&self) -> bool {
        matches!(self.status.as_deref(), Some("pending")) || self.pairing_id.is_some()
    }

    pub fn is_revoked(&self) -> bool {
        self.revoked_at.is_some() || matches!(self.status.as_deref(), Some("revoked"))
    }
}

/// Response from `GET /api/channels/pairings`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPairingsResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub pairings: Vec<ChannelPairingRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pending: Vec<ChannelPairingRecord>,
}

/// Request payload for `POST /api/channels/pairings/request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestChannelPairingBody {
    pub provider: String,
    pub sender_id: String,
    pub display_name: String,
    pub requested_scopes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub allowed_projects: Vec<String>,
}

/// Response from `POST /api/channels/pairings/request`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestChannelPairingResponse {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub payload: Option<Value>,
    #[serde(default)]
    pub confirmation_code: Option<String>,
    #[serde(default)]
    pub pending: Option<ChannelPairingRecord>,
}

/// Request payload for `POST /api/channels/pairings/confirm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmChannelPairingBody {
    pub id: String,
    pub pairing_id: String,
    pub confirmation_code: String,
    pub confirmed_human: bool,
}

/// Response from `POST /api/channels/pairings/confirm`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmChannelPairingResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub record: Option<ChannelPairingRecord>,
    #[serde(default)]
    pub payload: Option<Value>,
}

/// Request payload for `POST /api/channels/inbound/email/preview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboundEmailPreviewRequest {
    pub message_id: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub body_text: String,
}

/// Response from `POST /api/channels/inbound/email/preview`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboundEmailPreviewResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub approval_allowed: bool,
    #[serde(default)]
    pub preview: Option<Value>,
    #[serde(default)]
    pub trigger: Option<Value>,
}

/// ActionTicket record returned by `GET /api/channels/tickets` or `POST /api/channels/tickets`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelActionTicket {
    #[serde(default)]
    pub action_id: String,
    #[serde(default)]
    pub record_id: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub run: String,
    #[serde(default)]
    pub action_key: String,
    #[serde(default)]
    pub op: String,
    #[serde(default)]
    pub choice_index: Option<u32>,
    #[serde(default)]
    pub choice_key: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub consumed_at: Option<String>,
}

/// Request payload for `POST /api/channels/tickets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChannelTicketRequest {
    pub record_id: String,
    pub provider: String,
    pub channel_id: String,
    pub project: String,
    pub run: String,
    pub action_key: String,
    pub op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_index: Option<u32>,
}

/// Response from `GET /api/channels/tickets` and `POST /api/channels/tickets`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelTicketsResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tickets: Vec<ChannelActionTicket>,
    #[serde(default)]
    pub ticket: Option<ChannelActionTicket>,
}

/// Response from `POST /api/bots/tickets/biometric-challenge`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BiometricChallengeResponse {
    #[serde(default)]
    pub challenge: String,
    #[serde(default)]
    pub expires_in_seconds: u64,
}

/// Response from `POST /api/bots/tickets/issue` and `POST /api/bots/tickets/dispatch`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTicketActionResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default)]
    pub ticket: Option<Value>,
}

/// Response from `GET /api/channels/ingress` and `GET /api/channels/status`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelIngressResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub channels: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub email_approval_enabled: bool,
    #[serde(default)]
    pub webhook_ingress: Option<Value>,
    #[serde(default)]
    pub inbound_email: Option<Value>,
}

/// Request payload for `POST /api/channels/inbound/test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboundTestRequest {
    pub provider: String,
    pub sender_id: String,
    pub channel_id: String,
    pub text: String,
}

/// Response from `POST /api/channels/inbound/test`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboundTestResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tickets: Vec<ChannelActionTicket>,
    #[serde(default)]
    pub tagged_message: Option<Value>,
    #[serde(default)]
    pub parsed_command: Option<Value>,
    #[serde(default)]
    pub sender_paired: Option<bool>,
    #[serde(default)]
    pub would_allow: Option<bool>,
}

/// Native agent configuration file descriptor from `GET /api/agent-config/files`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigFileDescriptor {
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub absolute_path: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default)]
    pub on_demand: Option<bool>,
    #[serde(default)]
    pub is_default: Option<bool>,
}

impl AgentConfigFileDescriptor {
    pub fn is_primary(&self) -> bool {
        matches!(self.role.as_deref(), Some("primary"))
            || self.root.eq_ignore_ascii_case("agentflow")
            || self.path.eq_ignore_ascii_case("INSTRUCTIONS.md")
    }

    pub fn is_legacy(&self) -> bool {
        matches!(self.role.as_deref(), Some("legacy"))
            || (!self.is_primary()
                && (self.path.eq_ignore_ascii_case("CLAUDE.md")
                    || self.path.eq_ignore_ascii_case("AGENTS.md")
                    || self.path.eq_ignore_ascii_case("GEMINI.md")))
    }

    pub fn resolved_provider(&self) -> &str {
        self.provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("all")
    }

    pub fn resolved_scope(&self) -> &str {
        if let Some(s) = self.scope.as_deref().filter(|s| !s.is_empty()) {
            return s;
        }
        if self.project_id.is_some() || self.root == "project" {
            "project"
        } else {
            "user"
        }
    }

    pub fn resolved_kind(&self) -> &str {
        if let Some(k) = self.kind.as_deref().filter(|s| !s.is_empty()) {
            return k;
        }
        if self.is_primary() {
            "instructions"
        } else if self.path.contains("skills") {
            "skill"
        } else if self.path.contains("agents") && !self.path.eq_ignore_ascii_case("AGENTS.md") {
            "subagent"
        } else {
            "memory"
        }
    }

    pub fn display_title(&self) -> &str {
        self.name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.path)
    }
}

/// Response from `GET /api/agent-config/files`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigFilesResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub files: Vec<AgentConfigFileDescriptor>,
    #[serde(default)]
    pub auto_memory_dir: Option<String>,
}

/// Response from `GET /api/agent-config/file`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigFileContent {
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub exists: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_default: bool,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub sha256: String,
}

/// Request payload for `PUT`/`POST /api/agent-config/file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteAgentConfigFileRequest {
    pub root: String,
    pub path: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
}

/// Response from `PUT`/`POST /api/agent-config/file`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteAgentConfigFileResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub backup_path: Option<String>,
}

/// Normalized MCP server entry extracted from either `server-rs` map or array payloads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpServerItem {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub raw: Value,
}

/// Response from `GET`/`PUT /api/agent-config/mcp`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigMcpResponse {
    #[serde(default)]
    pub servers: Value,
}

impl AgentConfigMcpResponse {
    /// Extracts normalized server rows whether `servers` is a JSON object map or an array.
    pub fn normalized_servers(&self) -> Vec<AgentMcpServerItem> {
        match &self.servers {
            Value::Object(map) => map
                .iter()
                .map(|(name, spec)| mcp_item_from_spec(name, spec))
                .collect(),
            Value::Array(arr) => arr
                .iter()
                .map(|entry| {
                    let name = entry
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("unnamed");
                    let spec = entry.get("spec").unwrap_or(entry);
                    let mut item = mcp_item_from_spec(name, spec);
                    if let Some(p) = entry.get("provider").and_then(Value::as_str) {
                        item.provider = p.to_string();
                    }
                    if let Some(s) = entry.get("scope").and_then(Value::as_str) {
                        item.scope = s.to_string();
                    }
                    if let Some(f) = entry.get("file").and_then(Value::as_str) {
                        item.file = f.to_string();
                    }
                    item
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Returns a mutable JSON map representation suitable for `PUT /api/agent-config/mcp`.
    pub fn as_server_map(&self) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        match &self.servers {
            Value::Object(map) => {
                for (k, v) in map {
                    out.insert(k.clone(), v.clone());
                }
            }
            Value::Array(arr) => {
                for entry in arr {
                    if let Some(name) = entry.get("name").and_then(Value::as_str) {
                        let spec = entry.get("spec").cloned().unwrap_or_else(|| entry.clone());
                        out.insert(name.to_string(), spec);
                    }
                }
            }
            _ => {}
        }
        out
    }
}

fn mcp_item_from_spec(name: &str, spec: &Value) -> AgentMcpServerItem {
    let command = spec
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let url = spec
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let transport = spec
        .get("type")
        .or_else(|| spec.get("transport"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            if !url.is_empty() {
                "http".to_string()
            } else {
                "stdio".to_string()
            }
        });
    let args = spec
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let enabled = spec.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    AgentMcpServerItem {
        name: name.to_string(),
        provider: spec
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("agentflow")
            .to_string(),
        scope: spec
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("user")
            .to_string(),
        transport,
        command,
        args,
        url,
        enabled,
        file: spec
            .get("file")
            .and_then(Value::as_str)
            .unwrap_or("agent-config-mcp.json")
            .to_string(),
        raw: spec.clone(),
    }
}

fn deserialize_loaded_hooks_vec<'de, D>(deserializer: D) -> Result<Vec<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    match Option::<Value>::deserialize(deserializer)? {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items),
        Some(Value::Object(map)) => Ok(map
            .get("hooks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()),
        Some(_) => Ok(Vec::new()),
    }
}

/// Response from `GET /api/sessions/{id}/agent-config/loaded`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSessionAgentConfig {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub mcp_servers: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub files: Vec<Value>,
    #[serde(default, deserialize_with = "deserialize_loaded_hooks_vec")]
    pub hooks: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub skills: Vec<Value>,
}

/// Hook entry descriptor returned by `GET /api/agent-config/hooks`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHookItem {
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub matcher: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub handler: Option<Value>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Response from `GET /api/agent-config/hooks`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigHooksResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub items: Vec<AgentHookItem>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub hooks: Vec<AgentHookItem>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub sources: Vec<Value>,
}

impl AgentConfigHooksResponse {
    pub fn all_hooks(&self) -> Vec<AgentHookItem> {
        if !self.hooks.is_empty() {
            self.hooks.clone()
        } else {
            self.items.clone()
        }
    }
}

/// Skill switch descriptor returned by `GET /api/agent-config/skills`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkillItem {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

/// Response from `GET /api/agent-config/skills`.
pub const PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE: &str =
    "project_skill_approval_version_conflict";

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSkillApproval {
    pub slug: String,
    pub source: String,
    pub sha256: String,
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSkillCandidate {
    pub approval: ProjectSkillApproval,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub approved: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSkillCatalogIssue {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSkillTrustCatalog {
    #[serde(default, deserialize_with = "null_as_default")]
    pub candidates: Vec<ProjectSkillCandidate>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub saved: Vec<ProjectSkillApproval>,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub version: Option<u64>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub issues: Vec<ProjectSkillCatalogIssue>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigSkillsResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub items: Vec<AgentSkillItem>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub skills: Vec<AgentSkillItem>,
    #[serde(default)]
    pub project_trust: Option<ProjectSkillTrustCatalog>,
}

impl AgentConfigSkillsResponse {
    pub fn all_skills(&self) -> Vec<AgentSkillItem> {
        if !self.skills.is_empty() {
            self.skills.clone()
        } else {
            self.items.clone()
        }
    }
}

/// Response from `GET` / `POST /api/agent-config/diff`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigDiffResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default)]
    pub diff: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub changed: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub items: Vec<Value>,
    #[serde(default)]
    pub result: Option<Value>,
}

/// Per-target outcome returned by `POST /api/agent-config/sync-cli`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSyncTargetOutcome {
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub backup_path: Option<String>,
}

/// Request payload for `POST /api/agent-config/sync-cli`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigSyncCliRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<String>>,
}

/// Response from `POST /api/agent-config/sync-cli`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfigSyncCliResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub outcomes: Vec<CliSyncTargetOutcome>,
}

impl DeskClient {
    async fn send_agent_config_url<T, B>(
        &self,
        method: Method,
        url: url::Url,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        T: serde::de::DeserializeOwned,
        B: Serialize + ?Sized,
    {
        let mut req = self.authorized_request(method, url)?;
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(resp).await
    }

    async fn send_agent_config_path<T, B>(
        &self,
        method: Method,
        rel_path: &str,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        T: serde::de::DeserializeOwned,
        B: Serialize + ?Sized,
    {
        let url = self.config().http_url(rel_path)?;
        self.send_agent_config_url(method, url, body).await
    }

    fn url_with_optional_project(
        &self,
        rel_path: &str,
        project_id: Option<&str>,
    ) -> Result<url::Url, DeskError> {
        let mut url = self.config().http_url(rel_path)?;
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("projectId", pid);
        }
        Ok(url)
    }

    /// Calls `GET /api/channels/pairings`.
    pub async fn get_channel_pairings(&self) -> Result<ChannelPairingsResponse, DeskError> {
        self.send_agent_config_path(Method::GET, "api/channels/pairings", Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/channels/pairings/request`.
    pub async fn request_channel_pairing(
        &self,
        req: &RequestChannelPairingBody,
    ) -> Result<RequestChannelPairingResponse, DeskError> {
        self.send_agent_config_path(Method::POST, "api/channels/pairings/request", Some(req))
            .await
    }

    /// Calls `POST /api/channels/pairings/confirm`.
    pub async fn confirm_channel_pairing(
        &self,
        req: &ConfirmChannelPairingBody,
    ) -> Result<ConfirmChannelPairingResponse, DeskError> {
        self.send_agent_config_path(Method::POST, "api/channels/pairings/confirm", Some(req))
            .await
    }

    /// Calls `DELETE /api/channels/pairings/{id}`.
    pub async fn delete_channel_pairing(&self, id: &str) -> Result<ChannelOkResponse, DeskError> {
        let clean_id = validate_segment(id, "pairing_id")?;
        let mut url = self.config().http_url("api/channels/pairings")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(&clean_id);
        self.send_agent_config_url(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/channels/inbound/email/preview`.
    pub async fn preview_inbound_email(
        &self,
        req: &InboundEmailPreviewRequest,
    ) -> Result<InboundEmailPreviewResponse, DeskError> {
        self.send_agent_config_path(
            Method::POST,
            "api/channels/inbound/email/preview",
            Some(req),
        )
        .await
    }

    /// Calls `POST /api/bots/tickets/issue`.
    pub async fn issue_bot_ticket(
        &self,
        req: &Value,
    ) -> Result<BotTicketActionResponse, DeskError> {
        self.send_agent_config_path(Method::POST, "api/bots/tickets/issue", Some(req))
            .await
    }

    /// Calls `POST /api/bots/tickets/dispatch`.
    pub async fn dispatch_bot_ticket(
        &self,
        req: &Value,
    ) -> Result<BotTicketActionResponse, DeskError> {
        self.send_agent_config_path(Method::POST, "api/bots/tickets/dispatch", Some(req))
            .await
    }

    /// Calls `POST /api/bots/tickets/biometric-challenge`.
    pub async fn create_ticket_biometric_challenge(
        &self,
    ) -> Result<BiometricChallengeResponse, DeskError> {
        self.send_agent_config_path(
            Method::POST,
            "api/bots/tickets/biometric-challenge",
            Some(&serde_json::json!({})),
        )
        .await
    }

    /// Calls `GET /api/channels/ingress`.
    pub async fn get_channel_ingress(&self) -> Result<ChannelIngressResponse, DeskError> {
        self.send_agent_config_path(Method::GET, "api/channels/ingress", Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/channels/status`.
    pub async fn get_channel_status(&self) -> Result<ChannelIngressResponse, DeskError> {
        self.send_agent_config_path(Method::GET, "api/channels/status", Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/channels/inbound/test`.
    pub async fn test_channel_inbound(
        &self,
        req: &InboundTestRequest,
    ) -> Result<InboundTestResponse, DeskError> {
        self.send_agent_config_path(Method::POST, "api/channels/inbound/test", Some(req))
            .await
    }

    /// Calls `GET /api/channels/tickets`.
    pub async fn list_channel_tickets(&self) -> Result<ChannelTicketsResponse, DeskError> {
        self.send_agent_config_path(Method::GET, "api/channels/tickets", Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/channels/tickets`.
    pub async fn create_channel_ticket(
        &self,
        req: &CreateChannelTicketRequest,
    ) -> Result<ChannelTicketsResponse, DeskError> {
        self.send_agent_config_path(Method::POST, "api/channels/tickets", Some(req))
            .await
    }

    /// Calls `DELETE /api/channels/tickets/{id}`.
    pub async fn revoke_channel_ticket(
        &self,
        action_id: &str,
    ) -> Result<ChannelOkResponse, DeskError> {
        let clean_id = validate_segment(action_id, "action_id")?;
        let mut url = self.config().http_url("api/channels/tickets")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(&clean_id);
        self.send_agent_config_url(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/agent-config/files`.
    pub async fn list_agent_config_files(
        &self,
        project_id: Option<&str>,
    ) -> Result<AgentConfigFilesResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/files", project_id)?;
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/agent-config/file`.
    pub async fn get_agent_config_file(
        &self,
        root: &str,
        path: &str,
        project_id: Option<&str>,
    ) -> Result<AgentConfigFileContent, DeskError> {
        let mut url = self.url_with_optional_project("api/agent-config/file", project_id)?;
        url.query_pairs_mut()
            .append_pair("root", root)
            .append_pair("path", path);
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `PUT /api/agent-config/file`.
    pub async fn put_agent_config_file(
        &self,
        req: &WriteAgentConfigFileRequest,
    ) -> Result<WriteAgentConfigFileResponse, DeskError> {
        let url =
            self.url_with_optional_project("api/agent-config/file", req.project_id.as_deref())?;
        self.send_agent_config_url(Method::PUT, url, Some(req))
            .await
    }

    /// Calls `POST /api/agent-config/file`.
    pub async fn post_agent_config_file(
        &self,
        req: &WriteAgentConfigFileRequest,
    ) -> Result<WriteAgentConfigFileResponse, DeskError> {
        let url =
            self.url_with_optional_project("api/agent-config/file", req.project_id.as_deref())?;
        self.send_agent_config_url(Method::POST, url, Some(req))
            .await
    }

    /// Calls `DELETE /api/agent-config/file`.
    pub async fn delete_agent_config_file(
        &self,
        root: &str,
        path: &str,
        project_id: Option<&str>,
    ) -> Result<ChannelOkResponse, DeskError> {
        let mut url = self.url_with_optional_project("api/agent-config/file", project_id)?;
        url.query_pairs_mut()
            .append_pair("root", root)
            .append_pair("path", path);
        self.send_agent_config_url(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/agent-config/mcp`.
    pub async fn get_agent_config_mcp(
        &self,
        project_id: Option<&str>,
    ) -> Result<AgentConfigMcpResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/mcp", project_id)?;
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `PUT /api/agent-config/mcp`.
    pub async fn put_agent_config_mcp(
        &self,
        project_id: Option<&str>,
        body: &Value,
    ) -> Result<AgentConfigMcpResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/mcp", project_id)?;
        self.send_agent_config_url(Method::PUT, url, Some(body))
            .await
    }

    /// Calls `DELETE /api/agent-config/mcp`.
    pub async fn delete_agent_config_mcp(
        &self,
        project_id: Option<&str>,
    ) -> Result<ChannelOkResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/mcp", project_id)?;
        self.send_agent_config_url(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    pub async fn delete_agent_config_mcp_server(
        &self,
        project_id: Option<&str>,
        server: &AgentMcpServerItem,
    ) -> Result<AgentConfigMcpResponse, DeskError> {
        let mut url = self.url_with_optional_project("api/agent-config/mcp", project_id)?;
        url.query_pairs_mut()
            .append_pair("provider", &server.provider)
            .append_pair("scope", &server.scope)
            .append_pair("name", &server.name);
        self.send_agent_config_url(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/sessions/{id}/agent-config/loaded`.
    pub async fn get_session_loaded_agent_config(
        &self,
        session_id: &str,
    ) -> Result<LoadedSessionAgentConfig, DeskError> {
        let clean_id = validate_segment(session_id, "session_id")?;
        let mut url = self.config().http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(&clean_id)
            .push("agent-config")
            .push("loaded");
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/agent-config/hooks`.
    pub async fn get_agent_config_hooks(
        &self,
        project_id: Option<&str>,
    ) -> Result<AgentConfigHooksResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/hooks", project_id)?;
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/agent-config/skills`.
    pub async fn get_agent_config_skills(
        &self,
        project_id: Option<&str>,
    ) -> Result<AgentConfigSkillsResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/skills", project_id)?;
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    pub async fn patch_project_approved_skills(
        &self,
        project_id: &str,
        approvals: &[ProjectSkillApproval],
        expected_version: u64,
    ) -> Result<Value, DeskError> {
        let clean_pid = project_id.trim();
        if clean_pid.is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        let patch = serde_json::json!({
            "projects": {
                clean_pid: {
                    "approvedSkills": approvals,
                    "approvedSkillsVersion": expected_version,
                }
            }
        });
        self.patch_settings(&patch).await
    }

    /// Calls `GET /api/agent-config/diff`.
    pub async fn get_agent_config_diff(
        &self,
        project_id: Option<&str>,
    ) -> Result<AgentConfigDiffResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/diff", project_id)?;
        self.send_agent_config_url(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/agent-config/diff`.
    pub async fn post_agent_config_diff(
        &self,
        project_id: Option<&str>,
        body: &Value,
    ) -> Result<AgentConfigDiffResponse, DeskError> {
        let url = self.url_with_optional_project("api/agent-config/diff", project_id)?;
        self.send_agent_config_url(Method::POST, url, Some(body))
            .await
    }

    /// Calls `POST /api/agent-config/sync-cli`.
    pub async fn sync_agent_config_to_cli(
        &self,
        project_id: Option<&str>,
        targets: Option<&[String]>,
    ) -> Result<AgentConfigSyncCliResponse, DeskError> {
        let clean_project = project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let url =
            self.url_with_optional_project("api/agent-config/sync-cli", clean_project.as_deref())?;
        let body = AgentConfigSyncCliRequest {
            project_id: clean_project,
            targets: targets.map(|items| items.to_vec()),
        };
        self.send_agent_config_url(Method::POST, url, Some(&body))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decodes_server_rs_minimal_and_in_memory_channel_responses() {
        let pairings_raw = json!({
            "pairings": [{
                "id": "pair-1",
                "status": "pending",
                "payload": {
                    "provider": "telegram",
                    "senderId": "tg_42",
                    "displayName": "Ops Phone",
                    "requestedScopes": ["board:read", "action:approve"]
                }
            }]
        });
        let parsed: ChannelPairingsResponse = serde_json::from_value(pairings_raw).unwrap();
        assert_eq!(parsed.pairings.len(), 1);
        assert!(parsed.pending.is_empty());
        assert!(parsed.pairings[0].is_pending());
        assert_eq!(parsed.pairings[0].effective_provider(), "telegram");
        assert_eq!(parsed.pairings[0].effective_sender_id(), "tg_42");
        assert_eq!(parsed.pairings[0].effective_display_name(), "Ops Phone");
        assert_eq!(
            parsed.pairings[0].effective_scopes(),
            vec!["board:read".to_string(), "action:approve".to_string()]
        );

        let ingress_min: ChannelIngressResponse = serde_json::from_value(json!({
            "ok": true,
            "channels": [],
            "emailApprovalEnabled": false
        }))
        .unwrap();
        assert!(ingress_min.ok);
        assert!(!ingress_min.email_approval_enabled);

        let tickets_min: ChannelTicketsResponse = serde_json::from_value(json!({
            "ok": true,
            "tickets": []
        }))
        .unwrap();
        assert!(tickets_min.ok);
        assert!(tickets_min.tickets.is_empty());

        let challenge: BiometricChallengeResponse = serde_json::from_value(json!({
            "challenge": "uuid-123",
            "expiresInSeconds": 120
        }))
        .unwrap();
        assert_eq!(challenge.challenge, "uuid-123");
        assert_eq!(challenge.expires_in_seconds, 120);
    }

    #[test]
    fn decodes_server_rs_agent_config_files_mcp_loaded_and_minimal_endpoints() {
        let files: AgentConfigFilesResponse = serde_json::from_value(json!({
            "files": [
                { "root": "claude", "path": "CLAUDE.md", "provider": "claude", "exists": true },
                { "root": "codex", "path": "AGENTS.md", "provider": "codex", "exists": false },
                { "root": "custom", "path": "CUSTOM.md", "exists": false }
            ]
        }))
        .unwrap();
        assert_eq!(files.files.len(), 3);
        assert_eq!(files.files[0].resolved_provider(), "claude");
        assert_eq!(files.files[1].resolved_provider(), "codex");
        assert_eq!(files.files[2].resolved_provider(), "all");
        assert_eq!(files.files[0].resolved_kind(), "memory");

        let mcp_map: AgentConfigMcpResponse = serde_json::from_value(json!({
            "servers": {
                "filesystem": {
                    "type": "stdio",
                    "command": "npx",
                    "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
                }
            }
        }))
        .unwrap();
        let items = mcp_map.normalized_servers();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "filesystem");
        assert_eq!(items[0].transport, "stdio");
        assert_eq!(items[0].command, "npx");
        assert_eq!(items[0].args.len(), 3);

        let mcp_empty: AgentConfigMcpResponse =
            serde_json::from_value(json!({ "servers": {} })).unwrap();
        assert!(mcp_empty.normalized_servers().is_empty());

        let loaded: LoadedSessionAgentConfig = serde_json::from_value(json!({
            "sessionId": "sess-1",
            "provider": "claude",
            "mcpServers": []
        }))
        .unwrap();
        assert_eq!(loaded.session_id, "sess-1");
        assert_eq!(loaded.provider, "claude");

        let hooks_min: AgentConfigHooksResponse =
            serde_json::from_value(json!({ "items": [] })).unwrap();
        assert!(hooks_min.all_hooks().is_empty());

        let skills_min: AgentConfigSkillsResponse =
            serde_json::from_value(json!({ "items": [] })).unwrap();
        assert!(skills_min.all_skills().is_empty());

        let diff_min: AgentConfigDiffResponse =
            serde_json::from_value(json!({ "ok": true, "diff": "", "result": {} })).unwrap();
        assert!(diff_min.ok);
    }

    #[test]
    fn confirm_pairing_body_includes_both_id_and_pairing_id_for_wire_compat() {
        let body = ConfirmChannelPairingBody {
            id: "pair-99".to_string(),
            pairing_id: "pair-99".to_string(),
            confirmation_code: "ABCD1234".to_string(),
            confirmed_human: true,
        };
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(v["id"], "pair-99");
        assert_eq!(v["pairingId"], "pair-99");
        assert_eq!(v["confirmationCode"], "ABCD1234");
        assert_eq!(v["confirmedHuman"], true);
    }

    #[test]
    fn decodes_primary_and_legacy_file_roles_and_cli_sync_outcomes() {
        let files: AgentConfigFilesResponse = serde_json::from_value(json!({
            "files": [
                {
                    "root": "agentflow",
                    "path": "INSTRUCTIONS.md",
                    "exists": true,
                    "role": "primary",
                    "provider": "all",
                    "scope": "project"
                },
                {
                    "root": "claude",
                    "path": "CLAUDE.md",
                    "exists": true,
                    "role": "legacy"
                },
                {
                    "root": "codex",
                    "path": "AGENTS.md",
                    "exists": false
                }
            ],
            "autoMemoryDir": "/tmp/auto-memory"
        }))
        .unwrap();
        assert_eq!(files.files.len(), 3);
        assert!(files.files[0].is_primary());
        assert!(!files.files[0].is_legacy());
        assert_eq!(files.files[0].resolved_provider(), "all");
        assert_eq!(files.files[0].resolved_kind(), "instructions");
        assert!(files.files[1].is_legacy());
        assert!(!files.files[1].is_primary());
        assert!(files.files[2].is_legacy());

        let sync_resp: AgentConfigSyncCliResponse = serde_json::from_value(json!({
            "ok": true,
            "outcomes": [
                { "root": "claude", "path": "CLAUDE.md", "status": "synced", "backupPath": "/Users/test/.claude/CLAUDE.md.bak-123" },
                { "root": "codex", "path": "AGENTS.md", "status": "skipped", "reason": "not installed" },
                { "root": "agy", "path": "GEMINI.md", "status": "error", "reason": "symlink rejected" }
            ]
        }))
        .unwrap();
        assert!(sync_resp.ok);
        assert_eq!(sync_resp.outcomes.len(), 3);
        assert_eq!(sync_resp.outcomes[0].status, "synced");
        assert_eq!(
            sync_resp.outcomes[0].backup_path.as_deref(),
            Some("/Users/test/.claude/CLAUDE.md.bak-123")
        );
        assert_eq!(
            sync_resp.outcomes[1].reason.as_deref(),
            Some("not installed")
        );
        assert_eq!(sync_resp.outcomes[2].status, "error");

        let sync_null: AgentConfigSyncCliResponse =
            serde_json::from_value(json!({ "ok": false, "outcomes": null })).unwrap();
        assert!(!sync_null.ok);
        assert!(sync_null.outcomes.is_empty());

        let default_content: AgentConfigFileContent = serde_json::from_value(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "exists": false,
            "isDefault": true,
            "content": "# 기본 지침",
            "sha256": "abc"
        }))
        .unwrap();
        assert!(!default_content.exists);
        assert!(default_content.is_default);

        let omitted_default: AgentConfigFileContent = serde_json::from_value(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "exists": true,
            "content": "# 사용자 지침",
            "sha256": "def"
        }))
        .unwrap();
        assert!(!omitted_default.is_default);

        let null_default: AgentConfigFileContent = serde_json::from_value(json!({
            "root": "agentflow",
            "path": "INSTRUCTIONS.md",
            "exists": false,
            "isDefault": null,
            "content": "",
            "sha256": ""
        }))
        .unwrap();
        assert!(!null_default.is_default);
    }

    #[tokio::test]
    async fn sync_agent_config_to_cli_posts_project_query_and_targets_body() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp_body = serde_json::to_string(&json!({
                "ok": true,
                "outcomes": [
                    { "root": "claude", "path": "CLAUDE.md", "status": "synced" }
                ]
            }))
            .unwrap();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            sock.write_all(http.as_bytes()).await.unwrap();
            raw
        });

        let cfg = crate::DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let targets = vec!["claude".to_string()];
        let res = client
            .sync_agent_config_to_cli(Some("proj-1"), Some(&targets))
            .await
            .unwrap();
        assert!(res.ok);
        assert_eq!(res.outcomes.len(), 1);
        assert_eq!(res.outcomes[0].root, "claude");
        assert_eq!(res.outcomes[0].status, "synced");

        let req_raw = server.await.unwrap();
        assert!(req_raw.starts_with("POST /api/agent-config/sync-cli?projectId=proj-1 "));
        assert!(req_raw.contains("\"targets\":[\"claude\"]"));
    }
}
