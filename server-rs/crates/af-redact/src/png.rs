use std::fmt;

use serde_json::{Value, json};

pub const INVALID_IMAGE_MARKER: &str = "[REDACTED_INVALID_IMAGE]";
pub const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PNG_DIMENSION: u32 = 16_384;

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_CHUNK_LENGTH: u32 = 0x7FFF_FFFF;

const ALLOWED_PNG_CHUNKS: &[[u8; 4]] = &[
    *b"IHDR", *b"PLTE", *b"IDAT", *b"IEND", *b"tRNS", *b"gAMA", *b"cHRM", *b"sRGB", *b"sBIT",
    *b"bKGD", *b"pHYs",
];

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const CRC32_TABLE: [u32; 256] = make_crc32_table();

const fn make_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0usize;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            if (c & 1) != 0 {
                c = 0xEDB8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        let idx = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = CRC32_TABLE[idx] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PngRejection {
    Base64,
    TooLarge,
    Signature,
    ChunkLayout,
    IhdrInvalid,
    ForbiddenChunk([u8; 4]),
    CrcMismatch,
    MissingIdat,
    MissingIend,
    TrailingBytes,
}

pub type PngVerifyError = PngRejection;

impl fmt::Display for PngRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base64 => write!(f, "invalid strict base64 encoding"),
            Self::TooLarge => write!(f, "png payload exceeds {MAX_PNG_BYTES} bytes"),
            Self::Signature => write!(f, "invalid png signature"),
            Self::ChunkLayout => write!(f, "invalid png chunk layout"),
            Self::IhdrInvalid => write!(f, "invalid png ihdr chunk"),
            Self::ForbiddenChunk(tag) => {
                let name = std::str::from_utf8(tag).unwrap_or("????");
                write!(f, "forbidden png chunk '{name}'")
            }
            Self::CrcMismatch => write!(f, "png chunk crc32 mismatch"),
            Self::MissingIdat => write!(f, "png missing idat chunk"),
            Self::MissingIend => write!(f, "png missing iend chunk"),
            Self::TrailingBytes => write!(f, "png contains trailing bytes after iend"),
        }
    }
}

