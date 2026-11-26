use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollStrategy, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, UniformListScrollHandle, Window, actions, div, prelude::*, px,
    rgb, rgba, size, uniform_list,
};

use crate::composer::ComposerBuffer;
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, badge_for_session_status,
    danger_pill_colors, panel_border, primary_action_style, status_badge, status_pill,
};

actions!(desk_thread, [ComposerPaste]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadItemView {
    pub id: String,
    pub badge: String,
    pub role_kind: ThreadRoleKind,
    pub body: String,
    pub meta: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadRoleKind {
    TurnHeader,
    User,
    Assistant,
    Tool,
    Error,
    Other,
}

pub type SendMessageHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type InterruptHandler = Arc<dyn Fn() + Send + Sync>;
pub type StopSessionHandler = Arc<dyn Fn() + Send + Sync>;

pub struct ThreadPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub session_id: Option<String>,
    pub displayed_session_id: Option<String>,
    pub session_title: String,
    pub session_status: String,
    pub items: Vec<ThreadItemView>,
    pub selected_item_id: Option<String>,
    pub composer: ComposerBuffer,
    pub loading: bool,
    pub sending: bool,
    pub error_message: Option<String>,
    list_scroll: UniformListScrollHandle,
    composer_bounds: Option<Bounds<Pixels>>,
    composer_caret_x: Option<Pixels>,
    on_send: SendMessageHandler,
    on_interrupt: InterruptHandler,
    on_stop_session: StopSessionHandler,
}

impl ThreadPane {
    pub fn new(
        cx: &mut Context<Self>,
        on_send: SendMessageHandler,
        on_interrupt: InterruptHandler,
        on_stop_session: StopSessionHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            session_id: None,
            displayed_session_id: None,
            session_title: "선택된 세션 없음".to_string(),
            session_status: "idle".to_string(),
            items: Vec::new(),
            selected_item_id: None,
            composer: ComposerBuffer::new(),
            loading: false,
            sending: false,
            error_message: None,
            list_scroll: UniformListScrollHandle::new(),
            composer_bounds: None,
            composer_caret_x: None,
            on_send,
            on_interrupt,
            on_stop_session,
        }
    }

    pub fn begin_session_load(&mut self, sid: &str) {
        let changed = self.session_id.as_deref() != Some(sid);
        self.session_id = Some(sid.to_string());
        if changed {
            self.displayed_session_id = None;
            self.items.clear();
            self.selected_item_id = None;
            self.session_title = sid.to_string();
            self.session_status = "loading".to_string();
        }
        self.loading = true;
        self.error_message = None;
    }

    pub fn controls_ready(&self) -> bool {
        self.session_id.is_some() && self.displayed_session_id == self.session_id
    }

    pub fn restore_failed_draft(&mut self, text: &str) {
        self.composer.restore_if_empty(text);
    }

    fn is_near_bottom(&self) -> bool {
        let base = &self.list_scroll.0.borrow().base_handle;
        let max_y = f32::from(base.max_offset().height);
        let cur_y = (-f32::from(base.offset().y)).max(0.0);
        max_y <= 1.0 || (max_y - cur_y) <= 96.0
    }

    pub fn set_items(&mut self, sid: String, items: Vec<ThreadItemView>) {
        let count = items.len();
        let was_same_session = self.displayed_session_id.as_deref() == Some(sid.as_str());
        let should_scroll = !was_same_session || self.is_near_bottom();
        self.displayed_session_id = Some(sid);
        self.items = items;
        if let Some(sel) = &self.selected_item_id
            && !self.items.iter().any(|it| &it.id == sel)
        {
            self.selected_item_id = None;
        }
        self.loading = false;
        if count > 0 && should_scroll {
            self.list_scroll
                .scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
    }

    fn trigger_send(&mut self, cx: &mut Context<Self>) {
        if self.sending || !self.controls_ready() {
            return;
        }
        if let Some(text) = self.composer.take_for_send() {
            self.sending = true;
            self.error_message = None;
            (self.on_send)(text);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Printable text (ASCII, Space, Korean IME) must flow solely through
        // `EntityInputHandler`; forwarding `key_char` here breaks Hangul composition.
        let ks = &event.keystroke;
        if ks.modifiers.platform {
            return;
        }
        match ks.key.as_str() {
            "enter" => {
                if ks.modifiers.shift {
                    self.composer.insert_newline();
                } else {
                    self.trigger_send(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.composer.backspace() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.composer.delete() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                self.composer.move_left();
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                self.composer.move_right();
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.composer.move_home();
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.composer.move_end();
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &ComposerPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.composer.replace_text_in_range(None, &text);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for ThreadPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for ThreadPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.composer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.replace_text_in_range(range_utf16, text);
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
        self.composer
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.composer_bounds.unwrap_or(element_bounds);
        let x = self
            .composer_caret_x
            .unwrap_or_else(|| base.left() + px(10.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(11.0)),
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

struct ComposerInputHook {
    pane: Entity<ThreadPane>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
}

impl IntoElement for ComposerInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ComposerInputHook {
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
        style.size.height = px(44.0).into();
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
        let single_line = self.text.replace('\n', " ↵ ");
        let display: SharedString = if single_line.is_empty() {
            "에이전트에게 지시 보내기 (Enter 전송 · Shift+Enter 줄바꿈)".into()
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
            let m_start = map_newline_offset(&self.text, marked.start);
            let m_end = map_newline_offset(&self.text, marked.end);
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
        } else {
            map_newline_offset(&self.text, self.selected.end)
        };
        let caret_x = bounds.left() + px(10.0) + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |pane, _| {
            pane.composer_bounds = Some(bounds);
            pane.composer_caret_x = Some(caret_x);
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
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.pane.clone()),
            cx,
        );
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(bounds.left() + px(10.0), bounds.top() + px(11.0));
            let _ = line.paint(origin, px(20.0), window, cx);
            if self.focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    map_newline_offset(&self.text, self.selected.end)
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(18.0))),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

fn map_newline_offset(raw: &str, raw_offset: usize) -> usize {
    let prefix = &raw[..raw_offset.min(raw.len())];
    prefix.replace('\n', " ↵ ").len()
}

impl Render for ThreadPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let item_count = self.items.len();
        let on_interrupt = self.on_interrupt.clone();
        let on_stop_session = self.on_stop_session.clone();
        let status_spec = badge_for_session_status(&self.session_status);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let controls_ready = self.controls_ready();
        let send_disabled = self.sending || !controls_ready;
        let (send_bg, send_fg) = primary_action_style(palette, !send_disabled);
        let selected_detail = self
            .selected_item_id
            .as_deref()
            .and_then(|sel| self.items.iter().find(|it| it.id == sel).cloned());

        let mut root = div()
            .id("thread-pane")
            .key_context("ThreadPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.bg))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .overflow_hidden()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .child(self.session_title.clone()),
                            )
                            .child(status_badge(palette, status_spec))
                            .child(
                                div()
                                    .font_family("Menlo")
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("{item_count} items")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when(controls_ready, |d| {
                                d.child(
                                    div()
                                        .id("thread-interrupt-btn")
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            on_interrupt();
                                        })
                                        .child("Interrupt"),
                                )
                                .child(
                                    div()
                                        .id("thread-stop-session-btn")
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_color(danger_fg)
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            on_stop_session();
                                        })
                                        .child("Stop Session"),
                                )
                            }),
                    ),
            );

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let body = if self.loading && item_count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("기록 불러오는 중…")
        } else if item_count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("대화 기록이 아직 없습니다")
        } else {
            let selected_id = self.selected_item_id.clone();
            div().flex_1().size_full().px_3().py_2().child(
                uniform_list(
                    "thread-items-list",
                    item_count,
                    cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(item) = this.items.get(ix) else {
                                continue;
                            };
                            let is_sel = selected_id.as_deref() == Some(item.id.as_str());
                            rows.push(render_thread_item(ix, item, is_sel, palette, cx));
                        }
                        rows
                    }),
                )
                .track_scroll(self.list_scroll.clone())
                .size_full(),
            )
        };

        let mut root = root.child(body);
        if let Some(detail) = selected_detail {
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_3()
                    .bg(rgb(palette.s2))
                    .border_t_1()
                    .border_color(rgba(palette.line2))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(detail.badge),
                            )
                            .child(
                                div()
                                    .id("thread-detail-close")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(rgb(palette.s1))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_item_id = None;
                                        cx.notify();
                                    }))
                                    .child("Close"),
                            ),
                    )
                    .child(
                        div()
                            .p_2p5()
                            .rounded_lg()
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_color(rgb(palette.fg))
                            .max_h(px(180.0))
                            .overflow_hidden()
                            .child(detail.body),
                    ),
            );
        }

        root.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .bg(rgb(palette.s1))
                .border_t_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .flex_1()
                        .rounded_lg()
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(if is_focused {
                            rgb(palette.ring)
                        } else {
                            rgba(palette.line2)
                        })
                        .child(ComposerInputHook {
                            pane: cx.entity().clone(),
                            palette,
                            text: self.composer.text().to_string(),
                            selected: self.composer.selected_range(),
                            marked: self.composer.marked_range(),
                            focused: is_focused,
                        }),
                )
                .child(
                    div()
                        .id("thread-send-btn")
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(send_bg)
                        .text_color(send_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_send(cx);
                        }))
                        .child(if self.sending { "Sending..." } else { "Send" }),
                ),
        )
    }
}

