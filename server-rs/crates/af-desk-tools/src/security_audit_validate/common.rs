use std::cmp::Ordering;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::Path;

use icu_normalizer::ComposingNormalizer;
use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory, WhiteSpace};
use icu_properties::{CodePointMapData, CodePointSetData};
use serde_json::{Map, Value};

pub const MAX_INPUT_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_NESTING_DEPTH: usize = 64;
pub const MAX_COLLECTION_ITEMS: usize = 1_000;
pub const MAX_VALIDATION_ERRORS: usize = 100;

#[derive(Debug, Default)]
pub struct ErrorList(Vec<String>);

impl ErrorList {
    pub fn push(&mut self, msg: impl AsRef<str>) {
        if self.0.len() < MAX_VALIDATION_ERRORS {
            self.0
                .push(escape_unsafe_diagnostic_characters(msg.as_ref()));
        }
    }

    pub fn extend<I: IntoIterator<Item = String>>(&mut self, msgs: I) {
        for msg in msgs {
            if self.is_full() {
                break;
            }
            self.push(msg);
        }
    }

    pub fn is_full(&self) -> bool {
        self.0.len() >= MAX_VALIDATION_ERRORS
    }

    pub fn into_vec(self) -> Vec<String> {
        self.0
    }
}

pub fn str_of<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str)
}

pub fn arr_of<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Vec<Value>> {
    map.get(key).and_then(Value::as_array)
}

pub fn is_path_forbidden_char(ch: char) -> bool {
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(ch)
        || matches!(
            CodePointMapData::<GeneralCategory>::new().get(ch),
            GeneralCategory::Control
                | GeneralCategory::Format
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        )
}

pub fn has_visible_prose(value: &str) -> bool {
    let ws = CodePointSetData::new::<WhiteSpace>();
    value
        .chars()
        .any(|c| !ws.contains(c) && !is_path_forbidden_char(c))
}

pub fn is_js_whitespace(ch: char) -> bool {
    ch != '\u{0085}' && (ch == '\u{FEFF}' || CodePointSetData::new::<WhiteSpace>().contains(ch))
}

fn is_trimmed(s: &str) -> bool {
    !s.chars().next().is_some_and(is_js_whitespace)
        && !s.chars().next_back().is_some_and(is_js_whitespace)
}

pub fn escape_unsafe_diagnostic_characters(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if is_path_forbidden_char(ch) {
            let cp = ch as u32;
            let _ = if cp <= 0xffff {
                write!(out, "\\u{cp:04x}")
            } else {
                write!(out, "\\u{{{cp:x}}}")
            };
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn format_js_number(n: &serde_json::Number) -> String {
    match n.as_f64() {
        Some(0.0) => "0".into(),
        Some(f) if f.abs() >= 1e21 => format!("{f:e}").replace('e', "e+"),
        Some(f) if f.abs() < 1e-6 => format!("{f:e}"),
        Some(f) => f.to_string(),
        None => "\"<number>\"".into(),
    }
}

pub fn json_type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub fn property_path(base: &str, key: &str) -> String {
    let mut bytes = key.bytes();
    let ident = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if ident {
        format!("{base}.{key}")
    } else {
        format!("{base}[{}]", safe_quote_str(key))
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub enum JsPrim<'a> {
    Null,
    Bool(bool),
    Num(u64),
    Str(&'a str),
}

pub fn js_prim(v: &Value) -> Option<JsPrim<'_>> {
    match v {
        Value::Null => Some(JsPrim::Null),
        Value::Bool(b) => Some(JsPrim::Bool(*b)),
        Value::Number(n) => n
            .as_f64()
            .map(|f| JsPrim::Num(if f == 0.0 { 0 } else { f.to_bits() })),
        Value::String(s) => Some(JsPrim::Str(s)),
        Value::Array(_) | Value::Object(_) => None,
    }
}

pub fn safe_quote(value: &Value) -> String {
    let raw = match value {
        Value::String(s) => {
            let mut units = 0usize;
            let clipped = s
                .char_indices()
                .find_map(|(i, c)| {
                    units += c.len_utf16();
                    (units > 256).then(|| format!("{}...", &s[..i]))
                })
                .unwrap_or_else(|| s.clone());
            serde_json::to_string(&clipped).unwrap_or_else(|_| "\"<string>\"".into())
        }
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => format_js_number(n),
        Value::Array(_) => "\"<array>\"".into(),
        Value::Object(_) => "\"<object>\"".into(),
    };
    escape_unsafe_diagnostic_characters(&raw)
}

pub fn safe_quote_opt(value: Option<&Value>) -> String {
    value.map_or_else(|| "\"<undefined>\"".into(), safe_quote)
}

pub fn safe_quote_str(value: &str) -> String {
    safe_quote(&Value::String(value.into()))
}

pub fn is_text(value: Option<&Value>) -> bool {
    is_visible_text(value, 4_096)
}

pub fn is_visible_text(value: Option<&Value>, max_length: usize) -> bool {
    value.and_then(Value::as_str).is_some_and(|s| {
        let len = s.encode_utf16().count();
        len > 0 && len <= max_length && is_trimmed(s) && has_visible_prose(s)
    })
}

pub fn is_canonical_ref(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|s| {
        is_visible_text(value, 1_024)
            && !s.chars().any(is_path_forbidden_char)
            && ComposingNormalizer::new_nfc().is_normalized(s)
    })
}

pub fn encode_canonical_ref(value: &str) -> Result<String, &'static str> {
    if !is_canonical_ref(Some(&Value::String(value.into()))) {
        return Err("invalid canonical reference");
    }
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    Ok(out)
}

pub fn is_valid_fingerprint(value: &str) -> bool {
    let mut b = value.bytes();
    b.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && b.all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'/' | b'@' | b'+' | b'-')
        })
}

