use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    McpCatalogEntry, McpMarketplaceCatalogResponse, McpMarketplaceCategory,
    McpMarketplaceHostCompat, McpMarketplaceInstallView, McpMarketplaceRiskTier,
    McpMarketplaceTrustTier,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius,
    status_pill, top_highlight_hairline,
};

actions!(desk_mcp_marketplace, [McpMarketplaceSearchPaste]);

#[derive(Clone)]
pub struct McpMarketplaceCallbacks {
    pub on_refresh: Arc<dyn Fn() + Send + Sync>,
    pub on_open_install:
        Arc<dyn Fn(McpCatalogEntry, Option<McpMarketplaceInstallView>) + Send + Sync>,
    pub on_test_install: Arc<dyn Fn(String) + Send + Sync>,
    pub on_toggle_install: Arc<dyn Fn(String, bool) + Send + Sync>,
    pub on_uninstall: Arc<dyn Fn(String) + Send + Sync>,
}

pub fn layout_columns_for_width(width_px: f32) -> usize {
    if width_px >= 720.0 { 2 } else { 1 }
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
            if needle.is_empty() {
                return true;
            }
            entry.name.to_lowercase().contains(&needle)
                || entry.title_ko.to_lowercase().contains(&needle)
                || entry.summary_ko.to_lowercase().contains(&needle)
                || entry.publisher.to_lowercase().contains(&needle)
                || entry
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&needle))
        })
        .collect()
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

pub struct McpMarketplacePane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub catalog: Option<McpMarketplaceCatalogResponse>,
    pub installs: Vec<McpMarketplaceInstallView>,
    pub loading: bool,
    pub busy_install_id: Option<String>,
    pub error_message: Option<String>,
    pub status_message: Option<String>,
    pub selected_category: Option<McpMarketplaceCategory>,
    pub search_composer: ComposerBuffer,
    search_focused: bool,
    container_width_px: f32,
    cursor_blink: CursorBlink,
    search_bounds: Option<Bounds<Pixels>>,
    search_caret_x: Option<Pixels>,
    callbacks: McpMarketplaceCallbacks,
}

