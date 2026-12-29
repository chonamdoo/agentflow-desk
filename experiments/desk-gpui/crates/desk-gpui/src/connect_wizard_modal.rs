use crate::theme::{border, component_size, dim};
use crate::ui_components::{
    render_fixed_row_between, render_fixed_wrap_row_tight, render_padded_section_column,
    render_wrap_row,
};
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    ChannelAllowlistRule, ConnectorTransportMode, ExternalConnectorKind, OAuthCompleteRequest,
    OAuthStartRequest, UpsertConnectorRequest,
};
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle,
    SharedString, Styled, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::connections_pane::connector_kind_label;
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius, space, type_scale,
};

actions!(desk_connect_wizard, [WizardPaste]);

#[path = "connect_wizard_save.rs"]
mod save;
#[path = "connect_wizard_signing.rs"]
mod signing;

const MAX_CREDENTIALS_JSON_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedOAuthCredentials {
    pub client_id: String,
    pub client_secret: Option<String>,
}

pub fn parse_google_credentials_json(raw: &str) -> Result<ParsedOAuthCredentials, String> {
    let parsed: serde_json::Value = serde_json::from_str(raw)
        .map_err(|_| "올바른 JSON 형식의 credentials.json 파일이 아닙니다.".to_string())?;
    let root = parsed
        .as_object()
        .ok_or_else(|| "credentials.json 최상위 객체가 올바르지 않습니다.".to_string())?;
    let section = root
        .get("installed")
        .and_then(|v| v.as_object())
        .or_else(|| root.get("web").and_then(|v| v.as_object()))
        .unwrap_or(root);
    let client_id = section
        .get("client_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if client_id.len() < 4 {
        return Err("credentials.json에서 유효한 client_id를 찾을 수 없습니다.".to_string());
    }
    let client_secret = section
        .get("client_secret")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(ParsedOAuthCredentials {
        client_id: client_id.to_string(),
        client_secret,
    })
}

pub fn oauth_provider_key(kind: ExternalConnectorKind) -> Option<&'static str> {
    match kind {
        ExternalConnectorKind::Gmail => Some("gmail"),
        ExternalConnectorKind::X => Some("x"),
        ExternalConnectorKind::Threads => Some("threads"),
        ExternalConnectorKind::Linkedin => Some("linkedin"),
        _ => None,
    }
}

pub fn oauth_connect_button_label(kind: ExternalConnectorKind) -> &'static str {
    match kind {
        ExternalConnectorKind::Gmail => "Google로 연결",
        ExternalConnectorKind::X => "X로 연결",
        ExternalConnectorKind::Threads => "Threads로 연결",
        ExternalConnectorKind::Linkedin => "LinkedIn으로 연결",
        _ => "브라우저로 연결",
    }
}

