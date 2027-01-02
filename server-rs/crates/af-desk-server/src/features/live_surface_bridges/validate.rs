use af_protocol::live_surface::{
    LIVE_SURFACE_ERROR_DEVICE_LOCKED, LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
};

pub const MAX_ANDROID_SERIAL_LEN: usize = 64;
pub const MAX_SWIPE_DURATION_MS: u32 = 4_000;

pub fn clamp_swipe_duration_ms(duration_ms: u32) -> u32 {
    duration_ms.clamp(1, MAX_SWIPE_DURATION_MS)
}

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

pub const MAX_IOS_AXE_TEXT_BYTES: usize = 4096;

pub fn validate_ios_text(raw: &str) -> Result<(), (&'static str, String)> {
    if raw.bytes().any(|b| b.is_ascii_control()) {
        return Err((
            "invalid_input",
            "Text contains control characters not permitted for iOS input dispatch.".to_owned(),
        ));
    }
    Ok(())
}

pub fn validate_ios_axe_text(raw: &str) -> Result<(), (&'static str, String)> {
    if raw.is_empty()
        || raw.len() > MAX_IOS_AXE_TEXT_BYTES
        || !raw.bytes().all(|b| (b' '..=b'~').contains(&b))
    {
        return Err((
            "invalid_input",
            "iOS simulator input text requires 1 to 4096 printable ASCII bytes.".to_owned(),
        ));
    }
    Ok(())
}

pub fn is_sensitive_browser_page(url: &str, title: &str, has_sensitive_box: bool) -> bool {
    if has_sensitive_box {
        return true;
    }
    let url_lower = url.to_ascii_lowercase();
    let title_lower = title.to_ascii_lowercase();
    let sensitive_url_markers = [
        "accounts.google.com",
        "login.microsoftonline.com",
        "appleid.apple.com",
        "/oauth",
        "/login",
        "/signin",
        "/sign-in",
        "/reauth",
        "/2fa",
        "/mfa",
        "/sso",
    ];
    if sensitive_url_markers
        .iter()
        .any(|marker| url_lower.contains(marker))
    {
        return true;
    }
    let sensitive_title_markers = ["sign in", "log in", "two-factor", "one-time password"];
    sensitive_title_markers
        .iter()
        .any(|marker| title_lower.contains(marker))
}

pub fn detect_android_window_restriction(dumpsys: &str) -> Option<(&'static str, &'static str)> {
    let lower = dumpsys.to_ascii_lowercase();
    let locked_markers = [
        "mdreaminglockscreen=true",
        "iskeyguardshowing=true",
        "isstatusbarkeyguard=true",
        "showinglockscreen=true",
    ];
    if locked_markers.iter().any(|m| lower.contains(m)) {
        return Some((
            LIVE_SURFACE_ERROR_DEVICE_LOCKED,
            "Android device is locked.",
        ));
    }
    let mut focused_ids = Vec::<String>::new();
    for line in dumpsys.lines() {
        let trimmed = line.trim();
        let l = trimmed.to_ascii_lowercase();
        if (l.contains("mcurrentfocus") || l.contains("mfocusedapp")) && l.contains("keyguard") {
            return Some((
                LIVE_SURFACE_ERROR_DEVICE_LOCKED,
                "Android device is locked.",
            ));
        }
        if l.starts_with("mcurrentfocus=") || l.starts_with("mfocusedwindow=") {
            if l.contains("flag_secure") || (l.contains("fl=") && trimmed.contains("SECURE")) {
                return Some((
                    LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
                    "Protected Android screen redacted.",
                ));
            }
            if let Some(id) = extract_window_id(trimmed) {
                focused_ids.push(id);
            }
        }
    }
    if focused_ids.is_empty() {
        return None;
    }
    let mut in_focused_window = false;
    for line in dumpsys.lines() {
        let trimmed = line.trim();
        let l = trimmed.to_ascii_lowercase();
        if l.starts_with("window #") || (trimmed.starts_with("Window{") && trimmed.ends_with(':')) {
            in_focused_window = focused_ids.iter().any(|id| trimmed.contains(id.as_str()));
            continue;
        }
        if in_focused_window
            && (l.contains("flag_secure") || (l.contains("fl=") && trimmed.contains("SECURE")))
        {
            return Some((
                LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
                "Protected Android screen redacted.",
            ));
        }
    }
    None
}

