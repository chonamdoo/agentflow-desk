use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveInputField {
    #[serde(default)]
    pub input_type: String,
    #[serde(default)]
    pub autocomplete: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default = "default_active")]
    pub active: bool,
}

fn default_active() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactionBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotRedactionPlan {
    pub redacted: bool,
    pub dpr: f64,
    pub boxes: Vec<RedactionBox>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RedactionError {
    #[error("missing_redaction_live_boxes: sensitive input active without liveBoxes")]
    MissingLiveBoxes,
    #[error("invalid_redaction_dpr: dpr must be finite and > 0")]
    InvalidDpr,
    #[error("invalid_redaction_box_dimensions")]
    InvalidBoxDimensions,
    #[error("invalid_rgba_buffer_length")]
    InvalidRgbaBuffer,
    #[error("no_pixels_redacted")]
    NoPixelsRedacted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HtmlInputSignals {
    pub has_password: bool,
    pub has_otp: bool,
    pub has_credit_card: bool,
}

pub fn is_sensitive_field(field: &SensitiveInputField) -> bool {
    field.active
        && (field.input_type.trim().eq_ignore_ascii_case("password")
            || field
                .autocomplete
                .as_deref()
                .is_some_and(is_sensitive_autocomplete))
}

pub fn is_sensitive_autocomplete(raw: &str) -> bool {
    raw.split_whitespace().any(|tok| {
        let lower = tok.trim().to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "one-time-code" | "current-password" | "new-password"
        ) || lower.starts_with("cc-")
    })
}

pub fn has_active_sensitive_fields(fields: &[SensitiveInputField]) -> bool {
    fields.iter().any(is_sensitive_field)
}

pub fn has_sensitive_inputs_in_html(html: &str) -> bool {
    let s = scan_html_input_signals(html);
    s.has_password || s.has_otp || s.has_credit_card
}

pub(crate) fn decode_html_attr_entities(raw: &str) -> Cow<'_, str> {
    if !raw.contains('&') {
        return Cow::Borrowed(raw);
    }
    let (mut out, mut i) = (String::with_capacity(raw.len()), 0usize);
    while i < raw.len() {
        if raw.as_bytes()[i] == b'&'
            && let Some((ch, consumed)) = decode_entity_at(&raw[i + 1..])
        {
            out.push(ch);
            i += 1 + consumed;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    Cow::Owned(out)
}

const NAMED_HTML_ENTITIES: [(&str, char); 14] = [
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("dash", '-'),
    ("hyphen", '-'),
    ("lowbar", '_'),
    ("nbsp", ' '),
    ("tab", '\t'),
    ("newline", '\n'),
    ("colon", ':'),
    ("semi", ';'),
    ("sol", '/'),
];

fn decode_entity_at(after_amp: &str) -> Option<(char, usize)> {
    if let Some(num) = after_amp.strip_prefix('#') {
        let (hex, rest) = num
            .strip_prefix(['x', 'X'])
            .map_or((false, num), |r| (true, r));
        let len = rest
            .bytes()
            .take_while(|b| {
                if hex {
                    b.is_ascii_hexdigit()
                } else {
                    b.is_ascii_digit()
                }
            })
            .count();
        let code = (len > 0)
            .then(|| u32::from_str_radix(&rest[..len], if hex { 16 } else { 10 }).ok())
            .flatten()?;
        let ch = (code != 0).then(|| char::from_u32(code)).flatten()?;
        let semi = usize::from(rest.as_bytes().get(len) == Some(&b';'));
        return Some((ch, 1 + usize::from(hex) + len + semi));
    }
    let semi_idx = after_amp
        .as_bytes()
        .iter()
        .take(17)
        .position(|&b| b == b';')?;
    if semi_idx == 0 {
        return None;
    }
    let name = &after_amp[..semi_idx];
    let ch = if name.eq_ignore_ascii_case("bsol") {
        '\\'
    } else {
        NAMED_HTML_ENTITIES
            .iter()
            .find_map(|&(k, v)| name.eq_ignore_ascii_case(k).then_some(v))?
    };
    Some((ch, name.len() + 1))
}

pub(crate) fn scan_html_input_signals(html: &str) -> HtmlInputSignals {
    let (mut signals, bytes, mut i) = (HtmlInputSignals::default(), html.as_bytes(), 0usize);
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let mut cur = i + 1;
        while cur < bytes.len() && bytes[cur].is_ascii_alphanumeric() {
            cur += 1;
        }
        let tag = &html[i + 1..cur];
        let is_input = tag.eq_ignore_ascii_case("input");
        let is_ctrl =
            is_input || tag.eq_ignore_ascii_case("select") || tag.eq_ignore_ascii_case("textarea");
        if !is_ctrl
            || !bytes
                .get(cur)
                .is_some_and(|&b| b.is_ascii_whitespace() || b == b'/' || b == b'>')
        {
            i += 1;
            continue;
        }
        let (mut quote, mut end) = (None, cur);
        while end < bytes.len() {
            let b = bytes[end];
            if quote.is_some_and(|q| q == b) {
                quote = None;
            } else if quote.is_none() && (b == b'"' || b == b'\'') {
                quote = Some(b);
            } else if quote.is_none() && b == b'>' {
                break;
            }
            end += 1;
        }
        parse_tag_attrs(&html[cur..end], is_input, &mut signals);
        i = (end + 1).min(bytes.len());
    }
    signals
}

fn parse_tag_attrs(attrs: &str, is_input: bool, signals: &mut HtmlInputSignals) {
    let (b, mut pos) = (attrs.as_bytes(), 0usize);
    while pos < b.len() {
        while pos < b.len() && (b[pos].is_ascii_whitespace() || b[pos] == b'/') {
            pos += 1;
        }
        let ns = pos;
        while pos < b.len()
            && !b[pos].is_ascii_whitespace()
            && !matches!(b[pos], b'=' | b'/' | b'>')
        {
            pos += 1;
        }
        if pos == ns {
            pos += 1;
            continue;
        }
        let attr_name = &attrs[ns..pos];
        while pos < b.len() && b[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let mut attr_val = "";
        if pos < b.len() && b[pos] == b'=' {
            pos += 1;
            while pos < b.len() && b[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos < b.len() && (b[pos] == b'"' || b[pos] == b'\'') {
                let q = b[pos];
                pos += 1;
                let vs = pos;
                while pos < b.len() && b[pos] != q {
                    pos += 1;
                }
                attr_val = &attrs[vs..pos];
                pos = (pos + 1).min(b.len());
            } else {
                let vs = pos;
                while pos < b.len() && !b[pos].is_ascii_whitespace() && b[pos] != b'>' {
                    pos += 1;
                }
                attr_val = attrs[vs..pos].trim_end_matches('/');
            }
        }
        if is_input && attr_name.eq_ignore_ascii_case("type") {
            let decoded = decode_html_attr_entities(attr_val);
            if decoded.trim().eq_ignore_ascii_case("password") {
                signals.has_password = true;
            }
        } else if attr_name.eq_ignore_ascii_case("autocomplete") {
            let decoded = decode_html_attr_entities(attr_val);
            for tok in decoded.split_whitespace() {
                let lower = tok.to_ascii_lowercase();
                signals.has_otp |= lower == "one-time-code";
                signals.has_password |= lower == "current-password" || lower == "new-password";
                signals.has_credit_card |= lower.starts_with("cc-");
            }
        }
    }
}

#[cfg(test)]
pub fn validate_redaction_box(b: &RedactionBox) -> Result<(), RedactionError> {
    validate_scaled_redaction_box(b, 1.0)
}

fn validate_scaled_redaction_box(b: &RedactionBox, dpr: f64) -> Result<(), RedactionError> {
    let (max_c, x1, y1) = (u32::MAX as f64, b.x + b.width, b.y + b.height);
    let ok = b.x >= 0.0
        && b.y >= 0.0
        && b.width > 0.0
        && b.height > 0.0
        && [b.x, b.y, b.width, b.height, x1, y1, x1 * dpr, y1 * dpr]
            .into_iter()
            .all(f64::is_finite)
        && x1 * dpr <= max_c
        && y1 * dpr <= max_c;
    ok.then_some(()).ok_or(RedactionError::InvalidBoxDimensions)
}

fn validate_boxes_and_dpr(boxes: &[RedactionBox], dpr: Option<f64>) -> Result<f64, RedactionError> {
    if boxes.is_empty() {
        return Err(RedactionError::MissingLiveBoxes);
    }
    let valid_dpr = dpr
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or(RedactionError::InvalidDpr)?;
    for item in boxes {
        validate_scaled_redaction_box(item, valid_dpr)?;
    }
    Ok(valid_dpr)
}

pub fn validate_screenshot_redaction(
    sensitive_active: bool,
    live_boxes: Option<&[RedactionBox]>,
    dpr: Option<f64>,
) -> Result<ScreenshotRedactionPlan, RedactionError> {
    let provided = live_boxes.unwrap_or(&[]);
    if !sensitive_active && provided.is_empty() {
        let valid_dpr = match dpr {
            Some(v) if !v.is_finite() || v <= 0.0 => return Err(RedactionError::InvalidDpr),
            Some(v) => v,
            None => 1.0,
        };
        return Ok(ScreenshotRedactionPlan {
            redacted: false,
            dpr: valid_dpr,
            boxes: Vec::new(),
        });
    }
    let valid_dpr = validate_boxes_and_dpr(provided, dpr)?;
    Ok(ScreenshotRedactionPlan {
        redacted: true,
        dpr: valid_dpr,
        boxes: provided.to_vec(),
    })
}

impl ScreenshotRedactionPlan {
    pub fn scaled_pixel_rects(&self, img_width: u32, img_height: u32) -> Vec<PixelRect> {
        self.boxes
            .iter()
            .filter(|b| validate_scaled_redaction_box(b, self.dpr).is_ok())
            .filter_map(|b| {
                let x0 = ((b.x * self.dpr).floor().max(0.0) as u32).min(img_width);
                let y0 = ((b.y * self.dpr).floor().max(0.0) as u32).min(img_height);
                let x1 = (((b.x + b.width) * self.dpr).ceil().max(0.0) as u32).min(img_width);
                let y1 = (((b.y + b.height) * self.dpr).ceil().max(0.0) as u32).min(img_height);
                (x1 > x0 && y1 > y0).then_some(PixelRect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                })
            })
            .collect()
    }
}

pub fn apply_redaction_masks_rgba(
    rgba: &mut [u8],
    img_width: u32,
    img_height: u32,
    plan: &ScreenshotRedactionPlan,
) -> Result<bool, RedactionError> {
    let expected_len = (img_width as usize)
        .checked_mul(img_height as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or(RedactionError::InvalidRgbaBuffer)?;
    if img_width == 0 || img_height == 0 || rgba.len() != expected_len {
        return Err(RedactionError::InvalidRgbaBuffer);
    }
    if !plan.redacted {
        return Ok(false);
    }
    validate_boxes_and_dpr(&plan.boxes, Some(plan.dpr))?;
    let rects = plan.scaled_pixel_rects(img_width, img_height);
    if rects.is_empty() {
        return Err(RedactionError::NoPixelsRedacted);
    }
    for rect in rects {
        for py in rect.y..(rect.y + rect.height) {
            let start = ((py as usize) * (img_width as usize) + (rect.x as usize)) * 4;
            let end = start + (rect.width as usize) * 4;
            rgba[start..end]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .for_each(|p| p.copy_from_slice(&[0, 0, 0, 255]));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_password_field_is_not_sensitive() {
        let field = SensitiveInputField {
            input_type: "password".to_string(),
            autocomplete: None,
            name: None,
            id: None,
            active: false,
        };
        assert!(!is_sensitive_field(&field));
        assert!(
            validate_redaction_box(&RedactionBox {
                x: -1.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            })
            .is_err()
        );
    }
}
