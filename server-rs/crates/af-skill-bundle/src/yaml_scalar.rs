use crate::SkillBundleError;

fn invalid(message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected("invalid_frontmatter", message)
}

fn is_hidden_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{007F}'
    )
}

/// Returns true when text holds bidi controls, zero-width characters, a BOM, DEL, or any control character other than `\n`.
pub fn contains_forbidden_unicode(text: &str) -> bool {
    if text.is_ascii() {
        return text.bytes().any(|b| (b < 0x20 && b != b'\n') || b == 0x7f);
    }
    text.chars()
        .any(|ch| is_hidden_char(ch) || (ch.is_control() && ch != '\n'))
}

/// Like [`contains_forbidden_unicode`] but lets markdown prose keep tabs and `\r\n` line endings; a bare `\r` is still refused.
pub fn contains_forbidden_body_unicode(text: &str) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let allowed_control = match ch {
            '\n' | '\t' => true,
            '\r' => chars.peek() == Some(&'\n'),
            _ => false,
        };
        if is_hidden_char(ch) || (ch.is_control() && !allowed_control) {
            return true;
        }
    }
    false
}

fn hex_escape(chars: &mut std::str::Chars<'_>, digits: usize) -> Result<char, SkillBundleError> {
    let mut value = 0u32;
    for _ in 0..digits {
        let digit = chars
            .next()
            .and_then(|c| c.to_digit(16))
            .ok_or_else(|| invalid("Malformed hexadecimal escape in double-quoted scalar"))?;
        value = value * 16 + digit;
    }
    char::from_u32(value)
        .ok_or_else(|| invalid("Escape in double-quoted scalar is not a character"))
}

fn decode_double(body: &str) -> Result<String, SkillBundleError> {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let escaped = chars
            .next()
            .ok_or_else(|| invalid("Dangling backslash in double-quoted scalar"))?;
        out.push(match escaped {
            '0' => '\0',
            'a' => '\u{7}',
            'b' => '\u{8}',
            't' | '\t' => '\t',
            'n' => '\n',
            'v' => '\u{b}',
            'f' => '\u{c}',
            'r' => '\r',
            'e' => '\u{1b}',
            ' ' => ' ',
            '"' => '"',
            '/' => '/',
            '\\' => '\\',
            'N' => '\u{85}',
            '_' => '\u{a0}',
            'L' => '\u{2028}',
            'P' => '\u{2029}',
            'x' => hex_escape(&mut chars, 2)?,
            'u' => hex_escape(&mut chars, 4)?,
            'U' => hex_escape(&mut chars, 8)?,
            other => {
                return Err(invalid(format!(
                    "Unknown escape '\\{other}' in double-quoted scalar"
                )));
            }
        });
    }
    Ok(out)
}

fn decode_single(body: &str) -> String {
    body.replace("''", "'")
}

fn find_double_end(text: &str) -> Option<usize> {
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        match (escaped, ch) {
            (true, _) => escaped = false,
            (false, '\\') => escaped = true,
            (false, '"') => return Some(index),
            _ => {}
        }
    }
    None
}

fn find_single_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\'' {
            if bytes.get(index + 1) == Some(&b'\'') {
                index += 2;
                continue;
            }
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Decodes a leading single- or double-quoted YAML scalar and returns it with the text after the closing quote.
///
/// Returns `None` when `text` does not start with a quote. Double-quoted scalars use the YAML 1.2 escape set.
pub fn scan_quoted(text: &str) -> Result<Option<(String, &str)>, SkillBundleError> {
    let (quote, find_end): (char, fn(&str) -> Option<usize>) = match text.chars().next() {
        Some('"') => ('"', find_double_end),
        Some('\'') => ('\'', find_single_end),
        _ => return Ok(None),
    };
    let inner = &text[1..];
    let end = find_end(inner)
        .ok_or_else(|| invalid(format!("Unterminated {quote}-quoted scalar: {text}")))?;
    let body = &inner[..end];
    let decoded = if quote == '"' {
        decode_double(body)?
    } else {
        decode_single(body)
    };
    Ok(Some((decoded, &inner[end + 1..])))
}

/// Decodes a whole value that is either quoted or plain, treating plain text as a trimmed string.
pub fn unquote_scalar(raw: &str) -> Result<String, SkillBundleError> {
    let trimmed = raw.trim();
    match scan_quoted(trimmed)? {
        Some((decoded, rest)) if rest.trim().is_empty() => Ok(decoded),
        Some(_) => Err(invalid(format!(
            "Unexpected text after quoted scalar: {trimmed}"
        ))),
        None => Ok(trimmed.to_string()),
    }
}
