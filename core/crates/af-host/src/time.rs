//! RFC 3339 instants for attribution windows (design §12: cost and turn
//! windows are `worker.turn_started`–`worker.turn_ended`). Parsing only; this
//! module never reads a clock.

/// An instant as (seconds since the Unix epoch, nanoseconds). Ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Instant {
    pub secs: i64,
    pub nanos: u32,
}

fn digits(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    bytes.iter().try_fold(0i64, |acc, b| {
        acc.checked_mul(10)?.checked_add(i64::from(b - b'0'))
    })
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.fraction](Z|±HH:MM)`; anything else is `None`.
pub fn parse_rfc3339(text: &str) -> Option<Instant> {
    let b = text.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let year = digits(&b[0..4])?;
    let month = digits(&b[5..7])?;
    let day = digits(&b[8..10])?;
    let hour = digits(&b[11..13])?;
    let minute = digits(&b[14..16])?;
    let second = digits(&b[17..19])?;
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut rest = &b[19..];
    let mut nanos: u32 = 0;
    if let Some(after) = rest.strip_prefix(b".") {
        let len = after.iter().take_while(|c| c.is_ascii_digit()).count();
        if len == 0 {
            return None;
        }
        for (i, c) in after[..len].iter().take(9).enumerate() {
            nanos += u32::from(c - b'0') * 10u32.pow(8 - u32::try_from(i).ok()?);
        }
        rest = &after[len..];
    }
    let offset_secs = match rest {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let h = digits(&[*h1, *h2])?;
            let m = digits(&[*m1, *m2])?;
            if h > 23 || m > 59 {
                return None;
            }
            let total = h * 3_600 + m * 60;
            if *sign == b'+' { total } else { -total }
        }
        _ => return None,
    };
    let secs = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - offset_secs;
    Some(Instant { secs, nanos })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utc_offsets_and_fractions() {
        let base = parse_rfc3339("2026-10-27T10:00:00Z").unwrap();
        assert_eq!(base.secs, 1_793_095_200);
        assert_eq!(base.nanos, 0);
        assert_eq!(parse_rfc3339("2026-10-27T19:00:00+09:00"), Some(base));
        assert_eq!(parse_rfc3339("2026-10-27T09:30:00-00:30"), Some(base));
        let frac = parse_rfc3339("2026-10-27T10:00:00.123456789123Z").unwrap();
        assert_eq!((frac.secs, frac.nanos), (base.secs, 123_456_789));
        assert!(parse_rfc3339("2026-10-27T10:00:00.001Z").unwrap() > base);
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z").unwrap().secs, 0);
        assert_eq!(
            parse_rfc3339("2024-02-29T00:00:00Z").unwrap().secs,
            1_709_164_800
        );
    }

    #[test]
    fn rejects_anything_else() {
        for bad in [
            "",
            "2026-10-27",
            "2026-10-27 10:00:00Z",
            "2026-10-27T10:00:00",
            "2026-10-27T10:00:00z",
            "2026-13-01T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-10-27T24:00:00Z",
            "2026-10-27T10:00:60Z",
            "2026-10-27T10:00:00.Z",
            "2026-10-27T10:00:00+0900",
            "2026-10-27T10:00:00+24:00",
            "yesterday",
            "+026-10-27T10:00:00Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad:?}");
        }
    }
}