fn detect_env_oauth_providers() -> Vec<String> {
    const PAIRS: [(&str, &str); 4] = [
        ("gmail", "AGENTFLOW_GOOGLE_OAUTH_CLIENT_ID"),
        ("x", "AGENTFLOW_X_OAUTH_CLIENT_ID"),
        ("threads", "AGENTFLOW_THREADS_OAUTH_CLIENT_ID"),
        ("linkedin", "AGENTFLOW_LINKEDIN_OAUTH_CLIENT_ID"),
    ];
    PAIRS
        .iter()
        .filter_map(|(provider, env_key)| {
            std::env::var(env_key)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| v.len() >= 4)
                .map(|_| (*provider).to_string())
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WizardStep {
    #[default]
    Credentials = 1,
    SafetyPolicy = 2,
    VerifyAndSave = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WizardField {
    #[default]
    Label,
    Account,
    PrimarySecret,
    SecondarySecret,
    SigningSecret,
    AllowlistSenders,
    OAuthCode,
}

#[derive(Debug, Clone)]
pub struct ConnectWizardState {
    pub step: WizardStep,
    pub kind: ExternalConnectorKind,
    pub use_oauth_paste: bool,
    pub show_advanced: bool,
    pub owner_only_chat: bool,
    pub include_send_scope: bool,
    pub policy_acknowledged: bool,
    pub active_field: WizardField,
    pub label_composer: ComposerBuffer,
    pub account_composer: ComposerBuffer,
    pub primary_secret_composer: ComposerBuffer,
    pub secondary_secret_composer: ComposerBuffer,
    pub signing_secret_composer: ComposerBuffer,
    pub allowlist_composer: ComposerBuffer,
    pub oauth_code_composer: ComposerBuffer,
    pub oauth_configured_providers: Vec<String>,
    pub loaded_credentials_filename: Option<String>,
    pub picking_credentials: bool,
    pub pending_oauth_state: Option<String>,
    pub pending_authorize_url: Option<String>,
    pub request_gen: u64,
    pub busy: bool,
    pub error_message: Option<String>,
    pub verify_message: Option<String>,
}

impl Default for ConnectWizardState {
    fn default() -> Self {
        Self {
            step: WizardStep::Credentials,
            kind: ExternalConnectorKind::Slack,
            use_oauth_paste: false,
            show_advanced: false,
            owner_only_chat: true,
            include_send_scope: false,
            policy_acknowledged: false,
            active_field: WizardField::PrimarySecret,
            label_composer: ComposerBuffer::default(),
            account_composer: ComposerBuffer::default(),
            primary_secret_composer: ComposerBuffer::default(),
            secondary_secret_composer: ComposerBuffer::default(),
            signing_secret_composer: ComposerBuffer::default(),
            allowlist_composer: ComposerBuffer::default(),
            oauth_code_composer: ComposerBuffer::default(),
            oauth_configured_providers: Vec::new(),
            loaded_credentials_filename: None,
            picking_credentials: false,
            pending_oauth_state: None,
            pending_authorize_url: None,
            request_gen: 0,
            busy: false,
            error_message: None,
            verify_message: None,
        }
    }
}

impl ConnectWizardState {
    pub fn reset_for_kind(&mut self, kind: ExternalConnectorKind, is_remote: bool) {
        self.request_gen = self.request_gen.wrapping_add(1);
        self.clear_secrets();
        self.label_composer.clear();
        self.account_composer.clear();
        self.allowlist_composer.clear();
        self.step = WizardStep::Credentials;
        self.kind = kind;
        self.use_oauth_paste = is_remote;
        self.show_advanced = false;
        self.owner_only_chat = true;
        self.include_send_scope = false;
        self.policy_acknowledged = false;
        self.active_field = WizardField::PrimarySecret;
        self.loaded_credentials_filename = None;
        self.picking_credentials = false;
        self.pending_oauth_state = None;
        self.pending_authorize_url = None;
        self.busy = false;
        self.error_message = None;
        self.verify_message = None;
        let default_label = format!("{} 연결", connector_kind_label(kind));
        self.label_composer
            .replace_text_in_range(None, &default_label);
    }

    pub fn clear_secrets(&mut self) {
        self.primary_secret_composer.clear();
        self.secondary_secret_composer.clear();
        self.signing_secret_composer.clear();
        self.oauth_code_composer.clear();
        self.loaded_credentials_filename = None;
        self.pending_oauth_state = None;
        self.pending_authorize_url = None;
    }

    pub fn connector_id(&self) -> String {
        format!(
            "{}-primary",
            match self.kind {
                ExternalConnectorKind::Slack => "slack",
                ExternalConnectorKind::Telegram => "telegram",
                ExternalConnectorKind::Discord => "discord",
                ExternalConnectorKind::Whatsapp => "whatsapp",
                ExternalConnectorKind::Gmail => "gmail",
                ExternalConnectorKind::ImapSmtp => "imap_smtp",
                ExternalConnectorKind::X => "x",
                ExternalConnectorKind::Threads => "threads",
                ExternalConnectorKind::Linkedin => "linkedin",
            }
        )
    }

    pub fn is_oauth_preconfigured(&self) -> bool {
        oauth_provider_key(self.kind)
            .is_some_and(|key| self.oauth_configured_providers.iter().any(|p| p == key))
    }

    pub fn has_oauth_client_id(&self) -> bool {
        self.primary_secret_composer.text().trim().len() >= 4
    }

    pub fn apply_credentials_json(
        &mut self,
        filename: Option<String>,
        raw_json: &str,
    ) -> Result<ParsedOAuthCredentials, String> {
        let parsed = parse_google_credentials_json(raw_json)?;
        self.primary_secret_composer.clear();
        self.primary_secret_composer
            .replace_text_in_range(None, &parsed.client_id);
        self.secondary_secret_composer.clear();
        if let Some(secret) = parsed.client_secret.as_deref() {
            self.secondary_secret_composer
                .replace_text_in_range(None, secret);
        }
        let display_name = filename.unwrap_or_else(|| "credentials.json".to_string());
        self.loaded_credentials_filename = Some(display_name.clone());
        self.error_message = None;
        self.verify_message = Some(format!(
            "{display_name} 불러옴 — 이제 브라우저로 인증하기를 눌러 주세요."
        ));
        Ok(parsed)
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            WizardField::Label => &self.label_composer,
            WizardField::Account => &self.account_composer,
            WizardField::PrimarySecret => &self.primary_secret_composer,
            WizardField::SecondarySecret => &self.secondary_secret_composer,
            WizardField::SigningSecret => &self.signing_secret_composer,
            WizardField::AllowlistSenders => &self.allowlist_composer,
            WizardField::OAuthCode => &self.oauth_code_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            WizardField::Label => &mut self.label_composer,
            WizardField::Account => &mut self.account_composer,
            WizardField::PrimarySecret => &mut self.primary_secret_composer,
            WizardField::SecondarySecret => &mut self.secondary_secret_composer,
            WizardField::SigningSecret => &mut self.signing_secret_composer,
            WizardField::AllowlistSenders => &mut self.allowlist_composer,
            WizardField::OAuthCode => &mut self.oauth_code_composer,
        }
    }

    pub fn default_transport_mode(&self) -> ConnectorTransportMode {
        self.kind.default_transport()
    }

    pub fn is_oauth_kind(&self) -> bool {
        self.kind.is_oauth()
    }

    pub fn build_upsert_request(&self) -> Result<UpsertConnectorRequest, String> {
        let label = {
            let trimmed = self.label_composer.text().trim().to_string();
            if trimmed.is_empty() {
                format!("{} 연결", connector_kind_label(self.kind))
            } else {
                trimmed
            }
        };
        let account = self.account_composer.text().trim().to_string();
        let primary = self.primary_secret_composer.text().trim().to_string();
        let secondary = self.secondary_secret_composer.text().trim().to_string();
        let id = self.connector_id();

        let mut secrets = match self.kind {
            ExternalConnectorKind::Slack => {
                if primary.is_empty() || secondary.is_empty() {
                    return Err(
                        "Slack Bot 토큰(xoxb-)과 App 토큰(xapp-)을 모두 입력해 주세요.".to_string(),
                    );
                }
                serde_json::json!({ "botToken": primary, "appToken": secondary })
            }
            ExternalConnectorKind::Telegram | ExternalConnectorKind::Discord => {
                if primary.is_empty() {
                    return Err("봇 토큰을 입력해 주세요.".to_string());
                }
                serde_json::json!({ "botToken": primary })
            }
            ExternalConnectorKind::Whatsapp => {
                if primary.is_empty() || account.is_empty() || secondary.is_empty() {
                    return Err(
                        "Access Token, Phone Number ID(계정 칸), App Secret을 입력해 주세요."
                            .to_string(),
                    );
                }
                serde_json::json!({
                    "accessToken": primary,
                    "phoneNumberId": account,
                    "appSecret": secondary,
                })
            }
            ExternalConnectorKind::ImapSmtp => {
                if account.is_empty() || primary.is_empty() {
                    return Err("이메일 주소(계정)와 앱 비밀번호를 입력해 주세요.".to_string());
                }
                let host = if secondary.is_empty() {
                    "imap.gmail.com:993".to_string()
                } else {
                    secondary
                };
                let (imap_host, smtp_host) = if let Some((h, _)) = host.split_once(':') {
                    (h.to_string(), h.replacen("imap.", "smtp.", 1))
                } else {
                    (host.clone(), host.replacen("imap.", "smtp.", 1))
                };
                serde_json::json!({
                    "username": account,
                    "password": primary,
                    "imapHost": imap_host,
                    "imapPort": 993,
                    "smtpHost": smtp_host,
                    "smtpPort": 465,
                })
            }
            ExternalConnectorKind::Gmail
            | ExternalConnectorKind::X
            | ExternalConnectorKind::Threads
            | ExternalConnectorKind::Linkedin => {
                if primary.is_empty() {
                    return Err("Access Token을 입력해 주세요.".to_string());
                }
                serde_json::json!({ "accessToken": primary })
            }
        };

        let senders: Vec<String> = self
            .allowlist_composer
            .text()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        signing::add_to(self.kind, self.signing_secret_composer.text(), &mut secrets);

        Ok(UpsertConnectorRequest {
            id,
            kind: self.kind,
            label,
            transport_mode: self.default_transport_mode(),
            account_label: if account.is_empty() {
                None
            } else {
                Some(account)
            },
            allowlist: Some(ChannelAllowlistRule {
                allowlisted_senders: senders,
                allowlisted_channels: Vec::new(),
                owner_only_chat: self.owner_only_chat,
            }),
            secrets: Some(secrets),
        })
    }

    pub fn build_oauth_start_request(&self) -> Result<(String, OAuthStartRequest), String> {
        let Some(kind_str) = oauth_provider_key(self.kind) else {
            return Err("브라우저 간편 연결을 지원하지 않는 채널입니다.".to_string());
        };
        let typed_client_id = self.primary_secret_composer.text().trim().to_string();
        let (client_id, client_secret) = if typed_client_id.len() >= 4 {
            let trimmed_secret = self.secondary_secret_composer.text().trim().to_string();
            (
                Some(typed_client_id),
                if trimmed_secret.is_empty() {
                    None
                } else {
                    Some(trimmed_secret)
                },
            )
        } else if self.is_oauth_preconfigured() {
            (None, None)
        } else {
            return Err(
                "먼저 credentials.json을 불러오거나 고급 설정에서 Client ID를 입력해 주세요."
                    .to_string(),
            );
        };
        let label = self.label_composer.text().trim().to_string();
        Ok((
            format!("{kind_str}-primary"),
            OAuthStartRequest {
                kind: self.kind,
                label: if label.is_empty() {
                    Some(format!("{} 연결", connector_kind_label(self.kind)))
                } else {
                    Some(label)
                },
                client_id,
                client_secret,
                mode: if self.use_oauth_paste {
                    "paste_code".to_string()
                } else {
                    "loopback".to_string()
                },
                include_send_scope: matches!(
                    self.kind,
                    ExternalConnectorKind::Gmail | ExternalConnectorKind::Threads
                )
                .then_some(self.include_send_scope),
            },
        ))
    }

    pub fn build_oauth_complete_request(&self) -> Result<(String, OAuthCompleteRequest), String> {
        let Some(state) = self.pending_oauth_state.clone() else {
            return Err("먼저 브라우저 인증을 시작해 주세요.".to_string());
        };
        let raw_code = self.oauth_code_composer.text().trim().to_string();
        if raw_code.is_empty() {
            return Err("인증 코드 또는 리디렉션 주소를 붙여넣어 주세요.".to_string());
        }
        let kind_str = oauth_provider_key(self.kind).unwrap_or("oauth");
        let account = self.account_composer.text().trim().to_string();
        let (code, redirect_url) =
            if raw_code.starts_with("http://") || raw_code.starts_with("https://") {
                (None, Some(raw_code))
            } else {
                (Some(raw_code), None)
            };
        Ok((
            format!("{kind_str}-primary"),
            OAuthCompleteRequest {
                state,
                code,
                redirect_url,
                account_label: if account.is_empty() {
                    None
                } else {
                    Some(account)
                },
            },
        ))
    }
}

pub fn oauth_capability_notice(kind: ExternalConnectorKind, include_send_scope: bool) -> String {
    match kind {
        ExternalConnectorKind::Gmail if include_send_scope => format!(
            "• {} ({} 기본 잠금)\n• 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로 바꾸지 않습니다.\n• 인증 정보는 Desk 서버에만 보관해요. 서버를 껐다 켜면 다시 넣어야 할 수 있어요.",
            crate::connections_hub::GMAIL_CAPABILITY_LABEL,
            crate::connections_hub::GMAIL_APPROVAL_LOCK_LABEL
        ),
        ExternalConnectorKind::Gmail => format!(
            "• {} — 위 토글을 켜야 발송 권한을 함께 요청합니다.\n• 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로 바꾸지 않습니다.\n• 인증 정보는 Desk 서버에만 보관해요. 서버를 껐다 켜면 다시 넣어야 할 수 있어요.",
            crate::connections_hub::GMAIL_READ_ONLY_CAPABILITY_LABEL
        ),
        ExternalConnectorKind::Threads if include_send_scope => format!(
            "• {} (올리기 전 승인 묻기 기본 잠금)\n• 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로 바꾸지 않습니다.\n• 인증 정보는 Desk 서버에만 보관해요. 서버를 껐다 켜면 다시 넣어야 할 수 있어요.",
            crate::connections_hub::THREADS_CAPABILITY_LABEL
        ),
        ExternalConnectorKind::Threads => format!(
            "• {} — 위 토글을 켜야 게시 권한을 함께 요청합니다.\n• 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로 바꾸지 않습니다.\n• 인증 정보는 Desk 서버에만 보관해요. 서버를 껐다 켜면 다시 넣어야 할 수 있어요.",
            crate::connections_hub::THREADS_READ_ONLY_CAPABILITY_LABEL
        ),
        _ => "• 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로 바꾸지 않습니다.\n• 메일 발송·게시글 작성은 항상 사용자 승인 후에만 실행합니다.\n• 인증 정보는 Desk 서버에만 보관해요. 서버를 껐다 켜면 다시 넣어야 할 수 있어요.".to_string(),
    }
}

pub fn mask_secret_display(raw: &str, is_secret: bool) -> String {
    if !is_secret {
        return raw.replace('\n', " ");
    }
    let count = raw.chars().count();
    if count == 0 {
        return String::new();
    }
    "•".repeat(count.min(36))
}

#[derive(Clone)]
pub struct ConnectWizardCallbacks {
    pub on_submit_upsert: Arc<dyn Fn(u64, UpsertConnectorRequest) + Send + Sync>,
    pub on_start_oauth: Arc<dyn Fn(u64, String, OAuthStartRequest) + Send + Sync>,
    pub on_complete_oauth: Arc<dyn Fn(u64, String, OAuthCompleteRequest) + Send + Sync>,
    pub on_open_url: Arc<dyn Fn(String) + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

pub struct ConnectWizardModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub is_remote: bool,
    pub gate_blocked: bool,
    pub state: ConnectWizardState,
    server_oauth_providers_synced: bool,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; 7],
    field_caret_x: [Option<Pixels>; 7],
    pub(crate) scroll: ScrollHandle,
    callbacks: ConnectWizardCallbacks,
}

const WIZARD_KINDS: [ExternalConnectorKind; 9] = [
    ExternalConnectorKind::Gmail,
    ExternalConnectorKind::X,
    ExternalConnectorKind::Threads,
    ExternalConnectorKind::Linkedin,
    ExternalConnectorKind::Slack,
    ExternalConnectorKind::Telegram,
    ExternalConnectorKind::Discord,
    ExternalConnectorKind::Whatsapp,
    ExternalConnectorKind::ImapSmtp,
];

fn field_index(field: WizardField) -> usize {
    match field {
        WizardField::Label => 0,
        WizardField::Account => 1,
        WizardField::PrimarySecret => 2,
        WizardField::SecondarySecret => 3,
        WizardField::AllowlistSenders => 4,
        WizardField::OAuthCode => 5,
        WizardField::SigningSecret => 6,
    }
}

impl ConnectWizardModal {
    pub fn new(cx: &mut Context<Self>, callbacks: ConnectWizardCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            is_remote: false,
            gate_blocked: false,
            state: ConnectWizardState::default(),
            server_oauth_providers_synced: false,
            cursor_blink: CursorBlink::default(),
            field_bounds: [None; 7],
            field_caret_x: [None; 7],
            scroll: ScrollHandle::new(),
            callbacks,
        }
    }

    pub fn set_oauth_configured_providers(
        &mut self,
        providers: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.server_oauth_providers_synced = true;
        self.state.oauth_configured_providers = providers;
        cx.notify();
    }

    pub fn reset_for_reconnect(&mut self, is_remote: bool, cx: &mut Context<Self>) {
        self.is_remote = is_remote;
        self.server_oauth_providers_synced = false;
        self.state.reset_for_reconnect(is_remote);
        cx.notify();
    }

    pub fn open_for_kind(
        &mut self,
        kind: ExternalConnectorKind,
        is_remote: bool,
        gate_blocked: bool,
        cx: &mut Context<Self>,
    ) {
        self.is_remote = is_remote;
        self.gate_blocked = gate_blocked;
        if !self.server_oauth_providers_synced && self.state.oauth_configured_providers.is_empty() {
            self.state.oauth_configured_providers = detect_env_oauth_providers();
        }
        self.state.reset_for_kind(kind, is_remote);
        cx.notify();
    }

    fn open_credentials_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.busy || self.state.picking_credentials {
            return;
        }
        self.state.picking_credentials = true;
        self.state.error_message = None;
        let pick_gen = self.state.request_gen;
        cx.notify();
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("credentials.json 선택".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            let selected_path = match picked {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let loaded = if let Some(path) = selected_path {
                let filename = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string);
                let read_res = cx
                    .background_executor()
                    .spawn(async move {
                        let meta = std::fs::metadata(&path)
                            .map_err(|_| "선택한 파일을 읽을 수 없습니다.".to_string())?;
                        if meta.len() > MAX_CREDENTIALS_JSON_BYTES {
                            return Err(
                                "파일 크기가 너무 큽니다. Google credentials.json 파일을 선택해 주세요."
                                    .to_string(),
                            );
                        }
                        std::fs::read_to_string(&path)
                            .map_err(|_| "파일 내용을 UTF-8 텍스트로 읽을 수 없습니다.".to_string())
                    })
                    .await;
                Some((filename, read_res))
            } else {
                None
            };
            let _ = this.update(cx, |modal, cx| {
                if modal.state.apply_picked_credentials(pick_gen, loaded) {
                    cx.notify();
                }
            });
        })
        .detach();
        self.focus_handle.focus(window);
    }

    fn start_oauth_flow(&mut self, cx: &mut Context<Self>) {
        if self.gate_blocked || self.state.busy {
            return;
        }
        match self.state.build_oauth_start_request() {
            Ok((id, req)) => {
                self.state.busy = true;
                self.state.error_message = None;
                let request_gen = self.state.request_gen;
                cx.notify();
                (self.callbacks.on_start_oauth)(request_gen, id, req);
            }
            Err(msg) => {
                self.state.error_message = Some(msg);
                cx.notify();
            }
        }
    }

    fn on_paste(&mut self, _: &WizardPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &text);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if crate::theme::is_primary_shortcut_modifier(mods) {
            if key == "v"
                && let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                self.state
                    .active_composer_mut()
                    .replace_text_in_range(None, &text);
                self.state.error_message = None;
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
            }
            return;
        }
        if key == "escape" {
            self.state.clear_secrets();
            (self.callbacks.on_close)();
            return;
        }
        if key == "tab" {
            self.state.active_field = signing::next_field(&self.state, self.state.active_field);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            return;
        }
        if key == "backspace" {
            self.state.active_composer_mut().backspace();
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            return;
        }
        if key == "left" {
            self.state.active_composer_mut().move_left();
            cx.notify();
            return;
        }
        if key == "right" {
            self.state.active_composer_mut().move_right();
            cx.notify();
            return;
        }
        if let Some(ch) = event.keystroke.key_char.as_deref()
            && !ch.is_empty()
            && ch.chars().all(|c| !c.is_control())
        {
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, ch);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn render_field(
        &self,
        field: WizardField,
        title: &'static str,
        placeholder: &'static str,
        is_secret: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let active = self.state.active_field == field;
        let composer = match field {
            WizardField::Label => &self.state.label_composer,
            WizardField::Account => &self.state.account_composer,
            WizardField::PrimarySecret => &self.state.primary_secret_composer,
            WizardField::SecondarySecret => &self.state.secondary_secret_composer,
            WizardField::SigningSecret => &self.state.signing_secret_composer,
            WizardField::AllowlistSenders => &self.state.allowlist_composer,
            WizardField::OAuthCode => &self.state.oauth_code_composer,
        };
        let display_text = mask_secret_display(composer.text(), is_secret);
        let focus = self.focus_handle.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX5))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(title),
            )
            .child(
                div()
                    .id(("wizard-field", field_index(field)))
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.bg))
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            focus.focus(window);
                            this.state.active_field = field;
                            CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                            cx.notify();
                        }),
                    )
                    .child(WizardFieldInputHook {
                        modal: cx.entity().clone(),
                        field,
                        palette,
                        placeholder,
                        text: display_text,
                        selected: composer.selected_range(),
                        marked: composer.marked_range(),
                        is_active: active,
                    }),
            )
    }

    fn render_kind_row(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> gpui::Div {
        let mut kind_row = render_fixed_wrap_row_tight();
        for (ix, kind) in WIZARD_KINDS.iter().copied().enumerate() {
            let active = self.state.kind == kind;
            let is_remote = self.is_remote;
            kind_row = kind_row.child(
                div()
                    .id(("wizard-kind", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::MD))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.reset_for_kind(kind, is_remote);
                        cx.notify();
                    }))
                    .child(connector_kind_label(kind)),
            );
        }
        kind_row
    }

    fn render_oauth_card(
        &self,
        palette: &'static ThemePalette,
        can_submit: bool,
        action_bg: gpui::Rgba,
        action_fg: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let kind = self.state.kind;
        let preconfigured = self.state.is_oauth_preconfigured();
        let has_client_id = self.state.has_oauth_client_id();
        let can_start_oauth = can_submit && (preconfigured || has_client_id);
        let (oauth_btn_bg, oauth_btn_fg) = primary_action_style(palette, can_start_oauth);
        let subtitle = if preconfigured {
            "버튼 한 번으로 브라우저에서 로그인하면 바로 연결됩니다."
        } else if kind == ExternalConnectorKind::Gmail {
            "Google Cloud에서 받은 credentials.json을 불러온 뒤 브라우저에서 로그인하세요."
        } else {
            "credentials.json을 불러오거나 고급 설정에서 Client ID를 입력한 뒤 브라우저에서 로그인하세요."
        };

        let mut card = div().flex_shrink_0().flex().flex_col().gap(px(space::S3U));

        let is_gmail = kind == ExternalConnectorKind::Gmail;
        let (one_click_bg, one_click_fg) = if is_gmail && can_submit {
            (rgb(palette.ember), rgb(palette.ember_ink))
        } else {
            (action_bg, action_fg)
        };

        let mut hero = div()
            .relative()
            .flex_shrink_0()
            .p(px(space::S3_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX3))
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("{} 연결", connector_kind_label(kind))),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .line_height(px(type_scale::legacy::LH_17))
                            .text_color(rgb(palette.fg2))
                            .child(subtitle),
                    ),
            );

        if preconfigured {
            hero = hero
                .child(
                    div()
                        .id("wizard-oauth-one-click-btn")
                        .w_full()
                        .py(px(space::S2_5U))
                        .px(px(space::S3_5U))
                        .rounded(px(radius::MD))
                        .bg(one_click_bg)
                        .shadow(palette.lift_1())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::legacy::T13))
                        .font_weight(FontWeight::BOLD)
                        .text_color(one_click_fg)
                        .when(can_submit, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.start_oauth_flow(cx);
                            }))
                        })
                        .child(if self.state.busy {
                            "브라우저 여는 중…"
                        } else {
                            oauth_connect_button_label(kind)
                        }),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::legacy::LH_16_5))
                        .text_color(rgb(palette.fg3))
                        .child("버튼을 누르면 앱 안의 가짜 로그인 창이 아니라 시스템 브라우저가 열립니다. 비밀번호를 우리 화면에 치게 하지 않습니다."),
                );
        } else {
            let mut action_row = render_wrap_row();
            action_row = action_row
                .child(
                    div()
                        .id("wizard-load-credentials-json")
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .py(px(space::legacy::PX9))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s3))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .whitespace_nowrap()
                        .when(!self.state.busy && !self.state.picking_credentials, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_credentials_file_picker(window, cx);
                                }))
                        })
                        .child(if self.state.picking_credentials {
                            "파일 선택 중…"
                        } else {
                            "credentials.json 불러오기"
                        }),
                )
                .child(
                    div()
                        .id("wizard-oauth-start-btn")
                        .flex_1()
                        .min_w_0()
                        .px(px(space::S3_5U))
                        .py(px(space::legacy::PX9))
                        .rounded(px(radius::MD))
                        .bg(oauth_btn_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::BOLD)
                        .text_color(oauth_btn_fg)
                        .whitespace_nowrap()
                        .when(can_submit, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.start_oauth_flow(cx);
                            }))
                        })
                        .child(if self.state.busy {
                            "브라우저 여는 중…"
                        } else if has_client_id {
                            oauth_connect_button_label(kind)
                        } else {
                            "브라우저로 인증하기"
                        }),
                );
            hero = hero.child(action_row);

            if let Some(filename) = self.state.loaded_credentials_filename.as_deref() {
                hero = hero.child(
                    div()
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(palette.active_border())
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .child(format!("✓ {filename} 불러옴")),
                );
            }
        }

        card = card.child(hero);

        if let Some(auth_url) = self.state.pending_authorize_url.clone() {
            let on_open_url = self.callbacks.on_open_url.clone();
            let open_url = auth_url.clone();
            let copy_url = auth_url.clone();
            let banner_text = if self.state.use_oauth_paste {
                "브라우저에서 로그인한 뒤 표시된 코드나 주소를 아래에 붙여넣어 주세요."
            } else {
                "브라우저에서 로그인을 완료하면 자동으로 연결됩니다."
            };
            card = card.child(
                div()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(banner_text),
                    )
                    .child(
                        render_wrap_row()
                            .child(
                                div()
                                    .id("wizard-oauth-open-browser")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s3))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_open_url(open_url.clone()))
                                    .child("브라우저 다시 열기"),
                            )
                            .child(
                                div()
                                    .id("wizard-oauth-copy-url")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.bg))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_url.clone(),
                                        ));
                                        this.state.verify_message = Some(
                                            "인증 주소를 클립보드에 복사했습니다.".to_string(),
                                        );
                                        cx.notify();
                                    }))
                                    .child("인증 주소 복사"),
                            ),
                    ),
            );

            if self.state.use_oauth_paste {
                let on_complete_oauth = self.callbacks.on_complete_oauth.clone();
                card = card
                    .child(self.render_field(
                        WizardField::OAuthCode,
                        "인증 코드 또는 리디렉션 주소",
                        "브라우저 주소창의 URL 또는 인증 코드 붙여넣기",
                        true,
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .id("wizard-oauth-complete-btn")
                            .px(px(space::S3_5U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .when(can_submit, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some((request_gen, id, req)) =
                                            this.state.submit_code()
                                        {
                                            on_complete_oauth(request_gen, id, req);
                                        }
                                        cx.notify();
                                    }))
                            })
                            .child("인증 완료"),
                    );
            }
        }

        if matches!(
            kind,
            ExternalConnectorKind::Gmail | ExternalConnectorKind::Threads
        ) {
            let include_send = self.state.include_send_scope;
            let toggle_label = if kind == ExternalConnectorKind::Gmail {
                format!(
                    "발송 권한 포함 ({} 기본 잠금)",
                    crate::connections_hub::GMAIL_APPROVAL_LOCK_LABEL
                )
            } else {
                "게시 권한 포함 (올리기 전 승인 묻기 기본 잠금)".to_string()
            };
            card = card.child(
                div()
                    .id("wizard-oauth-send-scope-toggle")
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(if include_send {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.include_send_scope = !this.state.include_send_scope;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if include_send {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(if include_send { "✓" } else { " " }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(toggle_label),
                    ),
            );
        }

        card = card.child(
            div()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(oauth_capability_notice(kind, self.state.include_send_scope)),
        );

        let advanced_open = self.state.show_advanced;
        card = card.child(
            div()
                .id("wizard-oauth-advanced-toggle")
                .py(px(space::S1U))
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.show_advanced = !this.state.show_advanced;
                    cx.notify();
                }))
                .child(if advanced_open {
                    "고급 / 수동 설정 ▾"
                } else {
                    "고급 / 수동 설정 ▸"
                }),
        );

        if advanced_open {
            let paste = self.state.use_oauth_paste;
            let owner_only = self.state.owner_only_chat;
            let on_submit = self.callbacks.on_submit_upsert.clone();
            let on_complete_oauth = self.callbacks.on_complete_oauth.clone();
            let mut adv = div()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    render_wrap_row()
                        .child(
                            div()
                                .id("wizard-oauth-mode-auto")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::MD))
                                .bg(if !paste {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.bg)
                                })
                                .border_1()
                                .border_color(if !paste {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.use_oauth_paste = false;
                                    cx.notify();
                                }))
                                .child("로컬 브라우저 자동 연결"),
                        )
                        .child(
                            div()
                                .id("wizard-oauth-mode-paste")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::MD))
                                .bg(if paste {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.bg)
                                })
                                .border_1()
                                .border_color(if paste {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.use_oauth_paste = true;
                                    cx.notify();
                                }))
                                .child("원격 환경 · 코드 붙여넣기"),
                        ),
                )
                .child(self.render_field(
                    WizardField::Label,
                    "연결 이름 (선택)",
                    "예: 업무 Gmail",
                    false,
                    palette,
                    cx,
                ))
                .child(self.render_field(
                    WizardField::Account,
                    "계정 표시명 (선택)",
                    "예: owner@gmail.com 또는 @handle",
                    false,
                    palette,
                    cx,
                ))
                .child(self.render_field(
                    WizardField::PrimarySecret,
                    "Client ID 또는 Access Token 직접 입력",
                    "Client ID 또는 수동 Access Token",
                    false,
                    palette,
                    cx,
                ))
                .child(self.render_field(
                    WizardField::SecondarySecret,
                    "Client Secret (선택)",
                    "필요한 경우에만 입력",
                    true,
                    palette,
                    cx,
                ))
                .child(self.render_field(
                    WizardField::AllowlistSenders,
                    "허용 발신자 (쉼표 구분 · 선택)",
                    "예: owner@example.com",
                    false,
                    palette,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id("wizard-oauth-owner-only")
                                .px(px(space::S2_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(if owner_only {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.bg)
                                })
                                .border_1()
                                .border_color(if owner_only {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.owner_only_chat = !this.state.owner_only_chat;
                                    cx.notify();
                                }))
                                .child(if owner_only {
                                    "✓ 소유자 전용 제한"
                                } else {
                                    "소유자 전용 제한 (선택)"
                                }),
                        )
                        .child(
                            div()
                                .id("wizard-oauth-manual-token-save")
                                .px(px(space::legacy::PX11))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s3))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .when(can_submit, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some((request_gen, req)) = this.state.submit() {
                                                on_submit(request_gen, req);
                                            }
                                            cx.notify();
                                        },
                                    ))
                                })
                                .child("Access Token으로 직접 저장"),
                        ),
                );

            if self.state.pending_oauth_state.is_some() && !self.state.use_oauth_paste {
                adv = adv
                    .child(self.render_field(
                        WizardField::OAuthCode,
                        "수동 인증 코드 / 리디렉션 주소",
                        "자동 연결이 안 될 때만 붙여넣기",
                        true,
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .id("wizard-oauth-manual-complete-btn")
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s3))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .when(can_submit, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some((request_gen, id, req)) =
                                            this.state.submit_code()
                                        {
                                            on_complete_oauth(request_gen, id, req);
                                        }
                                        cx.notify();
                                    }))
                            })
                            .child("코드로 연결 완료"),
                    );
            }

            card = card.child(adv);
        }

        card
    }
}

