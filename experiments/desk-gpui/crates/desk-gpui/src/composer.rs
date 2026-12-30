use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{FileAttachmentSource, ImageAttachmentSource, MessageAttachment};
use gpui::{
    AnyElement, App, Asset, AssetLogger, Bounds, ClipboardEntry, ClipboardItem, Context, Div,
    ElementId, ExternalPaths, FontWeight, Hsla, Image, ImageAssetLoader, ImageCacheError,
    ImageFormat, MouseButton, Pixels, Point, RenderImage, Rgba, SharedString, Stateful, Task,
    TextRun, UnderlineStyle, Window, WrappedLine, div, prelude::*, px, rgb, rgba, size,
};
use unicode_width::UnicodeWidthChar;

use crate::icons::{IconName, icon_svg};
use crate::ime::{offset_from_utf16, utf16_len};
use crate::media_preview::{INLINE_THUMB_PIXEL_SCALE, shrink_by};
use crate::theme::{
    ThemePalette, border, component_size, composer_layout as layout, primary_action_style, radius,
    space, type_scale,
};

pub const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(530);
pub const COMPOSER_MAX_HEIGHT_PX: f32 = 160.0;

pub fn composer_max_height_px(viewport_height_px: f32, min_height_px: f32, cap_px: f32) -> f32 {
    (viewport_height_px * 0.32).clamp(min_height_px, cap_px)
}
pub const DEFAULT_COMPOSER_MAX_BYTES: usize = 256 * 1024;
pub const MAX_SINGLE_LINE_CANVAS_BYTES: usize = 4 * 1024;
pub const MAX_MULTILINE_CANVAS_BYTES: usize = 64 * 1024;
pub const MAX_COMPOSER_ATTACHMENT_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_COMPOSER_TOTAL_ATTACHMENT_BYTES: u64 = 12 * 1024 * 1024;
pub const MAX_COMPOSER_ATTACHMENTS: usize = 4;
const CLIPBOARD_TEMP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

static CLIPBOARD_ATTACHMENT_SEQ: AtomicU64 = AtomicU64::new(1);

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

    pub fn touch<V: 'static>(view: &mut V, accessor: fn(&mut V) -> &mut Self, cx: &mut Context<V>) {
        if accessor(view).active {
            Self::arm(view, accessor, cx);
        }
    }

    fn arm<V: 'static>(view: &mut V, accessor: fn(&mut V) -> &mut Self, cx: &mut Context<V>) {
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
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    max_bytes: Option<usize>,
}

impl ComposerBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            max_bytes: Some(max_bytes),
            ..Self::default()
        }
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes.unwrap_or(DEFAULT_COMPOSER_MAX_BYTES)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn wipe(&mut self) {
        desk_protocol::secret_requests::wipe_string(&mut self.text);
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
    }

    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    pub fn is_selection_reversed(&self) -> bool {
        self.selection_reversed && self.selected_range.start < self.selected_range.end
    }

    pub fn cursor_utf8(&self) -> usize {
        if self.is_selection_reversed() {
            floor_char_boundary(&self.text, self.selected_range.start)
        } else {
            floor_char_boundary(&self.text, self.selected_range.end)
        }
    }

    pub fn anchor_utf8(&self) -> usize {
        if self.is_selection_reversed() {
            floor_char_boundary(&self.text, self.selected_range.end)
        } else {
            floor_char_boundary(&self.text, self.selected_range.start)
        }
    }

    pub fn utf8_to_utf16_offset(&self, utf8_offset: usize) -> usize {
        offset_to_utf16(&self.text, utf8_offset)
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
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    pub fn unmark_text(&mut self) {
        if let Some(marked) = self.marked_range.take() {
            self.selected_range = marked.end..marked.end;
            self.selection_reversed = false;
        }
    }

    pub fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) {
        let _ = self.replace_text_in_range_tracked(range_utf16, new_text);
    }

    pub fn replace_text_in_range_tracked(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
    ) -> (Range<usize>, String) {
        let range = self.resolve_utf8_range(range_utf16);
        let start = self
            .text
            .floor_char_boundary(range.start.min(self.text.len()));
        let end = self
            .text
            .floor_char_boundary(range.end.min(self.text.len()).max(start));
        let inserted = self.splice_text(start..end, new_text);
        let replaced = self.text[start..start + inserted].to_string();
        let new_end = start + inserted;
        self.selected_range = new_end..new_end;
        self.selection_reversed = false;
        self.marked_range = None;
        (start..end, replaced)
    }

    pub fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) {
        let _ = self.replace_and_mark_text_in_range_tracked(
            range_utf16,
            new_text,
            new_selected_range_utf16,
        );
    }

    pub fn replace_and_mark_text_in_range_tracked(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) -> (Range<usize>, String) {
        let range = self.resolve_utf8_range(range_utf16);
        let start = self
            .text
            .floor_char_boundary(range.start.min(self.text.len()));
        let end = self
            .text
            .floor_char_boundary(range.end.min(self.text.len()).max(start));
        let inserted = self.splice_text(start..end, new_text);
        let replaced = self.text[start..start + inserted].to_string();
        self.selection_reversed = false;

        if inserted == 0 {
            self.marked_range = None;
            self.selected_range = start..start;
            return (start..end, replaced);
        }

        let marked_end = start + inserted;
        self.marked_range = Some(start..marked_end);

        self.selected_range = match new_selected_range_utf16 {
            Some(rel) => {
                let slice = &self.text[start..marked_end];
                let s = start + offset_from_utf16(slice, rel.start.min(utf16_len(slice)));
                let e = start + offset_from_utf16(slice, rel.end.min(utf16_len(slice)));
                s..e.max(s)
            }
            None => marked_end..marked_end,
        };
        (start..end, replaced)
    }

    pub fn insert_newline(&mut self) {
        let _ = self.insert_newline_tracked();
    }

    pub fn insert_newline_tracked(&mut self) -> (Range<usize>, String) {
        self.unmark_text();
        let start = self
            .text
            .floor_char_boundary(self.selected_range.start.min(self.text.len()));
        let end = self
            .text
            .floor_char_boundary(self.selected_range.end.min(self.text.len()).max(start));
        let inserted = self.splice_text(start..end, "\n");
        let replaced = self.text[start..start + inserted].to_string();
        let new_end = start + inserted;
        self.selected_range = new_end..new_end;
        self.selection_reversed = false;
        (start..end, replaced)
    }

    pub fn backspace(&mut self) -> bool {
        self.backspace_tracked().is_some()
    }

    pub fn backspace_tracked(&mut self) -> Option<Range<usize>> {
        if self.is_composing() {
            return None;
        }
        if !self.selected_range.is_empty() {
            let range = self.selected_range.clone();
            self.splice_text(range.clone(), "");
            self.selected_range = range.start..range.start;
            self.selection_reversed = false;
            return Some(range);
        }
        let cursor = self.selected_range.start;
        if cursor == 0 {
            return None;
        }
        let prev = prev_char_boundary(&self.text, cursor);
        self.splice_text(prev..cursor, "");
        self.selected_range = prev..prev;
        self.selection_reversed = false;
        Some(prev..cursor)
    }

    pub fn delete(&mut self) -> bool {
        self.delete_tracked().is_some()
    }

    pub fn delete_tracked(&mut self) -> Option<Range<usize>> {
        if self.is_composing() {
            return None;
        }
        if !self.selected_range.is_empty() {
            let range = self.selected_range.clone();
            self.splice_text(range.clone(), "");
            self.selected_range = range.start..range.start;
            self.selection_reversed = false;
            return Some(range);
        }
        let cursor = self.selected_range.start;
        if cursor >= self.text.len() {
            return None;
        }
        let next = next_char_boundary(&self.text, cursor);
        self.splice_text(cursor..next, "");
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        Some(cursor..next)
    }

    pub fn move_left(&mut self) {
        self.unmark_text();
        let pos = if !self.selected_range.is_empty() {
            self.selected_range.start
        } else {
            prev_char_boundary(&self.text, self.selected_range.start)
        };
        self.selected_range = pos..pos;
        self.selection_reversed = false;
    }

    pub fn move_right(&mut self) {
        self.unmark_text();
        let pos = if !self.selected_range.is_empty() {
            self.selected_range.end
        } else {
            next_char_boundary(&self.text, self.selected_range.end)
        };
        self.selected_range = pos..pos;
        self.selection_reversed = false;
    }

    pub fn move_home(&mut self) {
        self.unmark_text();
        self.selected_range = 0..0;
        self.selection_reversed = false;
    }

    pub fn move_end(&mut self) {
        self.unmark_text();
        let end = self.text.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
    }

    pub fn set_cursor_utf8(&mut self, byte_offset: usize) {
        self.unmark_text();
        let clamped = floor_char_boundary(&self.text, byte_offset);
        self.marked_range = None;
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
    }

    pub fn set_selection_utf8(&mut self, anchor: usize, head: usize) {
        self.unmark_text();
        let a = floor_char_boundary(&self.text, anchor);
        let h = floor_char_boundary(&self.text, head);
        if h < a {
            self.selected_range = h..a;
            self.selection_reversed = true;
        } else {
            self.selected_range = a..h;
            self.selection_reversed = false;
        }
    }

    pub fn extend_selection_utf8(&mut self, head: usize) {
        let anchor = self.anchor_utf8();
        self.set_selection_utf8(anchor, head);
    }

    pub fn select_word_at_utf8(&mut self, byte_offset: usize) {
        self.unmark_text();
        let range = word_range_at_utf8(&self.text, byte_offset);
        self.selected_range = range;
        self.selection_reversed = false;
    }

    pub fn select_line_at_utf8(&mut self, byte_offset: usize) {
        self.unmark_text();
        let range = line_range_at_utf8(&self.text, byte_offset);
        self.selected_range = range;
        self.selection_reversed = false;
    }

    pub fn move_left_with_select(&mut self, select: bool) {
        if select {
            self.unmark_text();
            let next = prev_char_boundary(&self.text, self.cursor_utf8());
            self.extend_selection_utf8(next);
        } else {
            self.move_left();
        }
    }

    pub fn move_right_with_select(&mut self, select: bool) {
        if select {
            self.unmark_text();
            let next = next_char_boundary(&self.text, self.cursor_utf8());
            self.extend_selection_utf8(next);
        } else {
            self.move_right();
        }
    }

    pub fn move_home_with_select(&mut self, select: bool) {
        if select {
            self.unmark_text();
            self.extend_selection_utf8(0);
        } else {
            self.move_home();
        }
    }

    pub fn move_end_with_select(&mut self, select: bool) {
        if select {
            self.unmark_text();
            let end = self.text.len();
            self.extend_selection_utf8(end);
        } else {
            self.move_end();
        }
    }

    pub fn move_line_start_with_select(&mut self, select: bool) {
        self.unmark_text();
        let cur = self.cursor_utf8();
        let line_start = line_range_at_utf8(&self.text, cur).start;
        if select {
            self.extend_selection_utf8(line_start);
        } else {
            self.set_cursor_utf8(line_start);
        }
    }

    pub fn move_line_end_with_select(&mut self, select: bool) {
        self.unmark_text();
        let cur = self.cursor_utf8();
        let line_end = line_range_at_utf8(&self.text, cur).end;
        if select {
            self.extend_selection_utf8(line_end);
        } else {
            self.set_cursor_utf8(line_end);
        }
    }

    pub fn move_up_with_select(&mut self, select: bool) {
        self.unmark_text();
        let cur = self.cursor_utf8();
        let cur_line = line_range_at_utf8(&self.text, cur);
        let target = if cur_line.start == 0 {
            0
        } else {
            let col_chars = self.text[cur_line.start..cur].chars().count();
            let prev_end = cur_line.start - 1;
            let prev_line = line_range_at_utf8(&self.text, prev_end);
            nth_char_byte_offset(&self.text, prev_line.start, prev_line.end, col_chars)
        };
        if select {
            self.extend_selection_utf8(target);
        } else {
            self.set_cursor_utf8(target);
        }
    }

    pub fn move_down_with_select(&mut self, select: bool) {
        self.unmark_text();
        let cur = self.cursor_utf8();
        let cur_line = line_range_at_utf8(&self.text, cur);
        let target = if cur_line.end >= self.text.len() {
            self.text.len()
        } else {
            let col_chars = self.text[cur_line.start..cur].chars().count();
            let next_start = (cur_line.end + 1).min(self.text.len());
            let next_line = line_range_at_utf8(&self.text, next_start);
            nth_char_byte_offset(&self.text, next_line.start, next_line.end, col_chars)
        };
        if select {
            self.extend_selection_utf8(target);
        } else {
            self.set_cursor_utf8(target);
        }
    }

    pub fn select_all(&mut self) {
        self.unmark_text();
        self.selected_range = 0..self.text.len();
        self.selection_reversed = false;
    }

    pub fn cut_selected(&mut self) -> Option<String> {
        self.cut_selected_tracked().map(|(text, _)| text)
    }

    pub fn cut_selected_tracked(&mut self) -> Option<(String, Range<usize>)> {
        if self.is_composing() {
            return None;
        }
        let selected = self.selected_text()?;
        let range = self.backspace_tracked()?;
        Some((selected, range))
    }

    pub fn selected_text(&self) -> Option<String> {
        let start = self
            .text
            .floor_char_boundary(self.selected_range.start.min(self.text.len()));
        let end = self
            .text
            .floor_char_boundary(self.selected_range.end.min(self.text.len()));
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
        self.selection_reversed = false;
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
        self.selection_reversed = false;
        self.marked_range = None;
    }

    pub fn restore_if_empty(&mut self, draft: &str) {
        if self.text.trim().is_empty() && !draft.trim().is_empty() {
            let cap = floor_char_boundary(draft, self.max_bytes());
            self.text = draft[..cap].to_string();
            let end = self.text.len();
            self.selected_range = end..end;
            self.selection_reversed = false;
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
        let end = offset_from_utf16(
            &self.text,
            range_utf16.end.min(total).max(range_utf16.start.min(total)),
        );
        start..end
    }

    fn resolve_utf8_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone())
    }

    fn splice_text(&mut self, range: Range<usize>, replacement: &str) -> usize {
        let start = self
            .text
            .floor_char_boundary(range.start.min(self.text.len()));
        let end = self
            .text
            .floor_char_boundary(range.end.min(self.text.len()).max(start));
        let kept = self.text.len().saturating_sub(end - start);
        let remaining = self.max_bytes().saturating_sub(kept);
        let capped_len = floor_char_boundary(replacement, remaining);
        let bounded = &replacement[..capped_len];
        self.text.replace_range(start..end, bounded);
        bounded.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClampedCanvasText<'a> {
    pub text: Cow<'a, str>,
    pub selected: Range<usize>,
    pub marked: Option<Range<usize>>,
}

