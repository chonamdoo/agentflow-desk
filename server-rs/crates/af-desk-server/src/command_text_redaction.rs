use af_desk_db::write::new_uuid;
use af_redact::{
    is_exact_redacted_marker, is_sensitive_header_name, is_sensitive_key, is_sensitive_key_value,
    redact_plain_text_untruncated, redacted_marker,
};

const COMMAND_NOTICE: &str = " (명령이 들어 있을 수 있어요)";
const COMMAND_SIGNS: [&str; 8] = [";", "|", "&", "\n", "`", "$(", "<(", ">("];
const COMMAND_OPENERS: [&str; 3] = ["$(", "<(", ">("];
const QUOTES: [&str; 4] = ["\\\"", "\\'", "\"", "'"];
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
    word.starts_with("--") || (word.starts_with('-') && word.find(char::is_whitespace) == Some(2))
}

fn redact_at_depth(text: &str, depth: usize) -> String {
    if depth > MAX_COMMAND_DEPTH {
        return hide_literal(text);
    }
    let outline = Outline::read(text, depth);
    outline.restore(&redact_plain_text_untruncated(&outline.text))
}

struct KeptPart {
    token: String,
    shown: String,
    padded: bool,
}

struct Outline {
    text: String,
    parts: Vec<KeptPart>,
    nonce: String,
    depth: usize,
}

impl Outline {
    fn read(text: &str, depth: usize) -> Self {
        let mut outline = Self {
            text: String::with_capacity(text.len()),
            parts: Vec::new(),
            nonce: new_uuid(),
            depth,
        };
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            rest = if in_name(first) {
                outline.read_name(rest)
            } else if let Some(len) = command_len(rest) {
                outline.keep(show_command(&rest[..len], depth), false);
                &rest[len..]
            } else if let Some(quote) = quote_at(rest) {
                outline.read_quote(rest, quote)
            } else {
                outline.copy(rest, step_len(rest))
            };
        }
        outline
    }

    fn copy<'a>(&mut self, rest: &'a str, len: usize) -> &'a str {
        self.text.push_str(&rest[..len]);
        &rest[len..]
    }

    fn keep(&mut self, shown: String, padded: bool) {
        let token = redacted_marker(&format!("{}:{}", self.nonce, self.parts.len()));
        self.text.push_str(&token);
        if padded {
            self.text.push(' ');
        }
        self.parts.push(KeptPart {
            token,
            shown,
            padded,
        });
    }

    fn read_name<'a>(&mut self, rest: &'a str) -> &'a str {
        let name_len = rest.find(|c| !in_name(c)).unwrap_or(rest.len());
        let (name, tail) = rest.split_at(name_len);
        self.text.push_str(name);
        let Some(gap) = assigned_value_at(name, tail).or_else(|| flag_value_at(name, tail)) else {
            return tail;
        };
        let value = self.copy(tail, gap);
        let (shown, len) = show_secret_word(value, self.depth);
        if len == 0 {
            return value;
        }
        let after = &value[len..];
        let ends_alone =
            after.is_empty() || after.starts_with(|c: char| c == '&' || c.is_whitespace());
        self.keep(shown, !ends_alone);
        after
    }

    fn read_quote<'a>(&mut self, rest: &'a str, quote: &'static str) -> &'a str {
        let header = self.copy(rest, quote.len());
        let name_len = header.find(|c| !in_name(c)).unwrap_or(header.len());
        let (name, tail) = header.split_at(name_len);
        let Some(value) = tail.strip_prefix(':') else {
            return header;
        };
        if !is_sensitive_header_name(name) && !is_sensitive_key(name) {
            return header;
        }
        let value = &value[..len_until(value, quote)];
        let sentence = !name.contains('-') && value.trim().contains(char::is_whitespace);
        if sentence && !is_sensitive_header_name(name) {
            return header;
        }
        let content = value.trim_start();
        let gap = name.len() + 1 + value.len() - content.len();
        let content_start = self.copy(header, gap);
        if !content.is_empty() {
            self.keep(show_header_value(content, self.depth), false);
        }
        &content_start[content.len()..]
    }

    fn restore(&self, redacted: &str) -> String {
        let mut out = String::with_capacity(redacted.len());
        let mut rest = redacted;
        let mut lost = Vec::new();
        for part in &self.parts {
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
        if !lost.is_empty() || command_signs(redacted) < command_signs(&self.text) {
            out.push_str(COMMAND_NOTICE);
        }
        for shown in lost {
            out.push(' ');
            out.push_str(shown);
        }
        out
    }
}

fn in_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

fn command_signs(text: &str) -> usize {
    COMMAND_SIGNS
        .iter()
        .map(|sign| text.matches(sign).count())
        .sum()
}

