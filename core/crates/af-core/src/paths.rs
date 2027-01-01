//! The JSON form of a raw repository path (design §9 v2.10, PR 2 ambiguity 9).
//!
//! A path is raw bytes. Its ledger form is a string in which exactly the
//! bytes that are not valid UTF-8 and the literal `%` (0x25) are written as
//! `%XX` (uppercase hex); everything else is kept as is. The mapping is a
//! bijection: [`decode`] of [`encode`] is the identity and [`decode`] accepts
//! only strings [`encode`] can produce. Sorting, dedup, digests and limits
//! work on the raw bytes; prefix comparisons (`affected()`'s stack roots)
//! compare encoded strings with each other.

use alloc::string::String;
use alloc::vec::Vec;

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn escape(out: &mut String, byte: u8) {
    out.push('%');
    out.push(char::from(HEX[usize::from(byte >> 4)]));
    out.push(char::from(HEX[usize::from(byte & 0x0f)]));
}

/// The ledger string of raw path bytes.
pub fn encode(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '%' {
                escape(&mut out, b'%');
            } else {
                out.push(c);
            }
        }
        for byte in chunk.invalid() {
            escape(&mut out, *byte);
        }
    }
    out
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The raw bytes of a ledger path string; `None` for a string [`encode`]
/// never produces (lowercase or short escapes, an escaped byte that is
/// valid UTF-8 in place, a bare `%`).
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_value(*bytes.get(i + 1)?)?;
            let lo = hex_value(*bytes.get(i + 2)?)?;
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    (encode(&out) == text).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn only_invalid_bytes_and_percent_are_escaped() {
        assert_eq!(encode(b"plain/a.txt"), "plain/a.txt");
        assert_eq!(encode("é/ü.txt".as_bytes()), "é/ü.txt");
        assert_eq!(encode(b"100%.txt"), "100%25.txt");
        assert_eq!(encode(b"%41"), "%2541");
        assert_eq!(encode(b"bad\xff\xfe.txt"), "bad%FF%FE.txt");
        // A truncated multi-byte sequence is invalid byte by byte.
        assert_eq!(encode(b"x\xc3"), "x%C3");
    }

    #[test]
    fn decoding_is_the_inverse_and_rejects_foreign_forms() {
        let samples: Vec<&[u8]> = vec![
            b"",
            b"a",
            b"100%.txt",
            b"%41",
            b"bad\xff.txt",
            "é".as_bytes(),
            b"\xc3\x28",
            b"%%",
        ];
        for raw in samples {
            assert_eq!(decode(&encode(raw)).as_deref(), Some(raw));
        }
        assert_eq!(decode("%"), None);
        assert_eq!(decode("%4"), None);
        assert_eq!(decode("%ff"), None);
        // `%41` decodes to `A`, which `encode` writes unescaped.
        assert_eq!(decode("%41"), None);
        // An escaped valid UTF-8 sequence is not canonical.
        assert_eq!(decode("%C3%A9"), None);
    }

    #[test]
    fn raw_order_differs_from_encoded_order_and_is_the_one_used() {
        // 0x25 ('%') sorts before 'A' raw; its encoding keeps that order here,
        // but an invalid high byte sorts after every ASCII byte raw.
        let mut raw: Vec<&[u8]> = vec![b"\xff", b"z", b"%"];
        raw.sort();
        let encoded: Vec<String> = raw.iter().map(|r| encode(r)).collect();
        assert_eq!(encoded, vec!["%25", "z", "%FF"]);
    }
}
