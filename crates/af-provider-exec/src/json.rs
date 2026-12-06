use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::error::{self, ExecError, ExecResult};

const MAX_JSON_DEPTH: usize = 128;

pub(crate) fn sort_by<T, F>(slice: &mut [T], mut cmp: F)
where
    F: FnMut(&T, &T) -> Ordering,
{
    let len = slice.len();
    if len <= 1 {
        return;
    }
    let mut sorted = true;
    for i in 1..len {
        if cmp(&slice[i - 1], &slice[i]) == Ordering::Greater {
            sorted = false;
            break;
        }
    }
    if sorted {
        return;
    }
    if len <= 24 {
        for i in 1..len {
            let mut j = i;
            while j > 0 && cmp(&slice[j - 1], &slice[j]) == Ordering::Greater {
                slice.swap(j - 1, j);
                j -= 1;
            }
        }
        return;
    }
    let mut start = len / 2;
    while start > 0 {
        start -= 1;
        sift_down(slice, start, len, &mut cmp);
    }
    let mut end = len;
    while end > 1 {
        end -= 1;
        slice.swap(0, end);
        sift_down(slice, 0, end, &mut cmp);
    }
}

fn sift_down<T, F>(slice: &mut [T], mut root: usize, end: usize, cmp: &mut F)
where
    F: FnMut(&T, &T) -> Ordering,
{
    loop {
        let left = root * 2 + 1;
        if left >= end {
            break;
        }
        let mut swap_idx = root;
        if cmp(&slice[swap_idx], &slice[left]) == Ordering::Less {
            swap_idx = left;
        }
        let right = left + 1;
        if right < end && cmp(&slice[swap_idx], &slice[right]) == Ordering::Less {
            swap_idx = right;
        }
        if swap_idx == root {
            break;
        }
        slice.swap(root, swap_idx);
        root = swap_idx;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonRef<'a> {
    Null,
    Bool(bool),
    Number(&'a str),
    String(Cow<'a, str>),
    Array(Vec<JsonRef<'a>>),
    Object(Vec<(Cow<'a, str>, JsonRef<'a>)>),
}

impl<'a> JsonRef<'a> {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value.as_ref()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(raw) => parse_u64_exact(raw),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Number(raw) => parse_i64_exact(raw),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(Cow<'a, str>, JsonRef<'a>)]> {
        match self {
            Self::Object(entries) => Some(entries.as_slice()),
            _ => None,
        }
    }

    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    pub fn into_owned(self) -> JsonValue {
        match self {
            Self::Null => JsonValue::Null,
            Self::Bool(b) => JsonValue::Bool(b),
            Self::Number(raw) => JsonValue::Number(raw.to_string()),
            Self::String(s) => JsonValue::String(s.into_owned()),
            Self::Array(items) => {
                JsonValue::Array(items.into_iter().map(JsonRef::into_owned).collect())
            }
            Self::Object(entries) => {
                let mut map = BTreeMap::new();
                for (k, v) in entries {
                    map.insert(k.into_owned(), v.into_owned());
                }
                JsonValue::Object(map)
            }
        }
    }

    pub fn write_sorted_to(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Number(raw) => out.push_str(raw),
            Self::String(text) => write_escaped_string(text.as_ref(), out),
            Self::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write_sorted_to(out);
                }
                out.push(']');
            }
            Self::Object(entries) => {
                out.push('{');
                let len = entries.len();
                if len == 1 {
                    write_escaped_string(entries[0].0.as_ref(), out);
                    out.push(':');
                    entries[0].1.write_sorted_to(out);
                } else if len > 1 {
                    let mut stack = [0usize; 8];
                    let mut heap = Vec::new();
                    let indices: &mut [usize] = if len <= 8 {
                        for (i, slot) in stack[..len].iter_mut().enumerate() {
                            *slot = i;
                        }
                        &mut stack[..len]
                    } else {
                        heap.extend(0..len);
                        &mut heap
                    };
                    sort_by(indices, |&a, &b| {
                        entries[a].0.cmp(&entries[b].0).then_with(|| a.cmp(&b))
                    });
                    let mut wrote = false;
                    for pos in 0..len {
                        let idx = indices[pos];
                        if pos + 1 < len && entries[idx].0 == entries[indices[pos + 1]].0 {
                            continue;
                        }
                        if wrote {
                            out.push(',');
                        }
                        wrote = true;
                        write_escaped_string(entries[idx].0.as_ref(), out);
                        out.push(':');
                        entries[idx].1.write_sorted_to(out);
                    }
                }
                out.push('}');
            }
        }
    }
}

