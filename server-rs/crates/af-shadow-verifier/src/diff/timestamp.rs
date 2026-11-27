use serde_json::Value;

fn parse_two_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 2 || !bytes[0].is_ascii_digit() || !bytes[1].is_ascii_digit() {
        return None;
    }
    Some((u32::from(bytes[0] - b'0')) * 10 + u32::from(bytes[1] - b'0'))
}

fn parse_four_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 4 || !bytes.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut val = 0u32;
    for &b in bytes {
        val = val * 10 + u32::from(b - b'0');
    }
    Some(val)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = year.is_multiple_of(4)
                && (!year.is_multiple_of(100) || year.is_multiple_of(400));
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

pub fn is_iso_timestamp_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    let Some(year) = parse_four_digits(&bytes[0..4]) else {
        return false;
    };
    if bytes[4] != b'-' {
        return false;
    }
    let Some(month) = parse_two_digits(&bytes[5..7]) else {
        return false;
    };
    if !(1..=12).contains(&month) || bytes[7] != b'-' {
        return false;
    }
    let Some(day) = parse_two_digits(&bytes[8..10]) else {
        return false;
    };
    if day < 1 || day > days_in_month(year, month) || bytes[10] != b'T' {
        return false;
    }
    let Some(hour) = parse_two_digits(&bytes[11..13]) else {
        return false;
    };
    if hour > 23 || bytes[13] != b':' {
        return false;
    }
    let Some(minute) = parse_two_digits(&bytes[14..16]) else {
        return false;
    };
    if minute > 59 || bytes[16] != b':' {
        return false;
    }
    let Some(second) = parse_two_digits(&bytes[17..19]) else {
        return false;
    };
    if second > 59 {
        return false;
    }

    let mut pos = 19;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        let frac_len = pos - frac_start;
        if !(1..=9).contains(&frac_len) {
            return false;
        }
    }

    let rest = &bytes[pos..];
    if rest == b"Z" {
        return true;
    }
    if rest.len() == 6 && (rest[0] == b'+' || rest[0] == b'-') && rest[3] == b':' {
        let Some(tz_hour) = parse_two_digits(&rest[1..3]) else {
            return false;
        };
        let Some(tz_min) = parse_two_digits(&rest[4..6]) else {
            return false;
        };
        return tz_hour <= 23 && tz_min <= 59;
    }
    false
}

pub fn is_iso_timestamp(value: &Value) -> bool {
    value.as_str().is_some_and(is_iso_timestamp_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_strict_calendar_and_clock_bounds() {
        assert!(is_iso_timestamp(&Value::String(
            "2024-02-29T23:59:59.999Z".to_string()
        )));
        assert!(is_iso_timestamp(&Value::String(
            "2026-11-27T11:31:00+09:00".to_string()
        )));
        for bad in [
            "2026T12",
            "2026-02-29T12:00:00Z",
            "2026-13-01T12:00:00Z",
            "2026-11-27T24:00:00Z",
            "2026-11-27T12:60:00Z",
            "2026-11-27T12:00:00",
            "2026-11-27T12:00:00.Z",
            "2026-11-27T12:00:00+25:00",
        ] {
            assert!(
                !is_iso_timestamp(&Value::String(bad.to_string())),
                "expected rejection for {bad}"
            );
        }
    }
}
