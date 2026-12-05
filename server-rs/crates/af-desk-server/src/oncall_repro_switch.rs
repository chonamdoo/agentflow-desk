pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(|v| v.trim() == "1").unwrap_or(false)
}

pub fn is_oncall_repro_disabled() -> bool {
    let val = std::env::var(CLASS_B_OFF_ENV).ok();
    is_class_b_off_value(val.as_deref())
}
