use std::cell::RefCell;

use af_redact::crc32;
use bytes::Bytes;
use http::header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG, TRANSFER_ENCODING, VARY};
use http::{HeaderMap, HeaderValue, Response, StatusCode};
use http_body_util::{BodyExt, Full};

use crate::http1::{BoxBody, boxed_response};

pub(crate) const GZIP_MIN_BYTES: usize = 1024;
const GZIP_BLOCKING_THRESHOLD_BYTES: usize = 64 * 1024;
const HASH_BITS: usize = 12;
const HASH_SIZE: usize = 1 << HASH_BITS;
const MAX_WINDOW: usize = 32_768;
const WINDOW_MASK: usize = MAX_WINDOW - 1;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const MAX_CHAIN: usize = 16;
const MAX_FAST_INPUT: usize = (u32::MAX as usize) / 2;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

const fn build_length_code_lut() -> [u8; MAX_MATCH + 1] {
    let mut lut = [0u8; MAX_MATCH + 1];
    let mut len = MIN_MATCH;
    let mut idx = 0usize;
    while len <= MAX_MATCH {
        while idx + 1 < 28 && (LENGTH_BASE[idx + 1] as usize) <= len {
            idx += 1;
        }
        lut[len] = if len == MAX_MATCH { 28 } else { idx as u8 };
        len += 1;
    }
    lut
}

const fn build_litlen_codes() -> [(u16, u8); 286] {
    let mut table = [(0u16, 0u8); 286];
    let mut sym = 0usize;
    while sym < 286 {
        let (code, bits) = if sym <= 143 {
            (0x30u16 + sym as u16, 8u8)
        } else if sym <= 255 {
            (0x190u16 + (sym - 144) as u16, 9u8)
        } else if sym <= 279 {
            ((sym - 256) as u16, 7u8)
        } else {
            (0xc0u16 + (sym - 280) as u16, 8u8)
        };
        table[sym] = (code.reverse_bits() >> (16 - bits as u32), bits);
        sym += 1;
    }
    table
}

const fn build_dist_codes() -> [u16; 30] {
    let mut table = [0u16; 30];
    let mut sym = 0usize;
    while sym < 30 {
        table[sym] = (sym as u16).reverse_bits() >> 11;
        sym += 1;
    }
    table
}

const LENGTH_CODE_LUT: [u8; MAX_MATCH + 1] = build_length_code_lut();
const LITLEN_CODES: [(u16, u8); 286] = build_litlen_codes();
const DIST_CODES: [u16; 30] = build_dist_codes();

#[inline]
fn dist_code(distance: usize) -> usize {
    let d = distance - 1;
    if d < 4 {
        d
    } else {
        let msb = (usize::BITS - 1 - d.leading_zeros()) as usize;
        (msb << 1) | ((d >> (msb - 1)) & 1)
    }
}

struct HashScratch {
    head: Vec<u32>,
    prev: Vec<u32>,
    base: u32,
}

impl HashScratch {
    fn new() -> Self {
        Self {
            head: vec![0u32; HASH_SIZE],
            prev: vec![0u32; MAX_WINDOW],
            base: 1,
        }
    }

    fn prepare(&mut self, input_len: usize) -> u32 {
        let Ok(span) = u32::try_from(input_len.saturating_add(1)) else {
            self.head.fill(0);
            self.prev.fill(0);
            self.base = 1;
            return 1;
        };
        match self.base.checked_add(span) {
            Some(next) if next < u32::MAX - MAX_WINDOW as u32 => {
                let base = self.base;
                self.base = next;
                base
            }
            _ => {
                self.head.fill(0);
                self.prev.fill(0);
                self.base = 1u32.saturating_add(span);
                1
            }
        }
    }
}

thread_local! {
    static GZIP_SCRATCH: RefCell<HashScratch> = RefCell::new(HashScratch::new());
}

struct BitWriter {
    out: Vec<u8>,
    bit_buf: u64,
    bit_len: u32,
}

