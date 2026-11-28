use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use desk_protocol::{FileAttachmentSource, ImageAttachmentSource, MessageAttachment};
use gpui::{
    App, Bounds, Context, Div, ElementId, FontWeight, Hsla, MouseButton, Pixels, Point, Rgba,
    Stateful, Task, TextRun, UnderlineStyle, Window, WrappedLine, div, prelude::*, px, rgb, rgba,
    size,
};
use unicode_width::UnicodeWidthChar;

use crate::icons::{IconName, icon_svg};
use crate::ime::{offset_from_utf16, utf16_len};
use crate::theme::{ThemePalette, radius};

pub const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(530);
pub const COMPOSER_MAX_HEIGHT_PX: f32 = 160.0;
pub const MAX_COMPOSER_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_COMPOSER_ATTACHMENTS: usize = 16;

#[derive(Default)]
pub struct CursorBlink {
    visible: bool,
    active: bool,
    generation: u64,
    task: Option<Task<()>>,
}

impl std::fmt::Debug for CursorBlink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CursorBlink")
            .field("visible", &self.visible)
            .field("active", &self.active)
            .field("generation", &self.generation)
            .finish()
    }
}

impl CursorBlink {
    pub fn stop(&mut self) {
        if self.active || self.visible {
            self.active = false;
            self.visible = false;
            self.generation = self.generation.wrapping_add(1);
            self.task = None;
        }
    }

    pub fn sync<V: 'static>(
        view: &mut V,
        accessor: fn(&mut V) -> &mut Self,
        should_blink: bool,
        cx: &mut Context<V>,
    ) -> bool {
        let state = accessor(view);
        if !should_blink {
            state.stop();
            return false;
        }
        if !state.active {
            Self::arm(view, accessor, cx);
        }
        accessor(view).visible
    }

    pub fn touch<V: 'static>(
        view: &mut V,
        accessor: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) {
        if accessor(view).active {
            Self::arm(view, accessor, cx);
        }
    }

    fn arm<V: 'static>(
        view: &mut V,
        accessor: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) {
        let state = accessor(view);
        state.active = true;
        state.visible = true;
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CURSOR_BLINK_INTERVAL).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        let blink = accessor(view);
                        if !blink.active || blink.generation != generation {
                            return false;
                        }
                        blink.visible = !blink.visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        accessor(view).task = Some(task);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComposerBuffer {
    text: String,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
}

