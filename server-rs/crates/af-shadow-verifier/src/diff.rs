pub mod http_diff;
pub mod redact;
pub mod timestamp;
pub mod ws_diff;

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::cassette::{VolatileFieldRule, is_forbidden_volatile_path};
use crate::diff::redact::{format_json_preview, format_raw_number_preview};
use crate::diff::timestamp::is_iso_timestamp;

pub use crate::diff::http_diff::{compare_http_responses, compare_http_responses_with_options};
pub use crate::diff::ws_diff::{compare_ws_transcripts, compare_ws_transcripts_with_options};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponseSnapshot {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpResponseSnapshot {
    pub fn content_type(&self) -> Option<&str> {
        self.headers.get("content-type").map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HeaderCompareOptions {
    pub method: Option<String>,
    pub legacy_host: Option<String>,
    pub candidate_host: Option<String>,
    pub legacy_port: Option<u16>,
    pub candidate_port: Option<u16>,
    pub normalize_host_port: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsFrameSnapshot {
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mismatch {
    pub case_id: String,
    pub kind: String,
    pub path: String,
    pub legacy: String,
    pub candidate: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffReport {
    pub ok: bool,
    pub total: usize,
    pub matched: usize,
    pub mismatched: usize,
    pub mismatches: Vec<Mismatch>,
    pub fingerprints: BTreeMap<String, usize>,
}

impl DiffReport {
    pub fn build(total: usize, mismatched_cases: usize, mismatches: Vec<Mismatch>) -> Self {
        let mut fingerprints = BTreeMap::new();
        for mismatch in &mismatches {
            *fingerprints
                .entry(mismatch.fingerprint.clone())
                .or_insert(0) += 1;
        }
        let matched = total.saturating_sub(mismatched_cases);
        Self {
            ok: mismatched_cases == 0 && mismatches.is_empty(),
            total,
            matched,
            mismatched: mismatched_cases,
            mismatches,
            fingerprints,
        }
    }
}

pub(crate) struct DiffContext<'a> {
    pub case_id: &'a str,
    pub volatile: &'a BTreeMap<String, VolatileFieldRule>,
    pub visited_volatile: BTreeSet<String>,
    pub reported_paths: BTreeSet<String>,
    pub raw_legacy_numbers: Option<BTreeMap<String, String>>,
    pub raw_candidate_numbers: Option<BTreeMap<String, String>>,
    pub mismatches: Vec<Mismatch>,
}

pub fn compute_fingerprint(
    kind: &str,
    path: &str,
    legacy_shape: &str,
    candidate_shape: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(b"\0");
    hasher.update(path.as_bytes());
    hasher.update(b"\0");
    hasher.update(legacy_shape.as_bytes());
    hasher.update(b"\0");
    hasher.update(candidate_shape.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub(crate) fn make_mismatch(
    case_id: &str,
    kind: &str,
    path: &str,
    legacy: String,
    candidate: String,
    legacy_shape: &str,
    candidate_shape: &str,
) -> Mismatch {
    let fingerprint = compute_fingerprint(kind, path, legacy_shape, candidate_shape);
    Mismatch {
        case_id: case_id.to_string(),
        kind: kind.to_string(),
        path: path.to_string(),
        legacy,
        candidate,
        fingerprint,
    }
}

fn json_shape(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn is_simple_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn format_child_path(parent: &str, key: &str) -> String {
    if is_simple_key(key) {
        format!("{parent}.{key}")
    } else {
        let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
        format!("{parent}[\"{escaped}\"]")
    }
}

fn is_non_negative_number(value: &Value, raw: Option<&str>) -> bool {
    let Some(num) = value.as_number() else {
        return false;
    };
    if let Some(dec) = raw.and_then(canonical_decimal) {
        return !dec.neg;
    }
    if num.as_u64().is_some() {
        return true;
    }
    if let Some(i) = num.as_i64() {
        return i >= 0;
    }
    match num.as_f64() {
        Some(f) => f.is_finite() && f >= 0.0,
        None => false,
    }
}

fn is_non_empty_string(value: &Value) -> bool {
    match value.as_str() {
        Some(s) => !s.trim().is_empty(),
        None => false,
    }
}

fn satisfies_volatile_rule(value: &Value, raw: Option<&str>, rule: VolatileFieldRule) -> bool {
    match rule {
        VolatileFieldRule::NumberNonNegative => is_non_negative_number(value, raw),
        VolatileFieldRule::NonEmptyString => is_non_empty_string(value),
        VolatileFieldRule::IsoTimestamp => is_iso_timestamp(value),
    }
}

const MAX_JSON_NUMBER_SCAN_DEPTH: usize = 128;

struct JsonNumberScanner<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> JsonNumberScanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            src,
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Option<()> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Some(())
        } else {
            None
        }
    }

    fn expect_bytes(&mut self, lit: &[u8]) -> Option<()> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Some(())
        } else {
            None
        }
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let mut val = 0u16;
        for _ in 0..4 {
            let b = self.peek()?;
            let d = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return None,
            };
            val = (val << 4) | d;
            self.pos += 1;
        }
        Some(val)
    }

    fn parse_string(&mut self) -> Option<String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        loop {
            let b = self.peek()?;
            if b == b'"' {
                self.pos += 1;
                return Some(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self.peek()?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            self.expect_bytes(b"\\u")?;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return None;
                            }
                            let cp = 0x10000
                                + ((u32::from(code - 0xD800) << 10) | u32::from(low - 0xDC00));
                            out.push(char::from_u32(cp)?);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return None;
                        } else {
                            out.push(char::from_u32(u32::from(code))?);
                        }
                    }
                    _ => return None,
                }
                continue;
            }
            if b < 0x20 {
                return None;
            }
            let ch = self.src[self.pos..].chars().next()?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
    }

    fn parse_number(&mut self) -> Option<&'a str> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek()? {
            b'0' => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return None;
                }
            }
            b'1'..=b'9' => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return None;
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
                return None;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Some(&self.src[start..self.pos])
    }

    fn parse_array(
        &mut self,
        path: &str,
        out: &mut BTreeMap<String, String>,
        depth: usize,
    ) -> Option<()> {
        self.expect_byte(b'[')?;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(());
        }
        let mut idx = 0usize;
        loop {
            let child_path = format!("{path}[{idx}]");
            self.parse_value(&child_path, out, depth + 1)?;
            self.skip_ws();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                    idx += 1;
                }
                b']' => {
                    self.pos += 1;
                    return Some(());
                }
                _ => return None,
            }
        }
    }

    fn parse_object(
        &mut self,
        path: &str,
        out: &mut BTreeMap<String, String>,
        depth: usize,
    ) -> Option<()> {
        self.expect_byte(b'{')?;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(());
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect_byte(b':')?;
            let child_path = format_child_path(path, &key);
            self.parse_value(&child_path, out, depth + 1)?;
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(());
                }
                _ => return None,
            }
        }
    }

    fn parse_value(
        &mut self,
        path: &str,
        out: &mut BTreeMap<String, String>,
        depth: usize,
    ) -> Option<()> {
        if depth > MAX_JSON_NUMBER_SCAN_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            b'"' => {
                self.parse_string()?;
                Some(())
            }
            b'{' => self.parse_object(path, out, depth),
            b'[' => self.parse_array(path, out, depth),
            b't' => self.expect_bytes(b"true"),
            b'f' => self.expect_bytes(b"false"),
            b'n' => self.expect_bytes(b"null"),
            b'-' | b'0'..=b'9' => {
                let raw = self.parse_number()?;
                out.insert(path.to_string(), raw.to_string());
                Some(())
            }
            _ => None,
        }
    }
}