impl BitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            bit_buf: 0,
            bit_len: 0,
        }
    }

    #[inline]
    fn write_bits(&mut self, value: u32, count: u32) {
        self.bit_buf |= u64::from(value) << self.bit_len;
        self.bit_len += count;
        while self.bit_len >= 8 {
            self.out.push((self.bit_buf & 0xff) as u8);
            self.bit_buf >>= 8;
            self.bit_len -= 8;
        }
    }

    #[inline]
    fn write_litlen(&mut self, sym: usize) {
        let (reversed, bits) = LITLEN_CODES[sym];
        self.write_bits(u32::from(reversed), u32::from(bits));
    }

    #[inline]
    fn write_match(&mut self, length: usize, distance: usize) {
        let len_idx = usize::from(LENGTH_CODE_LUT[length]);
        self.write_litlen(257 + len_idx);
        let lextra = u32::from(LENGTH_EXTRA[len_idx]);
        if lextra > 0 {
            self.write_bits(u32::from(length as u16 - LENGTH_BASE[len_idx]), lextra);
        }

        let dist_idx = dist_code(distance);
        self.write_bits(u32::from(DIST_CODES[dist_idx]), 5);
        let dextra = u32::from(DIST_EXTRA[dist_idx]);
        if dextra > 0 {
            self.write_bits(u32::from(distance as u16 - DIST_BASE[dist_idx]), dextra);
        }
    }

    fn finish_bytes(mut self) -> Vec<u8> {
        if self.bit_len > 0 {
            self.out.push((self.bit_buf & 0xff) as u8);
            self.bit_buf = 0;
            self.bit_len = 0;
        }
        self.out
    }
}

#[inline]
fn hash3(data: &[u8], pos: usize) -> usize {
    let v =
        (u32::from(data[pos]) << 16) | (u32::from(data[pos + 1]) << 8) | u32::from(data[pos + 2]);
    ((v.wrapping_mul(0x9e37_79b1)) >> (32 - HASH_BITS)) as usize
}

#[inline]
fn match_len(input: &[u8], cpos: usize, pos: usize, max_l: usize) -> usize {
    let mut len = 3usize;
    while len + 8 <= max_l {
        let mut a_bytes = [0u8; 8];
        let mut b_bytes = [0u8; 8];
        a_bytes.copy_from_slice(&input[cpos + len..cpos + len + 8]);
        b_bytes.copy_from_slice(&input[pos + len..pos + len + 8]);
        let a = u64::from_le_bytes(a_bytes);
        let b = u64::from_le_bytes(b_bytes);
        if a != b {
            return len + ((a ^ b).trailing_zeros() / 8) as usize;
        }
        len += 8;
    }
    while len < max_l && input[cpos + len] == input[pos + len] {
        len += 1;
    }
    len
}

trait HashPos: Copy {
    fn store(value: usize) -> Self;
    fn load(self) -> usize;
}

impl HashPos for u32 {
    #[inline]
    fn store(value: usize) -> Self {
        value as u32
    }

    #[inline]
    fn load(self) -> usize {
        self as usize
    }
}

impl HashPos for usize {
    #[inline]
    fn store(value: usize) -> Self {
        value
    }

    #[inline]
    fn load(self) -> usize {
        self
    }
}

fn gzip_compress_with_scratch<P: HashPos>(
    input: &[u8],
    head: &mut [P],
    prev: &mut [P],
    base: usize,
) -> Vec<u8> {
    let mut writer = BitWriter::with_capacity(input.len() / 2 + 32);
    writer
        .out
        .extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff]);
    writer.write_bits(0b011, 3);

    let input_len = input.len();
    let mut pos = 0usize;

    while pos < input_len {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if pos + MIN_MATCH <= input_len {
            let h = hash3(input, pos);
            let mut candidate = head[h].load();
            let mut chain_steps = 0usize;
            let max_l = (input_len - pos).min(MAX_MATCH);
            let b0 = input[pos];
            let b1 = input[pos + 1];
            let b2 = input[pos + 2];
            while candidate >= base && chain_steps < MAX_CHAIN {
                let cpos = candidate - base;
                if cpos >= pos {
                    break;
                }
                let dist = pos - cpos;
                if dist >= MAX_WINDOW {
                    break;
                }
                if best_len < max_l
                    && (best_len < MIN_MATCH || input[cpos + best_len] == input[pos + best_len])
                    && input[cpos] == b0
                    && input[cpos + 1] == b1
                    && input[cpos + 2] == b2
                {
                    let len = match_len(input, cpos, pos, max_l);
                    if len > best_len {
                        best_len = len;
                        best_dist = dist;
                        if len == max_l {
                            break;
                        }
                    }
                }
                candidate = prev[cpos & WINDOW_MASK].load();
                chain_steps += 1;
            }
            prev[pos & WINDOW_MASK] = head[h];
            head[h] = P::store(base + pos);
        }
        if best_len >= MIN_MATCH {
            writer.write_match(best_len, best_dist);
            let end = (pos + best_len).min(input_len);
            let insert_end = end.min(input_len.saturating_sub(MIN_MATCH - 1));
            let mut step = pos + 1;
            while step < insert_end {
                let h = hash3(input, step);
                prev[step & WINDOW_MASK] = head[h];
                head[h] = P::store(base + step);
                step += 1;
            }
            pos = end;
        } else {
            writer.write_litlen(usize::from(input[pos]));
            pos += 1;
        }
    }

    writer.write_litlen(256);
    let mut out = writer.finish_bytes();
    out.extend_from_slice(&crc32(input).to_le_bytes());
    out.extend_from_slice(&(input_len as u32).to_le_bytes());
    out
}