pub fn clamp_single_line_canvas_text<'a>(
    text: &'a str,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    max_bytes: usize,
) -> ClampedCanvasText<'a> {
    let clamped_len = floor_char_boundary(text, max_bytes);
    let prefix = &text[..clamped_len];
    let sanitized: Cow<'a, str> = if prefix.contains(['\r', '\n']) {
        Cow::Owned(prefix.replace(['\r', '\n'], " "))
    } else {
        Cow::Borrowed(prefix)
    };
    clamp_canvas_ranges(sanitized, selected, marked)
}

pub fn clamp_multiline_canvas_text<'a>(
    text: &'a str,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    max_bytes: usize,
) -> ClampedCanvasText<'a> {
    let clamped_len = floor_char_boundary(text, max_bytes);
    let prefix = &text[..clamped_len];
    let normalized: Cow<'a, str> = if prefix.contains('\r') {
        Cow::Owned(prefix.replace('\r', " "))
    } else {
        Cow::Borrowed(prefix)
    };
    clamp_canvas_ranges(normalized, selected, marked)
}

fn clamp_canvas_ranges<'a>(
    text: Cow<'a, str>,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
) -> ClampedCanvasText<'a> {
    let len = text.len();
    let sel_start = floor_char_boundary(&text, selected.start.min(len));
    let sel_end = floor_char_boundary(&text, selected.end.min(len)).max(sel_start);
    let clamped_marked = marked.and_then(|r| {
        let m_start = floor_char_boundary(&text, r.start.min(len));
        let m_end = floor_char_boundary(&text, r.end.min(len)).max(m_start);
        (m_start < m_end).then_some(m_start..m_end)
    });
    ClampedCanvasText {
        text,
        selected: sel_start..sel_end,
        marked: clamped_marked,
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
    clamped
        + s[clamped..]
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(0)
}