pub fn obj_get<'a, 'b>(
    entries: &'b [(Cow<'a, str>, JsonRef<'a>)],
    key: &str,
) -> Option<&'b JsonRef<'a>> {
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v)
}

pub fn obj_contains(entries: &[(Cow<'_, str>, JsonRef<'_>)], key: &str) -> bool {
    entries.iter().any(|(k, _)| k.as_ref() == key)
}

pub fn parse_u64_exact(raw: &str) -> Option<u64> {
    let (neg, val) = parse_json_integer_parts(raw)?;
    if neg || val > u64::MAX as u128 {
        None
    } else {
        Some(val as u64)
    }
}

fn parse_i64_exact(raw: &str) -> Option<i64> {
    let (neg, val) = parse_json_integer_parts(raw)?;
    if neg {
        let limit = (i64::MAX as u128) + 1;
        if val > limit {
            None
        } else if val == limit {
            Some(i64::MIN)
        } else {
            Some(-(val as i64))
        }
    } else {
        u64::try_from(val).ok().and_then(|u| i64::try_from(u).ok())
    }
}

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
        Self::Number(error::u64_to_string(value))
    }

    pub fn usize(value: usize) -> Self {
        Self::Number(error::u64_to_string(value as u64))
    }

    pub fn f64(value: f64) -> Self {
        if !value.is_finite() {
            return Self::Null;
        }
        Self::Number(format_fixed_4(value))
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
            Self::Number(raw) => parse_u64_exact(raw),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Number(raw) => parse_i64_exact(raw),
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

    pub fn write_to(&self, out: &mut String) {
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

fn parse_json_integer_parts(raw: &str) -> Option<(bool, u128)> {
    if !raw.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
        if raw == "-0" {
            return Some((false, 0));
        }
        if let Some(rest) = raw.strip_prefix('-') {
            return rest.parse::<u128>().ok().map(|v| (v != 0, v));
        }
        return raw.parse::<u128>().ok().map(|v| (false, v));
    }

    let (neg, unsigned) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let (mantissa, exp_part) = match unsigned.find(['e', 'E']) {
        Some(idx) => (&unsigned[..idx], Some(&unsigned[idx + 1..])),
        None => (unsigned, None),
    };
    let mut exp10: i32 = match exp_part {
        Some(exp_str) => exp_str.parse::<i32>().ok()?,
        None => 0,
    };
    let (int_digits, frac_digits) = match mantissa.find('.') {
        Some(dot) => (&mantissa[..dot], &mantissa[dot + 1..]),
        None => (mantissa, ""),
    };
    exp10 = exp10.checked_sub(i32::try_from(frac_digits.len()).ok()?)?;

    let mut trimmed_frac = frac_digits.as_bytes();
    while trimmed_frac.last() == Some(&b'0') {
        trimmed_frac = &trimmed_frac[..trimmed_frac.len() - 1];
        exp10 = exp10.checked_add(1)?;
    }
    let mut trimmed_int = int_digits.as_bytes();
    if trimmed_frac.is_empty() {
        while trimmed_int.last() == Some(&b'0') {
            trimmed_int = &trimmed_int[..trimmed_int.len() - 1];
            exp10 = exp10.checked_add(1)?;
        }
    }
    if trimmed_int.is_empty() && trimmed_frac.is_empty() {
        return Some((false, 0));
    }
    if exp10 < 0 {
        return None;
    }

    let mut val = 0u128;
    for &b in trimmed_int.iter().chain(trimmed_frac.iter()) {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val.checked_mul(10)?.checked_add(u128::from(b - b'0'))?;
    }
    let scale = 10u128.checked_pow(exp10 as u32)?;
    val = val.checked_mul(scale)?;
    Some((neg, val))
}

pub fn format_fixed_4(value: f64) -> String {
    let neg = value.is_sign_negative() && value != 0.0;
    let scaled = (value.abs() * 10_000.0).round() as u128;
    let int_part = scaled / 10_000;
    let frac_part = scaled % 10_000;
    let mut out = String::with_capacity(24);
    if neg && scaled > 0 {
        out.push('-');
    }
    let mut digits = [0u8; 40];
    let mut len = 0usize;
    let mut n = int_part;
    if n == 0 {
        digits[0] = b'0';
        len = 1;
    } else {
        while n > 0 {
            digits[len] = b'0' + (n % 10) as u8;
            n /= 10;
            len += 1;
        }
    }
    for i in (0..len).rev() {
        out.push(digits[i] as char);
    }
    out.push('.');
    out.push((b'0' + ((frac_part / 1000) % 10) as u8) as char);
    out.push((b'0' + ((frac_part / 100) % 10) as u8) as char);
    out.push((b'0' + ((frac_part / 10) % 10) as u8) as char);
    out.push((b'0' + (frac_part % 10) as u8) as char);
    out
}

#[inline]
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

pub enum TopFieldValue<'a> {
    String(Cow<'a, str>),
    Number(&'a str),
    Other,
}

impl<'a> TopFieldValue<'a> {
    #[inline]
    pub fn into_str(self) -> Option<Cow<'a, str>> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }
}

#[inline]
pub fn visit_top_object_fields<'a, F>(
    input: &'a str,
    non_object_message: &str,
    mut visit: F,
) -> ExecResult<()>
where
    F: FnMut(&str, TopFieldValue<'a>),
{
    let mut parser = Parser::new(input);
    parser.skip_whitespace();
    if parser.peek() != Some(b'{') {
        if parser.peek().is_none() {
            return Err(ExecError::new(
                "invalid_json",
                "unexpected end of json input",
                2,
            ));
        }
        parser.parse_value(0)?;
        parser.skip_whitespace();
        if parser.pos != parser.bytes.len() {
            return Err(ExecError::new(
                "invalid_json",
                error::msg_with_u64(
                    "unexpected trailing character at byte ",
                    parser.pos as u64,
                    "",
                ),
                2,
            ));
        }
        return Err(ExecError::new("invalid_json", non_object_message, 2));
    }
    parser.pos += 1;
    parser.skip_whitespace();
    if parser.peek() != Some(b'}') {
        loop {
            parser.skip_whitespace();
            if parser.peek() != Some(b'"') {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64(
                        "expected object key string at byte ",
                        parser.pos as u64,
                        "",
                    ),
                    2,
                ));
            }
            let key = parser.parse_string()?;
            parser.skip_whitespace();
            if parser.peek() != Some(b':') {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("expected ':' after key at byte ", parser.pos as u64, ""),
                    2,
                ));
            }
            parser.pos += 1;
            parser.skip_whitespace();
            let val = match parser.peek() {
                Some(b'"') => TopFieldValue::String(parser.parse_string()?),
                Some(b'-' | b'0'..=b'9') => {
                    let JsonRef::Number(raw) = parser.parse_number()? else {
                        unreachable!()
                    };
                    TopFieldValue::Number(raw)
                }
                _ => {
                    parser.skip_value(1)?;
                    TopFieldValue::Other
                }
            };
            visit(key.as_ref(), val);
            parser.skip_whitespace();
            match parser.peek() {
                Some(b',') => {
                    parser.pos += 1;
                }
                Some(b'}') => {
                    parser.pos += 1;
                    break;
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        error::msg_with_u64("expected ',' or '}' at byte ", parser.pos as u64, ""),
                        2,
                    ));
                }
            }
        }
    } else {
        parser.pos += 1;
    }
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(ExecError::new(
            "invalid_json",
            error::msg_with_u64(
                "unexpected trailing character at byte ",
                parser.pos as u64,
                "",
            ),
            2,
        ));
    }
    Ok(())
}