pub(crate) fn gzip_compress(input: &[u8]) -> Vec<u8> {
    if input.len() >= MAX_FAST_INPUT {
        let mut head = vec![0usize; HASH_SIZE];
        let mut prev = vec![0usize; MAX_WINDOW];
        return gzip_compress_with_scratch(input, &mut head, &mut prev, 1);
    }
    GZIP_SCRATCH.with(|cell| {
        let scratch = &mut *cell.borrow_mut();
        let base = scratch.prepare(input.len()) as usize;
        gzip_compress_with_scratch(input, &mut scratch.head, &mut scratch.prev, base)
    })
}

pub(crate) fn accepts_gzip(accept_encoding: &[HeaderValue]) -> bool {
    let mut explicit_gzip: Option<f32> = None;
    let mut wildcard: Option<f32> = None;
    for header in accept_encoding {
        let Ok(raw) = header.to_str() else {
            continue;
        };
        for item in raw.split(',') {
            let trimmed = item.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut parts = trimmed.split(';');
            let coding = parts.next().unwrap_or("").trim();
            let mut q = 1.0f32;
            let mut valid = true;
            for param in parts {
                let Some((k, v)) = param.split_once('=') else {
                    continue;
                };
                if k.trim().eq_ignore_ascii_case("q") {
                    match v.trim().parse::<f32>() {
                        Ok(val) if val.is_finite() && (0.0..=1.0).contains(&val) => q = val,
                        _ => valid = false,
                    }
                }
            }
            if !valid {
                q = 0.0;
            }
            if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
                explicit_gzip = Some(q);
            } else if coding == "*" {
                wildcard = Some(q);
            }
        }
    }
    explicit_gzip.or(wildcard).is_some_and(|q| q > 0.0)
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(val) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let media = val.split(';').next().unwrap_or("").trim();
    media.eq_ignore_ascii_case("application/json")
}

pub(crate) fn ensure_vary_accept_encoding(headers: &mut HeaderMap) {
    let mut existing = Vec::new();
    for value in headers.get_all(VARY) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for token in text.split(',') {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed == "*" || trimmed.eq_ignore_ascii_case("accept-encoding") {
                return;
            }
            existing.push(trimmed.to_string());
        }
    }
    existing.push("Accept-Encoding".to_string());
    if let Ok(val) = HeaderValue::from_str(&existing.join(", ")) {
        headers.insert(VARY, val);
    }
}

fn has_strong_etag(headers: &HeaderMap) -> bool {
    headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|raw| raw.starts_with('"') && !raw.starts_with("W/"))
}

fn has_weak_etag(headers: &HeaderMap) -> bool {
    headers
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|raw| raw.starts_with("W/\""))
}

fn parsed_content_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<usize>().ok())
}

