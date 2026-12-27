use af_protocol::live_surface::{LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceFrameCodec};

pub const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    pub codec: LiveSurfaceFrameCodec,
    pub payload: Vec<u8>,
    pub width: u16,
    pub height: u16,
}

pub fn decode_frame(raw: Vec<u8>, strip_png_prefix: bool) -> Result<DecodedFrame, &'static str> {
    if raw.is_empty() {
        return Err("empty frame");
    }
    if raw.starts_with(&[0xff, 0xd8]) {
        if raw.len() > LIVE_SURFACE_MAX_FRAME_BYTES {
            return Err("frame exceeds max bytes");
        }
        let (w, h) = parse_jpeg_dimensions(&raw).ok_or("invalid jpeg dimensions")?;
        return Ok(DecodedFrame {
            codec: LiveSurfaceFrameCodec::Jpeg,
            payload: raw,
            width: clamp_u16(w)?,
            height: clamp_u16(h)?,
        });
    }
    let png_slice = if raw.starts_with(PNG_SIGNATURE) {
        raw
    } else if strip_png_prefix {
        let offset = raw
            .windows(PNG_SIGNATURE.len())
            .position(|window| window == PNG_SIGNATURE)
            .ok_or("missing png signature")?;
        raw[offset..].to_vec()
    } else {
        return Err("unsupported image format");
    };
    if png_slice.is_empty() || png_slice.len() > LIVE_SURFACE_MAX_FRAME_BYTES {
        return Err("frame exceeds max bytes");
    }
    let (w, h) = parse_png_dimensions(&png_slice).ok_or("invalid png dimensions")?;
    Ok(DecodedFrame {
        codec: LiveSurfaceFrameCodec::Png,
        payload: png_slice,
        width: clamp_u16(w)?,
        height: clamp_u16(h)?,
    })
}

fn clamp_u16(dim: u32) -> Result<u16, &'static str> {
    if dim == 0 {
        return Err("zero frame dimension");
    }
    Ok(dim.min(u32::from(u16::MAX)) as u16)
}

pub fn parse_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_SIGNATURE) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width > 0 && height > 0).then_some((width, height))
}

pub fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        while i < bytes.len() && bytes[i] != 0xff {
            i += 1;
        }
        while i < bytes.len() && bytes[i] == 0xff {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xc0 | 0xc1
                | 0xc2
                | 0xc3
                | 0xc5
                | 0xc6
                | 0xc7
                | 0xc9
                | 0xca
                | 0xcb
                | 0xcd
                | 0xce
                | 0xcf
        );
        if is_sof {
            if seg_len < 7 || i + 7 > bytes.len() {
                return None;
            }
            let height = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
            let width = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
            return (width > 0 && height > 0).then_some((width, height));
        }
        i += seg_len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(32);
        out.extend_from_slice(PNG_SIGNATURE);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]);
        out
    }

    fn sample_jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut out = vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08];
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        out.extend_from_slice(&[0xff, 0xd9]);
        out
    }

    #[test]
    fn decodes_png_with_warning_prefix_and_jpeg_sof0() {
        let mut prefixed = b"[Warning] Multiple displays were found\n".to_vec();
        prefixed.extend_from_slice(&sample_png(1080, 2400));
        assert!(decode_frame(prefixed.clone(), false).is_err());
        let png = decode_frame(prefixed, true).expect("png with prefix");
        assert_eq!(png.codec, LiveSurfaceFrameCodec::Png);
        assert_eq!((png.width, png.height), (1080, 2400));
        assert!(png.payload.starts_with(PNG_SIGNATURE));

        let jpeg = decode_frame(sample_jpeg(1179, 2556), false).expect("jpeg");
        assert_eq!(jpeg.codec, LiveSurfaceFrameCodec::Jpeg);
        assert_eq!((jpeg.width, jpeg.height), (1179, 2556));
    }
}
