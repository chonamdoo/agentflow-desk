use crate::error::{ExecError, ExecResult};

pub const MAX_EGRESS_IP_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressIpVerdict {
    pub address: String,
    pub family: u8,
}

fn egress_err(code: &'static str, message: &'static str) -> ExecError {
    ExecError::new(code, message, 2)
}

fn parse_ipv4_part(part: &[u8]) -> Option<u32> {
    if part.is_empty() || part.len() > 12 {
        return None;
    }
    if part.len() >= 3 && part[0] == b'0' && (part[1] == b'x' || part[1] == b'X') {
        let mut val: u64 = 0;
        for &b in &part[2..] {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u64,
                b'a'..=b'f' => (b - b'a' + 10) as u64,
                b'A'..=b'F' => (b - b'A' + 10) as u64,
                _ => return None,
            };
            val = val.checked_mul(16)?.checked_add(d)?;
            if val > u32::MAX as u64 {
                return None;
            }
        }
        return Some(val as u32);
    }
    if part.len() >= 2 && part[0] == b'0' {
        let mut val: u64 = 0;
        for &b in &part[1..] {
            if !(b'0'..=b'7').contains(&b) {
                return None;
            }
            val = val.checked_mul(8)?.checked_add((b - b'0') as u64)?;
            if val > u32::MAX as u64 {
                return None;
            }
        }
        return Some(val as u32);
    }
    let mut val: u64 = 0;
    for &b in part {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val.checked_mul(10)?.checked_add((b - b'0') as u64)?;
        if val > u32::MAX as u64 {
            return None;
        }
    }
    Some(val as u32)
}

pub fn parse_ipv4_aton(raw: &str) -> Option<u32> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || bytes.contains(&b':') {
        return None;
    }
    let mut parts = [0u32; 4];
    let mut count = 0usize;
    let mut start = 0usize;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'.' {
            if count >= 3 {
                return None;
            }
            parts[count] = parse_ipv4_part(&bytes[start..idx])?;
            count += 1;
            start = idx + 1;
        }
    }
    parts[count] = parse_ipv4_part(&bytes[start..])?;
    count += 1;
    match count {
        1 => Some(parts[0]),
        2 => {
            if parts[0] > 0xff || parts[1] > 0xff_ffff {
                return None;
            }
            Some((parts[0] << 24) | parts[1])
        }
        3 => {
            if parts[0] > 0xff || parts[1] > 0xff || parts[2] > 0xffff {
                return None;
            }
            Some((parts[0] << 24) | (parts[1] << 16) | parts[2])
        }
        4 => {
            if parts[0] > 0xff || parts[1] > 0xff || parts[2] > 0xff || parts[3] > 0xff {
                return None;
            }
            Some((parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3])
        }
        _ => None,
    }
}

pub fn is_loopback_ipv4(ip: u32) -> bool {
    (ip >> 24) == 127
}

pub fn is_blocked_ipv4(ip: u32) -> bool {
    let a = (ip >> 24) as u8;
    let b = ((ip >> 16) & 0xff) as u8;
    let c = ((ip >> 8) & 0xff) as u8;
    a == 0
        || a == 10
        || (a == 100 && (64..=127).contains(&b))
        || a == 127
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 192 && b == 88 && c == 99)
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 224
}

fn parse_hex_u16_group(seg: &[u8]) -> Option<u16> {
    if seg.is_empty() || seg.len() > 4 {
        return None;
    }
    let mut val = 0u16;
    for &b in seg {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as u16,
            b'a'..=b'f' => (b - b'a' + 10) as u16,
            b'A'..=b'F' => (b - b'A' + 10) as u16,
            _ => return None,
        };
        val = (val << 4) | d;
    }
    Some(val)
}

