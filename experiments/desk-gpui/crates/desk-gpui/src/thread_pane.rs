use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollStrategy, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, UniformListScrollHandle, Window, actions, div, prelude::*, px,
    rgb, size, uniform_list,
};

use crate::composer::ComposerBuffer;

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
    pub session_id: Option<String>,
    pub session_title: String,
    pub session_status: String,
    pub items: Vec<ThreadItemView>,
    pub composer: ComposerBuffer,
    pub loading: bool,
    pub sending: bool,
    pub error_message: Option<String>,
    list_scroll: UniformListScrollHandle,
    composer_bounds: Option<Bounds<Pixels>>,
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
            session_id: None,
            session_title: "No session selected".to_string(),
            session_status: "idle".to_string(),
            items: Vec::new(),
            composer: ComposerBuffer::new(),
            loading: false,
            sending: false,
            error_message: None,
            list_scroll: UniformListScrollHandle::new(),
            composer_bounds: None,
            on_send,
            on_interrupt,
            on_stop_session,
        }
    }

    pub fn set_items(&mut self, items: Vec<ThreadItemView>) {
        let count = items.len();
        self.items = items;
        self.loading = false;
        if count > 0 {
            self.list_scroll
                .scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
    }

    fn trigger_send(&mut self, cx: &mut Context<Self>) {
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
        Some(Bounds::new(
            gpui::point(base.left() + px(8.0), base.top() + px(8.0)),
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
        self.pane.update(cx, |pane, _| {
            pane.composer_bounds = Some(bounds);
        });
        let single_line = self.text.replace('\n', " ↵ ");
        let display: SharedString = if single_line.is_empty() {
            "Message agent (Enter to send, Shift+Enter for newline)...".into()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() {
            rgb(0x636e7b).into()
        } else {
            rgb(0xe6ebf2).into()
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
                    color: rgb(0xf0f6fc).into(),
                    background_color: Some(rgb(0x233044).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(0x67b8ff).into()),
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
        Some(
            window
                .text_system()
                .shape_line(display, px(13.0), &runs, None),
        )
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
            let origin = gpui::point(bounds.left() + px(8.0), bounds.top() + px(11.0));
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
                    rgb(0x67b8ff),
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
        let item_count = self.items.len();
        let on_interrupt = self.on_interrupt.clone();
        let on_stop_session = self.on_stop_session.clone();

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
            .bg(rgb(0x101318))
            .border_1()
            .border_color(if is_focused {
                rgb(0x539bf5)
            } else {
                rgb(0x2d333b)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1p5()
                    .bg(rgb(0x161b22))
                    .border_b_1()
                    .border_color(rgb(0x2d333b))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f6fc))
                                    .child(self.session_title.clone()),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .bg(rgb(0x21262d))
                                    .text_color(rgb(0x7ee787))
                                    .child(self.session_status.clone()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(0x8b949e))
                                    .child(format!("{item_count} items")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("thread-interrupt-btn")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x3a2f1d))
                                    .hover(|s| s.bg(rgb(0x4d3e26)))
                                    .text_color(rgb(0xf2cc60))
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
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x3b181c))
                                    .hover(|s| s.bg(rgb(0x5a2329)))
                                    .text_color(rgb(0xffb8b1))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        on_stop_session();
                                    })
                                    .child("Stop Session"),
                            ),
                    ),
            );

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .bg(rgb(0x3b181c))
                    .text_xs()
                    .text_color(rgb(0xffb8b1))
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
                .text_color(rgb(0x8b949e))
                .child("Loading transcript...")
        } else if item_count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(0x768390))
                .child("No transcript items yet")
        } else {
            div().flex_1().size_full().child(
                uniform_list(
                    "thread-items-list",
                    item_count,
                    cx.processor(move |this: &mut Self, range: Range<usize>, _window, _cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(item) = this.items.get(ix) else {
                                continue;
                            };
                            rows.push(render_thread_item(ix, item));
                        }
                        rows
                    }),
                )
                .track_scroll(self.list_scroll.clone())
                .size_full(),
            )
        };

        let send_disabled = self.sending || self.session_id.is_none();

        root.child(body).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2p5()
                .py_2()
                .bg(rgb(0x161b22))
                .border_t_1()
                .border_color(rgb(0x2d333b))
                .child(
                    div()
                        .flex_1()
                        .rounded_sm()
                        .bg(rgb(0x0d1117))
                        .border_1()
                        .border_color(if is_focused {
                            rgb(0x539bf5)
                        } else {
                            rgb(0x30363d)
                        })
                        .child(ComposerInputHook {
                            pane: cx.entity().clone(),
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
                        .rounded_sm()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(if send_disabled {
                            rgb(0x21262d)
                        } else {
                            rgb(0x238636)
                        })
                        .text_color(if send_disabled {
                            rgb(0x768390)
                        } else {
                            rgb(0xffffff)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_send(cx);
                        }))
                        .child(if self.sending { "Sending..." } else { "Send" }),
                ),
        )
    }
}

fn render_thread_item(ix: usize, item: &ThreadItemView) -> gpui::Stateful<gpui::Div> {
    let (bg, badge_bg, badge_fg) = match item.role_kind {
        ThreadRoleKind::TurnHeader => (rgb(0x161b22), rgb(0x21262d), rgb(0x8b949e)),
        ThreadRoleKind::User => (rgb(0x162230), rgb(0x1f6feb), rgb(0xffffff)),
        ThreadRoleKind::Assistant => (rgb(0x121820), rgb(0x238636), rgb(0xffffff)),
        ThreadRoleKind::Tool => (rgb(0x171b23), rgb(0x30363d), rgb(0x79c0ff)),
        ThreadRoleKind::Error => (rgb(0x2d1619), rgb(0xda3633), rgb(0xffffff)),
        ThreadRoleKind::Other => (rgb(0x13171e), rgb(0x30363d), rgb(0xc9d1d9)),
    };

    div()
        .id(("thread-item", ix))
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .py_1p5()
        .h(px(64.0))
        .overflow_hidden()
        .border_b_1()
        .border_color(rgb(0x21262d))
        .bg(bg)
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(badge_bg)
                        .text_color(badge_fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(item.badge.clone()),
                )
                .when_some(item.meta.clone(), |d, meta| {
                    d.child(div().text_color(rgb(0x768390)).child(meta))
                }),
        )
        .child(
            div()
                .text_color(rgb(0xe6ebf2))
                .overflow_hidden()
                .child(item.body.clone()),
        )
}
