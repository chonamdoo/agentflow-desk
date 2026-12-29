use desk_protocol::{
    ChannelCapabilities, ConnectionsCapabilitiesResponse, ExternalConnectorKind,
    ExternalConnectorStatus, ExternalPairedBotView, IssuedExternalBotPairingCodeResponse,
    PairedBotAvailability,
};
use gpui::{
    App, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, KeyDownEvent, ParentElement,
    SharedString, Stateful, Styled, Window, div, prelude::*, px, rgb, rgba,
};

use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, danger_pill_colors, opacity, radius, space,
    status_pill, type_scale,
};
use crate::ui_components::render_secondary_button_frame;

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

#[derive(Debug, Clone, Default)]
pub struct ExternalBotsHubState {
    pub capabilities: Option<ConnectionsCapabilitiesResponse>,
    pub capabilities_error: Option<String>,
    pub bots_state: ExternalBotsLoadState,
    pub issued_code: Option<IssuedExternalBotPairingCodeResponse>,
    pub code_copied: bool,
    pub pairing_busy: bool,
    pub revoking_bot_id: Option<String>,
    pub confirm_revoke_bot_id: Option<String>,
    pub selected_room_ids: Vec<String>,
    pub capabilities_req_seq: u64,
    pub external_bots_req_seq: u64,
    pub pairing_issue_req_seq: u64,
    pub revoke_req_seq: u64,
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
}

impl ExternalBotsHubState {
    pub fn reset(&mut self) {
        let next_caps_seq = self.capabilities_req_seq.wrapping_add(1);
        let next_bots_seq = self.external_bots_req_seq.wrapping_add(1);
        let next_pairing_seq = self.pairing_issue_req_seq.wrapping_add(1);
        let next_revoke_seq = self.revoke_req_seq.wrapping_add(1);
        *self = Self::default();
        self.capabilities_req_seq = next_caps_seq;
        self.external_bots_req_seq = next_bots_seq;
        self.pairing_issue_req_seq = next_pairing_seq;
        self.revoke_req_seq = next_revoke_seq;
    }

    pub fn next_capabilities_req_seq(&mut self) -> u64 {
        self.capabilities_req_seq = self.capabilities_req_seq.wrapping_add(1);
        self.capabilities_req_seq
    }

    pub fn begin_capabilities_load(&mut self) -> u64 {
        self.capabilities = None;
        self.capabilities_error = None;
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

    pub fn next_revoke_req_seq(&mut self) -> u64 {
        self.revoke_req_seq = self.revoke_req_seq.wrapping_add(1);
        self.revoke_req_seq
    }

    pub fn begin_pairing_code_issue(&mut self) -> u64 {
        self.pairing_busy = true;
        self.action_error = None;
        self.action_notice = None;
        self.next_pairing_issue_req_seq()
    }

    pub fn is_busy(&self) -> bool {
        self.pairing_busy || self.revoking_bot_id.is_some()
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
                self.issued_code = None;
                self.code_copied = false;
                self.bots_state = ExternalBotsLoadState::Disabled;
            }
            Err(ExternalBotsLoadError::LocalOnly) => {
                self.issued_code = None;
                self.code_copied = false;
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

#[derive(Clone)]
pub struct ExternalBotsTabCallbacks {
    pub on_refresh: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_toggle_room: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_issue_code: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_copy_code: std::rc::Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_dismiss_code: std::rc::Rc<dyn Fn(&mut Window, &mut App)>,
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

pub fn render_external_bots_tab(
    state: &ExternalBotsHubState,
    available_rooms: &[(String, String)],
    now_ms: u64,
    gate_blocked: bool,
    palette: &'static ThemePalette,
    callbacks: ExternalBotsTabCallbacks,
) -> Stateful<Div> {
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let can_issue = state.can_issue_pairing_code(gate_blocked)
        && available_rooms
            .iter()
            .any(|(room_id, _)| state.selected_room_ids.contains(room_id));
    let lock_labels = security_lock_labels(state.capabilities.as_ref());

    let mut lock_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));
    for label in lock_labels {
        lock_row = lock_row.child(status_pill(palette, "●", label, StatusTone::Idle));
    }

    let mut room_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .pt(px(space::S1U))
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

    let on_refresh_top = callbacks.on_refresh.clone();
    let on_issue = callbacks.on_issue_code.clone();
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
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(render_hub_action_button(
                            "external-bots-refresh",
                            "새로고침",
                            !state.is_busy(),
                            palette,
                            move |window, cx| on_refresh_top(window, cx),
                        ))
                        .child(render_hub_action_button(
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
                ),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(
                    "외부 봇은 허용된 대화 내용만 읽고 답합니다. 파일 수정이나 도구 실행은 기본으로 꺼져 있으며 언제든 연결을 끊을 수 있습니다.",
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
                .child("현재 서버에서 외부 봇 참여 키 발급 기능이 비활성화되어 있습니다."),
        );
    }

    header_card = header_card.child(room_section);

    let mut root = div()
        .id("connections-external-bots-tab")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .child(header_card);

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
}
