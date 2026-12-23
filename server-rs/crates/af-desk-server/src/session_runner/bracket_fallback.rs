use af_redact::{
    RedactedText, SecretVerdict, inspect_chat_markdown_for_persistence, is_sensitive_key,
    scan_secret_spans,
};

use super::known_secrets::hide_ranges;

const JSON_DEPTH_LIMIT: usize = 64;
const OPENER_STAND_INS: [&str; 2] = ["(", " "];
const MARKER_OPENING: &str = "[REDACTED sha256:";
const NAME_BOUNDARIES: &str = "{}[]()<>,;&|?#:=\"'`";

pub(super) fn shown_despite_open_brackets(raw: &str) -> Option<String> {
    let mut hidden: Vec<(usize, usize)> = scan_secret_spans(raw)
        .spans
        .into_iter()
        .map(|span| (span.start, span.end))
        .collect();
    let only_parsing_fails = matches!(
        inspect_chat_markdown_for_persistence(&hide_ranges(raw, hidden.clone())),
        SecretVerdict::Clean
            | SecretVerdict::Indeterminate {
                reason: "json_parse_error"
            }
    );
    if !only_parsing_fails || nests_too_deep(raw) || a_secret_name_opens_a_structure(raw) {
        return None;
    }
    hidden.extend(lines_with_a_backslash(raw));
    let shown = hide_ranges(raw, hidden);
    reads_clean_without_openers(&shown).then_some(shown)
}

fn lines_with_a_backslash(text: &str) -> Vec<(usize, usize)> {
    let mut end = 0;
    text.split_inclusive('\n')
        .filter_map(|line| {
            let start = end;
            end += line.len();
            line.contains('\\')
                .then(|| (start, start + line.trim_end_matches(['\r', '\n']).len()))
        })
        .collect()
}

fn reads_clean_without_openers(text: &str) -> bool {
    OPENER_STAND_INS.into_iter().all(|stand_in| {
        let without_openers = text
            .replace(['{', '['], stand_in)
            .replace(&format!("{stand_in}REDACTED sha256:"), MARKER_OPENING);
        RedactedText::redact(&without_openers).as_str() == without_openers
    })
}

fn nests_too_deep(text: &str) -> bool {
    let mut depths = [0_usize; 2];
    let (mut reading_outside_quotes, mut escaped) = (0_usize, false);
    for c in text.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => reading_outside_quotes = 1 - reading_outside_quotes,
            '{' | '[' => depths[reading_outside_quotes] += 1,
            '}' | ']' => {
                depths[reading_outside_quotes] = depths[reading_outside_quotes].saturating_sub(1);
            }
            _ => {}
        }
        if depths[reading_outside_quotes] >= JSON_DEPTH_LIMIT {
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
