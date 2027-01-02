#![forbid(unsafe_code)]

pub mod bot_avatars;
pub mod icons;
pub mod nara;
pub mod theme;

pub use theme::{generated_spacing, generated_tokens, nara_layout};

pub fn truncate_utf8_chars(input: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match input.char_indices().nth(max_chars) {
        Some((idx, _)) => &input[..idx],
        None => input,
    }
}

#[cfg(test)]
mod tests {
    use super::truncate_utf8_chars;

    #[test]
    fn truncate_utf8_chars_respects_scalar_boundaries() {
        let sample = "가나다라마바사🚀끝";
        assert_eq!(truncate_utf8_chars(sample, 0), "");
        assert_eq!(truncate_utf8_chars(sample, 3), "가나다");
        assert_eq!(truncate_utf8_chars(sample, 8), "가나다라마바사🚀");
        assert_eq!(truncate_utf8_chars(sample, 50), sample);

        let deduped = crate::nara::dedup_approval_warning_reasons(&[
            crate::nara::ApprovalWarningReason::new(
                crate::nara::ApprovalWarningKind::HiddenChars,
                "숨은 문자 <U+202E>",
            ),
            crate::nara::ApprovalWarningReason::new(
                crate::nara::ApprovalWarningKind::HiddenChars,
                "숨은 문자 <U+202E>",
            ),
            crate::nara::ApprovalWarningReason::with_raw_detail(
                crate::nara::ApprovalWarningKind::SecurityWarning,
                "외부 보안 경고",
                "raw warning <U+202E>",
            ),
        ]);
        assert_eq!(deduped.len(), 2);
        assert_eq!(
            deduped[1].raw_detail.as_deref(),
            Some("raw warning <U+202E>")
        );

        let compact = crate::nara::compact_toast_line("줄바꿈\n있는   긴 경고 메시지", 12);
        assert!(!compact.contains('\n'));
        assert!(compact.ends_with('…'));
    }
}