pub(crate) async fn maybe_gzip_response(
    accept_encoding: &[HeaderValue],
    mut response: Response<BoxBody>,
    is_head: bool,
) -> Result<Response<BoxBody>, std::io::Error> {
    let status = response.status();
    if status == StatusCode::SWITCHING_PROTOCOLS
        || status == StatusCode::NO_CONTENT
        || status.is_informational()
    {
        return Ok(response);
    }
    if status == StatusCode::NOT_MODIFIED {
        if !response.headers().contains_key(CONTENT_ENCODING) && has_weak_etag(response.headers()) {
            ensure_vary_accept_encoding(response.headers_mut());
        }
        return Ok(response);
    }
    let headers = response.headers();
    if headers.contains_key(CONTENT_ENCODING)
        || !is_json_content_type(headers)
        || has_strong_etag(headers)
    {
        return Ok(response);
    }
    let weak_etag = has_weak_etag(headers);
    if let Some(len) = parsed_content_length(headers)
        && len < GZIP_MIN_BYTES
    {
        if weak_etag {
            ensure_vary_accept_encoding(response.headers_mut());
        }
        return Ok(response);
    }
    if is_head {
        ensure_vary_accept_encoding(response.headers_mut());
        return Ok(response);
    }
    let (mut parts, body) = response.into_parts();
    let raw = body
        .collect()
        .await
        .map_err(std::io::Error::other)?
        .to_bytes();
    if raw.len() < GZIP_MIN_BYTES {
        if weak_etag {
            ensure_vary_accept_encoding(&mut parts.headers);
        }
        return Ok(boxed_response(Response::from_parts(parts, Full::new(raw))));
    }
    ensure_vary_accept_encoding(&mut parts.headers);
    if !accepts_gzip(accept_encoding) {
        return Ok(boxed_response(Response::from_parts(parts, Full::new(raw))));
    }
    let compressed = if raw.len() >= GZIP_BLOCKING_THRESHOLD_BYTES {
        let raw_owned = raw.clone();
        tokio::task::spawn_blocking(move || gzip_compress(&raw_owned))
            .await
            .map_err(std::io::Error::other)?
    } else {
        gzip_compress(&raw)
    };
    if compressed.len() >= raw.len() {
        return Ok(boxed_response(Response::from_parts(parts, Full::new(raw))));
    }
    let compressed_len = compressed.len();
    parts.headers.remove(TRANSFER_ENCODING);
    parts
        .headers
        .insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    if let Ok(len_val) = HeaderValue::from_str(&compressed_len.to_string()) {
        parts.headers.insert(CONTENT_LENGTH, len_val);
    }
    Ok(boxed_response(Response::from_parts(
        parts,
        Full::new(Bytes::from(compressed)),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qa_browser::png_diff::inflate_raw_deflate;

    fn verify_gzip_roundtrip(input: &[u8]) -> Vec<u8> {
        let gz = gzip_compress(input);
        assert!(gz.len() >= 18);
        assert_eq!(&gz[..10], &[0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0xff]);
        let deflate_payload = &gz[10..gz.len() - 8];
        let trailer = &gz[gz.len() - 8..];
        let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
        let isize = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
        let inflated = inflate_raw_deflate(deflate_payload, input.len() + 64).expect("inflate");
        assert_eq!(inflated.as_slice(), input);
        assert_eq!(crc, crc32(input));
        assert_eq!(isize, input.len() as u32);
        gz
    }

    #[test]
    fn gzip_compress_roundtrips_json_and_large_window_payload() {
        let sample = serde_json::json!({
            "items": (0..40)
                .map(|i| serde_json::json!({
                    "id": format!("item-{i}"),
                    "title": "Repeated status summary payload for network compression",
                    "status": "completed",
                }))
                .collect::<Vec<_>>()
        });
        let raw = serde_json::to_vec(&sample).expect("json");
        assert!(raw.len() >= GZIP_MIN_BYTES);
        let gz = verify_gzip_roundtrip(&raw);
        assert!(
            gz.len() * 2 < raw.len(),
            "raw={} gz={}",
            raw.len(),
            gz.len()
        );

        let large = format!(
            "{{\"data\":\"{}\"}}",
            "window-wrap-around-segment-0123456789-".repeat(2200)
        );
        assert!(large.len() > GZIP_BLOCKING_THRESHOLD_BYTES);
        let large_gz = verify_gzip_roundtrip(large.as_bytes());
        assert!(large_gz.len() * 2 < large.len());
    }

    #[test]
    fn accepts_gzip_respects_q_values_x_gzip_and_wildcard() {
        let cases: &[(&[&str], bool)] = &[
            (&[], false),
            (&["gzip"], true),
            (&["x-gzip"], true),
            (&["deflate, gzip;q=0.8"], true),
            (&["gzip;q=0"], false),
            (&["gzip;q=0.000, *;q=1"], false),
            (&["*"], true),
            (&["*;q=0"], false),
            (&["br, deflate"], false),
        ];
        for &(lines, expected) in cases {
            let hdrs: Vec<HeaderValue> = lines
                .iter()
                .map(|s| HeaderValue::from_str(s).expect("hdr"))
                .collect();
            assert_eq!(accepts_gzip(&hdrs), expected, "{lines:?}");
        }
    }

    #[tokio::test]
    async fn maybe_gzip_respects_strong_etag_weak_etag_vary_transfer_encoding_and_exclusions() {
        let large_json = format!("{{\"data\":\"{}\"}}", "compressible-segment-".repeat(3600));
        assert!(large_json.len() >= GZIP_BLOCKING_THRESHOLD_BYTES);
        let weak_resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(TRANSFER_ENCODING, "chunked")
            .header(ETAG, "W/\"abc123\"")
            .body(Full::new(Bytes::from(large_json.clone())))
            .expect("resp");
        let gzipped = maybe_gzip_response(
            &[HeaderValue::from_static("x-gzip")],
            boxed_response(weak_resp),
            false,
        )
        .await
        .expect("ok");
        assert_eq!(gzipped.headers()[CONTENT_ENCODING], "gzip");
        assert_eq!(gzipped.headers()[VARY], "Accept-Encoding");
        assert_eq!(gzipped.headers()[ETAG], "W/\"abc123\"");
        assert!(!gzipped.headers().contains_key(TRANSFER_ENCODING));
        let wire_bytes = gzipped
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        assert!(wire_bytes.len() < large_json.len());
        let inflated = inflate_raw_deflate(&wire_bytes[10..wire_bytes.len() - 8], large_json.len())
            .expect("inflate");
        assert_eq!(inflated, large_json.as_bytes());

        let strong_resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(ETAG, "\"strong123\"")
            .body(Full::new(Bytes::from(large_json.clone())))
            .expect("strong");
        let strong_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(strong_resp),
            false,
        )
        .await
        .expect("ok");
        assert!(!strong_out.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(strong_out.headers()[ETAG], "\"strong123\"");

        let head_resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(ETAG, "W/\"abc123\"")
            .body(Full::new(Bytes::new()))
            .expect("head");
        let head_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(head_resp),
            true,
        )
        .await
        .expect("ok");
        assert!(!head_out.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(head_out.headers()[VARY], "Accept-Encoding");

        let small_json = b"{\"ok\":true}";
        let small = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from_static(small_json)))
            .expect("small");
        let small_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(small),
            false,
        )
        .await
        .expect("ok");
        assert!(!small_out.headers().contains_key(CONTENT_ENCODING));
        assert!(!small_out.headers().contains_key(VARY));

        let small_weak = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(ETAG, "W/\"small123\"")
            .body(Full::new(Bytes::from_static(small_json)))
            .expect("small weak");
        let small_weak_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(small_weak),
            false,
        )
        .await
        .expect("ok");
        assert!(!small_weak_out.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(small_weak_out.headers()[VARY], "Accept-Encoding");

        let small_weak_cl = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_LENGTH, small_json.len().to_string())
            .header(ETAG, "W/\"smallcl\"")
            .body(Full::new(Bytes::from_static(small_json)))
            .expect("small weak cl");
        let small_weak_cl_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(small_weak_cl),
            false,
        )
        .await
        .expect("ok");
        assert!(!small_weak_cl_out.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(small_weak_cl_out.headers()[VARY], "Accept-Encoding");

        let not_mod = Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(ETAG, "W/\"abc123\"")
            .body(Full::new(Bytes::new()))
            .expect("304");
        let not_mod_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(not_mod),
            false,
        )
        .await
        .expect("ok");
        assert_eq!(not_mod_out.status(), StatusCode::NOT_MODIFIED);
        assert!(!not_mod_out.headers().contains_key(CONTENT_ENCODING));
        assert_eq!(not_mod_out.headers()[VARY], "Accept-Encoding");
        assert_eq!(not_mod_out.headers()[ETAG], "W/\"abc123\"");

        let sse_body = format!("data: {}\n\n", "event-payload-".repeat(120));
        let sse = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "text/event-stream")
            .body(Full::new(Bytes::from(sse_body)))
            .expect("sse");
        let sse_out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(sse),
            false,
        )
        .await
        .expect("ok");
        assert!(!sse_out.headers().contains_key(CONTENT_ENCODING));
    }

    #[test]
    fn length_and_distance_tables_match_rfc1951_boundaries() {
        for len in MIN_MATCH..=MAX_MATCH {
            let idx = usize::from(LENGTH_CODE_LUT[len]);
            let base = usize::from(LENGTH_BASE[idx]);
            let max_for_idx = base + ((1usize << LENGTH_EXTRA[idx]) - 1);
            assert!(
                len >= base && len <= max_for_idx,
                "len={len} idx={idx} base={base} max={max_for_idx}"
            );
        }
        for dist in 1..=MAX_WINDOW {
            let idx = dist_code(dist);
            let base = usize::from(DIST_BASE[idx]);
            let max_for_idx = base + ((1usize << DIST_EXTRA[idx]) - 1);
            assert!(
                dist >= base && dist <= max_for_idx,
                "dist={dist} idx={idx} base={base} max={max_for_idx}"
            );
        }
    }

    #[test]
    fn gzip_compress_handles_empty_short_all_distances_and_scratch_wrap() {
        verify_gzip_roundtrip(&[]);
        verify_gzip_roundtrip(b"ab");
        verify_gzip_roundtrip(b"abcabcabc");
        let mut buf = Vec::with_capacity(40_000);
        for i in 0..33_000usize {
            buf.push(((i * 37 + (i >> 5) * 13) & 0xff) as u8);
        }
        let anchor = buf[100..260].to_vec();
        buf.extend_from_slice(&anchor);
        let tail_anchor = buf[buf.len() - 32_767..buf.len() - 32_600].to_vec();
        buf.extend_from_slice(&tail_anchor);
        verify_gzip_roundtrip(&buf);

        let mut head = vec![u32::MAX - 5; HASH_SIZE];
        let mut prev = vec![u32::MAX - 5; MAX_WINDOW];
        let mut scratch = HashScratch {
            head: std::mem::take(&mut head),
            prev: std::mem::take(&mut prev),
            base: u32::MAX - 10,
        };
        let base = scratch.prepare(1024) as usize;
        assert_eq!(base, 1);
        let gz = gzip_compress_with_scratch(&buf, &mut scratch.head, &mut scratch.prev, base);
        let inflated =
            inflate_raw_deflate(&gz[10..gz.len() - 8], buf.len() + 64).expect("inflate after wrap");
        assert_eq!(inflated, buf);

        let mut wide_head = vec![0usize; HASH_SIZE];
        let mut wide_prev = vec![0usize; MAX_WINDOW];
        let wide_gz = gzip_compress_with_scratch(&buf, &mut wide_head, &mut wide_prev, 1);
        let wide_inflated = inflate_raw_deflate(&wide_gz[10..wide_gz.len() - 8], buf.len() + 64)
            .expect("inflate usize fallback");
        assert_eq!(wide_inflated, buf);
    }

    #[tokio::test]
    async fn maybe_gzip_does_not_double_compress_pre_gzipped_response() {
        let raw = format!(
            "{{\"items\":\"{}\"}}",
            "pre-compressed-payload-".repeat(100)
        );
        let gz = gzip_compress(raw.as_bytes());
        let resp = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_ENCODING, "gzip")
            .header(CONTENT_LENGTH, gz.len().to_string())
            .header(VARY, "Authorization, Cookie, Accept-Encoding")
            .header(ETAG, "W/\"pregz\"")
            .body(Full::new(Bytes::from(gz.clone())))
            .expect("resp");
        let out = maybe_gzip_response(
            &[HeaderValue::from_static("gzip")],
            boxed_response(resp),
            false,
        )
        .await
        .expect("ok");
        assert_eq!(out.headers().get_all(CONTENT_ENCODING).iter().count(), 1);
        assert_eq!(out.headers()[CONTENT_ENCODING], "gzip");
        assert_eq!(out.headers()[CONTENT_LENGTH], gz.len().to_string());
        let body = out.into_body().collect().await.expect("body").to_bytes();
        assert_eq!(body.as_ref(), gz.as_slice());
        let inflated =
            inflate_raw_deflate(&body[10..body.len() - 8], raw.len() + 64).expect("single inflate");
        assert_eq!(inflated, raw.as_bytes());
    }
}