pub fn parse_borrowed(input: &str) -> ExecResult<JsonRef<'_>> {
    let mut parser = Parser::new(input);
    parser.skip_whitespace();
    let value = parser.parse_value(0)?;
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(ExecError::new(
            "invalid_json",
            error::msg_with_u64(
                "unexpected trailing character at byte ",
                parser.pos as u64,
                "",
            ),
            2,
        ));
    }
    Ok(value)
}

pub fn parse(input: &str) -> ExecResult<JsonValue> {
    parse_borrowed(input).map(JsonRef::into_owned)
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

    #[inline]
    fn skip_whitespace(&mut self) {
        for (offset, &byte) in self.bytes[self.pos..].iter().enumerate() {
            if !matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += offset;
                return;
            }
        }
        self.pos = self.bytes.len();
    }

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline]
    fn skip_value(&mut self, depth: usize) -> ExecResult<()> {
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
            b'n' => self.parse_literal(b"null", JsonRef::Null).map(|_| ()),
            b't' => self.parse_literal(b"true", JsonRef::Bool(true)).map(|_| ()),
            b'f' => self
                .parse_literal(b"false", JsonRef::Bool(false))
                .map(|_| ()),
            b'"' => self.skip_string(),
            b'[' => self.skip_array(depth + 1),
            b'{' => self.skip_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number().map(|_| ()),
            _ => Err(self.unexpected_byte_err(byte)),
        }
    }

    #[inline]
    fn skip_array(&mut self, depth: usize) -> ExecResult<()> {
        self.pos += 1;
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.skip_value(depth)?;
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        error::msg_with_u64("expected ',' or ']' at byte ", self.pos as u64, ""),
                        2,
                    ));
                }
            }
        }
    }

    #[inline]
    fn skip_object(&mut self, depth: usize) -> ExecResult<()> {
        self.pos += 1;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("expected object key string at byte ", self.pos as u64, ""),
                    2,
                ));
            }
            self.skip_string()?;
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("expected ':' after key at byte ", self.pos as u64, ""),
                    2,
                ));
            }
            self.pos += 1;
            self.skip_value(depth)?;
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        error::msg_with_u64("expected ',' or '}' at byte ", self.pos as u64, ""),
                        2,
                    ));
                }
            }
        }
    }

    #[inline]
    fn skip_string(&mut self) -> ExecResult<()> {
        self.scan_string_impl::<false>().map(|_| ())
    }

    fn unexpected_byte_err(&self, byte: u8) -> ExecError {
        let hex = b"0123456789abcdef";
        let mut msg = String::with_capacity(48);
        msg.push_str("unexpected byte 0x");
        msg.push(hex[(byte >> 4) as usize] as char);
        msg.push(hex[(byte & 0x0f) as usize] as char);
        msg.push_str(" at offset ");
        error::push_u64(&mut msg, self.pos as u64);
        ExecError::new("invalid_json", msg, 2)
    }

    fn parse_value(&mut self, depth: usize) -> ExecResult<JsonRef<'a>> {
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
            b'n' => self.parse_literal(b"null", JsonRef::Null),
            b't' => self.parse_literal(b"true", JsonRef::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonRef::Bool(false)),
            b'"' => self.parse_string().map(JsonRef::String),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(self.unexpected_byte_err(byte)),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], value: JsonRef<'a>) -> ExecResult<JsonRef<'a>> {
        if self.bytes.get(self.pos..self.pos + expected.len()) != Some(expected) {
            return Err(ExecError::new(
                "invalid_json",
                error::msg_with_u64("invalid literal at byte ", self.pos as u64, ""),
                2,
            ));
        }
        self.pos += expected.len();
        Ok(value)
    }

    fn parse_array(&mut self, depth: usize) -> ExecResult<JsonRef<'a>> {
        self.pos += 1;
        self.skip_whitespace();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonRef::Array(items));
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
                    return Ok(JsonRef::Array(items));
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        error::msg_with_u64("expected ',' or ']' at byte ", self.pos as u64, ""),
                        2,
                    ));
                }
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> ExecResult<JsonRef<'a>> {
        self.pos += 1;
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonRef::Object(Vec::new()));
        }
        let mut entries = Vec::with_capacity(6);
        loop {
            self.skip_whitespace();
            if self.peek() != Some(b'"') {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("expected object key string at byte ", self.pos as u64, ""),
                    2,
                ));
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            if self.peek() != Some(b':') {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("expected ':' after key at byte ", self.pos as u64, ""),
                    2,
                ));
            }
            self.pos += 1;
            let value = self.parse_value(depth)?;
            entries.push((key, value));
            self.skip_whitespace();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonRef::Object(entries));
                }
                _ => {
                    return Err(ExecError::new(
                        "invalid_json",
                        error::msg_with_u64("expected ',' or '}' at byte ", self.pos as u64, ""),
                        2,
                    ));
                }
            }
        }
    }

    #[inline]
    fn parse_string(&mut self) -> ExecResult<Cow<'a, str>> {
        self.scan_string_impl::<true>()
    }

    #[inline]
    fn scan_string_impl<const CAPTURE: bool>(&mut self) -> ExecResult<Cow<'a, str>> {
        let start = self.pos + 1;
        for (offset, &byte) in self.bytes[start..].iter().enumerate() {
            if byte >= 0x20 && byte != b'"' && byte != b'\\' {
                continue;
            }
            let idx = start + offset;
            if byte == b'"' {
                self.pos = idx + 1;
                return Ok(if CAPTURE {
                    Cow::Borrowed(&self.input[start..idx])
                } else {
                    Cow::Borrowed("")
                });
            }
            if byte < 0x20 {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("unescaped control character at byte ", idx as u64, ""),
                    2,
                ));
            }
            return self.scan_escaped_string::<CAPTURE>(start, idx);
        }
        Err(ExecError::new(
            "invalid_json",
            "unterminated json string",
            2,
        ))
    }

    #[cold]
    fn scan_escaped_string<const CAPTURE: bool>(
        &mut self,
        mut run_start: usize,
        first_escape: usize,
    ) -> ExecResult<Cow<'a, str>> {
        let mut out = if CAPTURE {
            let mut buf = String::new();
            buf.push_str(&self.input[run_start..first_escape]);
            Some(buf)
        } else {
            None
        };
        self.pos = first_escape + 1;
        self.parse_escape_into(out.as_mut())?;
        run_start = self.pos;
        let mut i = self.pos;
        while i < self.bytes.len() {
            let byte = self.bytes[i];
            if byte >= 0x20 && byte != b'"' && byte != b'\\' {
                i += 1;
                continue;
            }
            if byte == b'"' {
                self.pos = i + 1;
                return Ok(match out {
                    Some(mut acc) => {
                        acc.push_str(&self.input[run_start..i]);
                        Cow::Owned(acc)
                    }
                    None => Cow::Borrowed(""),
                });
            }
            if byte < 0x20 {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("unescaped control character at byte ", i as u64, ""),
                    2,
                ));
            }
            if let Some(acc) = out.as_mut() {
                acc.push_str(&self.input[run_start..i]);
            }
            self.pos = i + 1;
            self.parse_escape_into(out.as_mut())?;
            i = self.pos;
            run_start = i;
        }
        Err(ExecError::new(
            "invalid_json",
            "unterminated json string",
            2,
        ))
    }

    fn parse_escape_into(&mut self, out: Option<&mut String>) -> ExecResult<()> {
        let escaped = self
            .peek()
            .ok_or_else(|| ExecError::new("invalid_json", "unterminated escape sequence", 2))?;
        self.pos += 1;
        let ch = match escaped {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{08}',
            b'f' => '\u{0C}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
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
                    char::from_u32(combined).ok_or_else(|| {
                        ExecError::new("invalid_json", "invalid unicode scalar value", 2)
                    })?
                } else if (0xDC00..=0xDFFF).contains(&code_unit) {
                    return Err(ExecError::new(
                        "invalid_json",
                        "unexpected low surrogate in json string",
                        2,
                    ));
                } else {
                    char::from_u32(code_unit as u32).ok_or_else(|| {
                        ExecError::new("invalid_json", "invalid unicode escape", 2)
                    })?
                }
            }
            _ => {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64(
                        "invalid escape character at byte ",
                        (self.pos - 1) as u64,
                        "",
                    ),
                    2,
                ));
            }
        };
        if let Some(buf) = out {
            buf.push(ch);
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

    #[inline]
    fn parse_number(&mut self) -> ExecResult<JsonRef<'a>> {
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
                    error::msg_with_u64("invalid number at byte ", start as u64, ""),
                    2,
                ));
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(ExecError::new(
                    "invalid_json",
                    error::msg_with_u64("invalid fractional number at byte ", start as u64, ""),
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
                    error::msg_with_u64("invalid exponent in number at byte ", start as u64, ""),
                    2,
                ));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(JsonRef::Number(&self.input[start..self.pos]))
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

    #[test]
    fn sort_by_handles_small_and_large_heapsort_inputs() {
        let mut empty: Vec<u32> = Vec::new();
        sort_by(&mut empty, u32::cmp);
        assert!(empty.is_empty());

        let mut small = vec![5u32, 1, 4, 1, 3, 2];
        sort_by(&mut small, u32::cmp);
        assert_eq!(small, vec![1, 1, 2, 3, 4, 5]);

        let mut large: Vec<u32> = (0u32..64).rev().collect();
        large.extend([17, 0, 63, 17, 32]);
        let mut expected = large.clone();
        expected.sort_unstable();
        sort_by(&mut large, u32::cmp);
        assert_eq!(large, expected);

        let raw_obj = r#"{"k9":9,"k1":1,"k8":8,"k2":2,"k7":7,"k3":3,"k6":6,"k4":4,"k5":5,"k1":10}"#;
        let borrowed = parse_borrowed(raw_obj).expect("borrowed");
        let mut streamed = String::new();
        borrowed.write_sorted_to(&mut streamed);
        let owned = parse(raw_obj).expect("owned").to_json_string();
        assert_eq!(streamed, owned);
    }

    #[test]
    fn visit_top_object_fields_enforces_depth_and_ctrl_boundaries() {
        let nested_ok = format!(
            r#"{{"keep":"abcdefgh\nijklmnop🚀","skip":{}0{}}}"#,
            "[".repeat(MAX_JSON_DEPTH - 1),
            "]".repeat(MAX_JSON_DEPTH - 1)
        );
        let mut kept = None;
        visit_top_object_fields(&nested_ok, "must be obj", |k, v| {
            if k == "keep" {
                kept = v.into_str().map(|c| c.into_owned());
            }
        })
        .expect("depth 128 in skipped field must succeed");
        assert_eq!(kept.as_deref(), Some("abcdefgh\nijklmnop🚀"));

        let nested_over = format!(
            r#"{{"skip":{}0{}}}"#,
            "[".repeat(MAX_JSON_DEPTH),
            "]".repeat(MAX_JSON_DEPTH)
        );
        assert!(visit_top_object_fields(&nested_over, "must be obj", |_, _| {}).is_err());

        for offset in 0..16 {
            let prefix = "a".repeat(offset);
            let ctrl = format!(r#""{prefix}\nraw""#).replace("\\n", "\n");
            assert!(parse(&ctrl).is_err(), "raw ctrl at offset {offset}");
        }
    }
}
