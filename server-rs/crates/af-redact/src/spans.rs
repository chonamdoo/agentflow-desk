use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde_json::Value;

use crate::{
    MAX_PERSISTENCE_INSPECT_BYTES, MAX_PERSISTENCE_JSON_DEPTH, MAX_REDACT_DEPTH, RedactedText,
    SecretVerdict, ascii_contains_ignore_case, contains_assignment_hint,
    contains_lone_surrogate_escape, find_authority_start_monotonic, find_prefixed_json_start,
    has_decoded_assignment, is_authority_terminator, is_exact_redacted_marker,
    is_pct_url_token_boundary, is_plain_query_boundary, is_remote_image_segment,
    is_remote_image_token_boundary, is_sensitive_header_name, is_sensitive_query_param,
    is_url_scheme_delimiter, looks_like_json_root_start, marker_len_at, percent_decode_bytes,
    percent_decode_preserving_plus, redact_non_sensitive_value, redact_percent_encoded_url_token,
    redact_remote_image_token_with_style, redact_subsegment, redacted_marker,
    scan_plain_quoted_key, scan_plain_structured_value_end, scan_plain_value_end,
    scan_query_end_preserving_markers, strip_whatwg_ascii_ws, strip_whatwg_ascii_ws_with_offsets,
    trim_json_both, trim_json_prefix,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerStyle {
    Static,
    Sha256,
}

impl MarkerStyle {
    pub fn format(self, raw: &str) -> String {
        match self {
            Self::Static => "[REDACTED]".to_string(),
            Self::Sha256 => redacted_marker(raw),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    PemBlock,
    NetrcCredential,
    ApiKeyPrefix,
    Jwt,
    EncodedJsonBlob,
    BearerToken,
    SensitiveKeyValue,
    UrlUserinfo,
    QuerySecret,
    RemoteImagePath,
    DebugEndpoint,
}

impl SecretKind {
    pub fn reason(self) -> &'static str {
        match self {
            Self::PemBlock => "private_key_material",
            Self::NetrcCredential => "netrc_credential",
            Self::ApiKeyPrefix => "api_token_prefix",
            Self::Jwt => "jwt_token",
            Self::EncodedJsonBlob => "encoded_json_blob",
            Self::BearerToken => "bearer_token",
            Self::SensitiveKeyValue => "sensitive_key_value",
            Self::UrlUserinfo => "url_userinfo",
            Self::QuerySecret => "sensitive_query_param",
            Self::RemoteImagePath => "remote_image_grant",
            Self::DebugEndpoint => "debug_endpoint",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretSpan {
    pub start: usize,
    pub end: usize,
    pub kind: SecretKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanScan {
    pub spans: Vec<SecretSpan>,
    pub fail_closed: bool,
}

pub(crate) fn is_zero_width_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
    )
}

pub(crate) fn is_secret_whitespace(ch: char) -> bool {
    ch.is_whitespace() || is_zero_width_char(ch)
}

fn is_line_break_char(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn is_horizontal_secret_ws(ch: char) -> bool {
    is_secret_whitespace(ch) && !is_line_break_char(ch)
}

pub(crate) fn strip_zero_width_chars(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_zero_width_char) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.chars().filter(|&c| !is_zero_width_char(c)).collect())
}

pub(crate) fn fold_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if is_line_break_char(ch) {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
            prev_space = false;
        } else if is_secret_whitespace(ch) {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

pub(crate) fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_prefix_run_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

fn is_jwt_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

pub(crate) fn is_token_boundary_before(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || !is_token_char(bytes[idx - 1])
}

fn count_following_bytes(bytes: &[u8], start: usize, pred: fn(u8) -> bool) -> usize {
    let mut count = 0usize;
    while start + count < bytes.len() && pred(bytes[start + count]) {
        count += 1;
    }
    count
}

fn prefix_run_len(bytes: &[u8], start: usize) -> usize {
    let mut len = count_following_bytes(bytes, start, is_prefix_run_byte);
    while len > 0 && bytes[start + len - 1] == b'.' {
        len -= 1;
    }
    len
}

fn is_token_count_or_budget_key(lower: &str) -> bool {
    matches!(
        lower,
        "input_tokens"
            | "inputtokens"
            | "output_tokens"
            | "outputtokens"
            | "cache_read_tokens"
            | "cachereadtokens"
            | "cache_write_tokens"
            | "cachewritetokens"
            | "reasoning_tokens"
            | "reasoningtokens"
            | "total_tokens"
            | "totaltokens"
            | "max_tokens"
            | "maxtokens"
            | "token_budget"
            | "tokenbudget"
            | "token_cap"
            | "tokencap"
            | "memory_token_cap"
            | "memorytokencap"
            | "token_count"
            | "tokencount"
            | "tokenizer"
            | "estimated_tokens"
            | "estimatedtokens"
            | "tokens_used"
            | "tokensused"
    )
}

pub(crate) fn is_debug_endpoint_key(key: &str) -> bool {
    let stripped = strip_zero_width_chars(key);
    let norm = stripped.trim().to_ascii_lowercase().replace('-', "_");
    matches!(
        norm.as_str(),
        "websocketdebuggerurl" | "websocket_debugger_url"
    )
}

pub fn is_sensitive_key(key: &str) -> bool {
    let stripped = strip_zero_width_chars(key);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if is_sensitive_header_name(&lower) {
        return true;
    }
    let norm = lower.replace('-', "_");
    if is_token_count_or_budget_key(&norm) {
        return false;
    }
    if lower.starts_with("has_") || lower.starts_with("is_") || lower.ends_with("_enabled") {
        return false;
    }
    if matches!(
        norm.as_str(),
        "key"
            | "apikey"
            | "api_key"
            | "accesskey"
            | "access_key"
            | "privatekey"
            | "private_key"
            | "secretkey"
            | "secret_key"
            | "signingkey"
            | "signing_key"
            | "authkey"
            | "auth_key"
            | "clientkey"
            | "client_key"
            | "masterkey"
            | "master_key"
            | "sessionkey"
            | "session_key"
            | "encryptionkey"
            | "encryption_key"
            | "sshkey"
            | "ssh_key"
            | "tlskey"
            | "tls_key"
            | "webhookkey"
            | "webhook_key"
            | "licensekey"
            | "license_key"
            | "authcode"
            | "auth_code"
            | "devicecode"
            | "device_code"
            | "passcode"
            | "verifycode"
            | "verify_code"
            | "vault_ref"
            | "vaultref"
            | "vault_key"
            | "vaultkey"
            | "afdesk_vault_key"
            | "passphrase"
            | "credential"
            | "credentials"
            | "pwd"
            | "oldpwd"
            | "bearer"
            | "websocketdebuggerurl"
            | "websocket_debugger_url"
    ) {
        return true;
    }
    norm.contains("token")
        || norm.contains("secret")
        || norm.contains("password")
        || norm.contains("passwd")
        || norm.contains("private_key")
        || norm.contains("privatekey")
        || norm.contains("authorization")
        || norm.contains("cookie")
        || norm.contains("credential")
        || norm.contains("ticket")
        || norm.ends_with("_api_key")
        || norm.ends_with("apikey")
        || norm.ends_with("_access_key")
        || norm.ends_with("_secret_key")
        || norm.ends_with("_signing_key")
        || norm.ends_with("_auth_key")
        || norm.ends_with("_vault_key")
        || norm.ends_with("vaultkey")
        || norm.ends_with("_pwd")
        || norm.ends_with("_bearer")
}

pub(crate) fn is_numeric_token_count_key_value(key: &str, value: &str) -> bool {
    let clean_key = key.trim().trim_start_matches('-');
    let stripped = strip_zero_width_chars(clean_key);
    let norm = stripped.trim().to_ascii_lowercase().replace('-', "_");
    let trimmed_val = value.trim();
    norm.ends_with("_tokens")
        && !trimmed_val.is_empty()
        && trimmed_val.bytes().all(|b| b.is_ascii_digit())
}

pub fn is_sensitive_key_value(key: &str, value: &str) -> bool {
    let trimmed_key = key.trim();
    if matches!(trimmed_key, "PWD" | "OLDPWD") && value.starts_with('/') {
        return false;
    }
    let clean_key = trimmed_key.trim_start_matches('-');
    if is_numeric_token_count_key_value(clean_key, value) {
        return false;
    }
    is_sensitive_key(clean_key)
}

fn is_password_before_prose(key: &str, first_word: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["password", "passwd", "pwd", "passphrase", "passcode"]
        .iter()
        .any(|name| key.ends_with(name))
        && first_word.bytes().any(|b| b.is_ascii_alphabetic())
        && first_word.bytes().any(|b| b.is_ascii_digit())
}

fn is_valid_pem_label(label: &str) -> bool {
    !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_'))
        && label.to_ascii_uppercase().contains("PRIVATE KEY")
}

fn find_pem_header_end(text: &str, label_start: usize) -> Option<usize> {
    let limit = text.floor_char_boundary(label_start + 128);
    let window = &text[label_start..limit];
    let line_len = window.find(['\r', '\n']).unwrap_or(window.len());
    let line = &window[..line_len];
    let dash_pos = line.find("-----")?;
    let label = &line[..dash_pos];
    if !is_valid_pem_label(label) {
        return None;
    }
    Some(label_start + dash_pos + 5)
}

fn scan_pem_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    if !text.contains("-----BEGIN ") {
        return;
    }
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find("-----BEGIN ") {
        let start = pos + rel;
        let Some(header_end) = find_pem_header_end(text, start + 11) else {
            pos = start + 11;
            continue;
        };
        let mut search = header_end;
        let mut closed_end = None;
        while let Some(end_rel) = text[search..].find("-----END ") {
            let end_start = search + end_rel;
            if let Some(footer_end) = find_pem_header_end(text, end_start + 9) {
                closed_end = Some(footer_end);
                break;
            }
            search = end_start + 9;
        }
        if let Some(end) = closed_end {
            spans.push(SecretSpan {
                start,
                end,
                kind: SecretKind::PemBlock,
            });
            pos = end;
        } else {
            spans.push(SecretSpan {
                start,
                end: text.len(),
                kind: SecretKind::PemBlock,
            });
            return;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NetrcState {
    Idle,
    ExpectMachineHost,
    InEntry,
    ExpectSecret,
    ExpectMacdefName,
}

fn skip_macdef_body(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    if i >= bytes.len() {
        return bytes.len();
    }
    i += 1;
    while i < bytes.len() {
        let line_start = i;
        while i < bytes.len() && bytes[i] != b'\n' {
            i += 1;
        }
        let line = &text[line_start..i];
        let next = if i < bytes.len() { i + 1 } else { i };
        if line.trim_end_matches('\r').is_empty() {
            return next;
        }
        i = next;
    }
    bytes.len()
}

fn scan_netrc_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    if !text.contains("machine") && !text.contains("default") {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut at_line_start = true;
    let mut state = NetrcState::Idle;

    while i < bytes.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            if is_line_break_char(ch) {
                at_line_start = true;
            }
            i += ch.len_utf8();
            continue;
        }
        if at_line_start && ch == '#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let was_at_line_start = at_line_start;
        at_line_start = false;

        let (tok_start, tok_end, is_marker) = if let Some(mlen) = marker_len_at(text, i) {
            (i, i + mlen, true)
        } else {
            let start = i;
            let mut end = i;
            while end < bytes.len() {
                let Some(c) = text[end..].chars().next() else {
                    break;
                };
                if c.is_whitespace() {
                    break;
                }
                end += c.len_utf8();
            }
            (start, end, false)
        };
        i = tok_end;
        let tok = &text[tok_start..tok_end];

        match state {
            NetrcState::Idle => {
                if was_at_line_start {
                    match tok {
                        "machine" => state = NetrcState::ExpectMachineHost,
                        "default" => state = NetrcState::InEntry,
                        _ => {}
                    }
                }
            }
            NetrcState::ExpectMachineHost => {
                state = NetrcState::InEntry;
            }
            NetrcState::InEntry => match tok {
                "machine" => state = NetrcState::ExpectMachineHost,
                "default" => state = NetrcState::InEntry,
                "login" | "password" | "account" => state = NetrcState::ExpectSecret,
                "macdef" => state = NetrcState::ExpectMacdefName,
                _ => state = NetrcState::Idle,
            },
            NetrcState::ExpectSecret => {
                if !is_marker && tok_start < tok_end {
                    spans.push(SecretSpan {
                        start: tok_start,
                        end: tok_end,
                        kind: SecretKind::NetrcCredential,
                    });
                }
                state = NetrcState::InEntry;
            }
            NetrcState::ExpectMacdefName => {
                i = skip_macdef_body(text, i);
                at_line_start = true;
                state = NetrcState::InEntry;
            }
        }
    }
}

fn is_base64_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')
}

fn is_doppler_slug_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
}

pub(crate) fn sentry_org_token_len(bytes: &[u8], start: usize) -> Option<usize> {
    let prefix = b"sntrys_";
    if !bytes.get(start..)?.starts_with(prefix) {
        return None;
    }
    let payload_start = start + prefix.len();
    let payload_len =
        count_following_bytes(bytes, payload_start, |b| is_base64_byte(b) || b == b'=');
    if payload_len == 0 {
        return None;
    }
    let sep = payload_start + payload_len;
    if bytes.get(sep) != Some(&b'_') {
        return None;
    }
    let secret_start = sep + 1;
    let secret_len = count_following_bytes(bytes, secret_start, |b| is_base64_byte(b) || b == b'=');
    if secret_len < 43 {
        return None;
    }
    Some(secret_start + secret_len - start)
}

pub(crate) fn doppler_token_len(bytes: &[u8], start: usize) -> Option<usize> {
    let rest = bytes.get(start..)?;
    let (after_prefix, allow_slug) = if rest.starts_with(b"dp.pt.") || rest.starts_with(b"dp.ct.") {
        (start + 6, false)
    } else if rest.starts_with(b"dp.st.") {
        (start + 6, true)
    } else {
        return None;
    };
    let mut body_start = after_prefix;
    if allow_slug {
        let slug_len = count_following_bytes(bytes, body_start, is_doppler_slug_byte);
        if (2..=35).contains(&slug_len) && bytes.get(body_start + slug_len) == Some(&b'.') {
            body_start += slug_len + 1;
        }
    }
    let body_len = count_following_bytes(bytes, body_start, |b| b.is_ascii_alphanumeric());
    if body_len < 40 {
        return None;
    }
    let end = body_start + body_len;
    if bytes.get(end).is_some_and(|b| is_token_char(*b)) {
        return None;
    }
    Some(end - start)
}

fn scan_prefix_and_jwt_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut xai_failed_end = 0usize;
    let mut pypi_failed_end = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let b = bytes[i];
        if matches!(b, b'c' | b'C')
            && bytes.len() - i >= 14
            && bytes[i..i + 14].eq_ignore_ascii_case(b"codeden_token_")
        {
            let run = prefix_run_len(bytes, i);
            spans.push(SecretSpan {
                start: i,
                end: i + run,
                kind: SecretKind::ApiKeyPrefix,
            });
            i += run;
            continue;
        }
        if !is_token_boundary_before(bytes, i) {
            i += 1;
            continue;
        }
        let rest = &bytes[i..];
        match b {
            b'c' => {
                if rest.starts_with(b"cds_") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 4 + 8 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                }
            }
            b's' => {
                if rest.starts_with(b"sk-ant-")
                    || rest.starts_with(b"sk-proj-")
                    || rest.starts_with(b"sk-live-")
                    || rest.starts_with(b"sk-test-")
                    || rest.starts_with(b"sk_live_")
                    || rest.starts_with(b"sk_test_")
                {
                    let run = prefix_run_len(bytes, i);
                    if run >= 3 + 12 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                } else if rest.starts_with(b"sk-") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 3 + 16 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                } else if rest.starts_with(b"sb_secret_") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 10 + 16 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                } else if let Some(len) = sentry_org_token_len(bytes, i) {
                    spans.push(SecretSpan {
                        start: i,
                        end: i + len,
                        kind: SecretKind::ApiKeyPrefix,
                    });
                    i += len;
                    continue;
                }
            }
            b'd' => {
                if let Some(len) = doppler_token_len(bytes, i) {
                    spans.push(SecretSpan {
                        start: i,
                        end: i + len,
                        kind: SecretKind::ApiKeyPrefix,
                    });
                    i += len;
                    continue;
                }
            }
            b'l' => {
                if rest.starts_with(b"lin_api_") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 8 + 16 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                }
            }
            b'o' => {
                if rest.starts_with(b"ops_eyJ") {
                    let mut run =
                        count_following_bytes(bytes, i, |c| is_prefix_run_byte(c) || c == b'=');
                    while run > 0 && bytes[i + run - 1] == b'.' {
                        run -= 1;
                    }
                    if run >= 7 + 13 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                }
            }
            b't' => {
                let mut matched = false;
                for prefix in [
                    b"tskey-auth-".as_slice(),
                    b"tskey-api-".as_slice(),
                    b"tskey-client-".as_slice(),
                    b"tskey-scim-".as_slice(),
                    b"tskey-webhook-".as_slice(),
                ] {
                    if rest.starts_with(prefix) {
                        let run = prefix_run_len(bytes, i);
                        if run >= prefix.len() + 10 {
                            spans.push(SecretSpan {
                                start: i,
                                end: i + run,
                                kind: SecretKind::ApiKeyPrefix,
                            });
                            i += run;
                            matched = true;
                            break;
                        }
                    }
                }
                if matched {
                    continue;
                }
            }
            b'y' => {
                if rest.starts_with(b"ya29.") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 5 + 16 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                }
            }
            b'g' => {
                let mut matched = false;
                for prefix in [
                    b"ghp_".as_slice(),
                    b"gho_".as_slice(),
                    b"ghu_".as_slice(),
                    b"ghs_".as_slice(),
                    b"ghr_".as_slice(),
                ] {
                    if rest.starts_with(prefix)
                        && count_following_bytes(bytes, i + prefix.len(), |c| {
                            c.is_ascii_alphanumeric() || c == b'_'
                        }) >= 16
                    {
                        let run = prefix_run_len(bytes, i);
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        matched = true;
                        break;
                    }
                }
                if matched {
                    continue;
                }
                if rest.starts_with(b"github_pat_")
                    && count_following_bytes(bytes, i + 11, |c| {
                        c.is_ascii_alphanumeric() || c == b'_'
                    }) >= 16
                {
                    let run = prefix_run_len(bytes, i);
                    spans.push(SecretSpan {
                        start: i,
                        end: i + run,
                        kind: SecretKind::ApiKeyPrefix,
                    });
                    i += run;
                    continue;
                }
                if rest.starts_with(b"glpat-")
                    && count_following_bytes(bytes, i + 6, is_token_char) >= 16
                {
                    let run = prefix_run_len(bytes, i);
                    spans.push(SecretSpan {
                        start: i,
                        end: i + run,
                        kind: SecretKind::ApiKeyPrefix,
                    });
                    i += run;
                    continue;
                }
            }
            b'x' => {
                let mut matched = false;
                for prefix in [
                    b"xoxe.xoxb-".as_slice(),
                    b"xoxe.xoxp-".as_slice(),
                    b"xoxe.xoxa-".as_slice(),
                    b"xoxe.xoxr-".as_slice(),
                    b"xoxe.xoxe-".as_slice(),
                    b"xoxe.xapp-".as_slice(),
                ] {
                    if rest.starts_with(prefix) {
                        let run = prefix_run_len(bytes, i);
                        if run >= prefix.len() + 10 {
                            spans.push(SecretSpan {
                                start: i,
                                end: i + run,
                                kind: SecretKind::ApiKeyPrefix,
                            });
                            i += run;
                            matched = true;
                            break;
                        }
                    }
                }
                if matched {
                    continue;
                }
                for prefix in [
                    b"xoxb-".as_slice(),
                    b"xoxp-".as_slice(),
                    b"xoxa-".as_slice(),
                    b"xoxr-".as_slice(),
                    b"xoxe-".as_slice(),
                    b"xapp-".as_slice(),
                ] {
                    if rest.starts_with(prefix) {
                        let run = prefix_run_len(bytes, i);
                        if run >= prefix.len() + 10 {
                            spans.push(SecretSpan {
                                start: i,
                                end: i + run,
                                kind: SecretKind::ApiKeyPrefix,
                            });
                            i += run;
                            matched = true;
                            break;
                        }
                    }
                }
                if matched {
                    continue;
                }
                if i >= xai_failed_end && rest.starts_with(b"xai-") {
                    let run = prefix_run_len(bytes, i);
                    let tail = &bytes[i + 4..i + run];
                    if run >= 4 + 16
                        && tail
                            .iter()
                            .any(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
                    {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                    xai_failed_end = i + run;
                }
            }
            b'A' => {
                if (rest.starts_with(b"AKIA") || rest.starts_with(b"ASIA"))
                    && rest.len() >= 20
                    && rest[4..20]
                        .iter()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                    && !rest.get(20).is_some_and(|&c| is_token_char(c))
                {
                    spans.push(SecretSpan {
                        start: i,
                        end: i + 20,
                        kind: SecretKind::ApiKeyPrefix,
                    });
                    i += 20;
                    continue;
                }
                if rest.starts_with(b"AIza") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 12 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                }
            }
            b'n' => {
                if rest.starts_with(b"npm_") {
                    let alnum = count_following_bytes(bytes, i + 4, |c| c.is_ascii_alphanumeric());
                    let tail = &bytes[i + 4..i + 4 + alnum];
                    let next_is_underscore = bytes.get(i + 4 + alnum) == Some(&b'_');
                    if !next_is_underscore
                        && 4 + alnum >= 12
                        && tail
                            .iter()
                            .any(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
                    {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + 4 + alnum,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += 4 + alnum;
                        continue;
                    }
                }
                if rest.starts_with(b"ntn_") {
                    let run = prefix_run_len(bytes, i);
                    if run >= 4 + 16 {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                }
            }
            b'p' => {
                if i >= pypi_failed_end && rest.starts_with(b"pypi-") {
                    let run = prefix_run_len(bytes, i);
                    let tail = &bytes[i + 5..i + run];
                    if run >= 12
                        && tail
                            .iter()
                            .any(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
                    {
                        spans.push(SecretSpan {
                            start: i,
                            end: i + run,
                            kind: SecretKind::ApiKeyPrefix,
                        });
                        i += run;
                        continue;
                    }
                    pypi_failed_end = i + run;
                }
            }
            b'e' if rest.starts_with(b"eyJ") => {
                let p1 = count_following_bytes(bytes, i, is_jwt_char);
                if p1 >= 10 && bytes.get(i + p1) == Some(&b'.') {
                    let s2 = i + p1 + 1;
                    if bytes[s2..].starts_with(b"eyJ") {
                        let p2 = count_following_bytes(bytes, s2, is_jwt_char);
                        if p2 >= 10 && bytes.get(s2 + p2) == Some(&b'.') {
                            let s3 = s2 + p2 + 1;
                            let p3 = count_following_bytes(bytes, s3, is_jwt_char);
                            if p3 >= 10 {
                                spans.push(SecretSpan {
                                    start: i,
                                    end: s3 + p3,
                                    kind: SecretKind::Jwt,
                                });
                                i = s3 + p3;
                                continue;
                            }
                        }
                    }
                }
                let mut run =
                    count_following_bytes(bytes, i, |c| is_jwt_char(c) || matches!(c, b'.' | b'='));
                while run > 0 && bytes[i + run - 1] == b'.' {
                    run -= 1;
                }
                if run >= 20 {
                    spans.push(SecretSpan {
                        start: i,
                        end: i + run,
                        kind: SecretKind::EncodedJsonBlob,
                    });
                    i += run;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn scan_bearer_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        if matches!(bytes[i], b'b' | b'B')
            && bytes.len() - i > 6
            && is_token_boundary_before(bytes, i)
            && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
        {
            let mut k = i + 6;
            while k < bytes.len() {
                let Some(ch) = text[k..].chars().next() else {
                    break;
                };
                if is_secret_whitespace(ch) {
                    k += ch.len_utf8();
                } else {
                    break;
                }
            }
            if k > i + 6 && k < bytes.len() {
                if let Some(mlen) = marker_len_at(text, k) {
                    i = k + mlen;
                    continue;
                }
                let mut end = k;
                while end < bytes.len() {
                    let Some(ch) = text[end..].chars().next() else {
                        break;
                    };
                    if ch.is_whitespace()
                        || ch.is_control()
                        || matches!(
                            ch,
                            '"' | '\'' | '\\' | ',' | ';' | ')' | ']' | '}' | '<' | '>' | '`'
                        )
                    {
                        break;
                    }
                    end += ch.len_utf8();
                }
                if text[k..end]
                    .chars()
                    .filter(|&c| !is_zero_width_char(c))
                    .count()
                    >= 8
                {
                    spans.push(SecretSpan {
                        start: k,
                        end,
                        kind: SecretKind::BearerToken,
                    });
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn scan_debug_endpoint_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    if !ascii_contains_ignore_case(text, "/devtools/") {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let scheme_len = if bytes.len() - i >= 6 && bytes[i..i + 6].eq_ignore_ascii_case(b"wss://")
        {
            Some(6)
        } else if bytes.len() - i >= 5 && bytes[i..i + 5].eq_ignore_ascii_case(b"ws://") {
            Some(5)
        } else {
            None
        };
        let valid_before = i == 0
            || text[..text.floor_char_boundary(i)]
                .chars()
                .next_back()
                .is_none_or(is_url_scheme_delimiter);
        if let Some(slen) = scheme_len
            && valid_before
        {
            let mut url_end = i + slen;
            let mut in_ipv6_host = bytes.get(url_end) == Some(&b'[');
            while url_end < bytes.len() {
                if let Some(mlen) = marker_len_at(text, url_end) {
                    url_end += mlen;
                    continue;
                }
                let Some(ch) = text[url_end..].chars().next() else {
                    break;
                };
                if in_ipv6_host && ch == ']' {
                    in_ipv6_host = false;
                    url_end += 1;
                    continue;
                }
                if ch == '/' {
                    in_ipv6_host = false;
                }
                if ch.is_whitespace()
                    || ch.is_control()
                    || matches!(
                        ch,
                        '"' | '\'' | ',' | ';' | ')' | ']' | '}' | '<' | '>' | '`' | '\\'
                    )
                {
                    break;
                }
                url_end += ch.len_utf8();
            }
            let after_scheme = &text[i + slen..url_end];
            if let Some(path_rel) = after_scheme.find('/') {
                let path_start = i + slen + path_rel;
                let path_end = text[path_start..url_end]
                    .find(['?', '#'])
                    .map_or(url_end, |q| path_start + q);
                let path = &text[path_start..path_end];
                let path_lower = path.to_ascii_lowercase();
                for needle in ["/devtools/browser/", "/devtools/page/", "/devtools/worker/"] {
                    if let Some(rel) = path_lower.find(needle) {
                        let id_start = path_start + rel + needle.len();
                        if id_start < path_end && marker_len_at(text, id_start).is_none() {
                            let id_end = text[id_start..path_end]
                                .find('/')
                                .map_or(path_end, |s| id_start + s);
                            if id_end > id_start {
                                spans.push(SecretSpan {
                                    start: id_start,
                                    end: id_end,
                                    kind: SecretKind::DebugEndpoint,
                                });
                            }
                        }
                        break;
                    }
                }
            }
            i = url_end;
            continue;
        }
        i += 1;
    }
}

fn is_non_secret_literal(val: &str) -> bool {
    val.is_empty()
        || val == "[REDACTED]"
        || is_exact_redacted_marker(val)
        || val.eq_ignore_ascii_case("null")
        || val.eq_ignore_ascii_case("none")
}

fn scan_quoted_kv_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    if !text.contains('"') || !text.contains(':') {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let is_escaped_quote = bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'"');
        let is_plain_quote = bytes[i] == b'"';
        if (is_escaped_quote || is_plain_quote)
            && let Some((after_key, key_decoded)) = scan_plain_quoted_key(text, i, is_escaped_quote)
        {
            let mut colon = after_key;
            while colon < bytes.len() && bytes[colon].is_ascii_whitespace() {
                colon += 1;
            }
            if bytes.get(colon) == Some(&b':') && is_sensitive_key(&key_decoded) {
                let mut val_start = colon + 1;
                while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
                    val_start += 1;
                }
                let val_end = scan_plain_value_end(text, val_start, is_escaped_quote);
                if val_end > val_start {
                    let raw_slice = &text[val_start..val_end];
                    let (inner_start, inner_end, is_quoted) = if raw_slice.starts_with("\\\"")
                        && raw_slice.ends_with("\\\"")
                        && raw_slice.len() >= 4
                    {
                        (val_start + 2, val_end - 2, true)
                    } else if raw_slice.starts_with('"')
                        && raw_slice.ends_with('"')
                        && raw_slice.len() >= 2
                    {
                        (val_start + 1, val_end - 1, true)
                    } else {
                        (val_start, val_end, false)
                    };
                    let val_text = text[inner_start..inner_end].trim();
                    let skip_bool = !is_quoted
                        && (val_text.eq_ignore_ascii_case("true")
                            || val_text.eq_ignore_ascii_case("false"));
                    if !skip_bool
                        && !is_non_secret_literal(val_text)
                        && is_sensitive_key_value(&key_decoded, val_text)
                    {
                        let kind = if is_debug_endpoint_key(&key_decoded) {
                            SecretKind::DebugEndpoint
                        } else {
                            SecretKind::SensitiveKeyValue
                        };
                        spans.push(SecretSpan {
                            start: inner_start,
                            end: inner_end,
                            kind,
                        });
                    }
                    i = val_end;
                    continue;
                }
            }
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
}

fn is_closing_quote_delimiter(text: &str, after: usize) -> bool {
    text[after..].chars().next().is_none_or(|ch| {
        ch.is_whitespace()
            || ch.is_control()
            || matches!(
                ch,
                ',' | ';' | '&' | '|' | ')' | ']' | '}' | '>' | '<' | '`'
            )
    })
}

fn is_empty_flag_closing_quote(text: &str, pos: usize, outer: OuterQuoteContext) -> bool {
    let end = outer.closing_run_end(text.as_bytes(), pos);
    end > pos && is_closing_quote_delimiter(text, end)
}

fn scan_unquoted_eq_kv_spans(
    text: &str,
    empty_eq_val_starts: &HashSet<usize>,
    spans: &mut Vec<SecretSpan>,
) {
    if !text.contains('=') {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        if bytes[i] == b'=' {
            let mut k_end = i;
            while let Some(ch) = text[..k_end].chars().next_back() {
                if is_horizontal_secret_ws(ch) {
                    k_end -= ch.len_utf8();
                } else {
                    break;
                }
            }
            let mut k_start = k_end;
            while k_start > 0 {
                let b = bytes[k_start - 1];
                if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') {
                    k_start -= 1;
                } else {
                    break;
                }
            }
            if k_start < k_end {
                let raw_key = &text[k_start..k_end];
                let clean_key = raw_key.trim_start_matches('-');
                if is_sensitive_key(clean_key) {
                    let mut v_start = i + 1;
                    while let Some(ch) = text[v_start..].chars().next() {
                        if is_horizontal_secret_ws(ch) {
                            v_start += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if v_start < bytes.len() {
                        let first = bytes[v_start];
                        let is_escaped_quote =
                            first == b'\\' && bytes.get(v_start + 1) == Some(&b'"');
                        if empty_eq_val_starts.contains(&v_start) {
                            i += 1;
                            continue;
                        }
                        let (inner_start, inner_end) = if is_escaped_quote
                            || matches!(first, b'"' | b'\'')
                        {
                            let q_byte = if is_escaped_quote { b'"' } else { first };
                            let inner_s = if is_escaped_quote {
                                v_start + 2
                            } else {
                                v_start + 1
                            };
                            let is_single = !is_escaped_quote && first == b'\'';
                            let mut q = inner_s;
                            let mut closed = None;
                            while q < bytes.len() && !matches!(bytes[q], b'\r' | b'\n') {
                                if is_escaped_quote
                                    && bytes[q] == b'\\'
                                    && bytes.get(q + 1) == Some(&q_byte)
                                {
                                    closed = Some(q);
                                    break;
                                }
                                if !is_single && bytes[q] == b'\\' && q + 1 < bytes.len() {
                                    q = next_escaped_pos(text, q);
                                    continue;
                                }
                                if !is_escaped_quote && bytes[q] == q_byte {
                                    closed = Some(q);
                                    break;
                                }
                                q += 1;
                            }
                            (inner_s, closed.unwrap_or(q))
                        } else if let Some(mlen) = marker_len_at(text, v_start) {
                            i = v_start + mlen;
                            continue;
                        } else {
                            let mut end = v_start;
                            while end < bytes.len() {
                                if bytes[end..].starts_with(b"\\\\") {
                                    end += 2;
                                    continue;
                                }
                                let Some(ch) = text[end..].chars().next() else {
                                    break;
                                };
                                if ch.is_whitespace()
                                    || ch.is_control()
                                    || bytes[end..].starts_with(b"\\\"")
                                    || matches!(
                                        ch,
                                        '&' | ';' | ',' | ')' | ']' | '}' | '>' | '"' | '\'' | '`'
                                    )
                                {
                                    break;
                                }
                                end += ch.len_utf8();
                            }
                            (v_start, end)
                        };
                        let val = &text[inner_start..inner_end];
                        if !is_non_secret_literal(val) && is_sensitive_key_value(raw_key, val) {
                            let kind = if is_debug_endpoint_key(clean_key) {
                                SecretKind::DebugEndpoint
                            } else {
                                SecretKind::SensitiveKeyValue
                            };
                            spans.push(SecretSpan {
                                start: inner_start,
                                end: inner_end,
                                kind,
                            });
                        }
                    }
                }
            }
        }
        i += 1;
    }
}

fn scan_unquoted_colon_kv_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    if !text.contains(':') {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut cached_line_end = 0usize;
    let mut cached_trimmed_end = 0usize;
    let mut cached_next_ws = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        if bytes[i] == b':' {
            let mut k_end = i;
            while let Some(ch) = text[..k_end].chars().next_back() {
                if is_horizontal_secret_ws(ch) {
                    k_end -= ch.len_utf8();
                } else {
                    break;
                }
            }
            let mut k_start = k_end;
            while k_start > 0 {
                let b = bytes[k_start - 1];
                if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') {
                    k_start -= 1;
                } else {
                    break;
                }
            }
            let open_quote = text[..k_start]
                .chars()
                .next_back()
                .filter(|c| matches!(c, '\'' | '"'));
            let escaped_open = open_quote.is_some() && k_start >= 2 && bytes[k_start - 2] == b'\\';
            let valid_before = k_start == 0
                || text[..k_start].chars().next_back().is_some_and(|c| {
                    is_secret_whitespace(c) || matches!(c, ',' | ';' | '{' | '[' | '(' | '\'' | '"')
                });
            if k_start < k_end && valid_before {
                let key = &text[k_start..k_end];
                let is_hdr = is_sensitive_header_name(key);
                let is_other_sens =
                    !is_hdr && !key.eq_ignore_ascii_case("key") && is_sensitive_key(key);
                if is_hdr || is_other_sens {
                    let mut v_start = i + 1;
                    while v_start < bytes.len() {
                        let Some(ch) = text[v_start..].chars().next() else {
                            break;
                        };
                        if is_horizontal_secret_ws(ch) {
                            v_start += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if v_start > cached_line_end {
                        let mut le = v_start;
                        while le < bytes.len() && !matches!(bytes[le], b'\r' | b'\n') {
                            le += 1;
                        }
                        cached_line_end = le;
                        cached_trimmed_end = v_start + text[v_start..le].trim_end().len();
                        cached_next_ws = 0;
                    }
                    let line_end = cached_line_end;
                    let rest_end = cached_trimmed_end.max(v_start);
                    let rest = &text[v_start..rest_end];
                    if cached_next_ws < v_start {
                        cached_next_ws = rest
                            .find(char::is_whitespace)
                            .map_or(rest_end, |rel| v_start + rel);
                    }
                    let rest_has_ws = cached_next_ws < rest_end;
                    if !is_non_secret_literal(rest) {
                        if is_hdr {
                            let span_end = if let Some(q) = open_quote {
                                let q_byte = q as u8;
                                let mut pos = v_start;
                                let mut found_end = None;
                                while pos < line_end {
                                    if escaped_open
                                        && bytes[pos] == b'\\'
                                        && bytes.get(pos + 1) == Some(&q_byte)
                                    {
                                        found_end = Some(pos);
                                        break;
                                    }
                                    if (escaped_open || q != '\'')
                                        && bytes[pos] == b'\\'
                                        && pos + 1 < line_end
                                    {
                                        pos += 2;
                                        continue;
                                    }
                                    if !escaped_open && bytes[pos] == q_byte {
                                        found_end = Some(pos);
                                        break;
                                    }
                                    pos += 1;
                                }
                                let raw_end = found_end.unwrap_or(line_end);
                                v_start + text[v_start..raw_end].trim_end().len()
                            } else if rest.starts_with(['{', '[']) {
                                scan_plain_structured_value_end(text, v_start, false)
                            } else {
                                v_start + rest.len()
                            };
                            let header_val = text[v_start..span_end].trim_end();
                            if !is_non_secret_literal(header_val) {
                                spans.push(SecretSpan {
                                    start: v_start,
                                    end: span_end,
                                    kind: SecretKind::SensitiveKeyValue,
                                });
                            }
                        } else if is_other_sens {
                            let kind = if is_debug_endpoint_key(key) {
                                SecretKind::DebugEndpoint
                            } else {
                                SecretKind::SensitiveKeyValue
                            };
                            if matches!(rest.as_bytes().first(), Some(b'"' | b'\'')) {
                                let quote = rest.as_bytes()[0];
                                let mut q = v_start + 1;
                                let mut closed = None;
                                while q < line_end {
                                    if bytes[q] == b'\\' && q + 1 < line_end {
                                        q += 2;
                                        continue;
                                    }
                                    if bytes[q] == quote {
                                        closed = Some(q);
                                        break;
                                    }
                                    q += 1;
                                }
                                if let Some(q_end) = closed {
                                    let inner = &text[v_start + 1..q_end];
                                    if !is_non_secret_literal(inner)
                                        && is_sensitive_key_value(key, inner)
                                    {
                                        spans.push(SecretSpan {
                                            start: v_start + 1,
                                            end: q_end,
                                            kind,
                                        });
                                    }
                                }
                            } else if rest.starts_with(['{', '['])
                                && marker_len_at(text, v_start).is_none()
                            {
                                let span_end =
                                    scan_plain_structured_value_end(text, v_start, false);
                                spans.push(SecretSpan {
                                    start: v_start,
                                    end: span_end,
                                    kind,
                                });
                            } else if !rest_has_ws {
                                if is_sensitive_key_value(key, rest) {
                                    spans.push(SecretSpan {
                                        start: v_start,
                                        end: v_start + rest.len(),
                                        kind,
                                    });
                                }
                            } else if marker_len_at(text, v_start).is_none() {
                                let mut end = v_start;
                                while end < line_end {
                                    let Some(ch) = text[end..].chars().next() else {
                                        break;
                                    };
                                    if ch.is_whitespace()
                                        || ch.is_control()
                                        || matches!(
                                            ch,
                                            ',' | ';' | ')' | ']' | '}' | '>' | '"' | '\'' | '`'
                                        )
                                    {
                                        break;
                                    }
                                    end += ch.len_utf8();
                                }
                                let tok = &text[v_start..end];
                                if (v_start == i + 1 || is_password_before_prose(key, tok))
                                    && !is_non_secret_literal(tok)
                                    && is_sensitive_key_value(key, tok)
                                {
                                    spans.push(SecretSpan {
                                        start: v_start,
                                        end,
                                        kind,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
}

fn scan_url_userinfo_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    let has_at = text.contains('@') || text.contains("%40");
    let has_scheme_or_slash =
        text.contains(':') || text.contains('/') || text.contains('\\') || text.contains('%');
    if has_at && has_scheme_or_slash {
        let has_ws = text.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n'));
        let (cleaned_owned, offsets_owned);
        let (cleaned, offsets): (&str, Option<&[usize]>) = if has_ws {
            let (c, o) = strip_whatwg_ascii_ws_with_offsets(text);
            cleaned_owned = c;
            offsets_owned = o;
            (&cleaned_owned, Some(&offsets_owned))
        } else {
            (text, None)
        };
        let bytes = cleaned.as_bytes();
        let mut pos = 0usize;
        while pos < bytes.len() {
            if let Some(mlen) = marker_len_at(cleaned, pos) {
                pos += mlen;
                continue;
            }
            if let Some((auth_start, from_bare_slashes)) =
                find_authority_start_monotonic(cleaned, pos)
            {
                if from_bare_slashes
                    && cleaned.as_bytes().get(auth_start) == Some(&b' ')
                    && (pos == 0 || !matches!(bytes[pos - 1], b':' | b'/' | b'\\'))
                {
                    pos = (pos + 2).max(pos + 1);
                    continue;
                }
                let mut k = auth_start;
                let mut last_at: Option<usize> = None;
                while k < bytes.len() {
                    if let Some(mlen) = marker_len_at(cleaned, k) {
                        k += mlen;
                        continue;
                    }
                    if bytes[k] == b'@' {
                        last_at = Some(k);
                        k += 1;
                        continue;
                    }
                    if bytes
                        .get(k..k + 3)
                        .is_some_and(|s| s.eq_ignore_ascii_case(b"%40"))
                    {
                        last_at = Some(k);
                        k += 3;
                        continue;
                    }
                    let Some(ch) = cleaned[k..].chars().next() else {
                        break;
                    };
                    if is_authority_terminator(ch) {
                        break;
                    }
                    k += ch.len_utf8();
                }
                if let Some(at_pos) = last_at
                    && at_pos > auth_start
                {
                    let userinfo = &cleaned[auth_start..at_pos];
                    let (orig_start, orig_at) = match offsets {
                        Some(map) => (map[auth_start], map[at_pos]),
                        None => (auth_start, at_pos),
                    };
                    let orig_userinfo = &text[orig_start..orig_at];
                    let skip_multiline_prose =
                        orig_userinfo.contains(['\n', '\r']) && orig_userinfo.contains(' ');
                    if !skip_multiline_prose
                        && userinfo != "[REDACTED]"
                        && !is_exact_redacted_marker(userinfo)
                    {
                        spans.push(SecretSpan {
                            start: orig_start,
                            end: orig_at,
                            kind: SecretKind::UrlUserinfo,
                        });
                    }
                }
                pos = k.max(pos + 1);
                continue;
            }
            let Some(ch) = cleaned[pos..].chars().next() else {
                break;
            };
            pos += ch.len_utf8();
        }
    }

    if !text.contains('%') {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_pct_url_token_boundary(ch) {
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() {
            if let Some(mlen) = marker_len_at(text, i) {
                i += mlen;
                continue;
            }
            let Some(cur_ch) = text[i..].chars().next() else {
                break;
            };
            if is_pct_url_token_boundary(cur_ch) {
                break;
            }
            i += cur_ch.len_utf8();
        }
        let tok = &text[start..i];
        if tok.contains('%') && redact_percent_encoded_url_token(tok, MarkerStyle::Sha256, 0) != tok
        {
            spans.push(SecretSpan {
                start,
                end: i,
                kind: SecretKind::UrlUserinfo,
            });
        }
    }
}

fn is_marker_or_quoted_marker(raw_v: &str) -> bool {
    if marker_len_at(raw_v, 0) == Some(raw_v.len()) {
        return true;
    }
    let unquoted = raw_v
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .or_else(|| raw_v.strip_prefix('"').and_then(|s| s.strip_suffix('"')));
    unquoted.is_some_and(|inner| marker_len_at(inner, 0) == Some(inner.len()))
}

fn scan_query_segment_spans(
    text: &str,
    base: usize,
    query: &str,
    spans: &mut Vec<SecretSpan>,
    depth: usize,
) {
    if depth >= MAX_REDACT_DEPTH {
        spans.push(SecretSpan {
            start: base,
            end: base + query.len(),
            kind: SecretKind::QuerySecret,
        });
        return;
    }
    let mut offset = 0usize;
    for pair in query.split('&') {
        let pair_start = base + offset;
        let trailing_backslashes = pair.bytes().rev().take_while(|b| *b == b'\\').count();
        let escapes_next_quote = trailing_backslashes % 2 == 1
            && text.as_bytes().get(pair_start + pair.len()) == Some(&b'"');
        let value_end = pair.len() - usize::from(escapes_next_quote);
        let pair_end = pair_start + value_end;
        if let Some(eq_rel) = pair.find('=') {
            let raw_k = &pair[..eq_rel];
            let raw_v = &pair[eq_rel + 1..value_end];
            let val_start = pair_start + eq_rel + 1;
            let encoded_k = raw_k.contains('%') && has_decoded_assignment(raw_k, true, true);
            let decoded_k = percent_decode_bytes(raw_k, true);
            if encoded_k {
                spans.push(SecretSpan {
                    start: pair_start,
                    end: pair_end,
                    kind: SecretKind::QuerySecret,
                });
            } else if raw_v.is_empty()
                || is_marker_or_quoted_marker(raw_v)
                || is_numeric_token_count_key_value(raw_k, raw_v)
                || (raw_v.starts_with(['\'', '"'])
                    && is_sensitive_key(raw_k.trim_start_matches('-')))
            {
            } else if is_sensitive_query_param(&decoded_k) {
                spans.push(SecretSpan {
                    start: val_start,
                    end: pair_end,
                    kind: SecretKind::QuerySecret,
                });
            } else if redact_non_sensitive_value(
                raw_v,
                is_plain_query_boundary,
                MarkerStyle::Sha256,
                depth,
            ) != raw_v
            {
                if let Some(q_rel) = raw_v.find('?') {
                    let before_q = &raw_v[..q_rel];
                    if redact_non_sensitive_value(
                        before_q,
                        is_plain_query_boundary,
                        MarkerStyle::Sha256,
                        depth + 1,
                    ) != before_q
                    {
                        spans.push(SecretSpan {
                            start: val_start,
                            end: val_start + q_rel,
                            kind: SecretKind::QuerySecret,
                        });
                    }
                    scan_query_segment_spans(
                        text,
                        val_start + q_rel + 1,
                        &raw_v[q_rel + 1..],
                        spans,
                        depth + 1,
                    );
                } else {
                    let before_len = spans.len();
                    scan_delimited_subpair_spans(text, val_start, raw_v, spans, depth + 1);
                    if spans.len() == before_len {
                        spans.push(SecretSpan {
                            start: val_start,
                            end: pair_end,
                            kind: SecretKind::QuerySecret,
                        });
                    }
                }
            }
        } else if redact_subsegment(pair, is_plain_query_boundary, MarkerStyle::Sha256, depth)
            != pair
        {
            spans.push(SecretSpan {
                start: pair_start,
                end: pair_end,
                kind: SecretKind::QuerySecret,
            });
        }
        offset += pair.len() + 1;
    }
}

fn scan_delimited_subpair_spans(
    text: &str,
    base: usize,
    raw_part: &str,
    spans: &mut Vec<SecretSpan>,
    depth: usize,
) {
    if depth >= MAX_REDACT_DEPTH {
        spans.push(SecretSpan {
            start: base,
            end: base + raw_part.len(),
            kind: SecretKind::QuerySecret,
        });
        return;
    }
    let mut start = 0usize;
    for (idx, ch) in raw_part.char_indices() {
        if matches!(ch, ';' | ',') {
            let after = &raw_part[idx + ch.len_utf8()..];
            let next_end = after.find([';', ',']).unwrap_or(after.len());
            if has_decoded_assignment(&after[..next_end], true, false) {
                let seg = &raw_part[start..idx];
                if seg.contains('=') {
                    scan_query_segment_spans(text, base + start, seg, spans, depth + 1);
                } else if redact_subsegment(
                    seg,
                    is_plain_query_boundary,
                    MarkerStyle::Sha256,
                    depth,
                ) != seg
                {
                    spans.push(SecretSpan {
                        start: base + start,
                        end: base + idx,
                        kind: SecretKind::QuerySecret,
                    });
                }
                start = idx + ch.len_utf8();
            }
        }
    }
    let tail = &raw_part[start..];
    if tail.contains('=') {
        scan_query_segment_spans(text, base + start, tail, spans, depth + 1);
    } else if redact_subsegment(tail, is_plain_query_boundary, MarkerStyle::Sha256, depth) != tail {
        spans.push(SecretSpan {
            start: base + start,
            end: base + raw_part.len(),
            kind: SecretKind::QuerySecret,
        });
    }
}

fn scan_bare_query_token_spans(
    text: &str,
    base: usize,
    segment: &str,
    spans: &mut Vec<SecretSpan>,
) {
    if !contains_assignment_hint(segment) {
        return;
    }
    let bytes = segment.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = segment[i..].chars().next().unwrap_or('\0');
        if is_plain_query_boundary(ch) {
            i += ch.len_utf8();
            continue;
        }
        let token_start = i;
        i = scan_query_end_preserving_markers(segment, i, is_plain_query_boundary, false);
        let token = &segment[token_start..i];
        if token.contains('=') {
            scan_query_segment_spans(text, base + token_start, token, spans, 0);
        } else if redact_subsegment(token, is_plain_query_boundary, MarkerStyle::Sha256, 0) != token
        {
            spans.push(SecretSpan {
                start: base + token_start,
                end: base + i,
                kind: SecretKind::QuerySecret,
            });
        }
    }
}

fn scan_query_secret_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    if !contains_assignment_hint(text) {
        return;
    }
    let mut pos = 0usize;
    while pos < text.len() {
        let rest = &text[pos..];
        if let Some(q_idx) = rest.find(['?', '#']) {
            let before = &rest[..q_idx];
            scan_bare_query_token_spans(text, pos, before, spans);
            let after_start = pos + q_idx + 1;
            let after_marker = &text[after_start..];
            let end =
                scan_query_end_preserving_markers(after_marker, 0, is_plain_query_boundary, true);
            let query_part = &after_marker[..end];
            if contains_assignment_hint(query_part) {
                scan_query_segment_spans(text, after_start, query_part, spans, 0);
            }
            pos = after_start + end;
        } else {
            scan_bare_query_token_spans(text, pos, rest, spans);
            break;
        }
    }
}

fn scan_remote_image_spans(text: &str, spans: &mut Vec<SecretSpan>) {
    let quick = strip_whatwg_ascii_ws(text);
    if !quick.contains('%') && !ascii_contains_ignore_case(&quick, "remote-image") {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_remote_image_token_boundary(ch) {
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() {
            if let Some(mlen) = marker_len_at(text, i) {
                i += mlen;
                continue;
            }
            let Some(cur_ch) = text[i..].chars().next() else {
                break;
            };
            if is_remote_image_token_boundary(cur_ch) {
                break;
            }
            i += cur_ch.len_utf8();
        }
        let tok = &text[start..i];
        if redact_remote_image_token_with_style(tok, MarkerStyle::Sha256, 0) != tok {
            let simple = !tok.contains('%')
                && !tok.contains('\\')
                && !tok.contains(['\t', '\r', '\n'])
                && !tok.contains("..")
                && !tok.contains("/./");
            let mut pushed_seg = false;
            if simple {
                let mut seg_offset = 0usize;
                let mut prev_remote = false;
                for seg in tok.split('/') {
                    if prev_remote && !seg.is_empty() && !is_exact_redacted_marker(seg) {
                        spans.push(SecretSpan {
                            start: start + seg_offset,
                            end: start + seg_offset + seg.len(),
                            kind: SecretKind::RemoteImagePath,
                        });
                        pushed_seg = true;
                        prev_remote = is_remote_image_segment(seg);
                    } else if !seg.is_empty() {
                        prev_remote = is_remote_image_segment(seg);
                    }
                    seg_offset += seg.len() + 1;
                }
            }
            if !pushed_seg {
                spans.push(SecretSpan {
                    start,
                    end: i,
                    kind: SecretKind::RemoteImagePath,
                });
            }
        }
    }
}

pub(crate) fn has_encoded_bearer_or_cookie(raw: &str) -> bool {
    if !raw.contains('%') {
        return false;
    }
    let mut cur = Cow::Borrowed(raw);
    for _ in 0..=MAX_REDACT_DEPTH {
        let decoded = percent_decode_preserving_plus(&cur);
        if decoded == cur {
            return false;
        }
        if decoded.to_ascii_lowercase().contains("codeden_token_") {
            return true;
        }
        let mut inner = Vec::new();
        scan_bearer_spans(&decoded, &mut inner);
        if !inner.is_empty() {
            return true;
        }
        if !decoded.contains('%') {
            return false;
        }
        cur = Cow::Owned(decoded);
    }
    true
}

fn merge_spans(mut spans: Vec<SecretSpan>) -> Vec<SecretSpan> {
    spans.retain(|s| s.start < s.end);
    if spans.len() <= 1 {
        return spans;
    }
    spans.sort_by_key(|s| (s.start, Reverse(s.end)));
    let mut merged: Vec<SecretSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = merged.last_mut()
            && span.start < last.end
        {
            if span.end > last.end {
                last.end = span.end;
            }
            continue;
        }
        merged.push(span);
    }
    merged
}

fn is_shell_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_single_env_var(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('$') else {
        return false;
    };
    let bytes = rest.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes[1..].iter().all(|b| is_shell_ident_byte(*b))
}

fn is_simple_braced_var(s: &str) -> bool {
    let Some(inner) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}')) else {
        return false;
    };
    let bytes = inner.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes[1..].iter().all(|b| is_shell_ident_byte(*b))
}

fn is_command_or_env_ref(
    line: &str,
    inner_start: usize,
    inner_end: usize,
    quote: ShellWordQuote,
    cmd_sub_closes: &HashMap<usize, usize>,
) -> bool {
    if quote == ShellWordQuote::Single {
        return false;
    }
    let slice = &line[inner_start..inner_end];
    let trim_left = slice.len() - slice.trim_start().len();
    let trim_right = slice.len() - slice.trim_end().len();
    let trimmed_start = inner_start + trim_left;
    let trimmed_end = inner_end.saturating_sub(trim_right);
    if trimmed_start >= trimmed_end {
        return false;
    }
    let trimmed = &line[trimmed_start..trimmed_end];
    is_single_env_var(trimmed)
        || is_simple_braced_var(trimmed)
        || cmd_sub_closes.get(&trimmed_start) == Some(&trimmed_end)
        || (trimmed.len() >= 2
            && trimmed.starts_with('`')
            && trimmed.ends_with('`')
            && !trimmed[1..trimmed.len() - 1].contains('`'))
}

fn is_kebab_identifier(val: &str) -> bool {
    if !val
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return false;
    }
    let parts: Vec<&str> = val.split('-').collect();
    if parts.len() < 3 || parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    let word_parts = parts
        .iter()
        .filter(|p| p.len() >= 2 && p.bytes().all(|b| b.is_ascii_lowercase()))
        .count();
    let has_long_mixed = parts.iter().any(|p| {
        p.len() >= 8
            && p.bytes().any(|b| b.is_ascii_lowercase())
            && p.bytes().any(|b| b.is_ascii_digit())
    });
    word_parts >= 2 && !has_long_mixed
}

fn is_uuid_shape(val: &str) -> bool {
    let b = val.as_bytes();
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
}

fn looks_like_opaque_flag_value(val: &str) -> bool {
    if val.len() < 16 {
        return false;
    }
    let bytes = val.as_bytes();
    let trimmed = val.trim_end_matches('=');
    if trimmed.len() < 14
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
    {
        return false;
    }
    let has_alpha = bytes.iter().any(|b| b.is_ascii_alphabetic());
    let has_digit = bytes.iter().any(|b| b.is_ascii_digit());
    if !has_alpha || !has_digit {
        return false;
    }
    if bytes
        .iter()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        || is_uuid_shape(val)
        || is_kebab_identifier(val)
    {
        return false;
    }
    true
}

fn is_valueless_cli_flag(norm: &str) -> bool {
    matches!(
        norm,
        "password_stdin" | "with_token" | "rm" | "stat" | "cached"
    )
}

fn is_non_secret_cli_flag_suffix(norm: &str) -> bool {
    [
        "_file",
        "_path",
        "_dir",
        "_jar",
        "_store",
        "_url",
        "_endpoint",
        "_env",
        "_var",
        "_count",
        "_ttl",
        "_timeout",
        "_expiry",
        "_length",
        "_len",
        "_format",
        "_mode",
        "_type",
        "_name",
        "_id",
        "_model",
    ]
    .iter()
    .any(|suffix| norm.ends_with(suffix))
}

fn is_safe_cli_flag_name(flag: &str) -> bool {
    let norm = flag.to_ascii_lowercase().replace('-', "_");
    is_valueless_cli_flag(&norm)
        || is_non_secret_cli_flag_suffix(&norm)
        || matches!(
            norm.as_str(),
            "model"
                | "commit"
                | "sha"
                | "rev"
                | "revision"
                | "branch"
                | "tag"
                | "ref"
                | "version"
                | "image"
                | "target"
                | "platform"
                | "arch"
                | "triple"
                | "session"
                | "session_id"
                | "run_id"
                | "task_id"
                | "issue"
                | "pr"
                | "output"
                | "out"
                | "input"
                | "in"
                | "file"
                | "path"
                | "dir"
                | "cwd"
                | "root"
                | "workspace"
                | "project"
                | "repo"
                | "package"
                | "crate"
                | "module"
                | "test"
                | "filter"
                | "name"
                | "id"
                | "uuid"
                | "hash"
                | "digest"
                | "checksum"
                | "format"
                | "date"
                | "time"
                | "timezone"
                | "tz"
                | "locale"
                | "lang"
                | "user"
                | "username"
                | "author"
                | "email"
                | "host"
                | "hostname"
                | "domain"
                | "addr"
                | "address"
                | "port"
                | "url"
                | "uri"
                | "endpoint"
                | "region"
                | "zone"
                | "cluster"
                | "namespace"
                | "ns"
                | "label"
                | "prefix"
                | "suffix"
                | "glob"
                | "pattern"
                | "regex"
                | "query"
                | "grep"
                | "search"
                | "message"
                | "msg"
                | "title"
                | "body"
                | "summary"
                | "description"
                | "desc"
                | "note"
                | "reason"
                | "comment"
                | "command"
                | "cmd"
                | "exec"
                | "shell"
                | "script"
                | "args"
                | "env"
                | "profile"
                | "preset"
                | "theme"
                | "font"
                | "config"
                | "worktree"
                | "base"
                | "head"
                | "parent"
                | "child"
                | "owner"
                | "group"
                | "provider"
                | "driver"
                | "engine"
                | "runtime"
                | "backend"
                | "adapter"
                | "header"
                | "network"
                | "context"
                | "features"
                | "bin"
                | "onto"
                | "strategy"
                | "service"
        )
}

fn is_sensitive_cli_flag_name(flag: &str) -> bool {
    let norm = flag.to_ascii_lowercase().replace('-', "_");
    if is_valueless_cli_flag(&norm) || is_non_secret_cli_flag_suffix(&norm) {
        return false;
    }
    is_sensitive_key(flag) || norm == "pass"
}

fn is_benign_cli_flag_value(norm_flag: &str, val: &str, is_quoted: bool) -> bool {
    if is_quoted {
        return false;
    }
    if norm_flag == "key"
        && !val.is_empty()
        && val.len() <= 6
        && val.as_bytes()[0].is_ascii_digit()
        && val.bytes().all(|b| {
            b.is_ascii_digit()
                || matches!(
                    b,
                    b'.' | b','
                        | b'+'
                        | b'-'
                        | b'b'
                        | b'd'
                        | b'f'
                        | b'g'
                        | b'h'
                        | b'M'
                        | b'n'
                        | b'r'
                        | b'R'
                        | b'V'
                )
        })
    {
        return true;
    }
    if matches!(
        norm_flag,
        "token" | "password" | "secret" | "key" | "api_key"
    ) && matches!(
        val,
        "to" | "for"
            | "in"
            | "is"
            | "as"
            | "or"
            | "and"
            | "the"
            | "of"
            | "on"
            | "at"
            | "by"
            | "with"
            | "from"
            | "when"
            | "that"
            | "this"
            | "if"
            | "are"
            | "was"
            | "be"
            | "not"
            | "can"
            | "will"
            | "must"
            | "into"
            | "via"
            | "without"
            | "only"
    ) {
        return true;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellWordQuote {
    Unquoted,
    DoubleOrEscaped,
    Single,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OuterQuoteContext {
    None,
    Single,
    SingleThenEscapedSingle,
    Double,
    DoubleThenSingle,
    DoubleThenEscapedDouble,
    DoubleThenEscapedDoubleThenSingle,
}

impl OuterQuoteContext {
    fn active_byte(self) -> Option<u8> {
        match self {
            Self::None => None,
            Self::Single
            | Self::SingleThenEscapedSingle
            | Self::DoubleThenSingle
            | Self::DoubleThenEscapedDoubleThenSingle => Some(b'\''),
            Self::Double | Self::DoubleThenEscapedDouble => Some(b'"'),
        }
    }

    fn closes_at_byte(self, b: u8) -> bool {
        self.active_byte() == Some(b)
            || (b == b'"'
                && matches!(
                    self,
                    Self::DoubleThenSingle | Self::DoubleThenEscapedDoubleThenSingle
                ))
    }

    fn closing_run_end(self, bytes: &[u8], pos: usize) -> usize {
        let closers: &[&[u8]] = match self {
            Self::None => &[],
            Self::Single => &[b"'"],
            Self::SingleThenEscapedSingle => &[b"'\"'\"'", b"'\\''", b"'"],
            Self::Double => &[b"\""],
            Self::DoubleThenSingle => &[b"'", b"\""],
            Self::DoubleThenEscapedDouble => &[b"\\\"", b"\""],
            Self::DoubleThenEscapedDoubleThenSingle if bytes[pos..].starts_with(b"'") => {
                &[b"'", b"\\\"", b"\""]
            }
            Self::DoubleThenEscapedDoubleThenSingle => &[b"\""],
        };
        closers.iter().fold(pos, |end, closer| {
            if bytes[end..].starts_with(closer) {
                end + closer.len()
            } else {
                end
            }
        })
    }
}

const NESTED_ESCAPED_DOUBLE: &[u8] = b"\\\\\\\"";

fn is_shell_word_stop(ch: char, sensitive_flag: bool) -> bool {
    is_secret_whitespace(ch)
        || ch.is_control()
        || matches!(ch, ';' | '&' | '|' | ')' | '>' | '<' | '(' | '`')
        || (!sensitive_flag && matches!(ch, ',' | ']' | '}' | '[' | '{'))
}

fn is_outer_quote_open_boundary(prev: Option<char>) -> bool {
    prev.is_none_or(|c| {
        is_secret_whitespace(c)
            || matches!(c, ':' | '=' | '(' | '[' | '{' | ',' | ';' | '&' | '|' | '`')
    })
}

fn is_bash_single_escape_at(bytes: &[u8], pos: usize) -> Option<usize> {
    if bytes[pos..].starts_with(b"'\"'\"'") {
        Some(5)
    } else if bytes[pos..].starts_with(b"'\\''") {
        Some(4)
    } else {
        None
    }
}

fn is_escaped_double_open_at(line: &str, pos: usize) -> bool {
    line.as_bytes()[pos..].starts_with(b"\\\"")
        && (is_outer_quote_open_boundary(line[..pos].chars().next_back())
            || !(line[pos + 2..].starts_with(['"', '\'', '\\'])
                || is_closing_quote_delimiter(line, pos + 2)))
}

const MAX_NESTED_CLOSER_LOOKAHEAD: usize = 64;

fn quote_run_end(bytes: &[u8], pos: usize) -> usize {
    bytes[pos..]
        .iter()
        .position(|b| !matches!(b, b'\'' | b'"' | b'\\'))
        .map_or(bytes.len(), |rel| pos + rel)
}

struct NestedQuoteClosers {
    runs: Vec<(usize, usize)>,
}

impl NestedQuoteClosers {
    fn collect(line: &str) -> Self {
        let bytes = line.as_bytes();
        let mut runs = Vec::new();
        let mut pos = 0usize;
        while pos < bytes.len() {
            let end = quote_run_end(bytes, pos);
            if end - pos > 1 && is_closing_quote_delimiter(line, end) {
                runs.push((pos, end));
            }
            pos = end + 1;
        }
        Self { runs }
    }

    fn quoted_value(&self, line: &str, v_start: usize) -> Option<ScannedFlagValue> {
        let bytes = line.as_bytes();
        let inner_start = quote_run_end(bytes, v_start);
        let opener = &bytes[v_start..inner_start];
        let quote = match opener.last() {
            Some(b'\'') => ShellWordQuote::Single,
            Some(b'"') => ShellWordQuote::DoubleOrEscaped,
            _ => return None,
        };
        let (first_half, second_half) = opener.split_at(opener.len() / 2);
        if opener.len() < 2 || first_half == second_half {
            return None;
        }
        let first = self.runs.partition_point(|(start, _)| *start < inner_start);
        self.runs[first..]
            .iter()
            .take(MAX_NESTED_CLOSER_LOOKAHEAD)
            .find(|(start, end)| {
                let run = &bytes[*start..*end];
                let reopens = run.len() > opener.len() * 2 && run.ends_with(opener);
                run.starts_with(opener) && !reopens
            })
            .map(|(inner_end, _)| {
                let next_pos = inner_end + opener.len();
                let keeps_quotes = opener == b"\\\"";
                ScannedFlagValue {
                    inner_start,
                    inner_end: *inner_end,
                    hidden: if keeps_quotes {
                        inner_start..*inner_end
                    } else {
                        v_start..next_pos
                    },
                    next_pos,
                    quote,
                }
            })
    }
}

fn escaped_single_segment_end(bytes: &[u8], inner_start: usize) -> usize {
    let Some(rel) = bytes[inner_start..].iter().position(|b| *b == b'\'') else {
        return bytes.len();
    };
    let close = inner_start + rel;
    is_bash_single_escape_at(bytes, close).map_or(inner_start, |elen| close + elen)
}

fn nested_escaped_double_segment_end(line: &str, inner_start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut pos = inner_start;
    while pos < bytes.len() {
        if bytes[pos..].starts_with(NESTED_ESCAPED_DOUBLE) {
            return pos + NESTED_ESCAPED_DOUBLE.len();
        }
        if bytes[pos] == b'"' || bytes[pos..].starts_with(b"\\\"") {
            return pos;
        }
        pos = if bytes[pos] == b'\\' {
            next_escaped_pos(line, pos)
        } else {
            pos + 1
        };
    }
    pos
}

fn next_escaped_pos(line: &str, pos: usize) -> usize {
    let bytes = line.as_bytes();
    if pos + 1 >= bytes.len() {
        return bytes.len();
    }
    pos + 1 + line[pos + 1..].chars().next().map_or(1, char::len_utf8)
}

fn collect_cmd_sub_closes(line: &str) -> HashMap<usize, usize> {
    let mut closes = HashMap::new();
    if !line.contains("$(") {
        return closes;
    }
    let bytes = line.as_bytes();
    let mut stack: Vec<(usize, bool)> = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'\\' && pos + 1 < bytes.len() {
            pos = next_escaped_pos(line, pos);
            continue;
        }
        if bytes[pos] == b'$' && bytes.get(pos + 1) == Some(&b'(') {
            stack.push((pos, true));
            pos += 2;
            continue;
        }
        if bytes[pos] == b'(' {
            stack.push((pos, false));
            pos += 1;
            continue;
        }
        if bytes[pos] == b')' {
            if let Some((open_pos, is_cmd_sub)) = stack.pop()
                && is_cmd_sub
            {
                closes.insert(open_pos, pos + 1);
            }
            pos += 1;
            continue;
        }
        pos += 1;
    }
    closes
}

struct ScannedFlagValue {
    inner_start: usize,
    inner_end: usize,
    hidden: Range<usize>,
    next_pos: usize,
    quote: ShellWordQuote,
}

fn scan_quoted_segment_forward(
    line: &str,
    pos: usize,
    q_byte: u8,
    is_escaped_quote: bool,
) -> (usize, usize, bool) {
    let bytes = line.as_bytes();
    let inner_start = if is_escaped_quote { pos + 2 } else { pos + 1 };
    let is_single = !is_escaped_quote && q_byte == b'\'';
    let mut q = inner_start;
    while q < bytes.len() {
        if is_escaped_quote && bytes[q] == b'\\' && bytes.get(q + 1) == Some(&q_byte) {
            return (inner_start, q, true);
        }
        if !is_single && bytes[q] == b'\\' && q + 1 < bytes.len() {
            q = next_escaped_pos(line, q);
            continue;
        }
        if !is_escaped_quote && bytes[q] == q_byte {
            return (inner_start, q, true);
        }
        q += 1;
    }
    (inner_start, bytes.len(), false)
}

fn is_cmd_sub_at_word_end(
    line: &str,
    after: usize,
    sensitive_flag: bool,
    outer: OuterQuoteContext,
) -> bool {
    if after >= line.len() {
        return true;
    }
    if outer.closes_at_byte(line.as_bytes()[after])
        || is_empty_flag_closing_quote(line, after, outer)
    {
        return true;
    }
    line[after..]
        .chars()
        .next()
        .is_some_and(|ch| is_shell_word_stop(ch, sensitive_flag) || matches!(ch, ',' | ']' | '}'))
}

fn scan_flag_value_forward(
    line: &str,
    v_start: usize,
    sensitive_flag: bool,
    outer: OuterQuoteContext,
    cmd_sub_closes: &HashMap<usize, usize>,
    nested_closers: &NestedQuoteClosers,
) -> Option<ScannedFlagValue> {
    let bytes = line.as_bytes();
    if v_start >= bytes.len() {
        return None;
    }
    let first = bytes[v_start];
    if first == b'`' {
        return None;
    }
    if first == b'$'
        && bytes.get(v_start + 1) == Some(&b'(')
        && let Some(&after) = cmd_sub_closes.get(&v_start)
        && is_cmd_sub_at_word_end(line, after, sensitive_flag, outer)
    {
        return None;
    }
    if sensitive_flag && let Some(value) = nested_closers.quoted_value(line, v_start) {
        return Some(value);
    }
    let opener_end = quote_run_end(bytes, v_start);
    let mut pos = v_start;
    let mut pieces = 0usize;
    let mut single_inner: Option<(usize, usize, ShellWordQuote)> = None;
    let active_outer = outer.active_byte();
    let in_escaped_double = matches!(
        outer,
        OuterQuoteContext::DoubleThenEscapedDouble
            | OuterQuoteContext::DoubleThenEscapedDoubleThenSingle
    );

    while pos < bytes.len() {
        let b = bytes[pos];
        if active_outer == Some(b'\'')
            && sensitive_flag
            && let Some(elen) = is_bash_single_escape_at(bytes, pos)
        {
            if outer == OuterQuoteContext::SingleThenEscapedSingle
                && pos >= opener_end
                && is_empty_flag_closing_quote(line, pos, outer)
            {
                break;
            }
            pieces += 1;
            single_inner = None;
            pos = escaped_single_segment_end(bytes, pos + elen);
            continue;
        }
        if outer.closes_at_byte(b) && !(pos == v_start && sensitive_flag && active_outer == Some(b))
        {
            break;
        }
        if in_escaped_double && b == b'\\' {
            if is_empty_flag_closing_quote(line, pos, outer) {
                break;
            }
            if sensitive_flag && bytes[pos..].starts_with(NESTED_ESCAPED_DOUBLE) {
                pieces += 1;
                single_inner = None;
                pos = nested_escaped_double_segment_end(line, pos + NESTED_ESCAPED_DOUBLE.len());
                continue;
            }
        }
        let is_escaped_quote = b == b'\\' && bytes.get(pos + 1) == Some(&b'"');
        if is_escaped_quote || matches!(b, b'"' | b'\'') {
            if !sensitive_flag {
                break;
            }
            let q_byte = if is_escaped_quote { b'"' } else { b };
            let quote = if !is_escaped_quote && b == b'\'' {
                ShellWordQuote::Single
            } else {
                ShellWordQuote::DoubleOrEscaped
            };
            let (inner_s, inner_e, closed) =
                scan_quoted_segment_forward(line, pos, q_byte, is_escaped_quote);
            if pieces == 0 {
                single_inner = Some((inner_s, inner_e, quote));
            }
            pieces += 1;
            pos = if closed {
                inner_e + if is_escaped_quote { 2 } else { 1 }
            } else {
                bytes.len()
            };
            if closed
                && let Some(next_ch) = line[pos..].chars().next()
                && (is_shell_word_stop(next_ch, sensitive_flag)
                    || matches!(next_ch, ',' | ']' | '}'))
            {
                break;
            }
            continue;
        }
        if b == b'$'
            && bytes.get(pos + 1) == Some(&b'(')
            && let Some(&after) = cmd_sub_closes.get(&pos)
        {
            pieces += 1;
            single_inner = None;
            pos = after;
            continue;
        }
        if sensitive_flag && b == b'\\' && pos + 1 < bytes.len() {
            pieces += 1;
            single_inner = None;
            pos = next_escaped_pos(line, pos);
            continue;
        }
        let Some(ch) = line[pos..].chars().next() else {
            break;
        };
        if is_shell_word_stop(ch, sensitive_flag) {
            break;
        }
        pieces += 1;
        single_inner = None;
        pos += ch.len_utf8();
    }

    if pos == v_start {
        return None;
    }
    if pieces == 1
        && let Some((inner_start, inner_end, quote)) = single_inner
    {
        return Some(ScannedFlagValue {
            inner_start,
            inner_end,
            hidden: inner_start..inner_end,
            next_pos: pos,
            quote,
        });
    }
    Some(ScannedFlagValue {
        inner_start: v_start,
        inner_end: pos,
        hidden: v_start..pos,
        next_pos: pos,
        quote: ShellWordQuote::Unquoted,
    })
}

fn scan_cli_flag_line(
    line: &str,
    line_offset: usize,
    empty_eq_val_starts: &mut HashSet<usize>,
    spans: &mut Vec<SecretSpan>,
) {
    if !line.contains("--") {
        return;
    }
    let bytes = line.as_bytes();
    let cmd_sub_closes = collect_cmd_sub_closes(line);
    let nested_closers = NestedQuoteClosers::collect(line);
    let mut pos = 0usize;
    let mut outer = OuterQuoteContext::None;

    while pos < bytes.len() {
        if let Some(mlen) = marker_len_at(line, pos) {
            pos += mlen;
            continue;
        }
        let b = bytes[pos];
        match outer {
            OuterQuoteContext::Single | OuterQuoteContext::SingleThenEscapedSingle => {
                if let Some(elen) = is_bash_single_escape_at(bytes, pos) {
                    if outer == OuterQuoteContext::SingleThenEscapedSingle {
                        outer = OuterQuoteContext::Single;
                    } else if is_outer_quote_open_boundary(line[..pos].chars().next_back()) {
                        outer = OuterQuoteContext::SingleThenEscapedSingle;
                    }
                    pos += elen;
                    continue;
                }
                if b == b'\'' {
                    outer = OuterQuoteContext::None;
                    pos += 1;
                    continue;
                }
            }
            OuterQuoteContext::DoubleThenSingle => {
                if let Some(elen) = is_bash_single_escape_at(bytes, pos) {
                    pos += elen;
                    continue;
                }
                if b == b'\\' && bytes.get(pos + 1) == Some(&b'"') {
                    pos += 2;
                    continue;
                }
                if b == b'\'' {
                    outer = OuterQuoteContext::Double;
                    pos += 1;
                    continue;
                }
                if b == b'"' {
                    outer = OuterQuoteContext::None;
                    pos += 1;
                    continue;
                }
            }
            OuterQuoteContext::DoubleThenEscapedDouble
            | OuterQuoteContext::DoubleThenEscapedDoubleThenSingle => {
                if let Some(elen) = is_bash_single_escape_at(bytes, pos)
                    && outer == OuterQuoteContext::DoubleThenEscapedDoubleThenSingle
                {
                    pos += elen;
                    continue;
                }
                if bytes[pos..].starts_with(NESTED_ESCAPED_DOUBLE) {
                    pos += NESTED_ESCAPED_DOUBLE.len();
                    continue;
                }
                if b == b'\\' && pos + 1 < bytes.len() {
                    if bytes[pos + 1] == b'"' && outer == OuterQuoteContext::DoubleThenEscapedDouble
                    {
                        outer = OuterQuoteContext::Double;
                    }
                    pos = next_escaped_pos(line, pos);
                    continue;
                }
                if b == b'"' {
                    outer = OuterQuoteContext::None;
                    pos += 1;
                    continue;
                }
                if b == b'\'' {
                    if outer == OuterQuoteContext::DoubleThenEscapedDoubleThenSingle {
                        outer = OuterQuoteContext::DoubleThenEscapedDouble;
                        pos += 1;
                        continue;
                    }
                    if is_outer_quote_open_boundary(line[..pos].chars().next_back()) {
                        outer = OuterQuoteContext::DoubleThenEscapedDoubleThenSingle;
                        pos += 1;
                        continue;
                    }
                }
            }
            OuterQuoteContext::Double => {
                if b == b'\\' && pos + 1 < bytes.len() {
                    if is_escaped_double_open_at(line, pos) {
                        outer = OuterQuoteContext::DoubleThenEscapedDouble;
                    }
                    pos = next_escaped_pos(line, pos);
                    continue;
                }
                if b == b'"' {
                    outer = OuterQuoteContext::None;
                    pos += 1;
                    continue;
                }
                if b == b'\'' && is_outer_quote_open_boundary(line[..pos].chars().next_back()) {
                    outer = OuterQuoteContext::DoubleThenSingle;
                    pos += 1;
                    continue;
                }
            }
            OuterQuoteContext::None => {
                if matches!(b, b'\'' | b'"')
                    && is_outer_quote_open_boundary(line[..pos].chars().next_back())
                {
                    outer = if b == b'\'' {
                        OuterQuoteContext::Single
                    } else {
                        OuterQuoteContext::Double
                    };
                    pos += 1;
                    continue;
                }
            }
        }

        if pos + 2 < bytes.len()
            && b == b'-'
            && bytes[pos + 1] == b'-'
            && bytes[pos + 2].is_ascii_alphabetic()
        {
            let prev = line[..pos].chars().next_back();
            let valid_before = prev.is_none_or(|c| {
                is_secret_whitespace(c)
                    || matches!(
                        c,
                        '\'' | '"' | '(' | '[' | '{' | ';' | '&' | '|' | ',' | '`'
                    )
            });
            if valid_before {
                let flag_start = pos + 2;
                let mut flag_end = flag_start;
                while flag_end < bytes.len()
                    && (bytes[flag_end].is_ascii_alphanumeric()
                        || matches!(bytes[flag_end], b'-' | b'_'))
                {
                    flag_end += 1;
                }
                let flag = &line[flag_start..flag_end];
                let norm_flag = flag.to_ascii_lowercase().replace('-', "_");
                let is_eq = bytes.get(flag_end) == Some(&b'=');
                let mut v_start = if is_eq { flag_end + 1 } else { flag_end };
                if !is_eq {
                    while v_start < bytes.len() {
                        let Some(ch) = line[v_start..].chars().next() else {
                            break;
                        };
                        if is_horizontal_secret_ws(ch) {
                            v_start += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                let has_sep = is_eq || v_start > flag_end;
                if has_sep && v_start < bytes.len() && !(is_eq && is_valueless_cli_flag(&norm_flag))
                {
                    if marker_len_at(line, v_start).is_some() {
                        pos = v_start;
                        continue;
                    }
                    if is_empty_flag_closing_quote(line, v_start, outer) {
                        if is_eq {
                            empty_eq_val_starts.insert(line_offset + v_start);
                        }
                        pos = v_start;
                        continue;
                    }
                    let first = bytes[v_start];
                    if first == b'$'
                        && bytes.get(v_start + 1) == Some(&b'(')
                        && let Some(&after) = cmd_sub_closes.get(&v_start)
                        && is_cmd_sub_at_word_end(
                            line,
                            after,
                            is_sensitive_cli_flag_name(flag),
                            outer,
                        )
                    {
                        pos = v_start + 2;
                        continue;
                    }
                    let sensitive_flag = is_sensitive_cli_flag_name(flag);
                    let starts_quote = matches!(first, b'"' | b'\'')
                        || (first == b'\\' && bytes.get(v_start + 1) == Some(&b'"'))
                        || bytes[v_start..].starts_with(NESTED_ESCAPED_DOUBLE);
                    if first == b'-' || (!sensitive_flag && starts_quote) {
                        pos = v_start;
                        continue;
                    }
                    if norm_flag == "secret" && bytes[v_start..].starts_with(b"id=") {
                        pos = v_start + 3;
                        continue;
                    }
                    if let Some(word) = scan_flag_value_forward(
                        line,
                        v_start,
                        sensitive_flag,
                        outer,
                        &cmd_sub_closes,
                        &nested_closers,
                    ) {
                        let val = &line[word.inner_start..word.inner_end];
                        let is_quoted = word.quote != ShellWordQuote::Unquoted;
                        let skip_val = val.is_empty()
                            || (!is_quoted && val.starts_with('-'))
                            || marker_len_at(line, word.inner_start).is_some()
                            || is_non_secret_literal(val)
                            || is_command_or_env_ref(
                                line,
                                word.inner_start,
                                word.inner_end,
                                word.quote,
                                &cmd_sub_closes,
                            )
                            || is_benign_cli_flag_value(&norm_flag, val, is_quoted)
                            || is_numeric_token_count_key_value(flag, val)
                            || val.eq_ignore_ascii_case("true")
                            || val.eq_ignore_ascii_case("false");
                        let should_redact = !skip_val
                            && (sensitive_flag
                                || (!is_safe_cli_flag_name(flag)
                                    && !is_quoted
                                    && looks_like_opaque_flag_value(val)));
                        if should_redact {
                            spans.push(SecretSpan {
                                start: line_offset + word.hidden.start,
                                end: line_offset + word.hidden.end,
                                kind: SecretKind::SensitiveKeyValue,
                            });
                            pos = word.next_pos;
                        } else {
                            let mut scan = v_start;
                            let mut next_pos = word.next_pos;
                            while scan < word.next_pos {
                                if bytes[scan] == b'$' && bytes.get(scan + 1) == Some(&b'(') {
                                    next_pos = scan + 2;
                                    break;
                                }
                                if bytes[scan] == b'`' {
                                    next_pos = scan + 1;
                                    break;
                                }
                                scan += 1;
                            }
                            if next_pos < word.next_pos {
                                outer = match (outer, bytes[v_start]) {
                                    (OuterQuoteContext::None, b'"') => OuterQuoteContext::Double,
                                    (OuterQuoteContext::None, b'\'') => OuterQuoteContext::Single,
                                    (OuterQuoteContext::Double, b'\\') if starts_quote => {
                                        OuterQuoteContext::DoubleThenEscapedDouble
                                    }
                                    (current, _) => current,
                                };
                            }
                            pos = next_pos;
                        }
                        continue;
                    }
                }
                pos = flag_end;
                continue;
            }
        }
        let Some(ch) = line[pos..].chars().next() else {
            break;
        };
        pos += ch.len_utf8();
    }
}

fn scan_cli_flag_spans(text: &str, spans: &mut Vec<SecretSpan>) -> HashSet<usize> {
    let mut empty_eq_val_starts = HashSet::new();
    if !text.contains("--") {
        return empty_eq_val_starts;
    }
    let bytes = text.as_bytes();
    let mut start = 0usize;
    while start < bytes.len() {
        let mut end = start;
        while end < bytes.len() && !matches!(bytes[end], b'\r' | b'\n') {
            end += 1;
        }
        if end > start {
            scan_cli_flag_line(&text[start..end], start, &mut empty_eq_val_starts, spans);
        }
        start = end + 1;
    }
    empty_eq_val_starts
}

pub(crate) fn scan_plain_text_spans(text: &str) -> Vec<SecretSpan> {
    let mut spans = Vec::new();
    scan_pem_spans(text, &mut spans);
    scan_netrc_spans(text, &mut spans);
    scan_prefix_and_jwt_spans(text, &mut spans);
    scan_bearer_spans(text, &mut spans);
    scan_debug_endpoint_spans(text, &mut spans);
    scan_quoted_kv_spans(text, &mut spans);
    let empty_eq_val_starts = scan_cli_flag_spans(text, &mut spans);
    scan_unquoted_eq_kv_spans(text, &empty_eq_val_starts, &mut spans);
    scan_unquoted_colon_kv_spans(text, &mut spans);
    scan_url_userinfo_spans(text, &mut spans);
    scan_query_secret_spans(text, &mut spans);
    scan_remote_image_spans(text, &mut spans);
    merge_spans(spans)
}

pub(crate) fn apply_markers(text: &str, spans: &[SecretSpan], style: MarkerStyle) -> String {
    if spans.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    for span in spans {
        if span.start < copied || span.end > text.len() {
            continue;
        }
        out.push_str(&text[copied..span.start]);
        out.push_str(&style.format(&text[span.start..span.end]));
        copied = span.end;
    }
    out.push_str(&text[copied..]);
    out
}

fn json_value_has_secret(val: &Value, depth: usize) -> Option<bool> {
    if depth > MAX_PERSISTENCE_JSON_DEPTH {
        return Some(true);
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let key_scan = scan_secret_spans_inner(k, depth + 1);
                if key_scan.fail_closed || !key_scan.spans.is_empty() {
                    return Some(key_scan.fail_closed);
                }
                if is_sensitive_key(k) {
                    let has_secret_value = match v {
                        Value::Null | Value::Bool(_) => false,
                        Value::String(s) => {
                            let trimmed = s.trim();
                            !is_non_secret_literal(trimmed) && is_sensitive_key_value(k, trimmed)
                        }
                        Value::Number(n) => {
                            !(n.is_u64() && is_numeric_token_count_key_value(k, &n.to_string()))
                        }
                        Value::Array(arr) => !arr.is_empty(),
                        Value::Object(obj) => !obj.is_empty(),
                    };
                    if has_secret_value {
                        return Some(false);
                    }
                }
                if let Some(fc) = json_value_has_secret(v, depth + 1) {
                    return Some(fc);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(fc) = json_value_has_secret(item, depth + 1) {
                    return Some(fc);
                }
            }
            None
        }
        Value::String(s) => {
            let scan = scan_secret_spans_inner(s, depth + 1);
            if scan.fail_closed || !scan.spans.is_empty() {
                Some(scan.fail_closed)
            } else {
                None
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    }
}

fn check_markdown_json_fail_closed(text: &str, depth: usize) -> bool {
    let trimmed_start = trim_json_prefix(text);
    if looks_like_json_root_start(trimmed_start) {
        let trimmed = trim_json_both(text);
        match serde_json::from_str::<Value>(trimmed) {
            Ok(val) => return json_value_has_secret(&val, depth + 1).is_some(),
            Err(_) => {
                let mut values =
                    serde_json::Deserializer::from_str(trimmed_start).into_iter::<Value>();
                if let Some(Ok(val @ (Value::Object(_) | Value::Array(_)))) = values.next() {
                    if json_value_has_secret(&val, depth + 1).is_some() {
                        return true;
                    }
                    let tail = &trimmed_start[values.byte_offset()..];
                    return check_markdown_json_fail_closed(tail, depth + 1);
                }
                return true;
            }
        }
    }
    let mut remaining = text;
    while let Some(start) = find_prefixed_json_start(remaining) {
        let mut values =
            serde_json::Deserializer::from_str(&remaining[start..]).into_iter::<Value>();
        match values.next() {
            Some(Ok(val @ (Value::Object(_) | Value::Array(_)))) => {
                if json_value_has_secret(&val, depth + 1).is_some() {
                    return true;
                }
                remaining = &remaining[start + values.byte_offset()..];
            }
            _ => return true,
        }
    }
    false
}

pub(crate) fn detect_obfuscated_plain_secret(text: &str) -> Option<&'static str> {
    if has_encoded_bearer_or_cookie(text) {
        return Some("bearer_token");
    }
    let folded = fold_whitespace(text);
    if folded != text {
        if let Some(first) = scan_plain_text_spans(&folded).first() {
            return Some(first.kind.reason());
        }
        if has_encoded_bearer_or_cookie(&folded) {
            return Some("bearer_token");
        }
    }
    let stripped = strip_zero_width_chars(text);
    if stripped.as_ref() != text {
        if let Some(first) = scan_plain_text_spans(&stripped).first() {
            return Some(first.kind.reason());
        }
        if has_encoded_bearer_or_cookie(&stripped) {
            return Some("bearer_token");
        }
    }
    None
}

fn scan_secret_spans_inner(text: &str, depth: usize) -> SpanScan {
    if depth > MAX_PERSISTENCE_JSON_DEPTH || text.len() > MAX_PERSISTENCE_INSPECT_BYTES {
        return SpanScan {
            spans: Vec::new(),
            fail_closed: true,
        };
    }
    if text.is_empty() {
        return SpanScan {
            spans: Vec::new(),
            fail_closed: false,
        };
    }
    let trimmed_start = trim_json_prefix(text);
    if marker_len_at(trimmed_start, 0) == Some(trimmed_start.trim_end().len()) {
        return SpanScan {
            spans: Vec::new(),
            fail_closed: false,
        };
    }
    if contains_lone_surrogate_escape(text) {
        return SpanScan {
            spans: Vec::new(),
            fail_closed: true,
        };
    }
    let spans = scan_plain_text_spans(text);
    if !spans.is_empty() {
        return SpanScan {
            spans,
            fail_closed: false,
        };
    }
    if detect_obfuscated_plain_secret(text).is_some()
        || check_markdown_json_fail_closed(text, depth)
    {
        return SpanScan {
            spans: Vec::new(),
            fail_closed: true,
        };
    }
    SpanScan {
        spans: Vec::new(),
        fail_closed: false,
    }
}

pub fn scan_secret_spans(text: &str) -> SpanScan {
    scan_secret_spans_inner(text, 0)
}

pub fn redact_spans(text: &str, style: MarkerStyle) -> RedactedText {
    let first = scan_secret_spans(text);
    if first.fail_closed {
        return RedactedText::whole_with_style(text, style);
    }
    if first.spans.is_empty() {
        return RedactedText::from_masked(text.to_string());
    }
    let masked = apply_markers(text, &first.spans, style);
    let recheck_raw = scan_secret_spans(&masked);
    if recheck_raw.fail_closed || !recheck_raw.spans.is_empty() {
        return RedactedText::whole_with_style(text, style);
    }
    let view = fold_whitespace(&masked);
    if view != masked {
        let recheck_folded = scan_secret_spans(&view);
        if recheck_folded.fail_closed || !recheck_folded.spans.is_empty() {
            return RedactedText::whole_with_style(text, style);
        }
    }
    let stripped = strip_zero_width_chars(&masked);
    if stripped.as_ref() != masked {
        let recheck_stripped = scan_secret_spans(&stripped);
        if recheck_stripped.fail_closed || !recheck_stripped.spans.is_empty() {
            return RedactedText::whole_with_style(text, style);
        }
    }
    RedactedText::from_masked(masked)
}

pub(crate) fn verdict_from_plain_text_scan(text: &str) -> SecretVerdict {
    if contains_lone_surrogate_escape(text) {
        return SecretVerdict::Indeterminate {
            reason: "lone_surrogate",
        };
    }
    let spans = scan_plain_text_spans(text);
    if let Some(first) = spans.first() {
        return SecretVerdict::Sensitive {
            reason: first.kind.reason(),
        };
    }
    if let Some(reason) = detect_obfuscated_plain_secret(text) {
        return SecretVerdict::Sensitive { reason };
    }
    SecretVerdict::Clean
}