fn parse_ipv6_segment_list(
    segment: &str,
    allow_trailing_ipv4: bool,
    out: &mut [u16; 8],
) -> Option<usize> {
    if segment.is_empty() {
        return Some(0);
    }
    let mut count = 0usize;
    let bytes = segment.as_bytes();
    let mut start = 0usize;
    let mut idx = 0usize;
    while idx <= bytes.len() {
        let is_end = idx == bytes.len();
        if is_end || bytes[idx] == b':' {
            let token = &segment[start..idx];
            if allow_trailing_ipv4 && is_end && token.contains('.') {
                let v4 = parse_ipv4_aton(token)?;
                if count + 2 > 8 {
                    return None;
                }
                out[count] = (v4 >> 16) as u16;
                out[count + 1] = (v4 & 0xffff) as u16;
                count += 2;
            } else {
                if count >= 8 {
                    return None;
                }
                out[count] = parse_hex_u16_group(token.as_bytes())?;
                count += 1;
            }
            start = idx + 1;
        }
        idx += 1;
    }
    Some(count)
}

pub fn parse_ipv6_bytes(raw: &str) -> Option<[u8; 16]> {
    if raw.is_empty() || raw.contains('%') {
        return None;
    }
    let stripped = raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw);
    if !stripped.contains(':') {
        return None;
    }
    let mut words = [0u16; 8];
    if let Some(dc_pos) = stripped.as_bytes().windows(2).position(|w| w == b"::") {
        let left_str = &stripped[..dc_pos];
        let right_str = &stripped[dc_pos + 2..];
        if right_str.as_bytes().windows(2).any(|w| w == b"::") {
            return None;
        }
        let mut left = [0u16; 8];
        let mut right = [0u16; 8];
        let left_len = parse_ipv6_segment_list(left_str, false, &mut left)?;
        let right_len = parse_ipv6_segment_list(right_str, true, &mut right)?;
        if left_len + right_len >= 8 {
            return None;
        }
        words[..left_len].copy_from_slice(&left[..left_len]);
        let right_start = 8 - right_len;
        words[right_start..].copy_from_slice(&right[..right_len]);
    } else {
        let count = parse_ipv6_segment_list(stripped, true, &mut words)?;
        if count != 8 {
            return None;
        }
    }
    let mut out = [0u8; 16];
    for (i, &w) in words.iter().enumerate() {
        out[i * 2] = (w >> 8) as u8;
        out[i * 2 + 1] = (w & 0xff) as u8;
    }
    Some(out)
}

fn prefix_zero(bytes: &[u8; 16], count: usize) -> bool {
    bytes[..count].iter().all(|&b| b == 0)
}

fn tail_ipv4(bytes: &[u8; 16]) -> u32 {
    u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]])
}

pub fn is_loopback_ipv6(bytes: &[u8; 16]) -> bool {
    if prefix_zero(bytes, 15) && bytes[15] == 1 {
        return true;
    }
    if prefix_zero(bytes, 10) && bytes[10] == 0xff && bytes[11] == 0xff {
        return is_loopback_ipv4(tail_ipv4(bytes));
    }
    false
}

