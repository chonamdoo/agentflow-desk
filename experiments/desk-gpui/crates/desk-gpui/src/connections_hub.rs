use std::ops::Range;

use desk_protocol::{
    ChannelCapabilities, ConnectionsCapabilitiesResponse, ExternalBotTokenPairResponse,
    ExternalConnectorKind, ExternalConnectorStatus, ExternalPairedBotView,
    IssuedExternalBotPairingCodeResponse, PairExternalBotRequest, PairedBotAvailability,
    PairedBotGrantType, PairedBotToolPolicy, PairedBotWriteMode, secret_requests::wipe_string,
};
use gpui::{
    App, Bounds, ClipboardItem, Context, Div, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    ShapedLine, SharedString, Stateful, Styled, TextRun, UTF16Selection, UnderlineStyle, Window,
    div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{
    ComposerBuffer, MAX_SINGLE_LINE_CANVAS_BYTES, clamp_single_line_canvas_text,
};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, danger_pill_colors, dim, opacity, radius,
    space, status_pill, type_scale,
};
use crate::ui_components::{
    render_primary_button, render_secondary_button_frame, render_sunk_toggle_group,
};

pub const EXTERNAL_BOT_SECURITY_CONTRACT: &str = "읽기 전용 · 도구 실행 꺼짐";
pub const GMAIL_CAPABILITY_LABEL: &str = "읽기 · 검색 · 초안 · 승인 후 답장 발송";
pub const GMAIL_READ_ONLY_CAPABILITY_LABEL: &str = "읽기 · 검색 · 초안 (발송 권한 없음)";
pub const GMAIL_APPROVAL_LOCK_LABEL: &str = "보내기 전 승인 묻기";
pub const IMAP_CAPABILITY_LABEL: &str = "읽기 전용 · SMTP 발송 미지원";
pub const THREADS_CAPABILITY_LABEL: &str = "승인 후 게시";
pub const THREADS_READ_ONLY_CAPABILITY_LABEL: &str = "기본 프로필 읽기 전용 (게시 권한 없음)";
pub const CAPABILITY_UNAVAILABLE_LABEL: &str = "연결 기능 정보 확인 전 · 발송 비활성";
pub const GMAIL_LIVE_SEND_LABEL: &str = "수신 · 초안 · 승인 후 발송";
pub const GMAIL_LIVE_READ_ONLY_LABEL: &str = "읽기 전용 · 발송 권한 없음";
pub const THREADS_LIVE_PUBLISH_LABEL: &str = "수신 · 승인 후 게시";
pub const THREADS_LIVE_READ_ONLY_LABEL: &str = "수신 전용 · 게시 권한 없음";
pub const SOCIAL_PUBLISH_ONLY_LABEL: &str = "메시지 수신 미지원 · 승인 후 게시";
pub const SOCIAL_PUBLISH_DISABLED_LABEL: &str = "메시지 수신 미지원 · 게시 비활성";
pub const MESSENGER_SEND_LABEL: &str = "수신 · 승인 후 발송";
pub const MESSENGER_READ_ONLY_LABEL: &str = "수신 전용 · 발송 권한 없음";
pub const MCP_SCOPE_ALL_ALLOWED_LABEL: &str = "모든 허용된 봇";
pub const MCP_SCOPE_SELECTED_ONLY_LABEL: &str = "선택한 봇만";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionsHubTab {
    #[default]
    Mcp,
    Channels,
    ExternalBots,
}

impl ConnectionsHubTab {
    pub const ALL: [Self; 3] = [Self::Mcp, Self::Channels, Self::ExternalBots];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Mcp => "도구 MCP",
            Self::Channels => "메신저·이메일 채널",
            Self::ExternalBots => "외부 봇 연결",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Mcp => "봇이 사용할 MCP 도구를 설치하고 적용 범위를 관리합니다.",
            Self::Channels => "메신저·이메일·소셜 계정 연결과 승인 정책을 관리합니다.",
            Self::ExternalBots => "외부 봇은 읽기 전용으로 참여하며 도구를 실행할 수 없습니다.",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Mcp => "connections-hub-tab-mcp",
            Self::Channels => "connections-hub-tab-channels",
            Self::ExternalBots => "connections-hub-tab-external-bots",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpBotScope {
    AllAllowedBots,
    SelectedBotsOnly(usize),
}

impl McpBotScope {
    pub fn from_target_bot_ids(target_bot_ids: &[String]) -> Self {
        if target_bot_ids.is_empty() {
            Self::AllAllowedBots
        } else {
            Self::SelectedBotsOnly(target_bot_ids.len())
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AllAllowedBots => MCP_SCOPE_ALL_ALLOWED_LABEL,
            Self::SelectedBotsOnly(_) => MCP_SCOPE_SELECTED_ONLY_LABEL,
        }
    }

    pub fn detail(self) -> String {
        match self {
            Self::AllAllowedBots => {
                "선택한 봇이 없으면 모든 허용된 봇에 이 도구가 적용됩니다.".to_string()
            }
            Self::SelectedBotsOnly(count) => {
                format!("선택한 봇 {count}개에만 이 도구가 적용됩니다.")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalBotCatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub status_label: &'static str,
    pub status_tone: StatusTone,
    pub summary: &'static str,
    pub detail: &'static str,
}

pub const EXTERNAL_BOT_CATALOG: [ExternalBotCatalogEntry; 2] = [
    ExternalBotCatalogEntry {
        id: "muse-bot",
        name: "뮤즈봇 (muse.ai)",
        status_label: "준비 중",
        status_tone: StatusTone::Idle,
        summary: "읽기 전용 · 도구 실행 꺼짐 상태로 허용된 대화방에 참여합니다.",
        detail: "외부 봇 서버 연동이 열리면 1회용 참여 키와 계정 연결 흐름을 활성화할 수 있습니다.",
    },
    ExternalBotCatalogEntry {
        id: "pickle-bot",
        name: "피클 (Pickle)",
        status_label: "준비 중",
        status_tone: StatusTone::Idle,
        summary: "외부 봇 연결 규격이 열리면 같은 읽기 전용 보호 규칙으로 연결됩니다.",
        detail: "현재는 전용 어댑터 연동을 준비하고 있습니다.",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalBotsLoadError {
    Disabled,
    LocalOnly,
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ExternalBotsLoadState {
    #[default]
    Idle,
    Loading,
    Loaded(Vec<ExternalPairedBotView>),
    Disabled,
    LocalOnly,
    Error(String),
}

const PAIRED_BOT_MIN_ID_LEN: usize = 2;
const PAIRED_BOT_MAX_ID_LEN: usize = 32;
const PAIRED_BOT_MAX_DISPLAY_NAME_LEN: usize = 64;
const PAIRED_BOT_MAX_ROLE_LEN: usize = 64;
const PAIRED_BOT_MAX_CODE_LEN: usize = 256;
const PAIRED_BOT_MAX_PROVIDER_ID_LEN: usize = 64;
const PAIRED_BOT_MAX_ENDPOINT_URL_LEN: usize = 512;
const PAIRED_BOT_RESERVED_IDS: &[&str] = &["owner", "all", "system"];
const DEFAULT_PAIR_ROLE: &str = "보조";
const DEFAULT_PAIR_PROVIDER_ID: &str = "muse_ai";

pub const EXTERNAL_BOT_PROVIDER_OPTIONS: [(&str, &str); 3] = [
    ("muse_ai", "뮤즈 스튜디오"),
    ("pickle", "피클"),
    ("external_paired", "외부 연결"),
];

pub fn external_bot_provider_label(provider_id: &str) -> String {
    match provider_id.trim() {
        "muse_ai" | "muse" => "뮤즈 스튜디오".to_string(),
        "pickle" => "피클".to_string(),
        "external_paired" => "외부 연결".to_string(),
        other if !other.is_empty() => other.to_string(),
        _ => "외부 연결".to_string(),
    }
}

pub fn format_external_bot_error_ko(code: &str) -> Option<&'static str> {
    match code {
        "feature_disabled" => Some("외부 봇 연결 기능이 아직 꺼져 있어요."),
        "local_confirmation_required" => {
            Some("이 기기에서 직접 연 관리자 화면에서만 실행할 수 있어요.")
        }
        "pairing_code_invalid" => Some("연결 코드가 올바르지 않아요. 다시 확인해 주세요."),
        "pairing_code_expired" => Some("연결 코드가 만료됐어요. 새 코드를 발급해 주세요."),
        "pairing_code_consumed" => Some("이미 사용한 연결 코드예요. 새 코드를 발급해 주세요."),
        "too_many_attempts" => {
            Some("시도 횟수가 너무 많아요. 잠시 뒤 새 코드로 다시 시도해 주세요.")
        }
        "pkce_invalid" => Some("연결 보안 확인 값이 올바르지 않아요. 다시 시도해 주세요."),
        "bot_id_taken" => Some("이미 같은 ID로 연결된 외부 봇이 있어요."),
        "bot_not_found" => Some("연결된 외부 봇을 찾을 수 없어요."),
        "bot_revoked" => Some(
            "이미 연결이 해제된 외부 봇이에요. 다시 연결하려면 이 봇 ID로 새 코드를 발급해 주세요.",
        ),
        "bot_id_mismatch" => Some("연결 코드에 지정된 봇 ID와 입력한 봇 ID가 달라요."),
        "cache_full" => Some("대기 중인 연결 요청이 너무 많아요. 잠시 뒤 다시 시도해 주세요."),
        "secret_leak_detected" => {
            Some("허용되지 않는 주소나 민감한 정보가 들어 있어 요청을 막았어요.")
        }
        "validation_failed" => Some(
            "입력한 봇 정보를 다시 확인해 주세요. 봇 ID는 영문 소문자로 시작하는 2~32자여야 해요.",
        ),
        "invalid_config" => Some("제공 서비스나 주소 형식이 올바르지 않아요."),
        "invalid_response" => {
            Some("서버 응답 형식을 확인하지 못했어요. 잠시 뒤 다시 시도해 주세요.")
        }
        "write_mode_escalation" | "tool_policy_escalation" | "host_access_escalation" => {
            Some("외부 봇은 읽기 전용 · 도구 실행 꺼짐 · 호스트 접근 차단으로만 연결할 수 있어요.")
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExternalBotsActionMode {
    #[default]
    IssueCode,
    RegisterWithCode,
}

impl ExternalBotsActionMode {
    pub const ALL: [Self; 2] = [Self::IssueCode, Self::RegisterWithCode];

    pub const fn label(self) -> &'static str {
        match self {
            Self::IssueCode => "참여 코드 발급",
            Self::RegisterWithCode => "코드로 등록",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::IssueCode => "external-bots-mode-issue",
            Self::RegisterWithCode => "external-bots-mode-register",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalBotPairField {
    IssueTargetBotId,
    PairBotId,
    PairDisplayName,
    PairRole,
    PairEndpointUrl,
    PairCode,
}

impl ExternalBotPairField {
    pub const REGISTER_ORDER: [Self; 5] = [
        Self::PairBotId,
        Self::PairDisplayName,
        Self::PairRole,
        Self::PairEndpointUrl,
        Self::PairCode,
    ];

    const fn index(self) -> usize {
        match self {
            Self::IssueTargetBotId => 0,
            Self::PairBotId => 1,
            Self::PairDisplayName => 2,
            Self::PairRole => 3,
            Self::PairEndpointUrl => 4,
            Self::PairCode => 5,
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::IssueTargetBotId => "external-bot-target-id-input",
            Self::PairBotId => "external-bot-pair-id-input",
            Self::PairDisplayName => "external-bot-pair-name-input",
            Self::PairRole => "external-bot-pair-role-input",
            Self::PairEndpointUrl => "external-bot-pair-endpoint-input",
            Self::PairCode => "external-bot-pair-code-input",
        }
    }

    const fn is_monospace(self) -> bool {
        matches!(
            self,
            Self::IssueTargetBotId | Self::PairBotId | Self::PairCode
        )
    }

    const fn belongs_to_mode(self, mode: ExternalBotsActionMode) -> bool {
        match mode {
            ExternalBotsActionMode::IssueCode => matches!(self, Self::IssueTargetBotId),
            ExternalBotsActionMode::RegisterWithCode => !matches!(self, Self::IssueTargetBotId),
        }
    }

    fn next_in_register_form(self, reverse: bool) -> Self {
        let Some(pos) = Self::REGISTER_ORDER.iter().position(|f| *f == self) else {
            return self;
        };
        let len = Self::REGISTER_ORDER.len();
        let next = if reverse {
            (pos + len - 1) % len
        } else {
            (pos + 1) % len
        };
        Self::REGISTER_ORDER[next]
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ExternalBotPairFormDraft {
    pub issue_target_bot_id: String,
    pub code: String,
    pub bot_id: String,
    pub display_name: String,
    pub role: String,
    pub provider_id: String,
    pub endpoint_url: String,
}

impl std::fmt::Debug for ExternalBotPairFormDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let code_display = if self.code.is_empty() {
            ""
        } else {
            "[REDACTED]"
        };
        f.debug_struct("ExternalBotPairFormDraft")
            .field("issue_target_bot_id", &self.issue_target_bot_id)
            .field("code", &code_display)
            .field("bot_id", &self.bot_id)
            .field("display_name", &self.display_name)
            .field("role", &self.role)
            .field("provider_id", &self.provider_id)
            .field("endpoint_url", &self.endpoint_url)
            .finish()
    }
}

impl Drop for ExternalBotPairFormDraft {
    fn drop(&mut self) {
        wipe_string(&mut self.code);
    }
}

impl Default for ExternalBotPairFormDraft {
    fn default() -> Self {
        Self {
            issue_target_bot_id: String::new(),
            code: String::new(),
            bot_id: String::new(),
            display_name: String::new(),
            role: DEFAULT_PAIR_ROLE.to_string(),
            provider_id: DEFAULT_PAIR_PROVIDER_ID.to_string(),
            endpoint_url: String::new(),
        }
    }
}

impl ExternalBotPairFormDraft {
    pub fn field_value(&self, field: ExternalBotPairField) -> &str {
        match field {
            ExternalBotPairField::IssueTargetBotId => &self.issue_target_bot_id,
            ExternalBotPairField::PairBotId => &self.bot_id,
            ExternalBotPairField::PairDisplayName => &self.display_name,
            ExternalBotPairField::PairRole => &self.role,
            ExternalBotPairField::PairEndpointUrl => &self.endpoint_url,
            ExternalBotPairField::PairCode => &self.code,
        }
    }

    pub fn set_field_value(&mut self, field: ExternalBotPairField, value: String) {
        match field {
            ExternalBotPairField::IssueTargetBotId => self.issue_target_bot_id = value,
            ExternalBotPairField::PairBotId => self.bot_id = value,
            ExternalBotPairField::PairDisplayName => self.display_name = value,
            ExternalBotPairField::PairRole => self.role = value,
            ExternalBotPairField::PairEndpointUrl => self.endpoint_url = value,
            ExternalBotPairField::PairCode => {
                wipe_string(&mut self.code);
                self.code = value;
            }
        }
    }

    pub fn clear_registration_fields(&mut self) {
        wipe_string(&mut self.code);
        self.bot_id.clear();
        self.display_name.clear();
        self.role = DEFAULT_PAIR_ROLE.to_string();
        self.provider_id = DEFAULT_PAIR_PROVIDER_ID.to_string();
        self.endpoint_url.clear();
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ExternalBotPairConfirmation {
    pub code: String,
    pub bot_id: String,
    pub display_name: String,
    pub role: String,
    pub provider_id: String,
    pub endpoint_url: Option<String>,
    pub is_reconnect: bool,
    pub allowed_room_ids: Option<Vec<String>>,
}

impl Drop for ExternalBotPairConfirmation {
    fn drop(&mut self) {
        wipe_string(&mut self.code);
    }
}

impl std::fmt::Debug for ExternalBotPairConfirmation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalBotPairConfirmation")
            .field("code", &"[REDACTED]")
            .field("bot_id", &self.bot_id)
            .field("display_name", &self.display_name)
            .field("role", &self.role)
            .field("provider_id", &self.provider_id)
            .field("endpoint_url", &self.endpoint_url)
            .field("is_reconnect", &self.is_reconnect)
            .field("allowed_room_ids", &self.allowed_room_ids)
            .finish()
    }
}

impl ExternalBotPairConfirmation {
    pub fn to_request(&self) -> PairExternalBotRequest {
        PairExternalBotRequest {
            grant_type: PairedBotGrantType::Pairing,
            code: Some(self.code.clone()),
            refresh_token: None,
            bot_id: self.bot_id.clone(),
            display_name: Some(self.display_name.clone()),
            role: Some(self.role.clone()),
            avatar: None,
            color: None,
            code_verifier: None,
            code_challenge_s256: None,
            provider_id: Some(self.provider_id.clone()),
            endpoint_url: self.endpoint_url.clone(),
        }
    }
}

fn validate_bot_id_format(raw: &str) -> Result<(), &'static str> {
    let bytes = raw.as_bytes();
    if bytes.len() < PAIRED_BOT_MIN_ID_LEN || bytes.len() > PAIRED_BOT_MAX_ID_LEN {
        return Err(
            "입력한 봇 정보를 다시 확인해 주세요. 봇 ID는 영문 소문자로 시작하는 2~32자여야 해요.",
        );
    }
    if !bytes[0].is_ascii_lowercase()
        || !bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err(
            "입력한 봇 정보를 다시 확인해 주세요. 봇 ID는 영문 소문자로 시작하는 2~32자여야 해요.",
        );
    }
    if PAIRED_BOT_RESERVED_IDS.contains(&raw) {
        return Err("예약된 봇 ID는 사용할 수 없어요. 다른 ID를 입력해 주세요.");
    }
    Ok(())
}

fn validate_bounded_display_text(
    value: &str,
    max_chars: usize,
    err: &'static str,
) -> Result<(), &'static str> {
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        return Err(err);
    }
    Ok(())
}

fn validate_provider_id_format(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > PAIRED_BOT_MAX_PROVIDER_ID_LEN
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
    }
    Ok(trimmed.to_string())
}

fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    let bare = lower
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&lower);
    bare == "localhost"
        || bare.ends_with(".localhost")
        || bare == "::1"
        || bare == "0:0:0:0:0:0:0:1"
        || bare == "0.0.0.0"
        || bare == "127.0.0.1"
        || bare.starts_with("127.")
}

fn validate_optional_endpoint_url(raw: &str) -> Result<Option<String>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > PAIRED_BOT_MAX_ENDPOINT_URL_LEN || trimmed.chars().any(char::is_control) {
        return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err("연결 주소는 https://로 시작하는 주소만 입력할 수 있어요.");
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
    }
    let host = if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
        };
        let suffix = &authority[end + 1..];
        if !suffix.is_empty() {
            let Some(port) = suffix.strip_prefix(':') else {
                return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
            };
            if port.is_empty() || port.parse::<u16>().ok().is_none_or(|p| p == 0) {
                return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
            }
        }
        &authority[..=end]
    } else if let Some((h, port)) = authority.rsplit_once(':') {
        if port.is_empty() || port.parse::<u16>().ok().is_none_or(|p| p == 0) {
            return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
        }
        h
    } else {
        authority
    };
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return Err("제공 서비스나 주소 형식이 올바르지 않아요.");
    }
    if is_loopback_host(host) {
        return Err("허용되지 않는 주소나 민감한 정보가 들어 있어 요청을 막았어요.");
    }
    Ok(Some(trimmed.to_string()))
}

