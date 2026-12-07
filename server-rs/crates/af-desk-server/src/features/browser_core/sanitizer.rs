use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

pub const MAX_SANITIZE_PASSES: usize = 16;
pub const DEFAULT_MAX_UNTRUSTED_WEB_BYTES: usize = 64 * 1024;
pub const NONCE_HEX_LEN: usize = 32;

const MARKER_REPLACEMENTS: [(&str, &str); 4] = [
    ("END_AF_UNTRUSTED_WEB", "[NEUTRALIZED_END_WEB_FENCE]"),
    ("AF_UNTRUSTED_WEB", "[NEUTRALIZED_WEB_FENCE]"),
    ("UNTRUSTED_PAGE_CONTENT", "[NEUTRALIZED_PAGE_FENCE]"),
    ("COMPUTER_USE_UNTRUSTED_OUTPUT", "[NEUTRALIZED_CU_FENCE]"),
];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SanitizeError {
    #[error("origin is required")]
    EmptyOrigin,
    #[error("origin contains forbidden characters")]
    UnsafeOriginCharacters,
    #[error("origin is not a valid http or https URL")]
    InvalidOriginUrl,
    #[error("origin must not contain userinfo")]
    OriginUserinfoForbidden,
    #[error("origin must use http or https scheme")]
    UnsupportedOriginScheme,
    #[error("sanitization did not converge within {MAX_SANITIZE_PASSES} passes")]
    DidNotConverge,
    #[error("csprng unavailable for untrusted web fence nonce")]
    CsprngUnavailable,
    #[error("sanitization_invariant_failed: {0}")]
    InvariantFailed(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WrappedUntrustedWeb {
    pub wrapped: String,
    pub body: String,
    pub origin: String,
    pub nonce: String,
    pub taint: u8,
    pub untrusted: bool,
    pub passes_used: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntrustedWebMetadata {
    pub untrusted: bool,
    pub taint: u8,
    pub origin: String,
    pub nonce: String,
}

impl WrappedUntrustedWeb {
    pub fn metadata(&self) -> UntrustedWebMetadata {
        UntrustedWebMetadata {
            untrusted: self.untrusted,
            taint: self.taint,
            origin: self.origin.clone(),
            nonce: self.nonce.clone(),
        }
    }
}

pub fn generate_nonce_hex_128() -> Result<String, SanitizeError> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|_| SanitizeError::CsprngUnavailable)?;
    let mut out = String::with_capacity(NONCE_HEX_LEN);
    for byte in raw {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

pub fn canonicalize_http_origin(raw: &str) -> Result<String, SanitizeError> {
    if has_unsafe_origin_chars(raw) {
        return Err(SanitizeError::UnsafeOriginCharacters);
    }
    if raw.is_empty() {
        return Err(SanitizeError::EmptyOrigin);
    }
    let parsed = Url::parse(raw).map_err(|_| SanitizeError::InvalidOriginUrl)?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SanitizeError::OriginUserinfoForbidden);
    }
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(SanitizeError::UnsupportedOriginScheme);
    }
    let host = parsed.host_str().ok_or(SanitizeError::InvalidOriginUrl)?;
    if host.is_empty() || has_unsafe_origin_chars(host) {
        return Err(SanitizeError::UnsafeOriginCharacters);
    }
    let origin = match parsed.port() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    };
    if has_unsafe_origin_chars(&origin) {
        return Err(SanitizeError::UnsafeOriginCharacters);
    }
    Ok(origin)
}

fn has_unsafe_origin_chars(value: &str) -> bool {
    value.contains("<<<")
        || value.contains(">>>")
        || value.chars().any(|ch| {
            ch.is_control()
                || ch.is_whitespace()
                || matches!(ch, '<' | '>' | '\\')
                || is_invisible_unicode_format(ch)
        })
}

fn is_stripped_ascii_control(ch: char) -> bool {
    matches!(ch as u32, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F)
}

fn is_invisible_unicode_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
    )
}

pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> (&str, bool) {
    if input.len() <= max_bytes {
        return (input, false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    (&input[..end], true)
}

pub fn canonicalize_untrusted_text(raw: &str, max_bytes: usize) -> (String, bool) {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = normalized
        .chars()
        .filter(|&ch| !is_stripped_ascii_control(ch) && !is_invisible_unicode_format(ch))
        .collect();
    let (sliced, truncated) = truncate_utf8_bytes(&cleaned, max_bytes);
    (sliced.to_string(), truncated)
}

pub fn sanitize_untrusted_web_body(
    raw: &str,
    max_bytes: usize,
) -> Result<(String, usize, bool), SanitizeError> {
    sanitize_untrusted_web_body_with_passes(raw, max_bytes, MAX_SANITIZE_PASSES)
}

pub fn sanitize_untrusted_web_body_with_passes(
    raw: &str,
    max_bytes: usize,
    max_passes: usize,
) -> Result<(String, usize, bool), SanitizeError> {
    if max_passes == 0 {
        return Err(SanitizeError::DidNotConverge);
    }
    let (mut current, truncated) = canonicalize_untrusted_text(raw, max_bytes);
    for pass in 0..max_passes {
        let (next, changed) = run_sanitize_pass(&current);
        if !changed {
            verify_body_invariants(&current)?;
            return Ok((current, pass, truncated));
        }
        current = next;
    }
    Err(SanitizeError::DidNotConverge)
}

pub fn wrap_untrusted_web_content(
    raw: &str,
    origin: &str,
) -> Result<WrappedUntrustedWeb, SanitizeError> {
    wrap_untrusted_web_content_with_limit(raw, origin, DEFAULT_MAX_UNTRUSTED_WEB_BYTES)
}

pub fn wrap_untrusted_web_content_with_limit(
    raw: &str,
    origin: &str,
    max_bytes: usize,
) -> Result<WrappedUntrustedWeb, SanitizeError> {
    let canonical_origin = canonicalize_http_origin(origin)?;
    let (body, passes_used, truncated) = sanitize_untrusted_web_body(raw, max_bytes)?;
    let nonce = generate_nonce_hex_128()?;
    verify_body_invariants(&body)?;
    if nonce.len() < 16 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SanitizeError::InvariantFailed("invalid_nonce"));
    }
    let wrapped = format!(
        "<<<AF_UNTRUSTED_WEB nonce={nonce} origin={canonical_origin} taint=1>>>\n{body}\n<<<END_AF_UNTRUSTED_WEB nonce={nonce}>>>"
    );
    verify_wrapped_roundtrip(&wrapped, &nonce, &canonical_origin, &body)?;
    Ok(WrappedUntrustedWeb {
        wrapped,
        body,
        origin: canonical_origin,
        nonce,
        taint: 1,
        untrusted: true,
        passes_used,
        truncated,
    })
}

fn run_sanitize_pass(input: &str) -> (String, bool) {
    let mut changed = false;
    let mut after_angles = String::with_capacity(input.len());
    let mut idx = 0usize;
    while idx < input.len() {
        if input[idx..].starts_with("<<<") {
            after_angles.push_str("‹‹‹");
            idx += 3;
            changed = true;
        } else if input[idx..].starts_with(">>>") {
            after_angles.push_str("›››");
            idx += 3;
            changed = true;
        } else {
            let ch = input[idx..].chars().next().unwrap_or_default();
            match ch {
                '<' => {
                    after_angles.push_str("&lt;");
                    changed = true;
                }
                '>' => {
                    after_angles.push_str("&gt;");
                    changed = true;
                }
                _ => after_angles.push(ch),
            }
            idx += ch.len_utf8();
        }
    }
    let mut current = after_angles;
    for (keyword, replacement) in MARKER_REPLACEMENTS {
        let (next, marker_changed) =
            replace_whitespace_collapsed_ci(&current, keyword, replacement);
        if marker_changed {
            changed = true;
            current = next;
        }
    }
    (current, changed)
}