fn nth_char_byte_offset(text: &str, line_start: usize, line_end: usize, col_chars: usize) -> usize {
    let slice = &text[line_start..line_end];
    for (idx, (byte_ix, _)) in slice.char_indices().enumerate() {
        if idx == col_chars {
            return line_start + byte_ix;
        }
    }
    line_end
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposerCharClass {
    Word,
    Space,
    Punct,
}

fn classify_composer_char(ch: char) -> ComposerCharClass {
    if ch.is_alphanumeric() || ch == '_' {
        ComposerCharClass::Word
    } else if ch.is_whitespace() {
        ComposerCharClass::Space
    } else {
        ComposerCharClass::Punct
    }
}

pub fn word_range_at_utf8(text: &str, byte_offset: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let mut pos = floor_char_boundary(text, byte_offset);
    if pos >= text.len() {
        pos = prev_char_boundary(text, text.len());
    }
    if text[pos..].starts_with('\n') {
        if pos == 0 {
            return 0..0;
        }
        let prev = prev_char_boundary(text, pos);
        if text[prev..].starts_with('\n') {
            return pos..pos;
        }
        pos = prev;
    }
    let Some(pivot) = text[pos..].chars().next() else {
        return pos..pos;
    };
    if pivot == '\n' {
        return pos..pos;
    }
    let class = classify_composer_char(pivot);
    let mut start = pos;
    for (ix, ch) in text[..pos].char_indices().rev() {
        if classify_composer_char(ch) != class || ch == '\n' {
            break;
        }
        start = ix;
    }
    let mut end = pos + pivot.len_utf8();
    for (rel, ch) in text[end..].char_indices() {
        if classify_composer_char(ch) != class || ch == '\n' {
            break;
        }
        end = pos + pivot.len_utf8() + rel + ch.len_utf8();
    }
    start..end
}

pub fn line_range_at_utf8(text: &str, byte_offset: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let pos = floor_char_boundary(text, byte_offset);
    let start = text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[pos..]
        .find('\n')
        .map(|rel| pos + rel)
        .unwrap_or(text.len());
    start..end
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerDragMode {
    Char,
    Word(Range<usize>),
    Line(Range<usize>),
}

#[derive(Debug, Clone, Default)]
pub struct ComposerDragState {
    pub active: bool,
    pub anchor: usize,
    pub mode: Option<ComposerDragMode>,
}

impl ComposerDragState {
    pub fn begin_click(
        &mut self,
        buffer: &mut ComposerBuffer,
        byte_offset: usize,
        click_count: usize,
        shift_held: bool,
    ) {
        let clamped = floor_char_boundary(buffer.text(), byte_offset);
        self.active = true;
        match click_count {
            c if c >= 3 => {
                buffer.select_line_at_utf8(clamped);
                let range = buffer.selected_range();
                self.anchor = range.start;
                self.mode = Some(ComposerDragMode::Line(range));
            }
            2 => {
                buffer.select_word_at_utf8(clamped);
                let range = buffer.selected_range();
                self.anchor = range.start;
                self.mode = Some(ComposerDragMode::Word(range));
            }
            _ if shift_held => {
                self.anchor = buffer.anchor_utf8();
                buffer.extend_selection_utf8(clamped);
                self.mode = Some(ComposerDragMode::Char);
            }
            _ => {
                buffer.set_cursor_utf8(clamped);
                self.anchor = clamped;
                self.mode = Some(ComposerDragMode::Char);
            }
        }
    }

    pub fn update_drag(&mut self, buffer: &mut ComposerBuffer, byte_offset: usize) -> bool {
        if !self.active {
            return false;
        }
        let text = buffer.text();
        let clamped = floor_char_boundary(text, byte_offset);
        match self.mode.clone().unwrap_or(ComposerDragMode::Char) {
            ComposerDragMode::Char => {
                buffer.set_selection_utf8(self.anchor, clamped);
            }
            ComposerDragMode::Word(base) => {
                let target = word_range_at_utf8(text, clamped);
                if clamped < base.start {
                    buffer.set_selection_utf8(base.end, target.start);
                } else {
                    buffer.set_selection_utf8(base.start, target.end);
                }
            }
            ComposerDragMode::Line(base) => {
                let target = line_range_at_utf8(text, clamped);
                if clamped < base.start {
                    buffer.set_selection_utf8(base.end, target.start);
                } else {
                    buffer.set_selection_utf8(base.start, target.end);
                }
            }
        }
        true
    }

    pub fn end_drag(&mut self) -> bool {
        let was_active = self.active;
        self.active = false;
        self.mode = None;
        was_active
    }
}

pub fn hit_test_wrapped_lines(
    text: &str,
    lines: &[WrappedLine],
    origin_x: Pixels,
    start_y: Pixels,
    line_height: Pixels,
    position: Point<Pixels>,
) -> usize {
    if text.is_empty() || lines.is_empty() {
        return 0;
    }
    if position.y < start_y {
        if position.x <= origin_x {
            return 0;
        }
        if let Some((first_seg, first_line)) = text.split('\n').zip(lines.iter()).next() {
            let rel_x = (position.x - origin_x).max(px(0.0));
            let local = first_line
                .closest_index_for_position(gpui::point(rel_x, px(0.0)), line_height)
                .unwrap_or_else(|ix| ix);
            return floor_char_boundary(text, local.min(first_seg.len()));
        }
        return 0;
    }
    let mut byte_offset = 0usize;
    let mut y = start_y;
    for (segment, line) in text.split('\n').zip(lines.iter()) {
        let height = line.size(line_height).height.max(line_height);
        if position.y < y + height {
            let rel_x = (position.x - origin_x).max(px(0.0));
            let rel_y =
                (position.y - y).clamp(px(0.0), (height - px(space::legacy::PX1)).max(px(0.0)));
            let local = line
                .closest_index_for_position(gpui::point(rel_x, rel_y), line_height)
                .unwrap_or_else(|ix| ix);
            return floor_char_boundary(
                text,
                (byte_offset + local.min(segment.len())).min(text.len()),
            );
        }
        y += height;
        byte_offset += segment.len() + 1;
    }
    text.len()
}

pub fn visual_vertical_move_utf8(
    text: &str,
    cursor_utf8: usize,
    lines: &[WrappedLine],
    origin_x: Pixels,
    start_y: Pixels,
    line_height: Pixels,
    delta_rows: i32,
) -> Option<usize> {
    if text.is_empty() || lines.is_empty() {
        return None;
    }
    let caret = compute_wrapped_caret(
        text,
        cursor_utf8,
        lines,
        gpui::point(origin_x, start_y),
        line_height,
    );
    if delta_rows < 0 && caret.y <= start_y + px(space::legacy::PX1) {
        return Some(0);
    }
    let target_y = caret.y + line_height * (delta_rows as f32) + line_height * 0.5;
    Some(hit_test_wrapped_lines(
        text,
        lines,
        origin_x,
        start_y,
        line_height,
        gpui::point(caret.x, target_y),
    ))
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
                thickness: px(border::THICK),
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

#[derive(Clone, Copy)]
pub(crate) struct SingleLineInputStyle {
    pub(crate) height: f32,
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,
    pub(crate) pad_x: f32,
    pub(crate) pad_y: f32,
    pub(crate) caret_height: f32,
}

pub(crate) struct SingleLineInputContent<'a> {
    pub(crate) palette: &'static ThemePalette,
    pub(crate) placeholder: &'static str,
    pub(crate) text: &'a str,
    pub(crate) masked: bool,
    pub(crate) selected: &'a Range<usize>,
    pub(crate) marked: Option<&'a Range<usize>>,
}

pub(crate) fn request_single_line_input_layout(
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> gpui::LayoutId {
    let mut style = gpui::Style::default();
    style.size.width = gpui::relative(1.0).into();
    style.size.height = px(height).into();
    window.request_layout(style, [], cx)
}

fn single_line_display_text(text: &str, masked: bool) -> String {
    if masked && !text.is_empty() {
        "•".repeat(text.chars().count())
    } else {
        text.replace('\n', " ")
    }
}

pub(crate) fn single_line_cursor_utf8(
    text: &str,
    masked: bool,
    selected_end: usize,
    line_len: usize,
) -> usize {
    if text.is_empty() {
        0
    } else if masked {
        let clamped = floor_char_boundary(text, selected_end.min(text.len()));
        "•".len() * text[..clamped].chars().count()
    } else {
        selected_end.min(line_len)
    }
}

pub(crate) fn shape_single_line_input(
    bounds: Bounds<Pixels>,
    content: SingleLineInputContent<'_>,
    style: SingleLineInputStyle,
    window: &mut Window,
) -> (gpui::ShapedLine, Pixels) {
    let shown_raw = single_line_display_text(content.text, content.masked);
    let is_placeholder = shown_raw.is_empty();
    let display: SharedString = if is_placeholder {
        content.placeholder.into()
    } else {
        shown_raw.into()
    };
    let marked = if !content.text.is_empty() && !content.masked {
        content.marked
    } else {
        None
    };
    let runs = build_composer_text_runs(
        display.len(),
        is_placeholder,
        marked,
        content.palette,
        false,
    );
    let shaped = window
        .text_system()
        .shape_line(display, px(style.font_size), &runs, None);
    let cursor_utf8 = single_line_cursor_utf8(
        content.text,
        content.masked,
        content.selected.end,
        content.text.len(),
    );
    let caret_x = bounds.left() + px(style.pad_x) + shaped.x_for_index(cursor_utf8);
    (shaped, caret_x)
}

pub(crate) fn paint_single_line_input(
    bounds: Bounds<Pixels>,
    line: gpui::ShapedLine,
    text: &str,
    masked: bool,
    selected_end: usize,
    show_caret: bool,
    palette: &'static ThemePalette,
    style: SingleLineInputStyle,
    window: &mut Window,
    cx: &mut App,
) {
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        let origin = gpui::point(
            bounds.left() + px(style.pad_x),
            bounds.top() + px(style.pad_y),
        );
        let _ = line.paint(origin, px(style.line_height), window, cx);
        if show_caret {
            let cursor_utf8 = single_line_cursor_utf8(text, masked, selected_end, line.len());
            let cx_pos = origin.x + line.x_for_index(cursor_utf8);
            window.paint_quad(gpui::fill(
                Bounds::new(
                    gpui::point(cx_pos, origin.y),
                    size(px(space::S0_5U), px(style.caret_height)),
                ),
                rgb(palette.term_cursor),
            ));
        }
    });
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
            origin.x + px((col as f32) * type_scale::MONO_ADVANCE),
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
        let max_line_w = line_sz.width.min(wrap_width).max(px(space::S1U));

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

                let row_start =
                    (f32::from(p0.y) / f32::from(line_height).max(1.0)).round() as usize;
                let row_end = (f32::from(p1.y) / f32::from(line_height).max(1.0)).round() as usize;

                if row_start == row_end {
                    let w = (p1.x - p0.x).max(px(space::S1U));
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
                        let w = (x1 - x0).max(px(space::S1U));
                        window.paint_quad(gpui::fill(
                            Bounds::new(gpui::point(origin_x + x0, row_y), size(w, line_height)),
                            color,
                        ));
                    }
                }
            } else if segment.is_empty() && sel_start <= byte_offset && sel_end > seg_end {
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        gpui::point(origin_x, y),
                        size(px(space::S1_5U), line_height),
                    ),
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
        if size_bytes == 0 {
            return Err(format!("빈 파일은 첨부할 수 없습니다: {name}"));
        }
        if size_bytes > MAX_COMPOSER_ATTACHMENT_BYTES {
            return Err(format!("8MB 이하 파일만 첨부할 수 있습니다: {name}"));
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
    if ext.is_empty()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("dockerfile"))
    {
        return (ComposerAttachmentKind::File, "text/plain");
    }
    match ext.as_str() {
        "png" => (ComposerAttachmentKind::Image, "image/png"),
        "jpg" | "jpeg" => (ComposerAttachmentKind::Image, "image/jpeg"),
        "gif" => (ComposerAttachmentKind::Image, "image/gif"),
        "webp" => (ComposerAttachmentKind::Image, "image/webp"),
        "heic" | "heif" => (ComposerAttachmentKind::Image, "image/heic"),
        "tif" | "tiff" => (ComposerAttachmentKind::Image, "image/tiff"),
        "bmp" => (ComposerAttachmentKind::Image, "image/bmp"),
        "mp4" => (ComposerAttachmentKind::File, "video/mp4"),
        "mov" => (ComposerAttachmentKind::File, "video/quicktime"),
        "webm" => (ComposerAttachmentKind::File, "video/webm"),
        "mp3" => (ComposerAttachmentKind::File, "audio/mpeg"),
        "wav" => (ComposerAttachmentKind::File, "audio/wav"),
        "m4a" => (ComposerAttachmentKind::File, "audio/mp4"),
        "ogg" => (ComposerAttachmentKind::File, "audio/ogg"),
        "flac" => (ComposerAttachmentKind::File, "audio/flac"),
        "aac" => (ComposerAttachmentKind::File, "audio/aac"),
        "svg" => (ComposerAttachmentKind::File, "image/svg+xml"),
        "pdf" => (ComposerAttachmentKind::File, "application/pdf"),
        "docx" => (
            ComposerAttachmentKind::File,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        "xlsx" => (
            ComposerAttachmentKind::File,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        "pptx" => (
            ComposerAttachmentKind::File,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        "rtf" => (ComposerAttachmentKind::File, "application/rtf"),
        "zip" => (ComposerAttachmentKind::File, "application/zip"),
        "txt" | "log" | "ini" | "jsonl" | "dockerfile" => {
            (ComposerAttachmentKind::File, "text/plain")
        }
        "md" | "markdown" => (ComposerAttachmentKind::File, "text/markdown"),
        "json" => (ComposerAttachmentKind::File, "application/json"),
        "csv" => (ComposerAttachmentKind::File, "text/csv"),
        "tsv" => (ComposerAttachmentKind::File, "text/tab-separated-values"),
        "html" | "htm" => (ComposerAttachmentKind::File, "text/html"),
        "css" => (ComposerAttachmentKind::File, "text/css"),
        "js" | "jsx" | "mjs" | "cjs" => (ComposerAttachmentKind::File, "text/javascript"),
        "ts" | "tsx" => (ComposerAttachmentKind::File, "text/typescript"),
        "rs" => (ComposerAttachmentKind::File, "text/x-rust"),
        "py" => (ComposerAttachmentKind::File, "text/x-python"),
        "go" => (ComposerAttachmentKind::File, "text/x-go"),
        "java" => (ComposerAttachmentKind::File, "text/x-java"),
        "kt" | "kts" => (ComposerAttachmentKind::File, "text/x-kotlin"),
        "swift" => (ComposerAttachmentKind::File, "text/x-swift"),
        "c" | "h" => (ComposerAttachmentKind::File, "text/x-c"),
        "cc" | "cpp" | "hpp" => (ComposerAttachmentKind::File, "text/x-c++"),
        "cs" => (ComposerAttachmentKind::File, "text/x-csharp"),
        "rb" => (ComposerAttachmentKind::File, "text/x-ruby"),
        "php" => (ComposerAttachmentKind::File, "text/x-php"),
        "sh" | "zsh" | "bash" => (ComposerAttachmentKind::File, "text/x-shellscript"),
        "sql" => (ComposerAttachmentKind::File, "text/x-sql"),
        "diff" | "patch" => (ComposerAttachmentKind::File, "text/x-diff"),
        "proto" => (ComposerAttachmentKind::File, "text/x-protobuf"),
        "graphql" => (ComposerAttachmentKind::File, "text/x-graphql"),
        "gradle" => (ComposerAttachmentKind::File, "text/x-gradle"),
        "xml" => (ComposerAttachmentKind::File, "application/xml"),
        "yaml" | "yml" => (ComposerAttachmentKind::File, "application/yaml"),
        "toml" => (ComposerAttachmentKind::File, "application/toml"),
        _ => (ComposerAttachmentKind::File, "application/octet-stream"),
    }
}

pub fn clipboard_item_images(item: &ClipboardItem) -> Vec<Image> {
    item.entries()
        .iter()
        .filter_map(|entry| match entry {
            ClipboardEntry::Image(img) => Some(img.clone()),
            ClipboardEntry::String(_) => None,
        })
        .collect()
}

fn clipboard_image_format_meta(
    format: ImageFormat,
) -> (&'static str, &'static str, ComposerAttachmentKind) {
    match format {
        ImageFormat::Png => ("png", "image/png", ComposerAttachmentKind::Image),
        ImageFormat::Jpeg => ("jpg", "image/jpeg", ComposerAttachmentKind::Image),
        ImageFormat::Webp => ("webp", "image/webp", ComposerAttachmentKind::Image),
        ImageFormat::Gif => ("gif", "image/gif", ComposerAttachmentKind::Image),
        ImageFormat::Bmp => ("bmp", "image/bmp", ComposerAttachmentKind::Image),
        ImageFormat::Tiff => ("tiff", "image/tiff", ComposerAttachmentKind::Image),
        ImageFormat::Svg => ("svg", "image/svg+xml", ComposerAttachmentKind::File),
    }
}

pub fn clipboard_attachments_dir() -> PathBuf {
    std::env::temp_dir().join("agentflow-desk-clipboard")
}

fn is_clipboard_temp_file_in_dir(path: &Path, dir: &Path) -> bool {
    let is_clipboard_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.starts_with("clipboard-"));
    if !is_clipboard_name {
        return false;
    }
    if path.starts_with(dir) {
        return true;
    }
    match (
        std::fs::canonicalize(dir),
        path.parent().and_then(|p| std::fs::canonicalize(p).ok()),
    ) {
        (Ok(canon_dir), Some(canon_parent)) => canon_parent == canon_dir,
        _ => false,
    }
}

pub fn cleanup_clipboard_temp_attachment(path: &Path) {
    let dir = clipboard_attachments_dir();
    if is_clipboard_temp_file_in_dir(path, &dir) {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn release_or_defer_temp_path(
    deferred: &mut std::collections::HashSet<PathBuf>,
    path: &Path,
    is_referenced: impl Fn(&Path) -> bool,
    cleanup: impl Fn(&Path),
) {
    if is_referenced(path) {
        deferred.insert(path.to_path_buf());
    } else {
        deferred.remove(path);
        cleanup(path);
    }
}

pub(crate) fn prune_deferred_temp_paths(
    deferred: &mut std::collections::HashSet<PathBuf>,
    is_referenced: impl Fn(&Path) -> bool,
    cleanup: impl Fn(&Path),
) {
    let expired: Vec<PathBuf> = deferred
        .iter()
        .filter(|path| !is_referenced(path))
        .cloned()
        .collect();
    for path in expired {
        deferred.remove(&path);
        cleanup(&path);
    }
}

pub(crate) fn step_inline_history_removed_paths(
    inline: &mut crate::composer_ux::ComposerInlineState,
    redo: bool,
) -> Option<Vec<PathBuf>> {
    let prev_paths: Vec<PathBuf> = inline
        .attachments()
        .iter()
        .map(|a| a.attachment.path.clone())
        .collect();
    let changed = if redo { inline.redo() } else { inline.undo() };
    if !changed {
        return None;
    }
    let removed = prev_paths
        .into_iter()
        .filter(|path| {
            !inline
                .attachments()
                .iter()
                .any(|a| a.attachment.path == *path)
        })
        .collect();
    Some(removed)
}

pub(crate) fn drop_inline_attachments_within_byte_limit(
    inline: &mut crate::composer_ux::ComposerInlineState,
    utf8_offset: usize,
    incoming: Vec<ComposerAttachment>,
    ime_composing: bool,
    max_bytes: usize,
) -> (crate::composer_ux::DropOutcome, bool) {
    let prev_inline = inline.clone();
    let prev_cursor = inline.selection().1;
    let outcome = inline.drop_attachments_at(utf8_offset, incoming, ime_composing);
    if outcome.added_count > 0 && inline.serialize_text().len() > max_bytes {
        *inline = prev_inline;
        return (
            crate::composer_ux::DropOutcome {
                added_count: 0,
                rejected_count: outcome.rejected_count,
                inserted_chip_ids: Vec::new(),
                errors: outcome.errors,
                new_cursor_utf8: prev_cursor,
            },
            true,
        );
    }
    (outcome, false)
}

pub(crate) fn append_inline_attachments_within_byte_limit(
    inline: &mut crate::composer_ux::ComposerInlineState,
    incoming: Vec<ComposerAttachment>,
    insert_offset_utf8: usize,
    max_bytes: usize,
) -> (Vec<u64>, bool) {
    let prev_inline = inline.clone();
    let inserted = inline.append_attachments_preserve_chips(incoming, insert_offset_utf8);
    if !inserted.is_empty() && inline.serialize_text().len() > max_bytes {
        *inline = prev_inline;
        return (Vec::new(), true);
    }
    (inserted, false)
}

pub fn prune_stale_clipboard_temp_files(dir: &Path, max_age: Duration) {
    let Ok(dir_meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_clipboard_file = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with("clipboard-"));
        if !is_clipboard_file {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        if let Ok(modified) = meta.modified()
            && now.duration_since(modified).unwrap_or_default() >= max_age
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn ensure_secure_clipboard_dir(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err("클립보드 이미지 저장 경로가 안전하지 않습니다.".to_string());
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("클립보드 이미지 저장 폴더를 만들지 못했습니다: {e}"))?;
        }
        Err(err) => {
            return Err(format!(
                "클립보드 이미지 저장 폴더를 확인하지 못했습니다: {err}"
            ));
        }
    }
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("클립보드 이미지 저장 폴더를 확인하지 못했습니다: {e}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err("클립보드 이미지 저장 경로가 안전하지 않습니다.".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("클립보드 이미지 저장 폴더 권한을 설정하지 못했습니다: {e}"))?;
    }
    Ok(())
}

fn write_secure_clipboard_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("클립보드 이미지를 저장하지 못했습니다: {e}"))?;
    std::io::Write::write_all(&mut file, bytes)
        .map_err(|e| format!("클립보드 이미지를 저장하지 못했습니다: {e}"))?;
    Ok(())
}