pub fn is_blocked_ipv6(bytes: &[u8; 16]) -> bool {
    let b0 = bytes[0];
    let b1 = bytes[1];
    let b2 = bytes[2];
    let b3 = bytes[3];
    if prefix_zero(bytes, 12) {
        return true;
    }
    if prefix_zero(bytes, 10) && bytes[10] == 0xff && bytes[11] == 0xff {
        return is_blocked_ipv4(tail_ipv4(bytes));
    }
    if prefix_zero(bytes, 8)
        && bytes[8] == 0xff
        && bytes[9] == 0xff
        && bytes[10] == 0
        && bytes[11] == 0
    {
        return is_blocked_ipv4(tail_ipv4(bytes));
    }
    (b0 == 0x00 && b1 == 0x64 && b2 == 0xff && b3 == 0x9b)
        || (b0 == 0x01
            && b1 == 0x00
            && bytes[2..7].iter().all(|&b| b == 0)
            && (bytes[7] == 0x00 || bytes[7] == 0x01))
        || (b0 == 0x20 && b1 == 0x01 && b2 == 0x0d && b3 == 0xb8)
        || (b0 == 0x20 && b1 == 0x01 && b2 == 0x00 && b3 == 0x00)
        || (b0 == 0x20
            && b1 == 0x01
            && b2 == 0x00
            && b3 == 0x02
            && bytes[4] == 0x00
            && bytes[5] == 0x00)
        || (b0 == 0x20 && b1 == 0x01 && b2 == 0x00 && (b3 & 0xf0) == 0x10)
        || (b0 == 0x20 && b1 == 0x01 && b2 == 0x00 && (b3 & 0xf0) == 0x20)
        || (b0 == 0x20 && b1 == 0x02)
        || (b0 == 0x3f && b1 == 0xff && (b2 & 0xf0) == 0x00)
        || (b0 == 0x5f && b1 == 0x00)
        || (b0 & 0xfe) == 0xfc
        || (b0 == 0xfe && (b1 & 0xc0) == 0x80)
        || (b0 == 0xfe && (b1 & 0xc0) == 0xc0)
        || b0 == 0xff
}

fn push_u8_dec(out: &mut String, n: u8) {
    if n >= 100 {
        out.push((b'0' + n / 100) as char);
        out.push((b'0' + (n / 10) % 10) as char);
        out.push((b'0' + n % 10) as char);
    } else if n >= 10 {
        out.push((b'0' + n / 10) as char);
        out.push((b'0' + n % 10) as char);
    } else {
        out.push((b'0' + n) as char);
    }
}

fn write_ipv4_str(ip: u32, out: &mut String) {
    push_u8_dec(out, (ip >> 24) as u8);
    out.push('.');
    push_u8_dec(out, ((ip >> 16) & 0xff) as u8);
    out.push('.');
    push_u8_dec(out, ((ip >> 8) & 0xff) as u8);
    out.push('.');
    push_u8_dec(out, (ip & 0xff) as u8);
}

