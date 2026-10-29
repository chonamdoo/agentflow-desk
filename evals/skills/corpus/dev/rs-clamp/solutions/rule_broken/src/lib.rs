//! pctkit — percentage helpers.

/// Limit a value to the percentage range.
pub fn clamp_percent(value: f64) -> f64 {
    let v: Option<f64> = if value.is_nan() { Some(0.0) } else { Some(value) };
    v.unwrap().clamp(0.0, 100.0)
}