fn convert_clipboard_image_to_png_if_needed(
    dir: &Path,
    stamp_ms: u128,
    seq: u64,
    format: ImageFormat,
    bytes: &[u8],
) -> Option<Vec<u8>> {
    if !matches!(format, ImageFormat::Tiff | ImageFormat::Bmp) {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let src_ext = match format {
            ImageFormat::Tiff => "tiff",
            ImageFormat::Bmp => "bmp",
            _ => return None,
        };
        let src_path = dir.join(format!(".convert-{stamp_ms}-{seq}.{src_ext}"));
        let dst_path = dir.join(format!(".convert-{stamp_ms}-{seq}.png"));
        if write_secure_clipboard_file(&src_path, bytes).is_err() {
            let _ = std::fs::remove_file(&src_path);
            return None;
        }
        let output = std::process::Command::new("sips")
            .args(["-s", "format", "png"])
            .arg(&src_path)
            .arg("--out")
            .arg(&dst_path)
            .output();
        let converted = match output {
            Ok(out)
                if out.status.success()
                    && std::fs::symlink_metadata(&dst_path)
                        .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file()) =>
            {
                std::fs::read(&dst_path)
                    .ok()
                    .filter(|png| png.starts_with(&PNG_MAGIC))
            }
            _ => None,
        };
        let _ = std::fs::remove_file(&src_path);
        let _ = std::fs::remove_file(&dst_path);
        converted
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (dir, stamp_ms, seq, bytes);
        None
    }
}

pub fn add_composer_clipboard_images(
    existing: &mut Vec<ComposerAttachment>,
    images: &[Image],
) -> (usize, Vec<String>) {
    let dir = clipboard_attachments_dir();
    add_composer_clipboard_images_in_dir(existing, images, &dir)
}

pub fn add_composer_clipboard_images_in_dir(
    existing: &mut Vec<ComposerAttachment>,
    images: &[Image],
    dir: &Path,
) -> (usize, Vec<String>) {
    prune_stale_clipboard_temp_files(dir, CLIPBOARD_TEMP_MAX_AGE);
    let mut added = 0usize;
    let mut errors = Vec::new();
    let mut current_total: u64 = existing.iter().map(|item| item.size_bytes).sum();
    for image in images {
        if existing.len() >= MAX_COMPOSER_ATTACHMENTS {
            errors.push(format!(
                "최대 {MAX_COMPOSER_ATTACHMENTS}개까지 첨부할 수 있습니다."
            ));
            break;
        }
        if image.bytes.is_empty() {
            errors.push("빈 파일은 첨부할 수 없습니다.".to_string());
            continue;
        }
        if let Err(err) = ensure_secure_clipboard_dir(dir) {
            errors.push(err);
            continue;
        }
        let seq = CLIPBOARD_ATTACHMENT_SEQ.fetch_add(1, Ordering::Relaxed);
        let stamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let (effective_format, payload_bytes) = match convert_clipboard_image_to_png_if_needed(
            dir,
            stamp_ms,
            seq,
            image.format,
            &image.bytes,
        ) {
            Some(png_bytes) => (ImageFormat::Png, png_bytes),
            None => (image.format, image.bytes.clone()),
        };
        let size_bytes = payload_bytes.len() as u64;
        if size_bytes > MAX_COMPOSER_ATTACHMENT_BYTES {
            errors.push("8MB 이하 이미지만 첨부할 수 있습니다.".to_string());
            continue;
        }
        if current_total.saturating_add(size_bytes) > MAX_COMPOSER_TOTAL_ATTACHMENT_BYTES {
            errors.push("첨부 파일 합계는 12MB 이하만 가능합니다.".to_string());
            continue;
        }
        let (ext, media_type, kind) = clipboard_image_format_meta(effective_format);
        let name = format!("clipboard-{seq}.{ext}");
        let file_path = dir.join(format!("clipboard-{stamp_ms}-{seq}.{ext}"));
        if let Err(err) = write_secure_clipboard_file(&file_path, &payload_bytes) {
            errors.push(err);
            continue;
        }
        let canonical = std::fs::canonicalize(&file_path).unwrap_or(file_path);
        existing.push(ComposerAttachment {
            path: canonical,
            name,
            size_bytes,
            kind,
            media_type: media_type.to_string(),
        });
        current_total = current_total.saturating_add(size_bytes);
        added += 1;
    }
    (added, errors)
}

pub fn add_composer_attachments(
    existing: &mut Vec<ComposerAttachment>,
    paths: &[PathBuf],
) -> (usize, Vec<String>) {
    let mut added = 0usize;
    let mut errors = Vec::new();
    let mut current_total: u64 = existing.iter().map(|item| item.size_bytes).sum();
    for path in paths {
        if existing.len() >= MAX_COMPOSER_ATTACHMENTS {
            errors.push(format!(
                "최대 {MAX_COMPOSER_ATTACHMENTS}개까지 첨부할 수 있습니다."
            ));
            break;
        }
        match ComposerAttachment::from_path(path) {
            Ok(att) => {
                if existing.iter().any(|item| item.path == att.path) {
                    continue;
                }
                if current_total.saturating_add(att.size_bytes)
                    > MAX_COMPOSER_TOTAL_ATTACHMENT_BYTES
                {
                    errors.push(format!(
                        "첨부 파일 합계는 12MB 이하만 가능합니다: {}",
                        att.name
                    ));
                    continue;
                }
                current_total = current_total.saturating_add(att.size_bytes);
                existing.push(att);
                added += 1;
            }
            Err(err) => errors.push(err),
        }
    }
    (added, errors)
}

pub(crate) fn merge_prefill_text(existing: &str, incoming: &str) -> Option<String> {
    let incoming = incoming.trim();
    if incoming.is_empty() {
        return None;
    }
    if existing.trim().is_empty() {
        return Some(incoming.to_string());
    }
    if contains_prefill_block(existing, incoming) {
        return Some(existing.to_string());
    }
    let separator = if existing.ends_with("\n\n") {
        ""
    } else if existing.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    Some(format!("{existing}{separator}{incoming}"))
}

fn contains_prefill_block(existing: &str, block: &str) -> bool {
    existing.match_indices(block).any(|(start, _)| {
        let before = existing[..start].trim_end_matches([' ', '\t']);
        let after = existing[start + block.len()..].trim_start_matches([' ', '\t', '\r']);
        (before.is_empty() || before.ends_with('\n'))
            && (after.is_empty() || after.starts_with('\n'))
    })
}

#[cfg(test)]
pub fn remove_composer_attachment(existing: &mut Vec<ComposerAttachment>, path: &Path) -> bool {
    let before = existing.len();
    existing.retain(|item| item.path != path);
    let removed = existing.len() != before;
    if removed {
        cleanup_clipboard_temp_attachment(path);
    }
    removed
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

fn display_width(text: &str) -> usize {
    text.chars().map(|ch| ch.width().unwrap_or(1)).sum()
}

fn take_by_display_width(text: &str, max_width: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(1);
        if used + w > max_width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

pub fn truncate_attachment_name(name: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if display_width(name) <= max_width {
        return name.to_string();
    }
    if max_width < 6 {
        let prefix = take_by_display_width(name, max_width - 1);
        return format!("{prefix}…");
    }
    if let Some(dot) = name.rfind('.')
        && dot > 0
    {
        let ext = &name[dot..];
        let ext_w = display_width(ext);
        if ext_w > 1 && ext_w <= 12 && max_width > ext_w + 3 {
            let keep_w = max_width - ext_w - 1;
            let prefix = take_by_display_width(&name[..dot], keep_w);
            return format!("{prefix}…{ext}");
        }
    }
    let prefix = take_by_display_width(name, max_width - 1);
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

pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    let padding = text.len() - body.len();
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0usize);
    for byte in body.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = (held << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    (padding <= 2 && text.len().is_multiple_of(4) && bits == padding * 2 && held == 0)
        .then_some(out)
}

pub fn build_protocol_attachments(
    attachments: &[ComposerAttachment],
) -> Result<Vec<MessageAttachment>, String> {
    if attachments.len() > MAX_COMPOSER_ATTACHMENTS {
        return Err(format!(
            "최대 {MAX_COMPOSER_ATTACHMENTS}개까지 첨부할 수 있습니다."
        ));
    }
    let mut out = Vec::with_capacity(attachments.len());
    let mut total_bytes = 0u64;
    for att in attachments {
        let bytes = std::fs::read(&att.path)
            .map_err(|err| format!("첨부 파일을 읽지 못했습니다 ({}): {err}", att.name))?;
        let len = bytes.len() as u64;
        if len == 0 {
            return Err(format!("빈 파일은 첨부할 수 없습니다: {}", att.name));
        }
        if len > MAX_COMPOSER_ATTACHMENT_BYTES {
            return Err(format!("8MB 이하 파일만 첨부할 수 있습니다: {}", att.name));
        }
        total_bytes = total_bytes.saturating_add(len);
        if total_bytes > MAX_COMPOSER_TOTAL_ATTACHMENT_BYTES {
            return Err("첨부 파일 합계는 12MB 이하만 가능합니다.".to_string());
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

fn attachment_chip_badge_label(att: &ComposerAttachment) -> Option<&'static str> {
    if att.kind == ComposerAttachmentKind::Image {
        return Some("IMG");
    }
    let mime = att.media_type.as_str();
    if mime.starts_with("video/") {
        return Some("VID");
    }
    if mime.starts_with("audio/") {
        return Some("AUD");
    }
    if mime == "application/zip" {
        return Some("ZIP");
    }
    if mime == "application/pdf"
        || mime == "application/rtf"
        || mime.starts_with("application/vnd.openxmlformats-officedocument.")
    {
        return Some("DOC");
    }
    let ext = Path::new(&att.name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "c"
            | "cc"
            | "cpp"
            | "h"
            | "hpp"
            | "cs"
            | "rb"
            | "php"
            | "sh"
            | "zsh"
            | "bash"
            | "sql"
            | "diff"
            | "patch"
            | "proto"
            | "graphql"
            | "gradle"
            | "html"
            | "htm"
            | "css"
            | "xml"
            | "yaml"
            | "yml"
            | "toml"
            | "json"
            | "jsonl"
            | "dockerfile"
    ) || att.name.eq_ignore_ascii_case("dockerfile")
    {
        return Some("CODE");
    }
    if mime.starts_with("text/") {
        return Some("TXT");
    }
    None
}

pub(crate) fn composer_probe_id(card: &impl gpui::Element) -> Option<&'static str> {
    match gpui::Element::id(card)? {
        ElementId::Name(name) => match *name {
            gpui::ArcCow::Borrowed(key) => Some(key),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComposerLayout {
    pub full: bool,
    pub inline_tools: bool,
    pub percent: bool,
    pub model: bool,
}
impl ComposerLayout {
    pub fn from_input(bounds: Option<Bounds<Pixels>>) -> Self {
        let width = bounds
            .map(|b| Self::card_width(b))
            .unwrap_or(component_size::COMPOSER_MAX_WIDTH);
        Self::for_width(width)
    }
    pub fn card_width(input: Bounds<Pixels>) -> f32 {
        f32::from(input.size.width) + space::both_sides(layout::FIELD_INSET)
    }
    pub fn for_width(width: f32) -> Self {
        Self {
            full: width >= layout::FULL,
            inline_tools: width >= layout::INLINE_TOOLS,
            percent: width >= layout::PERCENT,
            model: width >= layout::MODEL,
        }
    }
    pub fn button(self) -> f32 {
        if self.full {
            layout::SEND
        } else {
            layout::COMPACT_SEND
        }
    }
    pub fn actions(self) -> Div {
        div()
            .min_w(px(0.))
            .max_w_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(if self.full {
                layout::ACTION_GAP
            } else {
                space::S0_5U
            }))
    }
    pub fn extras(self, folded: bool) -> Div {
        div()
            .min_w_0()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(layout::ACTION_GAP))
            .when(folded, |d| d.flex_wrap())
    }
    pub fn tools(
        self,
        button: impl IntoElement,
        extras: Option<Div>,
        folded: bool,
        open: bool,
        palette: &'static ThemePalette,
        pick: Option<impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>,
    ) -> (Div, Option<Div>) {
        let strip = div()
            .flex_1()
            .min_w(px(self.button()))
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(layout::ACTION_GAP))
            .child(button);
        if !folded {
            return (strip.children(extras), None);
        }
        let tray = open.then(|| {
            let content = extras.unwrap_or_else(|| self.extras(true));
            div()
                .w_full()
                .min_w_0()
                .pt(px(layout::TOOLBAR_GAP))
                .child(content.when_some(pick, |d, pick| {
                    d.child(
                        div()
                            .id("composer-pick-file")
                            .tab_index(0)
                            .rounded(px(radius::MD))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .focus(|s| s.bg(rgb(palette.s3)))
                            .cursor_pointer()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .whitespace_nowrap()
                            .on_click(pick)
                            .child("파일 추가"),
                    )
                }))
        });
        (strip, tray)
    }
    pub fn toolbar(self) -> Div {
        div()
            .w_full()
            .min_w(px(0.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(if self.full { space::S2U } else { space::S0_5U }))
            .min_h(px(self.button()))
    }
    pub fn field(self) -> Div {
        div().w_full().min_w(px(0.)).px(px(layout::TEXT_INSET))
    }
    pub fn submit(self) -> Div {
        div()
            .size(px(self.button()))
            .flex_shrink_0()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
    }
    pub fn context(
        self,
        display: &SessionContextDisplayModel,
        expanded: bool,
        palette: &'static ThemePalette,
        toggle: ContextToggleBounds,
        can_configure: bool,
    ) -> Stateful<Div> {
        let percent = display
            .used_percent_clamped
            .filter(|p| p.is_finite())
            .map(|p| p.clamp(0., 100.));
        let ring = crate::ui_components::usage_ring(
            percent,
            palette.ring,
            component_size::ICON_LG,
            palette,
        );
        div()
            .id("thread-context-toggle")
            .tab_index(0)
            .focus(|s| s.bg(rgb(palette.s3)))
            .relative()
            .child(
                gpui::canvas(
                    move |bounds, _, _| {
                        if let Ok(mut guard) = toggle.lock() {
                            *guard = Some(bounds);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .cursor_pointer()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .h(px(self.button()))
            .min_w(px(self.button()))
            .px(px(space::S1_5U))
            .gap(px(space::S1U))
            .rounded(px(radius::MD))
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg2))
            .hover(|s| s.bg(rgb(palette.s2)))
            .when(expanded, |d| d.bg(rgb(palette.s3)))
            .tooltip(crate::ui_components::build_room_hint_tooltip(
                if display.stale {
                    "갱신 실패 · 이전 사용량"
                } else if can_configure {
                    "컨텍스트 사용량 및 압축 설정"
                } else {
                    "컨텍스트 사용량"
                },
                palette,
            ))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(component_size::ICON_LG))
                    .child(div().absolute().inset_0().child(ring))
                    .children(
                        display
                            .meter_mark()
                            .filter(|_| display.stale || !self.percent),
                    ),
            )
            .child("컨텍스트")
            .when(self.percent, |d| {
                d.child(percent.map_or_else(|| "—".to_owned(), |p| format!("{p:.0}%")))
            })
    }
}

pub(crate) fn context_toggle_hit(
    toggle: Option<Bounds<Pixels>>,
    position: gpui::Point<Pixels>,
) -> bool {
    toggle.is_some_and(|bounds| bounds.contains(&position))
}

pub(crate) type ContextToggleBounds = std::sync::Arc<std::sync::Mutex<Option<Bounds<Pixels>>>>;

pub(crate) fn clear_context_toggle_bounds(bounds: &ContextToggleBounds) {
    if let Ok(mut guard) = bounds.lock() {
        *guard = None;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionContextDisplayModel {
    pub model_label: Option<String>,
    pub is_observed: bool,
    pub stale: bool,
    pub usage_summary: String,
    pub used_percent_clamped: Option<f32>,
    pub owner_label: &'static str,
    pub source_label: &'static str,
    pub policy_summary: String,
    pub counts_summary: String,
    pub can_release_override: bool,
    pub is_provider_delegated: bool,
}

impl SessionContextDisplayModel {
    pub(crate) fn meter_mark(&self) -> Option<&'static str> {
        if self.stale {
            Some("!")
        } else if !self.is_observed {
            Some("–")
        } else {
            None
        }
    }

    pub(crate) fn with_freshness(mut self, stale: bool) -> Self {
        self.stale = stale;
        if stale {
            self.usage_summary = format!("갱신 실패 · 이전 사용량\n{}", self.usage_summary);
        }
        self
    }
}

pub(crate) fn context_card<T: 'static>(
    bounds: Bounds<Pixels>,
    toggle_bounds: ContextToggleBounds,
    display: &SessionContextDisplayModel,
    palette: &'static ThemePalette,
    window: &Window,
    cx: &mut Context<T>,
    close_panel: fn(&mut T),
) -> (Stateful<Div>, Pixels) {
    let width = (bounds.size.width + px(crate::theme::composer_layout::FIELD_INSET) * 2.)
        .min(px(crate::theme::composer_layout::PANEL));
    let top = bounds.top() - px(space::S6U);
    let top = top.min(window.viewport_size().height);
    let close = div()
        .id("thread-context-close")
        .size(px(crate::theme::component_size::CONTROL_SM))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            close_panel(this);
            cx.notify();
        }))
        .child(icon_svg(
            IconName::Close,
            crate::theme::component_size::ICON_MD,
            rgb(palette.fg2).into(),
        ));
    let mut card = div()
        .id("thread-context-compaction-card")
        .w(width)
        .max_h((top - px(space::S2U)).max(px(space::S8U)))
        .overflow_y_scroll()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.nara_lift()))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.fg2))
        .on_mouse_down_out(cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
            let toggle = toggle_bounds.lock().ok().and_then(|guard| *guard);
            if !context_toggle_hit(toggle, ev.position) {
                close_panel(this);
                cx.notify();
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_shrink_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("컨텍스트"),
                )
                .child(close),
        )
        .child(
            div()
                .id("thread-context-usage-reading")
                .flex_shrink_0()
                .child(display.usage_summary.clone()),
        );
    if let Some(pct) = display.used_percent_clamped {
        card = card.child(
            div()
                .w_full()
                .flex_shrink_0()
                .h(px(space::S1U))
                .rounded_full()
                .bg(rgb(palette.s3))
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(rgb(palette.ring))
                        .w(gpui::relative(pct / 100.)),
                ),
        );
    }
    if let Some(label) = display.model_label.clone() {
        card = card.child(div().flex_shrink_0().truncate().child(label));
    }
    card = card
        .child(
            div()
                .id("thread-context-policy-summary")
                .flex_shrink_0()
                .child(format!(
                    "{} · {}",
                    display.source_label, display.policy_summary
                )),
        )
        .child(
            div()
                .id("thread-context-compaction-counts")
                .flex_shrink_0()
                .text_color(rgb(palette.fg3))
                .child(display.counts_summary.clone()),
        );
    (card, top)
}