fn validate_pairing_code_format(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > PAIRED_BOT_MAX_CODE_LEN
        || !trimmed.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err("연결 코드가 올바르지 않아요. 다시 확인해 주세요.");
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalBotPairedSummary {
    pub bot_id: String,
    pub pairing_epoch: u64,
    pub locks_intact: bool,
}

impl ExternalBotPairedSummary {
    pub fn from_response_and_wipe(mut resp: ExternalBotTokenPairResponse) -> Self {
        let locks_intact = verify_read_only_security_locks(&resp);
        let summary = Self {
            bot_id: resp.bot_id.clone(),
            pairing_epoch: resp.pairing_epoch,
            locks_intact,
        };
        wipe_string(&mut resp.access_token);
        wipe_string(&mut resp.refresh_token);
        wipe_string(&mut resp.token_family_id);
        summary
    }
}

#[derive(Clone, Default)]
struct RedactedSecret(Option<String>);

impl std::fmt::Debug for RedactedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Some(_) => f.write_str("Some(\"[REDACTED]\")"),
            None => f.write_str("None"),
        }
    }
}

impl Drop for RedactedSecret {
    fn drop(&mut self) {
        if let Some(mut secret) = self.0.take() {
            wipe_string(&mut secret);
        }
    }
}

impl RedactedSecret {
    fn set(&mut self, value: String) {
        if let Some(mut prev) = self.0.take() {
            wipe_string(&mut prev);
        }
        self.0 = Some(value);
    }

    fn take_and_wipe_eq(&mut self, expected: &str) -> bool {
        if let Some(mut secret) = self.0.take() {
            let matched = secret == expected;
            wipe_string(&mut secret);
            matched
        } else {
            false
        }
    }

    fn clear(&mut self) {
        if let Some(mut prev) = self.0.take() {
            wipe_string(&mut prev);
        }
    }
}

fn verify_read_only_security_locks(resp: &ExternalBotTokenPairResponse) -> bool {
    let host_safe = resp.host_access.is_empty() || resp.host_access == "no_host_access";
    let lock_host_safe = resp.security_locks.host_access.is_empty()
        || resp.security_locks.host_access == "no_host_access";
    resp.write_mode == PairedBotWriteMode::ReadOnly
        && resp.tool_policy == PairedBotToolPolicy::NoTools
        && resp.security_locks.write_mode == PairedBotWriteMode::ReadOnly
        && resp.security_locks.tool_policy == PairedBotToolPolicy::NoTools
        && resp.security_locks.read_only
        && resp.security_locks.no_tools
        && resp.security_locks.no_host_access
        && host_safe
        && lock_host_safe
}

#[derive(Debug, Clone, Default)]
pub struct ExternalBotsHubState {
    pub capabilities: Option<ConnectionsCapabilitiesResponse>,
    pub capabilities_error: Option<String>,
    pub bots_state: ExternalBotsLoadState,
    pub action_mode: ExternalBotsActionMode,
    pub issued_code: Option<IssuedExternalBotPairingCodeResponse>,
    pub code_copied: bool,
    pub pair_form: ExternalBotPairFormDraft,
    pub confirm_pair: Option<ExternalBotPairConfirmation>,
    in_flight_pair_code: RedactedSecret,
    in_flight_pair_display_name: Option<String>,
    pub pairing_busy: bool,
    pub pair_busy: bool,
    pub revoking_bot_id: Option<String>,
    pub confirm_revoke_bot_id: Option<String>,
    pub selected_room_ids: Vec<String>,
    pub capabilities_req_seq: u64,
    pub external_bots_req_seq: u64,
    pub pairing_issue_req_seq: u64,
    pub pair_req_seq: u64,
    pub revoke_req_seq: u64,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
}

impl Drop for ExternalBotsHubState {
    fn drop(&mut self) {
        self.clear_issued_code();
    }
}

impl ExternalBotsHubState {
    pub fn clear_issued_code(&mut self) {
        if let Some(mut issued) = self.issued_code.take() {
            wipe_string(&mut issued.code);
        }
        self.code_copied = false;
    }

    pub fn reset(&mut self) {
        let next_caps_seq = self.capabilities_req_seq.wrapping_add(1);
        let next_bots_seq = self.external_bots_req_seq.wrapping_add(1);
        let next_pairing_seq = self.pairing_issue_req_seq.wrapping_add(1);
        let next_pair_seq = self.pair_req_seq.wrapping_add(1);
        let next_revoke_seq = self.revoke_req_seq.wrapping_add(1);
        self.clear_issued_code();
        self.in_flight_pair_code.clear();
        self.in_flight_pair_display_name = None;
        self.pair_form.clear_registration_fields();
        self.pair_form.issue_target_bot_id.clear();
        *self = Self::default();
        self.capabilities_req_seq = next_caps_seq;
        self.external_bots_req_seq = next_bots_seq;
        self.pairing_issue_req_seq = next_pairing_seq;
        self.pair_req_seq = next_pair_seq;
        self.revoke_req_seq = next_revoke_seq;
    }

    pub fn next_capabilities_req_seq(&mut self) -> u64 {
        self.capabilities_req_seq = self.capabilities_req_seq.wrapping_add(1);
        self.capabilities_req_seq
    }

    pub fn begin_capabilities_load(&mut self) -> u64 {
        self.capabilities = None;
        self.capabilities_error = None;
        self.confirm_pair = None;
        self.confirm_revoke_bot_id = None;
        self.next_capabilities_req_seq()
    }

    pub fn next_external_bots_req_seq(&mut self) -> u64 {
        self.external_bots_req_seq = self.external_bots_req_seq.wrapping_add(1);
        self.external_bots_req_seq
    }

    pub fn next_pairing_issue_req_seq(&mut self) -> u64 {
        self.pairing_issue_req_seq = self.pairing_issue_req_seq.wrapping_add(1);
        self.pairing_issue_req_seq
    }

    pub fn next_pair_req_seq(&mut self) -> u64 {
        self.pair_req_seq = self.pair_req_seq.wrapping_add(1);
        self.pair_req_seq
    }

    pub fn next_revoke_req_seq(&mut self) -> u64 {
        self.revoke_req_seq = self.revoke_req_seq.wrapping_add(1);
        self.revoke_req_seq
    }

    pub fn begin_pairing_code_issue(&mut self) -> u64 {
        self.pairing_busy = true;
        self.confirm_pair = None;
        self.action_error = None;
        self.action_notice = None;
        self.next_pairing_issue_req_seq()
    }

    pub fn set_action_mode(&mut self, mode: ExternalBotsActionMode) {
        if self.action_mode != mode {
            self.action_mode = mode;
            self.confirm_pair = None;
            self.action_error = None;
        }
    }

    pub fn update_pair_field(&mut self, field: ExternalBotPairField, value: String) {
        if self.pair_form.field_value(field) == value {
            return;
        }
        self.pair_form.set_field_value(field, value);
        if field != ExternalBotPairField::IssueTargetBotId {
            self.confirm_pair = None;
        }
        self.action_error = None;
    }

    pub fn set_pair_provider(&mut self, provider_id: &str) {
        let trimmed = provider_id.trim();
        if self.pair_form.provider_id != trimmed {
            self.pair_form.provider_id = trimmed.to_string();
            self.confirm_pair = None;
            self.action_error = None;
        }
    }

    pub fn reset_pair_form(&mut self) {
        self.pair_form.clear_registration_fields();
        self.confirm_pair = None;
        self.action_error = None;
        self.action_notice = None;
    }

    pub fn use_issued_code_for_registration(&mut self, now_ms: u64) -> bool {
        let Some(issued) = self.issued_code.as_ref() else {
            return false;
        };
        if is_issued_code_expired(issued, now_ms) {
            self.action_error =
                Some("연결 코드가 만료됐어요. 새 코드를 발급해 주세요.".to_string());
            self.action_notice = None;
            return false;
        }
        wipe_string(&mut self.pair_form.code);
        self.pair_form.code = issued.code.clone();
        if let Some(target_id) = issued.target_bot_id.as_deref()
            && !target_id.trim().is_empty()
        {
            self.pair_form.bot_id = target_id.trim().to_string();
        }
        self.confirm_pair = None;
        self.action_mode = ExternalBotsActionMode::RegisterWithCode;
        self.action_error = None;
        self.action_notice = Some(
            "발급한 참여 코드를 등록 입력란에 넣었습니다. 등록할 대상을 확인한 뒤 등록하세요."
                .to_string(),
        );
        true
    }

    pub fn prefill_reconnect_bot(&mut self, bot_id: &str) -> bool {
        let Some(bot) = self.find_loaded_bot(bot_id) else {
            return false;
        };
        if !is_external_bot_revoked(bot) {
            return false;
        }
        let cloned = bot.clone();
        self.pair_form.issue_target_bot_id = cloned.bot_id.clone();
        self.pair_form.bot_id = cloned.bot_id;
        self.pair_form.display_name = cloned.display_name;
        self.pair_form.role = if cloned.role.trim().is_empty() {
            DEFAULT_PAIR_ROLE.to_string()
        } else {
            cloned.role
        };
        self.pair_form.provider_id = if cloned.provider_id.trim().is_empty() {
            DEFAULT_PAIR_PROVIDER_ID.to_string()
        } else {
            cloned.provider_id
        };
        self.pair_form.endpoint_url = cloned.endpoint_url.unwrap_or_default();
        wipe_string(&mut self.pair_form.code);
        self.selected_room_ids = cloned.allowed_room_ids;
        self.confirm_pair = None;
        self.action_mode = ExternalBotsActionMode::IssueCode;
        self.action_error = None;
        self.action_notice = Some(
            "다시 연결할 봇 정보를 채웠습니다. 이 봇 ID로 새 참여 코드를 발급한 뒤 코드로 등록하세요."
                .to_string(),
        );
        true
    }

