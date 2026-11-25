use std::collections::BTreeMap;

use crate::error::{ExecError, ExecResult};

const MAX_JSON_DEPTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn u64(value: u64) -> Self {
        Self::Number(value.to_string())
    }

    pub fn usize(value: usize) -> Self {
        Self::Number(value.to_string())
    }

    pub fn f64(value: f64) -> Self {
        if !value.is_finite() {
            return Self::Null;
        }
        Self::Number(format!("{value:.4}"))
    }

    pub fn string(value: impl Into<String>) -> Self {
        Self::String(value.into())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value.as_str()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(raw) => raw.parse::<u64>().ok(),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Number(raw) => raw.parse::<i64>().ok(),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Number(raw) => out.push_str(raw),
            Self::String(text) => write_escaped_string(text, out),
            Self::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write_to(out);
                }
                out.push(']');
            }
            Self::Object(entries) => {
                out.push('{');
                for (index, (key, value)) in entries.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_escaped_string(key, out);
                    out.push(':');
                    value.write_to(out);
                }
                out.push('}');
            }
        }
    }
}

pub fn write_escaped_string(text: &str, out: &mut String) {
    out.push('"');
    let bytes = text.as_bytes();
    let mut start = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte >= 0x20 && byte != b'"' && byte != b'\\' {
            continue;
        }
        if start < index {
            out.push_str(&text[start..index]);
        }
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            code => {
                out.push_str("\\u00");
                let hex = b"0123456789abcdef";
                out.push(hex[(code >> 4) as usize] as char);
                out.push(hex[(code & 0x0f) as usize] as char);
            }
        }
        start = index + 1;
    }
    if start < text.len() {
        out.push_str(&text[start..]);
    }
    out.push('"');
}

