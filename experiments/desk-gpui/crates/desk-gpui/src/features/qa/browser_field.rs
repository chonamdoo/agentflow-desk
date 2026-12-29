use crate::theme::{component_size, space};
use std::ops::Range;

use desk_protocol::secret_requests::wipe_string;
use gpui::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Pixels, Point, Render, ShapedLine,
    SharedString, UTF16Selection, Window, canvas, div, fill, point, prelude::*, px, rgb, rgba,
    size,
};

use crate::composer::{
    ComposerBuffer, MAX_SINGLE_LINE_CANVAS_BYTES, build_composer_text_runs,
    clamp_single_line_canvas_text,
};
use crate::theme::{ThemeMode, ThemePalette, radius, type_scale};

pub struct FieldSubmitted;

pub struct BrowserField {
    buffer: ComposerBuffer,
    focus: FocusHandle,
    element_id: SharedString,
    placeholder: &'static str,
    theme: ThemeMode,
    layout: Option<FieldLayout>,
}

#[derive(Clone)]
struct FieldLayout {
    line: ShapedLine,
    origin: Point<Pixels>,
}

impl BrowserField {
    pub fn new(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            buffer: ComposerBuffer::new(),
            focus: cx.focus_handle(),
            element_id: "qa-browser-field".into(),
            placeholder,
            theme: ThemeMode::Dark,
            layout: None,
        }
    }

    pub fn with_id(mut self, id: impl Into<SharedString>) -> Self {
        self.element_id = id.into();
        self
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text() != text {
            self.buffer.select_all();
            self.buffer.replace_text_in_range(None, text);
            cx.notify();
        }
    }

    pub fn clear_and_wipe(&mut self, cx: &mut Context<Self>) {
        self.buffer.wipe();
        self.layout = None;
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn sync_theme(&mut self, theme: ThemeMode) {
        self.theme = theme;
    }

    pub fn set_placeholder(&mut self, placeholder: &'static str, cx: &mut Context<Self>) {
        self.placeholder = placeholder;
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn is_composing(&self) -> bool {
        self.buffer.is_composing()
    }

    pub(crate) fn run_shortcut(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.buffer.is_composing() {
            return false;
        }
        match key {
            "a" => self.buffer.select_all(),
            "c" | "x" => {
                if let Some(text) = self.buffer.selected_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if key == "x" {
                        self.buffer.backspace();
                    }
                }
            }
            "v" => {
                let entries = cx
                    .read_from_clipboard()
                    .into_iter()
                    .flat_map(ClipboardItem::into_entries);
                for entry in entries {
                    if let ClipboardEntry::String(copied) = entry {
                        let mut text = copied.into_text();
                        self.replace_text_in_range(None, &text, window, cx);
                        wipe_string(&mut text);
                    }
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.is_composing() {
            return;
        }
        let stroke = &event.keystroke;
        if stroke.modifiers.secondary() {
            if !self.run_shortcut(stroke.key.as_str(), window, cx) {
                return;
            }
        } else {
            match stroke.key.as_str() {
                "enter" => cx.emit(FieldSubmitted),
                "backspace" => {
                    self.buffer.backspace();
                }
                "delete" => {
                    self.buffer.delete();
                }
                "left" => self.buffer.move_left(),
                "right" => self.buffer.move_right(),
                "home" => self.buffer.move_home(),
                "end" => self.buffer.move_end(),
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl FieldLayout {
    fn paint(
        &self,
        selection: Range<usize>,
        focused: bool,
        palette: &'static ThemePalette,
        window: &mut Window,
        cx: &mut App,
    ) {
        let start = self.origin.x + self.line.x_for_index(selection.start);
        let end = self.origin.x + self.line.x_for_index(selection.end);
        if focused && !selection.is_empty() {
            window.paint_quad(fill(
                Bounds::new(
                    point(start, self.origin.y),
                    size(end - start, px(type_scale::LH_UI)),
                ),
                rgba(palette.ime_bg),
            ));
        }
        let _ = self
            .line
            .paint(self.origin, px(type_scale::LH_UI), window, cx);
        if focused && selection.is_empty() {
            window.paint_quad(fill(
                Bounds::new(
                    point(start, self.origin.y),
                    size(px(space::legacy::PX1), px(type_scale::LH_UI)),
                ),
                rgb(palette.term_cursor),
            ));
        }
    }
}

impl EventEmitter<FieldSubmitted> for BrowserField {}

impl Render for BrowserField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let focused = self.focus.is_focused(window);
        let is_placeholder = self.text().is_empty();
        let clamped = clamp_single_line_canvas_text(
            self.text(),
            self.buffer.selected_range(),
            self.buffer.marked_range(),
            MAX_SINGLE_LINE_CANVAS_BYTES,
        );
        let display: SharedString = if is_placeholder && !focused {
            self.placeholder.into()
        } else {
            clamped.text.as_ref().to_string().into()
        };
        let selected = clamped.selected;
        let runs = build_composer_text_runs(
            display.len(),
            is_placeholder,
            clamped.marked.as_ref(),
            palette,
            false,
        );
        let field = cx.entity();
        let measure_field = field.clone();
        div()
            .id(self.element_id.clone())
            .track_focus(&self.focus)
            .tab_stop(true)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus.focus(window);
                    if let Some(layout) = &this.layout {
                        let position = event.position.x - layout.origin.x;
                        let index = layout.line.closest_index_for_x(position);
                        this.buffer.set_cursor_utf8(index);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .flex_1()
            .min_w_0()
            .h(px(component_size::CONTROL_SM))
            .overflow_hidden()
            .rounded(px(radius::SM))
            .border_1()
            .border_color(if focused {
                palette.active_border()
            } else {
                rgba(palette.line2)
            })
            .bg(rgb(palette.sunk))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let line = window.text_system().shape_line(
                            display,
                            px(type_scale::UI),
                            &runs,
                            None,
                        );
                        let caret = line.x_for_index(selected.end);
                        let offset = if focused {
                            (caret - bounds.size.width + px(space::legacy::PX9)).max(px(0.0))
                        } else {
                            px(0.0)
                        };
                        let text_y = (bounds.size.height - px(type_scale::LH_UI)) / 2.0;
                        let origin = point(
                            bounds.left() + px(space::S1_5U) - offset,
                            bounds.top() + text_y,
                        );
                        let layout = FieldLayout { line, origin };
                        measure_field.update(cx, |this, _| this.layout = Some(layout.clone()));
                        layout
                    },
                    move |bounds, layout, window, cx| {
                        let focus = field.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, field.clone()),
                            cx,
                        );
                        let selection = {
                            let f = field.read(cx);
                            clamp_single_line_canvas_text(
                                f.text(),
                                f.buffer.selected_range(),
                                None,
                                MAX_SINGLE_LINE_CANVAS_BYTES,
                            )
                            .selected
                        };
                        layout.paint(selection, focus.is_focused(window), palette, window, cx);
                    },
                )
                .size_full(),
            )
    }
}

impl EntityInputHandler for BrowserField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.buffer.text_for_range(range, adjusted)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut line = text.replace(['\r', '\n'], " ");
        self.buffer.replace_text_in_range(range, &line);
        wipe_string(&mut line);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.replace_and_mark_text_in_range(
            range,
            &text.replace(['\r', '\n'], " "),
            selection,
        );
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let caret = layout.origin.x + layout.line.x_for_index(self.buffer.selected_range().end);
        Some(Bounds::new(
            point(caret, layout.origin.y),
            size(px(space::legacy::PX1), element_bounds.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let index = layout
            .line
            .closest_index_for_x(position.x - layout.origin.x);
        Some(
            self.text()[..self
                .text()
                .floor_char_boundary(index.min(self.text().len()))]
                .encode_utf16()
                .count(),
        )
    }
}
