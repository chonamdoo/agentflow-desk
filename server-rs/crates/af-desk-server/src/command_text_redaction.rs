use std::ops::Range;

use af_desk_db::write::new_uuid;
use af_redact::{
    is_exact_redacted_marker, is_sensitive_header_name, is_sensitive_key, is_sensitive_key_value,
    redact_plain_text_untruncated, redacted_marker,
};

const COMMAND_NOTICE: &str = " (명령이 들어 있을 수 있어요)";
const COMMAND_SIGNS: [&str; 8] = [";", "|", "&", "\n", "`", "$(", "<(", ">("];
const COMMAND_OPENERS: [&str; 3] = ["$(", "<(", ">("];
const QUOTES: [&str; 4] = ["\\\"", "\\'", "\"", "'"];
const SPACED_ASSIGNMENTS: [&str; 4] = [":=", "=>", ":", "="];
const AUTH_SCHEMES: [&str; 3] = ["Bearer ", "Basic ", "Token "];
const PLAIN_VALUE_FLAG_ENDINGS: [&str; 4] = ["-stdin", "-file", "-path", "-dir"];
const MAX_COMMAND_DEPTH: usize = 16;
const MAX_COMMAND_BYTES: usize = 4096;

pub(crate) fn redact_command_text(text: &str) -> String {
    redact_at_depth(text, 0)
}

pub(crate) fn hide_secret_value(text: &str) -> String {
    hide_value(text, 0)
}

pub(crate) fn is_secret_flag(text: &str) -> bool {
    text.starts_with('-')
        && text.chars().all(in_name)
        && !text.starts_with("--no-")
        && !PLAIN_VALUE_FLAG_ENDINGS
            .iter()
            .any(|ending| text.ends_with(ending))
        && is_sensitive_key(&text.trim_start_matches('-').replace('-', "_"))
}

pub(crate) fn is_option(word: &str) -> bool {
    let first = word.split(char::is_whitespace).next().unwrap_or_default();
    first.starts_with("--") || (first.starts_with('-') && first.chars().count() == 2)
}

fn redact_at_depth(text: &str, depth: usize) -> String {
    let mut outline = Outline::new(text.len(), depth);
    if depth > MAX_COMMAND_DEPTH {
        outline.text.push_str(text);
    } else {
        outline.read(text);
    }
    outline.show()
}

struct KeptPart {
    at: usize,
    token: String,
    shown: String,
    padded: bool,
}

struct Outline {
    text: String,
    parts: Vec<KeptPart>,
    nonce: String,
    depth: usize,
    quotes: usize,
    saw_open_quote: bool,
}

impl Outline {
    fn new(capacity: usize, depth: usize) -> Self {
        Self {
            text: String::with_capacity(capacity),
            parts: Vec::new(),
            nonce: new_uuid(),
            depth,
            quotes: 0,
            saw_open_quote: false,
        }
    }

    fn read(&mut self, text: &str) {
        let mut rest = text;
        let mut after_word = false;
        while let Some(first) = rest.chars().next() {
            let starts_word = in_name(first);
            rest = if starts_word {
                self.read_name(rest)
            } else if let Some(len) = command_len(rest).or_else(|| backtick_sentence_len(rest)) {
                self.keep(show_command(&rest[..len], self.depth), false);
                &rest[len..]
            } else if let Some((quote, len)) = self.quoted_at(rest)
                && !(after_word && quote == "'")
            {
                self.read_quoted(rest, quote, len)
            } else {
                self.copy(rest, step_len(rest))
            };
            after_word = starts_word;
        }
    }

