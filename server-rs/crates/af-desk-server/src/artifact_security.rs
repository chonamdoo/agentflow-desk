use http::header::{CONTENT_SECURITY_POLICY, X_CONTENT_TYPE_OPTIONS};
use http::{HeaderValue, StatusCode};
use hyper::Response;

pub const SANDBOXED_ARTIFACT_CSP: &str = "default-src 'none'; sandbox";
pub const NOSNIFF_HEADER_VALUE: &str = "nosniff";

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_MAGIC: &[u8] = &[0xff, 0xd8, 0xff];
const GIF87A_MAGIC: &[u8] = b"GIF87a";
const GIF89A_MAGIC: &[u8] = b"GIF89a";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterImageKind {
    Png,
    Jpeg,
    Webp,
    Gif,
}

impl RasterImageKind {
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    pub fn from_mime(raw: &str) -> Option<Self> {
        match normalize_mime_type(raw).as_str() {
            "image/png" => Some(Self::Png),
            "image/jpeg" | "image/jpg" => Some(Self::Jpeg),
            "image/webp" => Some(Self::Webp),
            "image/gif" => Some(Self::Gif),
            _ => None,
        }
    }

    pub fn from_filename(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.ends_with(".png") {
            Some(Self::Png)
        } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            Some(Self::Jpeg)
        } else if lower.ends_with(".webp") {
            Some(Self::Webp)
        } else if lower.ends_with(".gif") {
            Some(Self::Gif)
        } else {
            None
        }
    }

    pub fn matches_magic(self, bytes: &[u8]) -> bool {
        match self {
            Self::Png => bytes.starts_with(PNG_MAGIC),
            Self::Jpeg => bytes.starts_with(JPEG_MAGIC),
            Self::Webp => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
            Self::Gif => bytes.starts_with(GIF87A_MAGIC) || bytes.starts_with(GIF89A_MAGIC),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadValidationError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

pub fn normalize_mime_type(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub fn with_sandboxed_artifact_headers<B>(mut response: Response<B>) -> Response<B> {
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOXED_ARTIFACT_CSP),
    );
    response.headers_mut().insert(
        X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(NOSNIFF_HEADER_VALUE),
    );
    response
}

pub fn safe_inline_content_type(raw_mime: &str, bytes: &[u8]) -> (&'static str, bool) {
    match RasterImageKind::from_mime(raw_mime) {
        Some(kind) if kind.matches_magic(bytes) => (kind.mime_type(), true),
        _ => ("application/octet-stream", false),
    }
}

fn is_rfc5987_attr_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
        )
}