fn is_win_device(low: &str, allow_extra: bool) -> bool {
    if matches!(low, "con" | "prn" | "aux" | "nul")
        || (allow_extra && matches!(low, "clock$" | "conin$" | "conout$"))
    {
        return true;
    }
    let Some(rest) = low.strip_prefix("com").or_else(|| low.strip_prefix("lpt")) else {
        return false;
    };
    let mut chs = rest.chars();
    chs.next().is_some_and(|c| {
        ('1'..='9').contains(&c)
            || (allow_extra && matches!(c, '\u{00b9}' | '\u{00b2}' | '\u{00b3}'))
    }) && chs.next().is_none()
}

pub fn is_safe_agent_id(value: Option<&Value>) -> bool {
    let Some(s) = value
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 64)
    else {
        return false;
    };
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9'))
        && b.all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
        && !is_win_device(s, false)
}

pub fn is_safe_relative_path(value: Option<&Value>) -> bool {
    let Some(s) = value.and_then(Value::as_str) else {
        return false;
    };
    !s.is_empty()
        && is_trimmed(s)
        && !s.chars().any(is_path_forbidden_char)
        && !s.contains(['\\', ':'])
        && !s.starts_with(['/', '~'])
        && s.split('/').all(|seg| {
            let stem = seg.split('.').next().unwrap_or("");
            let low = stem.replace('\u{212a}', "k").to_ascii_lowercase();
            !seg.is_empty()
                && !matches!(seg, "." | "..")
                && !seg.ends_with([' ', '.'])
                && !is_win_device(&low, true)
        })
}

pub fn is_owned_artifact_path(value: Option<&Value>, agent_id: Option<&Value>) -> bool {
    let Some((p, id)) = value
        .and_then(Value::as_str)
        .zip(agent_id.and_then(Value::as_str))
    else {
        return false;
    };
    is_safe_agent_id(agent_id)
        && is_safe_relative_path(value)
        && p.strip_prefix(&format!("agents/{id}/artifacts/"))
            .is_some_and(|rest| !rest.is_empty())
}

pub fn json_integer_f64(value: Option<&Value>) -> Option<f64> {
    let f = value.and_then(Value::as_number)?.as_f64()?;
    (f.is_finite() && f.fract() == 0.0).then_some(f)
}

pub fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[cfg(unix)]
pub fn read_file_within_limit(file: &Path) -> Result<String, String> {
    use std::os::unix::fs::OpenOptionsExt;

    let io_err = || "input could not be opened or read safely".to_string();
    let over_err = || format!("input exceeds {MAX_INPUT_BYTES} byte limit");
    let mut opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .map_err(|e| match e.raw_os_error() {
            Some(c) if c == libc::ELOOP || c == libc::EMLINK => {
                "input must not be a symlink".into()
            }
            _ => io_err(),
        })?;
    let meta = opened.metadata().map_err(|_| io_err())?;
    if !meta.is_file() {
        return Err("input must be a regular file".into());
    }
    if meta.len() > MAX_INPUT_BYTES as u64 {
        return Err(over_err());
    }
    let mut out = Vec::with_capacity(meta.len().min(64 * 1024) as usize);
    let mut buf = [0u8; 64 * 1024];
    loop {
        match opened.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if out.len().saturating_add(n) > MAX_INPUT_BYTES => return Err(over_err()),
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(io_err()),
        }
    }
    String::from_utf8(out).map_err(|_| "input is not valid UTF-8".into())
}

#[cfg(not(unix))]
pub fn read_file_within_limit(_file: &Path) -> Result<String, String> {
    Err("OS no-follow and nonblocking input protection is unavailable".into())
}