impl McpMarketplacePane {
    pub fn new(cx: &mut Context<Self>, callbacks: McpMarketplaceCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            catalog: None,
            installs: Vec::new(),
            loading: false,
            busy_install_id: None,
            error_message: None,
            status_message: None,
            selected_category: None,
            search_composer: ComposerBuffer::new(),
            search_focused: false,
            container_width_px: 760.0,
            cursor_blink: CursorBlink::default(),
            search_bounds: None,
            search_caret_x: None,
            callbacks,
        }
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
    ) -> gpui::Div {
        let install_id = install.install_id.clone();
        let test_id = install.install_id.clone();
        let toggle_id = install.install_id.clone();
        let remove_id = install.install_id.clone();
        let next_enabled = !install.enabled;
        let busy = self.busy_install_id.as_deref() == Some(install.install_id.as_str());
        let on_test = self.callbacks.on_test_install.clone();
        let on_toggle = self.callbacks.on_toggle_install.clone();
        let on_uninstall = self.callbacks.on_uninstall.clone();
        let on_reconfigure = self.callbacks.on_open_install.clone();
        let entry_for_reconfigure = catalog_entry.cloned();
        let install_for_reconfigure = install.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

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
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(install.title_ko.clone()),
                            )
                            .child(status_pill(
                                palette,
                                if install.enabled { "●" } else { "○" },
                                if install.enabled { "활성" } else { "비활성" },
                                if install.enabled {
                                    StatusTone::Done
                                } else {
                                    StatusTone::Idle
                                },
                            ))
                            .child(health_pill),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-test-{install_id}")))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s3))
                                    .hover(|s| s.bg(rgb(palette.s1)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !busy {
                                            on_test(test_id.clone());
                                        }
                                    })
                                    .child("연결 테스트"),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-toggle-{install_id}")))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s3))
                                    .hover(|s| s.bg(rgb(palette.s1)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !busy {
                                            on_toggle(toggle_id.clone(), next_enabled);
                                        }
                                    })
                                    .child(if install.enabled { "끄기" } else { "켜기" }),
                            )
                            .when_some(entry_for_reconfigure, |d, entry| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("mcp-edit-{install_id}")))
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .hover(|s| s.bg(rgb(palette.s1)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            on_reconfigure(
                                                entry.clone(),
                                                Some(install_for_reconfigure.clone()),
                                            );
                                        })
                                        .child("설정"),
                                )
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-remove-{install_id}")))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(radius::SM))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(danger_fg)
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        if !busy {
                                            on_uninstall(remove_id.clone());
                                        }
                                    })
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
                    .gap(px(8.0))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(10.5))
                    .text_color(rgb(palette.fg3))
                    .child(install.pinned_version.clone())
                    .child("·")
                    .child(install.spec_without_secrets.command_preview()),
            );

        if let Some(err) = &install.last_test_error {
            row = row.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(palette.failed))
                    .child(err.clone()),
            );
        }
        row
    }

    fn render_catalog_card(
        &self,
        entry: &McpCatalogEntry,
        installed: Option<&McpMarketplaceInstallView>,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (trust_label, trust_tone) = trust_tier_badge(entry.trust_tier);
        let risk_tone = risk_tier_tone(entry.risk_tier);
        let entry_for_click = entry.clone();
        let installed_for_click = installed.cloned();
        let on_open_install = self.callbacks.on_open_install.clone();
        let (cta_bg, cta_fg) = primary_action_style(palette, true);
        let secret_badge = if entry.required_secrets.is_empty() {
            "키 불필요"
        } else {
            "자격 증명 필요"
        };

        div()
            .relative()
            .flex_1()
            .min_w(px(280.0))
            .p(px(14.0))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(10.0))
            .child(top_highlight_hairline(palette, false))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(entry.title_ko.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(radius::PILL))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_size(px(10.0))
                                            .text_color(rgb(palette.fg3))
                                            .child(entry.transport.pill_label()),
                                    ),
                            )
                            .child(status_pill(palette, "✓", trust_label, trust_tone)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(palette.fg2))
                            .child(entry.summary_ko.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_pill(
                                palette,
                                "•",
                                entry.risk_tier.label_ko(),
                                risk_tone,
                            ))
                            .child(status_pill(
                                palette,
                                "•",
                                entry.host_compat.label_ko(),
                                match entry.host_compat {
                                    McpMarketplaceHostCompat::Both => StatusTone::Idle,
                                    McpMarketplaceHostCompat::LocalMac => StatusTone::Human,
                                    McpMarketplaceHostCompat::CloudVm => StatusTone::Sealed,
                                },
                            ))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(radius::PILL))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(10.0))
                                    .text_color(rgb(palette.fg3))
                                    .child(secret_badge),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(palette.fg3))
                            .child(entry.publisher.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-open-{}", entry.id)))
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(radius::MD))
                            .bg(if installed.is_some() {
                                rgb(palette.s2)
                            } else {
                                cta_bg
                            })
                            .border_1()
                            .border_color(if installed.is_some() {
                                rgba(palette.line2)
                            } else {
                                cta_bg
                            })
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if installed.is_some() {
                                rgb(palette.fg)
                            } else {
                                cta_fg
                            })
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_open_install(
                                    entry_for_click.clone(),
                                    installed_for_click.clone(),
                                );
                            })
                            .child(if installed.is_some() {
                                "설치됨 · 설정"
                            } else {
                                "미리보기 · 설치"
                            }),
                    ),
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
        let x = self.search_caret_x.unwrap_or_else(|| base.left() + px(10.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(8.0)),
            size(px(12.0), px(18.0)),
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
            self.pane.update(cx, |p, _| {
                p.container_width_px = width_px;
            });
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
        style.size.height = px(34.0).into();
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
            "MCP 이름·도구·제공사 검색".into()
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
                        thickness: px(2.0),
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
            .shape_line(display, px(12.5), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(10.0) + shaped.x_for_index(cursor_utf8);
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
            let origin = gpui::point(bounds.left() + px(10.0), bounds.top() + px(8.0));
            let _ = line.paint(origin, px(18.0), window, cx);
            if self.is_active && self.focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(16.0))),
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
        let cols = layout_columns_for_width(self.container_width_px);

        let all_entries: &[McpCatalogEntry] = self
            .catalog
            .as_ref()
            .map(|c| c.entries.as_slice())
            .unwrap_or(&[]);
        let filtered =
            filter_catalog_entries(all_entries, self.selected_category, self.search_composer.text());

        let mut category_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
            div()
                .id("mcp-cat-all")
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(radius::PILL))
                .bg(if self.selected_category.is_none() {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .border_1()
                .border_color(if self.selected_category.is_none() {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if self.selected_category.is_none() {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.selected_category = None;
                    cx.notify();
                }))
                .child("전체"),
        );

        for (idx, cat) in McpMarketplaceCategory::ALL.iter().enumerate() {
            let active = self.selected_category == Some(*cat);
            let chosen = *cat;
            category_row = category_row.child(
                div()
                    .id(("mcp-cat", idx))
                    .px(px(10.0))
                    .py(px(4.0))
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
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_category = Some(chosen);
                        cx.notify();
                    }))
                    .child(cat.label_ko()),
            );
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
            .max_w(px(760.0))
            .flex_shrink_0()
            .p(px(16.0))
            .rounded(px(radius::XL))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(top_highlight_hairline(palette, false))
            .child(MarketplaceWidthProbe { pane: cx.entity() })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("MCP 마켓플레이스"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg3))
                                    .child("검증된 공식 MCP 도구만 버전 고정과 암호화 키 저장으로 연결합니다."),
                            ),
                    )
                    .child(
                        div()
                            .id("mcp-marketplace-refresh")
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_refresh();
                            })
                            .child(if self.loading {
                                "불러오는 중…"
                            } else {
                                "새로고침"
                            }),
                    ),
            );

        if let Some(err) = &self.error_message {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(radius::MD))
                    .bg(palette.danger_bg())
                    .border_1()
                    .border_color(palette.danger_border())
                    .text_size(px(11.5))
                    .text_color(rgb(palette.failed))
                    .child(err.clone()),
            );
        }

        if let Some(status) = &self.status_message {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(11.5))
                    .text_color(rgb(palette.fg2))
                    .child(status.clone()),
            );
        }

        if !self.installs.is_empty() {
            let mut installed_col = div().flex().flex_col().gap(px(8.0)).child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg2))
                    .child(format!("설치된 MCP 서버 ({})", self.installs.len())),
            );
            for install in &self.installs {
                let cat_entry = all_entries.iter().find(|e| e.id == install.catalog_id);
                installed_col =
                    installed_col.child(self.render_installed_row(install, cat_entry, palette));
            }
            card = card.child(installed_col);
        }

        card = card
            .child(
                div()
                    .id("mcp-search-box")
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

        if filtered.is_empty() {
            card = card.child(
                div()
                    .p(px(16.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(12.0))
                    .text_color(rgb(palette.fg3))
                    .child(if all_entries.is_empty() {
                        "카탈로그를 불러오려면 새로고침을 눌러 주세요."
                    } else {
                        "검색 조건에 맞는 MCP 서버가 없습니다."
                    }),
            );
        } else if cols >= 2 {
            let mut grid = div().w_full().flex_shrink_0().flex().flex_col().gap(px(10.0));
            for pair in filtered.chunks(2) {
                let mut row = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .gap(px(10.0));
                for entry in pair {
                    let installed = self.installs.iter().find(|i| i.catalog_id == entry.id);
                    row = row.child(self.render_catalog_card(entry, installed, palette));
                }
                if pair.len() == 1 {
                    row = row.child(div().flex_1());
                }
                grid = grid.child(row);
            }
            card = card.child(grid);
        } else {
            let mut list = div().w_full().flex_shrink_0().flex().flex_col().gap(px(10.0));
            for entry in filtered {
                let installed = self.installs.iter().find(|i| i.catalog_id == entry.id);
                list = list.child(self.render_catalog_card(entry, installed, palette));
            }
            card = card.child(list);
        }

        card
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use desk_protocol::{McpMarketplaceTransport, McpServerSpec};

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
    fn layout_columns_collapses_below_720px() {
        assert_eq!(layout_columns_for_width(960.0), 2);
        assert_eq!(layout_columns_for_width(720.0), 2);
        assert_eq!(layout_columns_for_width(719.0), 1);
        assert_eq!(layout_columns_for_width(480.0), 1);
    }

    #[test]
    fn marketplace_copy_excludes_forbidden_adr0005_tokens() {
        let forbidden = ["비상정지", "L0", "L1", "L2", "L3", "Arbiter", "Class B"];
        let mut samples = vec![
            McpMarketplaceRiskTier::ReadOnly.label_ko().to_string(),
            McpMarketplaceRiskTier::MutatingRequiresApproval
                .label_ko()
                .to_string(),
            McpMarketplaceHostCompat::LocalMac.label_ko().to_string(),
            McpMarketplaceHostCompat::CloudVm.label_ko().to_string(),
            trust_tier_badge(McpMarketplaceTrustTier::VerifiedOfficial)
                .0
                .to_string(),
        ];
        for cat in McpMarketplaceCategory::ALL {
            samples.push(cat.label_ko().to_string());
        }
        let spec = McpServerSpec::Stdio {
            command: "npx".to_string(),
            args: vec!["-y".to_string(), "@pkg/test@1.0.0".to_string()],
            env: Some(BTreeMap::new()),
            cwd: None,
            enabled: None,
        };
        samples.push(spec.command_preview());

        for sample in samples {
            for token in forbidden {
                assert!(
                    !sample.contains(token),
                    "forbidden token {token} found in {sample}"
                );
            }
        }
    }
}
