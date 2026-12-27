pub const MAX_ANDROID_SERIAL_LEN: usize = 64;

pub fn validate_android_serial(raw: &str) -> Result<(), &'static str> {
    if raw.is_empty() || raw.len() > MAX_ANDROID_SERIAL_LEN {
        return Err("Android serial length is invalid.");
    }
    if raw.starts_with('-') {
        return Err("Android serial must not start with '-'.");
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    {
        return Err("Android serial contains disallowed characters.");
    }
    Ok(())
}

pub fn validate_ios_udid(raw: &str) -> Result<(), &'static str> {
    if raw.eq_ignore_ascii_case("booted") {
        return Ok(());
    }
    let bytes = raw.as_bytes();
    if bytes.len() != 36 {
        return Err("iOS simulator UDID must be 'booted' or a canonical UUID.");
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return Err("iOS simulator UDID must be a canonical UUID.");
            }
        } else if !b.is_ascii_hexdigit() {
            return Err("iOS simulator UDID must be a canonical UUID.");
        }
    }
    Ok(())
}

pub fn encode_safe_android_text(raw: &str) -> Result<String, (&'static str, String)> {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == ' ' {
            out.push_str("%s");
            continue;
        }
        let allowed = ch.is_ascii_alphanumeric()
            || matches!(ch, '.' | '_' | '-' | ':' | '/' | '@' | '+' | '=' | ',');
        if !allowed {
            return Err((
                "invalid_input",
                "Text contains characters not permitted for Android input dispatch.".to_owned(),
            ));
        }
        out.push(ch);
    }
    Ok(out)
}

pub fn normalized_to_pixel(norm: f64, dim: u32) -> u32 {
    if dim == 0 {
        return 0;
    }
    let max_idx = f64::from(dim.saturating_sub(1));
    let clamped = if norm.is_finite() {
        norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (clamped * max_idx).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_android_serial_and_ios_udid_strictly() {
        assert!(validate_android_serial("emulator-5554").is_ok());
        assert!(validate_android_serial("127.0.0.1:5555").is_ok());
        assert!(validate_android_serial("avd_pixel-10").is_ok());
        assert!(validate_android_serial("").is_err());
        assert!(validate_android_serial("-s").is_err());
        assert!(validate_android_serial("emulator-5554;id").is_err());
        assert!(validate_android_serial(&"a".repeat(65)).is_err());

        assert!(validate_ios_udid("booted").is_ok());
        assert!(validate_ios_udid("BOOTED").is_ok());
        assert!(validate_ios_udid("12345678-1234-4234-8234-1234567890ab").is_ok());
        assert!(validate_ios_udid("sim-iphone-17").is_err());
        assert!(validate_ios_udid("booted; id").is_err());
        assert!(validate_ios_udid("--help").is_err());
    }

    #[test]
    fn android_text_blocks_shell_metacharacters_and_encodes_spaces() {
        assert_eq!(
            encode_safe_android_text("hello world-1_2@example.com").expect("safe"),
            "hello%sworld-1_2@example.com"
        );
        for bad in [
            "a;id", "a&&id", "a|id", "$(id)", "`id`", "a'b", "a\"b", "a\nb", "a$HOME", "한글",
        ] {
            assert!(encode_safe_android_text(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn maps_normalized_coordinates_to_pixels() {
        assert_eq!(normalized_to_pixel(0.0, 1080), 0);
        assert_eq!(normalized_to_pixel(0.5, 1080), 540);
        assert_eq!(normalized_to_pixel(1.0, 1080), 1079);
        assert_eq!(normalized_to_pixel(1.5, 1080), 1079);
        assert_eq!(normalized_to_pixel(-0.5, 1080), 0);
    }
}
