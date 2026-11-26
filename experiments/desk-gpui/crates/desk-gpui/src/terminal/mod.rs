pub mod keys;
pub mod palette;

use std::ops::Range;
use std::sync::Arc;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode, point_to_viewport};
use alacritty_terminal::vte::ansi::{self, CursorShape};
use gpui::{
    App, Bounds, Context, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, PaintQuad, ParentElement, Pixels, Point, ScrollDelta, ScrollWheelEvent,
    ShapedLine, SharedString, StrikethroughStyle, Style, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, fill, font, point, prelude::*, px, relative, rgb,
    rgba, size,
};
use unicode_width::UnicodeWidthChar;

use crate::ime::{ImeComposition, offset_from_utf16, utf16_len};
use crate::terminal::keys::{format_paste, keystroke_to_pty_bytes};
use crate::terminal::palette::{
    cursor_hex_for, default_bg_for, default_fg_for, resolve_cell_colors_for_mode,
};
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, danger_pill_colors, panel_border,
    status_badge,
};

actions!(desk_terminal, [PasteClipboard]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalConnState {
    Disconnected,
    Connecting,
    Attached,
    Error(String),
}

impl TerminalConnState {
    pub fn label(&self) -> &str {
        match self {
            Self::Disconnected => "disconnected",
            Self::Connecting => "connecting",
            Self::Attached => "attached",
            Self::Error(_) => "error",
        }
    }
}

pub struct TerminalState {
    pub term: Term<VoidListener>,
    processor: ansi::Processor,
    pub cols: usize,
    pub rows: usize,
    pub ime: ImeComposition,
    pub pty_id: Option<String>,
    pub pid: Option<i64>,
    pub attached: bool,
    pub conn_state: TerminalConnState,
    pub exited_code: Option<Option<i32>>,
    pub total_output_bytes: usize,
}

impl TerminalState {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let config = Config {
            scrolling_history: 5_000,
            ..Config::default()
        };
        let term = Term::new(config, &TermSize::new(cols, rows), VoidListener);
        Self {
            term,
            processor: ansi::Processor::new(),
            cols,
            rows,
            ime: ImeComposition::new(),
            pty_id: None,
            pid: None,
            attached: false,
            conn_state: TerminalConnState::Disconnected,
            exited_code: None,
            total_output_bytes: 0,
        }
    }

    pub fn feed_output(&mut self, data: &str) {
        self.total_output_bytes += data.len();
        self.processor.advance(&mut self.term, data.as_bytes());
    }

    pub fn reset_terminal(&mut self) {
        let config = Config {
            scrolling_history: 5_000,
            ..Config::default()
        };
        self.term = Term::new(config, &TermSize::new(self.cols, self.rows), VoidListener);
        self.processor = ansi::Processor::new();
        self.ime.cancel_composition();
        self.exited_code = None;
        self.total_output_bytes = 0;
    }

    pub fn resize(&mut self, cols: usize, rows: usize) -> bool {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return false;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(TermSize::new(cols, rows));
        true
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    #[cfg(test)]
    pub fn visible_text(&self) -> String {
        let content = self.term.renderable_content();
        let mut lines = vec![vec![' '; self.cols]; self.rows];
        for indexed in content.display_iter {
            if indexed.cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                || indexed.cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            if let Some(vp) = point_to_viewport(content.display_offset, indexed.point)
                && vp.line < self.rows
                && vp.column.0 < self.cols
            {
                lines[vp.line][vp.column.0] = indexed.cell.c;
            }
        }
        lines
            .into_iter()
            .map(|row| row.into_iter().collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub type InputSender = Arc<dyn Fn(String) + Send + Sync>;
pub type ResizeSender = Arc<dyn Fn(u16, u16) + Send + Sync>;
pub type RetryHandler = Arc<dyn Fn() + Send + Sync>;

pub struct TerminalPane {
    pub focus_handle: FocusHandle,
    pub state: TerminalState,
    pub theme_mode: ThemeMode,
    pub font: Font,
    pub font_size: Pixels,
    pub cell_width: Pixels,
    pub line_height: Pixels,
    pub last_bounds: Option<Bounds<Pixels>>,
    pub on_input: InputSender,
    pub on_resize: ResizeSender,
    pub on_retry: RetryHandler,
    scroll_pixel_accum: f32,
}

impl TerminalPane {
    pub fn new(
        cx: &mut Context<Self>,
        on_input: InputSender,
        on_resize: ResizeSender,
        on_retry: RetryHandler,
    ) -> Self {
        let mut mono = font(crate::theme::MONO_FONT_FAMILY);
        mono.features = FontFeatures::disable_ligatures();
        Self {
            focus_handle: cx.focus_handle(),
            state: TerminalState::new(100, 30),
            theme_mode: ThemeMode::Dark,
            font: mono,
            font_size: px(13.0),
            cell_width: px(7.8),
            line_height: px(18.0),
            last_bounds: None,
            on_input,
            on_resize,
            on_retry,
            scroll_pixel_accum: 0.0,
        }
    }

    pub fn send_pty_text(&self, text: &str) {
        if !text.is_empty() {
            (self.on_input)(text.to_string());
        }
    }

    fn send_pty_bytes(&self, bytes: &[u8]) {
        if let Ok(text) = std::str::from_utf8(bytes) {
            self.send_pty_text(text);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Printable text (ASCII, Space, Korean IME) must flow solely through
        // `EntityInputHandler`; forwarding `key_char` here causes double-typing
        // and leaks raw jamo before macOS IME composes it.
        let mode = self.state.mode();
        if let Some(bytes) = keystroke_to_pty_bytes(&event.keystroke, mode) {
            if self.state.display_offset() > 0 {
                self.state.term.scroll_display(Scroll::Bottom);
            }
            if let Some(committed) = self.state.ime.unmark_text() {
                self.send_pty_text(&committed);
            }
            self.send_pty_bytes(&bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn on_paste(&mut self, _: &PasteClipboard, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let bracketed = self.state.mode().contains(TermMode::BRACKETED_PASTE);
            let payload = format_paste(&text, bracketed);
            self.send_pty_text(&payload);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y.round() as i32,
            ScrollDelta::Pixels(delta) => {
                self.scroll_pixel_accum += f32::from(delta.y);
                let step = f32::from(self.line_height).max(1.0);
                let lines = (self.scroll_pixel_accum / step).trunc() as i32;
                self.scroll_pixel_accum -= lines as f32 * step;
                lines
            }
        };
        if lines != 0 {
            self.state.scroll_lines(lines);
            cx.notify();
        }
    }

    fn cursor_viewport_coords(&self) -> (usize, usize) {
        let content = self.state.term.renderable_content();
        let row = (content.cursor.point.line.0 + content.display_offset as i32)
            .clamp(0, self.state.rows.saturating_sub(1) as i32) as usize;
        let col = content.cursor.point.column.0.min(self.state.cols.saturating_sub(1));
        (col, row)
    }

    fn update_grid_bounds(
        &mut self,
        bounds: Bounds<Pixels>,
        cell_width: Pixels,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.last_bounds = Some(bounds);
        self.cell_width = cell_width;
        self.line_height = line_height;
        let new_cols =
            ((f32::from(bounds.size.width) / f32::from(cell_width).max(1.0)).floor() as usize)
                .max(2);
        let new_rows =
            ((f32::from(bounds.size.height) / f32::from(line_height).max(1.0)).floor() as usize)
                .max(1);
        if self.state.resize(new_cols, new_rows) {
            (self.on_resize)(new_cols as u16, new_rows as u16);
            cx.notify();
        }
    }
}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TerminalPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state.ime.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.ime.selected_text_range(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.ime.marked_text_range()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(committed) = self.state.ime.unmark_text() {
            if self.state.display_offset() > 0 {
                self.state.term.scroll_display(Scroll::Bottom);
            }
            self.send_pty_text(&committed);
        }
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(committed) = self.state.ime.replace_text_in_range(range_utf16, text) {
            if self.state.display_offset() > 0 {
                self.state.term.scroll_display(Scroll::Bottom);
            }
            self.send_pty_text(&committed);
        }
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
        if !new_text.is_empty() && self.state.display_offset() > 0 {
            self.state.term.scroll_display(Scroll::Bottom);
        }
        self.state
            .ime
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (col, row) = self.cursor_viewport_coords();
        let marked = self.state.ime.marked_text();
        let start_u16 = range_utf16.start.min(utf16_len(marked));
        let end_u16 = range_utf16.end.min(utf16_len(marked)).max(start_u16);
        let prefix = &marked[..offset_from_utf16(marked, start_u16)];
        let slice = &marked[offset_from_utf16(marked, start_u16)..offset_from_utf16(marked, end_u16)];
        let prefix_cols = display_width(prefix);
        let slice_cols = display_width(slice).max(1);
        let x = element_bounds.left() + self.cell_width * (col + prefix_cols) as f32;
        let y = element_bounds.top() + self.line_height * row as f32;
        Some(Bounds::new(
            point(x, y),
            size(self.cell_width * slice_cols as f32, self.line_height),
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

fn display_width(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

struct PositionedShapedLine {
    origin: Point<Pixels>,
    line: ShapedLine,
}

struct TerminalPrepaint {
    bg_quads: Vec<PaintQuad>,
    text_lines: Vec<PositionedShapedLine>,
    overlay_quads: Vec<PaintQuad>,
}

struct TerminalElement {
    pane: Entity<TerminalPane>,
}

impl IntoElement for TerminalElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (base_font, font_size) = {
            let pane = self.pane.read(cx);
            (pane.font.clone(), pane.font_size)
        };
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&base_font);
        let cell_width = text_system
            .advance(font_id, font_size, 'M')
            .map(|s| s.width)
            .unwrap_or(px(7.8))
            .max(px(4.0));
        let line_height = (font_size * 1.4).round();

        self.pane.update(cx, |pane, cx| {
            pane.update_grid_bounds(bounds, cell_width, line_height, cx);
        });

        let pane = self.pane.read(cx);
        let theme_mode = pane.theme_mode;
        let palette = ThemePalette::for_mode(theme_mode);
        let state = &pane.state;
        let rows = state.rows;
        let cols = state.cols;
        let default_background = default_bg_for(theme_mode);
        let default_foreground = default_fg_for(theme_mode);
        let cursor_hex = cursor_hex_for(theme_mode);

        #[derive(Clone)]
        struct CellRender {
            ch: char,
            fg: Hsla,
            bg: Hsla,
            bold: bool,
            italic: bool,
            underline: bool,
            strike: bool,
            wide: bool,
            skip: bool,
        }

        let mut grid_rows: Vec<Vec<CellRender>> = vec![
            vec![
                CellRender {
                    ch: ' ',
                    fg: default_foreground,
                    bg: default_background,
                    bold: false,
                    italic: false,
                    underline: false,
                    strike: false,
                    wide: false,
                    skip: false,
                };
                cols
            ];
            rows
        ];

        let content = state.term.renderable_content();
        let cursor = content.cursor;
        let display_offset = content.display_offset;
        let show_cursor = content.mode.contains(TermMode::SHOW_CURSOR)
            && display_offset == 0
            && cursor.shape != CursorShape::Hidden;

        for indexed in content.display_iter {
            let Some(vp) = point_to_viewport(display_offset, indexed.point) else {
                continue;
            };
            if vp.line >= rows || vp.column.0 >= cols {
                continue;
            }
            let flags = indexed.cell.flags;
            let (fg, bg) = resolve_cell_colors_for_mode(
                indexed.cell.fg,
                indexed.cell.bg,
                flags,
                content.colors,
                theme_mode,
            );
            let skip = flags.contains(Flags::WIDE_CHAR_SPACER)
                || flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
            grid_rows[vp.line][vp.column.0] = CellRender {
                ch: indexed.cell.c,
                fg,
                bg,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                strike: flags.contains(Flags::STRIKEOUT),
                wide: flags.contains(Flags::WIDE_CHAR),
                skip,
            };
        }

        let mut bg_quads = Vec::new();
        let mut text_lines = Vec::new();
        let mut overlay_quads = Vec::new();

        for (row_ix, row_cells) in grid_rows.iter().enumerate() {
            let y = bounds.top() + line_height * row_ix as f32;

            let mut bg_start_col: Option<(usize, Hsla)> = None;
            for (col_ix, cell) in row_cells.iter().enumerate() {
                let needs_bg = cell.bg != default_background;
                match (bg_start_col, needs_bg) {
                    (Some((_start, color)), true) if color == cell.bg => {}
                    (Some((start, color)), _) => {
                        bg_quads.push(fill(
                            Bounds::new(
                                point(bounds.left() + cell_width * start as f32, y),
                                size(cell_width * (col_ix - start) as f32, line_height),
                            ),
                            color,
                        ));
                        bg_start_col = needs_bg.then_some((col_ix, cell.bg));
                    }
                    (None, true) => bg_start_col = Some((col_ix, cell.bg)),
                    (None, false) => {}
                }
            }
            if let Some((start, color)) = bg_start_col {
                bg_quads.push(fill(
                    Bounds::new(
                        point(bounds.left() + cell_width * start as f32, y),
                        size(cell_width * (cols - start) as f32, line_height),
                    ),
                    color,
                ));
            }

            let mut col_ix = 0;
            while col_ix < cols {
                let cell = &row_cells[col_ix];
                if cell.skip || (cell.ch == ' ' && !cell.underline && !cell.strike) {
                    col_ix += 1;
                    continue;
                }

                let start_col = col_ix;
                if cell.wide {
                    let mut text = String::new();
                    text.push(cell.ch);
                    let run = TextRun {
                        len: text.len(),
                        font: styled_font(&base_font, cell.bold, cell.italic),
                        color: cell.fg,
                        background_color: None,
                        underline: cell.underline.then_some(UnderlineStyle {
                            color: Some(cell.fg),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        strikethrough: cell.strike.then_some(StrikethroughStyle {
                            color: Some(cell.fg),
                            thickness: px(1.0),
                        }),
                    };
                    let shaped = text_system.shape_line(
                        text.into(),
                        font_size,
                        &[run],
                        Some(cell_width * 2.0),
                    );
                    text_lines.push(PositionedShapedLine {
                        origin: point(bounds.left() + cell_width * start_col as f32, y),
                        line: shaped,
                    });
                    col_ix += 1;
                    continue;
                }

                let mut text = String::new();
                let mut runs: Vec<TextRun> = Vec::new();
                while col_ix < cols {
                    let cur = &row_cells[col_ix];
                    if cur.skip || cur.wide {
                        break;
                    }
                    if cur.ch == ' ' && !cur.underline && !cur.strike {
                        break;
                    }
                    let start_byte = text.len();
                    text.push(cur.ch);
                    let byte_len = text.len() - start_byte;
                    let cur_font = styled_font(&base_font, cur.bold, cur.italic);
                    let underline = cur.underline.then_some(UnderlineStyle {
                        color: Some(cur.fg),
                        thickness: px(1.0),
                        wavy: false,
                    });
                    let strikethrough = cur.strike.then_some(StrikethroughStyle {
                        color: Some(cur.fg),
                        thickness: px(1.0),
                    });

                    if let Some(last) = runs.last_mut()
                        && last.color == cur.fg
                        && last.font == cur_font
                        && last.underline == underline
                        && last.strikethrough == strikethrough
                    {
                        last.len += byte_len;
                    } else {
                        runs.push(TextRun {
                            len: byte_len,
                            font: cur_font,
                            color: cur.fg,
                            background_color: None,
                            underline,
                            strikethrough,
                        });
                    }
                    col_ix += 1;
                }

                if !text.is_empty() {
                    let shaped = text_system.shape_line(
                        text.into(),
                        font_size,
                        &runs,
                        Some(cell_width),
                    );
                    text_lines.push(PositionedShapedLine {
                        origin: point(bounds.left() + cell_width * start_col as f32, y),
                        line: shaped,
                    });
                }
            }
        }

        let (cursor_col, cursor_row) = pane.cursor_viewport_coords();
        let cursor_x = bounds.left() + cell_width * cursor_col as f32;
        let cursor_y = bounds.top() + line_height * cursor_row as f32;
        let is_focused = pane.focus_handle.is_focused(window);

        let marked = state.ime.marked_text();
        if !marked.is_empty() {
            let preedit_cols = display_width(marked).max(1);
            let preedit_width = cell_width * preedit_cols as f32;
            bg_quads.push(fill(
                Bounds::new(point(cursor_x, cursor_y), size(preedit_width, line_height)),
                rgba(palette.ime_bg),
            ));

            let mut x_cursor = cursor_x;
            for ch in marked.chars() {
                let w = ch.width().unwrap_or(1).max(1);
                let s: SharedString = ch.to_string().into();
                let run = TextRun {
                    len: s.len(),
                    font: base_font.clone(),
                    color: rgb(palette.fg).into(),
                    background_color: None,
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(cursor_hex).into()),
                        thickness: px(2.0),
                        wavy: false,
                    }),
                    strikethrough: None,
                };
                let shaped = text_system.shape_line(
                    s,
                    font_size,
                    &[run],
                    Some(cell_width * w as f32),
                );
                text_lines.push(PositionedShapedLine {
                    origin: point(x_cursor, cursor_y),
                    line: shaped,
                });
                x_cursor += cell_width * w as f32;
            }
            overlay_quads.push(fill(
                Bounds::new(
                    point(x_cursor - px(1.0), cursor_y + px(1.0)),
                    size(px(2.0), line_height - px(2.0)),
                ),
                rgb(cursor_hex),
            ));
        } else if show_cursor {
            let cursor_color: Hsla = if is_focused {
                rgba((cursor_hex << 8) | 0x99).into()
            } else {
                rgba((cursor_hex << 8) | 0x44).into()
            };
            match cursor.shape {
                CursorShape::Underline => {
                    overlay_quads.push(fill(
                        Bounds::new(
                            point(cursor_x, cursor_y + line_height - px(2.0)),
                            size(cell_width, px(2.0)),
                        ),
                        rgb(cursor_hex),
                    ));
                }
                CursorShape::Beam => {
                    overlay_quads.push(fill(
                        Bounds::new(point(cursor_x, cursor_y), size(px(2.0), line_height)),
                        rgb(cursor_hex),
                    ));
                }
                _ => {
                    overlay_quads.push(fill(
                        Bounds::new(point(cursor_x, cursor_y), size(cell_width, line_height)),
                        cursor_color,
                    ));
                }
            }
        }

        TerminalPrepaint {
            bg_quads,
            text_lines,
            overlay_quads,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, line_height, bg_color) = {
            let pane = self.pane.read(cx);
            (
                pane.focus_handle.clone(),
                pane.line_height,
                default_bg_for(pane.theme_mode),
            )
        };
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.pane.clone()),
            cx,
        );

        window.paint_quad(fill(bounds, bg_color));
        for quad in prepaint.bg_quads.drain(..) {
            window.paint_quad(quad);
        }
        for item in prepaint.text_lines.drain(..) {
            let _ = item.line.paint(item.origin, line_height, window, cx);
        }
        for quad in prepaint.overlay_quads.drain(..) {
            window.paint_quad(quad);
        }
    }
}

fn styled_font(base: &Font, bold: bool, italic: bool) -> Font {
    let mut f = base.clone();
    if bold {
        f.weight = FontWeight::BOLD;
    }
    if italic {
        f.style = FontStyle::Italic;
    }
    f
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let pty_id_label = self
            .state
            .pty_id
            .clone()
            .unwrap_or_else(|| "none".to_string());
        let pid_label = self
            .state
            .pid
            .map(|p| p.to_string())
            .unwrap_or_else(|| "-".to_string());
        let attached_label = if self.state.attached { "true" } else { "false" };
        let conn_label = self.state.conn_state.label().to_string();
        let is_alt = self.state.mode().contains(TermMode::ALT_SCREEN);
        let scroll_offset = self.state.display_offset();
        let on_retry = self.on_retry.clone();

        let status_spec = match &self.state.conn_state {
            TerminalConnState::Attached => StatusBadgeSpec {
                glyph: "✓",
                label: "연결됨",
                tone: StatusTone::Done,
            },
            TerminalConnState::Connecting => StatusBadgeSpec {
                glyph: "◐",
                label: "연결 중",
                tone: StatusTone::Running,
            },
            TerminalConnState::Disconnected => StatusBadgeSpec {
                glyph: "•",
                label: "대기",
                tone: StatusTone::Idle,
            },
            TerminalConnState::Error(_) => StatusBadgeSpec {
                glyph: "⊘",
                label: "오류",
                tone: StatusTone::Failed,
            },
        };
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut root = div()
            .id("terminal-pane")
            .key_context("TerminalPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1p5()
                    .bg(rgb(palette.s1))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(rgb(palette.fg))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Terminal"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.fg3))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .child(format!("ptyId:{pty_id_label}")),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.fg3))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .child(format!("pid:{pid_label}")),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.fg4))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .child(format!("attached:{attached_label}")),
                            )
                            .when(is_alt, |d| {
                                d.child(status_badge(
                                    palette,
                                    StatusBadgeSpec {
                                        glyph: "▣",
                                        label: "ALT",
                                        tone: StatusTone::Human,
                                    },
                                ))
                            })
                            .when(scroll_offset > 0, |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(palette.tint_bg(palette.needs))
                                        .border_1()
                                        .border_color(palette.tint_border(palette.needs))
                                        .text_color(rgb(palette.needs))
                                        .child(format!("+{scroll_offset} lines")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(rgb(palette.fg4)).child(conn_label))
                            .child(status_badge(palette, status_spec)),
                    ),
            );

        if let TerminalConnState::Error(err_msg) = &self.state.conn_state {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .child(
                        div()
                            .text_color(danger_fg)
                            .child(format!("PTY attach error: {err_msg}")),
                    )
                    .child(
                        div()
                            .id("pty-retry-btn")
                            .px_2p5()
                            .py_0p5()
                            .rounded_md()
                            .bg(rgb(palette.action_bg))
                            .text_color(rgb(palette.action_fg))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_retry();
                            })
                            .child("Retry"),
                    ),
            );
        }

        if let Some(exit_code) = self.state.exited_code {
            let code_str = exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "null".to_string());
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .bg(palette.tint_bg(palette.needs))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_xs()
                    .text_color(rgb(palette.needs))
                    .child(format!("[process exited ({code_str})]")),
            );
        }

        root.child(
            div()
                .flex_1()
                .size_full()
                .p_1p5()
                .overflow_hidden()
                .child(TerminalElement {
                    pane: cx.entity().clone(),
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_ansi_colors_attributes_and_alt_screen() {
        let mut term = TerminalState::new(40, 6);
        term.feed_output("\x1b[1;31mERR\x1b[0m \x1b[38;2;10;200;100mOK\x1b[0m\r\n");
        let text = term.visible_text();
        assert!(text.contains("ERR OK"));

        term.feed_output("\x1b[?1049h\x1b[2J\x1b[HALT_SCREEN_BODY");
        assert!(term.mode().contains(TermMode::ALT_SCREEN));
        assert!(term.visible_text().contains("ALT_SCREEN_BODY"));

        term.feed_output("\x1b[?1049l");
        assert!(!term.mode().contains(TermMode::ALT_SCREEN));
        assert!(term.visible_text().contains("ERR OK"));
    }

    #[test]
    fn resizes_and_scrolls_history() {
        let mut term = TerminalState::new(30, 4);
        assert!(!term.resize(30, 4));
        assert!(term.resize(50, 5));
        for i in 0..20 {
            term.feed_output(&format!("line-{i}\r\n"));
        }
        assert_eq!(term.display_offset(), 0);
        term.scroll_lines(5);
        assert!(term.display_offset() > 0);
    }
}
