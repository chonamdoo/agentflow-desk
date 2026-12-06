use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    CreateProviderAccountRequest, HostDeploymentKind, ProviderAccountAuthMode, ProviderRegistry,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::provider_accounts_view::{ACCOUNT_ENDPOINT_PROVIDER_KINDS, display_provider_name};
use crate::theme::{ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius};

actions!(desk_add_account, [AddAccountPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddAccountField {
    #[default]
    Label,
    ApiKey,
    Endpoint,
}

#[derive(Debug, Clone)]
pub struct AddAccountModalState {
    pub registry: ProviderRegistry,
    pub provider_idx: usize,
    pub host_kind: HostDeploymentKind,
    pub auth_mode: ProviderAccountAuthMode,
    pub label_composer: ComposerBuffer,
    pub api_key_composer: ComposerBuffer,
    pub endpoint_composer: ComposerBuffer,
    pub active_field: AddAccountField,
    pub submitting: bool,
    pub error_message: Option<String>,
}

impl Default for AddAccountModalState {
    fn default() -> Self {
        Self {
            registry: ProviderRegistry::default(),
            provider_idx: 0,
            host_kind: HostDeploymentKind::LocalOther,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            label_composer: ComposerBuffer::default(),
            api_key_composer: ComposerBuffer::default(),
            endpoint_composer: ComposerBuffer::default(),
            active_field: AddAccountField::Label,
            submitting: false,
            error_message: None,
        }
    }
}

impl AddAccountModalState {
    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
        let count = self.available_provider_kinds().len();
        if count == 0 {
            self.provider_idx = 0;
        } else {
            self.provider_idx %= count;
        }
    }

    pub fn available_provider_kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self
            .registry
            .ids()
            .into_iter()
            .map(ToString::to_string)
            .collect();
        for kind in ACCOUNT_ENDPOINT_PROVIDER_KINDS {
            if !kinds
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(kind))
            {
                kinds.push(kind.to_string());
            }
        }
        kinds
    }

    pub fn reset(&mut self, host_kind: HostDeploymentKind) {
        self.provider_idx = 0;
        self.host_kind = host_kind;
        self.sync_auth_mode_for_selected_provider();
        self.label_composer.clear();
        self.api_key_composer.clear();
        self.endpoint_composer.clear();
        self.active_field = AddAccountField::Label;
        self.submitting = false;
        self.error_message = None;
    }

    fn sync_auth_mode_for_selected_provider(&mut self) {
        if self.is_local_http() {
            self.auth_mode = ProviderAccountAuthMode::LocalNone;
        } else if self.provider_kind() == "openai_compat"
            || self.host_kind == HostDeploymentKind::CloudVm
        {
            self.auth_mode = ProviderAccountAuthMode::ApiKey;
        } else {
            self.auth_mode = ProviderAccountAuthMode::SubscriptionCli;
        }
    }

    pub fn provider_kind(&self) -> String {
        let kinds = self.available_provider_kinds();
        kinds
            .get(self.provider_idx % kinds.len())
            .cloned()
            .unwrap_or_default()
    }

    pub fn is_local_http(&self) -> bool {
        matches!(self.provider_kind().as_str(), "ollama" | "lmstudio")
    }

    pub fn needs_endpoint(&self) -> bool {
        self.is_local_http() || self.provider_kind() == "openai_compat"
    }

    pub fn cycle_provider(&mut self) {
        let kinds = self.available_provider_kinds();
        self.provider_idx = (self.provider_idx + 1) % kinds.len();
        if self.is_local_http() {
            self.auth_mode = ProviderAccountAuthMode::LocalNone;
        } else if self.provider_kind() == "openai_compat" {
            self.auth_mode = ProviderAccountAuthMode::ApiKey;
        } else if self.auth_mode == ProviderAccountAuthMode::LocalNone {
            self.auth_mode = if self.host_kind == HostDeploymentKind::CloudVm {
                ProviderAccountAuthMode::ApiKey
            } else {
                ProviderAccountAuthMode::SubscriptionCli
            };
        }
        self.error_message = None;
    }

    pub fn set_auth_mode(&mut self, mode: ProviderAccountAuthMode) {
        if self.is_local_http() {
            self.auth_mode = ProviderAccountAuthMode::LocalNone;
            return;
        }
        if self.host_kind == HostDeploymentKind::CloudVm
            && mode == ProviderAccountAuthMode::SubscriptionCli
        {
            self.error_message =
                Some("원격 클라우드 호스트에서는 API 키 방식을 사용해 주세요.".to_string());
            return;
        }
        self.auth_mode = mode;
        self.error_message = None;
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AddAccountField::Label => &self.label_composer,
            AddAccountField::ApiKey => &self.api_key_composer,
            AddAccountField::Endpoint => &self.endpoint_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AddAccountField::Label => &mut self.label_composer,
            AddAccountField::ApiKey => &mut self.api_key_composer,
            AddAccountField::Endpoint => &mut self.endpoint_composer,
        }
    }

    pub fn build_request(&mut self) -> Result<CreateProviderAccountRequest, String> {
        self.label_composer.unmark_text();
        self.api_key_composer.unmark_text();
        self.endpoint_composer.unmark_text();
        let label = self.label_composer.text().trim().to_string();
        if label.is_empty() {
            return Err("계정 이름을 입력해 주세요.".to_string());
        }
        let kind = self.provider_kind().to_string();
        let auth_mode = if self.is_local_http() {
            ProviderAccountAuthMode::LocalNone
        } else {
            self.auth_mode
        };
        let api_key = if auth_mode == ProviderAccountAuthMode::ApiKey {
            let trimmed = self.api_key_composer.text().trim().to_string();
            if trimmed.is_empty() {
                return Err("API 키를 입력해 주세요.".to_string());
            }
            Some(trimmed)
        } else {
            None
        };
        let endpoint_url = if self.needs_endpoint() {
            let trimmed = self.endpoint_composer.text().trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        } else {
            None
        };
        Ok(CreateProviderAccountRequest {
            provider_kind: kind,
            label,
            auth_mode,
            api_key,
            endpoint_url,
            default_model: None,
            default_effort: None,
        })
    }

    pub fn clear_secrets(&mut self) {
        self.api_key_composer.clear();
    }
}

