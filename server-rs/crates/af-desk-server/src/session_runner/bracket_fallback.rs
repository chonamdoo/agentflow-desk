use std::borrow::Cow;

use af_redact::{
    RedactedText, SecretVerdict, inspect_chat_markdown_for_persistence, is_sensitive_key,
};

use super::known_secrets::KnownSecrets;

const JSON_DEPTH_LIMIT: usize = 64;
const MAX_ESCAPE_LAYERS: usize = 8;
const MARKER_OPENING: &str = "[REDACTED sha256:";
const NAME_BOUNDARIES: &str = "{}[]()<>,;&|?#:=\"'`";

pub(super) fn only_brackets_are_wrong(known: &KnownSecrets, raw: &str, masked: &str) -> bool {
    matches!(
        inspect_chat_markdown_for_persistence(masked),
        SecretVerdict::Clean
            | SecretVerdict::Indeterminate {
                reason: "json_parse_error"
            }
    ) && structure_hides_nothing(raw)
        && reads_clean_without_openers(masked)
        && escapes_hide_nothing(known, masked)
}

fn reads_clean_without_openers(text: &str) -> bool {
    let without_openers = text
        .replace(['{', '['], " ")
        .replace(" REDACTED sha256:", MARKER_OPENING);
    RedactedText::redact(&without_openers).as_str() == without_openers
}

fn structure_hides_nothing(text: &str) -> bool {
    !nests_too_deep(text) && !a_secret_name_opens_a_structure(text)
}

fn nests_too_deep(text: &str) -> bool {
    let (mut depth, mut quoted, mut escaped) = (0_usize, false, false);
    for c in text.chars() {
        match c {
            '\n' => (quoted, escaped) = (false, false),
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '{' | '[' if !quoted => depth += 1,
            '}' | ']' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth >= JSON_DEPTH_LIMIT {
            return true;
        }
    }
    false
}

fn a_secret_name_opens_a_structure(text: &str) -> bool {
    text.match_indices([':', '=']).any(|(at, _)| {
        opens_more_than_a_name(text[at + 1..].trim_start_matches([' ', '\t', '=', '>']))
            && is_sensitive_key(name_before(&text[..at]).trim_start_matches('-'))
    })
}

fn name_before(head: &str) -> &str {
    let head = head.trim_end();
    match head.strip_suffix(['"', '\'']) {
        Some(quoted) => quoted.rsplit(['"', '\'']).next(),
        None => head
            .rsplit(|c: char| c.is_whitespace() || NAME_BOUNDARIES.contains(c))
            .next(),
    }
    .unwrap_or_default()
}

fn opens_more_than_a_name(value: &str) -> bool {
    let value = value.trim_start();
    if value.starts_with(MARKER_OPENING) {
        return false;
    }
    let closer = match value.chars().next() {
        Some('{') => '}',
        Some('[') => ']',
        _ => return false,
    };
    !value[1..]
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '.')
        .trim_start()
        .starts_with(closer)
}

fn escapes_hide_nothing(known: &KnownSecrets, text: &str) -> bool {
    let mut layer = Cow::Borrowed(text);
    for _ in 0..MAX_ESCAPE_LAYERS {
        let Some(read) = unescaped(&layer) else {
            return true;
        };
        if matches!(known.hide(&read), Cow::Owned(_))
            || !reads_clean_without_openers(&read)
            || !structure_hides_nothing(&read)
        {
            return false;
        }
        layer = Cow::Owned(read);
    }
    false
}

fn unescaped(text: &str) -> Option<String> {
    let mut read = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        read.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let (decoded, used) = match after.chars().next() {
            Some(c @ ('"' | '\\' | '/')) => (c, 1),
            Some('u') => escaped_char(&after[1..]).map_or(('\\', 0), |(c, digits)| (c, digits + 1)),
            _ => ('\\', 0),
        };
        read.push(decoded);
        rest = &after[used..];
    }
    read.push_str(rest);
    (read.len() != text.len()).then_some(read)
}

fn escaped_char(digits: &str) -> Option<(char, usize)> {
    let unit = |digits: &str| {
        digits
            .get(..4)
            .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
    };
    let high = unit(digits)?;
    if !(0xD800..0xDC00).contains(&high) {
        return char::from_u32(high).map(|c| (c, 4));
    }
    let low = unit(digits.get(4..)?.strip_prefix("\\u")?)?.checked_sub(0xDC00)?;
    if low >= 0x400 {
        return None;
    }
    char::from_u32(0x10000 + ((high - 0xD800) << 10) + low).map(|c| (c, 10))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_is_counted_however_the_quotes_before_it_fall() {
        for (lead, layer) in [
            ("", r#"{"a}":"#),
            (r#"x " "#, r#"{"a}":"#),
            (r#"x " "#, r#"{"a":"#),
            (r#"x " "#, "["),
            (r#"x " "#, r#"{"a\"}":"#),
        ] {
            let text = format!("{lead}{}", layer.repeat(70));
            assert!(nests_too_deep(&text), "{lead}{layer}");
        }
        assert!(!nests_too_deep(&r#"x " {"a":1} "#.repeat(70)));
    }
}