pub(crate) fn collect_raw_json_numbers(
    bytes: &[u8],
    root_prefix: &str,
) -> Option<BTreeMap<String, String>> {
    let src = std::str::from_utf8(bytes).ok()?;
    let mut scanner = JsonNumberScanner::new(src);
    let mut out = BTreeMap::new();
    scanner.parse_value(root_prefix, &mut out, 0)?;
    scanner.skip_ws();
    if scanner.pos != scanner.bytes.len() {
        return None;
    }
    Some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CanonicalDecimal {
    neg: bool,
    sig_digits: String,
    exp_neg: bool,
    exp_abs: String,
}

fn strip_leading_zeros(s: &str) -> &str {
    let trimmed = s.trim_start_matches('0');
    if trimmed.is_empty() { "0" } else { trimmed }
}

fn big_uint_cmp(a: &str, b: &str) -> Ordering {
    let a = strip_leading_zeros(a);
    let b = strip_leading_zeros(b);
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn big_uint_add_u128(a: &str, mut carry: u128) -> String {
    let a = strip_leading_zeros(a);
    let mut rev_digits = Vec::with_capacity(a.len() + 40);
    let a_bytes = a.as_bytes();
    let mut idx = a_bytes.len();
    while idx > 0 || carry > 0 {
        let d = if idx > 0 {
            idx -= 1;
            u128::from(a_bytes[idx] - b'0')
        } else {
            0
        };
        let sum = d + carry;
        rev_digits.push(b'0' + (sum % 10) as u8);
        carry = sum / 10;
    }
    rev_digits.reverse();
    String::from_utf8(rev_digits).unwrap_or_else(|_| "0".to_string())
}

fn big_uint_sub(larger: &str, smaller: &str) -> String {
    let a = strip_leading_zeros(larger).as_bytes();
    let b = strip_leading_zeros(smaller).as_bytes();
    let mut rev_digits = Vec::with_capacity(a.len());
    let mut ia = a.len();
    let mut ib = b.len();
    let mut borrow: i16 = 0;
    while ia > 0 {
        ia -= 1;
        let da = i16::from(a[ia] - b'0') - borrow;
        let db = if ib > 0 {
            ib -= 1;
            i16::from(b[ib] - b'0')
        } else {
            0
        };
        let diff = if da < db {
            borrow = 1;
            da + 10 - db
        } else {
            borrow = 0;
            da - db
        };
        rev_digits.push(b'0' + diff as u8);
    }
    rev_digits.reverse();
    let raw = String::from_utf8(rev_digits).unwrap_or_else(|_| "0".to_string());
    strip_leading_zeros(&raw).to_string()
}

fn signed_big_add_i128(exp_neg: bool, exp_abs: &str, delta: i128) -> (bool, String) {
    let normalized = strip_leading_zeros(exp_abs);
    if delta == 0 {
        return (exp_neg && normalized != "0", normalized.to_string());
    }
    let delta_neg = delta < 0;
    let delta_abs = delta.unsigned_abs();
    if exp_neg == delta_neg {
        let sum = big_uint_add_u128(normalized, delta_abs);
        return (exp_neg && sum != "0", sum);
    }
    let delta_str = delta_abs.to_string();
    match big_uint_cmp(normalized, &delta_str) {
        Ordering::Equal => (false, "0".to_string()),
        Ordering::Greater => (exp_neg, big_uint_sub(normalized, &delta_str)),
        Ordering::Less => (delta_neg, big_uint_sub(&delta_str, normalized)),
    }
}

fn canonical_decimal(raw: &str) -> Option<CanonicalDecimal> {
    let (neg, rest) = match raw.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, raw),
    };
    let (mantissa, exp_str) = match rest.find(['e', 'E']) {
        Some(idx) => (&rest[..idx], Some(&rest[idx + 1..])),
        None => (rest, None),
    };
    let (int_part, frac_part) = match mantissa.split_once('.') {
        Some((i, f)) => (i, f),
        None => (mantissa, ""),
    };
    let mut digits = String::with_capacity(int_part.len() + frac_part.len());
    digits.push_str(int_part);
    digits.push_str(frac_part);
    let bytes = digits.as_bytes();
    if !bytes.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let Some(first) = bytes.iter().position(|&b| b != b'0') else {
        return Some(CanonicalDecimal {
            neg: false,
            sig_digits: String::new(),
            exp_neg: false,
            exp_abs: "0".to_string(),
        });
    };
    let last = bytes.iter().rposition(|&b| b != b'0')?;
    let (raw_exp_neg, raw_exp_digits) = match exp_str {
        Some(s) => {
            let (is_neg, abs_s) = if let Some(r) = s.strip_prefix('-') {
                (true, r)
            } else if let Some(r) = s.strip_prefix('+') {
                (false, r)
            } else {
                (false, s)
            };
            if abs_s.is_empty() || !abs_s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (is_neg, strip_leading_zeros(abs_s))
        }
        None => (false, "0"),
    };
    let frac_len = i128::try_from(frac_part.len()).ok()?;
    let trailing_zeros = i128::try_from(bytes.len() - 1 - last).ok()?;
    let (exp_neg, exp_abs) =
        signed_big_add_i128(raw_exp_neg, raw_exp_digits, trailing_zeros - frac_len);
    Some(CanonicalDecimal {
        neg,
        sig_digits: digits[first..=last].to_string(),
        exp_neg,
        exp_abs,
    })
}