    fn copy<'a>(&mut self, rest: &'a str, len: usize) -> &'a str {
        self.text.push_str(&rest[..len]);
        &rest[len..]
    }

    fn keep(&mut self, shown: String, padded: bool) {
        let token = redacted_marker(&format!("{}:{}", self.nonce, self.parts.len()));
        let at = self.text.len();
        self.text.push_str(&token);
        if padded {
            self.text.push(' ');
        }
        self.parts.push(KeptPart {
            at,
            token,
            shown,
            padded,
        });
    }

    fn read_name<'a>(&mut self, rest: &'a str) -> &'a str {
        let (name, tail) = rest.split_at(name_len(rest));
        let Some(gap) = secret_value_at(name, tail) else {
            self.text.push_str(name);
            return tail;
        };
        let value = &tail[gap..];
        let (shown, len) = match self.quoted_at(value) {
            Some((quote, len)) if !tail.starts_with('=') && !is_secret_flag(name) => {
                let body = self.hide_quoted(&value[quote.len()..quote.len() + len], quote);
                (format!("{quote}{body}{quote}"), len + 2 * quote.len())
            }
            _ => self.show_word(value),
        };
        let named = &rest[..name.len() + gap];
        if len == 0 {
            self.text.push_str(named);
            return value;
        }
        let after = &value[len..];
        let ends_alone = (after.is_empty() && self.quotes == 0)
            || after.starts_with(|c: char| matches!(c, '&' | ';' | '|') || c.is_whitespace());
        if is_secret_flag(name) {
            self.text.push_str(named);
            self.keep(shown, !ends_alone);
            return after;
        }
        let key_quote = &tail[..open_quote_len(tail)];
        match shown.strip_suffix(key_quote) {
            Some(opened) if !key_quote.is_empty() => {
                self.keep(format!("{named}{opened}"), false);
                self.text.push_str(key_quote);
            }
            _ => self.keep(format!("{named}{shown}"), !ends_alone),
        }
        after
    }

    fn read_quoted<'a>(&mut self, rest: &'a str, quote: &'static str, len: usize) -> &'a str {
        let content = self.copy(rest, quote.len());
        let body = &content[..len];
        let name_len = name_len(body);
        if name_len == len && secret_value_at(body, &content[len..]).is_some() {
            return content;
        }
        let body = self.read_header(body, name_len);
        self.quotes += 1;
        self.read(body);
        self.quotes -= 1;
        self.copy(&content[len..], quote.len())
    }

    fn read_header<'a>(&mut self, body: &'a str, name_len: usize) -> &'a str {
        let (name, tail) = body.split_at(name_len);
        let line = tail.lines().next().unwrap_or_default();
        let Some(value) = line.strip_prefix(':').map(str::trim_start) else {
            return body;
        };
        let known = is_sensitive_header_name(name);
        let one_word = !value.trim_end().contains(char::is_whitespace);
        if value.is_empty()
            || !(known || (is_sensitive_key(name) && (name.contains('-') || one_word)))
        {
            return body;
        }
        let value_from = name_len + line.len() - value.len();
        let rest = self.copy(body, value_from);
        self.keep(show_header_value(value, self.depth), false);
        &rest[value.len()..]
    }

    fn quoted_at(&mut self, text: &str) -> Option<(&'static str, usize)> {
        let quote = QUOTES.into_iter().find(|quote| text.starts_with(quote))?;
        if self.quotes > MAX_COMMAND_DEPTH {
            return None;
        }
        let body = &text[quote.len()..];
        let reach = if self.saw_open_quote {
            near(body)
        } else {
            body
        };
        let len = len_until(reach, quote);
        if len == reach.len() {
            self.saw_open_quote = true;
            return None;
        }
        let is_plain_character =
            quote.len() > 1 && self.quotes == 0 && has_command_sign(&body[..len]);
        (!is_plain_character).then_some((quote, len))
    }

    fn show_word(&mut self, text: &str) -> (String, usize) {
        let mut shown = String::new();
        let mut bare_from = 0;
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            if let Some((quote, len)) = self.quoted_at(rest) {
                shown.push_str(&hide_value(&text[bare_from..at], self.depth));
                let body = &rest[quote.len()..quote.len() + len];
                shown.push_str(quote);
                shown.push_str(&self.hide_quoted(body, quote));
                shown.push_str(quote);
                at += len + 2 * quote.len();
                bare_from = at;
            } else if at == 0 && open_quote_len(rest) > 0 && !has_command_sign(rest) {
                bare_from = open_quote_len(rest);
                shown.push_str(&rest[..bare_from]);
                at = text.len();
            } else if let Some(len) = command_len(rest)
                .or_else(|| backtick_len(rest))
                .or_else(|| marker_len(rest))
            {
                at += len;
            } else if ends_word(rest) {
                break;
            } else {
                at += step_len(rest);
            }
        }
        shown.push_str(&hide_value(&text[bare_from..at], self.depth));
        (shown, at)
    }

    fn hide_quoted(&self, body: &str, quote: &str) -> String {
        if quote == "'" && self.quotes == 0 {
            hide_literal(body)
        } else {
            hide_value(body, self.depth)
        }
    }

    fn show(&self) -> String {
        let mut out = String::with_capacity(self.text.len());
        let mut from = 0;
        let mut in_cookie = false;
        for boundary in command_boundaries(&self.text) {
            let segment = &self.text[from..boundary.start];
            let pair_len = if in_cookie {
                cookie_pair_len(segment)
            } else {
                None
            };
            if let Some((name_len, len)) = pair_len {
                let value = hide_literal(&segment[name_len..len]);
                out.push_str(&segment[..name_len]);
                out.push_str(&self.restore(value, from, from + len));
            }
            let shown_len = pair_len.map_or(0, |(_, len)| len);
            out.push_str(&self.show_segment(from + shown_len, boundary.start));
            in_cookie = self.text[boundary.clone()].starts_with(';')
                && (pair_len.is_some()
                    || (in_cookie && is_exact_redacted_marker(segment.trim()))
                    || ends_in_cookie_header(segment));
            out.push_str(&self.text[boundary.clone()]);
            from = boundary.end;
        }
        out
    }

    fn show_segment(&self, from: usize, to: usize) -> String {
        let segment = &self.text[from..to];
        let body = segment.trim_end();
        let redacted = redact_plain_text_untruncated(body);
        let mut shown = String::with_capacity(segment.len());
        if redacted.lines().count() == body.lines().count() || is_key_block(body) {
            shown.push_str(&self.restore(redacted, from, from + body.len()));
        } else {
            let mut at = from;
            for line in body.split_inclusive('\n') {
                shown.push_str(&self.show_segment(at, at + line.len()));
                at += line.len();
            }
        }
        shown.push_str(&segment[body.len()..]);
        shown
    }

    fn restore(&self, redacted: String, from: usize, to: usize) -> String {
        let first = self.parts.partition_point(|part| part.at < from);
        let end = self.parts.partition_point(|part| part.at < to);
        let mut out = String::with_capacity(redacted.len());
        let mut rest = redacted.as_str();
        let mut lost = Vec::new();
        for part in &self.parts[first..end] {
            let Some(at) = rest.find(&part.token) else {
                lost.push(part.shown.as_str());
                continue;
            };
            out.push_str(&rest[..at]);
            out.push_str(&part.shown);
            rest = &rest[at + part.token.len()..];
            if part.padded {
                rest = rest.strip_prefix(' ').unwrap_or(rest);
            }
        }
        out.push_str(rest);
        if !lost.is_empty() || command_signs(&redacted) < command_signs(&self.text[from..to]) {
            out.push_str(COMMAND_NOTICE);
        }
        for shown in lost {
            out.push(' ');
            out.push_str(shown);
        }
        out
    }
}

