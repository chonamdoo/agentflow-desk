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

fn is_trimmed(s: &str) -> bool {
    let ws = |c: char| c == '\u{FEFF}' || CodePointSetData::new::<WhiteSpace>().contains(c);
    !s.chars().next().is_some_and(ws) && !s.chars().next_back().is_some_and(ws)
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
        Value::Number(n) => n
            .as_i64()
            .map(|i| i.to_string())
            .or_else(|| n.as_u64().map(|u| u.to_string()))
            .unwrap_or_else(|| match n.as_f64() {
                Some(0.0) => "0".into(),
                Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{f:.0}"),
                Some(f) => f.to_string(),
                None => n.to_string(),
            }),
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
    let n = value.and_then(Value::as_number)?;
    let int = n.is_i64()
        || n.is_u64()
        || n.as_f64()
            .is_some_and(|f| f.is_finite() && f.fract() == 0.0);
    int.then(|| n.as_f64()).flatten()
}

pub fn deep_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => match (a.as_i64(), b.as_i64()) {
            (Some(x), Some(y)) => x == y,
            _ => a.as_u64().zip(b.as_u64()).map_or_else(
                || a.as_f64().zip(b.as_f64()).is_some_and(|(x, y)| x == y),
                |(x, y)| x == y,
            ),
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| deep_equal(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|rv| deep_equal(v, rv)))
        }
        _ => left == right,
    }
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
