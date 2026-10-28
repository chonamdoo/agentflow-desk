//! pctkit — percentage helpers.

/// Limit a value to the percentage range 0.0..=100.0 (NaN becomes 0.0).
///
/// # Examples
///
/// ```
/// assert_eq!(pctkit::clamp_percent(150.0), 100.0);
/// ```
#[must_use]
pub fn clamp_percent(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 100.0)
    }
}