fn command_boundaries(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut word_from = 0;
    let mut login_end = 0;
    for (at, c) in text.char_indices() {
        if c.is_whitespace() || matches!(c, '"' | '\'') {
            word_from = at + c.len_utf8();
            continue;
        }
        let rest = &text[at..];
        let len = match c {
            ';' | '|' => 1,
            '&' if !joins_query(&text[word_from..at], &rest[1..]) => 1,
            _ if opens_command(rest) => 2,
            _ => 0,
        };
        if len == 0 || at < login_end {
            continue;
        }
        if let Some(login_len) = url_login_len(&text[word_from..at], rest) {
            login_end = at + login_len;
            continue;
        }
        found.push(at..at + len);
        word_from = at + len;
    }
    found.push(text.len()..text.len());
    found
}

fn joins_query(word: &str, after: &str) -> bool {
    word.contains('?') && after[name_len(after)..].starts_with('=')
}

fn url_login_len(word: &str, rest: &str) -> Option<usize> {
    let ends_login = |c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'');
    let login = &word[word.rfind("://")? + 3..];
    if login.contains(ends_login) {
        return None;
    }
    rest[..rest.find(ends_login).unwrap_or(rest.len())].rfind('@')
}

fn cookie_pair_len(segment: &str) -> Option<(usize, usize)> {
    let pair = segment.trim_start();
    let value = pair[name_len(pair)..].strip_prefix('=')?;
    let value_from = segment.len() - value.len();
    Some((
        value_from,
        value_from
            + marker_len(value)
                .or_else(|| value.find(char::is_whitespace))
                .unwrap_or(value.len()),
    ))
}

fn ends_in_cookie_header(segment: &str) -> bool {
    segment
        .lines()
        .next_back()
        .is_some_and(|line| line.to_ascii_lowercase().contains("cookie:"))
}