fn raw_numbers_equal(raw_a: &str, raw_b: &str) -> Option<bool> {
    if raw_a == raw_b {
        return Some(true);
    }
    let ca = canonical_decimal(raw_a)?;
    let cb = canonical_decimal(raw_b)?;
    Some(ca == cb)
}

fn lookup_raw_pair<'a>(ctx: &'a DiffContext<'_>, path: &str) -> (Option<&'a str>, Option<&'a str>) {
    let raw_a = ctx
        .raw_legacy_numbers
        .as_ref()
        .and_then(|map| map.get(path))
        .map(String::as_str);
    let raw_b = ctx
        .raw_candidate_numbers
        .as_ref()
        .and_then(|map| map.get(path))
        .map(String::as_str);
    (raw_a, raw_b)
}

fn exact_int(n: &serde_json::Number) -> Option<i128> {
    n.as_i64()
        .map(i128::from)
        .or_else(|| n.as_u64().map(i128::from))
}

fn int_equals_float(i: i128, f: f64) -> bool {
    if !f.is_finite() || f.fract() != 0.0 {
        return false;
    }
    let min_f = i128::MIN as f64;
    if !(min_f..-min_f).contains(&f) {
        return false;
    }
    let fi = f as i128;
    (fi as f64) == f && fi == i
}

fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if a == b {
        return true;
    }
    match (exact_int(a), exact_int(b)) {
        (Some(ia), Some(ib)) => ia == ib,
        (Some(ia), None) => b.as_f64().is_some_and(|fb| int_equals_float(ia, fb)),
        (None, Some(ib)) => a.as_f64().is_some_and(|fa| int_equals_float(ib, fa)),
        (None, None) => a.as_f64() == b.as_f64(),
    }
}

fn lookup_volatile_rule(
    volatile: &BTreeMap<String, VolatileFieldRule>,
    path: &str,
    ws_relative_path: Option<&str>,
) -> Option<(String, VolatileFieldRule)> {
    if let Some(rule) = volatile.get(path) {
        return Some((path.to_string(), *rule));
    }
    if let Some(rel) = ws_relative_path
        && let Some(rule) = volatile.get(rel)
    {
        return Some((rel.to_string(), *rule));
    }
    None
}

pub(crate) fn diff_json_recursive(
    ctx: &mut DiffContext<'_>,
    path: &str,
    ws_rel_path: Option<&str>,
    legacy: &Value,
    candidate: &Value,
) {
    if let Some((matched_key, rule)) = lookup_volatile_rule(ctx.volatile, path, ws_rel_path) {
        ctx.visited_volatile.insert(matched_key.clone());
        if is_forbidden_volatile_path(path) || is_forbidden_volatile_path(&matched_key) {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "forbidden_volatile_rule",
                path,
                "<forbidden>".to_string(),
                "<forbidden>".to_string(),
                "forbidden",
                "forbidden",
            ));
            return;
        }
        let (raw_a, raw_b) = lookup_raw_pair(ctx, path);
        let legacy_ok = satisfies_volatile_rule(legacy, raw_a, rule);
        let candidate_ok = satisfies_volatile_rule(candidate, raw_b, rule);
        if !legacy_ok || !candidate_ok {
            let legacy_shape = if legacy_ok {
                json_shape(legacy).to_string()
            } else {
                format!("invalid:{}", json_shape(legacy))
            };
            let candidate_shape = if candidate_ok {
                json_shape(candidate).to_string()
            } else {
                format!("invalid:{}", json_shape(candidate))
            };
            let legacy_preview = match legacy {
                Value::Number(n) => format_raw_number_preview(path, raw_a, n),
                _ => format_json_preview(path, legacy),
            };
            let candidate_preview = match candidate {
                Value::Number(n) => format_raw_number_preview(path, raw_b, n),
                _ => format_json_preview(path, candidate),
            };
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "volatile_rule",
                path,
                legacy_preview,
                candidate_preview,
                &legacy_shape,
                &candidate_shape,
            ));
        }
        return;
    }

    match (legacy, candidate) {
        (Value::Null, Value::Null) => {}
        (Value::Bool(a), Value::Bool(b)) => {
            if a != b {
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
                    "json_diff",
                    path,
                    a.to_string(),
                    b.to_string(),
                    "boolean",
                    "boolean",
                ));
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            let (raw_a, raw_b) = lookup_raw_pair(ctx, path);
            let equal = match (raw_a, raw_b) {
                (Some(ra), Some(rb)) => raw_numbers_equal(ra, rb).unwrap_or_else(|| numbers_equal(a, b)),
                _ => numbers_equal(a, b),
            };
            if !equal {
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
                    "json_diff",
                    path,
                    format_raw_number_preview(path, raw_a, a),
                    format_raw_number_preview(path, raw_b, b),
                    "number",
                    "number",
                ));
            }
        }
        (Value::String(a), Value::String(b)) => {
            if a != b {
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
                    "json_diff",
                    path,
                    format_json_preview(path, legacy),
                    format_json_preview(path, candidate),
                    "string",
                    "string",
                ));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            let shared = a.len().min(b.len());
            for idx in 0..shared {
                let child_path = format!("{path}[{idx}]");
                let child_rel = ws_rel_path.map(|r| format!("{r}[{idx}]"));
                diff_json_recursive(
                    ctx,
                    &child_path,
                    child_rel.as_deref(),
                    &a[idx],
                    &b[idx],
                );
            }
            if a.len() != b.len() {
                ctx.mismatches.push(make_mismatch(
                    ctx.case_id,
                    "array_length",
                    path,
                    a.len().to_string(),
                    b.len().to_string(),
                    "array",
                    "array",
                ));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            let mut keys = BTreeSet::new();
            for key in a.keys() {
                keys.insert(key.as_str());
            }
            for key in b.keys() {
                keys.insert(key.as_str());
            }
            for key in keys {
                let child_path = format_child_path(path, key);
                let child_rel = ws_rel_path.map(|r| format_child_path(r, key));
                match (a.get(key), b.get(key)) {
                    (Some(va), Some(vb)) => {
                        diff_json_recursive(ctx, &child_path, child_rel.as_deref(), va, vb)
                    }
                    (Some(va), None) => {
                        ctx.reported_paths.insert(child_path.clone());
                        if let Some(rel) = &child_rel {
                            ctx.reported_paths.insert(rel.clone());
                        }
                        ctx.mismatches.push(make_mismatch(
                            ctx.case_id,
                            "missing_field",
                            &child_path,
                            format_json_preview(&child_path, va),
                            "<missing>".to_string(),
                            json_shape(va),
                            "missing",
                        ));
                    }
                    (None, Some(vb)) => {
                        ctx.reported_paths.insert(child_path.clone());
                        if let Some(rel) = &child_rel {
                            ctx.reported_paths.insert(rel.clone());
                        }
                        ctx.mismatches.push(make_mismatch(
                            ctx.case_id,
                            "extra_field",
                            &child_path,
                            "<missing>".to_string(),
                            format_json_preview(&child_path, vb),
                            "missing",
                            json_shape(vb),
                        ));
                    }
                    (None, None) => {}
                }
            }
        }
        (a, b) => {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "type_mismatch",
                path,
                format_json_preview(path, a),
                format_json_preview(path, b),
                json_shape(a),
                json_shape(b),
            ));
        }
    }
}