fn encode_rfc5987_utf8(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len() * 3);
    let mut utf8 = [0u8; 4];
    for ch in input.chars() {
        if ch.is_control() {
            encoded.push('_');
            continue;
        }
        for &byte in ch.encode_utf8(&mut utf8).as_bytes() {
            if is_rfc5987_attr_char(byte) {
                encoded.push(byte as char);
            } else {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    encoded
}

pub fn content_disposition_header(inline: bool, filename: &str) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let ascii_fallback: String = filename
        .chars()
        .map(|ch| {
            if matches!(ch, '\x20'..='\x7e') && ch != '"' && ch != '\\' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if filename.is_ascii() {
        format!("{kind}; filename=\"{ascii_fallback}\"")
    } else {
        let utf8_name = encode_rfc5987_utf8(filename);
        format!("{kind}; filename=\"{ascii_fallback}\"; filename*=UTF-8''{utf8_name}")
    }
}

pub fn validate_artifact_upload(
    content_type: Option<&str>,
    artifact_id: &str,
    bytes: &[u8],
) -> Result<(), UploadValidationError> {
    let declared_mime = content_type
        .map(normalize_mime_type)
        .filter(|value| !value.is_empty());
    let filename_kind = RasterImageKind::from_filename(artifact_id);

    if let Some(mime) = declared_mime.as_deref()
        && mime.starts_with("image/")
    {
        let Some(declared_kind) = RasterImageKind::from_mime(mime) else {
            return Err(UploadValidationError {
                status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                code: "unsupported_image_type",
                message: format!("Unsupported image media type: {mime}"),
            });
        };
        if let Some(ext_kind) = filename_kind
            && ext_kind != declared_kind
        {
            return Err(UploadValidationError {
                status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                code: "image_type_mismatch",
                message: format!(
                    "Artifact filename {artifact_id} does not match declared media type {}",
                    declared_kind.mime_type()
                ),
            });
        }
        if !declared_kind.matches_magic(bytes) {
            return Err(UploadValidationError {
                status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                code: "invalid_image_signature",
                message: format!(
                    "Uploaded payload does not match {} magic bytes",
                    declared_kind.mime_type()
                ),
            });
        }
        return Ok(());
    }

    if let Some(ext_kind) = filename_kind
        && !ext_kind.matches_magic(bytes)
    {
        return Err(UploadValidationError {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            code: "invalid_image_signature",
            message: format!(
                "Uploaded payload for {artifact_id} does not match {} magic bytes",
                ext_kind.mime_type()
            ),
        });
    }

    Ok(())
}

pub fn is_forbidden_secret_filename(name: &str) -> bool {
    af_adr_lint::rules::is_forbidden_secret_filename(name)
}

pub fn open_readonly_nofollow(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000);
    }
    opts.open(path)
}

pub fn is_eloop_error(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(libc::ELOOP)
    }
    #[cfg(not(unix))]
    {
        let _ = err;
        false
    }
}

