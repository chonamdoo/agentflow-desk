use std::collections::BTreeMap;

use crate::json::{self, JsonValue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecError {
    pub code: &'static str,
    pub message: String,
    pub exit_code: i32,
    pub details: BTreeMap<String, JsonValue>,
}

#[inline(never)]
pub(crate) fn concat_parts(parts: &[&str]) -> String {
    let total: usize = parts.iter().map(|part| part.len()).sum();
    let mut out = String::with_capacity(total);
    for part in parts {
        out.push_str(part);
    }
    out
}

#[inline(never)]
pub(crate) fn push_u64(out: &mut String, mut n: u64) {
    let mut digits = [0u8; 20];
    let mut len = 0usize;
    if n == 0 {
        out.push('0');
        return;
    }
    while n > 0 {
        digits[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
    }
    while len > 0 {
        len -= 1;
        out.push(digits[len] as char);
    }
}

#[inline(never)]
pub(crate) fn push_i64(out: &mut String, n: i64) {
    if n < 0 {
        out.push('-');
    }
    push_u64(out, n.unsigned_abs());
}

#[inline(never)]
pub(crate) fn u64_to_string(n: u64) -> String {
    let mut out = String::with_capacity(20);
    push_u64(&mut out, n);
    out
}

#[inline(never)]
pub(crate) fn msg_with_u64(prefix: &str, n: u64, suffix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + 20 + suffix.len());
    out.push_str(prefix);
    push_u64(&mut out, n);
    out.push_str(suffix);
    out
}

fn io_kind_str(kind: std::io::ErrorKind) -> &'static str {
    use std::io::ErrorKind;
    match kind {
        ErrorKind::NotFound => "not found",
        ErrorKind::PermissionDenied => "permission denied",
        ErrorKind::AlreadyExists => "already exists",
        ErrorKind::InvalidInput => "invalid input",
        ErrorKind::InvalidData => "invalid data",
        ErrorKind::TimedOut => "timed out",
        ErrorKind::Interrupted => "interrupted",
        ErrorKind::BrokenPipe => "broken pipe",
        ErrorKind::UnexpectedEof => "unexpected eof",
        _ => "io error",
    }
}

#[inline(never)]
pub(crate) fn io_err_msg(prefix: &str, subject: &str, err: &std::io::Error) -> String {
    concat_parts(&[prefix, subject, ": ", io_kind_str(err.kind())])
}

impl ExecError {
    pub fn invalid_args(message: impl Into<String>) -> Self {
        Self::new("invalid_args", message, 2)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new("io_error", message, 1)
    }

    pub fn new(code: &'static str, message: impl Into<String>, exit_code: i32) -> Self {
        Self::new_owned(code, message.into(), exit_code)
    }

    #[inline(never)]
    fn new_owned(code: &'static str, message: String, exit_code: i32) -> Self {
        Self {
            code,
            message,
            exit_code,
            details: BTreeMap::new(),
        }
    }

    pub fn with_detail(self, key: impl Into<String>, value: JsonValue) -> Self {
        self.insert_detail(key.into(), value)
    }

    #[inline(never)]
    fn insert_detail(mut self, key: String, value: JsonValue) -> Self {
        self.details.insert(key, value);
        self
    }

    pub fn to_json(&self) -> JsonValue {
        let mut map = self.details.clone();
        map.insert("ok".to_string(), JsonValue::Bool(false));
        map.insert("code".to_string(), JsonValue::String(self.code.to_string()));
        map.insert(
            "message".to_string(),
            JsonValue::String(self.message.clone()),
        );
        JsonValue::Object(map)
    }

    #[inline(never)]
    pub fn write_json_to(&self, out: &mut String) {
        let mut wrote_code = false;
        let mut wrote_message = false;
        let mut wrote_ok = false;
        let mut first = true;
        out.push('{');
        let mut write_field = |out: &mut String, key: &str, write_val: &dyn Fn(&mut String)| {
            if !first {
                out.push(',');
            }
            first = false;
            json::write_escaped_string(key, out);
            out.push(':');
            write_val(out);
        };
        for (key, value) in &self.details {
            let key_str = key.as_str();
            if key_str == "code" || key_str == "message" || key_str == "ok" {
                continue;
            }
            if !wrote_code && key_str > "code" {
                write_field(out, "code", &|buf| {
                    json::write_escaped_string(self.code, buf)
                });
                wrote_code = true;
            }
            if !wrote_message && key_str > "message" {
                write_field(out, "message", &|buf| {
                    json::write_escaped_string(&self.message, buf)
                });
                wrote_message = true;
            }
            if !wrote_ok && key_str > "ok" {
                write_field(out, "ok", &|buf| buf.push_str("false"));
                wrote_ok = true;
            }
            write_field(out, key_str, &|buf| value.write_to(buf));
        }
        if !wrote_code {
            write_field(out, "code", &|buf| {
                json::write_escaped_string(self.code, buf)
            });
        }
        if !wrote_message {
            write_field(out, "message", &|buf| {
                json::write_escaped_string(&self.message, buf)
            });
        }
        if !wrote_ok {
            write_field(out, "ok", &|buf| buf.push_str("false"));
        }
        out.push('}');
    }
}

pub type ExecResult<T> = Result<T, ExecError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_json_to_matches_to_json_across_key_order_and_collisions() {
        let cases = [
            ExecError::new("invalid_args", "plain error", 2),
            ExecError::new("unsupported", "with details", 2)
                .with_detail("alpha", JsonValue::string("first"))
                .with_detail("input", JsonValue::string("mid"))
                .with_detail("mode", JsonValue::Bool(true))
                .with_detail("provider", JsonValue::string("agy"))
                .with_detail("scoped", JsonValue::Bool(true))
                .with_detail("tier", JsonValue::string("unscoped")),
            ExecError::new("real_code", "real_message", 2)
                .with_detail("code", JsonValue::string("ignored"))
                .with_detail("message", JsonValue::string("ignored"))
                .with_detail("ok", JsonValue::Bool(true))
                .with_detail("zebra", JsonValue::u64(42)),
        ];
        for err in cases {
            let mut streamed = String::new();
            err.write_json_to(&mut streamed);
            assert_eq!(streamed, err.to_json().to_json_string());
        }
        let mut neg = String::new();
        push_i64(&mut neg, i64::MIN);
        assert_eq!(neg, i64::MIN.to_string());
    }
}
