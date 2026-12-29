use crate::theme::dim;
use crate::ui_components::render_fixed_column_md;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    ExternalConnectorKind, ExternalConnectorState, ExternalConnectorStatus, McpCatalogEntry,
    McpMarketplaceCatalogResponse, McpMarketplaceCategory, McpMarketplaceHostCompat,
    McpMarketplaceInstallView, McpMarketplaceRiskTier, McpMarketplaceTrustTier, McpOAuthAuthStatus,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius,
    space, status_pill, type_scale,
};

actions!(desk_mcp_marketplace, [McpMarketplaceSearchPaste]);

const MARKETPLACE_HEADING_KO: &str = "커넥터 · 마켓플레이스";
const MARKETPLACE_SUBTITLE_KO: &str = "검증된 공식 MCP 도구와 메일·메신저·소셜 채널(Gmail · Telegram · Discord · X · Threads · LinkedIn)을 안전하게 연결합니다.";
const MARKETPLACE_SEARCH_PLACEHOLDER_KO: &str = "MCP·커넥터·소셜 이름·제공사 검색";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketplaceFilterCategory {
    Mcp(McpMarketplaceCategory),
    Social,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinConnectorCatalogEntry {
    pub id: &'static str,
    pub kind: ExternalConnectorKind,
    pub category: MarketplaceFilterCategory,
    pub title_ko: &'static str,
    pub summary_ko: &'static str,
    pub publisher: &'static str,
    pub transport_label: &'static str,
    pub tags: &'static [&'static str],
}

pub const BUILTIN_CONNECTOR_CATALOG_ENTRIES: [BuiltinConnectorCatalogEntry; 6] = [
    BuiltinConnectorCatalogEntry {
        id: "gmail",
        kind: ExternalConnectorKind::Gmail,
        category: MarketplaceFilterCategory::Mcp(McpMarketplaceCategory::CollabMessenger),
        title_ko: "Gmail",
        summary_ko: "읽기 · 검색 · 초안 · 승인 후 답장 발송 (보내기 전 승인 묻기 기본 잠금).",
        publisher: "Google",
        transport_label: "OAuth",
        tags: &["gmail", "지메일", "email", "mail", "메일", "google"],
    },
    BuiltinConnectorCatalogEntry {
        id: "telegram",
        kind: ExternalConnectorKind::Telegram,
        category: MarketplaceFilterCategory::Mcp(McpMarketplaceCategory::CollabMessenger),
        title_ko: "Telegram",
        summary_ko: "Telegram 봇 메시지를 안전하게 수신하고 소유자 승인 후 답장합니다.",
        publisher: "Telegram",
        transport_label: "Long-polling",
        tags: &["telegram", "텔레그램", "messenger", "메신저", "chat", "bot"],
    },
    BuiltinConnectorCatalogEntry {
        id: "discord",
        kind: ExternalConnectorKind::Discord,
        category: MarketplaceFilterCategory::Mcp(McpMarketplaceCategory::CollabMessenger),
        title_ko: "Discord",
        summary_ko: "Discord 서버·채널 메시지를 읽고 소유자 승인 후 답장합니다.",
        publisher: "Discord",
        transport_label: "Gateway WSS",
        tags: &["discord", "디스코드", "messenger", "메신저", "chat", "bot"],
    },
    BuiltinConnectorCatalogEntry {
        id: "x",
        kind: ExternalConnectorKind::X,
        category: MarketplaceFilterCategory::Social,
        title_ko: "X (Twitter)",
        summary_ko: "X 게시물 초안을 작성하고 소유자 미리보기 승인 후 안전하게 발행합니다.",
        publisher: "X",
        transport_label: "OAuth",
        tags: &["x", "twitter", "트위터", "소셜", "social", "sns", "post"],
    },
    BuiltinConnectorCatalogEntry {
        id: "threads",
        kind: ExternalConnectorKind::Threads,
        category: MarketplaceFilterCategory::Social,
        title_ko: "Threads",
        summary_ko: "Meta Threads 텍스트·캐러셀 초안 전용 (외부 게시·발송 미지원).",
        publisher: "Meta",
        transport_label: "OAuth",
        tags: &["threads", "스레드", "meta", "소셜", "social", "sns"],
    },
    BuiltinConnectorCatalogEntry {
        id: "linkedin",
        kind: ExternalConnectorKind::Linkedin,
        category: MarketplaceFilterCategory::Social,
        title_ko: "LinkedIn",
        summary_ko: "LinkedIn 포스트·문서 슬라이드 초안을 작성하고 소유자 승인 후 게시합니다.",
        publisher: "LinkedIn",
        transport_label: "OAuth",
        tags: &["linkedin", "링크드인", "소셜", "social", "sns", "b2b"],
    },
];

