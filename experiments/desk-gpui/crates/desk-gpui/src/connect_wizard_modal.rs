use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    ChannelAllowlistRule, ConnectorTransportMode, ExternalConnectorKind, OAuthCompleteRequest,
    OAuthStartRequest, UpsertConnectorRequest,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::connections_pane::connector_kind_label;
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius,
    top_highlight_hairline,
};

actions!(desk_connect_wizard, [WizardPaste]);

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
    AllowlistSenders,
    OAuthCode,
}

#[derive(Debug, Clone)]
pub struct ConnectWizardState {
    pub step: WizardStep,
    pub kind: ExternalConnectorKind,
    pub use_oauth_paste: bool,
    pub owner_only_chat: bool,
    pub policy_acknowledged: bool,
    pub active_field: WizardField,
    pub label_composer: ComposerBuffer,
    pub account_composer: ComposerBuffer,
    pub primary_secret_composer: ComposerBuffer,
    pub secondary_secret_composer: ComposerBuffer,
    pub allowlist_composer: ComposerBuffer,
    pub oauth_code_composer: ComposerBuffer,
    pub pending_oauth_state: Option<String>,
    pub pending_authorize_url: Option<String>,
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
            owner_only_chat: false,
            policy_acknowledged: false,
            active_field: WizardField::PrimarySecret,
            label_composer: ComposerBuffer::default(),
            account_composer: ComposerBuffer::default(),
            primary_secret_composer: ComposerBuffer::default(),
            secondary_secret_composer: ComposerBuffer::default(),
            allowlist_composer: ComposerBuffer::default(),
            oauth_code_composer: ComposerBuffer::default(),
            pending_oauth_state: None,
            pending_authorize_url: None,
            busy: false,
            error_message: None,
            verify_message: None,
        }
    }
}

impl ConnectWizardState {
    pub fn reset_for_kind(&mut self, kind: ExternalConnectorKind, is_remote: bool) {
        self.clear_secrets();
        self.label_composer.clear();
        self.account_composer.clear();
        self.allowlist_composer.clear();
        self.step = WizardStep::Credentials;
        self.kind = kind;
        self.use_oauth_paste = is_remote;
        self.owner_only_chat = false;
        self.policy_acknowledged = false;
        self.active_field = WizardField::PrimarySecret;
        self.pending_oauth_state = None;
        self.pending_authorize_url = None;
        self.busy = false;
        self.error_message = None;
        self.verify_message = None;
        let default_label = format!("{} 연결", connector_kind_label(kind));
        self.label_composer.replace_text_in_range(None, &default_label);
    }

