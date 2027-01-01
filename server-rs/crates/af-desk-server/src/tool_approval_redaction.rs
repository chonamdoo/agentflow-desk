use af_redact::{
    is_sensitive_header_name, is_sensitive_key, is_sensitive_key_value,
    redact_plain_text_untruncated, redacted_marker,
};
use serde_json::{Map, Value};

pub(crate) fn redact_tool_input(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(redact_fields(fields)),
        Value::Array(items) => Value::Array(redact_items(items)),
        Value::String(text) => Value::String(redact_tool_text(text)),
        other => other.clone(),
    }
}

pub(crate) fn redact_tool_text(text: &str) -> String {
    redact_plain_text_untruncated(&redact_quoted_headers(&redact_flag_values(text)))
}

fn redact_fields(fields: &Map<String, Value>) -> Map<String, Value> {
    let value_is_secret = ["name", "key"]
        .iter()
        .filter_map(|label| fields.get(*label).and_then(Value::as_str))
        .any(is_sensitive_key);
    fields
        .iter()
        .map(|(key, value)| {
            let secret = match value {
                Value::String(text) => is_sensitive_key_value(key, text),
                _ => is_sensitive_key(key),
            };
            let shown = if secret || (value_is_secret && key == "value") {
                hide_leaves(value)
            } else {
                redact_tool_input(value)
            };
            (redact_tool_text(key), shown)
        })
        .collect()
}

fn redact_items(items: &[Value]) -> Vec<Value> {
    let mut after_secret_flag = false;
    items
        .iter()
        .map(|item| {
            let text = item.as_str().unwrap_or_default();
            let hide = after_secret_flag && !text.starts_with("--");
            after_secret_flag = is_secret_flag(text);
            if hide {
                hide_leaves(item)
            } else {
                redact_tool_input(item)
            }
        })
        .collect()
}

fn hide_leaves(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| (redact_tool_text(key), hide_leaves(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(hide_leaves).collect()),
        Value::String(text) if !text.is_empty() => Value::String(redacted_marker(text)),
        Value::Number(number) => Value::String(redacted_marker(&number.to_string())),
        other => other.clone(),
    }
}

fn in_flag_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

fn is_secret_flag(text: &str) -> bool {
    text.starts_with('-')
        && text.chars().all(in_flag_name)
        && is_sensitive_key(&text.trim_start_matches('-').replace('-', "_"))
}

fn is_option(word: &str) -> bool {
    word.starts_with("--") || (word.starts_with('-') && word.find(char::is_whitespace) == Some(2))
}

fn redact_flag_values(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(in_flag_name) {
        let (before, word) = rest.split_at(start);
        let (name, tail) = word.split_at(word.find(|c| !in_flag_name(c)).unwrap_or(word.len()));
        out.push_str(before);
        out.push_str(name);
        rest = tail;
        let value_at = if is_secret_flag(name) {
            separate_value_at(tail)
        } else {
            None
        }
        .or_else(|| quoted_assignment_at(name, tail));
        if let Some(at) = value_at
            && let Some((gap, secret, after)) = split_value(tail, at)
        {
            out.push_str(gap);
            out.push_str(&redacted_marker(secret));
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn separate_value_at(tail: &str) -> Option<usize> {
    let unquoted = tail.strip_prefix(['"', '\'']).unwrap_or(tail);
    let word = unquoted.trim_start_matches([' ', '\t']);
    (word.len() < unquoted.len() && !is_option(word)).then(|| tail.len() - word.len())
}

fn quoted_assignment_at(name: &str, tail: &str) -> Option<usize> {
    let quoted = tail.starts_with("=\"") || tail.starts_with("='") || tail.starts_with("=\\\"");
    (quoted && is_sensitive_key_value(name, "")).then_some(1)
}

fn split_value(tail: &str, at: usize) -> Option<(&str, &str, &str)> {
    let word = &tail[at..];
    let quote = ["\\\"", "\\'", "\"", "'"]
        .into_iter()
        .find(|quote| word.starts_with(quote));
    let value = &word[quote.map_or(0, str::len)..];
    if quote != Some("'") && value.starts_with(['$', '`']) {
        return None;
    }
    let end = match quote {
        Some(quote) => value
            .match_indices(quote)
            .map(|(at, _)| at)
            .find(|at| !value[..*at].ends_with('\\')),
        None => value.find(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ';' | '|' | '&' | ')')
        }),
    }
    .unwrap_or(value.len());
    let (secret, after) = value.split_at(end);
    (!secret.is_empty()).then(|| (&tail[..tail.len() - value.len()], secret, after))
}

fn redact_quoted_headers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(['"', '\'']) {
        let (before, quoted) = rest.split_at(start + 1);
        out.push_str(before);
        rest = quoted;
        let end = quoted.find(&before[start..]).unwrap_or(quoted.len());
        if let Some((name, value)) = quoted[..end].split_once(':')
            && is_sensitive_header_name(name)
        {
            out.push_str(name);
            out.push_str(": ");
            out.push_str(&redacted_marker(value.trim()));
            rest = &quoted[end..];
        }
    }
    out.push_str(rest);
    out
}