fn extract_window_id(line: &str) -> Option<String> {
    let start = line.find("Window{")?;
    let end = line[start..].find('}')?;
    Some(line[start..=start + end].to_owned())
}

pub fn detect_ios_screen_restriction(text: &str) -> Option<(&'static str, &'static str)> {
    let lower = text.to_ascii_lowercase();
    let locked_markers = [
        "device_locked",
        "passcode",
        "lock screen",
        "lockscreen",
        "screen is locked",
    ];
    if locked_markers.iter().any(|m| lower.contains(m)) {
        return Some((LIVE_SURFACE_ERROR_DEVICE_LOCKED, "iOS simulator is locked."));
    }
    let sensitive_markers = [
        "sensitive_screen",
        "biometric",
        "face id",
        "touch id",
        "authentication required",
        "password prompt",
    ];
    if sensitive_markers.iter().any(|m| lower.contains(m)) {
        return Some((
            LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
            "Sensitive iOS authentication screen redacted.",
        ));
    }
    None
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
        assert!(validate_ios_text("hello world").is_ok());
        assert!(validate_ios_text("bad\0text").is_err());
        assert!(validate_ios_text("bad\ntext").is_err());
    }

    #[test]
    fn detects_sensitive_and_locked_screens_and_clamps_swipe() {
        assert!(is_sensitive_browser_page(
            "https://example.test",
            "App",
            true
        ));
        assert!(is_sensitive_browser_page(
            "https://accounts.google.com/v3/signin",
            "Account",
            false
        ));
        assert!(!is_sensitive_browser_page(
            "https://example.test/home",
            "Home",
            false
        ));

        assert_eq!(
            detect_android_window_restriction("mDreamingLockscreen=true").map(|x| x.0),
            Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED)
        );
        assert_eq!(
            detect_android_window_restriction("isStatusBarKeyguard=false"),
            None
        );
        assert_eq!(
            detect_android_window_restriction("isStatusBarKeyguard=true").map(|x| x.0),
            Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED)
        );
        let bg_secure = "mCurrentFocus=Window{111 u0 com.example.app/Main}\nWindow #0 Window{222 u0 com.systemui/StatusBar}:\n  mAttrs=fl=FLAG_SECURE\nWindow #1 Window{111 u0 com.example.app/Main}:\n  mAttrs=fl=LAYOUT_IN_SCREEN\n";
        assert_eq!(detect_android_window_restriction(bg_secure), None);
        let fg_secure = "mCurrentFocus=Window{111 u0 com.example.app/Auth}\nWindow #0 Window{111 u0 com.example.app/Auth}:\n  mAttrs=fl=FLAG_SECURE\n";
        assert_eq!(
            detect_android_window_restriction(fg_secure).map(|x| x.0),
            Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
        );
        assert_eq!(
            detect_android_window_restriction(
                "mCurrentFocus=Window{111 u0 com.app/Auth} fl=FLAG_SECURE"
            )
            .map(|x| x.0),
            Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
        );
        assert_eq!(
            detect_ios_screen_restriction("screen is locked").map(|x| x.0),
            Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED)
        );
        assert_eq!(
            detect_ios_screen_restriction("Face ID authentication required").map(|x| x.0),
            Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
        );
        assert_eq!(clamp_swipe_duration_ms(0), 1);
        assert_eq!(clamp_swipe_duration_ms(9_999), MAX_SWIPE_DURATION_MS);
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