fn quote_at(text: &str) -> Option<&'static str> {
    QUOTES.into_iter().find(|quote| text.starts_with(quote))
}

fn assigned_value_at(name: &str, tail: &str) -> Option<usize> {
    let value = tail.strip_prefix('=')?;
    let unquoted = value.trim_start_matches(['\\', '"', '\'']);
    let structured =
        value.starts_with(['{', '=']) || (value.starts_with('[') && marker_len(value) == 0);
    (!structured && is_sensitive_key_value(name, unquoted)).then_some(1)
}

fn flag_value_at(name: &str, tail: &str) -> Option<usize> {
    if !is_secret_flag(name) {
        return None;
    }
    let unquoted = quote_at(tail).map_or(tail, |quote| &tail[quote.len()..]);
    let word = unquoted.trim_start_matches([' ', '\t']);
    (word.len() < unquoted.len() && !is_option(word)).then(|| tail.len() - word.len())
}

fn show_secret_word(text: &str, depth: usize) -> (String, usize) {
    let mut shown = String::new();
    let mut at = 0;
    loop {
        let rest = &text[at..];
        let quote = quote_at(rest).filter(|quote| {
            at == 0 || rest[quote.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '$')
        });
        let (part, len) = match quote {
            Some(quote) => show_quoted(rest, quote, depth),
            None => {
                let len = bare_word_len(rest, at == 0);
                (hide_value(&rest[..len], depth), len)
            }
        };
        if len == 0 {
            return (shown, at);
        }
        shown.push_str(&part);
        at += len;
    }
}

fn show_quoted(text: &str, quote: &'static str, depth: usize) -> (String, usize) {
    let body = &text[quote.len()..];
    let len = len_until(body, quote);
    let closing = if len < body.len() { quote } else { "" };
    let hidden = if quote == "'" {
        hide_literal(&body[..len])
    } else {
        hide_value(&body[..len], depth)
    };
    (
        format!("{quote}{hidden}{closing}"),
        quote.len() + len + closing.len(),
    )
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
        let Some(len) = command_len(rest).or_else(|| backtick_command_len(rest)) else {
            at += step_len(rest);
            continue;
        };
        shown.push_str(&hide_literal(&text[literal_from..at]));
        shown.push_str(&show_command(&rest[..len], depth));
        at += len;
        literal_from = at;
    }
    shown.push_str(&hide_literal(&text[literal_from..]));
    shown
}

fn hide_literal(text: &str) -> String {
    if text.trim().is_empty() || is_exact_redacted_marker(text) {
        return text.to_string();
    }
    let notice = if command_signs(text) > 0 {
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
    let opener = COMMAND_OPENERS
        .iter()
        .find(|opener| text.starts_with(**opener))?;
    let body = &text[opener.len()..];
    let near = &body[..body.floor_char_boundary(MAX_COMMAND_BYTES)];
    let len = len_until(near, ")");
    (len < near.len()).then_some(opener.len() + len + 1)
}

fn backtick_command_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix('`')?;
    let len = body.find('`')?;
    body[..len].contains(char::is_whitespace).then_some(len + 2)
}

fn marker_len(text: &str) -> usize {
    text.find(']')
        .map(|end| end + 1)
        .filter(|len| is_exact_redacted_marker(&text[..*len]))
        .unwrap_or(0)
}

fn step_len(text: &str) -> usize {
    let mut chars = text.chars();
    let first = chars.next().map_or(0, char::len_utf8);
    if text.starts_with('\\') {
        return first + chars.next().map_or(0, char::len_utf8);
    }
    first
}

fn bare_word_len(text: &str, starts_value: bool) -> usize {
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if quote_at(rest).is_some() {
            break;
        }
        let whole = command_len(rest).or_else(|| {
            (rest.starts_with('['))
                .then(|| marker_len(rest))
                .filter(|len| *len > 0)
        });
        if let Some(len) = whole {
            at += len;
            continue;
        }
        if starts_value
            && at == 0
            && let Some(len) = rest.strip_prefix('`').and_then(|body| body.find('`'))
        {
            at = len + 2;
            continue;
        }
        let closes_group =
            rest.starts_with(')') && !rest[1..].starts_with(|c: char| c.is_alphanumeric());
        if closes_group
            || rest.starts_with(|c: char| {
                c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '`')
            })
        {
            break;
        }
        at += step_len(rest);
    }
    at
}

fn len_until(text: &str, closer: &'static str) -> usize {
    let mut open = vec![closer];
    let mut at = 0;
    while let Some(innermost) = open.last().copied()
        && at < text.len()
    {
        let rest = &text[at..];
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
        } else {
            if innermost == ")" {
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