impl Focusable for ConnectWizardModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for ConnectWizardModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .active_composer_mut()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.active_composer().selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.active_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_composer_mut().unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
        self.state.error_message = None;
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.state.error_message = None;
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let ix = field_index(self.state.active_field);
        let base = self.field_bounds[ix].unwrap_or(element_bounds);
        let x = self.field_caret_x[ix].unwrap_or_else(|| base.left() + px(space::S2_5U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S2U)),
            size(px(space::S3U), px(space::S5U)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct WizardFieldInputHook {
    modal: Entity<ConnectWizardModal>,
    field: WizardField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
}

impl IntoElement for WizardFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for WizardFieldInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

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
        style.size.height = px(space::legacy::PX22).into();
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
        let display: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.clone().into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_end = marked.end.min(display.len());
            vec![TextRun {
                len: m_end.max(display.len()),
                font,
                color,
                background_color: Some(rgba(self.palette.ime_bg).into()),
                underline: Some(UnderlineStyle {
                    color: Some(rgb(self.palette.term_cursor).into()),
                    thickness: px(border::THICK),
                    wavy: false,
                }),
                strikethrough: None,
            }]
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(type_scale::UI), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + shaped.x_for_index(cursor_utf8);
        let ix = field_index(self.field);
        self.modal.update(cx, |m, _| {
            m.field_bounds[ix] = Some(bounds);
            m.field_caret_x[ix] = Some(caret_x);
        });
        Some(shaped)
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
            let focus = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        if let Some(shaped) = prepaint.take() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let _ = shaped.paint(bounds.origin, px(type_scale::LH_UI), window, cx);
            });
        }
    }
}