fn render_thread_item(
    ix: usize,
    item: &ThreadItemView,
    is_selected: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<ThreadPane>,
) -> gpui::Stateful<gpui::Div> {
    let (card_bg, role_spec, border_col) = match item.role_kind {
        ThreadRoleKind::TurnHeader => (
            palette.sunk,
            StatusBadgeSpec {
                glyph: "§",
                label: "턴",
                tone: StatusTone::Idle,
            },
            rgba(palette.line),
        ),
        ThreadRoleKind::User => (
            palette.s2,
            StatusBadgeSpec {
                glyph: "›",
                label: "사람",
                tone: StatusTone::Human,
            },
            palette.tint_border(palette.human),
        ),
        ThreadRoleKind::Assistant => (
            palette.s1,
            StatusBadgeSpec {
                glyph: "◆",
                label: "에이전트",
                tone: StatusTone::Done,
            },
            rgba(palette.line),
        ),
        ThreadRoleKind::Tool => (
            palette.s1,
            StatusBadgeSpec {
                glyph: "⚙",
                label: "도구",
                tone: StatusTone::Running,
            },
            rgba(palette.line),
        ),
        ThreadRoleKind::Error => (
            palette.s1,
            StatusBadgeSpec {
                glyph: "⊘",
                label: "오류",
                tone: StatusTone::Failed,
            },
            palette.danger_border(),
        ),
        ThreadRoleKind::Other => (
            palette.s1,
            StatusBadgeSpec {
                glyph: "•",
                label: "기록",
                tone: StatusTone::Refusal,
            },
            rgba(palette.line),
        ),
    };

    let badge_pill = if item.role_kind == ThreadRoleKind::TurnHeader {
        status_badge(palette, role_spec)
    } else {
        let label = if item.badge.trim().is_empty() {
            role_spec.label.to_string()
        } else {
            item.badge.clone()
        };
        status_pill(palette, role_spec.glyph, label, role_spec.tone)
    };

    let item_for_select = item.id.clone();

    div()
        .id(("thread-item-wrap", ix))
        .h(px(72.0))
        .w_full()
        .pb(px(4.0))
        .overflow_hidden()
        .child(
            div()
                .id(("thread-item", ix))
                .flex()
                .flex_col()
                .justify_between()
                .h_full()
                .w_full()
                .overflow_hidden()
                .px_3()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(card_bg))
                .border_1()
                .border_color(if is_selected {
                    palette.active_border()
                } else {
                    border_col
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_item_id =
                        if this.selected_item_id.as_deref() == Some(item_for_select.as_str()) {
                            None
                        } else {
                            Some(item_for_select.clone())
                        };
                    cx.notify();
                }))
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(badge_pill)
                                .when(item.role_kind == ThreadRoleKind::TurnHeader, |d| {
                                    d.child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg2))
                                            .child(item.badge.clone()),
                                    )
                                }),
                        )
                        .when_some(item.meta.clone(), |d, meta| {
                            d.child(
                                div()
                                    .font_family("Menlo")
                                    .text_color(rgb(palette.fg4))
                                    .child(meta),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .text_color(rgb(palette.fg))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(item.body.clone()),
                ),
        )
}
