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

fn default_true() -> bool {
    true
}

fn null_as_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(true))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConnectorKind {
    Slack,
    Telegram,
    Discord,
    Whatsapp,
    Gmail,
    ImapSmtp,
    X,
    Threads,
    Linkedin,
}

impl ExternalConnectorKind {
    pub const ALL: [Self; 9] = [
        Self::Slack,
        Self::Telegram,
        Self::Discord,
        Self::Whatsapp,
        Self::Gmail,
        Self::ImapSmtp,
        Self::X,
        Self::Threads,
        Self::Linkedin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Slack => "Slack",
            Self::Telegram => "Telegram",
            Self::Discord => "Discord",
            Self::Whatsapp => "WhatsApp",
            Self::Gmail => "Gmail",
            Self::ImapSmtp => "IMAP / SMTP",
            Self::X => "X (Twitter)",
            Self::Threads => "Threads",
            Self::Linkedin => "LinkedIn",
        }
    }

    pub fn default_transport(self) -> ConnectorTransportMode {
        match self {
            Self::Slack | Self::Discord => ConnectorTransportMode::Socket,
            Self::Telegram => ConnectorTransportMode::Polling,
            Self::Whatsapp => ConnectorTransportMode::Webhook,
            Self::Gmail => ConnectorTransportMode::OauthPolling,
            Self::ImapSmtp => ConnectorTransportMode::ImapSmtp,
            Self::X | Self::Threads | Self::Linkedin => ConnectorTransportMode::OauthRest,
        }
    }

    pub fn is_messenger(self) -> bool {
        matches!(
            self,
            Self::Slack | Self::Telegram | Self::Discord | Self::Whatsapp
        )
    }

    pub fn is_oauth(self) -> bool {
        matches!(self, Self::Gmail | Self::X | Self::Threads | Self::Linkedin)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorTransportMode {
    Socket,
    Polling,
    Webhook,
    OauthPolling,
    ImapSmtp,
    OauthRest,
}

impl ConnectorTransportMode {
    pub fn korean_badge(self) -> &'static str {
        match self {
            Self::Socket => "아웃바운드 소켓 · 포트 개방 불필요",
            Self::Polling => "롱폴링 · 포트 개방 불필요",
            Self::Webhook => "클라우드 웹훅 전용",
            Self::OauthPolling => "OAuth · 포트 개방 불필요",
            Self::ImapSmtp => "앱 비밀번호 · TLS",
            Self::OauthRest => "OAuth · 승인 후 게시",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConnectorState {
    Connected,
    Reconnecting,
    Paused,
    #[default]
    Disconnected,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotChannelBindingMode {
    #[default]
    ReadOnly,
    DraftOnly,
    OwnerChat,
    SendWithApproval,
}

impl BotChannelBindingMode {
    pub const ALL: [Self; 4] = [
        Self::ReadOnly,
        Self::DraftOnly,
        Self::OwnerChat,
        Self::SendWithApproval,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "읽기 전용",
            Self::DraftOnly => "초안 전용",
            Self::OwnerChat => "소유자 전용 대화",
            Self::SendWithApproval => "승인 후 전송",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelAllowlistRule {
    #[serde(default, deserialize_with = "null_as_default")]
    pub allowlisted_senders: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub allowlisted_channels: Vec<String>,
    #[serde(default = "default_true", deserialize_with = "null_as_true")]
    pub owner_only_chat: bool,
}

impl Default for ChannelAllowlistRule {
    fn default() -> Self {
        Self {
            allowlisted_senders: Vec::new(),
            allowlisted_channels: Vec::new(),
            owner_only_chat: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalConnectorStatus {
    pub id: String,
    pub kind: ExternalConnectorKind,
    pub label: String,
    pub transport_mode: ConnectorTransportMode,
    pub state: ExternalConnectorState,
    #[serde(default, deserialize_with = "null_as_default")]
    pub has_credentials: bool,
    #[serde(default)]
    pub credential_fingerprint: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub allowlist: ChannelAllowlistRule,
    #[serde(default)]
    pub auto_receive: Option<bool>,
    #[serde(default)]
    pub polling_active: Option<bool>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bound_bot_count: u64,
    #[serde(default)]
    pub last_inbound_at: Option<String>,
    #[serde(default)]
    pub last_outbound_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorGateState {
    #[serde(default, deserialize_with = "null_as_default")]
    pub blocked: bool,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub host_mode: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub estop: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectorSummary {
    pub bot_id: String,
    pub connector_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub verified_read_only: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub has_vault_ref: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedConnectorsResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub connectors: Vec<ExternalConnectorStatus>,
    #[serde(default)]
    pub gate: ConnectorGateState,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mcp_connectors: Vec<McpConnectorSummary>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub oauth_configured_providers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorTestResult {
    pub ok: bool,
    #[serde(default)]
    pub account_label: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertConnectorRequest {
    pub id: String,
    pub kind: ExternalConnectorKind,
    pub label: String,
    pub transport_mode: ConnectorTransportMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowlist: Option<ChannelAllowlistRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthStartRequest {
    pub kind: ExternalConnectorKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_send_scope: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthStartResponse {
    pub state: String,
    pub authorize_url: String,
    pub redirect_uri: String,
    pub expires_at: String,
    pub mode: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthCompleteRequest {
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChannelBinding {
    pub bot_id: String,
    pub connector_id: String,
    #[serde(default)]
    pub kind: Option<ExternalConnectorKind>,
    #[serde(default)]
    pub label: Option<String>,
    pub mode: BotChannelBindingMode,
    #[serde(default = "default_true", deserialize_with = "null_as_true")]
    pub owner_only_chat: bool,
    #[serde(default)]
    pub allowlist: ChannelAllowlistRule,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertBotBindingRequest {
    pub mode: BotChannelBindingMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_only_chat: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowlist: Option<ChannelAllowlistRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboundSendPreview {
    pub connector_id: String,
    pub kind: ExternalConnectorKind,
    pub account_label: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub recipients_or_target: Vec<String>,
    #[serde(default)]
    pub subject: Option<String>,
    pub body_preview: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub attachment_count: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub attachment_sha256s: Vec<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    pub payload_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboundSendPreviewInput {
    pub connector_id: String,
    pub kind: ExternalConnectorKind,
    pub account_label: String,
    pub recipients_or_target: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub body_preview: String,
    pub attachment_count: u64,
    pub attachment_sha256s: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
}

impl From<&OutboundSendPreview> for OutboundSendPreviewInput {
    fn from(preview: &OutboundSendPreview) -> Self {
        Self {
            connector_id: preview.connector_id.clone(),
            kind: preview.kind,
            account_label: preview.account_label.clone(),
            recipients_or_target: preview.recipients_or_target.clone(),
            subject: preview.subject.clone(),
            body_preview: preview.body_preview.clone(),
            attachment_count: preview.attachment_count,
            attachment_sha256s: preview.attachment_sha256s.clone(),
            thread_id: preview.thread_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboundSendRequestBody {
    pub bot_id: String,
    pub run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<i64>,
    pub preview: OutboundSendPreviewInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboundSendRequestResponse {
    pub approval_id: String,
    pub bot_id: String,
    pub run_id: String,
    #[serde(default)]
    pub action_id: Option<String>,
    pub action_class: String,
    pub policy_epoch: u64,
    pub status: String,
    pub expires_at: String,
    pub preview: OutboundSendPreview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendExecuteRequest {
    pub approval_id: String,
    pub bot_id: String,
    pub run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_class: Option<String>,
    pub policy_epoch: u64,
    pub preview: OutboundSendPreviewInput,
}

#[derive(Debug, Deserialize)]
struct TicketIssueEnvelope {
    ticket: Value,
}

#[derive(Debug, Deserialize)]
struct ConnectorEnvelope {
    connector: ExternalConnectorStatus,
}

#[derive(Debug, Deserialize)]
struct BindingEnvelope {
    binding: BotChannelBinding,
}

#[derive(Debug, Deserialize)]
struct BindingsEnvelope {
    #[serde(default)]
    bindings: Vec<BotChannelBinding>,
}

impl DeskClient {
    async fn connector_send_json<B, T>(
        &self,
        method: Method,
        relative_path: &str,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        B: Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let url = self.config().http_url(relative_path)?;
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

    pub async fn list_unified_connectors(&self) -> Result<UnifiedConnectorsResponse, DeskError> {
        self.connector_send_json(Method::GET, "api/connectors", Option::<&()>::None)
            .await
    }

    pub async fn upsert_unified_connector(
        &self,
        body: &UpsertConnectorRequest,
    ) -> Result<ExternalConnectorStatus, DeskError> {
        let env: ConnectorEnvelope = self
            .connector_send_json(Method::POST, "api/connectors", Some(body))
            .await?;
        Ok(env.connector)
    }

    pub async fn delete_unified_connector(&self, id: &str) -> Result<(), DeskError> {
        let path = format!("api/connectors/{}", urlencoding(id));
        let _: Value = self
            .connector_send_json(Method::DELETE, &path, Option::<&()>::None)
            .await?;
        Ok(())
    }

    pub async fn test_unified_connector(&self, id: &str) -> Result<ConnectorTestResult, DeskError> {
        let path = format!("api/connectors/{}/test", urlencoding(id));
        self.connector_send_json(Method::POST, &path, Option::<&()>::None)
            .await
    }

    pub async fn start_connector_oauth(
        &self,
        id: &str,
        body: &OAuthStartRequest,
    ) -> Result<OAuthStartResponse, DeskError> {
        let path = format!("api/connectors/{}/oauth/start", urlencoding(id));
        self.connector_send_json(Method::POST, &path, Some(body))
            .await
    }

    pub async fn complete_connector_oauth(
        &self,
        id: &str,
        body: &OAuthCompleteRequest,
    ) -> Result<ExternalConnectorStatus, DeskError> {
        let path = format!("api/connectors/{}/oauth/complete", urlencoding(id));
        let env: ConnectorEnvelope = self
            .connector_send_json(Method::POST, &path, Some(body))
            .await?;
        Ok(env.connector)
    }

    pub async fn sync_connector(&self, id: &str) -> Result<Value, DeskError> {
        let path = format!("api/connectors/{}/sync", urlencoding(id));
        self.connector_send_json(Method::POST, &path, Option::<&()>::None)
            .await
    }

    pub async fn list_bot_channel_bindings(
        &self,
        bot_id: &str,
    ) -> Result<Vec<BotChannelBinding>, DeskError> {
        let path = format!("api/connectors/bots/{}/bindings", urlencoding(bot_id));
        let env: BindingsEnvelope = self
            .connector_send_json(Method::GET, &path, Option::<&()>::None)
            .await?;
        Ok(env.bindings)
    }

    pub async fn upsert_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
        body: &UpsertBotBindingRequest,
    ) -> Result<BotChannelBinding, DeskError> {
        let path = format!(
            "api/connectors/bots/{}/bindings/{}",
            urlencoding(bot_id),
            urlencoding(connector_id)
        );
        let env: BindingEnvelope = self
            .connector_send_json(Method::PUT, &path, Some(body))
            .await?;
        Ok(env.binding)
    }

    pub async fn delete_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<(), DeskError> {
        let path = format!(
            "api/connectors/bots/{}/bindings/{}",
            urlencoding(bot_id),
            urlencoding(connector_id)
        );
        let _: Value = self
            .connector_send_json(Method::DELETE, &path, Option::<&()>::None)
            .await?;
        Ok(())
    }

    pub async fn configure_channel_connector(
        &self,
        provider: &str,
        connector_id: &str,
        config: Value,
    ) -> Result<Value, DeskError> {
        let path = format!("api/channels/connectors/{}", urlencoding(provider));
        let body = serde_json::json!({
            "connectorId": connector_id,
            "config": config,
        });
        self.connector_send_json(Method::PUT, &path, Some(&body))
            .await
    }

    pub async fn set_telegram_auto_receive(
        &self,
        connector_id: &str,
        auto_receive: bool,
    ) -> Result<Value, DeskError> {
        self.configure_channel_connector(
            "telegram",
            connector_id,
            serde_json::json!({ "autoReceive": auto_receive }),
        )
        .await
    }

    pub async fn request_connector_send(
        &self,
        connector_id: &str,
        body: &OutboundSendRequestBody,
    ) -> Result<OutboundSendRequestResponse, DeskError> {
        let path = format!("api/connectors/{}/send-request", urlencoding(connector_id));
        self.connector_send_json(Method::POST, &path, Some(body))
            .await
    }

    pub async fn execute_connector_send(
        &self,
        connector_id: &str,
        body: &SendExecuteRequest,
    ) -> Result<Value, DeskError> {
        let path = format!("api/connectors/{}/send-execute", urlencoding(connector_id));
        self.connector_send_json(Method::POST, &path, Some(body))
            .await
    }

    pub async fn decide_bot_approval(
        &self,
        approval_id: &str,
        payload_sha256: &str,
        policy_epoch: u64,
        action: &str,
        reason: Option<&str>,
    ) -> Result<Value, DeskError> {
        let issue_body = build_issue_ticket_body(approval_id, action, payload_sha256, policy_epoch);
        let issued: TicketIssueEnvelope = self
            .connector_send_json(Method::POST, "api/bots/tickets/issue", Some(&issue_body))
            .await?;
        let dispatch_body = build_dispatch_ticket_body(issued.ticket, reason);
        self.connector_send_json(
            Method::POST,
            "api/bots/tickets/dispatch",
            Some(&dispatch_body),
        )
        .await
    }

    pub async fn answer_needs_you_card(
        &self,
        card: &crate::bots::BotApprovalCard,
        selected_option: &str,
    ) -> Result<Value, DeskError> {
        let body = build_answer_needs_you_body(card, selected_option);
        self.connector_send_json(Method::POST, "api/bots/tickets/dispatch", Some(&body))
            .await
    }

    pub async fn deny_bot_approval(
        &self,
        bot_id: Option<&str>,
        approval_id: &str,
        expected_payload_sha256: Option<&str>,
        expected_policy_epoch: Option<u64>,
        reason: Option<&str>,
    ) -> Result<Value, DeskError> {
        let encoded_aid = urlencoding(approval_id.trim());
        let path = match bot_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(bid) => format!("api/bots/{}/approvals/{encoded_aid}/deny", urlencoding(bid)),
            None => format!("api/bots/approvals/{encoded_aid}/deny"),
        };
        let mut body = serde_json::Map::new();
        if let Some(sha) = expected_payload_sha256
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            body.insert(
                "expectedPayloadSha256".to_string(),
                Value::String(sha.to_string()),
            );
        }
        if let Some(ep) = expected_policy_epoch {
            body.insert("expectedPolicyEpoch".to_string(), Value::from(ep));
        }
        if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("reason".to_string(), Value::String(r.to_string()));
        }
        self.connector_send_json(Method::POST, &path, Some(&Value::Object(body)))
            .await
    }
}

pub fn build_issue_ticket_body(
    approval_id: &str,
    action: &str,
    payload_sha256: &str,
    policy_epoch: u64,
) -> Value {
    serde_json::json!({
        "approvalId": approval_id,
        "action": action,
        "payloadSha256": payload_sha256,
        "policyEpoch": policy_epoch,
    })
}

pub fn build_dispatch_ticket_body(ticket: Value, reason: Option<&str>) -> Value {
    let mut dispatch_body = serde_json::json!({
        "kind": "ticket",
        "ticket": ticket,
    });
    if let Some(msg) = reason.map(str::trim).filter(|s| !s.is_empty()) {
        dispatch_body["reason"] = serde_json::Value::String(msg.to_string());
    }
    dispatch_body
}

pub fn build_answer_needs_you_body(
    card: &crate::bots::BotApprovalCard,
    selected_option: &str,
) -> Value {
    serde_json::json!({
        "kind": "answer",
        "cardId": card.card_id,
        "approvalId": card.approval_id,
        "botId": card.bot_id,
        "runId": card.run_id,
        "selectedOption": selected_option,
        "payloadSha256": card.payload_sha256,
        "policyEpoch": card.policy_epoch,
    })
}

fn urlencoding(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unified_connectors_response_deserializes_with_no_raw_secrets() {
        let raw = json!({
            "connectors": [{
                "id": "slack-primary",
                "kind": "slack",
                "label": "Slack Ops",
                "transportMode": "socket",
                "state": "connected",
                "hasCredentials": true,
                "credentialFingerprint": "sha256:abcd1234",
                "accountLabel": "OpsTeam",
                "scopes": ["chat:write"],
                "allowlist": {
                    "allowlistedSenders": ["U_OWNER"],
                    "allowlistedChannels": ["C_OPS"],
                    "ownerOnlyChat": true
                },
                "boundBotCount": 2,
                "lastInboundAt": "2026-11-26T10:00:00.000Z",
                "lastOutboundAt": null,
                "lastError": null,
                "updatedAt": "2026-11-26T10:00:00.000Z"
            }],
            "gate": {
                "blocked": false,
                "code": null,
                "hostMode": "normal",
                "estop": false
            },
            "mcpConnectors": [{
                "botId": "bot-1",
                "connectorId": "github",
                "verifiedReadOnly": true,
                "hasVaultRef": true
            }]
        });
        let parsed: UnifiedConnectorsResponse = serde_json::from_value(raw).unwrap();
        assert_eq!(parsed.connectors.len(), 1);
        assert_eq!(parsed.connectors[0].kind, ExternalConnectorKind::Slack);
        assert_eq!(
            parsed.connectors[0].transport_mode,
            ConnectorTransportMode::Socket
        );
        assert_eq!(
            parsed.connectors[0].state,
            ExternalConnectorState::Connected
        );
        assert_eq!(parsed.mcp_connectors.len(), 1);
        assert!(parsed.oauth_configured_providers.is_empty());

        let with_oauth = json!({
            "connectors": [],
            "gate": { "blocked": false, "code": null, "hostMode": "normal", "estop": false },
            "mcpConnectors": [],
            "oauthConfiguredProviders": ["gmail", "x"]
        });
        let parsed_oauth: UnifiedConnectorsResponse = serde_json::from_value(with_oauth).unwrap();
        assert_eq!(parsed_oauth.oauth_configured_providers, vec!["gmail", "x"]);

        let req_without_client = OAuthStartRequest {
            kind: ExternalConnectorKind::Gmail,
            label: None,
            client_id: None,
            client_secret: None,
            mode: "loopback".to_string(),
            include_send_scope: None,
        };
        let serialized = serde_json::to_value(&req_without_client).unwrap();
        assert!(serialized.get("clientId").is_none());
    }

    #[test]
    fn outbound_send_preview_round_trips_and_binds_payload_sha256() {
        let raw = json!({
            "connectorId": "gmail-primary",
            "kind": "gmail",
            "accountLabel": "owner@example.com",
            "recipientsOrTarget": ["alice@example.com"],
            "subject": "Quarterly Summary",
            "bodyPreview": "Attached is the summary.",
            "attachmentCount": 1,
            "attachmentSha256s": ["a".repeat(64)],
            "threadId": "thr_123",
            "payloadSha256": "b".repeat(64)
        });
        let preview: OutboundSendPreview = serde_json::from_value(raw).unwrap();
        assert_eq!(preview.kind, ExternalConnectorKind::Gmail);
        assert_eq!(preview.recipients_or_target, vec!["alice@example.com"]);
        assert_eq!(preview.subject.as_deref(), Some("Quarterly Summary"));
        assert_eq!(preview.attachment_count, 1);
        assert_eq!(preview.payload_sha256, "b".repeat(64));
    }

    #[test]
    fn answer_needs_you_body_binds_run_and_digest_for_continue_and_cancel() {
        let card: crate::bots::BotApprovalCard = serde_json::from_value(json!({
            "cardId": "needs_you:run_c99b",
            "approvalId": "needs_you:run_c99b",
            "kind": "question",
            "botId": "bot_coord",
            "botName": "코딩",
            "runId": "run_c99b",
            "payloadSha256": "c".repeat(64),
            "policyEpoch": 4,
            "source": "needs_you_run"
        }))
        .unwrap();

        let cont = build_answer_needs_you_body(&card, "continue");
        assert_eq!(cont["kind"], "answer");
        assert_eq!(cont["cardId"], "needs_you:run_c99b");
        assert_eq!(cont["approvalId"], "needs_you:run_c99b");
        assert_eq!(cont["botId"], "bot_coord");
        assert_eq!(cont["runId"], "run_c99b");
        assert_eq!(cont["selectedOption"], "continue");
        assert_eq!(cont["payloadSha256"], "c".repeat(64));
        assert_eq!(cont["policyEpoch"], 4);

        let cancel = build_answer_needs_you_body(&card, "cancel");
        assert_eq!(cancel["selectedOption"], "cancel");
    }

    #[test]
    fn issue_and_dispatch_ticket_bodies_match_server_schema() {
        let sha = "d".repeat(64);
        let issue = build_issue_ticket_body("apr_123", "deny", &sha, 3);
        assert!(issue.get("kind").is_none());
        assert_eq!(issue["approvalId"], "apr_123");
        assert_eq!(issue["action"], "deny");
        assert_eq!(issue["payloadSha256"], sha);
        assert_eq!(issue["policyEpoch"], 3);

        let ticket = json!({ "ticketId": "tkt_1", "approvalId": "apr_123", "action": "deny" });
        let dispatch = build_dispatch_ticket_body(ticket.clone(), Some("rejected_from_gpui"));
        assert_eq!(dispatch["kind"], "ticket");
        assert_eq!(dispatch["ticket"], ticket);
        assert_eq!(dispatch["reason"], "rejected_from_gpui");
    }

    #[test]
    fn telegram_auto_receive_and_polling_active_deserialize_optionally() {
        let raw = json!({
            "id": "tg-ops",
            "kind": "telegram",
            "label": "Telegram Ops",
            "transportMode": "polling",
            "state": "connected",
            "hasCredentials": true,
            "autoReceive": false,
            "pollingActive": false,
            "boundBotCount": 1
        });
        let status: ExternalConnectorStatus = serde_json::from_value(raw).unwrap();
        assert_eq!(status.auto_receive, Some(false));
        assert_eq!(status.polling_active, Some(false));

        let omitted: ExternalConnectorStatus = serde_json::from_value(json!({
            "id": "slack-ops",
            "kind": "slack",
            "label": "Slack Ops",
            "transportMode": "socket",
            "state": "connected"
        }))
        .unwrap();
        assert_eq!(omitted.auto_receive, None);
        assert_eq!(omitted.polling_active, None);
    }

    #[test]
    fn outbound_send_request_and_response_match_server_schema() {
        let req = OutboundSendRequestBody {
            bot_id: "bot-1".to_string(),
            run_id: "run-1".to_string(),
            action_id: None,
            action_class: None,
            ttl_ms: None,
            preview: OutboundSendPreviewInput {
                connector_id: "slack-primary".to_string(),
                kind: ExternalConnectorKind::Slack,
                account_label: "OpsTeam".to_string(),
                recipients_or_target: vec!["C_OPS".to_string()],
                subject: None,
                body_preview: "hello team".to_string(),
                attachment_count: 0,
                attachment_sha256s: Vec::new(),
                thread_id: None,
            },
        };
        let encoded = serde_json::to_value(&req).unwrap();
        assert_eq!(encoded["botId"], "bot-1");
        assert_eq!(encoded["runId"], "run-1");
        assert!(encoded.get("actionId").is_none());
        assert_eq!(encoded["preview"]["connectorId"], "slack-primary");
        assert_eq!(encoded["preview"]["recipientsOrTarget"], json!(["C_OPS"]));

        let resp: OutboundSendRequestResponse = serde_json::from_value(json!({
            "approvalId": "apr-1",
            "botId": "bot-1",
            "runId": "run-1",
            "actionId": null,
            "actionClass": "send",
            "policyEpoch": 2,
            "status": "pending",
            "expiresAt": "2026-12-28T00:00:00.000Z",
            "preview": {
                "connectorId": "slack-primary",
                "kind": "slack",
                "accountLabel": "OpsTeam",
                "recipientsOrTarget": ["C_OPS"],
                "subject": null,
                "bodyPreview": "hello team",
                "attachmentCount": 0,
                "attachmentSha256s": [],
                "threadId": null,
                "payloadSha256": "e".repeat(64)
            }
        }))
        .unwrap();
        assert_eq!(resp.approval_id, "apr-1");
        assert_eq!(resp.policy_epoch, 2);
        assert_eq!(resp.status, "pending");
        assert_eq!(resp.preview.payload_sha256, "e".repeat(64));
    }

    #[test]
    fn owner_only_chat_defaults_to_true_when_omitted_or_null() {
        assert!(ChannelAllowlistRule::default().owner_only_chat);

        let omitted_rule: ChannelAllowlistRule = serde_json::from_value(json!({})).unwrap();
        assert!(omitted_rule.owner_only_chat);

        let null_rule: ChannelAllowlistRule =
            serde_json::from_value(json!({ "ownerOnlyChat": null })).unwrap();
        assert!(null_rule.owner_only_chat);

        let explicit_false_rule: ChannelAllowlistRule =
            serde_json::from_value(json!({ "ownerOnlyChat": false })).unwrap();
        assert!(!explicit_false_rule.owner_only_chat);

        let omitted_binding: BotChannelBinding = serde_json::from_value(json!({
            "botId": "bot-1",
            "connectorId": "slack-primary",
            "mode": "read_only"
        }))
        .unwrap();
        assert!(omitted_binding.owner_only_chat);
        assert!(omitted_binding.allowlist.owner_only_chat);

        let explicit_false_binding: BotChannelBinding = serde_json::from_value(json!({
            "botId": "bot-1",
            "connectorId": "slack-primary",
            "mode": "read_only",
            "ownerOnlyChat": false
        }))
        .unwrap();
        assert!(!explicit_false_binding.owner_only_chat);
    }
}