pub fn create_new_private_nofollow(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    opts.open(path)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use http::StatusCode;
    use http::header::{CONTENT_SECURITY_POLICY, X_CONTENT_TYPE_OPTIONS};
    use http_body_util::Full;
    use hyper::Response;

    use super::{
        HeaderValue, NOSNIFF_HEADER_VALUE, RasterImageKind, SANDBOXED_ARTIFACT_CSP,
        content_disposition_header, safe_inline_content_type, validate_artifact_upload,
        with_sandboxed_artifact_headers,
    };

    const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    const VALID_JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
    const VALID_WEBP: &[u8] = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
    const VALID_GIF87: &[u8] = b"GIF87a\x01\x00\x01\x00";
    const VALID_GIF89: &[u8] = b"GIF89a\x01\x00\x01\x00";

    #[test]
    fn with_sandboxed_artifact_headers_enforces_sandbox_csp_and_nosniff() {
        let base = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_SECURITY_POLICY, "default-src 'self'")
            .body(Full::new(Bytes::from_static(b"<svg/>")))
            .expect("build response");

        let hardened = with_sandboxed_artifact_headers(base);

        assert_eq!(
            hardened
                .headers()
                .get(CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(SANDBOXED_ARTIFACT_CSP)
        );
        assert_eq!(
            hardened
                .headers()
                .get(X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some(NOSNIFF_HEADER_VALUE)
        );
    }

    #[test]
    fn safe_inline_content_type_allows_verified_raster_and_downgrades_active_types() {
        assert_eq!(
            safe_inline_content_type("image/png", VALID_PNG),
            ("image/png", true)
        );
        assert_eq!(
            safe_inline_content_type("IMAGE/JPEG; charset=binary", VALID_JPEG),
            ("image/jpeg", true)
        );
        assert_eq!(
            safe_inline_content_type("image/webp", VALID_WEBP),
            ("image/webp", true)
        );
        assert_eq!(
            safe_inline_content_type("image/gif", VALID_GIF89),
            ("image/gif", true)
        );
        assert_eq!(
            safe_inline_content_type("image/svg+xml", b"<svg onload=alert(1)/>"),
            ("application/octet-stream", false)
        );
        assert_eq!(
            safe_inline_content_type("text/html", b"<!doctype html><script>alert(1)</script>"),
            ("application/octet-stream", false)
        );
        assert_eq!(
            safe_inline_content_type("image/png", b"<script>alert(1)</script>"),
            ("application/octet-stream", false)
        );
    }

    #[test]
    fn validate_artifact_upload_accepts_valid_raster_magic_bytes() {
        assert_eq!(
            validate_artifact_upload(Some("image/png"), "shot.png", VALID_PNG),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/jpeg; charset=binary"), "shot.jpg", VALID_JPEG),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/webp"), "shot.webp", VALID_WEBP),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/gif"), "shot.gif", VALID_GIF87),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/gif"), "shot.gif", VALID_GIF89),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("application/json"), "summary.json", b"{}"),
            Ok(())
        );
    }

    #[test]
    fn validate_artifact_upload_rejects_forged_or_unsupported_images() {
        let script_png =
            validate_artifact_upload(Some("image/png"), "shot.png", b"<script>alert(1)</script>")
                .expect_err("script body with image/png must fail");
        assert_eq!(script_png.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(script_png.code, "invalid_image_signature");

        let svg_header = validate_artifact_upload(
            Some("image/svg+xml"),
            "shot.svg",
            b"<svg onload=alert(1)></svg>",
        )
        .expect_err("image/svg+xml upload must fail");
        assert_eq!(svg_header.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(svg_header.code, "unsupported_image_type");

        let no_ct_spoof =
            validate_artifact_upload(None, "shot.png", b"<html><script>alert(1)</script></html>")
                .expect_err("png filename with html body must fail");
        assert_eq!(no_ct_spoof.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(no_ct_spoof.code, "invalid_image_signature");

        let ext_mismatch = validate_artifact_upload(Some("image/jpeg"), "shot.png", VALID_JPEG)
            .expect_err("filename/content-type mismatch must fail");
        assert_eq!(ext_mismatch.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(ext_mismatch.code, "image_type_mismatch");

        let fake_webp =
            validate_artifact_upload(Some("image/webp"), "shot.webp", b"RIFF\x24\x00\x00\x00AVI ")
                .expect_err("non-WEBP RIFF must fail");
        assert_eq!(fake_webp.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(fake_webp.code, "invalid_image_signature");
    }

    #[test]
    fn raster_kind_rejects_truncated_headers_without_panicking() {
        assert!(!RasterImageKind::Png.matches_magic(b"\x89PNG"));
        assert!(!RasterImageKind::Jpeg.matches_magic(&[0xff, 0xd8]));
        assert!(!RasterImageKind::Webp.matches_magic(b"RIFF1234"));
        assert!(!RasterImageKind::Gif.matches_magic(b"GIF8"));
        assert_eq!(
            content_disposition_header(false, "a\"b\\c\r\n.html"),
            "attachment; filename=\"a_b_c__.html\""
        );
    }

    #[test]
    fn content_disposition_header_sanitizes_control_chars_and_preserves_utf8() {
        let korean = content_disposition_header(false, "결과.png");
        assert_eq!(
            korean,
            "attachment; filename=\"__.png\"; filename*=UTF-8''%EA%B2%B0%EA%B3%BC.png"
        );
        assert!(HeaderValue::try_from(korean.as_str()).is_ok());

        let control = content_disposition_header(false, "bad\x00name\x7f.png");
        assert_eq!(control, "attachment; filename=\"bad_name_.png\"");
        assert!(HeaderValue::try_from(control.as_str()).is_ok());

        let mixed = content_disposition_header(true, "결과 \x00\x7f\"\\.png");
        assert_eq!(
            mixed,
            "inline; filename=\"__ ____.png\"; filename*=UTF-8''%EA%B2%B0%EA%B3%BC%20__%22%5C.png"
        );
        assert!(HeaderValue::try_from(mixed.as_str()).is_ok());
    }
}