    pub fn issue_target_bot_id_for_request(&self) -> Result<Option<String>, &'static str> {
        let trimmed = self.pair_form.issue_target_bot_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        validate_bot_id_format(trimmed)?;
        Ok(Some(trimmed.to_string()))
    }

    fn find_loaded_bot(&self, bot_id: &str) -> Option<&ExternalPairedBotView> {
        match &self.bots_state {
            ExternalBotsLoadState::Loaded(bots) => bots.iter().find(|b| b.bot_id == bot_id),
            _ => None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.pairing_busy || self.pair_busy || self.revoking_bot_id.is_some()
    }

    pub fn pairing_supported(&self) -> bool {
        self.capabilities
            .as_ref()
            .is_some_and(|c| c.external_bots.pairing_supported)
    }

    pub fn one_click_revoke_supported(&self) -> bool {
        self.capabilities
            .as_ref()
            .is_some_and(|c| c.external_bots.one_click_revoke)
    }

    pub fn can_issue_pairing_code(&self, gate_blocked: bool) -> bool {
        !gate_blocked
            && !self.is_busy()
            && self.pairing_supported()
            && !self.selected_room_ids.is_empty()
            && matches!(self.bots_state, ExternalBotsLoadState::Loaded(_))
    }

    pub fn can_register_external_bot(&self, gate_blocked: bool) -> bool {
        !gate_blocked
            && !self.is_busy()
            && self.pairing_supported()
            && matches!(self.bots_state, ExternalBotsLoadState::Loaded(_))
    }

    pub fn is_pair_code_matching_expired(&self, now_ms: u64) -> bool {
        let entered = self.pair_form.code.trim();
        !entered.is_empty()
            && self.issued_code.as_ref().is_some_and(|issued| {
                issued.code == entered && is_issued_code_expired(issued, now_ms)
            })
    }

    fn validate_pair_candidate(
        &self,
        code: &str,
        bot_id: &str,
        display_name: &str,
        role: &str,
        provider_id: &str,
        endpoint_url: &str,
        now_ms: u64,
    ) -> Result<ExternalBotPairConfirmation, &'static str> {
        let clean_code = validate_pairing_code_format(code)?;
        let clean_bot_id = bot_id.trim();
        let clean_name = display_name.trim();
        let clean_role = role.trim();
        if clean_bot_id.is_empty() || clean_name.is_empty() || clean_role.is_empty() {
            return Err("연결 코드, 봇 ID, 이름, 역할을 모두 입력해 주세요.");
        }
        validate_bot_id_format(clean_bot_id)?;
        validate_bounded_display_text(
            clean_name,
            PAIRED_BOT_MAX_DISPLAY_NAME_LEN,
            "봇 이름은 1~64자 이내로 입력해 주세요.",
        )?;
        validate_bounded_display_text(
            clean_role,
            PAIRED_BOT_MAX_ROLE_LEN,
            "역할은 1~64자 이내로 입력해 주세요.",
        )?;
        let clean_provider = validate_provider_id_format(provider_id)?;
        let clean_endpoint = validate_optional_endpoint_url(endpoint_url)?;

        let matched_issued = self
            .issued_code
            .as_ref()
            .filter(|issued| issued.code == clean_code);
        if let Some(issued) = matched_issued {
            if is_issued_code_expired(issued, now_ms) {
                return Err("연결 코드가 만료됐어요. 새 코드를 발급해 주세요.");
            }
            if let Some(target_id) = issued.target_bot_id.as_deref()
                && target_id != clean_bot_id
            {
                return Err("연결 코드에 지정된 봇 ID와 입력한 봇 ID가 달라요.");
            }
        }

        let mut is_reconnect = false;
        if let Some(existing) = self.find_loaded_bot(clean_bot_id) {
            if !is_external_bot_revoked(existing) {
                return Err("이미 같은 ID로 연결된 외부 봇이 있어요.");
            }
            is_reconnect = true;
            if let Some(issued) = matched_issued {
                let target_matches = issued.target_bot_id.as_deref() == Some(clean_bot_id);
                let issued_after_revoke = existing
                    .revoked_at_ms
                    .is_some_and(|revoked_at| issued.issued_at_ms > revoked_at);
                if !target_matches || !issued_after_revoke {
                    return Err(
                        "이미 연결이 해제된 외부 봇이에요. 다시 연결하려면 이 봇 ID로 새 코드를 발급해 주세요.",
                    );
                }
            }
        }

        Ok(ExternalBotPairConfirmation {
            code: clean_code,
            bot_id: clean_bot_id.to_string(),
            display_name: clean_name.to_string(),
            role: clean_role.to_string(),
            provider_id: clean_provider,
            endpoint_url: clean_endpoint,
            is_reconnect,
            allowed_room_ids: matched_issued.map(|issued| issued.allowed_room_ids.clone()),
        })
    }

    pub fn request_pair_confirm(&mut self, now_ms: u64, gate_blocked: bool) -> bool {
        if !self.can_register_external_bot(gate_blocked) {
            return false;
        }
        match self.validate_pair_candidate(
            &self.pair_form.code,
            &self.pair_form.bot_id,
            &self.pair_form.display_name,
            &self.pair_form.role,
            &self.pair_form.provider_id,
            &self.pair_form.endpoint_url,
            now_ms,
        ) {
            Ok(confirmation) => {
                self.confirm_pair = Some(confirmation);
                self.action_error = None;
                self.action_notice = None;
                true
            }
            Err(err) => {
                self.confirm_pair = None;
                self.action_error = Some(err.to_string());
                self.action_notice = None;
                false
            }
        }
    }

    pub fn cancel_pair_confirm(&mut self) {
        self.confirm_pair = None;
    }

    pub fn begin_confirmed_pair(
        &mut self,
        now_ms: u64,
        gate_blocked: bool,
    ) -> Option<(u64, PairExternalBotRequest)> {
        if !self.can_register_external_bot(gate_blocked) {
            return None;
        }
        let pending = self.confirm_pair.clone()?;
        let endpoint = pending.endpoint_url.as_deref().unwrap_or("");
        let verified = match self.validate_pair_candidate(
            &pending.code,
            &pending.bot_id,
            &pending.display_name,
            &pending.role,
            &pending.provider_id,
            endpoint,
            now_ms,
        ) {
            Ok(v) => v,
            Err(err) => {
                self.confirm_pair = None;
                self.action_error = Some(err.to_string());
                self.action_notice = None;
                return None;
            }
        };
        let req = verified.to_request();
        self.in_flight_pair_code.set(verified.code.clone());
        self.in_flight_pair_display_name = Some(verified.display_name.clone());
        self.confirm_pair = None;
        self.pair_busy = true;
        self.action_error = None;
        self.action_notice = None;
        let _ = self.next_external_bots_req_seq();
        Some((self.next_pair_req_seq(), req))
    }

    pub fn apply_paired_bot_with_seq(
        &mut self,
        seq: u64,
        result: Result<ExternalBotPairedSummary, String>,
    ) -> (bool, bool) {
        if seq != self.pair_req_seq {
            return (false, false);
        }
        self.pair_busy = false;
        self.confirm_pair = None;
        let matches_issued = self
            .issued_code
            .as_ref()
            .is_some_and(|issued| self.in_flight_pair_code.take_and_wipe_eq(&issued.code));
        self.in_flight_pair_code.clear();
        let in_flight_name = self.in_flight_pair_display_name.take();
        match result {
            Ok(summary) => {
                if matches_issued {
                    self.clear_issued_code();
                }
                let display_name = in_flight_name
                    .filter(|n| !n.trim().is_empty())
                    .or_else(|| {
                        let draft_name = self.pair_form.display_name.trim();
                        (!draft_name.is_empty()).then(|| draft_name.to_string())
                    })
                    .unwrap_or_else(|| summary.bot_id.clone());
                self.pair_form.clear_registration_fields();
                self.pair_form.issue_target_bot_id.clear();
                if summary.locks_intact {
                    self.action_error = None;
                    let verb = if summary.pairing_epoch > 1 {
                        "다시 연결했습니다"
                    } else {
                        "등록했습니다"
                    };
                    self.action_notice = Some(format!(
                        "{display_name} ({}) 외부 봇을 {verb}. ({EXTERNAL_BOT_SECURITY_CONTRACT})",
                        summary.bot_id
                    ));
                } else {
                    self.action_notice = None;
                    self.action_error = Some(
                        "등록 응답의 읽기 전용 보안 잠금이 확인되지 않았습니다. 목록을 다시 확인하고 필요하면 즉시 연결을 끊어 주세요."
                            .to_string(),
                    );
                }
                (true, true)
            }
            Err(err) => {
                self.action_error = Some(err);
                self.action_notice = None;
                (true, true)
            }
        }
    }

    pub fn can_revoke_bot(&self, bot: &ExternalPairedBotView, gate_blocked: bool) -> bool {
        !gate_blocked
            && !self.is_busy()
            && self.one_click_revoke_supported()
            && !is_external_bot_revoked(bot)
    }

    pub fn toggle_selected_room(&mut self, room_id: &str) {
        let trimmed = room_id.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(idx) = self.selected_room_ids.iter().position(|id| id == trimmed) {
            self.selected_room_ids.remove(idx);
        } else {
            self.selected_room_ids.push(trimmed.to_string());
        }
    }

    pub fn sync_selected_rooms(&mut self, available_room_ids: &[String]) {
        self.selected_room_ids
            .retain(|id| available_room_ids.iter().any(|avail| avail == id));
    }

    pub fn selected_rooms_for_issue(&self, available_room_ids: &[String]) -> Vec<String> {
        self.selected_room_ids
            .iter()
            .filter(|id| available_room_ids.iter().any(|avail| avail == *id))
            .cloned()
            .collect()
    }

    pub fn request_revoke_confirm(&mut self, bot_id: &str, gate_blocked: bool) -> bool {
        let allowed = match &self.bots_state {
            ExternalBotsLoadState::Loaded(bots) => bots
                .iter()
                .find(|bot| bot.bot_id == bot_id)
                .is_some_and(|bot| self.can_revoke_bot(bot, gate_blocked)),
            _ => false,
        };
        if allowed {
            self.confirm_revoke_bot_id = Some(bot_id.to_string());
            self.action_error = None;
            self.action_notice = None;
        }
        allowed
    }

    pub fn cancel_revoke_confirm(&mut self) {
        self.confirm_revoke_bot_id = None;
    }

    pub fn begin_confirmed_revoke(&mut self, bot_id: &str, gate_blocked: bool) -> Option<u64> {
        if self.confirm_revoke_bot_id.as_deref() != Some(bot_id) {
            return None;
        }
        let allowed = match &self.bots_state {
            ExternalBotsLoadState::Loaded(bots) => bots
                .iter()
                .find(|bot| bot.bot_id == bot_id)
                .is_some_and(|bot| self.can_revoke_bot(bot, gate_blocked)),
            _ => false,
        };
        if !allowed {
            return None;
        }
        self.confirm_revoke_bot_id = None;
        self.revoking_bot_id = Some(bot_id.to_string());
        self.action_error = None;
        self.action_notice = None;
        let _ = self.next_external_bots_req_seq();
        Some(self.next_revoke_req_seq())
    }

    pub fn apply_capabilities_result_with_seq(
        &mut self,
        seq: u64,
        result: Result<ConnectionsCapabilitiesResponse, String>,
    ) -> bool {
        if seq < self.capabilities_req_seq {
            return false;
        }
        match result {
            Ok(caps) => {
                self.capabilities = Some(caps);
                self.capabilities_error = None;
            }
            Err(err) => {
                self.capabilities = None;
                self.capabilities_error = Some(err);
                self.confirm_revoke_bot_id = None;
            }
        }
        true
    }

    pub fn apply_bots_result_with_seq(
        &mut self,
        seq: u64,
        result: Result<Vec<ExternalPairedBotView>, ExternalBotsLoadError>,
    ) -> bool {
        if seq < self.external_bots_req_seq {
            return false;
        }
        self.apply_bots_result(result);
        true
    }

    pub fn apply_bots_result(
        &mut self,
        result: Result<Vec<ExternalPairedBotView>, ExternalBotsLoadError>,
    ) {
        self.confirm_revoke_bot_id = None;
        match result {
            Ok(bots) => {
                self.bots_state = ExternalBotsLoadState::Loaded(bots);
            }
            Err(ExternalBotsLoadError::Disabled) => {
                self.clear_issued_code();
                self.confirm_pair = None;
                self.bots_state = ExternalBotsLoadState::Disabled;
            }
            Err(ExternalBotsLoadError::LocalOnly) => {
                self.clear_issued_code();
                self.confirm_pair = None;
                self.bots_state = ExternalBotsLoadState::LocalOnly;
            }
            Err(ExternalBotsLoadError::Failed(msg)) => {
                self.bots_state = ExternalBotsLoadState::Error(msg);
            }
        }
    }

    pub fn apply_issued_code_with_seq(
        &mut self,
        seq: u64,
        result: Result<IssuedExternalBotPairingCodeResponse, String>,
    ) -> bool {
        if seq != self.pairing_issue_req_seq {
            return false;
        }
        self.apply_issued_code(result);
        true
    }

    fn apply_issued_code(&mut self, result: Result<IssuedExternalBotPairingCodeResponse, String>) {
        self.pairing_busy = false;
        self.code_copied = false;
        match result {
            Ok(issued) => {
                self.clear_issued_code();
                self.issued_code = Some(issued);
                self.action_error = None;
                self.action_notice =
                    Some("1회용 참여 키를 발급했습니다. 안전한 곳에만 전달하세요.".to_string());
            }
            Err(err) => {
                self.action_error = Some(err);
                self.action_notice = None;
            }
        }
    }

    pub fn apply_revoked_bot_with_seq(
        &mut self,
        seq: u64,
        bot_id: &str,
        result: Result<ExternalPairedBotView, String>,
    ) -> bool {
        if seq != self.revoke_req_seq {
            return false;
        }
        self.apply_revoked_bot(bot_id, result);
        true
    }

    fn apply_revoked_bot(&mut self, bot_id: &str, result: Result<ExternalPairedBotView, String>) {
        self.confirm_revoke_bot_id = None;
        if self.revoking_bot_id.as_deref() == Some(bot_id) {
            self.revoking_bot_id = None;
        }
        match result {
            Ok(updated) => {
                if let ExternalBotsLoadState::Loaded(bots) = &mut self.bots_state {
                    if let Some(slot) = bots.iter_mut().find(|item| item.bot_id == updated.bot_id) {
                        *slot = updated.clone();
                    } else {
                        bots.push(updated.clone());
                    }
                }
                self.action_error = None;
                self.action_notice = Some(format!("{} 연결을 끊었습니다.", updated.display_name));
            }
            Err(err) => {
                self.action_error = Some(err);
                self.action_notice = None;
            }
        }
    }
}

pub fn issued_code_remaining_ms(issued: &IssuedExternalBotPairingCodeResponse, now_ms: u64) -> u64 {
    issued.expires_at_ms.saturating_sub(now_ms)
}

pub fn is_issued_code_expired(issued: &IssuedExternalBotPairingCodeResponse, now_ms: u64) -> bool {
    now_ms >= issued.expires_at_ms
}

pub fn is_external_bot_revoked(bot: &ExternalPairedBotView) -> bool {
    bot.removed
        || bot.status == "revoked"
        || matches!(bot.availability, PairedBotAvailability::Revoked)
}

pub fn external_bot_status_badge(bot: &ExternalPairedBotView) -> (String, StatusTone) {
    if is_external_bot_revoked(bot) {
        return ("연결 끊김".to_string(), StatusTone::Idle);
    }
    match &bot.availability {
        PairedBotAvailability::Ready => ("연결됨".to_string(), StatusTone::Done),
        PairedBotAvailability::SubscriptionSuspended { .. } => {
            ("구독 중지".to_string(), StatusTone::Failed)
        }
        PairedBotAvailability::AuthExpired => ("다시 로그인 필요".to_string(), StatusTone::Needs),
        PairedBotAvailability::QuotaCooldown { .. } => {
            let label = match bot.retry_after_ms {
                Some(ms) if ms > 0 => {
                    let minutes = ms.div_ceil(60_000).max(1);
                    format!("{minutes}분 뒤 다시 시도")
                }
                _ => "잠시 뒤 다시 시도".to_string(),
            };
            (label, StatusTone::Needs)
        }
        PairedBotAvailability::Revoked => ("연결 끊김".to_string(), StatusTone::Idle),
    }
}

pub fn security_lock_label(lock: &str) -> Option<&'static str> {
    match lock {
        "read_only" => Some("읽기 전용"),
        "no_tools" => Some("도구 실행 꺼짐"),
        "no_host_access" => Some("호스트 접근 차단"),
        _ => None,
    }
}

pub fn security_lock_labels(caps: Option<&ConnectionsCapabilitiesResponse>) -> Vec<&'static str> {
    if let Some(caps) = caps {
        let mapped: Vec<&'static str> = caps
            .external_bots
            .fixed_security_locks
            .iter()
            .filter_map(|raw| security_lock_label(raw))
            .collect();
        if !mapped.is_empty() {
            return mapped;
        }
    }
    vec!["읽기 전용", "도구 실행 꺼짐", "호스트 접근 차단"]
}

fn catalog_entry_display(id: &str, status: &str) -> (&'static str, &'static str, &'static str) {
    let status_label = match status {
        "planned" => "준비 중",
        "available" => "연결 가능",
        "disabled" => "꺼짐",
        _ => "확인 중",
    };
    match id {
        "muse_ai" | "muse-bot" => (
            "뮤즈봇 (muse.ai)",
            status_label,
            "읽기 전용 · 도구 실행 꺼짐 상태로 허용된 대화방에 참여합니다.",
        ),
        "pickle" | "pickle-bot" => (
            "피클 (Pickle)",
            status_label,
            "외부 봇 연결 규격이 열리면 같은 읽기 전용 보호 규칙으로 연결됩니다.",
        ),
        _ => (
            "외부 봇",
            status_label,
            "읽기 전용 · 도구 실행 꺼짐 보호 규칙으로 연결됩니다.",
        ),
    }
}

pub fn gmail_scopes_allow_send(scopes: &[String]) -> bool {
    scopes.iter().any(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "https://mail.google.com/"
                | "https://mail.google.com"
                | "https://www.googleapis.com/auth/gmail.send"
                | "https://www.googleapis.com/auth/gmail.compose"
                | "https://www.googleapis.com/auth/gmail.modify"
        )
    })
}

pub fn threads_scopes_allow_send(scopes: &[String]) -> bool {
    scopes
        .iter()
        .any(|raw| raw.trim().to_ascii_lowercase().as_str() == "threads_content_publish")
}

pub const fn channel_capability_id(kind: ExternalConnectorKind) -> &'static str {
    match kind {
        ExternalConnectorKind::Gmail => "gmail",
        ExternalConnectorKind::ImapSmtp => "imap",
        ExternalConnectorKind::Telegram => "telegram",
        ExternalConnectorKind::Slack => "slack",
        ExternalConnectorKind::Discord => "discord",
        ExternalConnectorKind::Whatsapp => "whatsapp",
        ExternalConnectorKind::X => "x",
        ExternalConnectorKind::Linkedin => "linkedin",
        ExternalConnectorKind::Threads => "threads",
    }
}

pub fn channel_capability_for_kind(
    caps: Option<&ConnectionsCapabilitiesResponse>,
    kind: ExternalConnectorKind,
) -> Option<&ChannelCapabilities> {
    caps.and_then(|c| c.channel(channel_capability_id(kind)))
}

pub const fn channel_capability_label(kind: ExternalConnectorKind) -> Option<&'static str> {
    match kind {
        ExternalConnectorKind::Gmail => Some(GMAIL_CAPABILITY_LABEL),
        ExternalConnectorKind::ImapSmtp => Some(IMAP_CAPABILITY_LABEL),
        ExternalConnectorKind::Threads => Some(THREADS_CAPABILITY_LABEL),
        _ => None,
    }
}

#[cfg(test)]
pub fn connector_capability_label(connector: &ExternalConnectorStatus) -> Option<&'static str> {
    match connector.kind {
        ExternalConnectorKind::Gmail => Some(if gmail_scopes_allow_send(&connector.scopes) {
            GMAIL_CAPABILITY_LABEL
        } else {
            GMAIL_READ_ONLY_CAPABILITY_LABEL
        }),
        ExternalConnectorKind::Threads => Some(if threads_scopes_allow_send(&connector.scopes) {
            THREADS_CAPABILITY_LABEL
        } else {
            THREADS_READ_ONLY_CAPABILITY_LABEL
        }),
        kind => channel_capability_label(kind),
    }
}

