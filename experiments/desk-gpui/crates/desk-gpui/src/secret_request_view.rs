use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{SecretRequest, SecretRequestAnswer, SecretRequestField, SecretRequestStatus};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Div, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, ShapedLine, Stateful, Style, TextRun, UTF16Selection, UnderlineStyle, Window,
    div, fill, point, prelude::*, px, relative, rgb, rgba, size,
};

use super::{
    MASK, SecretAnswerTicket, SecretRequestFailure, SecretRequestGate, SecretRequestLoad,
    SecretRequests, ShownText,
};
use crate::composer::{ComposerBuffer, ComposerDragState, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, border, component_size, nara_layout, radius, space, type_scale,
};
use crate::thread_pane::{ComposerPaste, ThreadCopySelection, ThreadCutSelection, ThreadSelectAll};
use crate::ui_components::{
    build_room_hint_tooltip, render_primary_button, render_secondary_button,
    render_secondary_button_frame,
};

const CARD_HEIGHT_SHARE: f32 = 0.6;

pub type AnswerHandler = Arc<dyn Fn(SecretAnswerTicket, SecretRequestAnswer) + Send + Sync>;

struct FieldLayout {
    bounds: Bounds<Pixels>,
    line: ShapedLine,
    shown: ShownText,
    scroll: Pixels,
}

pub struct SecretRequestCard {
    state: SecretRequests,
    theme_mode: ThemeMode,
    focus_handle: FocusHandle,
    return_focus: FocusHandle,
    active_field: usize,
    asking_to_open: Option<String>,
    cursor_blink: CursorBlink,
    drag: ComposerDragState,
    layouts: Vec<Option<FieldLayout>>,
    scroll_handle: ScrollHandle,
    on_answer: Option<AnswerHandler>,
}

impl SecretRequestCard {
    pub fn new(return_focus: FocusHandle, cx: &mut Context<Self>) -> Self {
        Self {
            state: SecretRequests::default(),
            theme_mode: ThemeMode::Dark,
            focus_handle: cx.focus_handle().tab_index(0).tab_stop(true),
            return_focus,
            active_field: 0,
            asking_to_open: None,
            cursor_blink: CursorBlink::default(),
            drag: ComposerDragState::default(),
            layouts: Vec::new(),
            scroll_handle: ScrollHandle::new(),
            on_answer: None,
        }
    }

    pub fn set_on_answer(&mut self, handler: AnswerHandler) {
        self.on_answer = Some(handler);
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
    }

    pub fn shows_anything(&self) -> bool {
        self.state.shows_anything()
    }

