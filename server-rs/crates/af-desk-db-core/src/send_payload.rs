use crate::DbError;

fn invalid_input(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

pub fn has_control_or_crlf(s: &str) -> bool {
    s.chars().any(char::is_control)
}

pub fn is_safe_opaque_ref(s: &str, max_len: usize) -> bool {
    !s.is_empty()
        && s.len() <= max_len
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

pub fn normalize_text_body(
    raw: &str,
    max_bytes: usize,
    field: &'static str,
) -> Result<String, DbError> {
    if raw.contains('\0') {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} must not contain NUL"),
        ));
    }
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.trim().is_empty() {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} must be non-empty"),
        ));
    }
    if normalized.len() > max_bytes {
        return Err(invalid_input(
            "payload_too_large",
            format!("{field} exceeds maximum allowed size of {max_bytes} bytes"),
        ));
    }
    Ok(normalized)
}

fn is_single_valid_email(addr: &str) -> bool {
    if addr.is_empty()
        || addr.len() > 320
        || has_control_or_crlf(addr)
        || addr.chars().any(|c| {
            c.is_whitespace() || matches!(c, ',' | ';' | '<' | '>' | '"' | '\\' | '(' | ')')
        })
    {
        return false;
    }
    let mut parts = addr.split('@');
    let Some(local) = parts.next() else {
        return false;
    };
    let Some(domain) = parts.next() else {
        return false;
    };
    if parts.next().is_some() || local.is_empty() || domain.is_empty() {
        return false;
    }
    domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

pub fn normalize_mail_body(body: &str) -> Result<String, DbError> {
    normalize_text_body(body, 32_768, "body")
}

pub fn normalize_channel_text(text: &str) -> Result<String, DbError> {
    normalize_text_body(text, 16_384, "text")
}

pub fn normalize_recipient(raw: &str, field: &str) -> Result<String, DbError> {
    let addr = raw.trim().to_ascii_lowercase();
    if !is_single_valid_email(&addr) {
        return Err(invalid_input(
            "invalid_action_payload",
            format!("{field} contains an invalid recipient"),
        ));
    }
    Ok(addr)
}

pub fn normalize_channel_id(raw: &str) -> Result<String, DbError> {
    let id = raw.trim();
    if !is_safe_opaque_ref(id, 128) {
        return Err(invalid_input(
            "invalid_action_payload",
            "channelId is invalid",
        ));
    }
    Ok(id.to_string())
}
