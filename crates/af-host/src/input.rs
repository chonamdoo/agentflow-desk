//! Input hygiene shared by the three entry points — `normalize`, `collect`,
//! `collect_usage` (design §5 `provider.error` rule (vi), §8.2).
//!
//! Host CLIs are Node programs: `JSON.stringify` emits an unpaired UTF-16
//! surrogate as a `\udXXX` escape and `JSON.parse` accepts it, while
//! `serde_json` rejects the whole document. Dropping such a payload would
//! lose a command (a fail-open path for the PR 5 pre-block) or a result
//! event, so every unpaired surrogate escape is replaced by `\uFFFD` before
//! parsing. Paired escapes and escaped backslashes are left alone.

use std::borrow::Cow;

use serde_json::{Map, Value};

/// Hook payloads and spawned-CLI streams read from stdin.
pub const MAX_PAYLOAD_BYTES: u64 = 8 * 1024 * 1024;
/// Host transcripts read by `collect_usage`.
pub const MAX_TRANSCRIPT_BYTES: u64 = 256 * 1024 * 1024;
/// Known-prefix `output_lines` kept per event (rule 8).
pub const MAX_OUTPUT_LINES: usize = 64;

fn hex4(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 4 {
        return None;
    }
    let text = std::str::from_utf8(&bytes[..4]).ok()?;
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(text, 16).ok()
}

fn escape_at(bytes: &[u8], at: usize) -> Option<u16> {
    match bytes.get(at..at + 2) {
        Some(b"\\u") => hex4(&bytes[at + 2..]),
        _ => None,
    }
}

/// Replace every unpaired surrogate escape with `\uFFFD`.
pub fn replace_lone_surrogates(bytes: &[u8]) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            if let Some(out) = out.as_mut() {
                out.push(bytes[i]);
            }
            i += 1;
            continue;
        }
        // In valid JSON a backslash only starts an escape inside a string, so
        // a linear scan over two-byte escapes is exact (`\\` is skipped whole).
        let (len, lone) = match escape_at(bytes, i) {
            Some(0xD800..=0xDBFF) => match escape_at(bytes, i + 6) {
                Some(0xDC00..=0xDFFF) => (12, false),
                _ => (6, true),
            },
            Some(0xDC00..=0xDFFF) => (6, true),
            Some(_) => (6, false),
            None => (2.min(bytes.len() - i), false),
        };
        if lone {
            let out = out.get_or_insert_with(|| bytes[..i].to_vec());
            out.extend_from_slice(b"\\uFFFD");
        } else if let Some(out) = out.as_mut() {
            out.extend_from_slice(&bytes[i..i + len]);
        }
        i += len;
    }
    match out {
        Some(fixed) => Cow::Owned(fixed),
        None => Cow::Borrowed(bytes),
    }
}

/// Read all of `reader`, keeping at most `limit` bytes. The sha256 always
/// covers the whole input: `Ok(Err(digest))` = larger than `limit`.
pub fn read_bounded(
    mut reader: impl std::io::Read,
    limit: u64,
) -> std::io::Result<Result<Vec<u8>, String>> {
    use sha2::{Digest, Sha256};
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut kept = Vec::new();
    let mut hasher = Sha256::new();
    let mut total: usize = 0;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&chunk[..n]);
        total = total.saturating_add(n);
        if total <= limit {
            kept.extend_from_slice(&chunk[..n]);
        } else if !kept.is_empty() {
            kept = Vec::new();
        }
    }
    if total > limit {
        return Ok(Err(hex::encode(hasher.finalize())));
    }
    Ok(Ok(kept))
}

/// Parse one JSON document after surrogate repair.
pub fn parse(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(&replace_lone_surrogates(bytes)).ok()
}

/// Parse one JSON object (a stream or transcript line).
pub fn parse_object(bytes: &[u8]) -> Option<Map<String, Value>> {
    match parse(bytes)? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(text: &str) -> String {
        String::from_utf8(replace_lone_surrogates(text.as_bytes()).into_owned()).unwrap()
    }

    #[test]
    fn only_unpaired_surrogates_change() {
        assert_eq!(fixed(r#""a \udc00""#), r#""a \uFFFD""#);
        assert_eq!(fixed(r#""\ud800x""#), r#""\uFFFDx""#);
        assert_eq!(fixed(r#""\ud800\u0041""#), r#""\uFFFD\u0041""#);
        assert_eq!(fixed(r#""\ud83d\ude00""#), r#""\ud83d\ude00""#);
        assert_eq!(fixed(r#""\uD83D\uDE00\uDBFF""#), r#""\uD83D\uDE00\uFFFD""#);
        assert_eq!(fixed(r#""\\udc00""#), r#""\\udc00""#);
        assert_eq!(fixed(r#""\\\udc00""#), r#""\\\uFFFD""#);
        assert_eq!(fixed(r#""\u00e9 \n""#), r#""\u00e9 \n""#);
        assert!(matches!(
            replace_lone_surrogates(b"plain"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn truncated_escapes_do_not_panic() {
        for text in ["\\", "\\u", "\\ud8", "\\ud800", "\\ud800\\", "\\ud800\\udc"] {
            let _ = replace_lone_surrogates(text.as_bytes());
        }
        assert_eq!(fixed("\\ud800\\udc"), "\\uFFFD\\udc");
    }

    #[test]
    fn bounded_reads_keep_the_whole_digest() {
        let data = vec![b'x'; 200_000];
        assert_eq!(read_bounded(&data[..], 200_000).unwrap().unwrap(), data);
        let over = read_bounded(&data[..], 199_999).unwrap().unwrap_err();
        assert_eq!(over, crate::sha256_hex(&data));
    }

    #[test]
    fn repaired_documents_parse() {
        let value = parse(br#"{"c": "rm \udc00"}"#).unwrap();
        assert_eq!(value["c"], "rm \u{fffd}");
    }
}