    fn changed<T>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SecretRequests) -> T,
    ) -> T {
        let seen = |state: &SecretRequests| {
            (
                state.current().cloned(),
                state.pending_count(),
                state.settled(),
                state.lock_reason(),
                state.notice(),
                state.answering(),
                state.accepts_input(),
            )
        };
        let before = seen(&self.state);
        let owner = self.state.draft_owner.clone();
        let result = change(&mut self.state);
        if owner != self.state.draft_owner {
            self.active_field = 0;
            self.asking_to_open = None;
            self.layouts.clear();
            self.drag = ComposerDragState::default();
        }
        if before != seen(&self.state) {
            cx.notify();
        }
        result
    }

    pub fn sync(
        &mut self,
        session_id: Option<&str>,
        generation: u64,
        gate: SecretRequestGate,
        latest_turn: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<SecretRequestLoad> {
        self.changed(cx, |state| {
            state.sync(session_id, generation, gate, latest_turn)
        })
    }

    pub fn clear_for_disconnect(&mut self, cx: &mut Context<Self>) {
        self.changed(cx, SecretRequests::clear_for_disconnect);
    }

    pub fn reload_for(&mut self, session_id: &str) -> Option<SecretRequestLoad> {
        self.state.reload_for(session_id)
    }

    pub fn retry_failed_load(&mut self) -> Option<SecretRequestLoad> {
        self.state.retry_failed_load()
    }

    pub fn loaded(
        &mut self,
        load: &SecretRequestLoad,
        result: Result<Vec<SecretRequest>, SecretRequestFailure>,
        cx: &mut Context<Self>,
    ) {
        self.changed(cx, |state| state.loaded(load, result));
    }

    pub fn answered(
        &mut self,
        ticket: &SecretAnswerTicket,
        result: Result<SecretRequestStatus, SecretRequestFailure>,
        cx: &mut Context<Self>,
    ) -> Option<SecretRequestLoad> {
        self.changed(cx, |state| state.answered(ticket, result))
    }

    pub fn conceal(&mut self, cx: &mut Context<Self>) {
        if self.state.conceal() {
            self.layouts.clear();
            cx.notify();
        }
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn fill_for_gallery(&mut self, values: &[(&str, bool)]) {
        for (field, (value, revealed)) in values.iter().enumerate() {
            if let Some(draft) = self.state.draft_mut(field) {
                draft.insert(None, value);
                draft.revealed = *revealed;
            }
        }
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn begin_for_gallery(&mut self) -> Option<SecretAnswerTicket> {
        self.state.begin_save().map(|(ticket, _)| ticket)
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn ask_to_open_for_gallery(&mut self) {
        self.asking_to_open = self.state.draft_owner.clone();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let answer = self.changed(cx, SecretRequests::begin_save);
        self.send(answer);
    }

    fn decline(&mut self, cx: &mut Context<Self>) {
        let answer = self.changed(cx, SecretRequests::begin_decline);
        self.send(answer);
    }

    fn send(&self, answer: Option<(SecretAnswerTicket, SecretRequestAnswer)>) {
        if let (Some((ticket, answer)), Some(handler)) = (answer, &self.on_answer) {
            handler(ticket, answer);
        }
    }

    fn buffer(&self) -> Option<&ComposerBuffer> {
        self.state
            .drafts()
            .get(self.active_field)
            .map(|draft| &draft.buffer)
    }

    fn composing(&self) -> bool {
        self.buffer().is_some_and(ComposerBuffer::is_composing)
    }

    fn takes_keys(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window) && self.state.accepts_input()
    }

    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut super::SecretDraft) -> bool,
    ) {
        self.state.edit(self.active_field, change);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn select(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ComposerBuffer)) {
        self.state.select(self.active_field, change);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn activate(&mut self, field: usize, cx: &mut Context<Self>) {
        self.select(cx, ComposerBuffer::unmark_text);
        self.active_field = field;
        if let Some(request) = self.state.current() {
            let above =
                usize::from(!request.reason.is_empty()) + usize::from(request.url.is_some());
            self.scroll_handle.scroll_to_item(above + field);
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_tab(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let next = if !self.focus_handle.is_focused(window) {
            None
        } else if self.composing() {
            return;
        } else if backwards {
            self.active_field.checked_sub(1)
        } else {
            Some(self.active_field + 1).filter(|field| *field < self.state.drafts().len())
        };
        match next {
            Some(field) => self.activate(field, cx),
            None if backwards => window.focus_prev(),
            None => window.focus_next(),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let key = ks.key.as_str();
        let select = ks.modifiers.shift;
        let primary = crate::theme::is_primary_shortcut_modifier(&ks.modifiers);
        if key == "tab" {
            self.on_tab(select, window, cx);
            cx.stop_propagation();
            return;
        }
        if !self.takes_keys(window) {
            return;
        }
        if crate::ime::should_guard_ime_key(self.composing(), key, None) {
            cx.stop_propagation();
            return;
        }
        match key {
            "enter" => {
                if self.state.can_save_with_enter() {
                    self.save(cx);
                } else if self.active_field + 1 < self.state.drafts().len() {
                    self.activate(self.active_field + 1, cx);
                }
            }
            "escape" => self.return_focus.focus(window),
            "backspace" => self.edit(cx, |draft| {
                if primary && draft.buffer.selected_range().is_empty() {
                    draft.buffer.move_home_with_select(true);
                }
                draft.buffer.backspace()
            }),
            "delete" => self.edit(cx, |draft| draft.buffer.delete()),
            "left" if !primary => {
                self.select(cx, |buffer| buffer.move_left_with_select(select));
            }
            "right" if !primary => {
                self.select(cx, |buffer| buffer.move_right_with_select(select));
            }
            "left" | "up" | "home" => {
                self.select(cx, |buffer| {
                    let anchor = if select { buffer.anchor_utf8() } else { 0 };
                    buffer.set_selection_utf8(anchor, 0);
                });
            }
            "right" | "down" | "end" => {
                self.select(cx, |buffer| {
                    let end = buffer.text().len();
                    let anchor = if select { buffer.anchor_utf8() } else { end };
                    buffer.set_selection_utf8(anchor, end);
                });
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_paste(&mut self, _: &ComposerPaste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_keys(window) {
            return;
        }
        if let Some(mut text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(cx, |draft| draft.insert(None, &text));
            desk_protocol::secret_requests::wipe_string(&mut text);
        }
    }

    fn on_copy(&mut self, _: &ThreadCopySelection, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_keys(window) {
            return;
        }
        self.copy_shown_selection(cx);
    }

    fn on_cut(&mut self, _: &ThreadCutSelection, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_keys(window) {
            return;
        }
        if self.copy_shown_selection(cx) {
            self.edit(cx, |draft| draft.buffer.backspace());
        }
    }

    fn copy_shown_selection(&self, cx: &mut Context<Self>) -> bool {
        if self.state.is_masked(self.active_field) {
            return false;
        }
        let Some(text) = self.buffer().and_then(ComposerBuffer::selected_text) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn on_select_all(&mut self, _: &ThreadSelectAll, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_keys(window) {
            return;
        }
        self.select(cx, ComposerBuffer::select_all);
    }

    fn byte_at(&self, field: usize, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layouts.get(field)?.as_ref()?;
        let value = self.state.drafts().get(field)?.buffer.text();
        let x = position.x - layout.bounds.left() + layout.scroll;
        Some(
            layout
                .shown
                .byte_in(value, layout.line.closest_index_for_x(x)),
        )
    }

    fn on_field_mouse_down(
        &mut self,
        field: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.focus_handle.focus(window);
        if self.active_field != field {
            self.activate(field, cx);
        }
        let masked = self.state.is_masked(field);
        let byte = self.byte_at(field, event.position).unwrap_or_default();
        let mut drag = std::mem::take(&mut self.drag);
        self.select(cx, |buffer| {
            if masked && event.click_count > 1 {
                buffer.select_all();
            } else {
                drag.begin_click(buffer, byte, event.click_count, event.modifiers.shift);
            }
        });
        self.drag = drag;
    }

    fn on_field_mouse_move(
        &mut self,
        field: usize,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) || self.active_field != field {
            return;
        }
        if let (Some(byte), Some(draft)) = (
            self.byte_at(field, event.position),
            self.state.drafts.get_mut(field),
        ) && self.drag.update_drag(&mut draft.buffer, byte)
        {
            cx.notify();
        }
    }

    fn end_drag(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag.end_drag();
    }

    fn render_field(
        &self,
        field: usize,
        spec: &SecretRequestField,
        focused: bool,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = focused && self.active_field == field;
        let revealed = !self.state.is_masked(field);
        let placeholder = spec.placeholder.clone().unwrap_or_default();
        let input = div()
            .id(("secret-request-field", field))
            .flex_1()
            .min_w(px(nara_layout::ZERO_PX))
            .px(px(space::S3U))
            .py(px(space::S2U))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    this.on_field_mouse_down(field, event, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, event, window, cx| {
                this.on_field_mouse_move(field, event, window, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_drag))
            .child(SecretFieldInput {
                card: cx.entity(),
                field,
                palette,
                placeholder,
                active,
                caret_visible,
            });
        let mut well = div()
            .w_full()
            .flex()
            .items_center()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border(px(border::HAIRLINE))
            .border_color(if active {
                rgb(palette.ring)
            } else {
                rgba(palette.line)
            })
            .child(input);
        if spec.secret {
            let hint = if revealed { "숨기기" } else { "보기" };
            well = well.child(
                div()
                    .id(("secret-request-reveal", field))
                    .tab_index(0)
                    .size(px(component_size::CONTROL_SM))
                    .mr(px(space::S1U))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .focus(|s| s.bg(rgba(palette.hov)))
                    .tooltip(build_room_hint_tooltip(
                        format!("{} {hint}", spec.label),
                        palette,
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.toggle_reveal(field);
                        this.layouts.clear();
                        cx.notify();
                    }))
                    .child(icon_svg(
                        if revealed {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                        component_size::ICON_LG,
                        Hsla::from(rgb(palette.fg3)),
                    )),
            );
        }
        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .min_w(px(nara_layout::ZERO_PX))
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .child(if spec.optional {
                        format!("{} (선택)", spec.label)
                    } else {
                        spec.label.clone()
                    }),
            )
            .child(well)
    }

    fn render_settings_page(
        &self,
        request: &SecretRequest,
        url: &str,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.asking_to_open.as_ref() != Some(&request.request_id) {
            let request_id = request.request_id.clone();
            return div()
                .flex()
                .flex_shrink_0()
                .child(
                    render_secondary_button_frame("secret-request-open-page", palette)
                        .child(icon_svg(
                            IconName::Globe,
                            component_size::ICON_MD,
                            Hsla::from(rgb(palette.fg3)),
                        ))
                        .child("설정 페이지 열기")
                        .tab_index(0)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.asking_to_open = Some(request_id.clone());
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        let page = url.to_string();
        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S3U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("설정 페이지를 열까요?"),
            )
            .child(small_text(
                format!("브라우저에서 {url} 주소를 열어요."),
                palette.fg2,
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .gap(px(space::S2U))
                    .child(
                        render_secondary_button("secret-request-open-cancel", "취소", palette)
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.asking_to_open = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        render_secondary_button("secret-request-open-confirm", "열기", palette)
                            .tab_index(0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.asking_to_open = None;
                                cx.open_url(&page);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_request(
        &self,
        request: &SecretRequest,
        window: &Window,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = self.focus_handle.is_focused(window);
        let pending = self.state.pending_count();
        let card = div()
            .id("secret-request-card")
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .max_h(window.viewport_size().height * CARD_HEIGHT_SHARE)
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .p(px(space::S4U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border(px(border::FOCUS))
            .border_color(rgba(palette.line))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_start()
                    .gap(px(space::S2U))
                    .child(icon_svg(
                        IconName::Lock,
                        component_size::ICON_LG,
                        Hsla::from(rgb(palette.fg2)),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(nara_layout::ZERO_PX))
                            .text_size(px(type_scale::BODY))
                            .line_height(px(type_scale::LH_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(request.label.clone()),
                    )
                    .when(pending > 1, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_BODY))
                                .text_color(rgb(palette.fg3))
                                .child(format!("1/{pending}")),
                        )
                    }),
            );
        if let Some(reason) = self.state.lock_reason() {
            return card.child(small_text(reason, palette.fg2));
        }
        if let Some(saving) = self.state.answering() {
            return card.child(small_text(
                if saving {
                    "저장하는 중…"
                } else {
                    "거절하는 중…"
                },
                palette.fg2,
            ));
        }
        let mut body = div()
            .id("secret-request-scroll")
            .w_full()
            .min_h(px(nara_layout::ZERO_PX))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle);
        if !request.reason.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .text_size(px(type_scale::BODY))
                    .line_height(px(type_scale::LH_BODY))
                    .text_color(rgb(palette.fg2))
                    .child(request.reason.clone()),
            );
        }
        if let Some(url) = &request.url {
            body = body.child(self.render_settings_page(request, url, palette, cx));
        }
        for (field, spec) in request.fields.iter().enumerate() {
            body = body.child(self.render_field(field, spec, focused, caret_visible, palette, cx));
        }
        let can_save = self.state.can_save();
        card.child(body)
            .when_some(self.state.notice(), |card, notice| {
                card.child(small_text(notice, palette.needs))
            })
            .child(small_text("24시간 후 자동 만료 · 암호화 저장", palette.fg3))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .gap(px(space::S2U))
                    .child(
                        render_secondary_button("secret-request-decline", "거절", palette)
                            .min_h(px(component_size::INLINE_ACTION_HEIGHT))
                            .tab_index(0)
                            .on_click(cx.listener(|this, _, _, cx| this.decline(cx))),
                    )
                    .child(
                        render_primary_button(
                            "secret-request-save",
                            "보안 저장",
                            palette,
                            can_save,
                        )
                        .min_h(px(component_size::INLINE_ACTION_HEIGHT))
                        .when(can_save, |button| {
                            button
                                .tab_index(0)
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                        }),
                    ),
            )
    }
}

fn small_text(text: impl Into<gpui::SharedString>, color: u32) -> Div {
    div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex_shrink_0()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(color))
        .child(text.into())
}

fn settled_line(status: SecretRequestStatus, palette: &'static ThemePalette) -> Option<Div> {
    let (icon, text, color) = match status {
        SecretRequestStatus::Saved => (IconName::Check, "보안 저장됨 · 원문 비공개", palette.done),
        SecretRequestStatus::Declined => (IconName::Close, "거절됨", palette.fg3),
        SecretRequestStatus::Cancelled => (IconName::Stop, "요청 종료됨", palette.fg3),
        SecretRequestStatus::TimedOut => (IconName::Bell, "시간 초과", palette.fg3),
        SecretRequestStatus::Pending | SecretRequestStatus::Unknown => return None,
    };
    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .px(px(space::S3U))
            .py(px(space::S1U))
            .child(icon_svg(
                icon,
                component_size::ICON_MD,
                Hsla::from(rgb(color)),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(nara_layout::ZERO_PX))
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg3))
                    .child(text),
            ),
    )
}

impl Focusable for SecretRequestCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SecretRequestCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        if !self.state.accepts_input() && self.focus_handle.is_focused(window) {
            self.return_focus.focus(window);
        }
        let typing = self.state.accepts_input()
            && self.focus_handle.is_focused(window)
            && window.is_window_active();
        let caret_visible = CursorBlink::sync(self, |v| &mut v.cursor_blink, typing, cx);
        let mut root = div()
            .key_context("SecretRequestCard")
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_select_all))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .when(self.state.accepts_input(), |root| {
                root.track_focus(&self.focus_handle)
            });
        if let Some(line) = self
            .state
            .settled()
            .and_then(|status| settled_line(status, palette))
        {
            root = root.child(line);
        }
        let request = self.state.current().cloned();
        if (request.is_none() || !self.state.accepts_input())
            && let Some(notice) = self.state.notice()
        {
            root = root.child(small_text(notice, palette.needs));
        }
        if let Some(request) = request {
            root = root.child(self.render_request(&request, window, caret_visible, palette, cx));
        }
        root
    }
}

