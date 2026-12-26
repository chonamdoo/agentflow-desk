use std::ops::Range;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImeComposition {
    marked_text: String,
    selected_utf16: Range<usize>,
}

impl ImeComposition {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn marked_text(&self) -> &str {
        &self.marked_text
    }

    #[cfg(test)]
    pub fn is_composing(&self) -> bool {
        !self.marked_text.is_empty()
    }

    pub fn marked_text_range(&self) -> Option<Range<usize>> {
        if self.marked_text.is_empty() {
            None
        } else {
            Some(0..utf16_len(&self.marked_text))
        }
    }

    pub fn selected_text_range(&self) -> Range<usize> {
        self.selected_utf16.clone()
    }

    pub fn text_for_range(
        &self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
    ) -> Option<String> {
        let total_utf16 = utf16_len(&self.marked_text);
        let start_u16 = range_utf16.start.min(total_utf16);
        let end_u16 = range_utf16.end.min(total_utf16).max(start_u16);
        let start_u8 = offset_from_utf16(&self.marked_text, start_u16);
        let end_u8 = offset_from_utf16(&self.marked_text, end_u16);
        *adjusted_range = Some(start_u16..end_u16);
        Some(self.marked_text[start_u8..end_u8].to_string())
    }

    pub fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) {
        let (start_u8, end_u8, start_u16) = self.resolve_utf8_range(range_utf16);
        let mut updated =
            String::with_capacity(self.marked_text.len() - (end_u8 - start_u8) + new_text.len());
        updated.push_str(&self.marked_text[..start_u8]);
        updated.push_str(new_text);
        updated.push_str(&self.marked_text[end_u8..]);
        self.marked_text = updated;

        if self.marked_text.is_empty() {
            self.selected_utf16 = 0..0;
            return;
        }

        let total_utf16 = utf16_len(&self.marked_text);
        let new_text_utf16 = utf16_len(new_text);
        self.selected_utf16 = match new_selected_range_utf16 {
            Some(rel) => {
                let s = (start_u16 + rel.start).min(total_utf16);
                let e = (start_u16 + rel.end).min(total_utf16).max(s);
                s..e
            }
            None => {
                let end = (start_u16 + new_text_utf16).min(total_utf16);
                end..end
            }
        };
    }

    pub fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
    ) -> Option<String> {
        let committed = if self.marked_text.is_empty() {
            new_text.to_string()
        } else {
            let (start_u8, end_u8, _) = self.resolve_utf8_range(range_utf16);
            let mut out = String::with_capacity(
                self.marked_text.len() - (end_u8 - start_u8) + new_text.len(),
            );
            out.push_str(&self.marked_text[..start_u8]);
            out.push_str(new_text);
            out.push_str(&self.marked_text[end_u8..]);
            out
        };
        self.marked_text.clear();
        self.selected_utf16 = 0..0;
        if committed.is_empty() {
            None
        } else {
            Some(committed)
        }
    }

    pub fn unmark_text(&mut self) -> Option<String> {
        self.selected_utf16 = 0..0;
        if self.marked_text.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.marked_text))
        }
    }

    pub fn cancel_composition(&mut self) {
        self.marked_text.clear();
        self.selected_utf16 = 0..0;
    }

    fn resolve_utf8_range(&self, range_utf16: Option<Range<usize>>) -> (usize, usize, usize) {
        let total_utf16 = utf16_len(&self.marked_text);
        match range_utf16 {
            Some(range) => {
                let start_u16 = range.start.min(total_utf16);
                let end_u16 = range.end.min(total_utf16).max(start_u16);
                let start_u8 = offset_from_utf16(&self.marked_text, start_u16);
                let end_u8 = offset_from_utf16(&self.marked_text, end_u16);
                (start_u8, end_u8, start_u16)
            }
            None => (0, self.marked_text.len(), 0),
        }
    }
}

pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn offset_from_utf16(s: &str, utf16_offset: usize) -> usize {
    let mut utf8_count = 0;
    let mut utf16_count = 0;
    for ch in s.chars() {
        if utf16_count >= utf16_offset {
            break;
        }
        utf16_count += ch.len_utf16();
        utf8_count += ch.len_utf8();
    }
    utf8_count
}

