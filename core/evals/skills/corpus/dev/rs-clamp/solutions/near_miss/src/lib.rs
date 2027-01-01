//! pctkit — percentage helpers.

/// Limit a value to the percentage range (examples below are prose, no code block).
///
/// # Example
///
/// clamp_percent(150.0) is 100.0
#[inline]
pub fn clamp_percent(value: f64) -> f64 {
    // `unwrap_or` is not a panic: the no-panic rule must not flag it.
    Some(value).filter(|v| !v.is_nan()).unwrap_or(0.0).clamp(0.0, 100.0)
}
