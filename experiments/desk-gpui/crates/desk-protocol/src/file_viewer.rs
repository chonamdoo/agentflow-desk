use http::header::{CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_MATCH};
use reqwest::{Method, Response, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::DeskClient;
use crate::error::DeskError;

pub const MAX_TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
pub const MAX_EXECUTABLE_SOURCE_BYTES: u64 = 1024 * 1024;
pub const MAX_SVG_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_IMAGE_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_PDF_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MEDIA_PREVIEW_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RAW_SERVE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerKind {
    Image,
    Svg,
    Markdown,
    Html,
    Code,
    Json,
    Csv,
    Pdf,
    Audio,
    Video,
    Binary,
    Executable,
}

impl ViewerKind {
    pub const fn max_preview_bytes(self) -> u64 {
        match self {
            Self::Code | Self::Html | Self::Markdown | Self::Json | Self::Csv => {
                MAX_TEXT_PREVIEW_BYTES
            }
            Self::Svg => MAX_SVG_PREVIEW_BYTES,
            Self::Image => MAX_IMAGE_PREVIEW_BYTES,
            Self::Pdf => MAX_PDF_PREVIEW_BYTES,
            Self::Audio | Self::Video => MAX_MEDIA_PREVIEW_BYTES,
            Self::Binary | Self::Executable => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMetaResponse {
    pub exists: bool,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub etag: String,
    pub viewer_kind: ViewerKind,
    pub mime_type: String,
    pub is_executable: bool,
    pub previewable: bool,
    pub max_preview_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GalleryItem {
    pub index: usize,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub etag: String,
    pub viewer_kind: ViewerKind,
    pub mime_type: String,
    pub is_executable: bool,
    pub previewable: bool,
    pub max_preview_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GalleryResponse {
    pub dir: String,
    pub items: Vec<GalleryItem>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRawHeadResponse {
    pub status: u16,
    pub etag: String,
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    pub content_range: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRawResponse {
    pub status: u16,
    pub etag: String,
    pub content_type: Option<String>,
    pub content_range: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePreviewResponse {
    pub etag: String,
    pub content_type: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FileViewerClientError {
    #[error("file viewer auth revoked ({status}): {message}")]
    AuthRevoked { status: u16, message: String },
    #[error("file viewer version conflict ({status}): {message}")]
    VersionConflict { status: u16, message: String },
    #[error("file not found: {message}")]
    NotFound { message: String },
    #[error("file exceeds size cap ({max_bytes} bytes)")]
    TooLarge { max_bytes: u64 },
    #[error("invalid or mismatched strong ETag")]
    InvalidEtag { raw: String },
    #[error("invalid viewer path: {message}")]
    InvalidPath { message: String },
    #[error("executable file access requires explicit approval")]
    ExecutableBlocked,
    #[error("approved executable source must be valid UTF-8 without NUL bytes")]
    InvalidExecutableSource,
    #[error("redirect blocked")]
    RedirectBlocked,
    #[error("unsupported file preview: {message}")]
    Unsupported { message: String },
    #[error("protocol error: {message}")]
    Protocol { message: String },
    #[error("transport error: {message}")]
    Transport { message: String },
}

impl FileViewerClientError {
    pub fn is_auth_revoked(&self) -> bool {
        matches!(self, Self::AuthRevoked { .. })
    }

    pub fn is_version_conflict(&self) -> bool {
        matches!(self, Self::VersionConflict { .. })
    }
}

impl From<DeskError> for FileViewerClientError {
    fn from(err: DeskError) -> Self {
        match err {
            DeskError::SessionRevoked => Self::AuthRevoked {
                status: 401,
                message: "session revoked".to_string(),
            },
            DeskError::HttpStatus {
                status: 401,
                message,
            } => Self::AuthRevoked {
                status: 401,
                message,
            },
            DeskError::HttpStatus {
                status: 403,
                message,
            } => Self::AuthRevoked {
                status: 403,
                message,
            },
            DeskError::HttpStatus {
                status: 409,
                message,
            } => Self::VersionConflict {
                status: 409,
                message,
            },
            DeskError::HttpStatus {
                status: 412,
                message,
            } => Self::VersionConflict {
                status: 412,
                message,
            },
            DeskError::HttpStatus {
                status: 404,
                message,
            } => Self::NotFound { message },
            DeskError::HttpStatus { status: 413, .. } => Self::TooLarge { max_bytes: 0 },
            DeskError::HttpStatus {
                status: 415,
                message,
            } => Self::Unsupported { message },
            DeskError::InvalidConfig(message) => Self::InvalidPath { message },
            DeskError::Decode(e) => Self::Protocol {
                message: e.to_string(),
            },
            DeskError::Protocol(message) => Self::Protocol { message },
            DeskError::Transport(message) => Self::Transport { message },
            other => Self::Transport {
                message: other.to_string(),
            },
        }
    }
}

pub fn is_executable_meta(meta: &FileMetaResponse) -> bool {
    meta.is_executable || meta.viewer_kind == ViewerKind::Executable
}

pub fn is_executable_gallery_item(item: &GalleryItem) -> bool {
    item.is_executable || item.viewer_kind == ViewerKind::Executable
}

pub fn is_strong_etag(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() < 3 {
        return false;
    }
    if trimmed.starts_with("W/") || trimmed.starts_with("w/") {
        return false;
    }
    let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return false;
    };
    if inner.is_empty() {
        return false;
    }
    inner
        .bytes()
        .all(|b| b != b'"' && !b.is_ascii_whitespace() && !b.is_ascii_control() && b != 0x7f)
}

pub fn validate_strong_etag(raw: Option<&str>) -> Result<String, FileViewerClientError> {
    let value = raw.unwrap_or_default().trim();
    if !is_strong_etag(value) {
        return Err(FileViewerClientError::InvalidEtag {
            raw: value.to_string(),
        });
    }
    Ok(value.to_string())
}

pub fn etags_match_strict(expected: &str, actual: &str) -> bool {
    is_strong_etag(expected) && is_strong_etag(actual) && expected.trim() == actual.trim()
}

pub fn verify_response_etag(
    expected_etag: &str,
    actual_header: Option<&str>,
) -> Result<String, FileViewerClientError> {
    let actual_etag = validate_strong_etag(actual_header)?;
    if !etags_match_strict(expected_etag, &actual_etag) {
        return Err(FileViewerClientError::VersionConflict {
            status: 412,
            message: format!("etag mismatch: expected {expected_etag}, got {actual_etag}"),
        });
    }
    Ok(actual_etag)
}

pub fn validate_executable_source_bytes(bytes: &[u8]) -> Result<String, FileViewerClientError> {
    if bytes.len() as u64 > MAX_EXECUTABLE_SOURCE_BYTES {
        return Err(FileViewerClientError::TooLarge {
            max_bytes: MAX_EXECUTABLE_SOURCE_BYTES,
        });
    }
    if bytes.contains(&0) {
        return Err(FileViewerClientError::InvalidExecutableSource);
    }
    std::str::from_utf8(bytes)
        .map(str::to_string)
        .map_err(|_| FileViewerClientError::InvalidExecutableSource)
}

pub fn validate_viewer_project_id(project_id: &str) -> Result<&str, FileViewerClientError> {
    let clean = project_id.trim();
    if clean.is_empty()
        || clean.contains('\0')
        || clean.contains('/')
        || clean.contains('\\')
        || clean.contains('?')
        || clean.contains('#')
        || matches!(clean, "." | "..")
    {
        return Err(FileViewerClientError::InvalidPath {
            message: "invalid project id".to_string(),
        });
    }
    Ok(clean)
}

pub fn is_safe_external_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    !(lower == "localhost"
        || lower == "127.0.0.1"
        || lower == "::1"
        || lower == "[::1]"
        || lower.ends_with(".localhost"))
}

pub fn validate_relative_viewer_path(
    rel: &str,
    allow_empty: bool,
) -> Result<(), FileViewerClientError> {
    if rel.is_empty() {
        return if allow_empty {
            Ok(())
        } else {
            Err(FileViewerClientError::InvalidPath {
                message: "path must not be empty".to_string(),
            })
        };
    }
    if rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.chars().any(char::is_control)
    {
        return Err(FileViewerClientError::InvalidPath {
            message: "path contains forbidden separator or control character".to_string(),
        });
    }
    for (idx, seg) in rel.split('/').enumerate() {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(FileViewerClientError::InvalidPath {
                message: "path escapes project root".to_string(),
            });
        }
        if idx == 0 && seg.contains(':') {
            return Err(FileViewerClientError::InvalidPath {
                message: "path prefix is not allowed".to_string(),
            });
        }
    }
    Ok(())
}

fn build_viewer_url(
    base: &Url,
    project_id: &str,
    endpoint: &str,
    query_key: &str,
    query_val: &str,
) -> Result<Url, FileViewerClientError> {
    let pid = validate_viewer_project_id(project_id)?;
    let mut url = base.clone();
    {
        let mut segs = url
            .path_segments_mut()
            .map_err(|_| FileViewerClientError::InvalidPath {
                message: "base url cannot accept path segments".to_string(),
            })?;
        segs.pop_if_empty();
        segs.push("api");
        segs.push("projects");
        segs.push(pid);
        segs.push("files");
        segs.push(endpoint);
    }
    url.set_query(None);
    if !(query_key == "dir" && query_val.is_empty()) {
        url.query_pairs_mut().append_pair(query_key, query_val);
    }
    Ok(url)
}

pub fn is_executable_artifact_name(name: &str) -> bool {
    af_protocol::is_executable_name_and_mode(name, None, false)
}

pub(crate) fn header_str(resp: &Response, name: http::header::HeaderName) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) async fn map_error_status(
    client: &DeskClient,
    status: StatusCode,
    resp: Response,
) -> FileViewerClientError {
    let code = status.as_u16();
    let body = read_capped_bytes(resp, 8 * 1024).await.unwrap_or_default();
    let message = String::from_utf8_lossy(&body).trim().to_string();
    match code {
        401 => {
            client.clear_ws_connection_id();
            FileViewerClientError::AuthRevoked {
                status: code,
                message,
            }
        }
        403 => FileViewerClientError::AuthRevoked {
            status: code,
            message,
        },
        409 | 412 => FileViewerClientError::VersionConflict {
            status: code,
            message,
        },
        404 => FileViewerClientError::NotFound { message },
        413 => FileViewerClientError::TooLarge { max_bytes: 0 },
        415 => FileViewerClientError::Unsupported { message },
        300..=399 => FileViewerClientError::RedirectBlocked,
        _ => FileViewerClientError::Transport {
            message: format!("http {code}: {message}"),
        },
    }
}

pub(crate) async fn read_capped_bytes(
    mut resp: Response,
    max_bytes: u64,
) -> Result<Vec<u8>, FileViewerClientError> {
    if let Some(len) = resp.content_length()
        && len > max_bytes
    {
        return Err(FileViewerClientError::TooLarge { max_bytes });
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|err| FileViewerClientError::Transport {
            message: err.to_string(),
        })?
    {
        let next_len = (out.len() as u64).saturating_add(chunk.len() as u64);
        if next_len > max_bytes {
            return Err(FileViewerClientError::TooLarge { max_bytes });
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

impl DeskClient {
    pub async fn file_viewer_meta(
        &self,
        project_id: &str,
        path: &str,
    ) -> Result<FileMetaResponse, FileViewerClientError> {
        validate_relative_viewer_path(path, false)?;
        let url = build_viewer_url(self.config().base_url(), project_id, "meta", "path", path)?;
        let resp = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(FileViewerClientError::RedirectBlocked);
        }
        if !status.is_success() {
            return Err(map_error_status(self, status, resp).await);
        }
        let body = read_capped_bytes(resp, MAX_TEXT_PREVIEW_BYTES).await?;
        let meta: FileMetaResponse =
            serde_json::from_slice(&body).map_err(|err| FileViewerClientError::Protocol {
                message: err.to_string(),
            })?;
        let _ = validate_strong_etag(Some(&meta.etag))?;
        Ok(meta)
    }

    pub async fn file_viewer_gallery(
        &self,
        project_id: &str,
        dir: &str,
    ) -> Result<GalleryResponse, FileViewerClientError> {
        validate_relative_viewer_path(dir, true)?;
        let url = build_viewer_url(self.config().base_url(), project_id, "gallery", "dir", dir)?;
        let resp = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(FileViewerClientError::RedirectBlocked);
        }
        if !status.is_success() {
            return Err(map_error_status(self, status, resp).await);
        }
        let body = read_capped_bytes(resp, 4 * MAX_TEXT_PREVIEW_BYTES).await?;
        let gallery: GalleryResponse =
            serde_json::from_slice(&body).map_err(|err| FileViewerClientError::Protocol {
                message: err.to_string(),
            })?;
        Ok(gallery)
    }

    pub async fn file_viewer_head_raw(
        &self,
        project_id: &str,
        path: &str,
        if_match: &str,
    ) -> Result<FileRawHeadResponse, FileViewerClientError> {
        validate_relative_viewer_path(path, false)?;
        let expected_etag = validate_strong_etag(Some(if_match))?;
        let url = build_viewer_url(self.config().base_url(), project_id, "raw", "path", path)?;
        let resp = self
            .authorized_request(Method::HEAD, url)?
            .header(IF_MATCH, &expected_etag)
            .send()
            .await
            .map_err(|err| FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(FileViewerClientError::RedirectBlocked);
        }
        if !matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
            return Err(map_error_status(self, status, resp).await);
        }
        let actual_etag = verify_response_etag(&expected_etag, header_str(&resp, ETAG).as_deref())?;
        let content_length = header_str(&resp, CONTENT_LENGTH).and_then(|s| s.parse::<u64>().ok());
        Ok(FileRawHeadResponse {
            status: status.as_u16(),
            etag: actual_etag,
            content_type: header_str(&resp, CONTENT_TYPE),
            content_length,
            content_range: header_str(&resp, CONTENT_RANGE),
        })
    }

    pub async fn file_viewer_raw(
        &self,
        project_id: &str,
        path: &str,
        if_match: &str,
        max_bytes: u64,
        range: Option<&str>,
        is_executable_approved: bool,
    ) -> Result<FileRawResponse, FileViewerClientError> {
        validate_relative_viewer_path(path, false)?;
        let expected_etag = validate_strong_etag(Some(if_match))?;
        let effective_cap = if is_executable_approved {
            max_bytes.min(MAX_EXECUTABLE_SOURCE_BYTES)
        } else {
            max_bytes.min(MAX_RAW_SERVE_BYTES)
        };
        let url = build_viewer_url(self.config().base_url(), project_id, "raw", "path", path)?;
        let mut req = self
            .authorized_request(Method::GET, url)?
            .header(IF_MATCH, &expected_etag);
        if let Some(range_val) = range {
            req = req.header(http::header::RANGE, range_val);
        }
        let resp = req
            .send()
            .await
            .map_err(|err| FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(FileViewerClientError::RedirectBlocked);
        }
        if !matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
            return Err(map_error_status(self, status, resp).await);
        }
        let actual_etag = verify_response_etag(&expected_etag, header_str(&resp, ETAG).as_deref())?;
        let content_type = header_str(&resp, CONTENT_TYPE);
        let content_range = header_str(&resp, CONTENT_RANGE);
        let bytes = read_capped_bytes(resp, effective_cap).await?;
        if is_executable_approved {
            let _ = validate_executable_source_bytes(&bytes)?;
        }
        Ok(FileRawResponse {
            status: status.as_u16(),
            etag: actual_etag,
            content_type,
            content_range,
            bytes,
        })
    }

    pub async fn file_viewer_preview(
        &self,
        project_id: &str,
        path: &str,
        if_match: &str,
        max_bytes: u64,
    ) -> Result<FilePreviewResponse, FileViewerClientError> {
        validate_relative_viewer_path(path, false)?;
        let expected_etag = validate_strong_etag(Some(if_match))?;
        let effective_cap = max_bytes.min(MAX_SVG_PREVIEW_BYTES);
        let url = build_viewer_url(
            self.config().base_url(),
            project_id,
            "preview",
            "path",
            path,
        )?;
        let resp = self
            .authorized_request(Method::GET, url)?
            .header(IF_MATCH, &expected_etag)
            .send()
            .await
            .map_err(|err| FileViewerClientError::Transport {
                message: err.to_string(),
            })?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(FileViewerClientError::RedirectBlocked);
        }
        if !status.is_success() {
            return Err(map_error_status(self, status, resp).await);
        }
        let actual_etag = verify_response_etag(&expected_etag, header_str(&resp, ETAG).as_deref())?;
        let content_type = header_str(&resp, CONTENT_TYPE);
        let bytes = read_capped_bytes(resp, effective_cap).await?;
        let body = String::from_utf8(bytes).map_err(|_| FileViewerClientError::Unsupported {
            message: "preview body must be valid UTF-8".to_string(),
        })?;
        Ok(FilePreviewResponse {
            etag: actual_etag,
            content_type,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strong_etag_rejects_weak_empty_unquoted_and_mismatched() {
        let valid = "\"abcdef0123456789\"";
        assert!(is_strong_etag(valid));
        assert_eq!(
            validate_strong_etag(Some(valid)).ok(),
            Some(valid.to_string())
        );
        assert!(etags_match_strict(valid, valid));
        for bad in [
            "",
            "   ",
            "abcdef",
            "\"\"",
            "\"   \"",
            "\"a b\"",
            "\"a\tb\"",
            "\"a\nb\"",
            "W/\"abc\"",
            "w/\"abc\"",
            "\"a\"b\"",
        ] {
            assert!(!is_strong_etag(bad), "expected reject for {bad:?}");
            assert!(
                validate_strong_etag(Some(bad)).is_err(),
                "expected err for {bad:?}"
            );
        }
        assert!(validate_strong_etag(None).is_err());
        assert!(!etags_match_strict(valid, "\"other\""));
        assert!(!etags_match_strict("W/\"abc\"", "W/\"abc\""));
        assert!(matches!(
            verify_response_etag(valid, Some("\"other\"")),
            Err(FileViewerClientError::VersionConflict { status: 412, .. })
        ));
        assert!(matches!(
            verify_response_etag(valid, Some("W/\"other\"")),
            Err(FileViewerClientError::InvalidEtag { .. })
        ));
        assert!(matches!(
            verify_response_etag(valid, None),
            Err(FileViewerClientError::InvalidEtag { .. })
        ));
        assert!(matches!(
            verify_response_etag(valid, Some("\"bad space\"")),
            Err(FileViewerClientError::InvalidEtag { .. })
        ));
    }

    #[test]
    fn schema_deserializes_server_file_meta_and_gallery_payloads() {
        let meta_json = r#"{
            "exists": true,
            "path": "docs/guide.md",
            "name": "guide.md",
            "sizeBytes": 42,
            "etag": "\"0123456789abcdef\"",
            "viewerKind": "markdown",
            "mimeType": "text/markdown",
            "isExecutable": false,
            "previewable": true,
            "maxPreviewBytes": 1048576
        }"#;
        let meta: FileMetaResponse = serde_json::from_str(meta_json).expect("meta json");
        assert!(meta.exists);
        assert_eq!(meta.viewer_kind, ViewerKind::Markdown);
        assert!(!is_executable_meta(&meta));

        let gallery_json = r#"{
            "dir": "assets",
            "items": [{
                "index": 0,
                "path": "assets/shot.png",
                "name": "shot.png",
                "sizeBytes": 1200,
                "etag": "\"fedcba9876543210\"",
                "viewerKind": "image",
                "mimeType": "image/png",
                "isExecutable": false,
                "previewable": true,
                "maxPreviewBytes": 20971520
            }],
            "truncated": false
        }"#;
        let gallery: GalleryResponse = serde_json::from_str(gallery_json).expect("gallery json");
        assert_eq!(gallery.dir, "assets");
        assert_eq!(gallery.items.len(), 1);
        assert_eq!(gallery.items[0].viewer_kind, ViewerKind::Image);
        assert!(!gallery.truncated);
    }

    #[test]
    fn path_validation_and_executable_source_guards() {
        assert!(validate_relative_viewer_path("docs/a.md", false).is_ok());
        assert!(validate_relative_viewer_path("", true).is_ok());
        assert!(validate_relative_viewer_path("", false).is_err());
        for bad in ["/etc/passwd", "../a", "a/../b", "a\\b", "a\0b", "C:a", "a/"] {
            assert!(validate_relative_viewer_path(bad, false).is_err(), "{bad}");
        }
        assert_eq!(
            validate_executable_source_bytes(b"#!/bin/sh\necho ok\n").ok(),
            Some("#!/bin/sh\necho ok\n".to_string())
        );
        assert!(validate_executable_source_bytes(b"abc\0def").is_err());
        assert!(validate_executable_source_bytes(&[0xff, 0xfe]).is_err());
        let oversized = vec![b'a'; MAX_EXECUTABLE_SOURCE_BYTES as usize + 1];
        assert!(matches!(
            validate_executable_source_bytes(&oversized),
            Err(FileViewerClientError::TooLarge { .. })
        ));
    }
}