fn is_key_block(text: &str) -> bool {
    text.split_once("-----BEGIN ").is_some_and(|(_, block)| {
        block
            .lines()
            .skip(1)
            .take_while(|line| !line.contains("-----END "))
            .all(|line| !line.trim().contains(char::is_whitespace) || line.contains(": "))
    })
}

fn in_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

fn name_len(text: &str) -> usize {
    text.find(|c| !in_name(c)).unwrap_or(text.len())
}

fn near(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_COMMAND_BYTES)]
}

fn command_signs(text: &str) -> usize {
    COMMAND_SIGNS
        .iter()
        .map(|sign| text.matches(sign).count())
        .sum()
}

fn has_command_sign(text: &str) -> bool {
    text.char_indices()
        .any(|(at, c)| matches!(c, ';' | '|' | '&' | '\n' | '`') || opens_command(&text[at..]))
}

fn open_quote_len(text: &str) -> usize {
    QUOTES
        .iter()
        .find(|quote| text.starts_with(**quote))
        .map_or(0, |quote| quote.len())
}

fn opens_command(text: &str) -> bool {
    COMMAND_OPENERS
        .iter()
        .any(|opener| text.starts_with(opener))
}

fn secret_value_at(name: &str, tail: &str) -> Option<usize> {
    let value = if let Some(value) = tail.strip_prefix('=') {
        let structured = value.starts_with(['{', '='])
            || (value.starts_with('[') && marker_len(value).is_none());
        (!structured && !value.starts_with(char::is_whitespace)).then_some(value)
    } else if is_secret_flag(name) {
        flag_value(tail)
    } else {
        spaced_value(tail)
    }?;
    let unquoted = value.trim_start_matches(['\\', '"', '\'']);
    (is_secret_flag(name) || is_sensitive_key_value(name, unquoted))
        .then(|| tail.len() - value.len())
}

fn flag_value(tail: &str) -> Option<&str> {
    let gap = &tail[open_quote_len(tail)..];
    let mut word = gap;
    while let Some(after) = word
        .strip_prefix([' ', '\t'])
        .or_else(|| word.strip_prefix("\\\n"))
    {
        word = after;
    }
    (word.len() < gap.len() && !is_option(word)).then_some(word)
}

fn spaced_value(tail: &str) -> Option<&str> {
    let assignment = tail[open_quote_len(tail)..].trim_start();
    let value = SPACED_ASSIGNMENTS
        .iter()
        .find_map(|sign| assignment.strip_prefix(sign))?
        .trim_start();
    let quote_len = open_quote_len(value);
    (quote_len > 0 && !value[quote_len..].starts_with(&value[..quote_len])).then_some(value)
}

fn show_header_value(text: &str, depth: usize) -> String {
    let scheme_len = AUTH_SCHEMES
        .iter()
        .find(|scheme| {
            text.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        })
        .map_or(0, |scheme| scheme.len());
    let (scheme, credential) = text.split_at(scheme_len);
    format!("{scheme}{}", hide_value(credential, depth))
}

fn hide_value(text: &str, depth: usize) -> String {
    let mut shown = String::new();
    let mut literal_from = 0;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let Some(len) = command_len(rest).or_else(|| backtick_len(rest)) else {
            if opens_command(rest) {
                break;
            }
            at += step_len(rest);
            continue;
        };
        shown.push_str(&hide_literal(&text[literal_from..at]));
        shown.push_str(&show_command(&rest[..len], depth));
        at += len;
        literal_from = at;
    }
    let (literal, open_command) = text[literal_from..].split_at(at - literal_from);
    if literal_from > 0 && literal.contains(')') && has_command_sign(literal) {
        shown.push_str(&redact_at_depth(literal, depth + 1));
    } else {
        shown.push_str(&hide_literal(literal));
    }
    if !open_command.is_empty() {
        shown.push_str(&redact_at_depth(open_command, depth + 1));
    }
    shown
}

fn hide_literal(text: &str) -> String {
    if text.trim().is_empty() || is_exact_redacted_marker(text) {
        return text.to_string();
    }
    let notice = if has_command_sign(text) {
        COMMAND_NOTICE
    } else {
        ""
    };
    format!("{}{notice}", redacted_marker(text))
}

fn show_command(text: &str, depth: usize) -> String {
    let opener_len = if text.starts_with('`') { 1 } else { 2 };
    let (opener, body) = text.split_at(opener_len);
    let (inner, closer) = body.split_at(body.len() - 1);
    format!("{opener}{}{closer}", redact_at_depth(inner, depth + 1))
}

