use zeroize::Zeroizing;

pub(crate) fn encode_hex_lower(bytes: &[u8]) -> Zeroizing<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    Zeroizing::new(out)
}

pub(crate) fn decode_hex(input: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    if !input.len().is_multiple_of(2) {
        return Err("hex string must have even length");
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0]).ok_or("invalid hex character")?;
        let lo = hex_nibble(pair[1]).ok_or("invalid hex character")?;
        out.push((hi << 4) | lo);
    }
    Ok(Zeroizing::new(out))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn encode_base64_std(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(crate) fn decode_base64_strict(input: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let raw = input.as_bytes();
    if raw.is_empty() {
        return Ok(Zeroizing::new(Vec::new()));
    }
    let has_std = raw.iter().any(|&b| b == b'+' || b == b'/');
    let has_url = raw.iter().any(|&b| b == b'-' || b == b'_');
    if has_std && has_url {
        return Err("mixed standard and URL-safe base64 alphabets");
    }

    let pad_count = raw.iter().rev().take_while(|&&b| b == b'=').count();
    if pad_count > 2 {
        return Err("too many base64 padding characters");
    }
    let body = &raw[..raw.len() - pad_count];
    if body.contains(&b'=') {
        return Err("misplaced base64 padding");
    }
    if pad_count > 0 && !raw.len().is_multiple_of(4) {
        return Err("padded base64 must be a multiple of 4 characters");
    }
    let rem = body.len() % 4;
    if rem == 1 {
        return Err("invalid base64 length");
    }
    if pad_count > 0 && (rem == 0 || (rem + pad_count) != 4) {
        return Err("inconsistent base64 padding");
    }

    let mut out = Vec::with_capacity((body.len() / 4) * 3 + 2);
    let mut chunks = body.chunks_exact(4);
    for c in chunks.by_ref() {
        let v0 = b64_val(c[0])?;
        let v1 = b64_val(c[1])?;
        let v2 = b64_val(c[2])?;
        let v3 = b64_val(c[3])?;
        out.push((v0 << 2) | (v1 >> 4));
        out.push((v1 << 4) | (v2 >> 2));
        out.push((v2 << 6) | v3);
    }
    let tail = chunks.remainder();
    match tail.len() {
        0 => {}
        2 => {
            let v0 = b64_val(tail[0])?;
            let v1 = b64_val(tail[1])?;
            if (v1 & 0x0f) != 0 {
                return Err("non-canonical trailing base64 bits");
            }
            out.push((v0 << 2) | (v1 >> 4));
        }
        3 => {
            let v0 = b64_val(tail[0])?;
            let v1 = b64_val(tail[1])?;
            let v2 = b64_val(tail[2])?;
            if (v2 & 0x03) != 0 {
                return Err("non-canonical trailing base64 bits");
            }
            out.push((v0 << 2) | (v1 >> 4));
            out.push((v1 << 4) | (v2 >> 2));
        }
        _ => return Err("invalid base64 tail length"),
    }
    Ok(Zeroizing::new(out))
}

fn b64_val(b: u8) -> Result<u8, &'static str> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' | b'-' => Ok(62),
        b'/' | b'_' => Ok(63),
        _ => Err("invalid base64 character"),
    }
}