pub(crate) fn place_context_card(
    bounds: Bounds<Pixels>,
    top: Pixels,
    card: Stateful<Div>,
) -> gpui::AnyElement {
    gpui::deferred(
        gpui::anchored()
            .anchor(gpui::Corner::BottomRight)
            .position(gpui::point(
                bounds.right() + px(crate::theme::composer_layout::FIELD_INSET),
                top,
            ))
            .snap_to_window_with_margin(px(space::S2U))
            .child(card),
    )
    .with_priority(2)
    .into_any_element()
}

pub(crate) fn render_composer_card_with_height(
    palette: &ThemePalette,
    layout: ComposerLayout,
    compact_height: bool,
) -> Div {
    div()
        .relative()
        .w_full()
        .min_w(px(crate::theme::nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .min_h(px(if compact_height {
            crate::theme::nara_layout::ZERO_PX
        } else {
            layout::MIN_HEIGHT
        }))
        .max_w(px(crate::theme::thread_layout::READING_MAX_WIDTH_PX))
        .px(px(layout::INSET))
        .pt(px(if compact_height {
            space::S1U
        } else if layout.full {
            space::legacy::PX15
        } else {
            layout::PAD_TOP_COMPACT
        }))
        .pb(px(if compact_height {
            space::S1U
        } else if layout.full {
            layout::PAD_BOTTOM
        } else {
            layout::PAD_BOTTOM_COMPACT
        }))
        .rounded(px(component_size::COMPOSER_RADIUS))
        .bg(rgb(palette.nara_lift()))
}

pub(crate) type ComposerDropAction = Rc<dyn Fn(&ExternalPaths, &mut Window, &mut App)>;
pub(crate) type ComposerDragMoveAction =
    Rc<dyn Fn(&gpui::DragMoveEvent<ExternalPaths>, &mut Window, &mut App)>;

pub(crate) struct ComposerChrome {
    pub layout: ComposerLayout,
    pub notices: Vec<AnyElement>,
    pub attachments: Option<Stateful<Div>>,
    pub field: Div,
    pub tray: Option<Div>,
    pub toolbar: Div,
    pub on_drop: Option<ComposerDropAction>,
    pub on_drag_move: Option<ComposerDragMoveAction>,
}

pub(crate) fn composer_chrome(
    id: &'static str,
    parts: ComposerChrome,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    composer_chrome_with_height(id, parts, false, palette)
}

pub(crate) fn composer_chrome_with_height(
    id: &'static str,
    parts: ComposerChrome,
    compact_height: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let ComposerChrome {
        layout,
        notices,
        attachments,
        field,
        tray,
        toolbar,
        on_drop,
        on_drag_move,
    } = parts;
    let section_gap = if compact_height {
        space::S1U
    } else {
        layout::SECTION_GAP
    };
    let toolbar_gap = if compact_height {
        space::S1U
    } else {
        layout::TOOLBAR_GAP
    };
    render_composer_card_with_height(palette, layout, compact_height)
        .id(id)
        .when_some(on_drag_move, |card, on_drag_move| {
            card.on_drag_move::<ExternalPaths>(move |event, window, cx| {
                on_drag_move(event, window, cx)
            })
        })
        .when_some(on_drop, |card, on_drop| {
            let drop_bg = palette.tint_bg(palette.ember);
            card.drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(drop_bg))
                .on_drop::<ExternalPaths>(move |paths, window, cx| on_drop(paths, window, cx))
        })
        .when(!notices.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .min_w(px(crate::theme::nara_layout::ZERO_PX))
                    .flex()
                    .flex_col()
                    .gap(px(toolbar_gap))
                    .pb(px(section_gap))
                    .children(notices),
            )
        })
        .when_some(attachments, |card, strip| {
            card.child(
                div()
                    .w_full()
                    .min_w(px(crate::theme::nara_layout::ZERO_PX))
                    .flex_shrink_0()
                    .pb(px(section_gap))
                    .child(strip),
            )
        })
        .child(field.flex_shrink_0())
        .children(tray)
        .child(toolbar.flex_shrink_0().mt(px(toolbar_gap)))
}

pub(crate) fn composer_tool_button(
    id: &'static str,
    label: &'static str,
    active: bool,
    enabled: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::PILL))
        .bg(rgb(if active { palette.s3 } else { palette.s2 }))
        .hover(|s| s.bg(rgb(palette.s3)))
        .focus(|s| s.bg(rgb(palette.s3)))
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(rgb(match (enabled, active) {
            (false, _) => palette.fg4,
            (true, true) => palette.fg,
            (true, false) => palette.fg2,
        }))
        .cursor_pointer()
        .when(active, |d| {
            d.child(
                div()
                    .size(px(space::S1_5U))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb(palette.ember)),
            )
        })
        .child(label)
}

fn render_attachment_badge(palette: &ThemePalette, label: &'static str) -> Div {
    let (text, background, _) = palette.chip_colors();
    div()
        .flex_shrink_0()
        .px(px(space::legacy::PX5))
        .py(px(space::legacy::PX1_5))
        .rounded(px(radius::XS))
        .bg(background)
        .text_size(px(type_scale::legacy::T9_5))
        .font_weight(FontWeight::BOLD)
        .text_color(text)
        .child(label)
}

enum AttachmentThumbnail {}

impl Asset for AttachmentThumbnail {
    type Source = PathBuf;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(path: PathBuf, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let other_format = ImageAssetLoader::load(path.clone().into(), cx);
        async move {
            match load_attachment_thumbnail(&path)? {
                Some(thumbnail) => Ok(thumbnail),
                None => other_format.await,
            }
        }
    }
}

fn load_attachment_thumbnail(path: &Path) -> Result<Option<Arc<RenderImage>>, ImageCacheError> {
    const LONGEST_KEPT_RATIO: u32 = 2;
    const MAX_ANIMATED_DECODE_ALLOC_BYTES: u64 = 2 * 1024 * 1024 * 1024;
    let bytes = std::fs::read(path)?;
    let Ok(format) = image::guess_format(&bytes) else {
        return Ok(None);
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format);
    if matches!(format, image::ImageFormat::Gif | image::ImageFormat::WebP) {
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(MAX_ANIMATED_DECODE_ALLOC_BYTES);
        reader.limits(limits);
    }
    let mut decoded = reader.decode()?;
    let (width, height) = (decoded.width(), decoded.height());
    let short_side = width.min(height);
    let kept_side = |side: u32| {
        let kept = side.min(short_side * LONGEST_KEPT_RATIO);
        kept + (side - kept) % 2
    };
    let (kept_width, kept_height) = (kept_side(width), kept_side(height));
    if (kept_width, kept_height) != (width, height) {
        decoded = decoded.crop_imm(
            (width - kept_width) / 2,
            (height - kept_height) / 2,
            kept_width,
            kept_height,
        );
    }
    let thumb_side = crate::composer_ux::ATTACHMENT_THUMB_SIZE_PX * INLINE_THUMB_PIXEL_SCALE;
    let mut pixels = shrink_by(decoded, thumb_side / short_side as f32);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Some(Arc::new(RenderImage::new([image::Frame::new(
        pixels,
    )]))))
}