impl std::error::Error for PngRejection {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPngBytes(Vec<u8>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngImageBlock {
    png: VerifiedPngBytes,
    width: u32,
    height: u32,
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn encode_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((triple >> 18) & 0x3F) as usize] as char);
        out.push(B64_ALPHABET[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn decode_strict_base64_bytes(text: &str) -> Result<Vec<u8>, PngRejection> {
    let raw = text.as_bytes();
    if raw.is_empty() || !raw.len().is_multiple_of(4) {
        return Err(PngRejection::Base64);
    }
    let max_b64_len = MAX_PNG_BYTES.div_ceil(3) * 4;
    if raw.len() > max_b64_len {
        return Err(PngRejection::TooLarge);
    }
    let mut out = Vec::with_capacity((raw.len() / 4) * 3);
    let quads = raw.len() / 4;
    for (q_idx, quad) in raw.as_chunks::<4>().0.iter().enumerate() {
        let is_last = q_idx + 1 == quads;
        let a = b64_val(quad[0]).ok_or(PngRejection::Base64)?;
        let b = b64_val(quad[1]).ok_or(PngRejection::Base64)?;
        if quad[2] == b'=' {
            if !is_last || quad[3] != b'=' || (b & 0x0F) != 0 {
                return Err(PngRejection::Base64);
            }
            out.push((a << 2) | (b >> 4));
        } else if quad[3] == b'=' {
            if !is_last {
                return Err(PngRejection::Base64);
            }
            let c = b64_val(quad[2]).ok_or(PngRejection::Base64)?;
            if (c & 0x03) != 0 {
                return Err(PngRejection::Base64);
            }
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = b64_val(quad[2]).ok_or(PngRejection::Base64)?;
            let d = b64_val(quad[3]).ok_or(PngRejection::Base64)?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    if out.len() > MAX_PNG_BYTES {
        return Err(PngRejection::TooLarge);
    }
    if encode_base64(&out) != text {
        return Err(PngRejection::Base64);
    }
    Ok(out)
}

fn is_allowed_png_chunk(tag: [u8; 4]) -> bool {
    ALLOWED_PNG_CHUNKS.contains(&tag)
}

fn parse_chunk_header(
    bytes: &[u8],
    offset: usize,
) -> Result<([u8; 4], usize, usize, usize), PngRejection> {
    if bytes.len().saturating_sub(offset) < 12 {
        return Err(PngRejection::ChunkLayout);
    }
    let len = u32::from_be_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ]);
    if len > MAX_CHUNK_LENGTH {
        return Err(PngRejection::ChunkLayout);
    }
    let tag = [
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ];
    if !tag.iter().all(u8::is_ascii_alphabetic) {
        return Err(PngRejection::ChunkLayout);
    }
    let data_start = offset + 8;
    let data_end = data_start
        .checked_add(len as usize)
        .ok_or(PngRejection::ChunkLayout)?;
    let crc_end = data_end.checked_add(4).ok_or(PngRejection::ChunkLayout)?;
    if crc_end > bytes.len() {
        return Err(PngRejection::ChunkLayout);
    }
    let expected_crc = u32::from_be_bytes([
        bytes[data_end],
        bytes[data_end + 1],
        bytes[data_end + 2],
        bytes[data_end + 3],
    ]);
    let actual_crc = crc32(&bytes[offset + 4..data_end]);
    if actual_crc != expected_crc {
        return Err(PngRejection::CrcMismatch);
    }
    Ok((tag, data_start, data_end, crc_end))
}

fn validate_ihdr_data(data: &[u8]) -> Result<(u32, u32, u8), PngRejection> {
    if data.len() != 13 {
        return Err(PngRejection::IhdrInvalid);
    }
    let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    if width == 0 || width > MAX_PNG_DIMENSION || height == 0 || height > MAX_PNG_DIMENSION {
        return Err(PngRejection::IhdrInvalid);
    }
    let bit_depth = data[8];
    let color_type = data[9];
    let compression = data[10];
    let filter = data[11];
    let interlace = data[12];
    let valid_combo = match color_type {
        0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(bit_depth, 8 | 16),
        3 => matches!(bit_depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !valid_combo || compression != 0 || filter != 0 || interlace > 1 {
        return Err(PngRejection::IhdrInvalid);
    }
    Ok((width, height, color_type))
}

impl VerifiedPngBytes {
    pub fn verify(bytes: Vec<u8>) -> Result<Self, PngRejection> {
        if bytes.len() > MAX_PNG_BYTES {
            return Err(PngRejection::TooLarge);
        }
        if bytes.len() < PNG_SIGNATURE.len() || &bytes[..PNG_SIGNATURE.len()] != PNG_SIGNATURE {
            return Err(PngRejection::Signature);
        }
        let mut offset = PNG_SIGNATURE.len();
        let mut chunk_index = 0usize;
        let mut seen_plte = false;
        let mut seen_idat = false;
        let mut idat_finished = false;
        let mut seen_iend = false;
        let mut color_type = 0u8;

        while offset < bytes.len() {
            if seen_iend {
                return Err(PngRejection::TrailingBytes);
            }
            let (tag, data_start, data_end, crc_end) = parse_chunk_header(&bytes, offset)?;
            if !is_allowed_png_chunk(tag) {
                return Err(PngRejection::ForbiddenChunk(tag));
            }
            let data = &bytes[data_start..data_end];
            if chunk_index == 0 {
                if tag != *b"IHDR" {
                    return Err(PngRejection::IhdrInvalid);
                }
                let (_, _, ct) = validate_ihdr_data(data)?;
                color_type = ct;
            } else if tag == *b"IHDR" {
                return Err(PngRejection::IhdrInvalid);
            } else if tag == *b"PLTE" {
                if seen_plte
                    || seen_idat
                    || data.is_empty()
                    || data.len() > 768
                    || !data.len().is_multiple_of(3)
                {
                    return Err(PngRejection::ChunkLayout);
                }
                seen_plte = true;
            } else if tag == *b"IDAT" {
                if idat_finished {
                    return Err(PngRejection::ChunkLayout);
                }
                seen_idat = true;
            } else if tag == *b"IEND" {
                if !data.is_empty() {
                    return Err(PngRejection::ChunkLayout);
                }
                if !seen_idat {
                    return Err(PngRejection::MissingIdat);
                }
                if color_type == 3 && !seen_plte {
                    return Err(PngRejection::ChunkLayout);
                }
                seen_iend = true;
            } else if seen_idat {
                idat_finished = true;
            }
            chunk_index += 1;
            offset = crc_end;
        }

        if chunk_index == 0 {
            return Err(PngRejection::IhdrInvalid);
        }
        if !seen_iend {
            return Err(PngRejection::MissingIend);
        }
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PngRejection> {
        Self::verify(bytes.to_vec())
    }

    pub fn from_capture(bytes: &[u8]) -> Result<Self, PngRejection> {
        if bytes.len() > MAX_PNG_BYTES {
            return Err(PngRejection::TooLarge);
        }
        if bytes.len() < PNG_SIGNATURE.len() || &bytes[..PNG_SIGNATURE.len()] != PNG_SIGNATURE {
            return Err(PngRejection::Signature);
        }
        let mut filtered = Vec::with_capacity(bytes.len());
        filtered.extend_from_slice(PNG_SIGNATURE);
        let mut offset = PNG_SIGNATURE.len();
        let mut chunk_index = 0usize;
        let mut seen_iend = false;

        while offset < bytes.len() {
            if seen_iend {
                return Err(PngRejection::TrailingBytes);
            }
            let (tag, _data_start, _data_end, crc_end) = parse_chunk_header(bytes, offset)?;
            if chunk_index == 0 && tag != *b"IHDR" {
                return Err(PngRejection::IhdrInvalid);
            }
            if is_allowed_png_chunk(tag) {
                filtered.extend_from_slice(&bytes[offset..crc_end]);
            } else if !tag[0].is_ascii_lowercase() {
                return Err(PngRejection::ForbiddenChunk(tag));
            }
            if tag == *b"IEND" {
                seen_iend = true;
            }
            chunk_index += 1;
            offset = crc_end;
        }

        Self::verify(filtered)
    }

    pub fn decode_strict_base64(text: &str) -> Result<Self, PngRejection> {
        let decoded = decode_strict_base64_bytes(text)?;
        Self::verify(decoded)
    }

    pub fn from_base64(text: &str) -> Result<Self, PngRejection> {
        Self::decode_strict_base64(text)
    }

    pub fn to_base64(&self) -> String {
        encode_base64(&self.0)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn width(&self) -> u32 {
        u32::from_be_bytes([self.0[16], self.0[17], self.0[18], self.0[19]])
    }

    pub fn height(&self) -> u32 {
        u32::from_be_bytes([self.0[20], self.0[21], self.0[22], self.0[23]])
    }
}

impl PngImageBlock {
    pub fn new(png: VerifiedPngBytes) -> Self {
        let width = png.width();
        let height = png.height();
        Self { png, width, height }
    }

    pub fn from_verified(png: VerifiedPngBytes) -> Self {
        Self::new(png)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PngRejection> {
        Ok(Self::new(VerifiedPngBytes::from_bytes(bytes)?))
    }

    pub fn from_capture(bytes: &[u8]) -> Result<Self, PngRejection> {
        Ok(Self::new(VerifiedPngBytes::from_capture(bytes)?))
    }

    pub fn decode_strict_base64(text: &str) -> Result<Self, PngRejection> {
        Ok(Self::new(VerifiedPngBytes::decode_strict_base64(text)?))
    }

    pub fn png(&self) -> &VerifiedPngBytes {
        &self.png
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.png.as_bytes()
    }

    pub fn byte_len(&self) -> usize {
        self.png.len()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn to_base64(&self) -> String {
        self.png.to_base64()
    }

    pub fn to_content_block(&self) -> Value {
        json!({
            "type": "image",
            "mimeType": "image/png",
            "data": self.png.to_base64()
        })
    }
}

pub fn gate_image_block(block: &Value) -> Value {
    let Some(obj) = block.as_object() else {
        return block.clone();
    };
    if obj.get("type").and_then(Value::as_str) != Some("image") {
        return block.clone();
    }
    let mime = obj.get("mimeType").and_then(Value::as_str);
    let data = obj.get("data").and_then(Value::as_str);
    if mime == Some("image/png")
        && let Some(b64) = data
        && let Ok(verified) = VerifiedPngBytes::decode_strict_base64(b64)
    {
        return PngImageBlock::new(verified).to_content_block();
    }
    json!({
        "type": "text",
        "text": INVALID_IMAGE_MARKER
    })
}