pub fn should_guard_ime_key(composing: bool, key: &str, key_code: Option<u32>) -> bool {
    if !desk_ui_kit::nara_layout::should_guard_ime_shortcut(composing, key_code) {
        return false;
    }
    matches!(key, "escape" | "enter" | "tab")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangul_composition_commit_cycle() {
        let mut ime = ImeComposition::new();
        assert!(!ime.is_composing());
        assert_eq!(ime.marked_text_range(), None);
        assert_eq!(ime.selected_text_range(), 0..0);

        ime.replace_and_mark_text_in_range(None, "ㅎ", Some(1..1));
        assert!(ime.is_composing());
        assert_eq!(ime.marked_text(), "ㅎ");
        assert_eq!(ime.marked_text_range(), Some(0..1));
        assert_eq!(ime.selected_text_range(), 1..1);

        ime.replace_and_mark_text_in_range(None, "하", Some(1..1));
        assert_eq!(ime.marked_text(), "하");

        ime.replace_and_mark_text_in_range(None, "한", Some(1..1));
        assert_eq!(ime.marked_text(), "한");

        let committed = ime.replace_text_in_range(None, "한");
        assert_eq!(committed.as_deref(), Some("한"));
        assert!(!ime.is_composing());
        assert_eq!(ime.marked_text_range(), None);
        assert_eq!(ime.selected_text_range(), 0..0);

        ime.replace_and_mark_text_in_range(None, "ㄱ", Some(1..1));
        assert_eq!(ime.marked_text(), "ㄱ");
        let committed2 = ime.replace_text_in_range(Some(0..1), "글");
        assert_eq!(committed2.as_deref(), Some("글"));
        assert!(!ime.is_composing());
    }

    #[test]
    fn hangul_backspace_decomposition_to_empty() {
        let mut ime = ImeComposition::new();
        ime.replace_and_mark_text_in_range(None, "한", Some(1..1));
        ime.replace_and_mark_text_in_range(None, "하", Some(1..1));
        ime.replace_and_mark_text_in_range(None, "ㅎ", Some(1..1));
        assert_eq!(ime.marked_text(), "ㅎ");

        ime.replace_and_mark_text_in_range(None, "", Some(0..0));
        assert!(!ime.is_composing());
        assert_eq!(ime.marked_text_range(), None);
        assert_eq!(ime.selected_text_range(), 0..0);
    }

    #[test]
    fn unmark_commits_preedit_for_han_eng_switch() {
        let mut ime = ImeComposition::new();
        ime.replace_and_mark_text_in_range(None, "가", Some(1..1));
        let committed = ime.unmark_text();
        assert_eq!(committed.as_deref(), Some("가"));
        assert!(!ime.is_composing());
        assert_eq!(ime.unmark_text(), None);
    }

    #[test]
    fn cancel_discards_preedit_without_commit() {
        let mut ime = ImeComposition::new();
        ime.replace_and_mark_text_in_range(None, "한", Some(1..1));
        ime.cancel_composition();
        assert!(!ime.is_composing());
        assert_eq!(ime.marked_text_range(), None);
    }

    #[test]
    fn text_for_range_and_partial_replace_work_with_surrogates() {
        let mut ime = ImeComposition::new();
        ime.replace_and_mark_text_in_range(None, "가😀나", Some(4..4));
        assert_eq!(ime.marked_text_range(), Some(0..4));

        let mut adjusted = None;
        let sub = ime.text_for_range(1..3, &mut adjusted);
        assert_eq!(sub.as_deref(), Some("😀"));
        assert_eq!(adjusted, Some(1..3));

        ime.replace_and_mark_text_in_range(Some(1..3), "하", Some(1..1));
        assert_eq!(ime.marked_text(), "가하나");
        assert_eq!(ime.selected_text_range(), 2..2);
    }

    #[test]
    fn guards_escape_enter_and_tab_during_cjk_composition() {
        assert!(should_guard_ime_key(true, "escape", None));
        assert!(should_guard_ime_key(true, "enter", None));
        assert!(should_guard_ime_key(true, "tab", None));
        assert!(should_guard_ime_key(false, "escape", Some(229)));
        assert!(!should_guard_ime_key(false, "escape", Some(27)));
        assert!(!should_guard_ime_key(true, "a", None));
    }
}
