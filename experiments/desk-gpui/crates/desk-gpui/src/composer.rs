use std::ops::Range;
use std::time::Duration;

use gpui::{Context, Task};

use crate::ime::{offset_from_utf16, utf16_len};

pub const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(530);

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

fn offset_to_utf16(s: &str, utf8_offset: usize) -> usize {
    let clamped = s.floor_char_boundary(utf8_offset.min(s.len()));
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
}
