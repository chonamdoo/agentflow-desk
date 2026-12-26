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
    }
}