#[derive(Clone)]
pub struct McpMarketplaceCallbacks {
    pub on_refresh: Arc<dyn Fn() + Send + Sync>,
    pub on_open_custom_install: Arc<dyn Fn() + Send + Sync>,
    pub on_open_install:
        Arc<dyn Fn(McpCatalogEntry, Option<McpMarketplaceInstallView>) + Send + Sync>,
    pub on_open_oauth: Arc<dyn Fn(McpMarketplaceInstallView) + Send + Sync>,
    pub on_refresh_oauth: Arc<dyn Fn(String) + Send + Sync>,
    pub on_test_install: Arc<dyn Fn(String) + Send + Sync>,
    pub on_toggle_install: Arc<dyn Fn(String, bool) + Send + Sync>,
    pub on_uninstall: Arc<dyn Fn(String) + Send + Sync>,
    pub on_open_connector_wizard: Arc<dyn Fn(ExternalConnectorKind) + Send + Sync>,
}

pub fn layout_columns_for_width(width_px: f32) -> usize {
    if width_px >= 720.0 { 2 } else { 1 }
}

fn matches_marketplace_query<T: AsRef<str>>(needle: &str, fields: &[&str], tags: &[T]) -> bool {
    if needle.is_empty() {
        return true;
    }
    fields
        .iter()
        .any(|field| field.to_lowercase().contains(needle))
        || tags
            .iter()
            .any(|tag| tag.as_ref().to_lowercase().contains(needle))
}

pub fn filter_catalog_entries<'a>(
    entries: &'a [McpCatalogEntry],
    category: Option<McpMarketplaceCategory>,
    query: &str,
) -> Vec<&'a McpCatalogEntry> {
    let needle = query.trim().to_lowercase();
    entries
        .iter()
        .filter(|entry| {
            if let Some(cat) = category
                && entry.category != cat
            {
                return false;
            }
            matches_marketplace_query(
                &needle,
                &[
                    &entry.name,
                    &entry.title_ko,
                    &entry.summary_ko,
                    &entry.publisher,
                ],
                &entry.tags,
            )
        })
        .collect()
}

pub fn filter_builtin_connector_entries(
    category: Option<MarketplaceFilterCategory>,
    query: &str,
) -> Vec<&'static BuiltinConnectorCatalogEntry> {
    let needle = query.trim().to_lowercase();
    BUILTIN_CONNECTOR_CATALOG_ENTRIES
        .iter()
        .filter(|entry| {
            if let Some(cat) = category
                && entry.category != cat
            {
                return false;
            }
            matches_marketplace_query(
                &needle,
                &[
                    entry.id,
                    entry.title_ko,
                    entry.summary_ko,
                    entry.publisher,
                    entry.transport_label,
                ],
                entry.tags,
            )
        })
        .collect()
}

fn select_connector_status(
    connectors: &[ExternalConnectorStatus],
    kind: ExternalConnectorKind,
) -> Option<&ExternalConnectorStatus> {
    connectors
        .iter()
        .find(|c| c.kind == kind && c.state == ExternalConnectorState::Connected)
        .or_else(|| {
            connectors
                .iter()
                .find(|c| c.kind == kind && c.state != ExternalConnectorState::Disconnected)
        })
        .or_else(|| connectors.iter().find(|c| c.kind == kind))
}

pub fn trust_tier_badge(tier: McpMarketplaceTrustTier) -> (&'static str, StatusTone) {
    match tier {
        McpMarketplaceTrustTier::VerifiedOfficial => ("공식 검증", StatusTone::Done),
        McpMarketplaceTrustTier::VerifiedPartner => ("파트너 검증", StatusTone::Running),
        McpMarketplaceTrustTier::CommunityPinned => ("버전 고정", StatusTone::Idle),
    }
}

pub fn risk_tier_tone(risk: McpMarketplaceRiskTier) -> StatusTone {
    match risk {
        McpMarketplaceRiskTier::ReadOnly => StatusTone::Done,
        McpMarketplaceRiskTier::MutatingRequiresApproval => StatusTone::Needs,
    }
}

pub fn oauth_status_tone(status: McpOAuthAuthStatus) -> StatusTone {
    match status {
        McpOAuthAuthStatus::Connected => StatusTone::Done,
        McpOAuthAuthStatus::Expiring
        | McpOAuthAuthStatus::Expired
        | McpOAuthAuthStatus::NeedsReauth => StatusTone::Needs,
        McpOAuthAuthStatus::Unknown => StatusTone::Idle,
    }
}

struct CatalogCardProps {
    title_ko: String,
    transport_label: String,
    badge_icon: &'static str,
    badge_label: &'static str,
    badge_tone: StatusTone,
    summary_ko: String,
    risk_tier: McpMarketplaceRiskTier,
    host_compat: McpMarketplaceHostCompat,
    secret_badge: &'static str,
    publisher: String,
    cta_id: SharedString,
    cta_label: &'static str,
    cta_secondary: bool,
}

pub struct McpMarketplacePane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub catalog: Option<McpMarketplaceCatalogResponse>,
    pub installs: Vec<McpMarketplaceInstallView>,
    pub connectors: Vec<ExternalConnectorStatus>,
    pub loading: bool,
    pub installs_loaded: bool,
    pub connected: bool,
    pub read_only_connection: bool,
    pub is_remote_connection: bool,
    pub busy_install_id: Option<String>,
    pub error_message: Option<String>,
    pub warning_message: Option<String>,
    pub status_message: Option<String>,
    pub selected_category: Option<MarketplaceFilterCategory>,
    pub search_composer: ComposerBuffer,
    search_focused: bool,
    container_width_px: f32,
    cursor_blink: CursorBlink,
    search_bounds: Option<Bounds<Pixels>>,
    search_caret_x: Option<Pixels>,
    callbacks: McpMarketplaceCallbacks,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