impl Render for ConnectWizardModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let can_submit = !self.gate_blocked && !self.state.busy;
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close = self.callbacks.on_close.clone();
        let is_oauth = self.state.is_oauth_kind();

        let mut header_left = div().flex().flex_col().gap(px(space::S1U)).child(
            div()
                .text_size(px(type_scale::MESSAGE))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child("외부 채널 연결"),
        );

        if !is_oauth {
            header_left = header_left.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(step_chip(
                        "1. 채널 · 인증",
                        self.state.step == WizardStep::Credentials,
                        palette,
                    ))
                    .child(step_chip(
                        "2. 안전 정책",
                        self.state.step == WizardStep::SafetyPolicy,
                        palette,
                    ))
                    .child(step_chip(
                        "3. 연결 확인",
                        self.state.step == WizardStep::VerifyAndSave,
                        palette,
                    )),
            );
        }

        let mut body = div()
            .id("connect-wizard-modal")
            .key_context("ConnectWizardModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .w_full()
            .max_w(px(dim::legacy::D600))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between().child(header_left).child(
                    div()
                        .id("wizard-close-btn")
                        .flex_shrink_0()
                        .size(px(component_size::CONTROL_SM))
                        .rounded_full()
                        .bg(rgb(palette.s2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.clear_secrets();
                            cx.notify();
                            on_close();
                        }))
                        .child(icon_svg(
                            IconName::Close,
                            14.0,
                            Hsla::from(rgb(palette.fg2)),
                        )),
                ),
            );

        if self.gate_blocked {
            body = body.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(danger_fg)
                    .child("전체 봇 멈춤 또는 재개 대기 상태에서는 새 연결을 저장할 수 없습니다."),
            );
        }

        let mut content = render_padded_section_column();

        if is_oauth {
            content = content
                .child(self.render_kind_row(palette, cx))
                .child(self.render_oauth_card(palette, can_submit, action_bg, action_fg, cx));
        } else {
            match self.state.step {
                WizardStep::Credentials => {
                    let (primary_title, primary_ph, sec_title, sec_ph) = match self.state.kind {
                        ExternalConnectorKind::Slack => (
                            "Bot Token (xoxb-)",
                            "xoxb-...",
                            Some("App Token (xapp-)"),
                            Some("xapp-..."),
                        ),
                        ExternalConnectorKind::Telegram | ExternalConnectorKind::Discord => {
                            ("Bot Token", "봇 토큰을 입력하세요", None, None)
                        }
                        ExternalConnectorKind::Whatsapp => (
                            "Access Token",
                            "WhatsApp Cloud API 토큰을 입력하세요",
                            Some("App Secret"),
                            Some("필수 입력"),
                        ),
                        ExternalConnectorKind::ImapSmtp => (
                            "앱 비밀번호",
                            "앱 전용 비밀번호",
                            Some("IMAP 호스트 (기본 imap.gmail.com:993)"),
                            Some("imap.gmail.com:993"),
                        ),
                        _ => (
                            "Access Token",
                            "토큰을 입력하세요",
                            Some("App Secret (선택)"),
                            Some("비워 두어도 됩니다"),
                        ),
                    };

                    content = content.child(self.render_kind_row(palette, cx));

                    if let Some(cap) =
                        crate::connections_hub::channel_capability_label(self.state.kind)
                    {
                        content = content.child(
                            div()
                                .p(px(space::S2_5U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg2))
                                .child(cap),
                        );
                    }

                    if matches!(
                        self.state.kind,
                        ExternalConnectorKind::ImapSmtp | ExternalConnectorKind::Whatsapp
                    ) {
                        content = content.child(self.render_field(
                            WizardField::Account,
                            if self.state.kind == ExternalConnectorKind::ImapSmtp {
                                "이메일 주소"
                            } else {
                                "Phone Number ID"
                            },
                            if self.state.kind == ExternalConnectorKind::ImapSmtp {
                                "예: user@naver.com"
                            } else {
                                "WhatsApp Phone Number ID"
                            },
                            false,
                            palette,
                            cx,
                        ));
                    }

                    content = content.child(self.render_field(
                        WizardField::PrimarySecret,
                        primary_title,
                        primary_ph,
                        true,
                        palette,
                        cx,
                    ));

                    if let (Some(t), Some(p)) = (sec_title, sec_ph) {
                        content = content.child(self.render_field(
                            WizardField::SecondarySecret,
                            t,
                            p,
                            self.state.kind != ExternalConnectorKind::ImapSmtp,
                            palette,
                            cx,
                        ));
                    }

                    content = content.children(self.render_signing_field(palette, cx));

                    let advanced_open = self.state.show_advanced;
                    content = content.child(
                        div()
                            .id("wizard-non-oauth-advanced-toggle")
                            .py(px(space::S0_5U))
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.show_advanced = !this.state.show_advanced;
                                cx.notify();
                            }))
                            .child(if advanced_open {
                                "이름 · 계정 표시명 설정 ▾"
                            } else {
                                "이름 · 계정 표시명 설정 ▸"
                            }),
                    );

                    if advanced_open {
                        content = content.child(self.render_field(
                            WizardField::Label,
                            "연결 이름",
                            "예: 회사 Slack",
                            false,
                            palette,
                            cx,
                        ));
                        if !matches!(
                            self.state.kind,
                            ExternalConnectorKind::ImapSmtp | ExternalConnectorKind::Whatsapp
                        ) {
                            content = content.child(self.render_field(
                                WizardField::Account,
                                "계정 / 워크스페이스 표시명 (선택)",
                                "예: 우리 팀 워크스페이스",
                                false,
                                palette,
                                cx,
                            ));
                        }
                    }

                    content = content.child(
                        div().flex().justify_end().child(
                            div()
                                .id("wizard-step1-next")
                                .px(px(space::S3_5U))
                                .py(px(space::legacy::PX7))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.step = WizardStep::SafetyPolicy;
                                    this.state.error_message = None;
                                    cx.notify();
                                }))
                                .child("다음: 안전 정책 확인"),
                        ),
                    );
                }
                WizardStep::SafetyPolicy => {
                    let ack = self.state.policy_acknowledged;
                    let owner_only = self.state.owner_only_chat;
                    content = content
                        .child(
                            div()
                                .relative()
                                .p(px(space::S3_5U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(palette.authority_border())
                                .flex()
                                .flex_col()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("안전한 메시지 읽기 및 발송 승인 안내"),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .line_height(px(type_scale::legacy::LH_17))
                                        .text_color(rgb(palette.fg2))
                                        .child("• 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로 바꾸지 않습니다.\n• 메일·메신저 발송과 게시글 작성은 항상 사용자 미리보기 승인 후에만 실행합니다."),
                                ),
                        )
                        .child(self.render_field(
                            WizardField::AllowlistSenders,
                            "허용 발신자 ID (쉼표로 구분 · 비우면 기본 정책)",
                            "예: U12345, owner@example.com",
                            false,
                            palette,
                            cx,
                        ))
                        .child(
                            render_wrap_row()
                                .child(
                                    div()
                                        .id("wizard-owner-only-toggle")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1_5U))
                                        .rounded(px(radius::MD))
                                        .bg(if owner_only {
                                            rgb(palette.s3)
                                        } else {
                                            rgb(palette.s2)
                                        })
                                        .border_1()
                                        .border_color(if owner_only {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line)
                                        })
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .text_color(rgb(palette.fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.owner_only_chat =
                                                !this.state.owner_only_chat;
                                            cx.notify();
                                        }))
                                        .child(if owner_only {
                                            "✓ 소유자 전용 발신자만 허용"
                                        } else {
                                            "소유자 전용 제한 (선택)"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("wizard-policy-ack")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1_5U))
                                        .rounded(px(radius::MD))
                                        .bg(if ack {
                                            rgb(palette.s3)
                                        } else {
                                            rgb(palette.s2)
                                        })
                                        .border_1()
                                        .border_color(if ack {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line)
                                        })
                                        .text_size(px(type_scale::legacy::T11_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.policy_acknowledged =
                                                !this.state.policy_acknowledged;
                                            this.state.error_message = None;
                                            cx.notify();
                                        }))
                                        .child(if ack {
                                            "✓ 안전 정책 확인함"
                                        } else {
                                            "위 안전 정책 확인함 (필수)"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(
                                    div()
                                        .id("wizard-step2-prev")
                                        .px(px(space::S3U))
                                        .py(px(space::legacy::PX7))
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.step = WizardStep::Credentials;
                                            cx.notify();
                                        }))
                                        .child("이전"),
                                )
                                .child(
                                    div()
                                        .id("wizard-step2-next")
                                        .px(px(space::S3_5U))
                                        .py(px(space::legacy::PX7))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(action_fg)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if !this.state.policy_acknowledged {
                                                this.state.error_message = Some(
                                                    "안전 정책 확인 항목을 선택해 주세요."
                                                        .to_string(),
                                                );
                                                cx.notify();
                                                return;
                                            }
                                            this.state.step = WizardStep::VerifyAndSave;
                                            this.state.error_message = None;
                                            cx.notify();
                                        }))
                                        .child("다음: 연결 확인"),
                                ),
                        );
                }
                WizardStep::VerifyAndSave => {
                    let on_submit = self.callbacks.on_submit_upsert.clone();
                    content = content
                        .child(
                            div()
                                .p(px(space::S3U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T11_5))
                                .line_height(px(type_scale::legacy::LH_17))
                                .text_color(rgb(palette.fg2))
                                .child(
                                    "인증 정보는 Desk 서버에만 보관해요. 서버를 껐다 켜면 다시 넣어야 할 수 있어요. 외부 메시지를 보내지 않는 읽기 전용 테스트로 연결을 확인해요.",
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("wizard-step3-prev")
                                        .px(px(space::S3U))
                                        .py(px(space::legacy::PX7))
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.step = WizardStep::SafetyPolicy;
                                            cx.notify();
                                        }))
                                        .child("이전"),
                                )
                                .child(
                                    div()
                                        .id("wizard-save-and-test")
                                        .px(px(space::S3_5U))
                                        .py(px(space::legacy::PX7))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(action_fg)
                                        .when(can_submit, |d| {
                                            d.cursor_pointer().on_click(cx.listener(
                                                move |this, _, _, cx| {
                                                    if let Some((request_gen, req)) =
                                                        this.state.submit()
                                                    {
                                                        on_submit(request_gen, req);
                                                    }
                                                    cx.notify();
                                                },
                                            ))
                                        })
                                        .child("시크릿 저장 및 연결 확인"),
                                ),
                        );
                }
            }
        }

        if let Some(err) = self.state.error_message.as_deref() {
            content = content.child(
                div()
                    .px(px(space::legacy::PX11))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if let Some(info) = self.state.verify_message.as_deref() {
            content = content.child(
                div()
                    .px(px(space::legacy::PX11))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg))
                    .child(info.to_string()),
            );
        }

        let wizard_scroll = crate::ui_components::render_block_scroll_viewport(
            "wizard-scroll-content",
            &self.scroll,
            content,
        );
        body.child(wizard_scroll)
    }
}