pub type SubmitAccountHandler = Arc<dyn Fn(CreateProviderAccountRequest) + Send + Sync>;
pub type CloseAddAccountHandler = Arc<dyn Fn() + Send + Sync>;

pub struct AddAccountModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AddAccountModalState,
    cursor_blink: CursorBlink,
    pub(crate) body_scroll: ScrollHandle,
    label_bounds: Option<Bounds<Pixels>>,
    label_caret_x: Option<Pixels>,
    api_key_bounds: Option<Bounds<Pixels>>,
    api_key_caret_x: Option<Pixels>,
    endpoint_bounds: Option<Bounds<Pixels>>,
    endpoint_caret_x: Option<Pixels>,
    on_submit: SubmitAccountHandler,
    on_close: CloseAddAccountHandler,
}

impl AddAccountModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitAccountHandler,
        on_close: CloseAddAccountHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AddAccountModalState::default(),
            cursor_blink: CursorBlink::default(),
            body_scroll: ScrollHandle::new(),
            label_bounds: None,
            label_caret_x: None,
            api_key_bounds: None,
            api_key_caret_x: None,
            endpoint_bounds: None,
            endpoint_caret_x: None,
            on_submit,
            on_close,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        match self.state.build_request() {
            Ok(req) => {
                self.state.clear_secrets();
                self.state.submitting = true;
                self.state.error_message = None;
                (self.on_submit)(req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn switch_field(
        &mut self,
        field: AddAccountField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_field != field {
            self.state.active_composer_mut().unmark_text();
            self.state.active_field = field;
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.clear_secrets();
                (self.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "tab" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().unmark_text();
                let needs_api_key = self.state.auth_mode == ProviderAccountAuthMode::ApiKey
                    && !self.state.is_local_http();
                let needs_endpoint = self.state.needs_endpoint();
                self.state.active_field = if ks.modifiers.shift {
                    match self.state.active_field {
                        AddAccountField::Label => {
                            if needs_endpoint {
                                AddAccountField::Endpoint
                            } else if needs_api_key {
                                AddAccountField::ApiKey
                            } else {
                                AddAccountField::Label
                            }
                        }
                        AddAccountField::ApiKey => AddAccountField::Label,
                        AddAccountField::Endpoint => {
                            if needs_api_key {
                                AddAccountField::ApiKey
                            } else {
                                AddAccountField::Label
                            }
                        }
                    }
                } else {
                    match self.state.active_field {
                        AddAccountField::Label => {
                            if needs_api_key {
                                AddAccountField::ApiKey
                            } else if needs_endpoint {
                                AddAccountField::Endpoint
                            } else {
                                AddAccountField::Label
                            }
                        }
                        AddAccountField::ApiKey => {
                            if needs_endpoint {
                                AddAccountField::Endpoint
                            } else {
                                AddAccountField::Label
                            }
                        }
                        AddAccountField::Endpoint => AddAccountField::Label,
                    }
                };
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.submit(cx);
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_left();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "right" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_right();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "home" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_home();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "end" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_end();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &AddAccountPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single = text.replace(['\r', '\n'], "");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &single);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for AddAccountModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AddAccountModal {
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
        let (bounds, caret_x) = match self.state.active_field {
            AddAccountField::Label => (self.label_bounds, self.label_caret_x),
            AddAccountField::ApiKey => (self.api_key_bounds, self.api_key_caret_x),
            AddAccountField::Endpoint => (self.endpoint_bounds, self.endpoint_caret_x),
        };
        let base = bounds.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(12.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(10.0)),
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

struct AccountFieldInputHook {
    modal: Entity<AddAccountModal>,
    field: AddAccountField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    masked: bool,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for AccountFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AccountFieldInputHook {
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
        style.size.height = px(40.0).into();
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
        let shown_raw = if self.masked && !self.text.is_empty() {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.replace('\n', " ")
        };
        let display: SharedString = if shown_raw.is_empty() {
            self.placeholder.into()
        } else {
            shown_raw.clone().into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && !self.masked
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
            .shape_line(display, px(13.0), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else if self.masked {
            shown_raw.len()
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(12.0) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            AddAccountField::Label => {
                m.label_bounds = Some(bounds);
                m.label_caret_x = Some(caret_x);
            }
            AddAccountField::ApiKey => {
                m.api_key_bounds = Some(bounds);
                m.api_key_caret_x = Some(caret_x);
            }
            AddAccountField::Endpoint => {
                m.endpoint_bounds = Some(bounds);
                m.endpoint_caret_x = Some(caret_x);
            }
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
            let focus_handle = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let origin = gpui::point(bounds.left() + px(12.0), bounds.top() + px(10.0));
                let _ = line.paint(origin, px(20.0), window, cx);
                if self.is_active && self.modal_focused {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(line.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(18.0))),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

impl Render for AddAccountModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let submitting = self.state.submitting;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !submitting && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        let can_submit = !submitting && !self.state.label_composer.text().trim().is_empty();
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.on_close.clone();
        let on_close_footer = self.on_close.clone();
        let provider_label =
            display_provider_name(&self.state.registry, &self.state.provider_kind());
        let is_cloud = self.state.host_kind == HostDeploymentKind::CloudVm;

        let card = div()
            .id("add-account-modal")
            .relative()
            .key_context("AddAccountModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(560.0))
            .max_h((window.viewport_size().height - px(48.0)).clamp(px(240.0), px(680.0)))
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p_5()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("프로바이더 계정 추가"),
                    )
                    .child(
                        div()
                            .id("add-account-close")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_xs()
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close_header())
                            .child("✕"),
                    ),
            );

        let mut body = div()
            .w_full()
            .min_w_0()
            .py(px(4.0))
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .id("add-account-cycle-provider")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_color(rgb(palette.running))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.cycle_provider();
                                cx.notify();
                            }))
                            .child(format!("프로바이더: {provider_label}")),
                    )
                    .when(!self.state.is_local_http(), |row| {
                        row.child(
                            div()
                                .id("add-account-auth-cli")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(
                                    if self.state.auth_mode
                                        == ProviderAccountAuthMode::SubscriptionCli
                                    {
                                        palette.tint_bg(palette.done)
                                    } else {
                                        rgb(palette.s2)
                                    },
                                )
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_color(if is_cloud {
                                    rgb(palette.fg4)
                                } else {
                                    rgb(palette.fg)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state
                                        .set_auth_mode(ProviderAccountAuthMode::SubscriptionCli);
                                    cx.notify();
                                }))
                                .child(if is_cloud {
                                    "CLI 로그인 (로컬 전용)"
                                } else {
                                    "CLI 로그인 (격리)"
                                }),
                        )
                        .child(
                            div()
                                .id("add-account-auth-key")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(if self.state.auth_mode == ProviderAccountAuthMode::ApiKey {
                                    palette.tint_bg(palette.done)
                                } else {
                                    rgb(palette.s2)
                                })
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.set_auth_mode(ProviderAccountAuthMode::ApiKey);
                                    cx.notify();
                                }))
                                .child("API 키 (시크릿 저장)"),
                        )
                    }),
            );

        if is_cloud {
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("클라우드 서버에서는 API 키 방식을 권장합니다. 소유자 전용(0600) 시크릿 저장소에 별도로 보관됩니다."),
            );
        }

        let label_active = self.state.active_field == AddAccountField::Label;
        body = body.child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child("계정 이름"),
                )
                .child(
                    div()
                        .id("add-account-label-field")
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .rounded_xl()
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(if label_active && is_focused {
                            palette.active_border()
                        } else {
                            rgba(palette.line2)
                        })
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.switch_field(AddAccountField::Label, window, cx);
                            }),
                        )
                        .child(AccountFieldInputHook {
                            modal: cx.entity().clone(),
                            field: AddAccountField::Label,
                            palette,
                            placeholder: "예: Claude 회사, Codex #1",
                            text: self.state.label_composer.text().to_string(),
                            masked: false,
                            selected: self.state.label_composer.selected_range(),
                            marked: self.state.label_composer.marked_range(),
                            is_active: label_active,
                            modal_focused: caret_visible,
                        }),
                ),
        );

        if self.state.auth_mode == ProviderAccountAuthMode::ApiKey && !self.state.is_local_http() {
            let key_active = self.state.active_field == AddAccountField::ApiKey;
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("API 키 (저장 후 비공개)"),
                    )
                    .child(
                        div()
                            .id("add-account-key-field")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded_xl()
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if key_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(AddAccountField::ApiKey, window, cx);
                                }),
                            )
                            .child(AccountFieldInputHook {
                                modal: cx.entity().clone(),
                                field: AddAccountField::ApiKey,
                                palette,
                                placeholder: "키 붙여넣기",
                                text: self.state.api_key_composer.text().to_string(),
                                masked: true,
                                selected: self.state.api_key_composer.selected_range(),
                                marked: self.state.api_key_composer.marked_range(),
                                is_active: key_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            );
        }

        if self.state.needs_endpoint() {
            let ep_active = self.state.active_field == AddAccountField::Endpoint;
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("엔드포인트 URL (선택)"),
                    )
                    .child(
                        div()
                            .id("add-account-endpoint-field")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded_xl()
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if ep_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(AddAccountField::Endpoint, window, cx);
                                }),
                            )
                            .child(AccountFieldInputHook {
                                modal: cx.entity().clone(),
                                field: AddAccountField::Endpoint,
                                palette,
                                placeholder: "http://127.0.0.1:11434",
                                text: self.state.endpoint_composer.text().to_string(),
                                masked: false,
                                selected: self.state.endpoint_composer.selected_range(),
                                marked: self.state.endpoint_composer.marked_range(),
                                is_active: ep_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            );
        }

        if let Some(err) = &self.state.error_message {
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let body_scroll = crate::ui_components::render_block_scroll_viewport(
            "add-account-body",
            &self.body_scroll,
            body,
        );

        card.child(body_scroll).child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .id("add-account-cancel")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_close_footer())
                        .child("취소"),
                )
                .child(
                    div()
                        .id("add-account-submit")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_3p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(action_bg)
                        .text_color(action_fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit(cx);
                        }))
                        .child(if submitting {
                            "추가 중…"
                        } else {
                            "추가"
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_vm_defaults_to_api_key_and_wipes_secret_after_build() {
        let mut state = AddAccountModalState::default();
        state.set_registry(ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                ..Default::default()
            },
        ]));
        state.reset(HostDeploymentKind::CloudVm);
        assert_eq!(state.auth_mode, ProviderAccountAuthMode::ApiKey);
        state.set_auth_mode(ProviderAccountAuthMode::SubscriptionCli);
        assert_eq!(state.auth_mode, ProviderAccountAuthMode::ApiKey);
        assert!(state.error_message.is_some());

        state
            .label_composer
            .replace_text_in_range(None, "Cloud Claude");
        assert!(state.build_request().is_err());

        state
            .api_key_composer
            .replace_text_in_range(None, "sk-ant-synthetic-999");
        let req = state.build_request().unwrap();
        assert_eq!(req.label, "Cloud Claude");
        assert_eq!(req.api_key.as_deref(), Some("sk-ant-synthetic-999"));
        state.clear_secrets();
        assert_eq!(state.api_key_composer.text(), "");
    }
}