pub fn connector_capability_label_with_capabilities(
    connector: &ExternalConnectorStatus,
    caps: Option<&ConnectionsCapabilitiesResponse>,
) -> Option<&'static str> {
    let Some(cap) = channel_capability_for_kind(caps, connector.kind) else {
        return Some(CAPABILITY_UNAVAILABLE_LABEL);
    };
    match connector.kind {
        ExternalConnectorKind::ImapSmtp => {
            if cap.read_only_mode || !cap.can_send_after_approval || !cap.supports_smtp {
                Some(IMAP_CAPABILITY_LABEL)
            } else {
                Some(MESSENGER_SEND_LABEL)
            }
        }
        ExternalConnectorKind::Gmail => {
            if cap.read_only_mode
                || !cap.can_send_after_approval
                || !gmail_scopes_allow_send(&connector.scopes)
            {
                Some(GMAIL_LIVE_READ_ONLY_LABEL)
            } else {
                Some(GMAIL_LIVE_SEND_LABEL)
            }
        }
        ExternalConnectorKind::Threads => {
            if cap.read_only_mode
                || !cap.can_send_after_approval
                || !threads_scopes_allow_send(&connector.scopes)
            {
                Some(THREADS_LIVE_READ_ONLY_LABEL)
            } else {
                Some(THREADS_LIVE_PUBLISH_LABEL)
            }
        }
        ExternalConnectorKind::X | ExternalConnectorKind::Linkedin => {
            if cap.read_only_mode || !cap.can_send_after_approval {
                Some(SOCIAL_PUBLISH_DISABLED_LABEL)
            } else if !cap.can_receive {
                Some(SOCIAL_PUBLISH_ONLY_LABEL)
            } else {
                Some(THREADS_LIVE_PUBLISH_LABEL)
            }
        }
        ExternalConnectorKind::Whatsapp
        | ExternalConnectorKind::Slack
        | ExternalConnectorKind::Telegram
        | ExternalConnectorKind::Discord => {
            if cap.read_only_mode || !cap.can_send_after_approval {
                Some(MESSENGER_READ_ONLY_LABEL)
            } else if cap.can_receive {
                Some(MESSENGER_SEND_LABEL)
            } else {
                Some(SOCIAL_PUBLISH_ONLY_LABEL)
            }
        }
    }
}

pub const fn supports_outbound_send(kind: ExternalConnectorKind) -> bool {
    !matches!(kind, ExternalConnectorKind::ImapSmtp)
}

pub fn connector_supports_outbound_send(connector: &ExternalConnectorStatus) -> bool {
    match connector.kind {
        ExternalConnectorKind::Gmail => gmail_scopes_allow_send(&connector.scopes),
        ExternalConnectorKind::Threads => threads_scopes_allow_send(&connector.scopes),
        kind => supports_outbound_send(kind),
    }
}

pub fn connector_supports_outbound_send_with_capabilities(
    connector: &ExternalConnectorStatus,
    caps: Option<&ConnectionsCapabilitiesResponse>,
) -> bool {
    let Some(cap) = channel_capability_for_kind(caps, connector.kind) else {
        return false;
    };
    if cap.read_only_mode || !cap.can_send_after_approval {
        return false;
    }
    connector_supports_outbound_send(connector)
}

pub fn is_tab_activation_key(key: &str) -> bool {
    matches!(key, "enter" | "space")
}

pub fn render_connections_hub_header(
    active: ConnectionsHubTab,
    tab_focus: &[FocusHandle; 3],
    palette: &'static ThemePalette,
    on_select: impl Fn(ConnectionsHubTab, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let mut tab_strip = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1U))
        .border_b_1()
        .border_color(rgba(palette.line));

    for (idx, tab) in ConnectionsHubTab::ALL.into_iter().enumerate() {
        let selected = tab == active;
        let on_select_click = on_select.clone();
        let on_select_key = on_select.clone();
        let button: Stateful<Div> = div()
            .id(SharedString::from(tab.id()))
            .tab_index(0)
            .track_focus(&tab_focus[idx])
            .flex_shrink_0()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .border_b(px(border::THICK))
            .border_color(if selected {
                Hsla::from(rgb(palette.fg))
            } else {
                Hsla::transparent_black()
            })
            .focus(|s| s.bg(rgb(palette.s2)).border_color(rgb(palette.ring)))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if selected {
                rgb(palette.fg)
            } else {
                rgb(palette.fg3)
            })
            .whitespace_nowrap()
            .cursor_pointer()
            .when(!selected, |d| d.hover(|s| s.text_color(rgb(palette.fg2))))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if !event.is_held && is_tab_activation_key(&event.keystroke.key) {
                    on_select_key(tab, window, cx);
                    cx.stop_propagation();
                }
            })
            .on_click(move |_, window, cx| on_select_click(tab, window, cx))
            .child(tab.label());
        tab_strip = tab_strip.child(button);
    }

    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::H2))
                        .line_height(px(type_scale::LH_H2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("연결"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.text_tertiary))
                        .child(active.subtitle()),
                ),
        )
        .child(tab_strip)
}

#[derive(Clone, PartialEq, Eq)]
pub enum ExternalBotFormEvent {
    FieldChanged {
        field: ExternalBotPairField,
        value: String,
    },
}

impl Drop for ExternalBotFormEvent {
    fn drop(&mut self) {
        match self {
            Self::FieldChanged { field, value } => {
                if *field == ExternalBotPairField::PairCode {
                    wipe_string(value);
                }
            }
        }
    }
}

impl std::fmt::Debug for ExternalBotFormEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FieldChanged { field, value } => {
                let display_value = if *field == ExternalBotPairField::PairCode && !value.is_empty()
                {
                    "[REDACTED]"
                } else {
                    value.as_str()
                };
                f.debug_struct("FieldChanged")
                    .field("field", field)
                    .field("value", &display_value)
                    .finish()
            }
        }
    }
}

#[derive(Clone)]
struct ExternalBotFieldLayout {
    line: ShapedLine,
    origin: Point<Pixels>,
}

pub struct ExternalBotFormInputs {
    pub focus_handle: FocusHandle,
    active_field: Option<ExternalBotPairField>,
    action_mode: ExternalBotsActionMode,
    input_enabled: bool,
    buffers: [ComposerBuffer; 6],
    layouts: [Option<ExternalBotFieldLayout>; 6],
    bounds: [Option<Bounds<Pixels>>; 6],
    caret_x: [Option<Pixels>; 6],
}

impl Drop for ExternalBotFormInputs {
    fn drop(&mut self) {
        self.buffers[ExternalBotPairField::PairCode.index()].wipe();
    }
}

impl EventEmitter<ExternalBotFormEvent> for ExternalBotFormInputs {}

impl Focusable for ExternalBotFormInputs {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ExternalBotFormInputs {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut role_buf = ComposerBuffer::new();
        role_buf.replace_text_in_range(None, DEFAULT_PAIR_ROLE);
        Self {
            focus_handle: cx.focus_handle(),
            active_field: None,
            action_mode: ExternalBotsActionMode::IssueCode,
            input_enabled: true,
            buffers: [
                ComposerBuffer::new(),
                ComposerBuffer::new(),
                ComposerBuffer::new(),
                role_buf,
                ComposerBuffer::new(),
                ComposerBuffer::new(),
            ],
            layouts: [None, None, None, None, None, None],
            bounds: [None, None, None, None, None, None],
            caret_x: [None, None, None, None, None, None],
        }
    }

    pub fn set_interaction_gate(&mut self, mode: ExternalBotsActionMode, enabled: bool) {
        self.action_mode = mode;
        self.input_enabled = enabled;
        if !enabled
            || self
                .active_field
                .is_some_and(|field| !field.belongs_to_mode(mode))
        {
            if let Some(prev) = self.active_field.take() {
                self.buffers[prev.index()].unmark_text();
            }
        }
    }

    fn unmark_previous_field(
        &mut self,
        next: Option<ExternalBotPairField>,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.active_field
            && Some(prev) != next
            && self.buffers[prev.index()].is_composing()
        {
            self.buffers[prev.index()].unmark_text();
            self.emit_field_change(prev, cx);
        }
    }

    pub fn focus_field_at(
        &mut self,
        field: ExternalBotPairField,
        mode: ExternalBotsActionMode,
        enabled: bool,
        click_x: Option<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_interaction_gate(mode, enabled);
        if !enabled || !field.belongs_to_mode(mode) {
            return;
        }
        self.unmark_previous_field(Some(field), cx);
        self.active_field = Some(field);
        self.focus_handle.focus(window);
        if let Some(x) = click_x
            && let Some(layout) = &self.layouts[field.index()]
        {
            let index = layout.line.closest_index_for_x(x - layout.origin.x);
            self.buffers[field.index()].set_cursor_utf8(index);
        }
        cx.notify();
    }

    pub fn sync_from_draft(&mut self, draft: &ExternalBotPairFormDraft, cx: &mut Context<Self>) {
        if let Some(prev) = self.active_field.take() {
            self.buffers[prev.index()].unmark_text();
        }
        let all_fields = [
            ExternalBotPairField::IssueTargetBotId,
            ExternalBotPairField::PairBotId,
            ExternalBotPairField::PairDisplayName,
            ExternalBotPairField::PairRole,
            ExternalBotPairField::PairEndpointUrl,
            ExternalBotPairField::PairCode,
        ];
        for field in all_fields {
            let target = draft.field_value(field);
            let buf = &mut self.buffers[field.index()];
            if buf.text() != target {
                buf.wipe();
                if !target.is_empty() {
                    buf.replace_text_in_range(None, target);
                }
                self.layouts[field.index()] = None;
            }
        }
        cx.notify();
    }

    fn emit_field_change(&mut self, field: ExternalBotPairField, cx: &mut Context<Self>) {
        let value = self.buffers[field.index()].text().to_string();
        cx.emit(ExternalBotFormEvent::FieldChanged { field, value });
    }

    fn active_editable_field(&self) -> Option<ExternalBotPairField> {
        if !self.input_enabled {
            return None;
        }
        self.active_field
            .filter(|field| field.belongs_to_mode(self.action_mode))
    }

    fn active_index(&self) -> Option<usize> {
        self.active_editable_field()
            .map(ExternalBotPairField::index)
    }