fn step_chip(label: &'static str, active: bool, palette: &'static ThemePalette) -> gpui::Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2U))
        .py(px(space::legacy::PX2_5))
        .rounded_full()
        .bg(if active {
            rgb(palette.s3)
        } else {
            rgb(palette.s2)
        })
        .border_1()
        .border_color(if active {
            palette.active_border()
        } else {
            rgba(palette.line)
        })
        .text_size(px(type_scale::legacy::T10_5))
        .font_weight(if active {
            FontWeight::BOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            rgb(palette.fg)
        } else {
            rgb(palette.fg3)
        })
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_mask_never_exposes_raw_secret_and_clear_wipes_buffers() {
        assert_eq!(
            mask_secret_display("xoxb-secret-token", true),
            "•••••••••••••••••"
        );
        assert_eq!(mask_secret_display("plain-label", false), "plain-label");

        let mut state = ConnectWizardState {
            kind: ExternalConnectorKind::Slack,
            ..Default::default()
        };
        state
            .label_composer
            .replace_text_in_range(None, "Team Slack");
        state
            .primary_secret_composer
            .replace_text_in_range(None, "xoxb-111");
        state
            .secondary_secret_composer
            .replace_text_in_range(None, "xapp-222");
        state
            .oauth_code_composer
            .replace_text_in_range(None, "auth-code-xyz");
        state.pending_oauth_state = Some("state-123".to_string());

        let req = state.build_upsert_request().expect("valid slack request");
        assert_eq!(req.transport_mode, ConnectorTransportMode::Socket);
        state.clear_secrets();
        assert!(state.primary_secret_composer.text().is_empty());
        assert!(state.secondary_secret_composer.text().is_empty());
        assert!(state.oauth_code_composer.text().is_empty());
        assert!(state.pending_oauth_state.is_none());
    }

    #[test]
    fn remote_mode_selects_oauth_paste_for_gmail_and_social() {
        let mut state = ConnectWizardState::default();
        state.reset_for_kind(ExternalConnectorKind::Gmail, true);
        assert!(state.use_oauth_paste);
        assert_eq!(
            state.default_transport_mode(),
            ConnectorTransportMode::OauthPolling
        );
        assert!(state.build_oauth_start_request().is_err());
        state
            .primary_secret_composer
            .replace_text_in_range(None, "client-id-test");
        let (id, oauth_req) = state
            .build_oauth_start_request()
            .expect("valid oauth start");
        assert_eq!(id, "gmail-primary");
        assert_eq!(oauth_req.client_id.as_deref(), Some("client-id-test"));
        assert_eq!(oauth_req.mode, "paste_code");
    }

    #[test]
    fn parse_google_credentials_json_supports_installed_web_and_rejects_invalid() {
        let installed = r#"{
            "installed": {
                "client_id": "123456-abc.apps.googleusercontent.com",
                "client_secret": "GOCSPX-secret-val",
                "project_id": "my-proj"
            }
        }"#;
        let parsed_inst = parse_google_credentials_json(installed).expect("installed json");
        assert_eq!(
            parsed_inst.client_id,
            "123456-abc.apps.googleusercontent.com"
        );
        assert_eq!(
            parsed_inst.client_secret.as_deref(),
            Some("GOCSPX-secret-val")
        );

        let web = r#"{
            "web": {
                "client_id": "999888-web.apps.googleusercontent.com"
            }
        }"#;
        let parsed_web = parse_google_credentials_json(web).expect("web json");
        assert_eq!(
            parsed_web.client_id,
            "999888-web.apps.googleusercontent.com"
        );
        assert!(parsed_web.client_secret.is_none());

        assert!(parse_google_credentials_json("{not json").is_err());
        assert!(parse_google_credentials_json(r#"{"installed":{}}"#).is_err());
        assert!(parse_google_credentials_json(r#"{"web":{"client_id":"ab"}}"#).is_err());
    }

    #[test]
    fn simplified_oauth_flow_supports_preconfigured_one_click_and_json_import() {
        let mut state = ConnectWizardState {
            oauth_configured_providers: vec!["gmail".to_string()],
            ..Default::default()
        };
        state.reset_for_kind(ExternalConnectorKind::Gmail, false);
        assert!(state.is_oauth_preconfigured());
        assert!(!state.show_advanced);

        let (id, req) = state
            .build_oauth_start_request()
            .expect("preconfigured gmail starts without manual client_id");
        assert_eq!(id, "gmail-primary");
        assert!(req.client_id.is_none());
        assert!(req.client_secret.is_none());
        assert_eq!(req.mode, "loopback");
        assert_eq!(req.label.as_deref(), Some("Gmail 연결"));

        state.oauth_configured_providers.clear();
        state.reset_for_kind(ExternalConnectorKind::Gmail, false);
        assert!(!state.is_oauth_preconfigured());
        assert!(state.build_oauth_start_request().is_err());

        let json_payload =
            r#"{"installed":{"client_id":"cid-from-file","client_secret":"sec-from-file"}}"#;
        state
            .apply_credentials_json(Some("google-cred.json".to_string()), json_payload)
            .expect("apply credentials.json");
        assert_eq!(
            state.loaded_credentials_filename.as_deref(),
            Some("google-cred.json")
        );

        let (_, imported_req) = state
            .build_oauth_start_request()
            .expect("imported credentials start oauth");
        assert_eq!(imported_req.client_id.as_deref(), Some("cid-from-file"));
        assert_eq!(imported_req.client_secret.as_deref(), Some("sec-from-file"));
        assert_eq!(imported_req.mode, "loopback");
    }

    #[test]
    fn owner_only_chat_defaults_to_true_on_init_and_reset() {
        let mut state = ConnectWizardState::default();
        assert!(state.owner_only_chat);

        state.owner_only_chat = false;
        state.reset_for_kind(ExternalConnectorKind::Slack, false);
        assert!(state.owner_only_chat);

        state
            .primary_secret_composer
            .replace_text_in_range(None, "xoxb-111");
        state
            .secondary_secret_composer
            .replace_text_in_range(None, "xapp-222");
        let req = state.build_upsert_request().expect("valid slack request");
        assert!(
            req.allowlist
                .as_ref()
                .is_some_and(|rule| rule.owner_only_chat)
        );
    }

    #[test]
    fn wizard_includes_whatsapp_and_builds_valid_request() {
        assert!(WIZARD_KINDS.contains(&ExternalConnectorKind::Whatsapp));
        assert_eq!(WIZARD_KINDS.len(), 9);

        let mut state = ConnectWizardState::default();
        state.reset_for_kind(ExternalConnectorKind::Whatsapp, false);
        assert!(state.build_upsert_request().is_err());

        state
            .account_composer
            .replace_text_in_range(None, "1234567890");
        state
            .primary_secret_composer
            .replace_text_in_range(None, "wa-access-token");
        state
            .secondary_secret_composer
            .replace_text_in_range(None, "wa-app-secret");

        let req = state
            .build_upsert_request()
            .expect("valid whatsapp request");
        assert_eq!(req.kind, ExternalConnectorKind::Whatsapp);
        let secrets = req.secrets.expect("whatsapp secrets");
        assert_eq!(secrets["accessToken"], "wa-access-token");
        assert_eq!(secrets["phoneNumberId"], "1234567890");
        assert_eq!(secrets["appSecret"], "wa-app-secret");
    }

    #[test]
    fn oauth_start_request_matches_send_scope_toggle_and_notice_copy() {
        let mut state = ConnectWizardState {
            oauth_configured_providers: vec!["gmail".to_string(), "threads".to_string()],
            ..Default::default()
        };

        state.reset_for_kind(ExternalConnectorKind::Gmail, false);
        assert!(!state.include_send_scope);
        let (_, gmail_ro) = state.build_oauth_start_request().expect("gmail ro");
        assert_eq!(gmail_ro.include_send_scope, Some(false));
        let ro_copy = oauth_capability_notice(ExternalConnectorKind::Gmail, false);
        assert!(ro_copy.contains("발송 권한 없음"));

        state.include_send_scope = true;
        let (_, gmail_send) = state.build_oauth_start_request().expect("gmail send");
        assert_eq!(gmail_send.include_send_scope, Some(true));
        let send_copy = oauth_capability_notice(ExternalConnectorKind::Gmail, true);
        assert!(send_copy.contains("승인 후 답장 발송"));
        assert!(!send_copy.contains("발송 권한 없음"));

        state.reset_for_kind(ExternalConnectorKind::Threads, false);
        assert!(!state.include_send_scope);
        let (_, threads_ro) = state.build_oauth_start_request().expect("threads ro");
        assert_eq!(threads_ro.include_send_scope, Some(false));
        let threads_ro_copy = oauth_capability_notice(ExternalConnectorKind::Threads, false);
        assert!(threads_ro_copy.contains("게시 권한 없음"));
        assert!(!threads_ro_copy.contains("초안 전용"));

        state.include_send_scope = true;
        let (_, threads_pub) = state.build_oauth_start_request().expect("threads pub");
        assert_eq!(threads_pub.include_send_scope, Some(true));
        let threads_pub_copy = oauth_capability_notice(ExternalConnectorKind::Threads, true);
        assert!(threads_pub_copy.contains("승인 후 게시"));
        assert!(!threads_pub_copy.contains("지원하지 않습니다"));
    }
}