impl ComposerBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked_range.clone()
    }

    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub fn text_for_range(
        &self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        *adjusted_range = Some(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    pub fn selected_text_range_utf16(&self) -> Range<usize> {
        self.range_to_utf16(&self.selected_range)
    }

    pub fn marked_text_range_utf16(&self) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|r| self.range_to_utf16(r))
    }

    pub fn unmark_text(&mut self) {
        if let Some(marked) = self.marked_range.take() {
            self.selected_range = marked.end..marked.end;
        }
    }

    pub fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) {
        let range = self.resolve_utf8_range(range_utf16);
        self.splice_text(range.clone(), new_text);
        let end = range.start + new_text.len();
        self.selected_range = end..end;
        self.marked_range = None;
    }

    pub fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) {
        let range = self.resolve_utf8_range(range_utf16);
        self.splice_text(range.clone(), new_text);

        if new_text.is_empty() {
            self.marked_range = None;
            self.selected_range = range.start..range.start;
            return;
        }

        let marked_end = range.start + new_text.len();
        self.marked_range = Some(range.start..marked_end);

        self.selected_range = match new_selected_range_utf16 {
            Some(rel) => {
                let slice = &self.text[range.start..marked_end];
                let s = range.start + offset_from_utf16(slice, rel.start.min(utf16_len(slice)));
                let e = range.start + offset_from_utf16(slice, rel.end.min(utf16_len(slice)));
                s..e.max(s)
            }
            None => marked_end..marked_end,
        };
    }

    pub fn insert_newline(&mut self) {
        self.unmark_text();
        let range = self.selected_range.clone();
        self.splice_text(range.clone(), "\n");
        let end = range.start + 1;
        self.selected_range = end..end;
    }

    pub fn backspace(&mut self) -> bool {
        if self.is_composing() {
            return false;
        }
        if !self.selected_range.is_empty() {
            let range = self.selected_range.clone();
            self.splice_text(range.clone(), "");
            self.selected_range = range.start..range.start;
            return true;
        }
        let cursor = self.selected_range.start;
        if cursor == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.text, cursor);
        self.splice_text(prev..cursor, "");
        self.selected_range = prev..prev;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.is_composing() {
            return false;
        }
        if !self.selected_range.is_empty() {
            let range = self.selected_range.clone();
            self.splice_text(range.clone(), "");
            self.selected_range = range.start..range.start;
            return true;
        }
        let cursor = self.selected_range.start;
        if cursor >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, cursor);
        self.splice_text(cursor..next, "");
        self.selected_range = cursor..cursor;
        true
    }

    pub fn move_left(&mut self) {
        self.unmark_text();
        let pos = if !self.selected_range.is_empty() {
            self.selected_range.start
        } else {
            prev_char_boundary(&self.text, self.selected_range.start)
        };
        self.selected_range = pos..pos;
    }

    pub fn move_right(&mut self) {
        self.unmark_text();
        let pos = if !self.selected_range.is_empty() {
            self.selected_range.end
        } else {
            next_char_boundary(&self.text, self.selected_range.end)
        };
        self.selected_range = pos..pos;
    }

    pub fn move_home(&mut self) {
        self.unmark_text();
        self.selected_range = 0..0;
    }

    pub fn move_end(&mut self) {
        self.unmark_text();
        let end = self.text.len();
        self.selected_range = end..end;
    }

    pub fn set_cursor_utf8(&mut self, byte_offset: usize) {
        let clamped = floor_char_boundary(&self.text, byte_offset);
        self.marked_range = None;
        self.selected_range = clamped..clamped;
    }

    pub fn select_all(&mut self) {
        self.unmark_text();
        self.selected_range = 0..self.text.len();
    }

    pub fn selected_text(&self) -> Option<String> {
        let start = self.text.floor_char_boundary(self.selected_range.start.min(self.text.len()));
        let end = self.text.floor_char_boundary(self.selected_range.end.min(self.text.len()));
        if start >= end {
            None
        } else {
            Some(self.text[start..end].to_string())
        }
    }

    pub fn take_for_send(&mut self) -> Option<String> {
        self.unmark_text();
        if self.text.trim().is_empty() {
            return None;
        }
        let out = std::mem::take(&mut self.text);
        self.selected_range = 0..0;
        self.marked_range = None;
        Some(out)
    }

    pub fn clone_for_send(&mut self) -> Option<String> {
        self.unmark_text();
        if self.text.trim().is_empty() {
            return None;
        }
        Some(self.text.clone())
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.selected_range = 0..0;
        self.marked_range = None;
    }

    pub fn restore_if_empty(&mut self, draft: &str) {
        if self.text.trim().is_empty() && !draft.trim().is_empty() {
            self.text = draft.to_string();
            let end = self.text.len();
            self.selected_range = end..end;
            self.marked_range = None;
        }
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = offset_to_utf16(&self.text, range.start.min(self.text.len()));
        let end = offset_to_utf16(&self.text, range.end.min(self.text.len()));
        start..end.max(start)
    }

    pub fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let total = utf16_len(&self.text);
        let start = offset_from_utf16(&self.text, range_utf16.start.min(total));
        let end = offset_from_utf16(&self.text, range_utf16.end.min(total).max(range_utf16.start.min(total)));
        start..end
    }

    fn resolve_utf8_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone())
    }

    fn splice_text(&mut self, range: Range<usize>, replacement: &str) {
        let start = self
            .text
            .floor_char_boundary(range.start.min(self.text.len()));
        let end = self
            .text
            .floor_char_boundary(range.end.min(self.text.len()).max(start));
        self.text.replace_range(start..end, replacement);
    }
}

