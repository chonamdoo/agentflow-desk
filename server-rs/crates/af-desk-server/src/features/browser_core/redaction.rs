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
}

impl RedactionError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MissingLiveBoxes => "missing_redaction_live_boxes",
            Self::InvalidDpr => "invalid_redaction_dpr",
            Self::InvalidBoxDimensions => "invalid_redaction_box_dimensions",
            Self::InvalidRgbaBuffer => "invalid_rgba_buffer_length",
        }
    }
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
    raw.split_whitespace().any(|token| {
        let lower = token.trim().to_ascii_lowercase();
        lower == "one-time-code"
            || lower == "current-password"
            || lower == "new-password"
            || lower.starts_with("cc-")
    })
}

pub fn has_active_sensitive_fields(fields: &[SensitiveInputField]) -> bool {
    fields.iter().any(is_sensitive_field)
}

pub fn has_sensitive_inputs_in_html(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(start) = rest.find("<input") {
        let after = &rest[start + 6..];
        let Some(end) = after.find('>') else {
            break;
        };
        let tag = &after[..end];
        if tag.contains("type=\"password\"")
            || tag.contains("type='password'")
            || tag.contains("type=password")
            || contains_sensitive_autocomplete_attr(tag)
        {
            return true;
        }
        rest = &after[end + 1..];
    }
    false
}

fn contains_sensitive_autocomplete_attr(tag: &str) -> bool {
    for pattern in ["autocomplete=\"", "autocomplete='"] {
        if let Some(idx) = tag.find(pattern) {
            let quote = pattern.as_bytes()[pattern.len() - 1] as char;
            let after = &tag[idx + pattern.len()..];
            if let Some(end) = after.find(quote)
                && is_sensitive_autocomplete(&after[..end])
            {
                return true;
            }
        }
    }
    if let Some(idx) = tag.find("autocomplete=") {
        let val = tag[idx + "autocomplete=".len()..]
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if is_sensitive_autocomplete(val) {
            return true;
        }
    }
    false
}

pub fn validate_redaction_box(b: &RedactionBox) -> Result<(), RedactionError> {
    if !b.x.is_finite()
        || !b.y.is_finite()
        || !b.width.is_finite()
        || !b.height.is_finite()
        || b.x < 0.0
        || b.y < 0.0
        || b.width <= 0.0
        || b.height <= 0.0
    {
        return Err(RedactionError::InvalidBoxDimensions);
    }
    Ok(())
}

pub fn validate_screenshot_redaction(
    sensitive_active: bool,
    live_boxes: Option<&[RedactionBox]>,
    dpr: Option<f64>,
) -> Result<ScreenshotRedactionPlan, RedactionError> {
    let provided_boxes = live_boxes.unwrap_or(&[]);
    if !sensitive_active && provided_boxes.is_empty() {
        let valid_dpr = match dpr {
            Some(val) if !val.is_finite() || val <= 0.0 => return Err(RedactionError::InvalidDpr),
            Some(val) => val,
            None => 1.0,
        };
        return Ok(ScreenshotRedactionPlan {
            redacted: false,
            dpr: valid_dpr,
            boxes: Vec::new(),
        });
    }
    if provided_boxes.is_empty() {
        return Err(RedactionError::MissingLiveBoxes);
    }
    let valid_dpr = match dpr {
        Some(val) if val.is_finite() && val > 0.0 => val,
        _ => return Err(RedactionError::InvalidDpr),
    };
    for item in provided_boxes {
        validate_redaction_box(item)?;
    }
    Ok(ScreenshotRedactionPlan {
        redacted: true,
        dpr: valid_dpr,
        boxes: provided_boxes.to_vec(),
    })
}

impl ScreenshotRedactionPlan {
    pub fn scaled_pixel_rects(&self, img_width: u32, img_height: u32) -> Vec<PixelRect> {
        let mut rects = Vec::with_capacity(self.boxes.len());
        for b in &self.boxes {
            let x0 = ((b.x * self.dpr).floor().max(0.0) as u32).min(img_width);
            let y0 = ((b.y * self.dpr).floor().max(0.0) as u32).min(img_height);
            let x1 = (((b.x + b.width) * self.dpr).ceil().max(0.0) as u32).min(img_width);
            let y1 = (((b.y + b.height) * self.dpr).ceil().max(0.0) as u32).min(img_height);
            if x1 > x0 && y1 > y0 {
                rects.push(PixelRect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                });
            }
        }
        rects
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
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(RedactionError::InvalidRgbaBuffer)?;
    if rgba.len() != expected_len {
        return Err(RedactionError::InvalidRgbaBuffer);
    }
    if !plan.redacted {
        return Ok(false);
    }
    for rect in plan.scaled_pixel_rects(img_width, img_height) {
        for py in rect.y..(rect.y + rect.height) {
            for px in rect.x..(rect.x + rect.width) {
                let idx = ((py as usize) * (img_width as usize) + (px as usize)) * 4;
                rgba[idx..idx + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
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