pub fn mcp_actions_locked(connected: bool, read_only_connection: bool) -> bool {
    !connected || read_only_connection
}

pub fn mcp_local_owner_locked(
    connected: bool,
    read_only_connection: bool,
    is_remote_connection: bool,
) -> bool {
    mcp_actions_locked(connected, read_only_connection) || is_remote_connection
}

pub fn mcp_custom_add_locked(
    connected: bool,
    read_only_connection: bool,
    is_remote_connection: bool,
    loading: bool,
    installs_loaded: bool,
) -> bool {
    mcp_local_owner_locked(connected, read_only_connection, is_remote_connection)
        || loading
        || !installs_loaded
}

impl McpMarketplacePane {
    pub fn new(cx: &mut Context<Self>, callbacks: McpMarketplaceCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            catalog: None,
            installs: Vec::new(),
            connectors: Vec::new(),
            loading: false,
            installs_loaded: false,
            connected: true,
            read_only_connection: false,
            is_remote_connection: false,
            busy_install_id: None,
            error_message: None,
            warning_message: None,
            status_message: None,
            selected_category: None,
            search_composer: ComposerBuffer::new(),
            search_focused: false,
            container_width_px: 760.0,
            cursor_blink: CursorBlink::default(),
            search_bounds: None,
            search_caret_x: None,
            callbacks,
            layout_probe: None,
        }
    }

    pub fn actions_locked(&self) -> bool {
        mcp_actions_locked(self.connected, self.read_only_connection)
    }

    pub fn local_owner_locked(&self) -> bool {
        mcp_local_owner_locked(
            self.connected,
            self.read_only_connection,
            self.is_remote_connection,
        )
    }

    pub fn custom_add_locked(&self) -> bool {
        mcp_custom_add_locked(
            self.connected,
            self.read_only_connection,
            self.is_remote_connection,
            self.loading,
            self.installs_loaded,
        )
    }

    pub fn reset_for_connection(&mut self, is_remote: bool) {
        self.connected = true;
        self.read_only_connection = false;
        self.is_remote_connection = is_remote;
        self.loading = false;
        self.installs_loaded = false;
        self.busy_install_id = None;
        self.catalog = None;
        self.installs.clear();
        self.error_message = None;
        self.warning_message = None;
        self.status_message = None;
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_focused {
            return;
        }
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.search_composer.is_composing() {
                    return;
                }
                self.search_focused = false;
                self.search_composer.unmark_text();
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.search_composer.is_composing() {
                    return;
                }
                if self.search_composer.backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.search_composer.is_composing() {
                    return;
                }
                if self.search_composer.delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.search_composer.is_composing() {
                    return;
                }
                self.search_composer.move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.search_composer.is_composing() {
                    return;
                }
                self.search_composer.move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.search_composer.is_composing() {
                    return;
                }
                self.search_composer.move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.search_composer.is_composing() {
                    return;
                }
                self.search_composer.move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(
        &mut self,
        _: &McpMarketplaceSearchPaste,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search_focused {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single_line = text.replace(['\r', '\n'], " ");
            self.search_composer
                .replace_text_in_range(None, &single_line);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.search_focused {
            self.search_focused = false;
            cx.notify();
        }
    }

    fn render_installed_row(
        &self,
        install: &McpMarketplaceInstallView,
        catalog_entry: Option<&McpCatalogEntry>,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let install_id = install.install_id.clone();
        let test_id = install.install_id.clone();
        let toggle_id = install.install_id.clone();
        let remove_id = install.install_id.clone();
        let next_enabled = !install.enabled;
        let locked = self.actions_locked();
        let oauth_register_locked = self.local_owner_locked();
        let any_busy = self.busy_install_id.is_some();
        let row_disabled = any_busy || locked;
        let oauth_register_disabled = any_busy || oauth_register_locked;
        let on_test = self.callbacks.on_test_install.clone();
        let on_toggle = self.callbacks.on_toggle_install.clone();
        let on_uninstall = self.callbacks.on_uninstall.clone();
        let on_open_oauth = self.callbacks.on_open_oauth.clone();
        let on_refresh_oauth = self.callbacks.on_refresh_oauth.clone();
        let on_reconfigure = self.callbacks.on_open_install.clone();
        let entry_for_reconfigure = catalog_entry.cloned();
        let install_for_reconfigure = install.clone();
        let install_for_oauth = install.clone();
        let oauth_refresh_id = install.install_id.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let oauth_meta = install.oauth.as_ref();
        let supports_oauth = install.supports_oauth();
        let has_refresh_token = oauth_meta.is_some_and(|o| o.has_refresh_token);
        let oauth_btn_label = if oauth_meta.is_some() {
            "OAuth 재등록"
        } else {
            "OAuth 등록"
        };

        let health_pill = match install.last_test_ok {
            Some(true) => status_pill(
                palette,
                "●",
                format!("정상 · {}도구", install.last_tool_count.unwrap_or(0)),
                StatusTone::Done,
            ),
            Some(false) => status_pill(palette, "!", "연결 오류", StatusTone::Failed),
            None => status_pill(palette, "○", "미점검", StatusTone::Idle),
        };

        let mut row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("mcp-inst-left", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("mcp-inst-btns", b);
                                }
                            }
                        })
                    })
                    .child(
                        div()
                            .min_w(px(dim::legacy::D160))
                            .max_w_full()
                            .flex_1()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D120))
                                    .max_w_full()
                                    .truncate()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(install.title_ko.clone()),
                            )
                            .child(status_pill(
                                palette,
                                if install.enabled { "●" } else { "○" },
                                if install.enabled {
                                    "활성"
                                } else {
                                    "비활성"
                                },
                                if install.enabled {
                                    StatusTone::Done
                                } else {
                                    StatusTone::Idle
                                },
                            ))
                            .child(health_pill)
                            .when(install.is_custom(), |d| {
                                d.child(status_pill(palette, "◆", "직접 추가", StatusTone::Human))
                            })
                            .when_some(oauth_meta, |d, oauth| {
                                d.child(status_pill(
                                    palette,
                                    "●",
                                    oauth.auth_status.label_ko(),
                                    oauth_status_tone(oauth.auth_status),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-test-{install_id}")))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s3))
                                    .when(!row_disabled, |d| d.hover(|s| s.bg(rgb(palette.s1))))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if row_disabled {
                                        rgb(palette.fg4)
                                    } else {
                                        rgb(palette.fg2)
                                    })
                                    .when(!row_disabled, |d| d.cursor_pointer())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !row_disabled && this.busy_install_id.is_none() {
                                            this.busy_install_id = Some(test_id.clone());
                                            cx.notify();
                                            on_test(test_id.clone());
                                        }
                                    }))
                                    .child("연결 테스트"),
                            )
                            .when(supports_oauth && has_refresh_token, |d| {
                                let refresh_id = oauth_refresh_id.clone();
                                let on_refresh = on_refresh_oauth.clone();
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "mcp-oauth-refresh-{install_id}"
                                        )))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .when(!row_disabled, |el| {
                                            el.hover(|s| s.bg(rgb(palette.s1)))
                                        })
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if row_disabled {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg2)
                                        })
                                        .when(!row_disabled, |el| el.cursor_pointer())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !row_disabled && this.busy_install_id.is_none() {
                                                this.busy_install_id = Some(refresh_id.clone());
                                                cx.notify();
                                                on_refresh(refresh_id.clone());
                                            }
                                        }))
                                        .child("OAuth 갱신"),
                                )
                            })
                            .when(supports_oauth, |d| {
                                let inst = install_for_oauth.clone();
                                let on_oauth = on_open_oauth.clone();
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "mcp-oauth-register-{install_id}"
                                        )))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .when(!oauth_register_disabled, |el| {
                                            el.hover(|s| s.bg(rgb(palette.s1)))
                                        })
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if oauth_register_disabled {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg2)
                                        })
                                        .when(!oauth_register_disabled, |el| el.cursor_pointer())
                                        .on_click(move |_, _, _| {
                                            if !oauth_register_disabled {
                                                on_oauth(inst.clone());
                                            }
                                        })
                                        .child(oauth_btn_label),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-toggle-{install_id}")))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s3))
                                    .when(!row_disabled, |d| d.hover(|s| s.bg(rgb(palette.s1))))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if row_disabled {
                                        rgb(palette.fg4)
                                    } else {
                                        rgb(palette.fg2)
                                    })
                                    .when(!row_disabled, |d| d.cursor_pointer())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !row_disabled && this.busy_install_id.is_none() {
                                            this.busy_install_id = Some(toggle_id.clone());
                                            cx.notify();
                                            on_toggle(toggle_id.clone(), next_enabled);
                                        }
                                    }))
                                    .child(if install.enabled { "끄기" } else { "켜기" }),
                            )
                            .when_some(entry_for_reconfigure, |d, entry| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("mcp-edit-{install_id}")))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .when(!row_disabled, |el| {
                                            el.hover(|s| s.bg(rgb(palette.s1)))
                                        })
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if row_disabled {
                                            rgb(palette.fg4)
                                        } else {
                                            rgb(palette.fg2)
                                        })
                                        .when(!row_disabled, |el| el.cursor_pointer())
                                        .on_click(move |_, _, _| {
                                            if !row_disabled {
                                                on_reconfigure(
                                                    entry.clone(),
                                                    Some(install_for_reconfigure.clone()),
                                                );
                                            }
                                        })
                                        .child("설정"),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-remove-{install_id}")))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if row_disabled {
                                        rgb(palette.fg4)
                                    } else {
                                        danger_fg
                                    })
                                    .when(!row_disabled, |d| d.cursor_pointer())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !row_disabled && this.busy_install_id.is_none() {
                                            this.busy_install_id = Some(remove_id.clone());
                                            cx.notify();
                                            on_uninstall(remove_id.clone());
                                        }
                                    }))
                                    .child("제거"),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(install.pinned_version.clone())
                    .child("·")
                    .child(install.spec_without_secrets.command_preview()),
            );

        if let Some(err) = &install.last_test_error {
            row = row.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(err.clone()),
            );
        }
        row
    }

    fn render_catalog_card_shell(
        &self,
        card: CatalogCardProps,
        palette: &'static ThemePalette,
        on_click: impl Fn() + 'static,
    ) -> gpui::Div {
        let risk_tone = risk_tier_tone(card.risk_tier);
        let locked = self.actions_locked();
        let (cta_bg, cta_fg) = primary_action_style(palette, !locked);

        div()
            .relative()
            .p(px(space::S3_5U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .text_size(px(type_scale::legacy::T13))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(card.title_ko),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(space::S1_5U))
                                            .py(px(space::legacy::PX1))
                                            .rounded(px(radius::PILL))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.fg3))
                                            .child(card.transport_label),
                                    ),
                            )
                            .child(
                                status_pill(
                                    palette,
                                    card.badge_icon,
                                    card.badge_label,
                                    card.badge_tone,
                                )
                                .flex_shrink_0(),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .child(card.summary_ko),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(status_pill(
                                palette,
                                "•",
                                card.risk_tier.label_ko(),
                                risk_tone,
                            ))
                            .child(status_pill(
                                palette,
                                "•",
                                card.host_compat.label_ko(),
                                match card.host_compat {
                                    McpMarketplaceHostCompat::Both => StatusTone::Idle,
                                    McpMarketplaceHostCompat::LocalMac => StatusTone::Human,
                                    McpMarketplaceHostCompat::CloudVm => StatusTone::Sealed,
                                },
                            ))
                            .child(
                                div()
                                    .px(px(space::S1_5U))
                                    .py(px(space::legacy::PX1))
                                    .rounded(px(radius::PILL))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(card.secret_badge),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(card.publisher),
                    )
                    .child(
                        div()
                            .id(card.cta_id)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(if card.cta_secondary {
                                rgb(palette.s2)
                            } else {
                                cta_bg
                            })
                            .border_1()
                            .border_color(if card.cta_secondary {
                                rgba(palette.line2)
                            } else {
                                cta_bg
                            })
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if locked {
                                rgb(palette.fg4)
                            } else if card.cta_secondary {
                                rgb(palette.fg)
                            } else {
                                cta_fg
                            })
                            .when(!locked, |d| d.cursor_pointer())
                            .on_click(move |_, _, _| {
                                if !locked {
                                    on_click();
                                }
                            })
                            .child(card.cta_label),
                    ),
            )
    }

    fn render_catalog_card(
        &self,
        entry: &McpCatalogEntry,
        installed: Option<&McpMarketplaceInstallView>,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (trust_label, trust_tone) = trust_tier_badge(entry.trust_tier);
        let entry_for_click = entry.clone();
        let installed_for_click = installed.cloned();
        let on_open_install = self.callbacks.on_open_install.clone();
        let secret_badge = if entry.required_secrets.is_empty() {
            "키 불필요"
        } else {
            "자격 증명 필요"
        };

        self.render_catalog_card_shell(
            CatalogCardProps {
                title_ko: entry.title_ko.clone(),
                transport_label: entry.transport.pill_label().to_string(),
                badge_icon: "✓",
                badge_label: trust_label,
                badge_tone: trust_tone,
                summary_ko: entry.summary_ko.clone(),
                risk_tier: entry.risk_tier,
                host_compat: entry.host_compat,
                secret_badge,
                publisher: entry.publisher.clone(),
                cta_id: SharedString::from(format!("mcp-open-{}", entry.id)),
                cta_label: if installed.is_some() {
                    "설치됨 · 설정"
                } else {
                    "미리보기 · 설치"
                },
                cta_secondary: installed.is_some(),
            },
            palette,
            move || {
                on_open_install(entry_for_click.clone(), installed_for_click.clone());
            },
        )
    }

    fn render_builtin_connector_card(
        &self,
        entry: &BuiltinConnectorCatalogEntry,
        status: Option<&ExternalConnectorStatus>,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let is_connected = status.is_some_and(|s| s.state == ExternalConnectorState::Connected);
        let (badge_icon, badge_label, badge_tone) = match status {
            Some(s) if s.state != ExternalConnectorState::Disconnected => {
                let (label, tone) = crate::connections_pane::connector_state_badge(s.state);
                ("●", label, tone)
            }
            _ => ("✓", "공식 내장", StatusTone::Done),
        };
        let kind = entry.kind;
        let on_open_connector = self.callbacks.on_open_connector_wizard.clone();

        self.render_catalog_card_shell(
            CatalogCardProps {
                title_ko: entry.title_ko.to_string(),
                transport_label: entry.transport_label.to_string(),
                badge_icon,
                badge_label,
                badge_tone,
                summary_ko: entry.summary_ko.to_string(),
                risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
                host_compat: McpMarketplaceHostCompat::Both,
                secret_badge: "자격 증명 필요",
                publisher: entry.publisher.to_string(),
                cta_id: SharedString::from(format!("mcp-connector-open-{}", entry.id)),
                cta_label: if is_connected {
                    "연결됨 · 관리"
                } else {
                    "연결하기"
                },
                cta_secondary: is_connected,
            },
            palette,
            move || {
                on_open_connector(kind);
            },
        )
    }
}