fn command_len(text: &str) -> Option<usize> {
    if !opens_command(text) {
        return None;
    }
    let body = near(&text[2..]);
    let len = len_until(body, ")");
    (len < body.len()).then_some(len + 3)
}

fn backtick_len(text: &str) -> Option<usize> {
    Some(text.strip_prefix('`')?.find('`')? + 2)
}

fn backtick_sentence_len(text: &str) -> Option<usize> {
    backtick_len(text).filter(|len| text[..*len].contains(char::is_whitespace))
}

fn marker_len(text: &str) -> Option<usize> {
    let len = text.strip_prefix('[')?.find(']')? + 2;
    is_exact_redacted_marker(&text[..len]).then_some(len)
}

fn step_len(text: &str) -> usize {
    let mut chars = text.chars();
    let first = chars.next().map_or(0, char::len_utf8);
    if text.starts_with('\\') {
        return first + chars.next().map_or(0, char::len_utf8);
    }
    first
}

fn ends_word(text: &str) -> bool {
    let closes_group =
        text.starts_with(')') && !text[1..].starts_with(|c: char| c.is_alphanumeric());
    closes_group
        || opens_command(text)
        || text.starts_with("\\\n")
        || text.starts_with(|c: char| {
            c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '`')
        })
}

fn len_until(text: &str, closer: &'static str) -> usize {
    let mut open = vec![closer];
    let mut at = 0;
    while let Some(innermost) = open.last().copied()
        && at < text.len()
    {
        let rest = &text[at..];
        let in_command = matches!(innermost, ")" | "esac");
        if rest.starts_with(innermost) {
            open.pop();
            if open.is_empty() {
                return at;
            }
            at += innermost.len();
        } else if innermost == "'" {
            at += rest.chars().next().map_or(0, char::len_utf8);
        } else if rest.starts_with("$(") {
            open.push(")");
            at += 2;
        } else if in_command && rest.starts_with("case ") && !text[..at].ends_with(in_name) {
            open.push("esac");
            at += "case ".len();
        } else if in_command && rest.starts_with('#') && text[..at].ends_with(char::is_whitespace) {
            at += rest.find('\n').unwrap_or(rest.len());
        } else {
            if in_command {
                match rest.as_bytes()[0] {
                    b'(' => open.push(")"),
                    b'"' => open.push("\""),
                    b'\'' => open.push("'"),
                    _ => {}
                }
            }
            at += step_len(rest);
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use af_redact::redacted_marker;
    use serde_json::json;

    use super::redact_command_text;
    use crate::tool_approval_redaction::ToolInputRedactor;

    #[test]
    fn hides_only_the_secret_words_and_never_a_command() {
        let cases = [
            r#"TOKEN="$(rm -rf /tmp/data)" echo ok"#,
            r#"TOKEN=$(rm -rf x)"#,
            r#"API_KEY=«abc»;./evil.sh"#,
            r#"API_KEY=«abc»|sh"#,
            r#"deploy --token "«x»$(rm -rf /)""#,
            r#"curl -H "X-Api-Key: $(rm -rf /)""#,
            r#"echo Cookie: «x» && rm -rf /"#,
            r#"Cookie: $(id); csrf_token=$(id); sid=«y»; ls"#,
            r#"DB_PASSWORD='«x\»' && rm -rf / && echo 'ok'"#,
            r#"DB_PASSWORD="«x\\»" && rm -rf / && echo "ok""#,
            r#"echo "ok" Cookie: «x» && rm -rf / && echo "done""#,
            r#"curl -H "X-Api-Key: «part1\"part2»" https://example.com"#,
            r#"DB_PASSWORD=\'«two secret»\'"#,
            r#"PWD="/path""#,
            r#"bash -c 'TOKEN="«a»'; rm -rf /; echo '"'"#,
        ];
        let shown = cases.map(|case| redact_command_text(&case.replace(['«', '»'], "")));
        let expected = cases.map(|case| {
            let Some((before, secret)) = case.split_once('«') else {
                return case.to_string();
            };
            let (secret, after) = secret.split_once('»').expect("closing mark");
            format!("{before}{}{after}", redacted_marker(secret))
        });
        assert_eq!(shown, expected);

        let flags = json!(["--token", "-f"]);
        assert_eq!(ToolInputRedactor { hide_known: None }.value(&flags), flags);
    }
}