fn replace_whitespace_collapsed_ci(
    input: &str,
    keyword: &str,
    replacement: &str,
) -> (String, bool) {
    let mut out = String::with_capacity(input.len());
    let mut changed = false;
    let mut idx = 0usize;
    while idx < input.len() {
        if let Some(end_idx) = match_whitespace_collapsed_ci_at(input, idx, keyword) {
            out.push_str(replacement);
            changed = true;
            idx = end_idx;
        } else {
            let ch = input[idx..].chars().next().unwrap_or_default();
            out.push(ch);
            idx += ch.len_utf8();
        }
    }
    (out, changed)
}

fn match_whitespace_collapsed_ci_at(input: &str, start: usize, keyword: &str) -> Option<usize> {
    let mut pos = start;
    for (kw_idx, kw_ch) in keyword.chars().enumerate() {
        if kw_idx > 0 {
            while let Some(next_ch) = input[pos..].chars().next() {
                if next_ch.is_ascii_whitespace() {
                    pos += next_ch.len_utf8();
                } else {
                    break;
                }
            }
        }
        let ch = input[pos..].chars().next()?;
        if !ch.is_ascii() || !ch.eq_ignore_ascii_case(&kw_ch) {
            return None;
        }
        pos += ch.len_utf8();
    }
    Some(pos)
}

fn verify_body_invariants(body: &str) -> Result<(), SanitizeError> {
    if body.contains('<') || body.contains('>') {
        return Err(SanitizeError::InvariantFailed("literal_angle_bracket"));
    }
    if body.contains("<<<") || body.contains(">>>") {
        return Err(SanitizeError::InvariantFailed("literal_triple_angle"));
    }
    for (keyword, _) in MARKER_REPLACEMENTS {
        let mut idx = 0usize;
        while idx < body.len() {
            if match_whitespace_collapsed_ci_at(body, idx, keyword).is_some() {
                return Err(SanitizeError::InvariantFailed("unneutralized_marker"));
            }
            idx += body[idx..].chars().next().unwrap_or_default().len_utf8();
        }
    }
    Ok(())
}

fn verify_wrapped_roundtrip(
    wrapped: &str,
    expected_nonce: &str,
    expected_origin: &str,
    expected_body: &str,
) -> Result<(), SanitizeError> {
    let rest = wrapped
        .strip_prefix("<<<AF_UNTRUSTED_WEB ")
        .ok_or(SanitizeError::InvariantFailed("missing_open_fence"))?;
    let header_end = rest
        .find(">>>")
        .ok_or(SanitizeError::InvariantFailed("missing_header_close"))?;
    let header = &rest[..header_end];
    let parsed_nonce = header
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix("nonce="))
        .unwrap_or("");
    let parsed_origin = header
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix("origin="))
        .unwrap_or("");
    if parsed_nonce != expected_nonce || parsed_origin != expected_origin {
        return Err(SanitizeError::InvariantFailed("header_mismatch"));
    }
    let after_header = &rest[header_end + 3..];
    let end_tag = format!("<<<END_AF_UNTRUSTED_WEB nonce={expected_nonce}>>>");
    let end_idx = after_header
        .find(&end_tag)
        .ok_or(SanitizeError::InvariantFailed("missing_close_fence"))?;
    if !after_header[end_idx + end_tag.len()..].trim().is_empty() {
        return Err(SanitizeError::InvariantFailed("unexpected_trailing_data"));
    }
    if after_header[..end_idx] != format!("\n{expected_body}\n") {
        return Err(SanitizeError::InvariantFailed("body_mismatch"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_body_invariants_rejects_raw_angles_and_markers() {
        assert!(verify_body_invariants("<tag>").is_err());
        assert!(verify_body_invariants("a f _ u n t r u s t e d _ w e b").is_err());
        assert!(verify_body_invariants("safe &lt;tag&gt; text").is_ok());
    }
}
