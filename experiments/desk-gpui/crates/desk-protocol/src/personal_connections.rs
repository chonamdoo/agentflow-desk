use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::client::decode_json_response;
use crate::{DeskClient, DeskError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalGrant {
    pub bot_id: String,
    pub context_kind: String,
    pub context_id: String,
    pub operation: String,
    pub valid: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalGrantKey {
    pub bot_id: String,
    pub context_kind: String,
    pub context_id: String,
    pub operation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalService {
    pub kind: String,
    pub scopes: Vec<String>,
    pub operations: Vec<String>,
    pub configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalConnection {
    pub connection_id: String,
    pub connector_id: String,
    pub kind: String,
    pub number: i64,
    pub alias: Option<String>,
    pub version: i64,
    pub status: String,
    pub grants: Vec<PersonalGrant>,
    pub provider_status: String,
    #[serde(default)]
    pub remembered: Option<bool>,
    #[serde(default)]
    pub can_refresh: Option<bool>,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalCleanupPending {
    pub connection_id: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PersonalConnectionRow {
    Active(Box<PersonalConnection>),
    CleanupPending(PersonalCleanupPending),
}

impl PersonalConnectionRow {
    pub fn connection_id(&self) -> &str {
        match self {
            Self::Active(c) => &c.connection_id,
            Self::CleanupPending(c) => &c.connection_id,
        }
    }

    pub fn as_active(&self) -> Option<&PersonalConnection> {
        match self {
            Self::Active(c) => Some(c),
            Self::CleanupPending(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalManagementResponse {
    pub services: Vec<PersonalService>,
    pub connections: Vec<PersonalConnectionRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalOAuthStartResponse {
    pub state: String,
    pub session: String,
    pub authorize_url: String,
    pub expires_at: i64,
    pub scopes: Vec<String>,
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PersonalOAuthCompleteResponse {
    Waiting {
        waiting: bool,
    },
    Linked {
        #[serde(rename = "connectionId")]
        connection_id: String,
        scopes: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalLinkResponse {
    pub connection_id: String,
    pub auth_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAffectedLink {
    pub connection_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalRevokePreviewResponse {
    pub preview_id: String,
    pub affected: Vec<PersonalAffectedLink>,
    pub possibly_shared: Vec<String>,
    pub other_project_clients_may_require_reauthentication: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalRevokeResponse {
    pub access_blocked: bool,
    pub local_deleted: bool,
    pub remote: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalMailTarget {
    pub sender: String,
    pub subject: String,
    pub received_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PersonalChatItem {
    Text { text: String },
    Mail(PersonalMailTarget),
    Slot { start: String, end: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalChatResult {
    pub source: String,
    pub observed_at: String,
    pub time_zone: String,
    pub status: String,
    pub items: Vec<PersonalChatItem>,
    pub missing: i64,
    #[serde(default)]
    pub next_cursor: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalChatAnswer {
    pub request_id: String,
    pub conversation_id: String,
    pub summary: String,
    pub result: PersonalChatResult,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalBotSummary {
    pub bot_id: String,
    pub display_name: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalWorkflowStep {
    pub kind: String,
    #[serde(default)]
    pub connector_id: Option<String>,
    #[serde(default)]
    pub operation: Option<String>,
    #[serde(default)]
    pub args: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalWorkflowDefinition {
    #[serde(default)]
    pub steps: Vec<PersonalWorkflowStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalWorkflowSummary {
    pub workflow_id: String,
    pub name: String,
    pub enabled: bool,
    pub definition: PersonalWorkflowDefinition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalWorkflowOutcome {
    pub read_count: i64,
    pub filtered_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalWorkflowRunResponse {
    pub outcome: PersonalWorkflowOutcome,
}

#[derive(Debug, Clone, Default)]
pub struct PersonalRequestGuard {
    seq: u64,
}

impl PersonalRequestGuard {
    pub fn current(&self) -> u64 {
        self.seq
    }

    pub fn advance(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    pub fn matches(&self, ticket: u64) -> bool {
        self.seq == ticket
    }
}

pub fn personal_connector_id(service_kind: &str) -> String {
    format!("personal-{service_kind}")
}

pub fn validate_personal_alias(alias: &str) -> bool {
    !alias.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}'
                    | '\u{feff}'
            )
    }) && alias.trim().chars().count() <= 40
}

pub fn validate_google_authorize_url(
    authorize_url: &str,
    expected_state: &str,
    expected_scopes: &[String],
) -> Result<(), DeskError> {
    let parsed =
        Url::parse(authorize_url).map_err(|_| DeskError::Protocol("invalid_login".to_string()))?;
    let origin_ok = parsed.scheme() == "https"
        && parsed.host_str() == Some("accounts.google.com")
        && parsed.port().is_none()
        && parsed.username().is_empty()
        && parsed.password().is_none();
    if !origin_ok {
        return Err(DeskError::Protocol("invalid_login".to_string()));
    }
    let mut state_ok = false;
    let mut scope_ok = false;
    let expected_scope_str = expected_scopes.join(" ");
    for (k, v) in parsed.query_pairs() {
        if k == "state" && v == expected_state {
            state_ok = true;
        }
        if k == "scope" && v == expected_scope_str {
            scope_ok = true;
        }
    }
    if !state_ok || !scope_ok {
        return Err(DeskError::Protocol("invalid_login".to_string()));
    }
    Ok(())
}

pub fn personal_connection_is_current(
    page: &PersonalManagementResponse,
    account: &PersonalConnection,
    expected_grant: Option<&PersonalGrantKey>,
) -> bool {
    let Some(latest) = page.connections.iter().find_map(|row| {
        row.as_active()
            .filter(|c| c.connection_id == account.connection_id)
    }) else {
        return false;
    };
    if latest.version != account.version
        || latest.status != account.status
        || latest.provider_status == "reauth_required"
        || latest.grants != account.grants
    {
        return false;
    }
    if let Some(grant) = expected_grant {
        return latest.grants.iter().any(|g| {
            g.valid
                && g.bot_id == grant.bot_id
                && g.context_kind == grant.context_kind
                && g.context_id == grant.context_id
                && g.operation == grant.operation
        });
    }
    true
}

pub fn accept_verified_personal_response(
    guard: &PersonalRequestGuard,
    req_seq: u64,
    page: &PersonalManagementResponse,
    account: &PersonalConnection,
    expected_grant: &PersonalGrantKey,
) -> bool {
    guard.matches(req_seq) && personal_connection_is_current(page, account, Some(expected_grant))
}

pub fn personal_error_reason(err: &DeskError) -> String {
    match err {
        DeskError::HttpStatus { status, message } => {
            if let Ok(parsed) = serde_json::from_str::<Value>(message)
                && let Some(reason) = parsed
                    .pointer("/error/reason")
                    .and_then(Value::as_str)
                    .or_else(|| parsed.pointer("/error/code").and_then(Value::as_str))
            {
                return reason.to_string();
            }
            if *status == 401 || *status == 403 {
                "owner_required".to_string()
            } else {
                "unavailable".to_string()
            }
        }
        DeskError::Protocol(code) => code.clone(),
        DeskError::SessionRevoked => "owner_required".to_string(),
        _ => "unavailable".to_string(),
    }
}

pub fn personal_error_label_ko(code: &str) -> &'static str {
    match code {
        "owner_required" => "이 기기의 설치 소유자만 관리할 수 있습니다.",
        "already_linked" => "이미 개인 계정에 연결되어 있습니다.",
        "personal_connection_not_found" => "연결된 커넥터를 찾지 못했습니다.",
        "permission_changed" => "연결 또는 허용이 바뀌었습니다. 계정을 다시 선택하세요.",
        "reauth_required" => "인증이 만료됐거나 거절됐습니다. 계정을 다시 연결하세요.",
        "insufficient_scope" => "요청한 권한을 확인한 뒤 다시 연결하세요.",
        "missing_items" => "일부 메일을 읽지 못했습니다. 조건을 좁혀 다시 조회하세요.",
        "more_pages" => "다음 페이지가 남았습니다. 조건을 좁혀 다시 조회하세요.",
        "disabled" => "조회가 꺼져 있습니다. 허용할 봇과 작업을 선택하세요.",
        "invalid_input" => "별칭은 제어 문자를 제외하고 40자까지 쓸 수 있습니다.",
        "invalid_imap_config" => "IMAP 호스트, 포트, 계정 또는 메일함 설정을 확인하세요.",
        "estop_active" => "전체 봇 멈춤이 켜져 있어 작업을 실행할 수 없습니다.",
        "host_boot_hold" => "재개 대기 중에는 외부 연결 작업을 실행할 수 없습니다.",
        "invalid_oauth_input" => "로그인 설정을 확인하세요.",
        "personal_read_denied" => "이 대화의 작업 허용을 확인하세요.",
        "protected_storage_unavailable" => {
            "열쇠 보관함에 저장하거나 읽지 못했어요. 보관함이 잠겼으면 풀고 다시 시도해 주세요."
        }
        "revocation_unconfirmed" => "해제 결과를 확인할 수 없습니다. 목록을 다시 확인하세요.",
        "source_unavailable" => "서비스에 연결하지 못했습니다. 잠시 뒤 다시 시도하세요.",
        _ => "상태를 확인하지 못했습니다. 새로고침 후 다시 시도하세요.",
    }
}

#[derive(Deserialize)]
struct BotListEnvelope {
    #[serde(default)]
    bots: Vec<PersonalBotSummary>,
}

#[derive(Deserialize)]
struct ConversationEnvelope {
    #[serde(rename = "conversationId")]
    conversation_id: String,
}

#[derive(Deserialize)]
struct WorkflowsEnvelope {
    #[serde(default)]
    workflows: Vec<PersonalWorkflowSummary>,
}

#[derive(Deserialize)]
struct RefreshEnvelope {
    #[serde(rename = "connectionId")]
    connection_id: String,
}

fn encode_segment(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

impl DeskClient {
    async fn personal_send_json<B, T>(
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
        let mut req = self
            .authorized_request(method, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store");
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(resp).await
    }

    pub async fn get_personal_management(&self) -> Result<PersonalManagementResponse, DeskError> {
        self.personal_send_json(
            Method::GET,
            "api/personal-connections/management",
            Option::<&()>::None,
        )
        .await
    }

    pub async fn link_personal_slack(
        &self,
        connector_id: &str,
    ) -> Result<PersonalLinkResponse, DeskError> {
        let body = json!({ "connectorId": connector_id });
        self.personal_send_json(
            Method::POST,
            "api/personal-connections/slack-link",
            Some(&body),
        )
        .await
    }

    pub async fn link_personal_imap(
        &self,
        connector_id: &str,
    ) -> Result<PersonalLinkResponse, DeskError> {
        let body = json!({ "connectorId": connector_id });
        self.personal_send_json(
            Method::POST,
            "api/personal-connections/imap-link",
            Some(&body),
        )
        .await
    }

    pub async fn set_personal_alias(
        &self,
        connection_id: &str,
        version: i64,
        alias: &str,
    ) -> Result<(), DeskError> {
        if !validate_personal_alias(alias) {
            return Err(DeskError::Protocol("invalid_input".to_string()));
        }
        let body = json!({
            "connectionId": connection_id,
            "version": version,
            "alias": alias,
        });
        let _: Value = self
            .personal_send_json(Method::PUT, "api/personal-connections/alias", Some(&body))
            .await?;
        Ok(())
    }

    pub async fn start_personal_oauth(
        &self,
        service_kind: &str,
        client_id: Option<&str>,
        remember_secrets: bool,
        expected_scopes: &[String],
    ) -> Result<PersonalOAuthStartResponse, DeskError> {
        let connector_id = personal_connector_id(service_kind);
        let path = format!(
            "api/connectors/{}/oauth/start",
            encode_segment(&connector_id)
        );
        let trimmed = client_id.map(str::trim).filter(|v| !v.is_empty());
        let mut body = json!({
            "kind": service_kind,
            "personal": true,
            "rememberSecrets": remember_secrets,
        });
        if let Some(cid) = trimmed {
            body["clientId"] = json!(cid);
        }
        let start: PersonalOAuthStartResponse = self
            .personal_send_json(Method::POST, &path, Some(&body))
            .await?;
        validate_google_authorize_url(&start.authorize_url, &start.state, expected_scopes)?;
        Ok(start)
    }

    pub async fn complete_personal_oauth(
        &self,
        service_kind: &str,
        state: &str,
        session: &str,
    ) -> Result<PersonalOAuthCompleteResponse, DeskError> {
        let connector_id = personal_connector_id(service_kind);
        let path = format!(
            "api/connectors/{}/oauth/complete",
            encode_segment(&connector_id)
        );
        let body = json!({
            "personal": true,
            "state": state,
            "session": session,
        });
        self.personal_send_json(Method::POST, &path, Some(&body))
            .await
    }

    pub async fn cancel_personal_oauth(
        &self,
        service_kind: &str,
        state: &str,
        session: &str,
    ) -> Result<(), DeskError> {
        let connector_id = personal_connector_id(service_kind);
        let path = format!(
            "api/connectors/{}/oauth/cancel",
            encode_segment(&connector_id)
        );
        let body = json!({
            "personal": true,
            "state": state,
            "session": session,
        });
        let _: Value = self
            .personal_send_json(Method::POST, &path, Some(&body))
            .await?;
        Ok(())
    }

    pub async fn refresh_personal_oauth(
        &self,
        connector_id: &str,
        connection_id: &str,
    ) -> Result<String, DeskError> {
        let path = format!(
            "api/connectors/{}/oauth/refresh",
            encode_segment(connector_id)
        );
        let body = json!({ "connectionId": connection_id });
        let resp: RefreshEnvelope = self
            .personal_send_json(Method::POST, &path, Some(&body))
            .await?;
        if resp.connection_id != connection_id {
            return Err(DeskError::Protocol("permission_changed".to_string()));
        }
        Ok(resp.connection_id)
    }

    pub async fn preview_personal_revoke(
        &self,
        connector_id: &str,
        connection_id: &str,
    ) -> Result<PersonalRevokePreviewResponse, DeskError> {
        let path = format!(
            "api/connectors/{}/oauth/revoke-preview",
            encode_segment(connector_id)
        );
        let body = json!({ "connectionId": connection_id });
        self.personal_send_json(Method::POST, &path, Some(&body))
            .await
    }

    pub async fn confirm_personal_revoke(
        &self,
        connector_id: &str,
        connection_id: &str,
        preview_id: &str,
    ) -> Result<PersonalRevokeResponse, DeskError> {
        let path = format!(
            "api/connectors/{}/oauth/revoke",
            encode_segment(connector_id)
        );
        let body = json!({
            "connectionId": connection_id,
            "previewId": preview_id,
            "confirm": true,
        });
        self.personal_send_json(Method::POST, &path, Some(&body))
            .await
    }

    pub async fn unlink_personal_connection(&self, connection_id: &str) -> Result<(), DeskError> {
        let path = format!(
            "api/personal-connections/revoke/{}",
            encode_segment(connection_id)
        );
        let _: Value = self
            .personal_send_json(Method::DELETE, &path, Option::<&()>::None)
            .await?;
        Ok(())
    }

    pub async fn set_personal_permission(
        &self,
        connection_id: &str,
        grant: &PersonalGrantKey,
        allow: bool,
    ) -> Result<(), DeskError> {
        let direct = grant.context_kind == "direct";
        let path = if direct {
            "api/personal-connections/chat-permission"
        } else {
            "api/personal-connections/workflow-permission"
        };
        let mut body = json!({
            "connectorId": connection_id,
            "operation": grant.operation,
            "botId": grant.bot_id,
            "allow": allow,
        });
        if direct {
            body["conversationId"] = json!(grant.context_id);
        } else {
            body["workflowId"] = json!(grant.context_id);
        }
        let _: Value = self
            .personal_send_json(Method::PUT, path, Some(&body))
            .await?;
        Ok(())
    }

    pub async fn list_active_personal_bots(&self) -> Result<Vec<PersonalBotSummary>, DeskError> {
        let env: BotListEnvelope = self
            .personal_send_json(Method::GET, "api/bots", Option::<&()>::None)
            .await?;
        Ok(env
            .bots
            .into_iter()
            .filter(|b| b.state == "active")
            .collect())
    }

    pub async fn resolve_personal_direct_conversation(
        &self,
        bot_id: &str,
    ) -> Result<String, DeskError> {
        let path = format!("api/bots/{}/messages?limit=1", encode_segment(bot_id));
        let env: ConversationEnvelope = self
            .personal_send_json(Method::GET, &path, Option::<&()>::None)
            .await?;
        Ok(env.conversation_id)
    }

    pub async fn list_personal_bot_workflows(
        &self,
        bot_id: &str,
        connection_id: &str,
    ) -> Result<Vec<PersonalWorkflowSummary>, DeskError> {
        let path = format!("api/bots/{}/workflows", encode_segment(bot_id));
        let env: WorkflowsEnvelope = self
            .personal_send_json(Method::GET, &path, Option::<&()>::None)
            .await?;
        Ok(env
            .workflows
            .into_iter()
            .filter(|w| {
                w.enabled
                    && w.definition.steps.first().is_some_and(|step| {
                        step.kind == "connector_read"
                            && step.operation.as_deref() == Some("mail.list")
                            && step.connector_id.as_deref() == Some(connection_id)
                    })
            })
            .collect())
    }

    pub async fn execute_personal_chat_read(
        &self,
        bot_id: &str,
        conversation_id: &str,
        connection_id: &str,
        operation: &str,
        request_id: &str,
        args: Value,
    ) -> Result<PersonalChatAnswer, DeskError> {
        let path = format!("api/bots/{}/messages", encode_segment(bot_id));
        let body = json!({
            "conversationId": conversation_id,
            "content": operation,
            "personalRead": {
                "connectorId": connection_id,
                "operation": operation,
                "requestId": request_id,
                "args": args,
            },
        });
        let answer: PersonalChatAnswer = self
            .personal_send_json(Method::POST, &path, Some(&body))
            .await?;
        if answer.request_id != request_id || answer.conversation_id != conversation_id {
            return Err(DeskError::Protocol("permission_changed".to_string()));
        }
        Ok(answer)
    }

    pub async fn run_personal_bot_workflow(
        &self,
        bot_id: &str,
        workflow_id: &str,
        workflow_run_id: &str,
    ) -> Result<PersonalWorkflowOutcome, DeskError> {
        let path = format!(
            "api/bots/{}/workflows/{}/run",
            encode_segment(bot_id),
            encode_segment(workflow_id)
        );
        let body = json!({ "workflowRunId": workflow_run_id });
        let resp: PersonalWorkflowRunResponse = self
            .personal_send_json(Method::POST, &path, Some(&body))
            .await?;
        Ok(resp.outcome)
    }

    pub async fn list_personal_actions(
        &self,
    ) -> Result<Vec<crate::parity::PersonalActionView>, DeskError> {
        let raw: Value = self
            .personal_send_json(
                Method::GET,
                "api/personal-connections/actions",
                Option::<&()>::None,
            )
            .await?;
        let arr = raw["actions"]
            .as_array()
            .ok_or_else(|| DeskError::Protocol("invalid_personal_actions".to_string()))?;
        arr.iter()
            .map(crate::parity::parse_personal_action_value)
            .collect()
    }

    pub async fn get_personal_action(
        &self,
        action_id: &str,
    ) -> Result<crate::parity::PersonalActionView, DeskError> {
        if !crate::parity::is_valid_personal_action_id(action_id) {
            return Err(DeskError::InvalidConfig("invalid action_id".to_string()));
        }
        let path = format!("api/personal-connections/actions/{action_id}");
        let raw: Value = self
            .personal_send_json(Method::GET, &path, Option::<&()>::None)
            .await?;
        crate::parity::parse_personal_action_value(&raw["action"])
    }

    pub async fn execute_personal_action(
        &self,
        action_id: &str,
        decision: &crate::parity::PersonalActionDecision,
    ) -> Result<crate::parity::PersonalActionOutcomeView, DeskError> {
        if !crate::parity::is_valid_personal_action_id(action_id) {
            return Err(DeskError::InvalidConfig("invalid action_id".to_string()));
        }
        if decision.approval_id.trim().is_empty()
            || decision.canonical_payload_sha256.trim().is_empty()
            || decision.effect_id.trim().is_empty()
        {
            return Err(DeskError::InvalidConfig(
                "incomplete action decision".to_string(),
            ));
        }
        let path = format!("api/personal-connections/actions/{action_id}/execute");
        let url = self.config().http_url(&path)?;
        let resp = self
            .authorized_request(Method::POST, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .json(decision)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        crate::parity::decode_personal_action_http_result(status, &text, false)
    }

    pub async fn reconcile_personal_action(
        &self,
        action_id: &str,
        provider_result_id: Option<&str>,
    ) -> Result<crate::parity::PersonalActionOutcomeView, DeskError> {
        if !crate::parity::is_valid_personal_action_id(action_id) {
            return Err(DeskError::InvalidConfig("invalid action_id".to_string()));
        }
        let mut body = json!({});
        if let Some(pid) = provider_result_id.map(str::trim).filter(|s| !s.is_empty()) {
            if !crate::parity::is_valid_provider_result_id(pid) {
                return Err(DeskError::InvalidConfig(
                    "invalid provider_result_id".to_string(),
                ));
            }
            body["providerResultId"] = json!(pid);
        }
        let path = format!("api/personal-connections/actions/{action_id}/reconcile");
        let url = self.config().http_url(&path)?;
        let resp = self
            .authorized_request(Method::POST, url)?
            .header(reqwest::header::CACHE_CONTROL, "no-store")
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        crate::parity::decode_personal_action_http_result(status, &text, true)
    }

    pub async fn get_personal_action_audit(
        &self,
        action_id: &str,
    ) -> Result<Vec<crate::parity::PersonalActionAuditEntry>, DeskError> {
        if !crate::parity::is_valid_personal_action_id(action_id) {
            return Err(DeskError::InvalidConfig("invalid action_id".to_string()));
        }
        let path = format!("api/personal-connections/actions/{action_id}/audit");
        let raw: Value = self
            .personal_send_json(Method::GET, &path, Option::<&()>::None)
            .await?;
        crate::parity::parse_personal_action_audit_value(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown_for(code: &str) -> &'static str {
        let refused = DeskError::HttpStatus {
            status: 503,
            message: format!(
                r#"{{"error":{{"code":"{code}","message":"Personal account request failed"}}}}"#
            ),
        };
        personal_error_label_ko(&personal_error_reason(&refused))
    }

    #[test]
    fn a_storage_refusal_says_why_and_what_to_do() {
        assert_eq!(
            shown_for("protected_storage_unavailable"),
            "열쇠 보관함에 저장하거나 읽지 못했어요. 보관함이 잠겼으면 풀고 다시 시도해 주세요."
        );
    }

    #[test]
    fn a_refusal_the_app_does_not_know_keeps_the_general_message() {
        assert_eq!(
            shown_for("a_code_from_a_newer_server"),
            "상태를 확인하지 못했습니다. 새로고침 후 다시 시도하세요."
        );
    }

    #[test]
    fn alias_validation_matches_server_rules() {
        assert!(validate_personal_alias(""));
        assert!(validate_personal_alias("  업무 계정  "));
        assert!(validate_personal_alias(&"가".repeat(40)));
        assert!(!validate_personal_alias(&"가".repeat(41)));
        assert!(!validate_personal_alias("업무\n계정"));
        assert!(!validate_personal_alias("업무\u{200b}계정"));
        assert!(!validate_personal_alias("업무\u{202e}계정"));
        assert!(!validate_personal_alias("\u{feff}업무"));
    }

    #[test]
    fn authorize_url_validation_rejects_wrong_origin_or_scope() {
        let scopes = vec![
            "openid".to_string(),
            "https://www.googleapis.com/auth/gmail.readonly".to_string(),
        ];
        assert!(
            validate_google_authorize_url(
                "https://accounts.google.com/o/oauth2/v2/auth?state=abc&scope=openid+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.readonly",
                "abc",
                &scopes,
            )
            .is_ok()
        );
        assert!(
            validate_google_authorize_url(
                "https://evil.example/o/oauth2/v2/auth?state=abc&scope=openid+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.readonly",
                "abc",
                &scopes,
            )
            .is_err()
        );
        assert!(
            validate_google_authorize_url(
                "https://accounts.google.com/o/oauth2/v2/auth?state=wrong&scope=openid+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fgmail.readonly",
                "abc",
                &scopes,
            )
            .is_err()
        );
    }

    #[test]
    fn request_guard_advances_monotonically_and_rejects_stale_tickets() {
        let mut guard = PersonalRequestGuard::default();
        let t1 = guard.advance();
        assert!(guard.matches(t1));
        let t2 = guard.advance();
        assert!(!guard.matches(t1));
        assert!(guard.matches(t2));
    }

    #[test]
    fn personal_link_response_and_error_labels_match_server_contract() {
        let slack: PersonalLinkResponse = serde_json::from_value(json!({
            "connectionId": "pc-slack-1",
            "authMode": "bot_token"
        }))
        .unwrap();
        assert_eq!(slack.connection_id, "pc-slack-1");
        assert_eq!(slack.auth_mode, "bot_token");

        let imap: PersonalLinkResponse = serde_json::from_value(json!({
            "connectionId": "pc-imap-1",
            "authMode": "app_password"
        }))
        .unwrap();
        assert_eq!(imap.connection_id, "pc-imap-1");
        assert_eq!(imap.auth_mode, "app_password");

        assert_eq!(
            personal_error_label_ko("already_linked"),
            "이미 개인 계정에 연결되어 있습니다."
        );
        assert_eq!(
            personal_error_label_ko("personal_connection_not_found"),
            "연결된 커넥터를 찾지 못했습니다."
        );
        assert_eq!(
            personal_error_label_ko("invalid_imap_config"),
            "IMAP 호스트, 포트, 계정 또는 메일함 설정을 확인하세요."
        );
        assert_eq!(
            personal_error_label_ko("estop_active"),
            "전체 봇 멈춤이 켜져 있어 작업을 실행할 수 없습니다."
        );
        assert_eq!(
            personal_error_label_ko("host_boot_hold"),
            "재개 대기 중에는 외부 연결 작업을 실행할 수 없습니다."
        );
    }
}
