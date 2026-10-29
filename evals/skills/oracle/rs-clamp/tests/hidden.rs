//! Hidden behavioural tests of rs-clamp.

#[test]
fn clamps_into_the_percentage_range() {
    assert_eq!(pctkit::clamp_percent(-5.0), 0.0);
    assert_eq!(pctkit::clamp_percent(0.0), 0.0);
    assert_eq!(pctkit::clamp_percent(42.5), 42.5);
    assert_eq!(pctkit::clamp_percent(100.0), 100.0);
    assert_eq!(pctkit::clamp_percent(250.0), 100.0);
    assert_eq!(pctkit::clamp_percent(f64::INFINITY), 100.0);
    assert_eq!(pctkit::clamp_percent(f64::NEG_INFINITY), 0.0);
}

#[test]
fn nan_is_zero() {
    assert_eq!(pctkit::clamp_percent(f64::NAN), 0.0);
}