impl Focusable for McpMarketplacePane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for McpMarketplacePane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.search_composer
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.search_composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.search_composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.search_composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_composer
            .replace_text_in_range(range_utf16, text);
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
        self.search_composer.replace_and_mark_text_in_range(
            range_utf16,
            new_text,
            new_selected_range,
        );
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
        let base = self.search_bounds.unwrap_or(element_bounds);
        let x = self
            .search_caret_x
            .unwrap_or_else(|| base.left() + px(space::S2_5U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S2U)),
            size(px(space::S3U), px(space::legacy::PX18)),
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

struct MarketplaceWidthProbe {
    pane: Entity<McpMarketplacePane>,
}

impl IntoElement for MarketplaceWidthProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for MarketplaceWidthProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        style.size.height = px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let width_px = f32::from(bounds.size.width);
        if width_px > 10.0 {
            let changed = (self.pane.read(cx).container_width_px - width_px).abs() > 1.0;
            if changed {
                let pane = self.pane.clone();
                pane.update(cx, |p, _| {
                    p.container_width_px = width_px;
                });
                cx.defer(move |cx| {
                    pane.update(cx, |_, cx| cx.notify());
                });
            }
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

struct MarketplaceSearchHook {
    pane: Entity<McpMarketplacePane>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
}

impl IntoElement for MarketplaceSearchHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for MarketplaceSearchHook {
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
        style.size.height = px(space::legacy::PX34).into();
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
        let single_line = self.text.replace('\n', " ");
        let display: SharedString = if single_line.is_empty() {
            MARKETPLACE_SEARCH_PLACEHOLDER_KO.into()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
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
                        thickness: px(border::THICK),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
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
        let caret_x = bounds.left() + px(space::S2_5U) + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |p, _| {
            p.search_bounds = Some(bounds);
            p.search_caret_x = Some(caret_x);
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
            let focus_handle = self.pane.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(
                bounds.left() + px(space::S2_5U),
                bounds.top() + px(space::S2U),
            );
            let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
            if self.is_active && self.focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        gpui::point(cx_pos, origin.y),
                        size(px(space::S0_5U), px(space::S4U)),
                    ),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

impl Render for McpMarketplacePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window) && self.search_focused;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && window.is_window_active(),
            cx,
        );
        let on_refresh = self.callbacks.on_refresh.clone();
        let on_open_custom = self.callbacks.on_open_custom_install.clone();
        let custom_locked = self.custom_add_locked();
        let (custom_bg, custom_fg) = primary_action_style(palette, !custom_locked);
        let cols = layout_columns_for_width(self.container_width_px);

        let all_entries: &[McpCatalogEntry] = self
            .catalog
            .as_ref()
            .map(|c| c.entries.as_slice())
            .unwrap_or(&[]);
        let query = self.search_composer.text();
        let filtered_mcp = match self.selected_category {
            Some(MarketplaceFilterCategory::Social) => Vec::new(),
            Some(MarketplaceFilterCategory::Mcp(cat)) => {
                filter_catalog_entries(all_entries, Some(cat), query)
            }
            None => filter_catalog_entries(all_entries, None, query),
        };
        let filtered_builtin = filter_builtin_connector_entries(self.selected_category, query);

        let category_chip = |id: ElementId,
                             label: &'static str,
                             target: Option<MarketplaceFilterCategory>,
                             active: bool| {
            div()
                .id(id)
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::PILL))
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
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_category = target;
                    cx.notify();
                }))
                .child(label)
        };

        let mut category_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(category_chip(
                ElementId::from("mcp-cat-all"),
                "전체",
                None,
                self.selected_category.is_none(),
            ));

        for (idx, cat) in McpMarketplaceCategory::ALL.iter().enumerate() {
            let filter_cat = MarketplaceFilterCategory::Mcp(*cat);
            category_row = category_row.child(category_chip(
                ("mcp-cat", idx).into(),
                cat.label_ko(),
                Some(filter_cat),
                self.selected_category == Some(filter_cat),
            ));
            if *cat == McpMarketplaceCategory::CollabMessenger {
                category_row = category_row.child(category_chip(
                    ElementId::from("mcp-cat-social"),
                    "소셜",
                    Some(MarketplaceFilterCategory::Social),
                    self.selected_category == Some(MarketplaceFilterCategory::Social),
                ));
            }
        }

        let mut card = div()
            .id("mcp-marketplace-pane")
            .relative()
            .key_context("McpMarketplacePane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D760))
            .flex_shrink_0()
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top_0()
                    .child(MarketplaceWidthProbe { pane: cx.entity() }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D180))
                            .max_w_full()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(MARKETPLACE_HEADING_KO),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .child(MARKETPLACE_SUBTITLE_KO),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("mcp-marketplace-add-custom")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::MD))
                                    .bg(custom_bg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(custom_fg)
                                    .when(!custom_locked, |d| d.cursor_pointer())
                                    .on_click(move |_, _, _| {
                                        if !custom_locked {
                                            on_open_custom();
                                        }
                                    })
                                    .child("직접 추가"),
                            )
                            .child(
                                div()
                                    .id("mcp-marketplace-refresh")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .when(self.connected && !self.loading, |d| {
                                        d.hover(|s| s.bg(rgb(palette.s3)))
                                    })
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if self.connected && !self.loading {
                                        rgb(palette.fg2)
                                    } else {
                                        rgb(palette.fg4)
                                    })
                                    .when(self.connected && !self.loading, |d| d.cursor_pointer())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.connected || this.loading {
                                            return;
                                        }
                                        this.loading = true;
                                        cx.notify();
                                        on_refresh();
                                    }))
                                    .child(if self.loading {
                                        "불러오는 중…"
                                    } else {
                                        "새로고침"
                                    }),
                            ),
                    ),
            );

        if self.is_remote_connection {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.needs_rim_border())
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .child("원격(SSH) 연결에서는 직접 추가와 OAuth 등록을 사용할 수 없습니다. 로컬 데스크톱에서 실행해 주세요."),
            );
        }

        if let Some(warn) = &self.warning_message {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.needs_rim_border())
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .child(warn.clone()),
            );
        }

        if let Some(err) = &self.error_message {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(palette.danger_bg())
                    .border_1()
                    .border_color(palette.danger_border())
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.failed))
                    .child(err.clone()),
            );
        }

        if let Some(status) = &self.status_message {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .child(status.clone()),
            );
        }

        if !self.installs.is_empty() {
            let mut installed_col = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg2))
                        .child(format!("설치된 MCP 서버 ({})", self.installs.len())),
                );
            for install in &self.installs {
                let cat_entry = all_entries.iter().find(|e| e.id == install.catalog_id);
                installed_col =
                    installed_col.child(self.render_installed_row(install, cat_entry, palette, cx));
            }
            card = card.child(installed_col);
        }

        card = card
            .child(
                div()
                    .id("mcp-search-box")
                    .w_full()
                    .flex_shrink_0()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(if self.search_focused {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.search_focused = true;
                            CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                            this.focus_handle.focus(window);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(MarketplaceSearchHook {
                        pane: cx.entity(),
                        palette,
                        text: self.search_composer.text().to_string(),
                        selected: self.search_composer.selected_range(),
                        marked: self.search_composer.marked_range(),
                        is_active: self.search_focused,
                        focused: caret_visible,
                    }),
            )
            .child(category_row);

        let mut rendered_cards: Vec<gpui::Div> =
            Vec::with_capacity(filtered_mcp.len() + filtered_builtin.len());
        for entry in filtered_mcp {
            let installed = self.installs.iter().find(|i| i.catalog_id == entry.id);
            rendered_cards.push(self.render_catalog_card(entry, installed, palette));
        }
        for connector in filtered_builtin {
            let status = select_connector_status(&self.connectors, connector.kind);
            rendered_cards.push(self.render_builtin_connector_card(connector, status, palette));
        }

        if rendered_cards.is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S4U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(if all_entries.is_empty() && query.trim().is_empty() {
                        "카탈로그를 불러오려면 새로고침을 눌러 주세요."
                    } else {
                        "검색 조건에 맞는 항목이 없습니다."
                    }),
            );
        } else if cols >= 2 {
            let mut grid = render_fixed_column_md();
            let mut iter = rendered_cards.into_iter();
            while let Some(left) = iter.next() {
                let mut row = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .gap(px(space::S2_5U))
                    .child(left.flex_1().min_w_0());
                if let Some(right) = iter.next() {
                    row = row.child(right.flex_1().min_w_0());
                } else {
                    row = row.child(div().flex_1().min_w_0());
                }
                grid = grid.child(row);
            }
            card = card.child(grid);
        } else {
            let mut list = render_fixed_column_md();
            for item in rendered_cards {
                list = list.child(item.w_full().flex_shrink_0());
            }
            card = card.child(list);
        }

        card
    }
}