pub(crate) fn check_volatile_invariants(ctx: &mut DiffContext<'_>) {
    for vol_path in ctx.volatile.keys() {
        if is_forbidden_volatile_path(vol_path) {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "forbidden_volatile_rule",
                vol_path,
                "<forbidden>".to_string(),
                "<forbidden>".to_string(),
                "forbidden",
                "forbidden",
            ));
            continue;
        }
        if !ctx.visited_volatile.contains(vol_path) && !ctx.reported_paths.contains(vol_path) {
            ctx.mismatches.push(make_mismatch(
                ctx.case_id,
                "volatile_missing",
                vol_path,
                "<missing>".to_string(),
                "<missing>".to_string(),
                "missing",
                "missing",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_equal_avoids_int_float_precision_loss() {
        let int_9007199254740993: serde_json::Number = serde_json::from_str("9007199254740993").unwrap();
        let float_9007199254740992: serde_json::Number = serde_json::from_str("9007199254740992.0").unwrap();
        assert!(!numbers_equal(&int_9007199254740993, &float_9007199254740992));

        let int_u64_max: serde_json::Number = serde_json::from_str("18446744073709551615").unwrap();
        let float_u64_next: serde_json::Number = serde_json::from_str("18446744073709551616.0").unwrap();
        assert!(!numbers_equal(&int_u64_max, &float_u64_next));

        let int_9007199254740992: serde_json::Number = serde_json::from_str("9007199254740992").unwrap();
        assert!(numbers_equal(&int_9007199254740992, &float_9007199254740992));

        let int_1: serde_json::Number = serde_json::from_str("1").unwrap();
        let float_1: serde_json::Number = serde_json::from_str("1.0").unwrap();
        assert!(numbers_equal(&int_1, &float_1));
    }

    #[test]
    fn raw_json_number_collector_and_canonical_decimal_preserve_exact_precision() {
        assert_eq!(raw_numbers_equal("1.0", "1"), Some(true));
        assert_eq!(raw_numbers_equal("1e2", "100.0"), Some(true));
        assert_eq!(raw_numbers_equal("-0.0", "0"), Some(true));
        assert_eq!(raw_numbers_equal("1.0000000000000001", "1"), Some(false));
        assert_eq!(
            raw_numbers_equal("9007199254740993", "9007199254740992.0"),
            Some(false)
        );

        let raw = br#"{
            "nested": {
                "a\u0062": [ 1.0000000000000001 , 1e2 ],
                "k\"q": -0.0
            }
        }"#;
        let collected = collect_raw_json_numbers(raw, "$").unwrap();
        assert_eq!(
            collected.get("$.nested.ab[0]").map(String::as_str),
            Some("1.0000000000000001")
        );
        assert_eq!(collected.get("$.nested.ab[1]").map(String::as_str), Some("1e2"));
        assert_eq!(
            collected.get(r#"$.nested["k\"q"]"#).map(String::as_str),
            Some("-0.0")
        );

        assert_eq!(
            raw_numbers_equal("1e-9223372036854775809", "2e-9223372036854775809"),
            Some(false)
        );
        assert_eq!(
            raw_numbers_equal("1e-9223372036854775809", "0"),
            Some(false)
        );
        assert_eq!(
            raw_numbers_equal("10e-9223372036854775810", "1e-9223372036854775809"),
            Some(true)
        );
        assert_eq!(
            raw_numbers_equal("0e-9223372036854775809", "0"),
            Some(true)
        );
    }
}