pub fn parse(input: &str) -> ExecResult<JsonValue> {
    let mut parser = Parser::new(input);
    parser.skip_whitespace();
    let value = parser.parse_value(0)?;
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(ExecError::new(
            "invalid_json",
            format!("unexpected trailing character at byte {}", parser.pos),
            2,
        ));
    }
    Ok(value)
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_whitespace(&mut self) {
        while let Some(&byte) = self.bytes.get(self.pos) {
            if matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> ExecResult<JsonValue> {
        if depth > MAX_JSON_DEPTH {
            return Err(ExecError::new(
                "invalid_json",
                "json nesting depth exceeds limit",
                2,
            ));
        }
        self.skip_whitespace();
        let byte = self
            .peek()
            .ok_or_else(|| ExecError::new("invalid_json", "unexpected end of json input", 2))?;
        match byte {
            b'n' => self.parse_literal(b"null", JsonValue::Null),
            b't' => self.parse_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonValue::Bool(false)),
            b'"' => self.parse_string().map(JsonValue::String),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(ExecError::new(
                "invalid_json",
                format!("unexpected byte 0x{byte:02x} at offset {}", self.pos),
                2,
            )),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], value: JsonValue) -> ExecResult<JsonValue> {
        if self.bytes.get(self.pos..self.pos + expected.len()) != Some(expected) {
            return Err(ExecError::new(
                "invalid_json",
                format!("invalid literal at byte {}", self.pos),
                2,
            ));
        }
        self.pos += expected.len();
        Ok(value)
    }

    fn parse_array(&mut self, depth: usize) -> ExecResult<JsonValue> {
        self.pos += 1;
        self.skip_whitespace();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let item = self.parse_value(depth)?;
            items.push(item);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        format!("expected ',' or ']' at byte {}", self.pos),
                        2,
                    ));
                }
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> ExecResult<JsonValue> {
        self.pos += 1;
        self.skip_whitespace();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("expected object key string at byte {}", self.pos),
                    2,
                ));
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("expected ':' after key at byte {}", self.pos),
                    2,
                ));
            }
            self.pos += 1;
            let value = self.parse_value(depth)?;
            map.insert(key, value);
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        format!("expected ',' or '}}' at byte {}", self.pos),
                        2,
                    ));
                }
            }
        }
    }

    fn parse_string(&mut self) -> ExecResult<String> {
        self.pos += 1;
        let mut run_start = self.pos;
        let mut out: Option<String> = None;
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            if byte == b'"' {
                let tail = &self.input[run_start..self.pos];
                self.pos += 1;
                return Ok(match out {
                    Some(mut acc) => {
                        acc.push_str(tail);
                        acc
                    }
                    None => tail.to_string(),
                });
            }
            if byte < 0x20 {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("unescaped control character at byte {}", self.pos),
                    2,
                ));
            }
            if byte == b'\\' {
                let acc = out.get_or_insert_with(String::new);
                acc.push_str(&self.input[run_start..self.pos]);
                self.pos += 1;
                self.parse_escape(acc)?;
                run_start = self.pos;
                continue;
            }
            self.pos += 1;
        }
        Err(ExecError::new(
            "invalid_json",
            "unterminated json string",
            2,
        ))
    }

    fn parse_escape(&mut self, out: &mut String) -> ExecResult<()> {
        let escaped = self
            .peek()
            .ok_or_else(|| ExecError::new("invalid_json", "unterminated escape sequence", 2))?;
        self.pos += 1;
        match escaped {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{08}'),
            b'f' => out.push('\u{0C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let code_unit = self.parse_hex_u16()?;
                if (0xD800..=0xDBFF).contains(&code_unit) {
                    if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                        return Err(ExecError::new(
                            "invalid_json",
                            "unpaired high surrogate in json string",
                            2,
                        ));
                    }
                    self.pos += 2;
                    let low = self.parse_hex_u16()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(ExecError::new(
                            "invalid_json",
                            "invalid low surrogate in json string",
                            2,
                        ));
                    }
                    let combined =
                        0x10000 + (((code_unit as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                    let ch = char::from_u32(combined).ok_or_else(|| {
                        ExecError::new("invalid_json", "invalid unicode scalar value", 2)
                    })?;
                    out.push(ch);
                } else if (0xDC00..=0xDFFF).contains(&code_unit) {
                    return Err(ExecError::new(
                        "invalid_json",
                        "unexpected low surrogate in json string",
                        2,
                    ));
                } else {
                    let ch = char::from_u32(code_unit as u32).ok_or_else(|| {
                        ExecError::new("invalid_json", "invalid unicode escape", 2)
                    })?;
                    out.push(ch);
                }
            }
            _ => {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("invalid escape character at byte {}", self.pos - 1),
                    2,
                ));
            }
        }
        Ok(())
    }

    fn parse_hex_u16(&mut self) -> ExecResult<u16> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| ExecError::new("invalid_json", "truncated unicode escape", 2))?;
        let mut value: u16 = 0;
        for &byte in slice {
            let nibble = match byte {
                b'0'..=b'9' => (byte - b'0') as u16,
                b'a'..=b'f' => (byte - b'a' + 10) as u16,
                b'A'..=b'F' => (byte - b'A' + 10) as u16,
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        "invalid hex digit in unicode escape",
                        2,
                    ));
                }
            };
            value = (value << 4) | nibble;
        }
        self.pos += 4;
        Ok(value)
    }

    fn parse_number(&mut self) -> ExecResult<JsonValue> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("invalid number at byte {start}"),
                    2,
                ));
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("invalid fractional number at byte {start}"),
                    2,
                ));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(ExecError::new(
                    "invalid_json",
                    format!("invalid exponent in number at byte {start}"),
                    2,
                ));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(JsonValue::Number(self.input[start..self.pos].to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_serializes_sorted_object() {
        let parsed = parse(r#"{"z":1,"a":"hello\n\"world\"","m":[true,false,null,-3.5e2]}"#)
            .expect("valid json");
        assert_eq!(
            parsed.to_json_string(),
            r#"{"a":"hello\n\"world\"","m":[true,false,null,-3.5e2],"z":1}"#
        );
    }

    #[test]
    fn decodes_surrogate_pair_and_rejects_invalid_surrogates() {
        let parsed = parse(r#""\uD83D\uDE80""#).expect("valid surrogate pair");
        assert_eq!(parsed.as_str(), Some("🚀"));
        let clef = parse(r#""\uD834\uDD1E""#).expect("valid musical G clef surrogate pair");
        assert_eq!(clef.as_str(), Some("𝄞"));

        assert!(parse(r#""\uD800""#).is_err());
        assert!(parse(r#""\uDC00""#).is_err());
        assert!(parse(r#""\uD800\u0041""#).is_err());
        assert!(parse(r#""\uD800\uDC""#).is_err());
    }

    #[test]
    fn rejects_malformed_json_inputs() {
        assert!(parse(r#"{"a":01}"#).is_err());
        assert!(parse(r#"{"a":1,}"#).is_err());
        assert!(parse(r#"{"a":1} trailing"#).is_err());
        assert!(parse("\"raw\nnewline\"").is_err());
        assert!(parse(r#""\uD800""#).is_err());
    }

    #[test]
    fn enforces_exact_nesting_depth_128_boundary() {
        let at_limit = format!(
            "{}0{}",
            "[".repeat(MAX_JSON_DEPTH),
            "]".repeat(MAX_JSON_DEPTH)
        );
        assert!(parse(&at_limit).is_ok());

        let over_limit = format!(
            "{}0{}",
            "[".repeat(MAX_JSON_DEPTH + 1),
            "]".repeat(MAX_JSON_DEPTH + 1)
        );
        assert!(parse(&over_limit).is_err());
    }
}