    pub fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_editable_field() else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if primary && key.eq_ignore_ascii_case("v") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                let mut single = text.replace(['\r', '\n'], "");
                self.buffers[field.index()].replace_text_in_range(None, &single);
                wipe_string(&mut single);
                self.emit_field_change(field, cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("a") {
            self.buffers[field.index()].select_all();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("c") {
            let mut text = self.buffers[field.index()]
                .selected_text()
                .unwrap_or_else(|| self.buffers[field.index()].text().to_string());
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            wipe_string(&mut text);
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("x") {
            if let Some(mut cut) = self.buffers[field.index()].cut_selected() {
                cx.write_to_clipboard(ClipboardItem::new_string(cut.clone()));
                wipe_string(&mut cut);
                self.emit_field_change(field, cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.buffers[field.index()].is_composing() {
            return;
        }

        match key {
            "backspace" => {
                if self.buffers[field.index()].backspace() {
                    self.emit_field_change(field, cx);
                }
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                if self.buffers[field.index()].delete() {
                    self.emit_field_change(field, cx);
                }
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                self.buffers[field.index()].move_left_with_select(mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.buffers[field.index()].move_right_with_select(mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.buffers[field.index()].move_home_with_select(mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.buffers[field.index()].move_end_with_select(mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "tab" => {
                if field != ExternalBotPairField::IssueTargetBotId {
                    let next = field.next_in_register_form(mods.shift);
                    self.unmark_previous_field(Some(next), cx);
                    self.active_field = Some(next);
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "escape" => {
                self.unmark_previous_field(None, cx);
                self.active_field = None;
                window.blur();
                cx.notify();
                cx.stop_propagation();
            }
            "enter" | "return" => {
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

fn clamp_cursor_utf8(text: &str, cursor_utf8: usize, max_len: usize) -> usize {
    let limit = max_len.min(text.len());
    text.floor_char_boundary(cursor_utf8.min(limit))
}

impl EntityInputHandler for ExternalBotFormInputs {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let idx = self.active_index()?;
        self.buffers[idx].text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let idx = self.active_index()?;
        Some(UTF16Selection {
            range: self.buffers[idx].selected_text_range_utf16(),
            reversed: self.buffers[idx].is_selection_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let idx = self.active_index()?;
        self.buffers[idx].marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.active_editable_field() {
            self.buffers[field.index()].unmark_text();
            self.emit_field_change(field, cx);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.active_editable_field() {
            let mut single = new_text.replace(['\r', '\n'], "");
            self.buffers[field.index()].replace_text_in_range(range_utf16, &single);
            wipe_string(&mut single);
            self.emit_field_change(field, cx);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.active_editable_field() {
            let mut single = new_text.replace(['\r', '\n'], "");
            self.buffers[field.index()].replace_and_mark_text_in_range(
                range_utf16,
                &single,
                new_selected_range_utf16,
            );
            wipe_string(&mut single);
            self.emit_field_change(field, cx);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let idx = self.active_index()?;
        if let Some(layout) = &self.layouts[idx] {
            let cursor_utf8 = clamp_cursor_utf8(
                self.buffers[idx].text(),
                self.buffers[idx].cursor_utf8(),
                layout.line.len(),
            );
            let x = layout.origin.x + layout.line.x_for_index(cursor_utf8);
            return Some(Bounds::new(
                Point::new(x, layout.origin.y + px(space::S1U)),
                size(px(space::S0_5U), px(space::S4U)),
            ));
        }
        let base = self.bounds[idx].unwrap_or(element_bounds);
        let x = self.caret_x[idx].unwrap_or_else(|| base.left() + px(space::S2U));
        Some(Bounds::new(
            Point::new(x, base.top() + px(space::S1U)),
            size(px(space::S0_5U), px(space::S4U)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let idx = self.active_index()?;
        let layout = self.layouts[idx].as_ref()?;
        let index = layout.line.closest_index_for_x(point.x - layout.origin.x);
        let text = self.buffers[idx].text();
        Some(
            text[..text.floor_char_boundary(index.min(text.len()))]
                .encode_utf16()
                .count(),
        )
    }
}

struct ExternalBotInputElement {
    entity: Entity<ExternalBotFormInputs>,
    field: ExternalBotPairField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    cursor_utf8: usize,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
}

impl IntoElement for ExternalBotInputElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ExternalBotInputElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<(ExternalBotFieldLayout, Range<usize>, usize)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(type_scale::LH_XS2).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let clamped = clamp_single_line_canvas_text(
            &self.text,
            self.selected.clone(),
            self.marked.clone(),
            MAX_SINGLE_LINE_CANVAS_BYTES,
        );
        let is_placeholder = self.text.is_empty();
        let display: SharedString = if is_placeholder {
            self.placeholder.into()
        } else {
            clamped.text.as_ref().to_string().into()
        };
        let color = rgb(if is_placeholder {
            self.palette.fg3
        } else {
            self.palette.fg
        });
        let font = if self.field.is_monospace() && !is_placeholder {
            gpui::font(MONO_FONT_FAMILY)
        } else {
            gpui::font(".SystemUIFont")
        };
        let runs = if !is_placeholder
            && self.is_active
            && let Some(marked) = &clamped.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color: color.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(border::legacy::W1_5),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color: color.into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color: color.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(type_scale::XS2), &runs, None);
        let cursor_utf8 = if is_placeholder {
            0
        } else {
            clamp_cursor_utf8(clamped.text.as_ref(), self.cursor_utf8, shaped.len())
        };
        let caret_rel_x = shaped.x_for_index(cursor_utf8);
        let scroll_offset = if self.is_active && self.focused {
            (caret_rel_x - bounds.size.width + px(space::S2U)).max(px(0.0))
        } else {
            px(0.0)
        };
        let origin = Point::new(bounds.left() - scroll_offset, bounds.top());
        let caret_x = origin.x + caret_rel_x;
        let layout = ExternalBotFieldLayout {
            line: shaped,
            origin,
        };
        let field_idx = self.field.index();
        self.entity.update(cx, |inputs, _| {
            inputs.layouts[field_idx] = Some(layout.clone());
            inputs.bounds[field_idx] = Some(bounds);
            inputs.caret_x[field_idx] = Some(caret_x);
        });
        Some((layout, clamped.selected, cursor_utf8))
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.entity.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.entity.clone()),
                cx,
            );
        }
        if let Some((layout, selected, cursor_utf8)) = prepaint.take() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                if self.is_active
                    && self.focused
                    && !self.text.is_empty()
                    && selected.start < selected.end
                {
                    let start = selected.start.min(layout.line.len());
                    let end = selected.end.min(layout.line.len());
                    let x0 = layout.origin.x + layout.line.x_for_index(start);
                    let x1 = layout.origin.x + layout.line.x_for_index(end);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            Point::new(x0, layout.origin.y),
                            size((x1 - x0).max(px(border::HAIRLINE)), px(type_scale::LH_XS2)),
                        ),
                        rgba(self.palette.ime_bg),
                    ));
                }
                let _ = layout
                    .line
                    .paint(layout.origin, px(type_scale::LH_XS2), window, cx);
                if self.is_active && self.focused {
                    let caret_index = if self.text.is_empty() {
                        0
                    } else {
                        cursor_utf8.min(layout.line.len())
                    };
                    let caret_x = layout.origin.x + layout.line.x_for_index(caret_index);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            Point::new(caret_x, layout.origin.y + px(border::THICK)),
                            size(px(space::legacy::PX1_5), px(space::S3_5U)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

fn render_external_bot_input_field(
    form_inputs: &Entity<ExternalBotFormInputs>,
    field: ExternalBotPairField,
    action_mode: ExternalBotsActionMode,
    label: &'static str,
    placeholder: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
    window: &Window,
    cx: &App,
) -> Div {
    let inputs_ref = form_inputs.read(cx);
    let focused = inputs_ref.focus_handle.is_focused(window) && window.is_window_active();
    let is_active =
        enabled && field.belongs_to_mode(action_mode) && inputs_ref.active_field == Some(field);
    let buf = &inputs_ref.buffers[field.index()];
    let text = buf.text().to_string();
    let selected = buf.selected_range();
    let cursor_utf8 = buf.cursor_utf8();
    let marked = buf.marked_range();
    let inputs_for_click = form_inputs.clone();

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(label),
        )
        .child(
            div()
                .id(SharedString::from(field.id()))
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(if is_active && focused {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .when(enabled, |d| {
                    d.cursor_text().on_mouse_down(
                        MouseButton::Left,
                        move |event: &MouseDownEvent, window, cx| {
                            inputs_for_click.update(cx, |inputs, cx| {
                                inputs.focus_field_at(
                                    field,
                                    action_mode,
                                    enabled,
                                    Some(event.position.x),
                                    window,
                                    cx,
                                );
                            });
                            cx.stop_propagation();
                        },
                    )
                })
                .when(!enabled, |d| d.opacity(opacity::MUTED))
                .child(ExternalBotInputElement {
                    entity: form_inputs.clone(),
                    field,
                    palette,
                    placeholder,
                    text,
                    selected,
                    cursor_utf8,
                    marked,
                    is_active,
                    focused,
                }),
        )
}

#[derive(Clone)]
pub struct ExternalBotsTabCallbacks {
    pub on_refresh: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_select_action_mode: std::rc::Rc<dyn Fn(ExternalBotsActionMode, &mut Window, &mut App)>,
    pub on_toggle_room: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_issue_code: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_use_issued_code: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_copy_code: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_dismiss_code: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_select_provider: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_request_pair_confirm: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_confirm_pair: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_cancel_pair_confirm: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_reset_pair_form: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_reconnect_bot: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_request_revoke: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_confirm_revoke: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_cancel_revoke: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
}

fn render_hub_action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let btn = render_secondary_button_frame(id.into(), palette).child(label.into());
    if enabled {
        btn.on_click(move |_, window, cx| on_click(window, cx))
    } else {
        btn.opacity(opacity::MUTED)
    }
}

fn render_hub_primary_button(
    id: impl Into<SharedString>,
    label: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let btn = render_primary_button(id.into(), label, palette, enabled);
    if enabled {
        btn.on_click(move |_, window, cx| on_click(window, cx))
    } else {
        btn.opacity(opacity::MUTED)
    }
}

fn format_confirm_room_labels(
    allowed_room_ids: Option<&[String]>,
    available_rooms: &[(String, String)],
) -> String {
    match allowed_room_ids {
        Some(rooms) if !rooms.is_empty() => rooms
            .iter()
            .map(|room_id| {
                available_rooms
                    .iter()
                    .find(|(id, _)| id == room_id)
                    .map(|(_, name)| name.trim())
                    .filter(|name| !name.is_empty())
                    .unwrap_or(room_id.as_str())
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(_) => "지정된 대화방 없음".to_string(),
        None => "발급된 참여 코드의 허용 대화방 규칙 적용".to_string(),
    }
}

fn render_pair_confirm_card(
    confirm: &ExternalBotPairConfirmation,
    state: &ExternalBotsHubState,
    available_rooms: &[(String, String)],
    now_ms: u64,
    gate_blocked: bool,
    palette: &'static ThemePalette,
    callbacks: &ExternalBotsTabCallbacks,
) -> Stateful<Div> {
    let expired = state.is_pair_code_matching_expired(now_ms);
    let can_confirm = state.can_register_external_bot(gate_blocked) && !expired;
    let on_confirm = callbacks.on_confirm_pair.clone();
    let on_cancel = callbacks.on_cancel_pair_confirm.clone();
    let title = if confirm.is_reconnect {
        "다시 연결할 대상 확인"
    } else {
        "등록할 대상 확인"
    };
    let rooms_label =
        format_confirm_room_labels(confirm.allowed_room_ids.as_deref(), available_rooms);
    let mut rows = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(render_confirm_detail_row(
            "봇 ID",
            confirm.bot_id.clone(),
            true,
            palette,
        ))
        .child(render_confirm_detail_row(
            "봇 이름",
            confirm.display_name.clone(),
            false,
            palette,
        ))
        .child(render_confirm_detail_row(
            "역할",
            confirm.role.clone(),
            false,
            palette,
        ))
        .child(render_confirm_detail_row(
            "제공 서비스",
            external_bot_provider_label(&confirm.provider_id),
            false,
            palette,
        ))
        .child(render_confirm_detail_row(
            "허용 대화방",
            rooms_label,
            false,
            palette,
        ));
    if let Some(url) = confirm.endpoint_url.as_deref() {
        rows = rows.child(render_confirm_detail_row(
            "연결 주소",
            url.to_string(),
            true,
            palette,
        ));
    }
    rows = rows.child(render_confirm_detail_row(
        "권한 잠금",
        "읽기 전용 · 도구 실행 꺼짐 · 호스트 접근 차단 (자동 증가 없음)".to_string(),
        false,
        palette,
    ));

    div()
        .id("external-bot-pair-confirm-card")
        .w_full()
        .flex_shrink_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(title),
                )
                .when(expired, |d| {
                    d.child(status_pill(palette, "●", "만료됨", StatusTone::Failed))
                }),
        )
        .child(rows)
        .when(expired, |d| {
            d.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(danger_pill_colors(palette).0)
                    .child("연결 코드가 만료됐어요. 새 코드를 발급해 주세요."),
            )
        })
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(space::S1_5U))
                .child(render_hub_action_button(
                    "external-bot-pair-confirm-cancel",
                    "수정",
                    !state.is_busy(),
                    palette,
                    move |window, cx| on_cancel(window, cx),
                ))
                .child(render_hub_primary_button(
                    "external-bot-pair-confirm-submit",
                    if state.pair_busy {
                        "등록 중..."
                    } else if confirm.is_reconnect {
                        "다시 연결 확인"
                    } else {
                        "등록 확인"
                    },
                    can_confirm,
                    palette,
                    move |window, cx| on_confirm(window, cx),
                )),
        )
}

fn render_confirm_detail_row(
    label: &'static str,
    value: String,
    mono: bool,
    palette: &'static ThemePalette,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(px(space::S2U))
        .child(
            div()
                .w(px(space::S9U))
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(mono, |d| d.font_family(MONO_FONT_FAMILY))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg))
                .child(value),
        )
}

pub struct ExternalBotsTabView<'a> {
    pub state: &'a ExternalBotsHubState,
    pub form_inputs: &'a Entity<ExternalBotFormInputs>,
    pub available_rooms: &'a [(String, String)],
    pub now_ms: u64,
    pub gate_blocked: bool,
    pub palette: &'static ThemePalette,
    pub callbacks: ExternalBotsTabCallbacks,
}

pub fn render_external_bots_tab(
    view: ExternalBotsTabView<'_>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let ExternalBotsTabView {
        state,
        form_inputs,
        available_rooms,
        now_ms,
        gate_blocked,
        palette,
        callbacks,
    } = view;
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let can_issue = state.can_issue_pairing_code(gate_blocked)
        && available_rooms
            .iter()
            .any(|(room_id, _)| state.selected_room_ids.contains(room_id));
    let can_register = state.can_register_external_bot(gate_blocked);
    let lock_labels = security_lock_labels(state.capabilities.as_ref());
    let inputs_focus = form_inputs.read(cx).focus_handle.clone();
    let inputs_for_keys = form_inputs.clone();

    let mut lock_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));
    for label in lock_labels {
        lock_row = lock_row.child(status_pill(palette, "●", label, StatusTone::Idle));
    }

    let on_refresh_top = callbacks.on_refresh.clone();
    let mut header_card = div()
        .w_full()
        .flex_shrink_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::BODY))
                        .line_height(px(type_scale::LH_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("보안 원칙"),
                )
                .child(render_hub_action_button(
                    "external-bots-refresh",
                    "새로고침",
                    !state.is_busy(),
                    palette,
                    move |window, cx| on_refresh_top(window, cx),
                )),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(
                    "외부 봇은 허용된 대화 내용만 읽고 답합니다. 파일 수정이나 도구 실행은 기본으로 꺼져 있으며 등록해도 권한이 자동으로 늘어나지 않습니다.",
                ),
        )
        .child(lock_row);

    if state.capabilities.is_some() && !state.pairing_supported() {
        header_card = header_card.child(
            div()
                .id("external-bots-pairing-unsupported")
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child("현재 서버에서 외부 봇 참여 키 발급 및 등록 기능이 비활성화되어 있습니다."),
        );
    }

    let mut mode_toggle = render_sunk_toggle_group(palette);
    for mode in ExternalBotsActionMode::ALL {
        let selected = state.action_mode == mode;
        let on_select = callbacks.on_select_action_mode.clone();
        mode_toggle = mode_toggle.child(
            div()
                .id(SharedString::from(mode.id()))
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(if selected {
                    rgb(palette.s2)
                } else {
                    Hsla::transparent_black().into()
                })
                .text_size(px(type_scale::XS2))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if selected {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .cursor_pointer()
                .on_click(move |_, window, cx| on_select(mode, window, cx))
                .child(mode.label()),
        );
    }

    let action_mode = state.action_mode;
    let form_input_enabled = !state.is_busy() && state.pairing_supported();
    let mut action_panel = div()
        .id("external-bots-action-panel")
        .w_full()
        .flex_shrink_0()
        .track_focus(&inputs_focus)
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            inputs_for_keys.update(cx, |inputs, cx| {
                inputs.set_interaction_gate(action_mode, form_input_enabled);
                inputs.handle_key_down(event, window, cx);
            });
        })
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(mode_toggle)
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child("코드 발급과 봇 등록을 따로 확인합니다."),
                ),
        );

    match state.action_mode {
        ExternalBotsActionMode::IssueCode => {
            let mut room_section = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child("허용할 그룹 대화방"),
                );

            if available_rooms.is_empty() {
                room_section = room_section.child(
                    div()
                        .id("external-bots-no-rooms-notice")
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(
                            "아직 그룹 대화방이 없습니다. 먼저 봇 그룹 대화방을 만든 뒤 허용할 방을 선택하면 참여 키를 발급할 수 있습니다.",
                        ),
                );
            } else {
                let mut room_chips = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U));
                for (room_id, room_name) in available_rooms {
                    let selected = state.selected_room_ids.contains(room_id);
                    let display_name = if room_name.trim().is_empty() {
                        room_id.clone()
                    } else {
                        room_name.clone()
                    };
                    let rid = room_id.clone();
                    let on_toggle = callbacks.on_toggle_room.clone();
                    room_chips = room_chips.child(
                        div()
                            .id(SharedString::from(format!("external-bots-room-{room_id}")))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(if selected {
                                rgb(palette.s2)
                            } else {
                                rgb(palette.s1)
                            })
                            .border_1()
                            .border_color(if selected {
                                rgb(palette.fg)
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(type_scale::XS2))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if selected {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg2)
                            })
                            .cursor_pointer()
                            .on_click(move |_, window, cx| on_toggle(rid.clone(), window, cx))
                            .child(if selected {
                                format!("✓ {display_name}")
                            } else {
                                display_name
                            }),
                    );
                }
                room_section = room_section.child(room_chips);
                if !available_rooms
                    .iter()
                    .any(|(room_id, _)| state.selected_room_ids.contains(room_id))
                {
                    room_section = room_section.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child("참여 키를 발급하려면 허용할 대화방을 1개 이상 선택하세요."),
                    );
                }
            }

            let on_issue = callbacks.on_issue_code.clone();
            action_panel = action_panel.child(
                div()
                    .id("external-bots-issue-card")
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S0_5U))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::UI))
                                            .line_height(px(type_scale::LH_UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child("1단계 · 참여 코드 발급"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .line_height(px(type_scale::LH_XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child("1회용 참여 코드를 먼저 발급합니다. 발급만으로는 봇이 등록되지 않습니다."),
                                    ),
                            )
                            .child(render_hub_primary_button(
                                "external-bots-issue-code",
                                if state.pairing_busy {
                                    "발급 중..."
                                } else {
                                    "참여 키 발급"
                                },
                                can_issue,
                                palette,
                                move |window, cx| on_issue(window, cx),
                            )),
                    )
                    .child(room_section)
                    .child(render_external_bot_input_field(
                        form_inputs,
                        ExternalBotPairField::IssueTargetBotId,
                        action_mode,
                        "다시 연결할 봇 ID (선택)",
                        "기존에 연결이 해제된 봇을 다시 연결할 때만 입력해요",
                        !state.is_busy() && state.pairing_supported(),
                        palette,
                        window,
                        cx,
                    )),
            );
        }
        ExternalBotsActionMode::RegisterWithCode => {
            let mut provider_row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            let current_provider = state.pair_form.provider_id.as_str();
            let mut known_provider = false;
            for (pid, label) in EXTERNAL_BOT_PROVIDER_OPTIONS {
                let selected = current_provider == pid;
                if selected {
                    known_provider = true;
                }
                let pid_owned = pid.to_string();
                let on_select = callbacks.on_select_provider.clone();
                provider_row = provider_row.child(
                    div()
                        .id(SharedString::from(format!("external-bot-provider-{pid}")))
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(if selected {
                            rgb(palette.s2)
                        } else {
                            rgb(palette.sunk)
                        })
                        .border_1()
                        .border_color(if selected {
                            rgb(palette.fg)
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if selected {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .when(!state.is_busy() && state.pairing_supported(), |d| {
                            d.cursor_pointer().on_click(move |_, window, cx| {
                                on_select(pid_owned.clone(), window, cx)
                            })
                        })
                        .child(label),
                );
            }
            if !known_provider && !current_provider.is_empty() {
                provider_row = provider_row.child(
                    div()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(current_provider.to_string()),
                );
            }

            let code_expired = state.is_pair_code_matching_expired(now_ms);
            let on_request_confirm = callbacks.on_request_pair_confirm.clone();
            let on_reset_form = callbacks.on_reset_pair_form.clone();
            let form_enabled = !state.is_busy() && state.pairing_supported();
            let mut register_card = div()
                .id("external-bots-register-card")
                .w_full()
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child("2단계 · 코드로 등록"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child("발급받은 1회용 코드와 봇 정보를 입력한 뒤 등록할 대상을 확인하고 연결합니다."),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S3U))
                        .child(div().flex_1().min_w(px(dim::legacy::D160)).child(
                            render_external_bot_input_field(
                                form_inputs,
                                ExternalBotPairField::PairBotId,
                                action_mode,
                                "봇 ID",
                                "예: muse-helper",
                                form_enabled,
                                palette,
                                window,
                                cx,
                            ),
                        ))
                        .child(div().flex_1().min_w(px(dim::legacy::D160)).child(
                            render_external_bot_input_field(
                                form_inputs,
                                ExternalBotPairField::PairDisplayName,
                                action_mode,
                                "봇 이름",
                                "예: 뮤즈봇",
                                form_enabled,
                                palette,
                                window,
                                cx,
                            ),
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S3U))
                        .child(div().flex_1().min_w(px(dim::legacy::D160)).child(
                            render_external_bot_input_field(
                                form_inputs,
                                ExternalBotPairField::PairRole,
                                action_mode,
                                "역할",
                                "예: 글쓰기 보조",
                                form_enabled,
                                palette,
                                window,
                                cx,
                            ),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(dim::legacy::D160))
                                .flex()
                                .flex_col()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child("제공 서비스"),
                                )
                                .child(provider_row),
                        ),
                )
                .child(render_external_bot_input_field(
                    form_inputs,
                    ExternalBotPairField::PairEndpointUrl,
                    action_mode,
                    "연결 주소 (선택)",
                    "https://example.com/bot",
                    form_enabled,
                    palette,
                    window,
                    cx,
                ))
                .child(render_external_bot_input_field(
                    form_inputs,
                    ExternalBotPairField::PairCode,
                    action_mode,
                    "1회용 연결 코드",
                    "발급받은 코드를 붙여 넣어 주세요",
                    form_enabled,
                    palette,
                    window,
                    cx,
                ))
                .when(code_expired, |d| {
                    d.child(
                        div()
                            .id("external-bot-pair-code-expired")
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(danger_fg)
                            .child("입력한 연결 코드가 만료됐어요. 참여 코드 발급에서 새 코드를 발급해 주세요."),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child("권한은 읽기 전용 · 도구 실행 꺼짐으로 고정됩니다."),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(render_hub_action_button(
                                    "external-bot-pair-reset",
                                    "초기화",
                                    !state.is_busy(),
                                    palette,
                                    move |window, cx| on_reset_form(window, cx),
                                ))
                                .child(render_hub_primary_button(
                                    "external-bot-pair-review-btn",
                                    "등록할 대상 확인",
                                    can_register && !code_expired,
                                    palette,
                                    move |window, cx| on_request_confirm(window, cx),
                                )),
                        ),
                );

            if let Some(confirm) = state.confirm_pair.as_ref() {
                register_card = register_card.child(render_pair_confirm_card(
                    confirm,
                    state,
                    available_rooms,
                    now_ms,
                    gate_blocked,
                    palette,
                    &callbacks,
                ));
            }
            action_panel = action_panel.child(register_card);
        }
    }

    let mut root = div()
        .id("connections-external-bots-tab")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .child(header_card)
        .child(action_panel);

    if let Some(err) = state.capabilities_error.as_deref() {
        let on_retry_caps = callbacks.on_refresh.clone();
        root = root.child(
            div()
                .id("external-bots-capabilities-error")
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::LG))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(danger_fg)
                        .child(err.to_string()),
                )
                .child(render_hub_action_button(
                    "external-bots-capabilities-retry",
                    "다시 시도",
                    !state.is_busy(),
                    palette,
                    move |window, cx| on_retry_caps(window, cx),
                )),
        );
    }

    if let Some(notice) = state.action_notice.as_deref() {
        root = root.child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg))
                .child(notice.to_string()),
        );
    }

    if let Some(err) = state.action_error.as_deref() {
        root = root.child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::LG))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(danger_fg)
                .child(err.to_string()),
        );
    }

    if let Some(issued) = state.issued_code.as_ref() {
        let code_for_copy = issued.code.clone();
        let on_use_code = callbacks.on_use_issued_code.clone();
        let on_copy = callbacks.on_copy_code.clone();
        let on_dismiss = callbacks.on_dismiss_code.clone();
        let expired = is_issued_code_expired(issued, now_ms);
        let remaining_ms = issued_code_remaining_ms(issued, now_ms);
        let ttl_text = if expired {
            "만료됨 — 새 참여 키를 발급해 주세요.".to_string()
        } else {
            let ttl_minutes = remaining_ms.div_ceil(60_000).max(1);
            format!("1회용 참여 키입니다. 약 {ttl_minutes}분 뒤 만료됩니다.")
        };
        let rooms_text = if issued.allowed_room_ids.is_empty() {
            "허용된 대화방 없음".to_string()
        } else {
            format!("허용 대화방: {}", issued.allowed_room_ids.join(", "))
        };
        root = root.child(
            div()
                .id("external-bot-issued-code-card")
                .w_full()
                .flex_shrink_0()
                .p(px(space::S4U))
                .rounded(px(radius::XL))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line2))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .line_height(px(type_scale::LH_UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("발급된 1회용 참여 키"),
                                )
                                .when(expired, |row| {
                                    row.child(status_pill(
                                        palette,
                                        "●",
                                        "만료됨",
                                        StatusTone::Failed,
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(render_hub_action_button(
                                    "external-bot-use-code-for-register",
                                    "이 코드로 등록하기",
                                    !expired && state.can_register_external_bot(gate_blocked),
                                    palette,
                                    move |window, cx| on_use_code(window, cx),
                                ))
                                .child(render_hub_action_button(
                                    "external-bot-copy-code",
                                    if expired {
                                        "만료됨"
                                    } else if state.code_copied {
                                        "복사됨"
                                    } else {
                                        "복사"
                                    },
                                    !expired,
                                    palette,
                                    move |window, cx| on_copy(code_for_copy.clone(), window, cx),
                                ))
                                .child(render_hub_action_button(
                                    "external-bot-dismiss-code",
                                    "닫기",
                                    true,
                                    palette,
                                    move |window, cx| on_dismiss(window, cx),
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg))
                        .child(issued.code.clone()),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("{ttl_text} · {rooms_text}")),
                ),
        );
    }

    let mut live_section = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child("연결된 외부 봇"),
        );

    match &state.bots_state {
        ExternalBotsLoadState::Idle | ExternalBotsLoadState::Loading => {
            live_section = live_section.child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child("연결된 외부 봇 목록을 불러오는 중입니다."),
            );
        }
        ExternalBotsLoadState::Disabled => {
            live_section = live_section.child(
                div()
                    .id("external-bots-disabled-card")
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .line_height(px(type_scale::LH_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("외부 봇 연결 기능이 꺼져 있습니다"),
                            )
                            .child(status_pill(palette, "●", "비활성", StatusTone::Idle)),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(
                                "서버에서 외부 봇 연결 기능이 기본으로 꺼져 있습니다. 기능을 켠 뒤 다시 시도해 주세요.",
                            ),
                    ),
            );
        }
        ExternalBotsLoadState::LocalOnly => {
            live_section = live_section.child(
                div()
                    .id("external-bots-local-only-card")
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(
                        "로컬 데스크톱 소유자 세션에서만 외부 봇을 조회하고 관리할 수 있습니다.",
                    ),
            );
        }
        ExternalBotsLoadState::Error(msg) => {
            let on_retry = callbacks.on_refresh.clone();
            live_section = live_section.child(
                div()
                    .id("external-bots-error-card")
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(danger_fg)
                            .child(msg.clone()),
                    )
                    .child(render_hub_action_button(
                        "external-bots-retry",
                        "다시 시도",
                        !state.is_busy(),
                        palette,
                        move |window, cx| on_retry(window, cx),
                    )),
            );
        }
        ExternalBotsLoadState::Loaded(bots) if bots.is_empty() => {
            live_section = live_section.child(
                div()
                    .id("external-bots-empty-card")
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(
                        "아직 연결된 외부 봇이 없습니다. 위 참여 키 발급 버튼으로 외부 봇을 연결할 수 있습니다.",
                    ),
            );
        }
        ExternalBotsLoadState::Loaded(bots) => {
            for bot in bots {
                let (status_label, status_tone) = external_bot_status_badge(bot);
                let revoked = is_external_bot_revoked(bot);
                let can_revoke = state.can_revoke_bot(bot, gate_blocked);
                let revoking_this = state.revoking_bot_id.as_deref() == Some(bot.bot_id.as_str());
                let confirming_this =
                    state.confirm_revoke_bot_id.as_deref() == Some(bot.bot_id.as_str());
                let bot_id_for_request = bot.bot_id.clone();
                let bot_id_for_confirm = bot.bot_id.clone();
                let bot_id_for_reconnect = bot.bot_id.clone();
                let can_reconnect = revoked && state.can_register_external_bot(gate_blocked);
                let on_reconnect_bot = callbacks.on_reconnect_bot.clone();
                let on_request_revoke = callbacks.on_request_revoke.clone();
                let on_confirm_revoke = callbacks.on_confirm_revoke.clone();
                let on_cancel_revoke = callbacks.on_cancel_revoke.clone();
                let meta_line = if bot.allowed_room_ids.is_empty() {
                    format!("ID: {} · {} · 허용 대화방 없음", bot.bot_id, bot.role)
                } else {
                    format!(
                        "ID: {} · {} · 허용 대화방 {}개",
                        bot.bot_id,
                        bot.role,
                        bot.allowed_room_ids.len()
                    )
                };
                live_section = live_section.child(
                    div()
                        .id(SharedString::from(format!(
                            "external-paired-bot-{}",
                            bot.bot_id
                        )))
                        .w_full()
                        .flex_shrink_0()
                        .p(px(space::S4U))
                        .rounded(px(radius::XL))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S2U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::BODY))
                                                .line_height(px(type_scale::LH_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(bot.display_name.clone()),
                                        )
                                        .child(status_pill(
                                            palette,
                                            "●",
                                            &status_label,
                                            status_tone,
                                        )),
                                )
                                .when(revoked, |row| {
                                    row.child(render_hub_action_button(
                                        format!("external-bot-reconnect-{}", bot.bot_id),
                                        "다시 연결",
                                        can_reconnect,
                                        palette,
                                        move |window, cx| {
                                            on_reconnect_bot(
                                                bot_id_for_reconnect.clone(),
                                                window,
                                                cx,
                                            )
                                        },
                                    ))
                                })
                                .when(!revoked, |row| {
                                    if confirming_this && !revoking_this {
                                        row.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(space::S1_5U))
                                                .child(render_hub_action_button(
                                                    format!(
                                                        "external-bot-revoke-cancel-{}",
                                                        bot.bot_id
                                                    ),
                                                    "취소",
                                                    !state.is_busy(),
                                                    palette,
                                                    move |window, cx| on_cancel_revoke(window, cx),
                                                ))
                                                .child(
                                                    render_hub_action_button(
                                                        format!(
                                                            "external-bot-revoke-confirm-{}",
                                                            bot.bot_id
                                                        ),
                                                        "끊기 확인",
                                                        can_revoke,
                                                        palette,
                                                        move |window, cx| {
                                                            on_confirm_revoke(
                                                                bot_id_for_confirm.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    )
                                                    .bg(danger_bg)
                                                    .border_color(danger_border)
                                                    .text_color(danger_fg),
                                                ),
                                        )
                                    } else {
                                        row.child(render_hub_action_button(
                                            format!("external-bot-revoke-{}", bot.bot_id),
                                            if revoking_this {
                                                "해제 중..."
                                            } else {
                                                "연결 끊기"
                                            },
                                            can_revoke,
                                            palette,
                                            move |window, cx| {
                                                on_request_revoke(
                                                    bot_id_for_request.clone(),
                                                    window,
                                                    cx,
                                                )
                                            },
                                        ))
                                    }
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(meta_line),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .pt(px(space::S0_5U))
                                .child(status_pill(
                                    palette,
                                    "●",
                                    EXTERNAL_BOT_SECURITY_CONTRACT,
                                    StatusTone::Idle,
                                ))
                                .when(bot.security_locks.no_host_access, |row| {
                                    row.child(status_pill(
                                        palette,
                                        "●",
                                        "호스트 접근 차단",
                                        StatusTone::Idle,
                                    ))
                                }),
                        ),
                );
            }
        }
    }

    root = root.child(live_section);

    let mut catalog_cards = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child("지원 예정 목록"),
        );

    if let Some(caps) = state.capabilities.as_ref()
        && !caps.external_bots.catalog.is_empty()
    {
        for entry in &caps.external_bots.catalog {
            let (name, status_label, summary) = catalog_entry_display(&entry.id, &entry.status);
            catalog_cards = catalog_cards.child(
                div()
                    .id(SharedString::from(format!(
                        "external-bot-catalog-{}",
                        entry.id
                    )))
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .line_height(px(type_scale::LH_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(name),
                            )
                            .child(status_pill(palette, "●", status_label, StatusTone::Idle)),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(summary),
                    ),
            );
        }
    } else {
        for entry in EXTERNAL_BOT_CATALOG {
            catalog_cards = catalog_cards.child(
                div()
                    .id(SharedString::from(format!("external-bot-{}", entry.id)))
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .line_height(px(type_scale::LH_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(entry.name),
                            )
                            .child(status_pill(
                                palette,
                                "●",
                                entry.status_label,
                                entry.status_tone,
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(entry.summary),
                    ),
            );
        }
    }

    root.child(catalog_cards)
}

#[cfg(test)]
mod tests {
    use desk_protocol::{
        ConnectorTransportMode, ExternalBotSecurityLocks, ExternalConnectorState,
        PairedBotToolPolicy, PairedBotWriteMode,
    };
    use serde_json::json;

    use super::*;

    fn status_with_scopes(kind: ExternalConnectorKind, scopes: &[&str]) -> ExternalConnectorStatus {
        ExternalConnectorStatus {
            id: format!("{kind:?}"),
            kind,
            label: "계정".to_string(),
            transport_mode: kind.default_transport(),
            state: ExternalConnectorState::Connected,
            has_credentials: true,
            credential_fingerprint: None,
            account_label: None,
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            allowlist: Default::default(),
            auto_receive: None,
            polling_active: None,
            bound_bot_count: 0,
            last_inbound_at: None,
            last_outbound_at: None,
            last_error: None,
            updated_at: String::new(),
        }
    }

    fn paired_bot(
        bot_id: &str,
        availability: PairedBotAvailability,
        retry_after_ms: Option<u64>,
        removed: bool,
    ) -> ExternalPairedBotView {
        ExternalPairedBotView {
            bot_id: bot_id.to_string(),
            display_name: bot_id.to_string(),
            role: "reviewer".to_string(),
            avatar: None,
            color: None,
            provider_id: "external_paired".to_string(),
            endpoint_url: None,
            allowed_room_ids: vec!["room-1".to_string()],
            pairing_epoch: 1,
            status: if removed {
                "revoked".to_string()
            } else {
                "active".to_string()
            },
            removed,
            availability,
            status_code: String::new(),
            status_label_ko: String::new(),
            retry_after_ms,
            resets_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: None,
            updated_at_ms: None,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            host_access: "no_host_access".to_string(),
            security_locks: ExternalBotSecurityLocks {
                read_only: true,
                no_tools: true,
                no_host_access: true,
                write_mode: PairedBotWriteMode::ReadOnly,
                tool_policy: PairedBotToolPolicy::NoTools,
                host_access: "no_host_access".to_string(),
            },
        }
    }

    #[test]
    fn connections_hub_tabs_have_distinct_ids_and_default_to_mcp() {
        assert_eq!(ConnectionsHubTab::default(), ConnectionsHubTab::Mcp);
        let ids: Vec<&str> = ConnectionsHubTab::ALL.into_iter().map(|t| t.id()).collect();
        assert_eq!(ids.len(), 3);
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[1], ids[2]);
        assert_ne!(ids[0], ids[2]);
        assert!(is_tab_activation_key("enter"));
        assert!(is_tab_activation_key("space"));
        assert!(!is_tab_activation_key("escape"));
        assert!(!is_tab_activation_key("tab"));
    }

    #[test]
    fn mcp_bot_scope_distinguishes_all_allowed_and_selected_only() {
        let all = McpBotScope::from_target_bot_ids(&[]);
        assert_eq!(all, McpBotScope::AllAllowedBots);
        assert!(all.detail().contains("모든 허용된 봇"));

        let ids = vec!["bot-a".to_string(), "bot-b".to_string()];
        let selected = McpBotScope::from_target_bot_ids(&ids);
        assert_eq!(selected, McpBotScope::SelectedBotsOnly(2));
        assert!(selected.detail().contains("2개"));
    }

    #[test]
    fn supports_outbound_send_allows_threads_and_blocks_imap() {
        assert!(supports_outbound_send(ExternalConnectorKind::Gmail));
        assert!(supports_outbound_send(ExternalConnectorKind::Threads));
        assert!(supports_outbound_send(ExternalConnectorKind::Slack));
        assert!(!supports_outbound_send(ExternalConnectorKind::ImapSmtp));
        assert_eq!(
            channel_capability_label(ExternalConnectorKind::Threads),
            Some("승인 후 게시")
        );
        assert_ne!(
            channel_capability_label(ExternalConnectorKind::Threads),
            Some("초안 전용")
        );
    }

    #[test]
    fn gmail_send_capability_requires_exact_normalized_send_scope() {
        let empty = status_with_scopes(ExternalConnectorKind::Gmail, &[]);
        assert!(!connector_supports_outbound_send(&empty));
        assert_eq!(
            connector_capability_label(&empty),
            Some(GMAIL_READ_ONLY_CAPABILITY_LABEL)
        );

        let read_only = status_with_scopes(
            ExternalConnectorKind::Gmail,
            &["https://www.googleapis.com/auth/gmail.readonly"],
        );
        assert!(!connector_supports_outbound_send(&read_only));

        let spoofed = status_with_scopes(
            ExternalConnectorKind::Gmail,
            &["https://www.googleapis.com/auth/gmail.send.extra"],
        );
        assert!(!connector_supports_outbound_send(&spoofed));

        for scope in [
            "https://mail.google.com/",
            "https://mail.google.com",
            "https://www.googleapis.com/auth/gmail.send",
            "https://www.googleapis.com/auth/gmail.compose",
            "https://www.googleapis.com/auth/gmail.modify",
            "  HTTPS://WWW.GOOGLEAPIS.COM/AUTH/GMAIL.SEND  ",
        ] {
            let conn = status_with_scopes(ExternalConnectorKind::Gmail, &[scope]);
            assert!(
                connector_supports_outbound_send(&conn),
                "expected send scope for {scope}"
            );
            assert_eq!(
                connector_capability_label(&conn),
                Some(GMAIL_CAPABILITY_LABEL)
            );
        }

        let imap = status_with_scopes(ExternalConnectorKind::ImapSmtp, &[]);
        assert!(!connector_supports_outbound_send(&imap));
    }

    #[test]
    fn threads_send_capability_requires_exact_normalized_publish_scope() {
        let empty = status_with_scopes(ExternalConnectorKind::Threads, &[]);
        assert!(!connector_supports_outbound_send(&empty));
        assert_eq!(
            connector_capability_label(&empty),
            Some(THREADS_READ_ONLY_CAPABILITY_LABEL)
        );
        assert_eq!(empty.transport_mode, ConnectorTransportMode::OauthRest);

        let basic_only = status_with_scopes(ExternalConnectorKind::Threads, &["threads_basic"]);
        assert!(!connector_supports_outbound_send(&basic_only));
        assert_eq!(
            connector_capability_label(&basic_only),
            Some(THREADS_READ_ONLY_CAPABILITY_LABEL)
        );

        let spoofed = status_with_scopes(
            ExternalConnectorKind::Threads,
            &["threads_content_publish.extra"],
        );
        assert!(!connector_supports_outbound_send(&spoofed));

        for scopes in [
            vec!["threads_content_publish"],
            vec!["  THREADS_CONTENT_PUBLISH  "],
            vec!["threads_basic", "threads_content_publish"],
        ] {
            let conn = status_with_scopes(ExternalConnectorKind::Threads, &scopes);
            assert!(
                connector_supports_outbound_send(&conn),
                "expected publish scope for {scopes:?}"
            );
            assert_eq!(
                connector_capability_label(&conn),
                Some(THREADS_CAPABILITY_LABEL)
            );
        }
    }

    fn caps_with_flags(
        pairing_supported: bool,
        one_click_revoke: bool,
    ) -> ConnectionsCapabilitiesResponse {
        serde_json::from_value(json!({
            "channels": [
                {
                    "id": "gmail",
                    "canReceive": true,
                    "canDraft": true,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": true
                },
                {
                    "id": "imap",
                    "canReceive": true,
                    "canDraft": false,
                    "canSendAfterApproval": false,
                    "supportsSmtp": false,
                    "readOnlyMode": true,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                },
                {
                    "id": "whatsapp",
                    "canReceive": true,
                    "canDraft": false,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                },
                {
                    "id": "x",
                    "canReceive": false,
                    "canDraft": false,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                },
                {
                    "id": "linkedin",
                    "canReceive": false,
                    "canDraft": false,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                },
                {
                    "id": "threads",
                    "canReceive": true,
                    "canDraft": false,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                }
            ],
            "mcp": {
                "scopeModes": ["all_allowed_bots", "selected_bots_only"],
                "desktopOnlyInstall": true
            },
            "externalBots": {
                "pairingSupported": pairing_supported,
                "optInDefaultOff": true,
                "fixedSecurityLocks": ["read_only", "no_tools", "no_host_access"],
                "oneClickRevoke": one_click_revoke,
                "catalog": [{ "id": "muse_ai", "status": "planned" }]
            }
        }))
        .unwrap()
    }

    #[test]
    fn server_capabilities_override_send_fail_closed() {
        let caps: ConnectionsCapabilitiesResponse = serde_json::from_value(json!({
            "channels": [
                {
                    "id": "gmail",
                    "canReceive": true,
                    "canDraft": true,
                    "canSendAfterApproval": false,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": true
                },
                {
                    "id": "slack",
                    "canReceive": true,
                    "canDraft": true,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": true,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                },
                {
                    "id": "imap",
                    "canReceive": true,
                    "canDraft": false,
                    "canSendAfterApproval": false,
                    "supportsSmtp": false,
                    "readOnlyMode": true,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                }
            ],
            "mcp": {
                "scopeModes": ["all_allowed_bots", "selected_bots_only"],
                "desktopOnlyInstall": true
            },
            "externalBots": {
                "pairingSupported": false,
                "optInDefaultOff": true,
                "fixedSecurityLocks": ["read_only", "no_tools", "no_host_access"],
                "oneClickRevoke": true,
                "catalog": [{ "id": "muse_ai", "status": "planned" }]
            }
        }))
        .unwrap();

        let gmail = status_with_scopes(
            ExternalConnectorKind::Gmail,
            &["https://www.googleapis.com/auth/gmail.send"],
        );
        assert!(connector_supports_outbound_send(&gmail));
        assert!(!connector_supports_outbound_send_with_capabilities(
            &gmail, None
        ));
        assert_eq!(
            connector_capability_label_with_capabilities(&gmail, None),
            Some(CAPABILITY_UNAVAILABLE_LABEL)
        );
        assert!(!connector_supports_outbound_send_with_capabilities(
            &gmail,
            Some(&caps)
        ));
        assert_eq!(
            connector_capability_label_with_capabilities(&gmail, Some(&caps)),
            Some(GMAIL_LIVE_READ_ONLY_LABEL)
        );

        let slack = status_with_scopes(ExternalConnectorKind::Slack, &[]);
        assert!(!connector_supports_outbound_send_with_capabilities(
            &slack,
            Some(&caps)
        ));
        assert_eq!(
            connector_capability_label_with_capabilities(&slack, Some(&caps)),
            Some(MESSENGER_READ_ONLY_LABEL)
        );

        let telegram = status_with_scopes(ExternalConnectorKind::Telegram, &[]);
        assert!(!connector_supports_outbound_send_with_capabilities(
            &telegram,
            Some(&caps)
        ));
        assert_eq!(
            connector_capability_label_with_capabilities(&telegram, Some(&caps)),
            Some(CAPABILITY_UNAVAILABLE_LABEL)
        );

        let live_caps = caps_with_flags(true, true);
        assert!(connector_supports_outbound_send_with_capabilities(
            &gmail,
            Some(&live_caps)
        ));
        assert_eq!(
            connector_capability_label_with_capabilities(&gmail, Some(&live_caps)),
            Some(GMAIL_LIVE_SEND_LABEL)
        );
        let gmail_ro = status_with_scopes(ExternalConnectorKind::Gmail, &[]);
        assert_eq!(
            connector_capability_label_with_capabilities(&gmail_ro, Some(&live_caps)),
            Some(GMAIL_LIVE_READ_ONLY_LABEL)
        );

        let x = status_with_scopes(ExternalConnectorKind::X, &[]);
        assert_eq!(
            connector_capability_label_with_capabilities(&x, Some(&live_caps)),
            Some(SOCIAL_PUBLISH_ONLY_LABEL)
        );
        let linkedin = status_with_scopes(ExternalConnectorKind::Linkedin, &[]);
        assert_eq!(
            connector_capability_label_with_capabilities(&linkedin, Some(&live_caps)),
            Some(SOCIAL_PUBLISH_ONLY_LABEL)
        );
        let whatsapp = status_with_scopes(ExternalConnectorKind::Whatsapp, &[]);
        assert_eq!(
            connector_capability_label_with_capabilities(&whatsapp, Some(&live_caps)),
            Some(MESSENGER_SEND_LABEL)
        );
        let threads_pub =
            status_with_scopes(ExternalConnectorKind::Threads, &["threads_content_publish"]);
        assert_eq!(
            connector_capability_label_with_capabilities(&threads_pub, Some(&live_caps)),
            Some(THREADS_LIVE_PUBLISH_LABEL)
        );
        let threads_ro = status_with_scopes(ExternalConnectorKind::Threads, &["threads_basic"]);
        assert_eq!(
            connector_capability_label_with_capabilities(&threads_ro, Some(&live_caps)),
            Some(THREADS_LIVE_READ_ONLY_LABEL)
        );

        let imap = status_with_scopes(ExternalConnectorKind::ImapSmtp, &[]);
        assert!(!connector_supports_outbound_send_with_capabilities(
            &imap,
            Some(&caps)
        ));
        assert_eq!(
            connector_capability_label_with_capabilities(&imap, Some(&caps)),
            Some(IMAP_CAPABILITY_LABEL)
        );
    }

    #[test]
    fn external_bot_fault_badges_use_natural_korean_without_jargon() {
        let cases = vec![
            (
                paired_bot("ready", PairedBotAvailability::Ready, None, false),
                "연결됨",
                StatusTone::Done,
            ),
            (
                paired_bot(
                    "sub",
                    PairedBotAvailability::SubscriptionSuspended {
                        reason: "billing".to_string(),
                    },
                    None,
                    false,
                ),
                "구독 중지",
                StatusTone::Failed,
            ),
            (
                paired_bot("auth", PairedBotAvailability::AuthExpired, None, false),
                "다시 로그인 필요",
                StatusTone::Needs,
            ),
            (
                paired_bot(
                    "quota",
                    PairedBotAvailability::QuotaCooldown {
                        resets_at_ms: Some(1_000),
                    },
                    Some(121_000),
                    false,
                ),
                "3분 뒤 다시 시도",
                StatusTone::Needs,
            ),
            (
                paired_bot("revoked", PairedBotAvailability::Revoked, None, true),
                "연결 끊김",
                StatusTone::Idle,
            ),
        ];

        for (bot, expected_label, expected_tone) in cases {
            let (label, tone) = external_bot_status_badge(&bot);
            assert_eq!(label, expected_label);
            assert_eq!(tone, expected_tone);
            assert!(!label.contains("쿨다운"));
            assert!(!label.contains("바인딩"));
            assert!(!label.contains("executed=false"));
        }
    }

    #[test]
    fn external_bots_hub_state_enforces_capabilities_rooms_confirm_seq_and_expiry() {
        let mut state = ExternalBotsHubState::default();
        assert!(!state.can_issue_pairing_code(false));

        let active_bot = paired_bot("muse-ai", PairedBotAvailability::Ready, None, false);
        let bots_seq_1 = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(bots_seq_1, Ok(vec![active_bot.clone()])));
        assert!(!state.can_issue_pairing_code(false));
        assert!(!state.can_revoke_bot(&active_bot, false));

        let caps_seq_1 = state.next_capabilities_req_seq();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq_1, Ok(caps_with_flags(false, false)))
        );
        assert!(!state.can_issue_pairing_code(false));
        assert!(!state.can_revoke_bot(&active_bot, false));

        let caps_seq_2 = state.next_capabilities_req_seq();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq_2, Ok(caps_with_flags(true, true)))
        );
        assert!(!state.apply_capabilities_result_with_seq(caps_seq_1, Err("stale".to_string())));
        assert!(state.capabilities.is_some());
        assert!(state.capabilities_error.is_none());

        assert!(!state.can_issue_pairing_code(false));
        state.toggle_selected_room("room-1");
        assert!(state.can_issue_pairing_code(false));
        assert!(!state.can_issue_pairing_code(true));
        state.toggle_selected_room("room-1");
        assert!(!state.can_issue_pairing_code(false));
        state.toggle_selected_room("room-1");
        state.toggle_selected_room("room-deleted");
        assert_eq!(
            state.selected_rooms_for_issue(&["room-1".to_string()]),
            vec!["room-1".to_string()]
        );
        state.sync_selected_rooms(&["room-1".to_string()]);
        assert_eq!(state.selected_room_ids, vec!["room-1".to_string()]);

        assert!(state.can_revoke_bot(&active_bot, false));
        assert!(state.begin_confirmed_revoke("muse-ai", false).is_none());
        assert!(state.request_revoke_confirm("muse-ai", false));
        assert_eq!(state.confirm_revoke_bot_id.as_deref(), Some("muse-ai"));
        state.cancel_revoke_confirm();
        assert!(state.confirm_revoke_bot_id.is_none());
        assert!(state.request_revoke_confirm("muse-ai", false));
        let revoke_seq = state
            .begin_confirmed_revoke("muse-ai", false)
            .expect("confirmed revoke sequence");
        assert!(state.external_bots_req_seq > bots_seq_1);
        assert!(state.confirm_revoke_bot_id.is_none());
        assert!(!state.can_issue_pairing_code(false));
        assert!(!state.can_revoke_bot(&active_bot, false));

        let revoked_bot = paired_bot("muse-ai", PairedBotAvailability::Revoked, None, true);
        assert!(state.apply_revoked_bot_with_seq(revoke_seq, "muse-ai", Ok(revoked_bot.clone())));
        assert!(state.revoking_bot_id.is_none());
        assert!(!state.apply_bots_result_with_seq(bots_seq_1, Ok(vec![active_bot.clone()])));
        if let ExternalBotsLoadState::Loaded(bots) = &state.bots_state {
            assert!(bots[0].removed);
            assert!(!state.can_revoke_bot(&bots[0], false));
        } else {
            panic!("expected loaded bots state");
        }
        let post_revoke_bots_seq = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(post_revoke_bots_seq, Ok(vec![revoked_bot])));

        let issued = IssuedExternalBotPairingCodeResponse {
            code_id: "code-1".to_string(),
            code: "pb_code_test".to_string(),
            grant_type: desk_protocol::PairedBotGrantType::Pairing,
            target_bot_id: None,
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_string()],
            issued_at_ms: 1_000,
            expires_at_ms: 301_000,
        };
        assert!(!is_issued_code_expired(&issued, 300_999));
        assert_eq!(issued_code_remaining_ms(&issued, 300_999), 1);
        assert!(is_issued_code_expired(&issued, 301_000));
        assert_eq!(issued_code_remaining_ms(&issued, 400_000), 0);
        let pairing_seq = state.begin_pairing_code_issue();
        assert!(state.pairing_busy);
        assert!(state.apply_issued_code_with_seq(pairing_seq, Ok(issued)));
        assert!(!state.pairing_busy);
        assert!(state.issued_code.is_some());

        let caps_seq_3 = state.begin_capabilities_load();
        assert!(state.capabilities.is_none());
        assert!(state.apply_capabilities_result_with_seq(caps_seq_3, Err("boom".to_string())));
        assert!(state.capabilities.is_none());
        assert_eq!(state.capabilities_error.as_deref(), Some("boom"));

        state.apply_bots_result(Err(ExternalBotsLoadError::Disabled));
        assert_eq!(state.bots_state, ExternalBotsLoadState::Disabled);
        assert!(state.issued_code.is_none());

        state.reset();
        assert!(state.issued_code.is_none());
        assert!(state.selected_room_ids.is_empty());
        assert!(state.confirm_revoke_bot_id.is_none());
        assert!(state.capabilities_req_seq > caps_seq_3);
        assert!(state.external_bots_req_seq > post_revoke_bots_seq);
        assert!(state.pairing_issue_req_seq > pairing_seq);
        assert!(state.revoke_req_seq > revoke_seq);
        assert_eq!(state.bots_state, ExternalBotsLoadState::Idle);
    }

    #[test]
    fn begin_capabilities_load_clears_stale_capabilities_immediately() {
        let mut state = ExternalBotsHubState::default();
        let active_bot = paired_bot("muse-ai", PairedBotAvailability::Ready, None, false);
        let bots_seq = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(bots_seq, Ok(vec![active_bot.clone()])));

        let caps_seq_1 = state.begin_capabilities_load();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq_1, Ok(caps_with_flags(true, true)))
        );
        assert!(state.pairing_supported());
        assert!(state.one_click_revoke_supported());
        assert!(state.request_revoke_confirm("muse-ai", false));

        let caps_seq_2 = state.begin_capabilities_load();
        assert!(caps_seq_2 > caps_seq_1);
        assert!(state.capabilities.is_none());
        assert!(state.capabilities_error.is_none());
        assert!(state.confirm_revoke_bot_id.is_none());
        assert!(!state.pairing_supported());
        assert!(!state.one_click_revoke_supported());
        assert!(!state.can_revoke_bot(&active_bot, false));
        assert!(
            !state.apply_capabilities_result_with_seq(caps_seq_1, Ok(caps_with_flags(true, true)))
        );
        assert!(state.capabilities.is_none());
    }

    #[test]
    fn stale_pairing_and_revoke_responses_after_reset_are_ignored() {
        let mut state = ExternalBotsHubState::default();
        let active_bot = paired_bot("muse-ai", PairedBotAvailability::Ready, None, false);
        let bots_seq = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(bots_seq, Ok(vec![active_bot.clone()])));
        let caps_seq = state.begin_capabilities_load();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq, Ok(caps_with_flags(true, true)))
        );

        let pairing_seq = state.begin_pairing_code_issue();
        state.reset();

        let issued = IssuedExternalBotPairingCodeResponse {
            code_id: "code-stale".to_string(),
            code: "pb_code_stale".to_string(),
            grant_type: desk_protocol::PairedBotGrantType::Pairing,
            target_bot_id: None,
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_string()],
            issued_at_ms: 1_000,
            expires_at_ms: 301_000,
        };
        assert!(!state.apply_issued_code_with_seq(pairing_seq, Ok(issued)));
        assert!(state.issued_code.is_none());
        assert!(state.action_notice.is_none());
        assert!(state.action_error.is_none());

        let bots_seq_2 = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(bots_seq_2, Ok(vec![active_bot])));
        let caps_seq_2 = state.begin_capabilities_load();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq_2, Ok(caps_with_flags(true, true)))
        );
        assert!(state.request_revoke_confirm("muse-ai", false));
        let revoke_seq = state
            .begin_confirmed_revoke("muse-ai", false)
            .expect("revoke seq");
        state.reset();

        let revoked_bot = paired_bot("muse-ai", PairedBotAvailability::Revoked, None, true);
        assert!(!state.apply_revoked_bot_with_seq(revoke_seq, "muse-ai", Ok(revoked_bot)));
        assert_eq!(state.bots_state, ExternalBotsLoadState::Idle);
        assert!(state.revoking_bot_id.is_none());
        assert!(state.action_notice.is_none());
        assert!(state.action_error.is_none());
    }

    #[test]
    fn post_revoke_refresh_is_not_dropped_by_intermediate_list_refresh() {
        let mut state = ExternalBotsHubState::default();
        let active_bot = paired_bot("muse-ai", PairedBotAvailability::Ready, None, false);
        let initial_seq = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(initial_seq, Ok(vec![active_bot.clone()])));
        let caps_seq = state.begin_capabilities_load();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq, Ok(caps_with_flags(true, true)))
        );

        assert!(state.request_revoke_confirm("muse-ai", false));
        let revoke_seq = state
            .begin_confirmed_revoke("muse-ai", false)
            .expect("revoke seq");
        let intermediate_seq = state.next_external_bots_req_seq();

        let revoked_bot = paired_bot("muse-ai", PairedBotAvailability::Revoked, None, true);
        assert!(state.apply_revoked_bot_with_seq(revoke_seq, "muse-ai", Ok(revoked_bot.clone())));
        let post_revoke_seq = state.next_external_bots_req_seq();
        assert!(post_revoke_seq > intermediate_seq);

        assert!(!state.apply_bots_result_with_seq(intermediate_seq, Ok(vec![active_bot])));
        assert!(state.apply_bots_result_with_seq(post_revoke_seq, Ok(vec![revoked_bot])));
        if let ExternalBotsLoadState::Loaded(bots) = &state.bots_state {
            assert!(bots[0].removed);
        } else {
            panic!("expected loaded bots state");
        }
    }

    fn token_pair_response(
        bot_id: &str,
        pairing_epoch: u64,
        read_only: bool,
        no_tools: bool,
        no_host_access: bool,
    ) -> ExternalBotTokenPairResponse {
        ExternalBotTokenPairResponse {
            bot_id: bot_id.to_string(),
            pairing_epoch,
            token_family_id: "fam-1".to_string(),
            access_token: "secret-access".to_string(),
            access_expires_at_ms: 999_000,
            refresh_token: "secret-refresh".to_string(),
            refresh_expires_at_ms: 9_999_000,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            host_access: "no_host_access".to_string(),
            security_locks: ExternalBotSecurityLocks {
                read_only,
                no_tools,
                no_host_access,
                write_mode: PairedBotWriteMode::ReadOnly,
                tool_policy: PairedBotToolPolicy::NoTools,
                host_access: "no_host_access".to_string(),
            },
        }
    }

    fn setup_loaded_hub_with_bots(bots: Vec<ExternalPairedBotView>) -> ExternalBotsHubState {
        let mut state = ExternalBotsHubState::default();
        let bots_seq = state.next_external_bots_req_seq();
        assert!(state.apply_bots_result_with_seq(bots_seq, Ok(bots)));
        let caps_seq = state.begin_capabilities_load();
        assert!(
            state.apply_capabilities_result_with_seq(caps_seq, Ok(caps_with_flags(true, true)))
        );
        state
    }

    #[test]
    fn external_bot_pair_validation_enforces_format_endpoint_expiry_and_duplicates() {
        let active_bot = paired_bot("muse-active", PairedBotAvailability::Ready, None, false);
        let mut state = setup_loaded_hub_with_bots(vec![active_bot]);
        state.set_action_mode(ExternalBotsActionMode::RegisterWithCode);

        state.update_pair_field(ExternalBotPairField::PairCode, "pb_code_ok".to_string());
        state.update_pair_field(ExternalBotPairField::PairBotId, "BadId".to_string());
        state.update_pair_field(ExternalBotPairField::PairDisplayName, "뮤즈봇".to_string());
        assert!(!state.request_pair_confirm(10_000, false));
        assert!(state.confirm_pair.is_none());

        state.update_pair_field(ExternalBotPairField::PairBotId, "owner".to_string());
        assert!(!state.request_pair_confirm(10_000, false));
        assert!(
            state
                .action_error
                .as_deref()
                .is_some_and(|e| e.contains("예약된"))
        );

        state.update_pair_field(ExternalBotPairField::PairBotId, "muse-new".to_string());
        state.update_pair_field(
            ExternalBotPairField::PairEndpointUrl,
            "https://127.0.0.1/bot".to_string(),
        );
        assert!(!state.request_pair_confirm(10_000, false));
        assert_eq!(
            state.action_error.as_deref(),
            Some("허용되지 않는 주소나 민감한 정보가 들어 있어 요청을 막았어요.")
        );

        state.update_pair_field(
            ExternalBotPairField::PairEndpointUrl,
            "http://example.com/bot".to_string(),
        );
        assert!(!state.request_pair_confirm(10_000, false));

        state.update_pair_field(
            ExternalBotPairField::PairEndpointUrl,
            "https://bot.example.com/hook".to_string(),
        );
        state.update_pair_field(ExternalBotPairField::PairBotId, "muse-active".to_string());
        assert!(!state.request_pair_confirm(10_000, false));
        assert_eq!(
            state.action_error.as_deref(),
            Some("이미 같은 ID로 연결된 외부 봇이 있어요.")
        );

        let issued = IssuedExternalBotPairingCodeResponse {
            code_id: "code-exp".to_string(),
            code: "pb_code_exp".to_string(),
            grant_type: PairedBotGrantType::Pairing,
            target_bot_id: Some("muse-other".to_string()),
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_string()],
            issued_at_ms: 1_000,
            expires_at_ms: 5_000,
        };
        let issue_seq = state.begin_pairing_code_issue();
        assert!(state.apply_issued_code_with_seq(issue_seq, Ok(issued)));
        assert!(!state.use_issued_code_for_registration(5_000));
        assert_eq!(
            state.action_error.as_deref(),
            Some("연결 코드가 만료됐어요. 새 코드를 발급해 주세요.")
        );

        let issued_valid = IssuedExternalBotPairingCodeResponse {
            code_id: "code-bound".to_string(),
            code: "pb_code_bound".to_string(),
            grant_type: PairedBotGrantType::Pairing,
            target_bot_id: Some("muse-bound".to_string()),
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_string()],
            issued_at_ms: 1_000,
            expires_at_ms: 20_000,
        };
        let issue_seq_2 = state.begin_pairing_code_issue();
        assert!(state.apply_issued_code_with_seq(issue_seq_2, Ok(issued_valid)));
        state.update_pair_field(ExternalBotPairField::PairCode, "pb_code_bound".to_string());
        state.update_pair_field(ExternalBotPairField::PairBotId, "muse-new".to_string());
        assert!(!state.request_pair_confirm(10_000, false));
        assert_eq!(
            state.action_error.as_deref(),
            Some("연결 코드에 지정된 봇 ID와 입력한 봇 ID가 달라요.")
        );

        assert!(state.use_issued_code_for_registration(10_000));
        assert_eq!(state.pair_form.bot_id, "muse-bound");
        assert!(state.request_pair_confirm(10_000, false));
        assert!(state.confirm_pair.is_some());

        assert!(state.begin_confirmed_pair(20_000, false).is_none());
        assert!(state.confirm_pair.is_none());
        assert_eq!(
            state.action_error.as_deref(),
            Some("연결 코드가 만료됐어요. 새 코드를 발급해 주세요.")
        );
    }

    #[test]
    fn external_bot_reconnect_and_lock_verification_and_stale_pair_seq() {
        let mut revoked_bot = paired_bot("muse-old", PairedBotAvailability::Revoked, None, true);
        revoked_bot.revoked_at_ms = Some(10_000);
        let mut state = setup_loaded_hub_with_bots(vec![revoked_bot]);

        assert!(state.prefill_reconnect_bot("muse-old"));
        assert_eq!(state.action_mode, ExternalBotsActionMode::IssueCode);
        assert_eq!(state.pair_form.issue_target_bot_id, "muse-old");
        assert_eq!(
            state.issue_target_bot_id_for_request(),
            Ok(Some("muse-old".to_string()))
        );

        let old_code = IssuedExternalBotPairingCodeResponse {
            code_id: "code-old".to_string(),
            code: "pb_old".to_string(),
            grant_type: PairedBotGrantType::Pairing,
            target_bot_id: Some("muse-old".to_string()),
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_string()],
            issued_at_ms: 9_000,
            expires_at_ms: 50_000,
        };
        let s1 = state.begin_pairing_code_issue();
        assert!(state.apply_issued_code_with_seq(s1, Ok(old_code)));
        assert!(state.use_issued_code_for_registration(20_000));
        assert!(!state.request_pair_confirm(20_000, false));
        assert!(
            state
                .action_error
                .as_deref()
                .is_some_and(|e| e.contains("이 봇 ID로 새 코드"))
        );

        let fresh_code = IssuedExternalBotPairingCodeResponse {
            code_id: "code-fresh".to_string(),
            code: "pb_fresh".to_string(),
            grant_type: PairedBotGrantType::Pairing,
            target_bot_id: Some("muse-old".to_string()),
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-1".to_string()],
            issued_at_ms: 15_000,
            expires_at_ms: 50_000,
        };
        let s2 = state.begin_pairing_code_issue();
        assert!(state.apply_issued_code_with_seq(s2, Ok(fresh_code)));
        assert!(state.use_issued_code_for_registration(20_000));
        assert!(state.request_pair_confirm(20_000, false));
        assert!(state.confirm_pair.as_ref().is_some_and(|c| c.is_reconnect));

        state.update_pair_field(
            ExternalBotPairField::PairDisplayName,
            "뮤즈 수정".to_string(),
        );
        assert!(state.confirm_pair.is_none());

        assert!(state.request_pair_confirm(20_000, false));
        let (pair_seq, req) = state
            .begin_confirmed_pair(20_000, false)
            .expect("confirmed pair request");
        assert_eq!(req.grant_type, PairedBotGrantType::Pairing);
        assert_eq!(req.bot_id, "muse-old");
        assert!(state.pair_busy);

        let (applied_stale, _) = state.apply_paired_bot_with_seq(
            pair_seq.wrapping_sub(1),
            Ok(ExternalBotPairedSummary::from_response_and_wipe(
                token_pair_response("muse-old", 2, true, true, true),
            )),
        );
        assert!(!applied_stale);
        assert!(state.pair_busy);

        let (applied, should_refresh) = state.apply_paired_bot_with_seq(
            pair_seq,
            Ok(ExternalBotPairedSummary::from_response_and_wipe(
                token_pair_response("muse-old", 2, true, false, true),
            )),
        );
        assert!(applied);
        assert!(should_refresh);
        assert!(!state.pair_busy);
        assert!(state.issued_code.is_none());
        assert!(state.pair_form.code.is_empty());
        assert!(
            state
                .action_error
                .as_deref()
                .is_some_and(|e| e.contains("보안 잠금"))
        );

        assert_eq!(
            format_external_bot_error_ko("bot_id_taken"),
            Some("이미 같은 ID로 연결된 외부 봇이 있어요.")
        );
        assert_eq!(
            format_external_bot_error_ko("pairing_code_expired"),
            Some("연결 코드가 만료됐어요. 새 코드를 발급해 주세요.")
        );
        assert_eq!(
            format_external_bot_error_ko("tool_policy_escalation"),
            Some("외부 봇은 읽기 전용 · 도구 실행 꺼짐 · 호스트 접근 차단으로만 연결할 수 있어요.")
        );
    }

    #[test]
    fn external_bot_secrets_are_redacted_in_debug_and_failed_pair_refreshes_list() {
        let secret_code = "pb_super_secret_code_12345";
        let mut state = setup_loaded_hub_with_bots(vec![]);
        let issued = IssuedExternalBotPairingCodeResponse {
            code_id: "code-sec".to_string(),
            code: secret_code.to_string(),
            grant_type: PairedBotGrantType::Pairing,
            target_bot_id: None,
            code_challenge_s256: None,
            allowed_room_ids: vec!["room-alpha".to_string()],
            issued_at_ms: 1_000,
            expires_at_ms: 50_000,
        };
        let issue_seq = state.begin_pairing_code_issue();
        assert!(state.apply_issued_code_with_seq(issue_seq, Ok(issued)));
        assert!(state.use_issued_code_for_registration(2_000));
        state.update_pair_field(ExternalBotPairField::PairBotId, "muse-sec".to_string());
        state.update_pair_field(
            ExternalBotPairField::PairDisplayName,
            "뮤즈 보안".to_string(),
        );

        let event = ExternalBotFormEvent::FieldChanged {
            field: ExternalBotPairField::PairCode,
            value: secret_code.to_string(),
        };
        assert!(!format!("{event:?}").contains(secret_code));
        assert!(format!("{event:?}").contains("[REDACTED]"));
        assert!(!format!("{:?}", state.pair_form).contains(secret_code));
        assert!(!format!("{state:?}").contains(secret_code));

        assert!(state.request_pair_confirm(2_000, false));
        let (pair_seq, _) = state
            .begin_confirmed_pair(2_000, false)
            .expect("confirmed pair");
        assert!(!format!("{state:?}").contains(secret_code));

        state.update_pair_field(ExternalBotPairField::PairCode, "changed".to_string());
        let (applied_err, refresh_on_err) =
            state.apply_paired_bot_with_seq(pair_seq, Err("timeout".to_string()));
        assert!(applied_err);
        assert!(refresh_on_err);
        assert_eq!(state.action_error.as_deref(), Some("timeout"));

        assert!(state.request_pair_confirm(2_000, false));
        state.update_pair_field(ExternalBotPairField::PairCode, secret_code.to_string());
        assert!(state.request_pair_confirm(2_000, false));
        let (pair_seq_2, _) = state
            .begin_confirmed_pair(2_000, false)
            .expect("second confirmed pair");
        state.update_pair_field(ExternalBotPairField::PairCode, "mutated".to_string());
        let (applied_ok, refresh_on_ok) = state.apply_paired_bot_with_seq(
            pair_seq_2,
            Ok(ExternalBotPairedSummary::from_response_and_wipe(
                token_pair_response("muse-sec", 1, true, true, true),
            )),
        );
        assert!(applied_ok);
        assert!(refresh_on_ok);
        assert!(state.issued_code.is_none());

        assert!(
            ExternalBotPairField::IssueTargetBotId
                .belongs_to_mode(ExternalBotsActionMode::IssueCode)
        );
        assert!(
            !ExternalBotPairField::IssueTargetBotId
                .belongs_to_mode(ExternalBotsActionMode::RegisterWithCode)
        );
        assert!(
            ExternalBotPairField::PairCode
                .belongs_to_mode(ExternalBotsActionMode::RegisterWithCode)
        );
        assert!(!ExternalBotPairField::PairCode.belongs_to_mode(ExternalBotsActionMode::IssueCode));

        let rooms = vec![("room-alpha".to_string(), "기획 대화방".to_string())];
        assert_eq!(
            format_confirm_room_labels(
                Some(&["room-alpha".to_string(), "room-beta".to_string()]),
                &rooms
            ),
            "기획 대화방, room-beta"
        );
    }

    #[test]
    fn clamp_cursor_utf8_respects_multibyte_boundaries_and_max_len() {
        let ko = "뮤즈봇등록";
        assert_eq!(clamp_cursor_utf8(ko, 0, ko.len()), 0);
        assert_eq!(clamp_cursor_utf8(ko, 4, ko.len()), 3);
        assert_eq!(clamp_cursor_utf8(ko, 99, 7), 6);
        assert_eq!(clamp_cursor_utf8(ko, 3, 999), 3);
    }
}