pub fn floor_char_boundary(s: &str, byte_offset: usize) -> usize {
    let mut idx = byte_offset.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn offset_to_utf16(s: &str, utf8_offset: usize) -> usize {
    let clamped = floor_char_boundary(s, utf8_offset);
    s[..clamped].encode_utf16().count()
}

fn prev_char_boundary(s: &str, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    s[..offset.min(s.len())]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn next_char_boundary(s: &str, offset: usize) -> usize {
    let clamped = offset.min(s.len());
    if clamped >= s.len() {
        return s.len();
    }
    clamped + s[clamped..].chars().next().map(|c| c.len_utf8()).unwrap_or(0)
}

pub fn build_composer_text_runs(
    display_len: usize,
    is_placeholder: bool,
    marked: Option<&Range<usize>>,
    palette: &'static ThemePalette,
    disabled: bool,
) -> Vec<TextRun> {
    let font = gpui::font(".SystemUIFont");
    let base_color = if is_placeholder || disabled {
        rgb(palette.fg4).into()
    } else {
        rgb(palette.fg).into()
    };

    if is_placeholder {
        return vec![TextRun {
            len: display_len,
            font,
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }

    let Some(marked_range) = marked else {
        return vec![TextRun {
            len: display_len,
            font,
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    };

    let m_start = marked_range.start.min(display_len);
    let m_end = marked_range.end.min(display_len).max(m_start);
    let mut runs = Vec::new();

    if m_start > 0 {
        runs.push(TextRun {
            len: m_start,
            font: font.clone(),
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    if m_end > m_start {
        runs.push(TextRun {
            len: m_end - m_start,
            font: font.clone(),
            color: rgb(palette.fg).into(),
            background_color: Some(rgba(palette.ime_bg).into()),
            underline: Some(UnderlineStyle {
                color: Some(rgb(palette.term_cursor).into()),
                thickness: px(2.0),
                wavy: false,
            }),
            strikethrough: None,
        });
    }
    if display_len > m_end {
        runs.push(TextRun {
            len: display_len - m_end,
            font,
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    if runs.is_empty() {
        runs.push(TextRun {
            len: display_len,
            font: gpui::font(".SystemUIFont"),
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    runs
}

pub fn compute_wrapped_caret(
    text: &str,
    cursor_utf8: usize,
    lines: &[WrappedLine],
    origin: Point<Pixels>,
    line_height: Pixels,
) -> Point<Pixels> {
    if text.is_empty() {
        return origin;
    }
    if lines.is_empty() {
        let (row, col) = compute_soft_wrapped_caret_coords(text, cursor_utf8, 48);
        return gpui::point(
            origin.x + px((col as f32) * 7.5),
            origin.y + line_height * (row as f32),
        );
    }
    let clamped = text.floor_char_boundary(cursor_utf8.min(text.len()));
    let mut byte_offset = 0usize;
    let mut y = origin.y;

    for (segment, line) in text.split('\n').zip(lines.iter()) {
        let seg_end = byte_offset + segment.len();
        if clamped >= byte_offset && clamped <= seg_end {
            let local = (clamped - byte_offset).min(line.len());
            let rel = line
                .position_for_index(local, line_height)
                .unwrap_or_else(|| gpui::point(px(0.0), px(0.0)));
            return gpui::point(origin.x + rel.x, y + rel.y);
        }
        y += line.size(line_height).height;
        byte_offset = seg_end + 1;
    }

    let last_y = y - line_height;
    gpui::point(origin.x, last_y.max(origin.y))
}

#[allow(clippy::too_many_arguments)]
pub fn paint_wrapped_selection(
    text: &str,
    selected: &Range<usize>,
    lines: &[WrappedLine],
    origin_x: Pixels,
    start_y: Pixels,
    wrap_width: Pixels,
    line_height: Pixels,
    color: Rgba,
    window: &mut Window,
) {
    if text.is_empty() || lines.is_empty() || selected.start >= selected.end {
        return;
    }
    let sel_start = text.floor_char_boundary(selected.start.min(text.len()));
    let sel_end = text.floor_char_boundary(selected.end.min(text.len()));
    if sel_start >= sel_end {
        return;
    }

    let mut byte_offset = 0usize;
    let mut y = start_y;

    for (segment, line) in text.split('\n').zip(lines.iter()) {
        let seg_end = byte_offset + segment.len();
        let line_sz = line.size(line_height);
        let max_line_w = line_sz.width.min(wrap_width).max(px(4.0));

        if sel_end >= byte_offset && sel_start <= seg_end {
            let local_start = sel_start.saturating_sub(byte_offset).min(line.len());
            let local_end = sel_end.saturating_sub(byte_offset).min(line.len());
            if local_start < local_end {
                let p0 = line
                    .position_for_index(local_start, line_height)
                    .unwrap_or_else(|| gpui::point(px(0.0), px(0.0)));
                let p1 = line
                    .position_for_index(local_end, line_height)
                    .unwrap_or_else(|| gpui::point(max_line_w, line_sz.height - line_height));

                let row_start = (f32::from(p0.y) / f32::from(line_height).max(1.0)).round() as usize;
                let row_end = (f32::from(p1.y) / f32::from(line_height).max(1.0)).round() as usize;

                if row_start == row_end {
                    let w = (p1.x - p0.x).max(px(4.0));
                    window.paint_quad(gpui::fill(
                        Bounds::new(gpui::point(origin_x + p0.x, y + p0.y), size(w, line_height)),
                        color,
                    ));
                } else {
                    for row in row_start..=row_end {
                        let row_y = y + line_height * (row as f32);
                        let (x0, x1) = if row == row_start {
                            (p0.x, max_line_w)
                        } else if row == row_end {
                            (px(0.0), p1.x)
                        } else {
                            (px(0.0), max_line_w)
                        };
                        let w = (x1 - x0).max(px(4.0));
                        window.paint_quad(gpui::fill(
                            Bounds::new(gpui::point(origin_x + x0, row_y), size(w, line_height)),
                            color,
                        ));
                    }
                }
            } else if segment.is_empty() && sel_start <= byte_offset && sel_end > seg_end {
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(origin_x, y), size(px(6.0), line_height)),
                    color,
                ));
            }
        }

        y += line_sz.height;
        byte_offset = seg_end + 1;
    }
}

pub fn clamp_composer_scroll(
    raw_caret_y: Pixels,
    content_height: Pixels,
    viewport_top: Pixels,
    viewport_bottom: Pixels,
    line_height: Pixels,
    current_scroll: Pixels,
) -> Pixels {
    let viewport_height = (viewport_bottom - viewport_top).max(line_height);
    let max_scroll = (content_height - viewport_height).max(px(0.0));
    let mut scroll = current_scroll.clamp(px(0.0), max_scroll);
    let visible_caret_y = raw_caret_y - scroll;
    if visible_caret_y < viewport_top {
        scroll = (raw_caret_y - viewport_top).max(px(0.0));
    } else if visible_caret_y + line_height > viewport_bottom {
        scroll = ((raw_caret_y + line_height) - viewport_bottom).min(max_scroll);
    }
    scroll.clamp(px(0.0), max_scroll)
}

pub fn soft_wrap_columns_for_width(wrap_width_px: f32, font_size_px: f32) -> usize {
    let cell_px = (font_size_px * 0.56).max(6.0);
    ((wrap_width_px.max(80.0)) / cell_px).floor().max(8.0) as usize
}

pub fn compute_soft_wrapped_caret_coords(
    text: &str,
    cursor_utf8: usize,
    max_cols: usize,
) -> (usize, usize) {
    let limit = max_cols.max(1);
    let clamped = text.floor_char_boundary(cursor_utf8.min(text.len()));
    let mut row = 0usize;
    let mut col = 0usize;

    for (idx, ch) in text.char_indices() {
        if idx >= clamped {
            break;
        }
        if ch == '\n' {
            row += 1;
            col = 0;
            continue;
        }
        let w = UnicodeWidthChar::width(ch).unwrap_or(1).max(1);
        if col > 0 && col + w > limit {
            row += 1;
            col = w;
        } else {
            col += w;
        }
    }

    (row, col)
}

pub fn measure_soft_wrapped_rows(text: &str, max_cols: usize) -> usize {
    if text.is_empty() {
        return 1;
    }
    let limit = max_cols.max(1);
    let mut total_rows = 0usize;
    for segment in text.split('\n') {
        let mut col = 0usize;
        let mut rows = 1usize;
        for ch in segment.chars() {
            let w = UnicodeWidthChar::width(ch).unwrap_or(1).max(1);
            if col > 0 && col + w > limit {
                rows += 1;
                col = w;
            } else {
                col += w;
            }
        }
        total_rows += rows;
    }
    total_rows.max(1)
}

pub fn estimate_wrapped_rows(
    text: &str,
    wrap_width_px: f32,
    font_size_px: f32,
    min_rows: usize,
    max_rows: usize,
) -> usize {
    let cols = soft_wrap_columns_for_width(wrap_width_px, font_size_px);
    measure_soft_wrapped_rows(text, cols).clamp(min_rows, max_rows.max(min_rows))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerAttachmentKind {
    Image,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerAttachment {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub kind: ComposerAttachmentKind,
    pub media_type: String,
}

impl ComposerAttachment {
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let meta = std::fs::metadata(path)
            .map_err(|err| format!("파일 정보를 읽지 못했습니다 ({}): {err}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or("attachment")
            .to_string();
        if meta.is_dir() {
            return Err(format!("폴더는 첨부할 수 없습니다: {name}"));
        }
        let size_bytes = meta.len();
        if size_bytes > MAX_COMPOSER_ATTACHMENT_BYTES {
            return Err(format!("20MB 이하 파일만 첨부할 수 있습니다: {name}"));
        }
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let (kind, media_type) = detect_attachment_kind_and_mime(&canonical);
        Ok(Self {
            path: canonical,
            name,
            size_bytes,
            kind,
            media_type: media_type.to_string(),
        })
    }
}

pub fn detect_attachment_kind_and_mime(path: &Path) -> (ComposerAttachmentKind, &'static str) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => (ComposerAttachmentKind::Image, "image/png"),
        "jpg" | "jpeg" => (ComposerAttachmentKind::Image, "image/jpeg"),
        "gif" => (ComposerAttachmentKind::Image, "image/gif"),
        "webp" => (ComposerAttachmentKind::Image, "image/webp"),
        "svg" => (ComposerAttachmentKind::File, "image/svg+xml"),
        "pdf" => (ComposerAttachmentKind::File, "application/pdf"),
        "txt" | "log" => (ComposerAttachmentKind::File, "text/plain"),
        "md" | "markdown" => (ComposerAttachmentKind::File, "text/markdown"),
        "json" => (ComposerAttachmentKind::File, "application/json"),
        "csv" => (ComposerAttachmentKind::File, "text/csv"),
        "html" | "htm" => (ComposerAttachmentKind::File, "text/html"),
        "css" => (ComposerAttachmentKind::File, "text/css"),
        "js" | "mjs" | "cjs" => (ComposerAttachmentKind::File, "text/javascript"),
        "ts" | "tsx" => (ComposerAttachmentKind::File, "text/typescript"),
        "rs" => (ComposerAttachmentKind::File, "text/x-rust"),
        "py" => (ComposerAttachmentKind::File, "text/x-python"),
        "xml" => (ComposerAttachmentKind::File, "application/xml"),
        "yaml" | "yml" => (ComposerAttachmentKind::File, "application/yaml"),
        "zip" => (ComposerAttachmentKind::File, "application/zip"),
        _ => (ComposerAttachmentKind::File, "application/octet-stream"),
    }
}

pub fn add_composer_attachments(
    existing: &mut Vec<ComposerAttachment>,
    paths: &[PathBuf],
) -> (usize, Vec<String>) {
    let mut added = 0usize;
    let mut errors = Vec::new();
    for path in paths {
        if existing.len() >= MAX_COMPOSER_ATTACHMENTS {
            errors.push(format!(
                "최대 {MAX_COMPOSER_ATTACHMENTS}개까지 첨부할 수 있습니다."
            ));
            break;
        }
        match ComposerAttachment::from_path(path) {
            Ok(att) => {
                if !existing.iter().any(|item| item.path == att.path) {
                    existing.push(att);
                    added += 1;
                }
            }
            Err(err) => errors.push(err),
        }
    }
    (added, errors)
}

pub fn remove_composer_attachment(existing: &mut Vec<ComposerAttachment>, path: &Path) -> bool {
    let before = existing.len();
    existing.retain(|item| item.path != path);
    existing.len() != before
}

pub fn format_attachment_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn truncate_attachment_name(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars || max_chars < 6 {
        return name.to_string();
    }
    if let Some(dot) = name.rfind('.') {
        let ext = &name[dot..];
        let ext_len = ext.chars().count();
        if ext_len > 1 && ext_len <= 8 && max_chars > ext_len + 3 {
            let keep = max_chars - ext_len - 1;
            let prefix: String = chars.iter().take(keep).collect();
            return format!("{prefix}…{ext}");
        }
    }
    let prefix: String = chars.iter().take(max_chars - 1).collect();
    format!("{prefix}…")
}

pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        let triple = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);

        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn build_protocol_attachments(
    attachments: &[ComposerAttachment],
) -> Result<Vec<MessageAttachment>, String> {
    let mut out = Vec::with_capacity(attachments.len());
    for att in attachments {
        let bytes = std::fs::read(&att.path)
            .map_err(|err| format!("첨부 파일을 읽지 못했습니다 ({}): {err}", att.name))?;
        if bytes.len() as u64 > MAX_COMPOSER_ATTACHMENT_BYTES {
            return Err(format!("20MB 이하 파일만 첨부할 수 있습니다: {}", att.name));
        }
        let encoded = encode_base64(&bytes);
        match att.kind {
            ComposerAttachmentKind::Image => out.push(MessageAttachment::Image {
                media_type: att.media_type.clone(),
                source: ImageAttachmentSource::Base64 { data: encoded },
                name: Some(att.name.clone()),
            }),
            ComposerAttachmentKind::File => out.push(MessageAttachment::File {
                path: att.name.clone(),
                name: Some(att.name.clone()),
                media_type: Some(att.media_type.clone()),
                source: Some(FileAttachmentSource::Base64 { data: encoded }),
            }),
        }
    }
    Ok(out)
}

pub fn compose_prompt_with_attachments(
    text: &str,
    attachments: &[ComposerAttachment],
) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() && attachments.is_empty() {
        return None;
    }
    if attachments.is_empty() {
        return Some(trimmed.to_string());
    }
    let refs: Vec<String> = attachments
        .iter()
        .map(|att| {
            let label = match att.kind {
                ComposerAttachmentKind::Image => "첨부 이미지",
                ComposerAttachmentKind::File => "첨부 파일",
            };
            format!("[{label}: {} ({})]", att.name, att.path.display())
        })
        .collect();
    let block = refs.join("\n");
    if trimmed.is_empty() {
        Some(format!("첨부한 파일을 확인해 주세요.\n\n{block}"))
    } else {
        Some(format!("{trimmed}\n\n{block}"))
    }
}

pub fn render_attachment_chips(
    id_prefix: &'static str,
    attachments: &[ComposerAttachment],
    palette: &'static ThemePalette,
    disabled: bool,
    on_remove: impl Fn(PathBuf, &mut Window, &mut App) + Clone + 'static,
) -> Option<Div> {
    if attachments.is_empty() {
        return None;
    }
    let mut strip = div()
        .w_full()
        .px(px(12.0))
        .pt(px(10.0))
        .pb(px(2.0))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));

    for (idx, att) in attachments.iter().enumerate() {
        let remove_path = att.path.clone();
        let remove_cb = on_remove.clone();
        let is_image = att.kind == ComposerAttachmentKind::Image;
        let kind_badge = if is_image {
            div()
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(radius::XS))
                .bg(palette.tint_bg(palette.ember))
                .text_size(px(9.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.ember))
                .child("IMG")
        } else {
            div()
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(
                    IconName::Folder,
                    12.0,
                    Hsla::from(rgb(palette.fg3)),
                ))
        };

        let mut pill = div()
            .id((id_prefix, idx))
            .max_w(px(260.0))
            .px(px(8.0))
            .py(px(4.5))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(kind_badge)
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .child(truncate_attachment_name(&att.name, 26)),
            )
            .child(
                div()
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(10.0))
                    .text_color(rgb(palette.fg4))
                    .whitespace_nowrap()
                    .child(format_attachment_size(att.size_bytes)),
            );

        if !disabled {
            pill = pill.child(
                div()
                    .id(ElementId::Name(format!("{id_prefix}-rm-{idx}").into()))
                    .size(px(18.0))
                    .rounded(px(radius::XS))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        remove_cb(remove_path.clone(), window, cx);
                    })
                    .child(icon_svg(
                        IconName::Close,
                        10.0,
                        Hsla::from(rgb(palette.fg3)),
                    )),
            );
        }

        strip = strip.child(pill);
    }

    Some(strip)
}

pub fn render_attach_button(
    id: &'static str,
    palette: &'static ThemePalette,
    disabled: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let shortcut = crate::theme::SHORTCUT_ATTACH_HINT;
    let mut btn = div()
        .id(id)
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if disabled {
            rgb(palette.fg4)
        } else {
            rgb(palette.fg2)
        })
        .whitespace_nowrap()
        .child(icon_svg(
            IconName::Plus,
            12.0,
            Hsla::from(rgb(if disabled {
                palette.fg4
            } else {
                palette.fg2
            })),
        ))
        .child("파일 추가")
        .child(
            div()
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(9.5))
                .text_color(rgb(palette.fg4))
                .child(shortcut),
        );

    if !disabled {
        btn = btn
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.s3)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                on_click(window, cx);
            });
    }
    btn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangul_composition_commit_and_enter_send() {
        let mut buf = ComposerBuffer::new();
        buf.replace_text_in_range(None, "안녕 ");
        assert_eq!(buf.text(), "안녕 ");

        buf.replace_and_mark_text_in_range(None, "ㅎ", Some(1..1));
        assert!(buf.is_composing());
        assert_eq!(buf.text(), "안녕 ㅎ");
        assert_eq!(buf.marked_text_range_utf16(), Some(3..4));

        buf.replace_and_mark_text_in_range(None, "하", Some(1..1));
        assert_eq!(buf.text(), "안녕 하");

        let sent = buf.take_for_send();
        assert_eq!(sent.as_deref(), Some("안녕 하"));
        assert_eq!(buf.text(), "");
        assert!(!buf.is_composing());
    }

    #[test]
    fn hangul_backspace_decomposition_and_plain_backspace() {
        let mut buf = ComposerBuffer::new();
        buf.replace_and_mark_text_in_range(None, "한", Some(1..1));
        assert!(!buf.backspace());

        buf.replace_and_mark_text_in_range(None, "하", Some(1..1));
        buf.replace_and_mark_text_in_range(None, "ㅎ", Some(1..1));
        buf.replace_and_mark_text_in_range(None, "", Some(0..0));
        assert!(!buf.is_composing());
        assert_eq!(buf.text(), "");

        buf.replace_text_in_range(None, "가나");
        assert!(buf.backspace());
        assert_eq!(buf.text(), "가");
    }

    #[test]
    fn shift_enter_newline_and_cursor_movement() {
        let mut buf = ComposerBuffer::new();
        buf.replace_text_in_range(None, "한글");
        buf.move_left();
        buf.insert_newline();
        assert_eq!(buf.text(), "한\n글");
        buf.move_home();
        buf.replace_text_in_range(None, "> ");
        buf.move_end();
        buf.replace_text_in_range(None, "!");
        assert_eq!(buf.text(), "> 한\n글!");
    }

    #[test]
    fn select_all_and_selected_text_preserve_multibyte_korean() {
        let mut buf = ComposerBuffer::new();
        buf.replace_text_in_range(None, "안녕하세요 AgentFlow");
        assert_eq!(buf.selected_text(), None);
        buf.select_all();
        assert_eq!(buf.selected_text().as_deref(), Some("안녕하세요 AgentFlow"));
    }

    #[test]
    fn windows_tsf_explicit_utf16_ranges_compose_and_commit_korean_safely() {
        let mut buf = ComposerBuffer::new();
        buf.replace_text_in_range(None, "안녕 😀 ");
        let base_utf16 = utf16_len(buf.text());
        assert_eq!(base_utf16, 6);

        buf.replace_and_mark_text_in_range(Some(base_utf16..base_utf16), "ㅎ", Some(1..1));
        assert_eq!(buf.text(), "안녕 😀 ㅎ");
        assert_eq!(buf.marked_text_range_utf16(), Some(6..7));

        buf.replace_and_mark_text_in_range(Some(6..7), "한", Some(1..1));
        assert_eq!(buf.text(), "안녕 😀 한");
        assert_eq!(buf.marked_text_range_utf16(), Some(6..7));

        buf.replace_text_in_range(Some(6..7), "한글");
        assert_eq!(buf.text(), "안녕 😀 한글");
        assert!(!buf.is_composing());
        assert_eq!(buf.selected_text_range_utf16(), 8..8);
    }

    #[test]
    fn wrapped_lines_and_caret_track_long_korean_and_english_text() {
        let long_en = "The quick brown fox jumps over the lazy dog repeatedly in the composer.";
        assert!(measure_soft_wrapped_rows(long_en, 24) >= 3);
        let (row_end, col_end) = compute_soft_wrapped_caret_coords(long_en, long_en.len(), 24);
        assert!(row_end >= 2);
        assert!(col_end <= 24);

        let long_ko = "안녕하세요입력창이오른쪽테두리를넘어가지않도록자동줄바꿈이정확하게동작해야합니다";
        let ko_rows = measure_soft_wrapped_rows(long_ko, 20);
        assert!(ko_rows >= 4);
        let (ko_row, ko_col) = compute_soft_wrapped_caret_coords(long_ko, long_ko.len(), 20);
        assert_eq!(ko_row, ko_rows - 1);
        assert!(ko_col <= 20);

        let multiline = "첫째 줄 한글\nSecond line English\n";
        let (ml_row, ml_col) = compute_soft_wrapped_caret_coords(multiline, multiline.len(), 40);
        assert_eq!((ml_row, ml_col), (2, 0));

        let mid_idx = multiline.find("Second").unwrap() + 6;
        let (mid_row, mid_col) = compute_soft_wrapped_caret_coords(multiline, mid_idx, 40);
        assert_eq!((mid_row, mid_col), (1, 6));
    }

    #[test]
    fn base64_encoder_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn attachments_add_deduplicate_remove_and_build_payloads() {
        let dir = std::env::temp_dir().join(format!(
            "agentflow-composer-attach-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let png_path = dir.join("screenshot.png");
        let txt_path = dir.join("notes.txt");
        std::fs::write(&png_path, [0x89, b'P', b'N', b'G']).unwrap();
        std::fs::write(&txt_path, b"hello attachment").unwrap();

        let mut pending = Vec::new();
        let (added, errs) = add_composer_attachments(
            &mut pending,
            &[png_path.clone(), txt_path.clone(), png_path.clone(), dir.clone()],
        );
        assert_eq!(added, 2);
        assert_eq!(pending.len(), 2);
        assert_eq!(errs.len(), 1);
        assert_eq!(pending[0].kind, ComposerAttachmentKind::Image);
        assert_eq!(pending[0].media_type, "image/png");
        assert_eq!(pending[1].kind, ComposerAttachmentKind::File);
        assert_eq!(pending[1].media_type, "text/plain");

        let wire = build_protocol_attachments(&pending).unwrap();
        assert_eq!(wire.len(), 2);
        let wire_json = serde_json::to_value(&wire).unwrap();
        assert_eq!(wire_json[0]["type"], "image");
        assert_eq!(wire_json[0]["mediaType"], "image/png");
        assert_eq!(wire_json[0]["source"]["type"], "base64");
        assert_eq!(wire_json[0]["source"]["data"], encode_base64(&[0x89, b'P', b'N', b'G']));
        assert_eq!(wire_json[1]["type"], "file");
        assert_eq!(wire_json[1]["path"], "notes.txt");
        assert_eq!(wire_json[1]["source"]["type"], "base64");

        let prompt_only_attach = compose_prompt_with_attachments("   ", &pending).unwrap();
        assert!(prompt_only_attach.contains("[첨부 이미지: screenshot.png"));
        assert!(prompt_only_attach.contains("[첨부 파일: notes.txt"));

        let prompt_with_text = compose_prompt_with_attachments("이거 봐줘", &pending).unwrap();
        assert!(prompt_with_text.starts_with("이거 봐줘\n\n"));

        let first_path = pending[0].path.clone();
        let removed = remove_composer_attachment(&mut pending, &first_path);
        assert!(removed);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].name, "notes.txt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn attachment_size_and_name_truncation_format_cleanly() {
        assert_eq!(format_attachment_size(512), "512 B");
        assert_eq!(format_attachment_size(2048), "2.0 KB");
        assert_eq!(format_attachment_size(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(truncate_attachment_name("short.png", 20), "short.png");
        let truncated = truncate_attachment_name("very-long-screenshot-filename-2026.png", 18);
        assert!(truncated.ends_with(".png"));
        assert!(truncated.chars().count() <= 18);
    }

    #[test]
    fn floor_char_boundary_and_set_cursor_utf8_clamp_multibyte_offsets() {
        let sample = "가a나";
        assert_eq!(floor_char_boundary(sample, 0), 0);
        assert_eq!(floor_char_boundary(sample, 1), 0);
        assert_eq!(floor_char_boundary(sample, 2), 0);
        assert_eq!(floor_char_boundary(sample, 3), 3);
        assert_eq!(floor_char_boundary(sample, 5), 4);
        assert_eq!(floor_char_boundary(sample, 99), sample.len());

        let mut buf = ComposerBuffer::new();
        buf.replace_and_mark_text_in_range(None, "한글", Some(2..2));
        assert!(buf.is_composing());
        buf.set_cursor_utf8(4);
        assert!(!buf.is_composing());
        assert_eq!(buf.selected_range(), 3..3);
        buf.set_cursor_utf8(999);
        assert_eq!(buf.selected_range(), 6..6);
    }
}