    pub fn clear_secrets(&mut self) {
        self.primary_secret_composer.clear();
        self.secondary_secret_composer.clear();
        self.oauth_code_composer.clear();
        self.pending_oauth_state = None;
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            WizardField::Label => &self.label_composer,
            WizardField::Account => &self.account_composer,
            WizardField::PrimarySecret => &self.primary_secret_composer,
            WizardField::SecondarySecret => &self.secondary_secret_composer,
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
        let label = self.label_composer.text().trim().to_string();
        if label.is_empty() {
            return Err("연결 이름을 입력해 주세요.".to_string());
        }
        let account = self.account_composer.text().trim().to_string();
        let primary = self.primary_secret_composer.text().trim().to_string();
        let secondary = self.secondary_secret_composer.text().trim().to_string();

        let id = format!(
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
        );

        let secrets = match self.kind {
            ExternalConnectorKind::Slack => {
                if primary.is_empty() || secondary.is_empty() {
                    return Err("Slack Bot 토큰(xoxb-)과 App 토큰(xapp-)을 모두 입력해 주세요.".to_string());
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
                    return Err("Access Token, Phone Number ID(계정 칸), App Secret을 입력해 주세요.".to_string());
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
                    return Err("OAuth Client ID 또는 Access Token을 입력해 주세요.".to_string());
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

        Ok(UpsertConnectorRequest {
            id,
            kind: self.kind,
            label,
            transport_mode: self.default_transport_mode(),
            account_label: if account.is_empty() { None } else { Some(account) },
            allowlist: Some(ChannelAllowlistRule {
                allowlisted_senders: senders,
                allowlisted_channels: Vec::new(),
                owner_only_chat: self.owner_only_chat,
            }),
            secrets: Some(secrets),
        })
    }

    pub fn build_oauth_start_request(&self) -> Result<(String, OAuthStartRequest), String> {
        let client_id = self.primary_secret_composer.text().trim().to_string();
        if client_id.len() < 4 {
            return Err("OAuth Client ID(4자 이상)를 입력해 주세요.".to_string());
        }
        let client_secret = {
            let trimmed = self.secondary_secret_composer.text().trim().to_string();
            if trimmed.is_empty() { None } else { Some(trimmed) }
        };
        let label = self.label_composer.text().trim().to_string();
        let kind_str = match self.kind {
            ExternalConnectorKind::Gmail => "gmail",
            ExternalConnectorKind::X => "x",
            ExternalConnectorKind::Threads => "threads",
            ExternalConnectorKind::Linkedin => "linkedin",
            _ => return Err("OAuth 마법사가 지원되지 않는 채널입니다.".to_string()),
        };
        Ok((
            format!("{kind_str}-primary"),
            OAuthStartRequest {
                kind: self.kind,
                label: if label.is_empty() { None } else { Some(label) },
                client_id,
                client_secret,
                mode: if self.use_oauth_paste {
                    "paste_code".to_string()
                } else {
                    "loopback".to_string()
                },
                include_send_scope: None,
            },
        ))
    }

    pub fn build_oauth_complete_request(&self) -> Result<(String, OAuthCompleteRequest), String> {
        let Some(state) = self.pending_oauth_state.clone() else {
            return Err("먼저 OAuth 인증 시작을 눌러 주세요.".to_string());
        };
        let raw_code = self.oauth_code_composer.text().trim().to_string();
        if raw_code.is_empty() {
            return Err("인증 코드 또는 리디렉션 URL을 붙여넣어 주세요.".to_string());
        }
        let kind_str = match self.kind {
            ExternalConnectorKind::Gmail => "gmail",
            ExternalConnectorKind::X => "x",
            ExternalConnectorKind::Threads => "threads",
            ExternalConnectorKind::Linkedin => "linkedin",
            _ => "oauth",
        };
        let account = self.account_composer.text().trim().to_string();
        let (code, redirect_url) = if raw_code.starts_with("http://") || raw_code.starts_with("https://") {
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
                account_label: if account.is_empty() { None } else { Some(account) },
            },
        ))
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
    pub on_submit_upsert: Arc<dyn Fn(UpsertConnectorRequest) + Send + Sync>,
    pub on_start_oauth: Arc<dyn Fn(String, OAuthStartRequest) + Send + Sync>,
    pub on_complete_oauth: Arc<dyn Fn(String, OAuthCompleteRequest) + Send + Sync>,
    pub on_open_url: Arc<dyn Fn(String) + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

pub struct ConnectWizardModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub is_remote: bool,
    pub gate_blocked: bool,
    pub state: ConnectWizardState,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; 6],
    field_caret_x: [Option<Pixels>; 6],
    callbacks: ConnectWizardCallbacks,
}

const WIZARD_KINDS: [ExternalConnectorKind; 8] = [
    ExternalConnectorKind::Slack,
    ExternalConnectorKind::Telegram,
    ExternalConnectorKind::Discord,
    ExternalConnectorKind::Gmail,
    ExternalConnectorKind::ImapSmtp,
    ExternalConnectorKind::X,
    ExternalConnectorKind::Threads,
    ExternalConnectorKind::Linkedin,
];

fn field_index(field: WizardField) -> usize {
    match field {
        WizardField::Label => 0,
        WizardField::Account => 1,
        WizardField::PrimarySecret => 2,
        WizardField::SecondarySecret => 3,
        WizardField::AllowlistSenders => 4,
        WizardField::OAuthCode => 5,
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
            cursor_blink: CursorBlink::default(),
            field_bounds: [None; 6],
            field_caret_x: [None; 6],
            callbacks,
        }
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
        self.state.reset_for_kind(kind, is_remote);
        cx.notify();
    }