pub(crate) fn render_nara_attachment_strip(
    id_prefix: &'static str,
    attachments: &[ComposerAttachment],
    image_numbers: &[Option<usize>],
    palette: &'static ThemePalette,
    disabled: bool,
    on_remove: impl Fn(PathBuf, &mut Window, &mut App) + Clone + 'static,
) -> Option<Stateful<Div>> {
    use crate::composer_ux;
    use crate::ui_components::build_room_hint_tooltip;
    if attachments.is_empty() {
        return None;
    }
    let mut strip = div()
        .id(ElementId::Name(format!("{id_prefix}-strip").into()))
        .w_full()
        .min_w(px(crate::theme::nara_layout::ZERO_PX))
        .h(px(composer_ux::ATTACHMENT_TRAY_HEIGHT_PX))
        .flex()
        .flex_nowrap()
        .items_center()
        .gap(px(composer_ux::ATTACHMENT_CARD_GAP_PX))
        .overflow_x_scroll();
    for (idx, att) in attachments.iter().enumerate() {
        let image_number = image_numbers.get(idx).copied().flatten();
        let size_label = format_attachment_size(att.size_bytes);
        let detail = match image_number {
            Some(num) => format!(
                "이미지 {num}, {} · {} · {size_label}",
                att.name, att.media_type
            ),
            None => format!("{} · {} · {size_label}", att.name, att.media_type),
        };
        let thumb_inner: AnyElement = if image_number.is_some() {
            let path = att.path.clone();
            gpui::img(move |window: &mut Window, cx: &mut App| {
                window.use_asset::<AssetLogger<AttachmentThumbnail>>(&path, cx)
            })
            .size(px(composer_ux::ATTACHMENT_THUMB_SIZE_PX))
            .rounded(px(radius::SM))
            .object_fit(gpui::ObjectFit::Cover)
            .into_any_element()
        } else {
            div()
                .size(px(composer_ux::ATTACHMENT_THUMB_SIZE_PX))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s3))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(
                    IconName::File,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .into_any_element()
        };
        let mut info = div()
            .absolute()
            .left(px(composer_ux::ATTACHMENT_INFO_X_PX))
            .top(px(0.0))
            .w(px(composer_ux::ATTACHMENT_INFO_WIDTH_PX))
            .h(px(composer_ux::ATTACHMENT_CARD_HEIGHT_PX));
        if let Some(num) = image_number {
            info = info.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(composer_ux::ATTACHMENT_BADGE_Y_PX))
                    .w(px(composer_ux::ATTACHMENT_BADGE_WIDTH_PX))
                    .h(px(composer_ux::ATTACHMENT_BADGE_HEIGHT_PX))
                    .rounded(px(radius::XS))
                    .bg(rgb(palette.s3))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(format!("#{num}")),
            );
        }
        info = info.child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(composer_ux::ATTACHMENT_NAME_Y_PX))
                .w(px(composer_ux::ATTACHMENT_INFO_WIDTH_PX))
                .h(px(composer_ux::ATTACHMENT_NAME_HEIGHT_PX))
                .overflow_hidden()
                .truncate()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(att.name.clone()),
        );
        let mut card = div()
            .id((id_prefix, idx))
            .relative()
            .flex_shrink_0()
            .w(px(composer_ux::ATTACHMENT_CARD_WIDTH_PX))
            .h(px(composer_ux::ATTACHMENT_CARD_HEIGHT_PX))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .overflow_hidden()
            .tooltip(build_room_hint_tooltip(detail, palette))
            .child(
                div()
                    .absolute()
                    .left(px(composer_ux::ATTACHMENT_THUMB_OFFSET_PX))
                    .top(px(composer_ux::ATTACHMENT_THUMB_OFFSET_PX))
                    .size(px(composer_ux::ATTACHMENT_THUMB_SIZE_PX))
                    .rounded(px(radius::SM))
                    .overflow_hidden()
                    .child(thumb_inner),
            )
            .child(info);
        if !disabled {
            let path = att.path.clone();
            let key_path = path.clone();
            let remove = on_remove.clone();
            let key_remove = on_remove.clone();
            let remove_label = match image_number {
                Some(num) => format!("이미지 {num}, {} 빼기", att.name),
                None => format!("{} 삭제", att.name),
            };
            card = card.child(
                div()
                    .id(ElementId::Name(format!("{id_prefix}-rm-{idx}").into()))
                    .absolute()
                    .left(px(composer_ux::ATTACHMENT_REMOVE_X_PX))
                    .top(px(composer_ux::ATTACHMENT_REMOVE_Y_PX))
                    .size(px(composer_ux::ATTACHMENT_REMOVE_SIZE_PX))
                    .rounded(px(radius::MD))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .tooltip(build_room_hint_tooltip(remove_label, palette))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .focus(|s| s.bg(rgb(palette.s3)))
                    .on_key_down(move |event, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            key_remove(key_path.clone(), window, cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| remove(path.clone(), window, cx))
                    .child(icon_svg(
                        IconName::Close,
                        component_size::ICON_MD,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            );
        }
        strip = strip.child(card);
    }
    Some(strip)
}

pub(crate) fn render_attachment_strip(
    id_prefix: &'static str,
    attachments: &[ComposerAttachment],
    palette: &'static ThemePalette,
    disabled: bool,
    on_remove: impl Fn(PathBuf, &mut Window, &mut App) + Clone + 'static,
) -> Option<Stateful<Div>> {
    use crate::ui_components::build_room_hint_tooltip;
    if attachments.is_empty() {
        return None;
    }
    let mut strip = div()
        .id(ElementId::Name(format!("{id_prefix}-strip").into()))
        .w_full()
        .min_w(px(crate::theme::nara_layout::ZERO_PX))
        .flex()
        .flex_nowrap()
        .items_center()
        .gap(px(space::S2U))
        .overflow_x_scroll();
    for (idx, att) in attachments.iter().enumerate() {
        let kind_badge = if let Some(badge_label) = attachment_chip_badge_label(att) {
            render_attachment_badge(palette, badge_label)
        } else {
            div().flex_shrink_0().child(icon_svg(
                IconName::File,
                component_size::ICON_MD,
                Hsla::from(rgb(palette.fg3)),
            ))
        };
        let size_label = format_attachment_size(att.size_bytes);
        let detail = format!("{} · {} · {size_label}", att.name, att.media_type);
        let mut pill = div()
            .id((id_prefix, idx))
            .flex_shrink_0()
            .max_w(px(layout::CHIP_MAX_WIDTH))
            .h(px(layout::CHIP_HEIGHT))
            .overflow_hidden()
            .whitespace_nowrap()
            .pl(px(space::S2_5U))
            .pr(px(if disabled { space::S2_5U } else { space::S1U }))
            .rounded(px(radius::LG))
            .bg(rgb(if palette.mode == crate::theme::ThemeMode::Light {
                palette.s1
            } else {
                palette.s2
            }))
            .tooltip(build_room_hint_tooltip(detail, palette))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(kind_badge)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .child(att.name.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(size_label),
            );
        if !disabled {
            let path = att.path.clone();
            let key_path = path.clone();
            let remove = on_remove.clone();
            let key_remove = on_remove.clone();
            pill = pill.child(
                div()
                    .id(ElementId::Name(format!("{id_prefix}-rm-{idx}").into()))
                    .flex_shrink_0()
                    .size(px(component_size::CONTROL_SM))
                    .rounded(px(radius::MD))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .tooltip(build_room_hint_tooltip(
                        format!("{} 삭제", att.name),
                        palette,
                    ))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .focus(|s| s.bg(rgb(palette.s3)))
                    .on_key_down(move |event, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            key_remove(key_path.clone(), window, cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| remove(path.clone(), window, cx))
                    .child(icon_svg(
                        IconName::Close,
                        component_size::ICON_MD,
                        Hsla::from(rgb(palette.fg3)),
                    )),
            );
        }
        strip = strip.child(pill);
    }
    Some(strip)
}

pub(crate) trait ComposerToolHost: Sized + 'static {
    fn prepare_tool_tray(&mut self, cx: &mut Context<Self>) -> &mut bool;
    fn choose_attachment(&mut self, cx: &mut Context<Self>);

    fn activate_composer_tools(&mut self, folded: bool, cx: &mut Context<Self>) {
        if !folded {
            self.choose_attachment(cx);
            return;
        }
        let open = self.prepare_tool_tray(cx);
        *open = !*open;
        cx.notify();
    }
}

pub(crate) fn render_attach_button(
    id: &'static str,
    layout: ComposerLayout,
    palette: &'static ThemePalette,
    disabled: bool,
    tray: Option<bool>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let expanded = tray == Some(true);
    let hint = match tray {
        Some(true) => "도구 펼쳐짐 · 닫기 (Esc)",
        Some(false) => "도구 접힘 · 파일과 도구 열기",
        None => "파일 추가",
    };
    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .size(px(layout.button()))
        .rounded(px(radius::MD))
        .when(expanded, |d| d.bg(rgb(palette.s2)))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(crate::ui_components::build_room_hint_tooltip(hint, palette))
        .child(icon_svg(
            if expanded {
                IconName::Close
            } else {
                IconName::Plus
            },
            component_size::ICON_LG,
            Hsla::from(rgb(if disabled { palette.fg4 } else { palette.fg3 })),
        ));
    if !disabled {
        let on_click = Rc::new(on_click);
        let on_key = Rc::clone(&on_click);
        btn = btn
            .focusable()
            .tab_index(0)
            .focus(|s| s.bg(rgb(palette.s2)))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.s2)))
            .on_key_down(move |event, window, cx| {
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    on_key(window, cx);
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                on_click(window, cx);
            });
    }
    btn
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ComposerSendButtonColors {
    pub bg: Rgba,
    pub fg: Rgba,
}