impl EntityInputHandler for SecretRequestCard {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let masked = self.state.is_masked(self.active_field);
        let buffer = self.buffer()?;
        if !masked {
            return buffer.text_for_range(range_utf16, adjusted_range);
        }
        let range = buffer.range_to_utf16(&buffer.range_from_utf16(&range_utf16));
        let covered = MASK.repeat(range.len());
        *adjusted_range = Some(range);
        Some(covered)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let buffer = self.buffer()?;
        Some(UTF16Selection {
            range: buffer.selected_text_range_utf16(),
            reversed: buffer.is_selection_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.select(cx, ComposerBuffer::unmark_text);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, |draft| draft.insert(range_utf16, text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, |draft| {
            draft.compose(range_utf16, new_text, new_selected_range)
        });
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let Some(Some(layout)) = self.layouts.get(self.active_field) else {
            return Some(element_bounds);
        };
        let x = layout.bounds.left() + layout.line.x_for_index(layout.shown.cursor) - layout.scroll;
        Some(Bounds::new(
            point(x, layout.bounds.top()),
            size(px(border::THICK), layout.bounds.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct SecretFieldInput {
    card: Entity<SecretRequestCard>,
    field: usize,
    palette: &'static ThemePalette,
    placeholder: String,
    active: bool,
    caret_visible: bool,
}

struct FieldPaint {
    line: ShapedLine,
    origin: Point<Pixels>,
    caret: Option<Bounds<Pixels>>,
    selection: Option<Bounds<Pixels>>,
}

impl IntoElement for SecretFieldInput {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SecretFieldInput {
    type RequestLayoutState = ();
    type PrepaintState = Option<FieldPaint>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = px(type_scale::LH_BODY).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<FieldPaint> {
        let shown = {
            let state = &self.card.read(cx).state;
            ShownText::new(
                &state.drafts().get(self.field)?.buffer,
                state.is_masked(self.field),
            )
        };
        let empty = shown.text.is_empty();
        let text = if empty {
            self.placeholder.clone()
        } else {
            shown.text.clone()
        };
        let run = |len: usize, marked: bool| TextRun {
            len,
            font: window.text_style().font(),
            color: rgb(if empty {
                self.palette.fg4
            } else {
                self.palette.fg
            })
            .into(),
            background_color: None,
            underline: marked.then(|| UnderlineStyle {
                color: Some(rgb(self.palette.fg3).into()),
                thickness: px(border::HAIRLINE),
                wavy: false,
            }),
            strikethrough: None,
        };
        let marked = shown
            .marked
            .clone()
            .filter(|range| !empty && !range.is_empty())
            .unwrap_or(text.len()..text.len());
        let runs: Vec<TextRun> = [
            run(marked.start, false),
            run(marked.len(), true),
            run(text.len() - marked.end, false),
        ]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect();
        let line = window
            .text_system()
            .shape_line(text.into(), px(type_scale::BODY), &runs, None);
        let caret_width = px(border::THICK);
        let caret_x = line.x_for_index(shown.cursor);
        let scroll = (caret_x + caret_width - bounds.size.width).max(px(nara_layout::ZERO_PX));
        let origin = point(bounds.left() - scroll, bounds.top());
        let caret = (self.active && self.caret_visible).then(|| {
            Bounds::new(
                point(origin.x + caret_x, origin.y),
                size(caret_width, bounds.size.height),
            )
        });
        let selection = (self.active && !shown.selected.is_empty()).then(|| {
            Bounds::from_corners(
                point(origin.x + line.x_for_index(shown.selected.start), origin.y),
                point(
                    origin.x + line.x_for_index(shown.selected.end),
                    bounds.bottom(),
                ),
            )
        });
        let field = self.field;
        let layout = FieldLayout {
            bounds,
            line: line.clone(),
            shown,
            scroll,
        };
        self.card.update(cx, |card, _| {
            if card.layouts.len() <= field {
                card.layouts.resize_with(field + 1, || None);
            }
            card.layouts[field] = Some(layout);
        });
        Some(FieldPaint {
            line,
            origin,
            caret,
            selection,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        prepaint: &mut Option<FieldPaint>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(paint) = prepaint.take() else {
            return;
        };
        if self.active {
            let focus_handle = self.card.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.card.clone()),
                cx,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = paint.selection {
                window.paint_quad(fill(selection, rgba(self.palette.text_selection_bg)));
            }
            let _ = paint
                .line
                .paint(paint.origin, px(type_scale::LH_BODY), window, cx);
            if let Some(caret) = paint.caret {
                window.paint_quad(fill(caret, rgb(self.palette.term_cursor)));
            }
        });
    }
}