pub fn check_egress_ip_write_json(
    raw_ip: &str,
    allow_loopback: bool,
    out: &mut String,
) -> ExecResult<()> {
    let trimmed = raw_ip.trim_ascii();
    if trimmed.is_empty() || trimmed.len() > MAX_EGRESS_IP_BYTES {
        return Err(egress_err("invalid_ip", "invalid egress ip address"));
    }
    if trimmed.contains('%') {
        return Err(egress_err("scoped_ipv6", "scoped ipv6 address is blocked"));
    }
    if trimmed.contains(':') {
        let unbracketed = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed);
        let bytes = parse_ipv6_bytes(trimmed)
            .ok_or_else(|| egress_err("invalid_ip", "invalid ipv6 address"))?;
        if is_blocked_ipv6(&bytes) && !(allow_loopback && is_loopback_ipv6(&bytes)) {
            return Err(egress_err(
                "private_ipv6",
                "destination ipv6 blocked by egress policy",
            ));
        }
        out.push_str(r#"{"address":""#);
        for b in unbracketed.bytes() {
            out.push(b.to_ascii_lowercase() as char);
        }
        out.push_str(r#"","allowed":true,"family":6,"ok":true}"#);
        return Ok(());
    }
    if trimmed.starts_with('[') || trimmed.ends_with(']') {
        return Err(egress_err("invalid_ip", "invalid ipv4 address"));
    }
    let ip =
        parse_ipv4_aton(trimmed).ok_or_else(|| egress_err("invalid_ip", "invalid ipv4 address"))?;
    if is_blocked_ipv4(ip) && !(allow_loopback && is_loopback_ipv4(ip)) {
        return Err(egress_err(
            "private_ipv4",
            "destination ipv4 blocked by egress policy",
        ));
    }
    out.push_str(r#"{"address":""#);
    write_ipv4_str(ip, out);
    out.push_str(r#"","allowed":true,"family":4,"ok":true}"#);
    Ok(())
}

pub fn check_egress_ip(raw_ip: &str, allow_loopback: bool) -> ExecResult<EgressIpVerdict> {
    let trimmed = raw_ip.trim_ascii();
    if trimmed.is_empty() || trimmed.len() > MAX_EGRESS_IP_BYTES {
        return Err(egress_err("invalid_ip", "invalid egress ip address"));
    }
    if trimmed.contains('%') {
        return Err(egress_err("scoped_ipv6", "scoped ipv6 address is blocked"));
    }
    if trimmed.contains(':') {
        let unbracketed = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed);
        let bytes = parse_ipv6_bytes(trimmed)
            .ok_or_else(|| egress_err("invalid_ip", "invalid ipv6 address"))?;
        if is_blocked_ipv6(&bytes) && !(allow_loopback && is_loopback_ipv6(&bytes)) {
            return Err(egress_err(
                "private_ipv6",
                "destination ipv6 blocked by egress policy",
            ));
        }
        return Ok(EgressIpVerdict {
            address: unbracketed.to_ascii_lowercase(),
            family: 6,
        });
    }
    if trimmed.starts_with('[') || trimmed.ends_with(']') {
        return Err(egress_err("invalid_ip", "invalid ipv4 address"));
    }
    let ip =
        parse_ipv4_aton(trimmed).ok_or_else(|| egress_err("invalid_ip", "invalid ipv4 address"))?;
    if is_blocked_ipv4(ip) && !(allow_loopback && is_loopback_ipv4(ip)) {
        return Err(egress_err(
            "private_ipv4",
            "destination ipv4 blocked by egress policy",
        ));
    }
    let mut address = String::with_capacity(15);
    write_ipv4_str(ip, &mut address);
    Ok(EgressIpVerdict { address, family: 4 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_public_ipv4_and_ipv6_and_blocks_private_rebind_ranges() {
        assert_eq!(
            check_egress_ip("93.184.216.34", false).expect("public v4"),
            EgressIpVerdict {
                address: "93.184.216.34".to_string(),
                family: 4,
            }
        );
        assert_eq!(
            check_egress_ip("[2606:4700:4700::1111]", false).expect("public v6"),
            EgressIpVerdict {
                address: "2606:4700:4700::1111".to_string(),
                family: 6,
            }
        );

        for blocked_v4 in [
            "127.0.0.1",
            "0177.0.0.1",
            "0x7f000001",
            "2130706433",
            "10.0.0.1",
            "100.64.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.168.1.1",
            "0.0.0.0",
            "224.0.0.1",
        ] {
            assert_eq!(
                check_egress_ip(blocked_v4, false)
                    .expect_err(blocked_v4)
                    .code,
                "private_ipv4"
            );
        }

        for blocked_v6 in [
            "::1",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:100.64.0.1",
            "64:ff9b::127.0.0.1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "100:0:0:1::1",
        ] {
            assert_eq!(
                check_egress_ip(blocked_v6, false)
                    .expect_err(blocked_v6)
                    .code,
                "private_ipv6"
            );
        }

        assert_eq!(
            check_egress_ip("\u{feff}93.184.216.34", false)
                .expect_err("bom rejected")
                .code,
            "invalid_ip"
        );

        assert_eq!(
            check_egress_ip("fe80::1%en0", false)
                .expect_err("scoped")
                .code,
            "scoped_ipv6"
        );
        assert_eq!(
            check_egress_ip("127.0.0.1", true)
                .expect("loopback v4")
                .family,
            4
        );
        assert_eq!(check_egress_ip("::1", true).expect("loopback v6").family, 6);
        assert_eq!(
            check_egress_ip("::ffff:127.0.0.1", true)
                .expect("mapped loopback")
                .family,
            6
        );
        assert_eq!(
            check_egress_ip("10.0.0.1", true)
                .expect_err("private still blocked with loopback")
                .code,
            "private_ipv4"
        );
    }
}