#[cfg(test)]
mod tests {
    use desk_protocol::McpMarketplaceTransport;

    use super::*;

    fn sample_entry(
        id: &str,
        title_ko: &str,
        category: McpMarketplaceCategory,
        tags: Vec<&str>,
    ) -> McpCatalogEntry {
        McpCatalogEntry {
            id: id.to_string(),
            name: id.to_string(),
            title_ko: title_ko.to_string(),
            summary_ko: format!("{title_ko} 연동"),
            publisher: "Official".to_string(),
            trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
            category,
            transport: McpMarketplaceTransport::Stdio,
            host_compat: McpMarketplaceHostCompat::Both,
            risk_tier: McpMarketplaceRiskTier::ReadOnly,
            default_action_classes: vec!["read_remote_verified".to_string()],
            pinned_package: None,
            command_template: None,
            url_template: None,
            required_secrets: Vec::new(),
            config_fields: Vec::new(),
            expected_tools_preview: Vec::new(),
            tags: tags.into_iter().map(str::to_string).collect(),
        }
    }

    #[test]
    fn filter_entries_by_category_and_search_query() {
        let entries = vec![
            sample_entry(
                "github",
                "GitHub",
                McpMarketplaceCategory::DevCode,
                vec!["git", "pr"],
            ),
            sample_entry(
                "postgres",
                "PostgreSQL",
                McpMarketplaceCategory::DataDb,
                vec!["sql"],
            ),
            sample_entry(
                "playwright",
                "Playwright",
                McpMarketplaceCategory::BrowserQa,
                vec!["e2e"],
            ),
        ];

        assert_eq!(filter_catalog_entries(&entries, None, "").len(), 3);
        let dev = filter_catalog_entries(&entries, Some(McpMarketplaceCategory::DevCode), "");
        assert_eq!(dev.len(), 1);
        assert_eq!(dev[0].id, "github");

        let by_tag = filter_catalog_entries(&entries, None, "SQL");
        assert_eq!(by_tag.len(), 1);
        assert_eq!(by_tag[0].id, "postgres");
    }