    fn on_paste(&mut self, _: &WizardPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            self.state.active_composer_mut().replace_text_in_range(None, &text);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if mods.platform || mods.control {
            if key == "v"
                && let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                self.state.active_composer_mut().replace_text_in_range(None, &text);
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
            self.state.active_field = match self.state.active_field {
                WizardField::Label => WizardField::Account,
                WizardField::Account => WizardField::PrimarySecret,
                WizardField::PrimarySecret => WizardField::SecondarySecret,
                WizardField::SecondarySecret => WizardField::AllowlistSenders,
                WizardField::AllowlistSenders => WizardField::OAuthCode,
                WizardField::OAuthCode => WizardField::Label,
            };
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
            self.state.active_composer_mut().replace_text_in_range(None, ch);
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
            WizardField::AllowlistSenders => &self.state.allowlist_composer,
            WizardField::OAuthCode => &self.state.oauth_code_composer,
        };
        let display_text = mask_secret_display(composer.text(), is_secret);
        let focus = self.focus_handle.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(title),
            )
            .child(
                div()
                    .id(("wizard-field", field_index(field)))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.bg))
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .px(px(10.0))
                    .py(px(8.0))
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
        let x = self.field_caret_x[ix].unwrap_or_else(|| base.left() + px(10.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(8.0)),
            size(px(12.0), px(20.0)),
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
        style.size.height = px(22.0).into();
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
                    thickness: px(2.0),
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
            .shape_line(display, px(12.5), &runs, None);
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
            window.handle_input(&focus, ElementInputHandler::new(bounds, self.modal.clone()), cx);
        }
        if let Some(shaped) = prepaint.take() {
            let _ = shaped.paint(bounds.origin, px(18.0), window, cx);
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

        let step_tabs = div()
            .flex()
            .items_center()
            .gap(px(6.0))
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
                "3. 검증 · 저장",
                self.state.step == WizardStep::VerifyAndSave,
                palette,
            ));

        let mut body = div()
            .relative()
            .overflow_hidden()
            .w(px(580.0))
            .max_w(px(620.0))
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(top_highlight_hairline(palette, true))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("외부 채널 연결 마법사"),
                            )
                            .child(step_tabs),
                    )
                    .child(
                        div()
                            .id("wizard-close-btn")
                            .size(px(28.0))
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
                            .child(icon_svg(IconName::Close, 14.0, Hsla::from(rgb(palette.fg2)))),
                    ),
            );

        if self.gate_blocked {
            body = body.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(11.5))
                    .text_color(danger_fg)
                    .child("재개 대기(boot-hold) 또는 전체 봇 멈춤 상태에서는 새 연결을 저장할 수 없습니다."),
            );
        }

        match self.state.step {
            WizardStep::Credentials => {
                let mut kind_row = div().w_full().flex_shrink_0().flex().flex_wrap().gap(px(6.0));
                for (ix, kind) in WIZARD_KINDS.iter().copied().enumerate() {
                    let active = self.state.kind == kind;
                    let is_remote = self.is_remote;
                    kind_row = kind_row.child(
                        div()
                            .id(("wizard-kind", ix))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(radius::MD))
                            .bg(if active { rgb(palette.s3) } else { rgb(palette.s2) })
                            .border_1()
                            .border_color(if active {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(11.5))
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

                let (primary_title, primary_ph, sec_title, sec_ph) = match self.state.kind {
                    ExternalConnectorKind::Slack => (
                        "Bot Token (xoxb-)",
                        "xoxb-...",
                        Some("App Token (xapp- · Socket Mode용)"),
                        Some("xapp-..."),
                    ),
                    ExternalConnectorKind::Telegram | ExternalConnectorKind::Discord => (
                        "Bot Token (Long-polling / Gateway WSS)",
                        "봇 토큰을 입력하세요",
                        None,
                        None,
                    ),
                    ExternalConnectorKind::ImapSmtp => (
                        "앱 비밀번호 (TLS 인증)",
                        "앱 전용 비밀번호",
                        Some("IMAP 호스트 (기본 imap.gmail.com:993)"),
                        Some("imap.gmail.com:993"),
                    ),
                    _ => (
                        "OAuth Client ID 또는 Access Token",
                        "Client ID 또는 Access Token",
                        Some("Client Secret (선택)"),
                        Some("비워 두어도 됩니다"),
                    ),
                };

                body = body
                    .child(kind_row)
                    .child(self.render_field(
                        WizardField::Label,
                        "연결 이름",
                        "예: 회사 Slack",
                        false,
                        palette,
                        cx,
                    ))
                    .child(self.render_field(
                        WizardField::Account,
                        "계정 / 워크스페이스 표시명 (선택)",
                        "예: owner@example.com",
                        false,
                        palette,
                        cx,
                    ))
                    .child(self.render_field(
                        WizardField::PrimarySecret,
                        primary_title,
                        primary_ph,
                        !self.state.is_oauth_kind(),
                        palette,
                        cx,
                    ));

                if let (Some(t), Some(p)) = (sec_title, sec_ph) {
                    body = body.child(self.render_field(
                        WizardField::SecondarySecret,
                        t,
                        p,
                        true,
                        palette,
                        cx,
                    ));
                }

                if self.state.is_oauth_kind() {
                    let paste = self.state.use_oauth_paste;
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("wizard-oauth-loopback")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(radius::MD))
                                    .bg(if !paste { rgb(palette.s3) } else { rgb(palette.s2) })
                                    .border_1()
                                    .border_color(if !paste {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.use_oauth_paste = false;
                                        cx.notify();
                                    }))
                                    .child("로컬 브라우저 인증 (Loopback)"),
                            )
                            .child(
                                div()
                                    .id("wizard-oauth-paste")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(radius::MD))
                                    .bg(if paste { rgb(palette.s3) } else { rgb(palette.s2) })
                                    .border_1()
                                    .border_color(if paste {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.use_oauth_paste = true;
                                        cx.notify();
                                    }))
                                    .child("원격 VM · 코드 붙여넣기"),
                            ),
                    );
                }

                body = body.child(
                    div()
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .id("wizard-step1-next")
                                .px(px(14.0))
                                .py(px(7.0))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(12.0))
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
                body = body
                    .child(
                        div()
                            .relative()
                            .overflow_hidden()
                            .p(px(14.0))
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(palette.authority_border())
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(top_highlight_hairline(palette, false))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("외부 채널 보안 및 발송 승인 경계"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(17.0))
                                    .text_color(rgb(palette.fg2))
                                    .child("• 모든 수신 메시지는 비신뢰 데이터(taint=1, authorityCeiling=1)로 격리되며 봇 장기 기억(MEMORY.md)에 직접 기록할 수 없습니다.\n• 외부 메일·메신저·소셜 발송은 소유자 미리보기 확인(payload_sha256 바인딩) 승인 없이는 절대 실행되지 않습니다."),
                            ),
                    )
                    .child(self.render_field(
                        WizardField::AllowlistSenders,
                        "허용 발신자 ID (쉼표로 구분 · 비우면 채널 기본 정책)",
                        "예: U12345, owner@example.com",
                        false,
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("wizard-owner-only-toggle")
                                    .px(px(10.0))
                                    .py(px(6.0))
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
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.owner_only_chat = !this.state.owner_only_chat;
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
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(radius::MD))
                                    .bg(if ack { rgb(palette.s3) } else { rgb(palette.s2) })
                                    .border_1()
                                    .border_color(if ack {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .text_size(px(11.5))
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
                                        "✓ 보안 경계에 동의함"
                                    } else {
                                        "위 보안 정책 확인함 (필수)"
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
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(12.0))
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
                                    .px(px(14.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.state.policy_acknowledged {
                                            this.state.error_message = Some(
                                                "2단계 보안 정책 확인에 동의해 주세요.".to_string(),
                                            );
                                            cx.notify();
                                            return;
                                        }
                                        this.state.step = WizardStep::VerifyAndSave;
                                        this.state.error_message = None;
                                        cx.notify();
                                    }))
                                    .child("다음: 검증 · 저장"),
                            ),
                    );
            }
            WizardStep::VerifyAndSave => {
                if self.state.is_oauth_kind() {
                    let on_start_oauth = self.callbacks.on_start_oauth.clone();
                    let on_complete_oauth = self.callbacks.on_complete_oauth.clone();
                    let on_open_url = self.callbacks.on_open_url.clone();
                    body = body.child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("wizard-oauth-start-btn")
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .when(can_submit, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                match this.state.build_oauth_start_request() {
                                                    Ok((id, req)) => {
                                                        this.state.busy = true;
                                                        this.state.error_message = None;
                                                        cx.notify();
                                                        on_start_oauth(id, req);
                                                    }
                                                    Err(msg) => {
                                                        this.state.error_message = Some(msg);
                                                        cx.notify();
                                                    }
                                                }
                                            },
                                        ))
                                    })
                                    .child("OAuth 인증 링크 생성"),
                            )
                            .when_some(self.state.pending_authorize_url.clone(), |d, auth_url| {
                                d.child(
                                    div()
                                        .id("wizard-oauth-open-browser")
                                        .px(px(12.0))
                                        .py(px(7.0))
                                        .rounded(px(radius::MD))
                                        .bg(action_bg)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(action_fg)
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| on_open_url(auth_url.clone()))
                                        .child("브라우저에서 로그인"),
                                )
                            }),
                    );
                    if self.state.pending_oauth_state.is_some() {
                        body = body
                            .child(self.render_field(
                                WizardField::OAuthCode,
                                "리디렉션 URL 또는 인증 코드 붙여넣기",
                                "http://127.0.0.1/...?code=... 또는 코드",
                                true,
                                palette,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("wizard-oauth-complete-btn")
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .when(can_submit, |d| {
                                        d.cursor_pointer().on_click(cx.listener(
                                            move |this, _, _, cx| {
                                                match this.state.build_oauth_complete_request() {
                                                    Ok((id, req)) => {
                                                        this.state.busy = true;
                                                        this.state.error_message = None;
                                                        this.state.clear_secrets();
                                                        cx.notify();
                                                        on_complete_oauth(id, req);
                                                    }
                                                    Err(msg) => {
                                                        this.state.error_message = Some(msg);
                                                        cx.notify();
                                                    }
                                                }
                                            },
                                        ))
                                    })
                                    .child("OAuth 토큰 교환 및 저장"),
                            );
                    }
                }

                let on_submit = self.callbacks.on_submit_upsert.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .id("wizard-step3-prev")
                                .px(px(12.0))
                                .py(px(7.0))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(12.0))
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
                                .px(px(14.0))
                                .py(px(7.0))
                                .rounded(px(radius::MD))
                                .bg(action_bg)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .when(can_submit, |d| {
                                    d.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            match this.state.build_upsert_request() {
                                                Ok(req) => {
                                                    this.state.busy = true;
                                                    this.state.error_message = None;
                                                    this.state.clear_secrets();
                                                    cx.notify();
                                                    on_submit(req);
                                                }
                                                Err(msg) => {
                                                    this.state.error_message = Some(msg);
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    ))
                                })
                                .child("금고 저장 및 연결 확인"),
                        ),
                );
            }
        }

        if let Some(err) = self.state.error_message.as_deref() {
            body = body.child(
                div()
                    .px(px(11.0))
                    .py(px(8.0))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(11.5))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        if let Some(info) = self.state.verify_message.as_deref() {
            body = body.child(
                div()
                    .px(px(11.0))
                    .py(px(8.0))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(palette.active_border())
                    .text_size(px(11.5))
                    .text_color(rgb(palette.fg))
                    .child(info.to_string()),
            );
        }

        div()
            .id("connect-wizard-modal")
            .key_context("ConnectWizardModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(body)
    }
}

fn step_chip(
    label: &'static str,
    active: bool,
    palette: &'static ThemePalette,
) -> gpui::Div {
    div()
        .px(px(8.0))
        .py(px(2.5))
        .rounded_full()
        .bg(if active { rgb(palette.s3) } else { rgb(palette.s2) })
        .border_1()
        .border_color(if active {
            palette.active_border()
        } else {
            rgba(palette.line)
        })
        .text_size(px(10.5))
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
        assert_eq!(mask_secret_display("xoxb-secret-token", true), "•••••••••••••••••");
        assert_eq!(mask_secret_display("plain-label", false), "plain-label");

        let mut state = ConnectWizardState {
            kind: ExternalConnectorKind::Slack,
            ..Default::default()
        };
        state.label_composer.replace_text_in_range(None, "Team Slack");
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
        let (id, oauth_req) = state.build_oauth_start_request().expect("valid oauth start");
        assert_eq!(id, "gmail-primary");
        assert_eq!(oauth_req.mode, "paste_code");
    }
}