impl ComposerSendButtonColors {
    pub fn primary(palette: &ThemePalette, enabled: bool) -> Self {
        if enabled {
            let (bg, fg) = primary_action_style(palette, true);
            Self { bg, fg }
        } else {
            Self {
                bg: rgb(palette.s3),
                fg: rgb(palette.fg3),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ComposerSendButton {
    pub id: &'static str,
    pub colors: ComposerSendButtonColors,
    pub icon: IconName,
    pub tooltip: &'static str,
}

impl ComposerSendButton {
    pub fn standard(id: &'static str, palette: &ThemePalette, enabled: bool) -> Self {
        Self {
            id,
            colors: ComposerSendButtonColors::primary(palette, enabled),
            icon: IconName::ArrowUp,
            tooltip: "메시지 보내기",
        }
    }

    pub fn with_icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }

    pub fn with_colors(mut self, colors: ComposerSendButtonColors) -> Self {
        self.colors = colors;
        self
    }

    pub fn with_tooltip(mut self, tooltip: &'static str) -> Self {
        self.tooltip = tooltip;
        self
    }
}

pub(crate) fn render_composer_send_button(
    spec: ComposerSendButton,
    layout: ComposerLayout,
    palette: &'static ThemePalette,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let on_click = Rc::new(on_click);
    let on_key = Rc::clone(&on_click);
    let tooltip = crate::ui_components::build_room_hint_tooltip(spec.tooltip, palette);
    let icon = icon_svg(
        spec.icon,
        component_size::ICON_LG,
        Hsla::from(spec.colors.fg),
    );
    layout
        .submit()
        .id(spec.id)
        .focusable()
        .tab_index(0)
        .bg(spec.colors.bg)
        .hover(|s| s.opacity(crate::theme::opacity::HOVER))
        .active(|s| s.opacity(crate::theme::opacity::ACTIVE))
        .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
        .cursor_pointer()
        .tooltip(tooltip)
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                on_key(window, cx);
            }
        })
        .on_click(move |_, window, cx| {
            on_click(window, cx);
        })
        .child(icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefill_merge_keeps_the_typed_draft_and_appends_new_text_once() {
        let merged = "draft\n\ntask";
        assert_eq!(merge_prefill_text("", "  task  "), Some("task".to_string()));
        assert_eq!(
            merge_prefill_text("draft", "task"),
            Some(merged.to_string())
        );
        assert_eq!(merge_prefill_text(merged, "task"), Some(merged.to_string()));
        assert_eq!(merge_prefill_text("draft", "   "), None);
    }

    #[test]
    fn prefill_merge_preserves_draft_whitespace_verbatim() {
        let draft = "    indented line\n\tsecond\n";
        assert_eq!(
            merge_prefill_text(draft, "  task-1  "),
            Some("    indented line\n\tsecond\n\ntask-1".to_string())
        );
        assert_eq!(
            merge_prefill_text("draft\n\n", "task-1"),
            Some("draft\n\ntask-1".to_string())
        );
        assert_eq!(
            merge_prefill_text("  draft  ", "task-1"),
            Some("  draft  \n\ntask-1".to_string())
        );
    }

    #[test]
    fn prefill_merge_does_not_treat_a_longer_task_as_a_duplicate() {
        assert_eq!(
            merge_prefill_text("task-10", "task-1"),
            Some("task-10\n\ntask-1".to_string())
        );
        assert_eq!(
            merge_prefill_text("see task-1x here\n", "task-1"),
            Some("see task-1x here\n\ntask-1".to_string())
        );
    }

    #[test]
    fn prefill_merge_keeps_the_draft_unchanged_for_an_exact_duplicate_block() {
        for (draft, incoming) in [
            ("task-1", "task-1"),
            ("  task-1\n", "task-1"),
            ("intro\n\ntask-1\n", " task-1 "),
            ("intro\n\tbranch: a\n\tbody\n", "branch: a\n\tbody"),
        ] {
            assert_eq!(merge_prefill_text(draft, incoming), Some(draft.to_string()));
        }
    }

    #[test]
    fn composer_layout_reserves_actions_at_compact_widths() {
        assert_eq!(
            ComposerLayout::from_input(None),
            ComposerLayout::for_width(component_size::COMPOSER_MAX_WIDTH)
        );
        for (width, expected) in [
            (780., (true, true, true)),
            (358., (false, true, true)),
            (288., (false, false, true)),
            (207., (false, false, false)),
        ] {
            let layout = ComposerLayout::for_width(width);
            assert_eq!((layout.full, layout.percent, layout.model), expected);
            assert!(layout.button() * 4.0 + 2.0 * layout::INSET + space::S2U <= width);
        }
    }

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
    fn wiping_leaves_no_text_selection_or_composition() {
        let mut buf = ComposerBuffer::with_max_bytes(64);
        buf.replace_and_mark_text_in_range(None, "http://127.0.0.1/?code=한", None);
        buf.wipe();
        assert_eq!(buf, ComposerBuffer::with_max_bytes(64));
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

        let long_ko =
            "안녕하세요입력창이오른쪽테두리를넘어가지않도록자동줄바꿈이정확하게동작해야합니다";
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
        assert_eq!(decode_base64("").as_deref(), Some(b"".as_slice()));
        assert_eq!(decode_base64("Zg==").as_deref(), Some(b"f".as_slice()));
        assert_eq!(decode_base64("Zm8=").as_deref(), Some(b"fo".as_slice()));
        assert_eq!(decode_base64("Zm9v").as_deref(), Some(b"foo".as_slice()));
        assert_eq!(
            decode_base64("Zm9vYmFy").as_deref(),
            Some(b"foobar".as_slice())
        );
        assert_eq!(decode_base64("Zh=="), None);
        assert_eq!(decode_base64("Zg==Zg=="), None);
        assert_eq!(decode_base64("AB="), None);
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
            &[
                png_path.clone(),
                txt_path.clone(),
                png_path.clone(),
                dir.clone(),
            ],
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
        assert_eq!(
            wire_json[0]["source"]["data"],
            encode_base64(&[0x89, b'P', b'N', b'G'])
        );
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
    fn attachment_thumbnail_shows_the_visible_center_without_enlarging() {
        let root = std::env::temp_dir().join(format!(
            "afdesk-composer-thumb-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let hidden = root.join(".worktree");
        std::fs::create_dir_all(&hidden).unwrap();
        for (width, height, thumb_width, thumb_height) in [
            (1200, 9000, 88, 176),
            (100, 8000, 88, 176),
            (4000, 30, 60, 30),
            (2880, 1800, 141, 88),
            (20, 24, 20, 24),
            (33, 16, 33, 16),
        ] {
            let path = hidden.join(format!("{width}x{height}.png"));
            image::RgbImage::from_fn(width, height, |x, y| {
                let from_center = (x.abs_diff(width / 2)).max(y.abs_diff(height / 2));
                image::Rgb(if from_center <= width.min(height) {
                    [200, 120, 40]
                } else {
                    [0, 0, 0]
                })
            })
            .save(&path)
            .unwrap();

            let thumbnail = load_attachment_thumbnail(&path)
                .expect("read attachment")
                .expect("known image format");
            let size = thumbnail.size(0);
            assert_eq!((size.width.0, size.height.0), (thumb_width, thumb_height));
            assert!(
                thumbnail
                    .as_bytes(0)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [40, 120, 200, 255])
            );
        }

        let mut gif = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
            for pixels in [
                [200, 120, 40, 255, 0, 0, 0, 0],
                [10, 20, 30, 255, 10, 20, 30, 255],
            ] {
                let frame = image::RgbaImage::from_raw(2, 1, pixels.to_vec()).unwrap();
                encoder.encode_frame(image::Frame::new(frame)).unwrap();
            }
        }
        gif[6..10].copy_from_slice(&[5, 0, 3, 0]);
        let first_frame = gif
            .windows(9)
            .position(|bytes| *bytes == [0x2C, 0, 0, 0, 0, 2, 0, 1, 0])
            .unwrap();
        gif[first_frame + 1..first_frame + 5].copy_from_slice(&[2, 0, 1, 0]);
        let gif_path = hidden.join("offset.gif");
        std::fs::write(&gif_path, gif).unwrap();
        let thumbnail = load_attachment_thumbnail(&gif_path)
            .expect("read gif")
            .expect("known gif format");
        let size = thumbnail.size(0);
        assert_eq!((size.width.0, size.height.0), (5, 3));
        assert_eq!(thumbnail.frame_count(), 1);
        for (ix, pixel) in thumbnail
            .as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            if ix == 5 + 2 {
                assert_eq!(*pixel, [40, 120, 200, 255]);
            } else {
                assert_eq!(pixel[3], 0);
            }
        }

        let unknown_path = hidden.join("unknown.png");
        std::fs::write(&unknown_path, b"no image magic bytes").unwrap();
        assert!(matches!(load_attachment_thumbnail(&unknown_path), Ok(None)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn attachment_size_and_name_truncation_format_cleanly() {
        assert_eq!(format_attachment_size(512), "512 B");
        assert_eq!(format_attachment_size(2048), "2.0 KB");
        assert_eq!(format_attachment_size(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(truncate_attachment_name("short.png", 20), "short.png");
        let truncated = truncate_attachment_name("very-long-screenshot-filename-2026.png", 18);
        assert!(truncated.ends_with(".png"));
        assert!(display_width(&truncated) <= 18);

        let ko_truncated = truncate_attachment_name("스크린샷 2026-12-04 오후 10.16.03.png", 26);
        assert!(ko_truncated.ends_with(".png"));
        assert!(display_width(&ko_truncated) <= 26);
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

    #[test]
    fn clipboard_images_and_attachment_limits_match_server_contract() {
        let dir = std::env::temp_dir().join(format!(
            "agentflow-composer-clipboard-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        assert_eq!(
            detect_attachment_kind_and_mime(Path::new("photo.HEIC")),
            (ComposerAttachmentKind::Image, "image/heic")
        );
        assert_eq!(
            detect_attachment_kind_and_mime(Path::new("scan.tiff")),
            (ComposerAttachmentKind::Image, "image/tiff")
        );
        assert_eq!(
            detect_attachment_kind_and_mime(Path::new("bitmap.bmp")),
            (ComposerAttachmentKind::Image, "image/bmp")
        );
        assert_eq!(
            detect_attachment_kind_and_mime(Path::new("demo.MP4")),
            (ComposerAttachmentKind::File, "video/mp4")
        );
        assert_eq!(
            detect_attachment_kind_and_mime(Path::new("screen.mov")),
            (ComposerAttachmentKind::File, "video/quicktime")
        );
        assert_eq!(
            detect_attachment_kind_and_mime(Path::new("clip.webm")),
            (ComposerAttachmentKind::File, "video/webm")
        );
        for (name, expected_mime, expected_badge) in [
            ("voice.mp3", "audio/mpeg", Some("AUD")),
            ("sound.wav", "audio/wav", Some("AUD")),
            ("memo.m4a", "audio/mp4", Some("AUD")),
            ("track.ogg", "audio/ogg", Some("AUD")),
            ("lossless.flac", "audio/flac", Some("AUD")),
            ("clip.aac", "audio/aac", Some("AUD")),
            (
                "spec.docx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                Some("DOC"),
            ),
            (
                "budget.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                Some("DOC"),
            ),
            (
                "deck.pptx",
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                Some("DOC"),
            ),
            ("note.rtf", "application/rtf", Some("DOC")),
            ("archive.zip", "application/zip", Some("ZIP")),
            ("data.tsv", "text/tab-separated-values", Some("TXT")),
            ("events.jsonl", "text/plain", Some("CODE")),
            ("Cargo.toml", "application/toml", Some("CODE")),
            ("config.ini", "text/plain", Some("TXT")),
            ("schema.sql", "text/x-sql", Some("CODE")),
            ("fix.diff", "text/x-diff", Some("CODE")),
            ("fix.patch", "text/x-diff", Some("CODE")),
            ("main.go", "text/x-go", Some("CODE")),
            ("App.java", "text/x-java", Some("CODE")),
            ("Main.kt", "text/x-kotlin", Some("CODE")),
            ("build.gradle.kts", "text/x-kotlin", Some("CODE")),
            ("View.swift", "text/x-swift", Some("CODE")),
            ("lib.c", "text/x-c", Some("CODE")),
            ("lib.cc", "text/x-c++", Some("CODE")),
            ("lib.cpp", "text/x-c++", Some("CODE")),
            ("lib.h", "text/x-c", Some("CODE")),
            ("lib.hpp", "text/x-c++", Some("CODE")),
            ("Program.cs", "text/x-csharp", Some("CODE")),
            ("script.rb", "text/x-ruby", Some("CODE")),
            ("index.php", "text/x-php", Some("CODE")),
            ("run.sh", "text/x-shellscript", Some("CODE")),
            ("run.zsh", "text/x-shellscript", Some("CODE")),
            ("run.bash", "text/x-shellscript", Some("CODE")),
            ("service.proto", "text/x-protobuf", Some("CODE")),
            ("api.graphql", "text/x-graphql", Some("CODE")),
            ("settings.gradle", "text/x-gradle", Some("CODE")),
            ("mod.mjs", "text/javascript", Some("CODE")),
            ("mod.cjs", "text/javascript", Some("CODE")),
            ("App.jsx", "text/javascript", Some("CODE")),
            ("Dockerfile", "text/plain", Some("CODE")),
        ] {
            let (kind, mime) = detect_attachment_kind_and_mime(Path::new(name));
            assert_eq!(kind, ComposerAttachmentKind::File, "kind for {name}");
            assert_eq!(mime, expected_mime, "mime for {name}");
            let sample_att = ComposerAttachment {
                path: PathBuf::from(name),
                name: name.to_string(),
                size_bytes: 16,
                kind,
                media_type: mime.to_string(),
            };
            assert_eq!(
                attachment_chip_badge_label(&sample_att),
                expected_badge,
                "badge for {name}"
            );
        }

        let mp4_path = dir.join("demo.mp4");
        let mp4_bytes = [
            0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'm', b'p', b'4', b'2',
        ];
        std::fs::write(&mp4_path, mp4_bytes).unwrap();
        let mut mp4_pending = Vec::new();
        let (added_mp4, errs_mp4) = add_composer_attachments(&mut mp4_pending, &[mp4_path]);
        assert_eq!(added_mp4, 1);
        assert!(errs_mp4.is_empty());
        assert_eq!(mp4_pending[0].kind, ComposerAttachmentKind::File);
        assert_eq!(mp4_pending[0].media_type, "video/mp4");
        let mp4_wire = build_protocol_attachments(&mp4_pending).unwrap();
        let mp4_json = serde_json::to_value(&mp4_wire[0]).unwrap();
        assert_eq!(mp4_json["type"], "file");
        assert_eq!(mp4_json["mediaType"], "video/mp4");
        assert_eq!(mp4_json["source"]["data"], encode_base64(&mp4_bytes));

        let png_bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00];
        let clip_img = Image::from_bytes(ImageFormat::Png, png_bytes.clone());
        let clip_item = ClipboardItem::new_image(&clip_img);
        let extracted = clipboard_item_images(&clip_item);
        assert_eq!(extracted.len(), 1);

        let mut pending = Vec::new();
        let (added, errs) = add_composer_clipboard_images_in_dir(&mut pending, &extracted, &dir);
        assert_eq!(added, 1);
        assert!(errs.is_empty());
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, ComposerAttachmentKind::Image);
        assert_eq!(pending[0].media_type, "image/png");
        assert!(
            pending[0]
                .path
                .starts_with(std::fs::canonicalize(&dir).unwrap())
        );

        let wire = build_protocol_attachments(&pending).unwrap();
        assert_eq!(wire.len(), 1);
        let wire_json = serde_json::to_value(&wire[0]).unwrap();
        assert_eq!(wire_json["type"], "image");
        assert_eq!(wire_json["mediaType"], "image/png");
        assert_eq!(wire_json["source"]["data"], encode_base64(&png_bytes));

        let too_big_img = Image::from_bytes(
            ImageFormat::Png,
            vec![0x89; (MAX_COMPOSER_ATTACHMENT_BYTES + 1) as usize],
        );
        let (added_big, errs_big) =
            add_composer_clipboard_images_in_dir(&mut pending, &[too_big_img], &dir);
        assert_eq!(added_big, 0);
        assert_eq!(errs_big.len(), 1);
        assert!(errs_big[0].contains("8MB"));

        let five_mb_a = dir.join("five-a.png");
        let five_mb_b = dir.join("five-b.png");
        let five_mb_c = dir.join("five-c.png");
        let five_mb_payload = vec![0x89; 5 * 1024 * 1024];
        std::fs::write(&five_mb_a, &five_mb_payload).unwrap();
        std::fs::write(&five_mb_b, &five_mb_payload).unwrap();
        std::fs::write(&five_mb_c, &five_mb_payload).unwrap();

        let mut total_check = Vec::new();
        let (added_total, errs_total) =
            add_composer_attachments(&mut total_check, &[five_mb_a, five_mb_b, five_mb_c]);
        assert_eq!(added_total, 2);
        assert_eq!(errs_total.len(), 1);
        assert!(errs_total[0].contains("12MB"));

        let mut count_check = Vec::new();
        let small_paths: Vec<PathBuf> = (0..5)
            .map(|ix| {
                let p = dir.join(format!("small-{ix}.txt"));
                std::fs::write(&p, b"ok").unwrap();
                p
            })
            .collect();
        let (added_count, errs_count) = add_composer_attachments(&mut count_check, &small_paths);
        assert_eq!(added_count, MAX_COMPOSER_ATTACHMENTS);
        assert_eq!(count_check.len(), 4);
        assert_eq!(errs_count.len(), 1);
        assert!(errs_count[0].contains("4개"));

        let empty_file = dir.join("empty.txt");
        std::fs::write(&empty_file, b"").unwrap();
        let err_empty = ComposerAttachment::from_path(&empty_file).unwrap_err();
        assert!(err_empty.contains("빈 파일은 첨부할 수 없습니다"));

        let empty_clip = Image::from_bytes(ImageFormat::Png, Vec::new());
        let mut empty_clip_list = Vec::new();
        let (added_empty_clip, errs_empty_clip) =
            add_composer_clipboard_images_in_dir(&mut empty_clip_list, &[empty_clip], &dir);
        assert_eq!(added_empty_clip, 0);
        assert_eq!(errs_empty_clip.len(), 1);
        assert!(errs_empty_clip[0].contains("빈 파일은 첨부할 수 없습니다"));

        let bmp_1x1: Vec<u8> = vec![
            0x42, 0x4D, 0x3A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00,
            0x28, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00,
            0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00,
            0x00, 0x00,
        ];
        let bmp_clip = Image::from_bytes(ImageFormat::Bmp, bmp_1x1);
        let mut converted_list = Vec::new();
        let (added_bmp, errs_bmp) =
            add_composer_clipboard_images_in_dir(&mut converted_list, &[bmp_clip], &dir);
        assert_eq!(added_bmp, 1);
        assert!(errs_bmp.is_empty());
        #[cfg(target_os = "macos")]
        {
            assert_eq!(converted_list[0].media_type, "image/png");
            assert!(converted_list[0].name.ends_with(".png"));
            let written = std::fs::read(&converted_list[0].path).unwrap();
            assert!(written.starts_with(&PNG_MAGIC));
        }

        let stale_path = dir.join("clipboard-stale.png");
        std::fs::write(&stale_path, &png_bytes).unwrap();
        let user_path = dir.join("user-keep.png");
        std::fs::write(&user_path, &png_bytes).unwrap();
        prune_stale_clipboard_temp_files(&dir, Duration::ZERO);
        assert!(!stale_path.exists());
        assert!(user_path.exists());

        let mut real_clip_pending = Vec::new();
        let (added_real_clip, errs_real_clip) =
            add_composer_clipboard_images(&mut real_clip_pending, &[clip_img]);
        assert_eq!(added_real_clip, 1);
        assert!(errs_real_clip.is_empty());
        let clip_temp_path = real_clip_pending[0].path.clone();
        assert!(clip_temp_path.exists());
        assert!(remove_composer_attachment(
            &mut real_clip_pending,
            &clip_temp_path
        ));
        assert!(!clip_temp_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_temp_dir_and_files_enforce_owner_only_permissions_and_reject_symlinks() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!(
            "af-clip-sec-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let secure_dir = base.join("secure");
        let real_target = base.join("real-target");
        let symlink_dir = base.join("symlink-dir");
        std::fs::create_dir_all(&real_target).unwrap();
        std::os::unix::fs::symlink(&real_target, &symlink_dir).unwrap();

        let png = Image::from_bytes(ImageFormat::Png, PNG_MAGIC.to_vec());

        let mut list = Vec::new();
        let (added, errs) = add_composer_clipboard_images_in_dir(
            &mut list,
            std::slice::from_ref(&png),
            &secure_dir,
        );
        assert_eq!(added, 1);
        assert!(errs.is_empty());
        let dir_mode = std::fs::symlink_metadata(&secure_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let file_mode = std::fs::symlink_metadata(&list[0].path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600);

        let mut sym_list = Vec::new();
        let (sym_added, sym_errs) =
            add_composer_clipboard_images_in_dir(&mut sym_list, &[png], &symlink_dir);
        assert_eq!(sym_added, 0);
        assert_eq!(sym_errs.len(), 1);
        assert!(sym_list.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn composer_drag_selection_copy_cut_replace_and_korean_utf8_safety() {
        let sample = "한글 텍스트 드래그 복사 테스트\nSecond line AgentFlow";
        let mut buf = ComposerBuffer::new();
        buf.replace_text_in_range(None, sample);

        let mut drag = ComposerDragState::default();
        let drag_start = sample.find("텍스트").unwrap();
        let drag_end = sample.find(" 테스트").unwrap();
        drag.begin_click(&mut buf, drag_start + 1, 1, false);
        assert!(drag.active);
        assert_eq!(buf.selected_text(), None);

        assert!(drag.update_drag(&mut buf, drag_end + 2));
        assert_eq!(buf.selected_text().as_deref(), Some("텍스트 드래그 복사 "));
        assert!(drag.update_drag(&mut buf, drag_end));
        assert_eq!(buf.selected_text().as_deref(), Some("텍스트 드래그 복사"));
        assert!(!buf.is_selection_reversed());
        assert!(drag.end_drag());
        assert!(!drag.active);

        let rev_anchor = sample.find("복사").unwrap() + "복사".len();
        let rev_head = sample.find("드래그").unwrap();
        drag.begin_click(&mut buf, rev_anchor, 1, false);
        assert!(drag.update_drag(&mut buf, rev_head + 1));
        assert_eq!(buf.selected_text().as_deref(), Some("드래그 복사"));
        assert!(buf.is_selection_reversed());
        assert_eq!(buf.cursor_utf8(), rev_head);
        drag.end_drag();

        let word_pos = sample.find("드래그").unwrap() + 4;
        drag.begin_click(&mut buf, word_pos, 2, false);
        assert_eq!(buf.selected_text().as_deref(), Some("드래그"));
        let word_ext = sample.find("복사").unwrap() + 1;
        assert!(drag.update_drag(&mut buf, word_ext));
        assert_eq!(buf.selected_text().as_deref(), Some("드래그 복사"));
        drag.end_drag();

        let line2_pos = sample.find("AgentFlow").unwrap();
        drag.begin_click(&mut buf, line2_pos, 3, false);
        assert_eq!(
            buf.selected_text().as_deref(),
            Some("Second line AgentFlow")
        );
        drag.end_drag();

        buf.set_cursor_utf8(sample.find("복사").unwrap());
        buf.move_right_with_select(true);
        buf.move_right_with_select(true);
        assert_eq!(buf.selected_text().as_deref(), Some("복사"));

        let cut = buf.cut_selected();
        assert_eq!(cut.as_deref(), Some("복사"));
        assert_eq!(
            buf.text(),
            "한글 텍스트 드래그  테스트\nSecond line AgentFlow"
        );

        buf.select_all();
        assert_eq!(
            buf.selected_text().as_deref(),
            Some("한글 텍스트 드래그  테스트\nSecond line AgentFlow")
        );
        buf.replace_text_in_range(None, "첫째줄 한글\n둘째줄 English");
        assert_eq!(buf.text(), "첫째줄 한글\n둘째줄 English");

        buf.set_cursor_utf8(buf.text().find("한글").unwrap());
        buf.move_down_with_select(true);
        assert_eq!(buf.selected_text().as_deref(), Some("한글\n둘째줄 "));

        buf.replace_and_mark_text_in_range(None, "ㅎ", None);
        assert!(buf.is_composing());
        assert_eq!(buf.text(), "첫째줄 ㅎEnglish");
        assert_eq!(buf.cut_selected(), None);
        drag.begin_click(&mut buf, 0, 1, false);
        assert!(!buf.is_composing());
        assert_eq!(buf.cursor_utf8(), 0);
        drag.end_drag();

        let multiline_ws = "한글 테스트\n   다음줄";
        let nl_pos = multiline_ws.find('\n').unwrap();
        let r_end = word_range_at_utf8(multiline_ws, nl_pos);
        assert_eq!(&multiline_ws[r_end], "테스트");

        let empty_first = "\n   다음줄";
        assert_eq!(word_range_at_utf8(empty_first, 0), 0..0);
        let double_nl = "첫줄\n\n   셋째";
        let empty_mid_nl = double_nl.find("\n\n").unwrap() + 1;
        assert_eq!(
            word_range_at_utf8(double_nl, empty_mid_nl),
            empty_mid_nl..empty_mid_nl
        );
    }

    #[test]
    fn composer_buffer_enforces_byte_limit_on_utf8_boundaries() {
        let mut buf = ComposerBuffer::with_max_bytes(8);
        buf.replace_text_in_range(None, "가나다라");
        assert_eq!(buf.text(), "가나");
        assert_eq!(buf.selected_range(), 6..6);

        buf.replace_and_mark_text_in_range(None, "다라", None);
        assert_eq!(buf.text(), "가나");
        assert!(!buf.is_composing());

        buf.insert_newline();
        assert_eq!(buf.text(), "가나\n");
        buf.insert_newline();
        assert_eq!(buf.text(), "가나\n\n");
        buf.insert_newline();
        assert_eq!(buf.text(), "가나\n\n");

        let mut restored = ComposerBuffer::with_max_bytes(5);
        restored.restore_if_empty("가나다");
        assert_eq!(restored.text(), "가");
    }

    #[test]
    fn canvas_text_clamp_sanitizes_newlines_and_clamps_ranges() {
        let clamped = clamp_single_line_canvas_text("첫줄\r\n둘째줄", 4..99, Some(3..99), 8);
        assert!(!clamped.text.contains(['\r', '\n']));
        assert!(clamped.text.len() <= 8);
        assert!(clamped.selected.end <= clamped.text.len());
        assert!(clamped.text.is_char_boundary(clamped.selected.start));
        assert!(clamped.text.is_char_boundary(clamped.selected.end));
        assert!(
            clamped
                .marked
                .as_ref()
                .is_some_and(|r| r.end <= clamped.text.len())
        );

        let multi = clamp_multiline_canvas_text("a\r\nb\nc", 0..99, None, 4);
        assert!(!multi.text.contains('\r'));
        assert!(multi.text.len() <= 4);
        assert_eq!(multi.selected, 0..multi.text.len());
    }

    #[test]
    fn long_attachment_filenames_preserve_extension_and_width_limits() {
        assert_eq!(truncate_attachment_name("abcdef.png", 0), "");
        let tiny = truncate_attachment_name("abcdef.png", 4);
        assert!(display_width(&tiny) <= 4);
        assert!(tiny.ends_with('…'));

        let dotfile = truncate_attachment_name(".gitignore_very_long_hidden_filename", 18);
        assert!(display_width(&dotfile) <= 18);
        assert!(dotfile.ends_with('…'));

        let md = truncate_attachment_name("architecture_specification_final_v2.markdown", 18);
        assert!(md.ends_with(".markdown"));
        assert!(display_width(&md) <= 18);

        let wide = truncate_attachment_name(&format!("{}.png", "W".repeat(32)), 18);
        assert!(wide.ends_with(".png"));
        assert!(display_width(&wide) <= 18);
    }

    #[test]
    fn single_line_input_masking_and_cursor_utf8_handle_multibyte_boundaries() {
        assert_eq!(single_line_display_text("", true), "");
        assert_eq!(single_line_display_text("a\nb", false), "a b");
        assert_eq!(single_line_display_text("sk-한글", true), "•••••");

        assert_eq!(single_line_cursor_utf8("", true, 5, 0), 0);
        assert_eq!(single_line_cursor_utf8("sk-12", true, 3, 15), "•".len() * 3);
        assert_eq!(
            single_line_cursor_utf8("sk-12", true, 99, 15),
            "•".len() * 5
        );
        assert_eq!(single_line_cursor_utf8("가나", true, 4, 6), "•".len());
        assert_eq!(single_line_cursor_utf8("a\nb", false, 2, 3), 2);
        assert_eq!(single_line_cursor_utf8("a\nb", false, 99, 3), 3);
    }
}