    #[test]
    fn filter_builtin_connector_entries_by_category_and_query() {
        let all = filter_builtin_connector_entries(None, "");
        assert_eq!(all.len(), 6);
        assert!(all.iter().all(|e| e.kind != ExternalConnectorKind::Slack));

        let collab = filter_builtin_connector_entries(
            Some(MarketplaceFilterCategory::Mcp(
                McpMarketplaceCategory::CollabMessenger,
            )),
            "",
        );
        let collab_ids: Vec<&str> = collab.iter().map(|e| e.id).collect();
        assert_eq!(collab_ids, vec!["gmail", "telegram", "discord"]);

        let social = filter_builtin_connector_entries(Some(MarketplaceFilterCategory::Social), "");
        let social_ids: Vec<&str> = social.iter().map(|e| e.id).collect();
        assert_eq!(social_ids, vec!["x", "threads", "linkedin"]);

        assert!(
            filter_builtin_connector_entries(
                Some(MarketplaceFilterCategory::Mcp(
                    McpMarketplaceCategory::DevCode
                )),
                ""
            )
            .is_empty()
        );

        let cases = [
            ("지메일", "gmail"),
            ("텔레그램", "telegram"),
            ("디스코드", "discord"),
            ("스레드", "threads"),
            ("twitter", "x"),
            ("링크드인", "linkedin"),
        ];
        for (query, expected_id) in cases {
            let found = filter_builtin_connector_entries(None, query);
            assert_eq!(
                found.len(),
                1,
                "query `{query}` should match exactly one entry"
            );
            assert_eq!(found[0].id, expected_id);
        }

        let x_in_social =
            filter_builtin_connector_entries(Some(MarketplaceFilterCategory::Social), "twitter");
        assert_eq!(x_in_social.len(), 1);
        assert_eq!(x_in_social[0].id, "x");

        let gmail_in_collab = filter_builtin_connector_entries(
            Some(MarketplaceFilterCategory::Mcp(
                McpMarketplaceCategory::CollabMessenger,
            )),
            "지메일",
        );
        assert_eq!(gmail_in_collab.len(), 1);
        assert_eq!(gmail_in_collab[0].id, "gmail");
    }

    #[test]
    fn layout_columns_collapses_below_720px() {
        assert_eq!(layout_columns_for_width(960.0), 2);
        assert_eq!(layout_columns_for_width(720.0), 2);
        assert_eq!(layout_columns_for_width(719.0), 1);
        assert_eq!(layout_columns_for_width(480.0), 1);
    }

    #[test]
    fn oauth_status_tone_maps_statuses_consistently() {
        assert_eq!(
            oauth_status_tone(McpOAuthAuthStatus::Connected),
            StatusTone::Done
        );
        assert_eq!(
            oauth_status_tone(McpOAuthAuthStatus::Expiring),
            StatusTone::Needs
        );
        assert_eq!(
            oauth_status_tone(McpOAuthAuthStatus::Expired),
            StatusTone::Needs
        );
        assert_eq!(
            oauth_status_tone(McpOAuthAuthStatus::NeedsReauth),
            StatusTone::Needs
        );
        assert_eq!(
            oauth_status_tone(McpOAuthAuthStatus::Unknown),
            StatusTone::Idle
        );
    }

    #[test]
    fn remote_and_loading_guards_lock_only_local_owner_and_custom_add() {
        assert_eq!(
            (
                mcp_actions_locked(true, false),
                mcp_local_owner_locked(true, false, false),
                mcp_custom_add_locked(true, false, false, false, false),
            ),
            (false, false, true)
        );
        assert_eq!(
            (
                mcp_actions_locked(true, false),
                mcp_local_owner_locked(true, false, false),
                mcp_custom_add_locked(true, false, false, false, true),
            ),
            (false, false, false)
        );
        assert_eq!(
            (
                mcp_actions_locked(true, false),
                mcp_local_owner_locked(true, false, false),
                mcp_custom_add_locked(true, false, false, true, true),
            ),
            (false, false, true)
        );
        assert_eq!(
            (
                mcp_actions_locked(true, false),
                mcp_local_owner_locked(true, false, true),
                mcp_custom_add_locked(true, false, true, false, true),
            ),
            (false, true, true)
        );
        assert_eq!(
            (
                mcp_actions_locked(true, true),
                mcp_local_owner_locked(true, true, true),
                mcp_custom_add_locked(true, true, true, false, true),
            ),
            (true, true, true)
        );
        assert_eq!(
            (
                mcp_actions_locked(false, false),
                mcp_local_owner_locked(false, false, false),
                mcp_custom_add_locked(false, false, false, false, true),
            ),
            (true, true, true)
        );
    }
}
