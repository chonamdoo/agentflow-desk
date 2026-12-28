use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_policy::ElevationGrant;
use af_protocol::file_guard::is_executable_name_and_mode;
use af_skill_bundle::SkillBundleError;
use af_skill_bundle::fs_no_follow::{DirEntryKind, DirIdentity, PinnedDirHandle};
use bytes::Bytes;
use http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE,
    CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, IF_MATCH, IF_RANGE, RANGE, REFERRER_POLICY,
};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::approved_recall::{RecallProjectScope, RecallScope};
use crate::artifact_security::{RasterImageKind, content_disposition_header};
use crate::auth::IngressMode;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{db_error_response_opts, parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const FILE_PREVIEW_CSP: &str = "default-src 'none'; img-src 'self' data: blob:; style-src 'unsafe-inline'; font-src data:; sandbox";
pub const FILE_RAW_CSP: &str = "default-src 'none'; sandbox";
pub const CROSS_ORIGIN_RESOURCE_POLICY_HEADER: &str = "cross-origin-resource-policy";
pub const MAX_TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
pub const MAX_SVG_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_IMAGE_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_PDF_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MEDIA_PREVIEW_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RAW_SERVE_BYTES: u64 = 256 * 1024 * 1024;
const SNIFF_BYTES_LEN: usize = 8_192;
const MAX_GALLERY_SCAN_ENTRIES: usize = 5_000;
const MAX_GALLERY_ITEMS: usize = 200;
const MAX_SANITIZE_NODES: usize = 50_000;

const DENIED_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws", "node_modules"];

const HTML_DROP_CONTENT_TAGS: &[&str] = &[
    "script",
    "style",
    "iframe",
    "frame",
    "frameset",
    "object",
    "embed",
    "applet",
    "foreignobject",
    "noscript",
    "template",
    "svg",
    "math",
    "form",
    "input",
    "button",
    "select",
    "textarea",
    "option",
    "base",
    "link",
    "meta",
    "title",
    "audio",
    "video",
    "source",
    "track",
    "canvas",
    "portal",
];

const HTML_ALLOWED_TAGS: &[&str] = &[
    "html",
    "head",
    "body",
    "main",
    "article",
    "section",
    "header",
    "footer",
    "nav",
    "aside",
    "div",
    "span",
    "p",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "pre",
    "code",
    "em",
    "strong",
    "b",
    "i",
    "u",
    "s",
    "small",
    "sub",
    "sup",
    "mark",
    "kbd",
    "samp",
    "var",
    "abbr",
    "cite",
    "q",
    "time",
    "table",
    "caption",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
    "colgroup",
    "col",
    "details",
    "summary",
    "figure",
    "figcaption",
    "a",
    "img",
];

const HTML_VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "frame", "hr", "img", "input", "link", "meta", "param",
    "source", "track", "wbr",
];

const SVG_DROP_CONTENT_TAGS: &[&str] = &[
    "script",
    "foreignobject",
    "iframe",
    "object",
    "embed",
    "style",
    "animate",
    "animatetransform",
    "animatemotion",
    "set",
    "feimage",
    "handler",
    "listener",
    "use",
    "image",
    "a",
];

const SVG_ALLOWED_TAGS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "title",
    "desc",
    "path",
    "circle",
    "ellipse",
    "rect",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "lineargradient",
    "radialgradient",
    "stop",
    "clippath",
    "mask",
    "pattern",
    "filter",
    "fegaussianblur",
    "feoffset",
    "feblend",
    "fecomposite",
    "fecolormatrix",
];

const SVG_ALLOWED_ATTRS: &[&str] = &[
    "xmlns",
    "viewbox",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "d",
    "points",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "transform",
    "clip-rule",
    "offset",
    "stop-color",
    "stop-opacity",
    "gradientunits",
    "gradienttransform",
    "spreadmethod",
    "id",
    "font-family",
    "font-size",
    "font-weight",
    "text-anchor",
    "dominant-baseline",
    "dx",
    "dy",
    "preserveaspectratio",
    "version",
    "stddeviation",
    "in",
    "in2",
    "result",
    "mode",
    "operator",
    "type",
    "values",
    "clip-path",
    "mask",
    "filter",
    "fx",
    "fy",
    "fr",
];

const SVG_URL_ATTRS: &[&str] = &[
    "fill",
    "stroke",
    "clip-path",
    "mask",
    "filter",
    "stop-color",
];

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "kt", "kts", "swift", "c",
    "h", "cpp", "cc", "hpp", "cs", "rb", "php", "sql", "toml", "yaml", "yml", "xml", "css", "scss",
    "sass", "less", "txt", "log", "ini", "cfg", "conf", "diff", "patch", "graphql", "proto",
    "lean", "tla", "zig", "lua", "r", "tex",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshotMeta {
    pub dev: u64,
    pub ino: u64,
    pub size_bytes: u64,
    pub mtime_nanos: u128,
    pub unix_mode: Option<u32>,
    pub nlink: u64,
}

impl FileSnapshotMeta {
    pub fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        let (dev, ino, nlink, unix_mode) = {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            (
                meta.dev(),
                meta.ino(),
                meta.nlink(),
                Some(meta.permissions().mode()),
            )
        };
        #[cfg(not(unix))]
        let (dev, ino, nlink, unix_mode) = (0, 0, 1, None);
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Self {
            dev,
            ino,
            size_bytes: meta.len(),
            mtime_nanos,
            unix_mode,
            nlink,
        }
    }

    pub fn same_snapshot(&self, other: &Self) -> bool {
        self.dev == other.dev
            && self.ino == other.ino
            && self.size_bytes == other.size_bytes
            && self.mtime_nanos == other.mtime_nanos
            && self.nlink == other.nlink
    }

    pub fn etag(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.dev.to_be_bytes());
        hasher.update(b":");
        hasher.update(self.ino.to_be_bytes());
        hasher.update(b":");
        hasher.update(self.size_bytes.to_be_bytes());
        hasher.update(b":");
        hasher.update(self.mtime_nanos.to_be_bytes());
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(34);
        hex.push('"');
        for byte in &digest[..16] {
            hex.push_str(&format!("{byte:02x}"));
        }
        hex.push('"');
        hex
    }

    pub fn modified_at_rfc3339(meta: &fs::Metadata) -> Option<String> {
        let t: SystemTime = meta.modified().ok()?;
        let dt: chrono::DateTime<chrono::Utc> = t.into();
        Some(dt.to_rfc3339())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ViewerError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, message)
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }

    pub fn too_large(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, code, message)
    }

    pub fn unsupported(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, code, message)
    }
}

pub struct FileViewerContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub ingress_mode: &'a IngressMode,
    pub actor: &'a str,
    pub grant: ElevationGrant,
    pub recall_scope: &'a RecallScope,
    pub raw_query: Option<&'a str>,
    pub headers: &'a HeaderMap,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GalleryResponse {
    pub dir: String,
    pub items: Vec<GalleryItem>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRangeSpec {
    FromTo { start: u64, end: u64 },
    From { start: u64 },
    Suffix { len: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeResolveError {
    InvalidSyntax,
    NotSatisfiable,
}

pub fn is_denied_segment(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if DENIED_DIR_SEGMENTS.contains(&lower.as_str()) {
        return true;
    }
    crate::policy_shadow::is_forbidden_config_filename(segment)
        || crate::artifact_security::is_forbidden_secret_filename(segment)
}

pub fn is_forbidden_secret_filename_only(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    crate::policy_shadow::is_forbidden_config_filename(segment)
        || crate::artifact_security::is_forbidden_secret_filename(segment)
}

pub fn has_denied_segment_in_rel_path(rel: &str) -> bool {
    rel.split(['/', '\\'])
        .filter(|seg| !seg.is_empty())
        .any(is_denied_segment)
}

fn raw_query_param_unique(
    raw_query: Option<&str>,
    key: &str,
) -> Result<Option<String>, ViewerError> {
    let Some(q) = raw_query else {
        return Ok(None);
    };
    let mut found: Option<String> = None;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            if found.is_some() {
                return Err(ViewerError::bad_request(
                    "invalid_request",
                    "Duplicate query parameter is not allowed",
                ));
            }
            found = Some(v.to_string());
        }
    }
    Ok(found)
}

fn has_forbidden_raw_encoding(raw_val: &str) -> bool {
    let lower = raw_val.to_ascii_lowercase();
    [
        "%5c", "%00", "%252e", "%252f", "%255c", "%2500", "..%2f", "%2f..",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn validate_relative_viewer_path(
    decoded_rel: &str,
    raw_query_val: Option<&str>,
    allow_empty: bool,
) -> Result<Vec<String>, ViewerError> {
    if let Some(raw) = raw_query_val
        && has_forbidden_raw_encoding(raw)
    {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path contains forbidden escape sequence",
        ));
    }
    if decoded_rel.is_empty() {
        if allow_empty {
            return Ok(Vec::new());
        }
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path must not be empty",
        ));
    }
    if decoded_rel.starts_with('/')
        || decoded_rel.ends_with('/')
        || decoded_rel.contains('\\')
        || decoded_rel.contains('\0')
        || decoded_rel.chars().any(char::is_control)
    {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path contains forbidden separator or control character",
        ));
    }
    let mut segments = Vec::new();
    for (idx, seg) in decoded_rel.split('/').enumerate() {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(ViewerError::bad_request(
                "invalid_path",
                "Path escapes project root",
            ));
        }
        if idx == 0 && seg.contains(':') {
            return Err(ViewerError::bad_request(
                "invalid_path",
                "Path prefix is not allowed",
            ));
        }
        if is_denied_segment(seg) {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Access to protected or secret path is not allowed",
            ));
        }
        segments.push(seg.to_string());
    }
    Ok(segments)
}

fn map_skill_bundle_err(err: SkillBundleError) -> ViewerError {
    match err {
        SkillBundleError::Rejected { code, .. } => match code {
            "symlink_rejected" | "non_regular_file" | "not_a_directory" => {
                ViewerError::forbidden("forbidden_file", "Non-regular or symlinked path rejected")
            }
            "path_escape" => {
                ViewerError::bad_request("invalid_path", "Path escapes root directory")
            }
            _ => ViewerError::forbidden("forbidden_file", "File access rejected"),
        },
        SkillBundleError::Io(io_err) => match io_err.kind() {
            io::ErrorKind::NotFound => ViewerError::not_found("file_not_found", "No such file"),
            io::ErrorKind::PermissionDenied => {
                ViewerError::forbidden("forbidden_file", "Permission denied")
            }
            _ => ViewerError::not_found("file_not_found", "No such file"),
        },
        SkillBundleError::Json(_) => ViewerError::forbidden("forbidden_file", "File access failed"),
    }
}

fn verify_strict_regular_single_link(meta: &fs::Metadata) -> Result<FileSnapshotMeta, ViewerError> {
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(ViewerError::forbidden(
            "forbidden_file",
            "Only regular files are allowed",
        ));
    }
    #[cfg(unix)]
    {
        let snap = FileSnapshotMeta::from_metadata(meta);
        if snap.nlink != 1 {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Files with multiple or zero hard links are rejected",
            ));
        }
        Ok(snap)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        Err(ViewerError::forbidden(
            "forbidden_file",
            "Hard-link verification is unavailable on this platform",
        ))
    }
}

pub fn open_pinned_regular_file(
    root: &Path,
    segments: &[String],
) -> Result<(File, FileSnapshotMeta, DirIdentity), ViewerError> {
    if segments.is_empty() {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path must not be empty",
        ));
    }
    for seg in segments {
        if is_denied_segment(seg) {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Access to protected or secret path is not allowed",
            ));
        }
    }
    let (root_handle, _resolved) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let root_id = root_handle.identity().map_err(map_skill_bundle_err)?;
    let seg_refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    let (file, meta) = root_handle
        .traverse_and_open_regular_file_no_follow(&seg_refs, |seg, _| {
            if is_denied_segment(seg) {
                return Err(SkillBundleError::rejected(
                    "protected_dir",
                    "Protected directory blocked",
                ));
            }
            Ok(())
        })
        .map_err(map_skill_bundle_err)?;
    let snap = verify_strict_regular_single_link(&meta)?;
    let (recheck_root, _) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let recheck_id = recheck_root.identity().map_err(map_skill_bundle_err)?;
    if recheck_id != root_id {
        return Err(ViewerError::conflict(
            "preview_changed",
            "Project root changed during open",
        ));
    }
    Ok((file, snap, root_id))
}

pub fn open_pinned_regular_file_unchecked_segments(
    root: &Path,
    rel: &str,
) -> Result<(File, FileSnapshotMeta), ViewerError> {
    let trimmed = rel.trim_start_matches('/');
    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains('\\') || seg.contains('\0') {
            return Err(ViewerError::bad_request(
                "invalid_path",
                "Path escapes root directory",
            ));
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path must not be empty",
        ));
    }
    let (root_handle, _) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let (file, meta) = root_handle
        .traverse_and_open_regular_file_no_follow(&segments, |_, _| Ok(()))
        .map_err(map_skill_bundle_err)?;
    let snap = verify_strict_regular_single_link(&meta)?;
    Ok((file, snap))
}

#[cfg(unix)]
pub fn open_regular_file_for_session_read(
    root: &Path,
    rel: &str,
) -> Result<(File, FileSnapshotMeta), ViewerError> {
    if rel.contains('\0') {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path contains null byte",
        ));
    }
    let trimmed = rel.trim_start_matches('/');
    let segs: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path must not be empty",
        ));
    }
    if segs.iter().any(|seg| *seg == ".." || *seg == ".") {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path escapes root directory",
        ));
    }
    if segs.iter().any(|seg| is_denied_segment(seg)) {
        return Err(ViewerError::forbidden(
            "forbidden_file",
            "Access to protected or secret path is not allowed",
        ));
    }
    let has_literal_backslash = segs.iter().any(|seg| seg.contains('\\'));
    if !has_literal_backslash {
        let owned: Vec<String> = segs.iter().map(|s| (*s).to_string()).collect();
        let (file, snap, _) = open_pinned_regular_file(root, &owned)?;
        return Ok((file, snap));
    }
    use std::os::unix::fs::OpenOptionsExt;
    let mut current: PathBuf = root.to_path_buf();
    for seg in &segs[..segs.len() - 1] {
        current.push(seg);
        let lmeta = fs::symlink_metadata(&current)
            .map_err(|_| ViewerError::not_found("file_not_found", "No such file"))?;
        if lmeta.file_type().is_symlink() || !lmeta.file_type().is_dir() {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Symlinked or non-directory ancestor rejected",
            ));
        }
    }
    current.push(segs[segs.len() - 1]);
    let lmeta = fs::symlink_metadata(&current)
        .map_err(|_| ViewerError::not_found("file_not_found", "No such file"))?;
    if lmeta.file_type().is_symlink() || !lmeta.file_type().is_file() {
        return Err(ViewerError::forbidden(
            "forbidden_file",
            "Symlinked or non-regular file rejected",
        ));
    }
    let lsnap = verify_strict_regular_single_link(&lmeta)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(&current)
        .map_err(|err| {
            if err.raw_os_error() == Some(libc::ELOOP) {
                ViewerError::forbidden("forbidden_file", "Symlink rejected")
            } else if err.kind() == io::ErrorKind::NotFound {
                ViewerError::not_found("file_not_found", "No such file")
            } else {
                ViewerError::forbidden("forbidden_file", "File access rejected")
            }
        })?;
    let fmeta = file
        .metadata()
        .map_err(|_| ViewerError::not_found("file_not_found", "No such file"))?;
    let fsnap = verify_strict_regular_single_link(&fmeta)?;
    if fsnap.dev != lsnap.dev || fsnap.ino != lsnap.ino {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File identity changed during open",
        ));
    }
    Ok((file, fsnap))
}

#[cfg(not(unix))]
pub fn open_regular_file_for_session_read(
    root: &Path,
    rel: &str,
) -> Result<(File, FileSnapshotMeta), ViewerError> {
    let segs = validate_relative_viewer_path(rel, None, false)?;
    let (file, snap, _) = open_pinned_regular_file(root, &segs)?;
    Ok((file, snap))
}

pub fn read_pinned_file_bytes(
    root: &Path,
    rel: &str,
    max_bytes: u64,
) -> Result<(Vec<u8>, FileSnapshotMeta), ViewerError> {
    let segs = validate_relative_viewer_path(rel, None, false)?;
    let (mut file, snap, _) = open_pinned_regular_file(root, &segs)?;
    if snap.size_bytes > max_bytes {
        return Err(ViewerError::too_large(
            "preview_too_large",
            "File exceeds allowed read limit",
        ));
    }
    let mut buf = Vec::with_capacity(usize::try_from(snap.size_bytes).unwrap_or(0));
    file.by_ref()
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
    let after = verify_strict_regular_single_link(
        &file
            .metadata()
            .map_err(|_| ViewerError::conflict("preview_changed", "File disappeared"))?,
    )?;
    if !snap.same_snapshot(&after) || buf.len() as u64 != snap.size_bytes {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File changed while reading",
        ));
    }
    Ok((buf, snap))
}

pub fn read_pinned_file_prefix(
    file: &mut File,
    snap: &FileSnapshotMeta,
    max_bytes: usize,
) -> Result<Vec<u8>, ViewerError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
    let take_len = max_bytes.min(usize::try_from(snap.size_bytes).unwrap_or(max_bytes));
    let mut buf = vec![0u8; take_len];
    let mut total = 0usize;
    while total < take_len {
        let n = file
            .read(&mut buf[total..])
            .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
        if n == 0 {
            break;
        }
        total += n;
    }
    buf.truncate(total);
    let after = verify_strict_regular_single_link(
        &file
            .metadata()
            .map_err(|_| ViewerError::conflict("preview_changed", "File disappeared"))?,
    )?;
    if !snap.same_snapshot(&after) {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File changed while reading",
        ));
    }
    Ok(buf)
}

fn has_binary_executable_magic(head: &[u8]) -> bool {
    head.starts_with(b"\x7fELF")
        || head.starts_with(&[0xfe, 0xed, 0xfa, 0xce])
        || head.starts_with(&[0xfe, 0xed, 0xfa, 0xcf])
        || head.starts_with(&[0xce, 0xfa, 0xed, 0xfe])
        || head.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        || head.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
        || head.starts_with(b"MZ")
}

fn file_extension_lower(rel_path: &str) -> Option<String> {
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

fn is_valid_utf8_text(head: &[u8]) -> bool {
    if head.iter().take(SNIFF_BYTES_LEN).any(|&b| b == 0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none(),
    }
}

fn sniff_magic_kind_mime(head: &[u8]) -> Option<(ViewerKind, &'static str)> {
    if RasterImageKind::Png.matches_magic(head) {
        return Some((ViewerKind::Image, "image/png"));
    }
    if RasterImageKind::Jpeg.matches_magic(head) {
        return Some((ViewerKind::Image, "image/jpeg"));
    }
    if RasterImageKind::Webp.matches_magic(head) {
        return Some((ViewerKind::Image, "image/webp"));
    }
    if RasterImageKind::Gif.matches_magic(head) {
        return Some((ViewerKind::Image, "image/gif"));
    }
    if head.starts_with(b"%PDF-") {
        return Some((ViewerKind::Pdf, "application/pdf"));
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        if brand == b"M4A " || brand == b"M4B " {
            return Some((ViewerKind::Audio, "audio/mp4"));
        }
        return Some((ViewerKind::Video, "video/mp4"));
    }
    if head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return Some((ViewerKind::Video, "video/webm"));
    }
    if head.starts_with(b"ID3")
        || (head.len() >= 2 && head[0] == 0xff && matches!(head[1] & 0xfe, 0xfa | 0xf2 | 0xf4))
    {
        return Some((ViewerKind::Audio, "audio/mpeg"));
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return Some((ViewerKind::Audio, "audio/wav"));
    }
    if head.starts_with(b"OggS") {
        return Some((ViewerKind::Audio, "audio/ogg"));
    }
    if head.starts_with(b"fLaC") {
        return Some((ViewerKind::Audio, "audio/flac"));
    }
    None
}

pub fn classify_file(
    rel_path: &str,
    head_bytes: &[u8],
    snap: &FileSnapshotMeta,
) -> (ViewerKind, String, bool) {
    let is_exec = is_executable_name_and_mode(rel_path, snap.unix_mode, true)
        || has_binary_executable_magic(head_bytes);
    if is_exec {
        return (
            ViewerKind::Executable,
            "application/octet-stream".to_string(),
            true,
        );
    }
    if let Some((kind, mime)) = sniff_magic_kind_mime(head_bytes) {
        return (kind, mime.to_string(), false);
    }
    let ext = file_extension_lower(rel_path);
    if matches!(
        ext.as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "gif"
                | "pdf"
                | "mp4"
                | "m4v"
                | "mov"
                | "webm"
                | "mp3"
                | "wav"
                | "ogg"
                | "flac"
                | "m4a"
        )
    ) {
        return (
            ViewerKind::Binary,
            "application/octet-stream".to_string(),
            false,
        );
    }
    let is_text = is_valid_utf8_text(head_bytes);
    match ext.as_deref() {
        Some("svg") if is_text => (ViewerKind::Svg, "image/svg+xml".to_string(), false),
        Some("html" | "htm") if is_text => (ViewerKind::Html, "text/html".to_string(), false),
        Some("md" | "markdown" | "mdx") if is_text => {
            (ViewerKind::Markdown, "text/markdown".to_string(), false)
        }
        Some("json" | "jsonl") if is_text => {
            (ViewerKind::Json, "application/json".to_string(), false)
        }
        Some("csv") if is_text => (ViewerKind::Csv, "text/csv".to_string(), false),
        Some("tsv") if is_text => (
            ViewerKind::Csv,
            "text/tab-separated-values".to_string(),
            false,
        ),
        Some(e) if is_text && CODE_EXTENSIONS.contains(&e) => {
            let mime = mime_guess::from_ext(e)
                .first_raw()
                .filter(|m| m.starts_with("text/") || m.contains("xml") || m.contains("json"))
                .unwrap_or("text/plain");
            (ViewerKind::Code, mime.to_string(), false)
        }
        _ if is_text => (ViewerKind::Code, "text/plain".to_string(), false),
        _ => (
            ViewerKind::Binary,
            "application/octet-stream".to_string(),
            false,
        ),
    }
}

pub fn parse_single_byte_range(
    header: &str,
    total_len: u64,
) -> Result<(u64, u64), RangeResolveError> {
    let trimmed = header.trim();
    let spec_str = trimmed
        .strip_prefix("bytes=")
        .ok_or(RangeResolveError::InvalidSyntax)?;
    if spec_str.contains(',') {
        return Err(RangeResolveError::InvalidSyntax);
    }
    let (start_s, end_s) = spec_str
        .split_once('-')
        .ok_or(RangeResolveError::InvalidSyntax)?;
    let spec = if start_s.is_empty() {
        let len = end_s
            .parse::<u64>()
            .map_err(|_| RangeResolveError::InvalidSyntax)?;
        ByteRangeSpec::Suffix { len }
    } else if end_s.is_empty() {
        let start = start_s
            .parse::<u64>()
            .map_err(|_| RangeResolveError::InvalidSyntax)?;
        ByteRangeSpec::From { start }
    } else {
        let start = start_s
            .parse::<u64>()
            .map_err(|_| RangeResolveError::InvalidSyntax)?;
        let end = end_s
            .parse::<u64>()
            .map_err(|_| RangeResolveError::InvalidSyntax)?;
        if start > end {
            return Err(RangeResolveError::InvalidSyntax);
        }
        ByteRangeSpec::FromTo { start, end }
    };
    if total_len == 0 {
        return Err(RangeResolveError::NotSatisfiable);
    }
    match spec {
        ByteRangeSpec::FromTo { start, end } => {
            if start >= total_len {
                return Err(RangeResolveError::NotSatisfiable);
            }
            Ok((start, end.min(total_len - 1)))
        }
        ByteRangeSpec::From { start } => {
            if start >= total_len {
                return Err(RangeResolveError::NotSatisfiable);
            }
            Ok((start, total_len - 1))
        }
        ByteRangeSpec::Suffix { len } => {
            if len == 0 {
                return Err(RangeResolveError::NotSatisfiable);
            }
            let start = total_len.saturating_sub(len);
            Ok((start, total_len - 1))
        }
    }
}

fn etag_matches_if_match(if_match: &str, current_etag: &str) -> bool {
    let trimmed = if_match.trim();
    if trimmed == "*" {
        return true;
    }
    for part in trimmed.split(',') {
        let candidate = part.trim();
        if candidate.starts_with("W/") {
            continue;
        }
        if candidate == current_etag {
            return true;
        }
    }
    false
}

fn etag_matches_if_range(if_range: &str, current_etag: &str) -> bool {
    let trimmed = if_range.trim();
    !trimmed.starts_with("W/") && trimmed == current_etag
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_html_attr(input: &str) -> String {
    escape_html_text(input)
}

fn decode_basic_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(rel_semi) = bytes[i + 1..].iter().position(|&b| b == b';')
            && rel_semi <= 12
        {
            let entity = &input[i + 1..i + 1 + rel_semi];
            let decoded = if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = entity.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                match entity.to_ascii_lowercase().as_str() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "colon" => Some(':'),
                    "tab" => Some('\t'),
                    "newline" => Some('\n'),
                    _ => None,
                }
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i += rel_semi + 2;
                continue;
            }
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalized_for_scheme_check(raw: &str) -> String {
    decode_basic_html_entities(raw)
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && !ch.is_control())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn is_forbidden_uri_value(raw: &str) -> bool {
    let norm = normalized_for_scheme_check(raw);
    norm.starts_with("javascript:")
        || norm.starts_with("vbscript:")
        || norm.starts_with("data:text/html")
        || norm.starts_with("data:image/svg+xml")
        || norm.starts_with("http://")
        || norm.starts_with("https://")
        || norm.starts_with("//")
        || norm.starts_with("ftp://")
        || norm.starts_with("file:")
}

fn is_safe_html_img_src(raw: &str) -> bool {
    let norm = normalized_for_scheme_check(raw);
    [
        "data:image/png;base64,",
        "data:image/jpeg;base64,",
        "data:image/webp;base64,",
        "data:image/gif;base64,",
    ]
    .iter()
    .any(|prefix| norm.starts_with(prefix))
}

fn is_safe_html_href(raw: &str) -> bool {
    let decoded = decode_basic_html_entities(raw);
    let trimmed = decoded.trim();
    trimmed.starts_with('#')
        && !trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_ascii_whitespace())
}

fn is_safe_svg_fragment_ref(value: &str) -> bool {
    let decoded = decode_basic_html_entities(value);
    let trimmed = decoded.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.contains("url(") {
        return !is_forbidden_uri_value(trimmed)
            && !lower.contains("http://")
            && !lower.contains("https://")
            && !lower.contains("javascript:")
            && !lower.contains("vbscript:")
            && !lower.contains("data:");
    }
    let Some(start) = lower.find("url(") else {
        return false;
    };
    let rest = &trimmed[start + 4..];
    let Some(end) = rest.find(')') else {
        return false;
    };
    let inner = rest[..end].trim().trim_matches(['"', '\'']);
    let Some(id) = inner.strip_prefix('#') else {
        return false;
    };
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_tag_attrs(raw: &str) -> Vec<(String, Option<String>)> {
    let mut attrs = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'/' | b'>')
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let v = raw[vstart..i].to_string();
                if i < bytes.len() {
                    i += 1;
                }
                Some(v)
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                Some(raw[vstart..i].to_string())
            }
        } else {
            None
        };
        attrs.push((name, val));
    }
    attrs
}

fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn split_tag_name_and_attrs(raw: &str) -> (&str, &str, bool) {
    let trimmed = raw.trim();
    let self_closing = trimmed.ends_with('/');
    let body = trimmed
        .strip_suffix('/')
        .map(str::trim_end)
        .unwrap_or(trimmed);
    let split_at = body
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(body.len());
    (&body[..split_at], &body[split_at..], self_closing)
}

fn sanitize_html_attrs(tag: &str, raw_attrs: &str) -> String {
    let mut out = String::new();
    for (name, val) in parse_tag_attrs(raw_attrs) {
        if name.starts_with("on")
            || matches!(
                name.as_str(),
                "style"
                    | "srcdoc"
                    | "srcset"
                    | "formaction"
                    | "action"
                    | "xlink:href"
                    | "ping"
                    | "background"
                    | "poster"
                    | "data"
                    | "codebase"
                    | "manifest"
                    | "xmlns"
            )
        {
            continue;
        }
        let allowed = match name.as_str() {
            "id" | "class" | "title" | "dir" | "lang" | "role" => true,
            "colspan" | "rowspan" | "scope" | "headers" => matches!(tag, "th" | "td"),
            "start" | "reversed" | "type" => matches!(tag, "ol" | "li"),
            "open" => tag == "details",
            "href" => tag == "a" && val.as_deref().is_some_and(is_safe_html_href),
            "src" => tag == "img" && val.as_deref().is_some_and(is_safe_html_img_src),
            "alt" | "width" | "height" => tag == "img",
            _ => false,
        };
        if !allowed {
            continue;
        }
        if let Some(v) = val {
            if name != "src" && is_forbidden_uri_value(&v) {
                continue;
            }
            let decoded = decode_basic_html_entities(&v);
            out.push(' ');
            out.push_str(&name);
            out.push_str("=\"");
            out.push_str(&escape_html_attr(&decoded));
            out.push('"');
        } else if matches!(name.as_str(), "open" | "reversed") {
            out.push(' ');
            out.push_str(&name);
        }
    }
    out
}

fn sanitize_svg_attrs(tag: &str, raw_attrs: &str) -> String {
    let mut out = String::new();
    for (name, val) in parse_tag_attrs(raw_attrs) {
        if name.starts_with("on")
            || matches!(
                name.as_str(),
                "style" | "href" | "xlink:href" | "src" | "data" | "formaction"
            )
        {
            continue;
        }
        if !SVG_ALLOWED_ATTRS.contains(&name.as_str()) {
            continue;
        }
        let Some(v) = val else {
            continue;
        };
        let decoded = decode_basic_html_entities(&v);
        if name == "xmlns" {
            if tag == "svg" && decoded.trim() == "http://www.w3.org/2000/svg" {
                out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
            }
            continue;
        }
        if SVG_URL_ATTRS.contains(&name.as_str()) {
            if !is_safe_svg_fragment_ref(&decoded) {
                continue;
            }
        } else {
            let lower = decoded.to_ascii_lowercase();
            if is_forbidden_uri_value(&decoded)
                || lower.contains("url(")
                || lower.contains("http://")
                || lower.contains("https://")
                || lower.contains("javascript:")
                || lower.contains("vbscript:")
                || lower.contains("data:")
            {
                continue;
            }
        }
        out.push(' ');
        out.push_str(&name);
        out.push_str("=\"");
        out.push_str(&escape_html_attr(&decoded));
        out.push('"');
    }
    out
}

fn sanitize_markup_allowlist(
    input: &str,
    drop_content_tags: &[&str],
    allowed_tags: &[&str],
    void_tags: &[&str],
    is_svg: bool,
) -> Result<String, ViewerError> {
    let mut out = String::with_capacity(input.len());
    let mut drop_stack: Vec<String> = Vec::new();
    let mut nodes = 0usize;
    let mut i = 0usize;

    while i < input.len() {
        let Some(rel_lt) = input[i..].find('<') else {
            if drop_stack.is_empty() {
                let text = decode_basic_html_entities(&input[i..]);
                out.push_str(&escape_html_text(&text));
            }
            break;
        };
        let lt = i + rel_lt;
        if lt > i && drop_stack.is_empty() {
            let text = decode_basic_html_entities(&input[i..lt]);
            out.push_str(&escape_html_text(&text));
        }
        nodes += 1;
        if nodes > MAX_SANITIZE_NODES {
            return Err(ViewerError::too_large(
                "preview_too_large",
                "Markup exceeds maximum node count",
            ));
        }
        if input[lt..].starts_with("<!--") {
            let after = lt + 4;
            i = input[after..]
                .find("-->")
                .map(|pos| after + pos + 3)
                .unwrap_or(input.len());
            continue;
        }
        if input[lt..].starts_with("<?") {
            let after = lt + 2;
            i = input[after..]
                .find("?>")
                .map(|pos| after + pos + 2)
                .unwrap_or(input.len());
            continue;
        }
        if input[lt..].starts_with("<!") {
            let after = lt + 2;
            i = find_tag_end(input, after)
                .map(|pos| pos + 1)
                .unwrap_or(input.len());
            continue;
        }
        let Some(gt) = find_tag_end(input, lt + 1) else {
            break;
        };
        let inner = &input[lt + 1..gt];
        i = gt + 1;
        if let Some(close_raw) = inner.strip_prefix('/') {
            let close_name = close_raw
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(top) = drop_stack.last() {
                if *top == close_name {
                    drop_stack.pop();
                }
                continue;
            }
            if allowed_tags.contains(&close_name.as_str())
                && !void_tags.contains(&close_name.as_str())
            {
                out.push_str("</");
                out.push_str(&close_name);
                out.push('>');
            }
            continue;
        }
        let (raw_name, raw_attrs, self_closing) = split_tag_name_and_attrs(inner);
        let tag_name = raw_name.to_ascii_lowercase();
        if tag_name.is_empty()
            || !tag_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b':' || b == b'_')
        {
            continue;
        }
        if !drop_stack.is_empty() {
            if !self_closing
                && !void_tags.contains(&tag_name.as_str())
                && drop_stack.last().is_some_and(|top| *top == tag_name)
            {
                drop_stack.push(tag_name);
            }
            continue;
        }
        if drop_content_tags.contains(&tag_name.as_str()) {
            if !self_closing && !void_tags.contains(&tag_name.as_str()) {
                drop_stack.push(tag_name);
            }
            continue;
        }
        if !allowed_tags.contains(&tag_name.as_str()) {
            continue;
        }
        let attrs = if is_svg {
            sanitize_svg_attrs(&tag_name, raw_attrs)
        } else {
            sanitize_html_attrs(&tag_name, raw_attrs)
        };
        out.push('<');
        out.push_str(&tag_name);
        out.push_str(&attrs);
        if self_closing && is_svg {
            out.push_str(" />");
        } else {
            out.push('>');
        }
    }
    Ok(out)
}

pub fn sanitize_html_document(input: &str) -> Result<String, ViewerError> {
    sanitize_markup_allowlist(
        input,
        HTML_DROP_CONTENT_TAGS,
        HTML_ALLOWED_TAGS,
        HTML_VOID_TAGS,
        false,
    )
}

pub fn sanitize_svg_document(input: &str) -> Result<String, ViewerError> {
    sanitize_markup_allowlist(input, SVG_DROP_CONTENT_TAGS, SVG_ALLOWED_TAGS, &[], true)
}

fn apply_common_viewer_headers(headers: &mut HeaderMap) {
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert(
        http::header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        CROSS_ORIGIN_RESOURCE_POLICY_HEADER,
        HeaderValue::from_static("same-origin"),
    );
}

fn viewer_error_response(
    err: ViewerError,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let mut resp = json_error_opts(err.status, err.code, &err.message, csp_host, skip_csp);
    apply_common_viewer_headers(resp.headers_mut());
    resp
}

fn viewer_json_response<T: Serialize>(
    payload: &T,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let mut resp = json_response_opts(StatusCode::OK, payload, csp_host, skip_csp);
    apply_common_viewer_headers(resp.headers_mut());
    resp
}

pub fn is_local_owner_request(
    ingress_mode: &IngressMode,
    actor: &str,
    grant: ElevationGrant,
    recall_scope: &RecallScope,
) -> bool {
    matches!(ingress_mode, IngressMode::Local)
        && grant == ElevationGrant::Owner
        && actor.starts_with("desktop_owner:")
        && matches!(recall_scope, Ok(RecallProjectScope::Unrestricted))
}

enum ViewerEndpoint {
    Meta,
    Raw,
    Preview,
    Gallery,
}

fn parse_viewer_route(decoded_path: &str) -> Option<(String, ViewerEndpoint)> {
    let rest = decoded_path.strip_prefix("/api/projects/")?;
    let mut parts = rest.split('/');
    let project_id = parts.next()?.trim();
    if project_id.is_empty() {
        return None;
    }
    if parts.next()? != "files" {
        return None;
    }
    let sub = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let endpoint = match sub {
        "meta" => ViewerEndpoint::Meta,
        "raw" => ViewerEndpoint::Raw,
        "preview" => ViewerEndpoint::Preview,
        "gallery" => ViewerEndpoint::Gallery,
        _ => return None,
    };
    Some((project_id.to_string(), endpoint))
}

fn build_file_meta_response(
    rel_path: String,
    snap: &FileSnapshotMeta,
    head: &[u8],
) -> FileMetaResponse {
    let (viewer_kind, mime_type, is_executable) = classify_file(&rel_path, head, snap);
    let max_preview_bytes = viewer_kind.max_preview_bytes();
    let previewable =
        !is_executable && viewer_kind != ViewerKind::Binary && snap.size_bytes <= max_preview_bytes;
    let name = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_string();
    FileMetaResponse {
        exists: true,
        path: rel_path,
        name,
        size_bytes: snap.size_bytes,
        etag: snap.etag(),
        viewer_kind,
        mime_type,
        is_executable,
        previewable,
        max_preview_bytes,
    }
}

fn raw_content_type_and_disposition(meta: &FileMetaResponse) -> (String, String) {
    if meta.is_executable
        || matches!(
            meta.viewer_kind,
            ViewerKind::Binary | ViewerKind::Html | ViewerKind::Svg
        )
    {
        return (
            "application/octet-stream".to_string(),
            content_disposition_header(false, &meta.name),
        );
    }
    let ct = if meta.mime_type.starts_with("text/") || meta.mime_type == "application/json" {
        format!("{}; charset=utf-8", meta.mime_type)
    } else {
        meta.mime_type.clone()
    };
    (ct, content_disposition_header(true, &meta.name))
}

fn read_exact_range(
    file: &mut File,
    snap: &FileSnapshotMeta,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, ViewerError> {
    if end >= snap.size_bytes {
        return Err(ViewerError::conflict(
            "preview_changed",
            "Requested range exceeds snapshot size",
        ));
    }
    let len = end
        .checked_sub(start)
        .and_then(|d| d.checked_add(1))
        .ok_or_else(|| ViewerError::bad_request("invalid_range", "Invalid byte range"))?;
    if len > MAX_RAW_SERVE_BYTES {
        return Err(ViewerError::too_large(
            "preview_too_large",
            "Requested range exceeds limit",
        ));
    }
    let len_usize = usize::try_from(len)
        .map_err(|_| ViewerError::too_large("preview_too_large", "Range exceeds platform limit"))?;
    file.seek(SeekFrom::Start(start))
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot seek file"))?;
    let mut buf = Vec::with_capacity(len_usize);
    file.take(len)
        .read_to_end(&mut buf)
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
    if buf.len() != len_usize {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File length changed during range read",
        ));
    }
    Ok(buf)
}

fn handle_meta_blocking(root: &Path, segments: &[String]) -> Result<FileMetaResponse, ViewerError> {
    let (mut file, snap, _) = open_pinned_regular_file(root, segments)?;
    let head = read_pinned_file_prefix(&mut file, &snap, SNIFF_BYTES_LEN)?;
    let rel_path = segments.join("/");
    Ok(build_file_meta_response(rel_path, &snap, &head))
}

struct RawPayload {
    status: StatusCode,
    content_type: String,
    content_disposition: String,
    content_range: Option<String>,
    content_length: u64,
    etag: String,
    body: Vec<u8>,
}

fn handle_raw_blocking(
    root: &Path,
    segments: &[String],
    is_head: bool,
    if_match: Option<String>,
    if_range: Option<String>,
    range_header: Option<String>,
) -> Result<(RawPayload, Option<StatusCode>), ViewerError> {
    let (mut file, snap, root_id) = open_pinned_regular_file(root, segments)?;
    let head = read_pinned_file_prefix(&mut file, &snap, SNIFF_BYTES_LEN)?;
    let rel_path = segments.join("/");
    let meta = build_file_meta_response(rel_path, &snap, &head);
    let etag = meta.etag.clone();
    if let Some(im) = if_match.as_deref()
        && !etag_matches_if_match(im, &etag)
    {
        return Ok((
            RawPayload {
                status: StatusCode::PRECONDITION_FAILED,
                content_type: "application/json".to_string(),
                content_disposition: String::new(),
                content_range: None,
                content_length: 0,
                etag,
                body: Vec::new(),
            },
            Some(StatusCode::PRECONDITION_FAILED),
        ));
    }
    let range_allowed = match if_range.as_deref() {
        Some(ir) => etag_matches_if_range(ir, &etag),
        None => true,
    };
    let (content_type, content_disposition) = raw_content_type_and_disposition(&meta);
    let effective_range = if range_allowed {
        range_header.as_deref()
    } else {
        None
    };
    let payload = if let Some(raw_range) = effective_range {
        let (start, end) = match parse_single_byte_range(raw_range, snap.size_bytes) {
            Ok(bounds) => bounds,
            Err(RangeResolveError::InvalidSyntax) => {
                return Err(ViewerError::bad_request(
                    "invalid_range",
                    "Invalid Range header",
                ));
            }
            Err(RangeResolveError::NotSatisfiable) => {
                return Ok((
                    RawPayload {
                        status: StatusCode::RANGE_NOT_SATISFIABLE,
                        content_type: "application/json".to_string(),
                        content_disposition: String::new(),
                        content_range: Some(format!("bytes */{}", snap.size_bytes)),
                        content_length: 0,
                        etag,
                        body: Vec::new(),
                    },
                    Some(StatusCode::RANGE_NOT_SATISFIABLE),
                ));
            }
        };
        let body = if is_head {
            Vec::new()
        } else {
            read_exact_range(&mut file, &snap, start, end)?
        };
        let after = verify_strict_regular_single_link(
            &file
                .metadata()
                .map_err(|_| ViewerError::conflict("preview_changed", "File disappeared"))?,
        )?;
        let (recheck_root, _) =
            PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
        let recheck_id = recheck_root.identity().map_err(map_skill_bundle_err)?;
        if !snap.same_snapshot(&after) || recheck_id != root_id {
            return Err(ViewerError::conflict(
                "preview_changed",
                "File changed during range transfer",
            ));
        }
        RawPayload {
            status: StatusCode::PARTIAL_CONTENT,
            content_type,
            content_disposition,
            content_range: Some(format!("bytes {start}-{end}/{}", snap.size_bytes)),
            content_length: end - start + 1,
            etag,
            body,
        }
    } else {
        if snap.size_bytes > MAX_RAW_SERVE_BYTES {
            return Err(ViewerError::too_large(
                "preview_too_large",
                "File exceeds maximum raw serving limit",
            ));
        }
        let body = if is_head || snap.size_bytes == 0 {
            Vec::new()
        } else {
            read_exact_range(&mut file, &snap, 0, snap.size_bytes - 1)?
        };
        let after = verify_strict_regular_single_link(
            &file
                .metadata()
                .map_err(|_| ViewerError::conflict("preview_changed", "File disappeared"))?,
        )?;
        let (recheck_root, _) =
            PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
        let recheck_id = recheck_root.identity().map_err(map_skill_bundle_err)?;
        if !snap.same_snapshot(&after) || recheck_id != root_id {
            return Err(ViewerError::conflict(
                "preview_changed",
                "File changed during transfer",
            ));
        }
        RawPayload {
            status: StatusCode::OK,
            content_type,
            content_disposition,
            content_range: None,
            content_length: snap.size_bytes,
            etag,
            body,
        }
    };
    Ok((payload, None))
}

struct PreviewPayload {
    content_type: &'static str,
    etag: String,
    body: String,
}

fn handle_preview_blocking(
    root: &Path,
    segments: &[String],
) -> Result<PreviewPayload, ViewerError> {
    let (mut file, snap, root_id) = open_pinned_regular_file(root, segments)?;
    let head = read_pinned_file_prefix(&mut file, &snap, SNIFF_BYTES_LEN)?;
    let rel_path = segments.join("/");
    let (kind, _, is_exec) = classify_file(&rel_path, &head, &snap);
    if is_exec || !matches!(kind, ViewerKind::Html | ViewerKind::Svg) {
        return Err(ViewerError::unsupported(
            "preview_unsupported",
            "Only HTML and SVG files support sanitized preview",
        ));
    }
    let limit = kind.max_preview_bytes();
    if snap.size_bytes > limit {
        return Err(ViewerError::too_large(
            "preview_too_large",
            "File exceeds preview size limit",
        ));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
    let mut bytes = Vec::with_capacity(usize::try_from(snap.size_bytes).unwrap_or(0));
    file.by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
    let after = verify_strict_regular_single_link(
        &file
            .metadata()
            .map_err(|_| ViewerError::conflict("preview_changed", "File disappeared"))?,
    )?;
    let (recheck_root, _) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let recheck_id = recheck_root.identity().map_err(map_skill_bundle_err)?;
    if !snap.same_snapshot(&after) || recheck_id != root_id || bytes.len() as u64 != snap.size_bytes
    {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File changed during preview read",
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| ViewerError::unsupported("preview_unsupported", "Preview requires UTF-8"))?;
    let (content_type, sanitized) = match kind {
        ViewerKind::Html => ("text/html; charset=utf-8", sanitize_html_document(&text)?),
        ViewerKind::Svg => (
            "image/svg+xml; charset=utf-8",
            sanitize_svg_document(&text)?,
        ),
        _ => {
            return Err(ViewerError::unsupported(
                "preview_unsupported",
                "Unsupported preview format",
            ));
        }
    };
    Ok(PreviewPayload {
        content_type,
        etag: snap.etag(),
        body: sanitized,
    })
}

fn handle_gallery_blocking(
    root: &Path,
    dir_segments: &[String],
) -> Result<GalleryResponse, ViewerError> {
    let (root_handle, _) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let mut current = root_handle;
    for seg in dir_segments {
        if is_denied_segment(seg) {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Access to protected or secret directory is not allowed",
            ));
        }
        current = current
            .open_child_dir_no_follow(seg)
            .map_err(map_skill_bundle_err)?;
    }
    let (entries, mut truncated) = current
        .read_dir_entries_no_follow(MAX_GALLERY_SCAN_ENTRIES)
        .map_err(map_skill_bundle_err)?;
    let dir_prefix = dir_segments.join("/");
    let mut items = Vec::new();
    for entry in entries {
        if entry.kind != DirEntryKind::RegularFile {
            continue;
        }
        if is_denied_segment(&entry.name) {
            continue;
        }
        let Ok((mut file, meta)) = current.open_child_regular_file_no_follow(&entry.name) else {
            continue;
        };
        let Ok(snap) = verify_strict_regular_single_link(&meta) else {
            continue;
        };
        let Ok(head) = read_pinned_file_prefix(&mut file, &snap, SNIFF_BYTES_LEN) else {
            continue;
        };
        let rel_path = if dir_prefix.is_empty() {
            entry.name.clone()
        } else {
            format!("{dir_prefix}/{}", entry.name)
        };
        let meta_resp = build_file_meta_response(rel_path, &snap, &head);
        if !meta_resp.previewable {
            continue;
        }
        items.push(GalleryItem {
            index: 0,
            path: meta_resp.path,
            name: meta_resp.name,
            size_bytes: meta_resp.size_bytes,
            etag: meta_resp.etag,
            viewer_kind: meta_resp.viewer_kind,
            mime_type: meta_resp.mime_type,
            is_executable: meta_resp.is_executable,
            previewable: meta_resp.previewable,
            max_preview_bytes: meta_resp.max_preview_bytes,
        });
        if items.len() >= MAX_GALLERY_ITEMS {
            truncated = true;
            break;
        }
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    for (idx, item) in items.iter_mut().enumerate() {
        item.index = idx;
    }
    Ok(GalleryResponse {
        dir: dir_prefix,
        items,
        truncated,
    })
}

fn header_value_str(headers: &HeaderMap, name: &http::header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn build_raw_http_response(
    payload: RawPayload,
    special_status: Option<StatusCode>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    if let Some(status) = special_status {
        let (code, message) = match status {
            StatusCode::PRECONDITION_FAILED => (
                "preview_changed",
                "File version does not match If-Match header",
            ),
            StatusCode::RANGE_NOT_SATISFIABLE => (
                "range_not_satisfiable",
                "Requested byte range is outside file bounds",
            ),
            _ => ("invalid_request", "Request could not be satisfied"),
        };
        let mut resp = json_error_opts(status, code, message, csp_host, skip_csp);
        apply_common_viewer_headers(resp.headers_mut());
        if let Ok(etag_val) = HeaderValue::from_str(&payload.etag) {
            resp.headers_mut().insert(ETAG, etag_val);
        }
        if let Some(cr) = payload.content_range
            && let Ok(cr_val) = HeaderValue::from_str(&cr)
        {
            resp.headers_mut().insert(CONTENT_RANGE, cr_val);
        }
        resp.headers_mut()
            .insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        return resp;
    }
    let mut builder = Response::builder()
        .status(payload.status)
        .header(ACCEPT_RANGES, "bytes")
        .header(CONTENT_LENGTH, payload.content_length.to_string())
        .header(CONTENT_SECURITY_POLICY, FILE_RAW_CSP);
    if let Ok(ct) = HeaderValue::from_str(&payload.content_type) {
        builder = builder.header(CONTENT_TYPE, ct);
    }
    if let Ok(disp) = HeaderValue::from_str(&payload.content_disposition) {
        builder = builder.header(CONTENT_DISPOSITION, disp);
    }
    if let Ok(etag_val) = HeaderValue::from_str(&payload.etag) {
        builder = builder.header(ETAG, etag_val);
    }
    if let Some(cr) = payload.content_range
        && let Ok(cr_val) = HeaderValue::from_str(&cr)
    {
        builder = builder.header(CONTENT_RANGE, cr_val);
    }
    let mut resp = builder
        .body(Full::new(Bytes::from(payload.body)))
        .unwrap_or_else(|_| {
            json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "response_build_failed",
                "Failed to build file response",
                csp_host,
                skip_csp,
            )
        });
    apply_common_viewer_headers(resp.headers_mut());
    resp
}

pub async fn try_handle_file_viewer(
    method: &Method,
    decoded_path: &str,
    ctx: &FileViewerContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let (project_id, endpoint) = parse_viewer_route(decoded_path)?;
    if !matches!(*method, Method::GET | Method::HEAD) {
        return None;
    }
    if !is_local_owner_request(ctx.ingress_mode, ctx.actor, ctx.grant, ctx.recall_scope) {
        return Some(viewer_error_response(
            ViewerError::forbidden(
                "forbidden",
                "File viewer API is restricted to local owner sessions",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let pid = project_id.clone();
    let project = match run_db(ctx.db, move |db| Registry::project(db, &pid)).await {
        Ok(proj) => proj,
        Err(err) => {
            let mut resp = db_error_response_opts(err, ctx.csp_host, ctx.skip_csp);
            apply_common_viewer_headers(resp.headers_mut());
            return Some(resp);
        }
    };
    let root = PathBuf::from(project.path);
    let q: BTreeMap<String, String> = parse_query_map(ctx.raw_query);

    match endpoint {
        ViewerEndpoint::Meta => {
            let Some(req_path) = q.get("path").cloned() else {
                return Some(viewer_error_response(
                    ViewerError::bad_request("invalid_request", "Missing path query parameter"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let raw_val = match raw_query_param_unique(ctx.raw_query, "path") {
                Ok(v) => v,
                Err(err) => return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp)),
            };
            let segments = match validate_relative_viewer_path(&req_path, raw_val.as_deref(), false)
            {
                Ok(segs) => segs,
                Err(err) => {
                    return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp));
                }
            };
            let res =
                tokio::task::spawn_blocking(move || handle_meta_blocking(&root, &segments)).await;
            Some(match res {
                Ok(Ok(meta)) => viewer_json_response(&meta, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => viewer_error_response(err, ctx.csp_host, ctx.skip_csp),
                Err(_) => viewer_error_response(
                    ViewerError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "viewer_task_failed",
                        "File inspection failed",
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        ViewerEndpoint::Raw => {
            let Some(req_path) = q.get("path").cloned() else {
                return Some(viewer_error_response(
                    ViewerError::bad_request("invalid_request", "Missing path query parameter"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let raw_val = match raw_query_param_unique(ctx.raw_query, "path") {
                Ok(v) => v,
                Err(err) => return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp)),
            };
            let segments = match validate_relative_viewer_path(&req_path, raw_val.as_deref(), false)
            {
                Ok(segs) => segs,
                Err(err) => {
                    return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp));
                }
            };
            let is_head = *method == Method::HEAD;
            let if_match = header_value_str(ctx.headers, &IF_MATCH);
            let if_range = header_value_str(ctx.headers, &IF_RANGE);
            let range_header = header_value_str(ctx.headers, &RANGE);
            let res = tokio::task::spawn_blocking(move || {
                handle_raw_blocking(&root, &segments, is_head, if_match, if_range, range_header)
            })
            .await;
            Some(match res {
                Ok(Ok((payload, special))) => {
                    build_raw_http_response(payload, special, ctx.csp_host, ctx.skip_csp)
                }
                Ok(Err(err)) => viewer_error_response(err, ctx.csp_host, ctx.skip_csp),
                Err(_) => viewer_error_response(
                    ViewerError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "viewer_task_failed",
                        "File streaming failed",
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        ViewerEndpoint::Preview => {
            let Some(req_path) = q.get("path").cloned() else {
                return Some(viewer_error_response(
                    ViewerError::bad_request("invalid_request", "Missing path query parameter"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let raw_val = match raw_query_param_unique(ctx.raw_query, "path") {
                Ok(v) => v,
                Err(err) => return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp)),
            };
            let segments = match validate_relative_viewer_path(&req_path, raw_val.as_deref(), false)
            {
                Ok(segs) => segs,
                Err(err) => {
                    return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp));
                }
            };
            let res =
                tokio::task::spawn_blocking(move || handle_preview_blocking(&root, &segments))
                    .await;
            Some(match res {
                Ok(Ok(payload)) => {
                    let mut builder = Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, payload.content_type)
                        .header(CONTENT_SECURITY_POLICY, FILE_PREVIEW_CSP)
                        .header(CONTENT_LENGTH, payload.body.len().to_string());
                    if let Ok(etag_val) = HeaderValue::from_str(&payload.etag) {
                        builder = builder.header(ETAG, etag_val);
                    }
                    let mut resp = builder
                        .body(Full::new(Bytes::from(payload.body)))
                        .unwrap_or_else(|_| {
                            json_error_opts(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "response_build_failed",
                                "Failed to build preview response",
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        });
                    apply_common_viewer_headers(resp.headers_mut());
                    resp
                }
                Ok(Err(err)) => viewer_error_response(err, ctx.csp_host, ctx.skip_csp),
                Err(_) => viewer_error_response(
                    ViewerError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "viewer_task_failed",
                        "File preview failed",
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        ViewerEndpoint::Gallery => {
            let dir_req = q.get("dir").cloned().unwrap_or_default();
            let raw_val = match raw_query_param_unique(ctx.raw_query, "dir") {
                Ok(v) => v,
                Err(err) => return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp)),
            };
            let segments = match validate_relative_viewer_path(&dir_req, raw_val.as_deref(), true) {
                Ok(segs) => segs,
                Err(err) => {
                    return Some(viewer_error_response(err, ctx.csp_host, ctx.skip_csp));
                }
            };
            let res =
                tokio::task::spawn_blocking(move || handle_gallery_blocking(&root, &segments))
                    .await;
            Some(match res {
                Ok(Ok(gallery)) => viewer_json_response(&gallery, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => viewer_error_response(err, ctx.csp_host, ctx.skip_csp),
                Err(_) => viewer_error_response(
                    ViewerError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "viewer_task_failed",
                        "Gallery listing failed",
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("af-fv-unit-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn f1_path_validation_and_secret_segments_block_escapes_and_secrets() {
        for bad in [
            "",
            "/etc/passwd",
            "docs/",
            "../secret.txt",
            "docs/../../etc/passwd",
            "docs\\secret.txt",
            "docs/a\0b.txt",
            "./readme.md",
            "docs/./readme.md",
            "docs//readme.md",
            "C:secret.txt",
        ] {
            assert!(
                validate_relative_viewer_path(bad, None, false).is_err(),
                "expected reject for {bad:?}"
            );
        }
        assert!(
            validate_relative_viewer_path("docs/readme.md", Some("docs%252e%252e/x"), false)
                .is_err()
        );
        for secret in [
            ".env",
            ".env.local",
            ".env.production",
            ".git/config",
            ".ssh/id_rsa",
            ".ssh/id_ed25519",
            ".aws/credentials",
            ".agent-flow/state.json",
            "node_modules/pkg/index.js",
            "certs/server.pem",
            "certs/private.key",
            "id_rsa",
            "id_ed25519",
        ] {
            let err = validate_relative_viewer_path(secret, None, false)
                .expect_err(&format!("expected forbidden for {secret}"));
            assert_eq!(err.status, StatusCode::FORBIDDEN, "{secret}");
        }
        let ok = validate_relative_viewer_path("docs/guide.md", Some("docs%2Fguide.md"), false)
            .expect("valid nested path");
        assert_eq!(ok, vec!["docs", "guide.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn f1_pinned_open_rejects_symlinks_hardlinks_and_fifo() {
        use std::os::unix::fs::symlink;

        let root = unique_temp_dir("pinned");
        let outside = unique_temp_dir("outside");
        let secret_out = outside.join("secret.txt");
        fs::write(&secret_out, b"outside").expect("write outside");
        let safe = root.join("safe.txt");
        fs::write(&safe, b"hello").expect("write safe");
        let hard = root.join("hard.txt");
        fs::hard_link(&safe, &hard).expect("hard link");
        let link = root.join("link.txt");
        symlink(&secret_out, &link).expect("symlink");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).expect("mkdir sub");
        let dir_link = root.join("dir_link");
        symlink(&outside, &dir_link).expect("dir symlink");

        let hard_err = open_pinned_regular_file(&root, &["hard.txt".to_string()])
            .err()
            .expect("hardlink rejected");
        assert_eq!(hard_err.status, StatusCode::FORBIDDEN);
        let safe_after_hard_err = open_pinned_regular_file(&root, &["safe.txt".to_string()])
            .err()
            .expect("original with nlink=2 rejected");
        assert_eq!(safe_after_hard_err.status, StatusCode::FORBIDDEN);

        let sym_err = open_pinned_regular_file(&root, &["link.txt".to_string()])
            .err()
            .expect("symlink rejected");
        assert_eq!(sym_err.status, StatusCode::FORBIDDEN);
        let dir_sym_err =
            open_pinned_regular_file(&root, &["dir_link".to_string(), "secret.txt".to_string()])
                .err()
                .expect("dir symlink rejected");
        assert_eq!(dir_sym_err.status, StatusCode::FORBIDDEN);

        fs::remove_file(&hard).expect("remove hardlink");
        let (_f, snap, _) =
            open_pinned_regular_file(&root, &["safe.txt".to_string()]).expect("single link ok");
        assert_eq!(snap.nlink, 1);
        assert_eq!(snap.size_bytes, 5);

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn f3_html_and_svg_sanitizers_strip_active_and_external_vectors() {
        let html = r##"<!DOCTYPE html><html><body>
            <h1>Hello</h1>
            <script>alert(1)</script>
            <iframe src="https://evil.example/frame"></iframe>
            <object data="https://evil.example/obj"></object>
            <embed src="https://evil.example/emb">
            <foreignObject><div>x</div></foreignObject>
            <style>body{background:url(https://evil.example/bg.png)}</style>
            <p onclick="alert(2)" style="color:url(https://evil.example/c)">Safe text</p>
            <a href="javascript:alert(3)">BadJS</a>
            <a href="vbscript:msgbox(1)">BadVBS</a>
            <a href="data:text/html,<script>alert(4)</script>">BadData</a>
            <a href="https://evil.example/out">BadExt</a>
            <a href="#section">Anchor</a>
            <img src="x" onerror="alert(5)" alt="pic">
            <img src="https://evil.example/track.png" alt="track">
            <img src="data:image/png;base64,iVBORw0KGgo=" alt="ok">
        </body></html>"##;
        let clean_html = sanitize_html_document(html).expect("sanitize html");
        let lower = clean_html.to_ascii_lowercase();
        for banned in [
            "<script",
            "alert(",
            "<iframe",
            "<object",
            "<embed",
            "<foreignobject",
            "<style",
            "onclick",
            "onerror",
            "javascript:",
            "vbscript:",
            "data:text/html",
            "https://",
            "http://",
        ] {
            assert!(
                !lower.contains(banned),
                "found banned {banned} in {clean_html}"
            );
        }
        assert!(clean_html.contains("<h1>Hello</h1>"));
        assert!(clean_html.contains("Safe text"));
        assert!(clean_html.contains("href=\"#section\""));
        assert!(clean_html.contains("data:image/png;base64,iVBORw0KGgo="));

        let svg = r##"<?xml version="1.0"?>
            <!DOCTYPE svg [<!ENTITY xxe SYSTEM "https://evil.example/xxe">]>
            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" onload="alert(1)">
                <script>alert(2)</script>
                <foreignObject><p>bad</p></foreignObject>
                <image href="https://evil.example/img.png" />
                <use xlink:href="https://evil.example/use.svg#a" />
                <rect x="0" y="0" width="10" height="10" fill="url(https://evil.example/g)" onclick="alert(3)" />
                <circle cx="5" cy="5" r="4" fill="#123456" />
            </svg>"##;
        let clean_svg = sanitize_svg_document(svg).expect("sanitize svg");
        let svg_lower = clean_svg.to_ascii_lowercase();
        for banned in [
            "<!doctype",
            "<!entity",
            "<script",
            "<foreignobject",
            "onload",
            "onclick",
            "xlink:href",
            "evil.example",
            "javascript:",
            "<image",
            "<use",
        ] {
            assert!(
                !svg_lower.contains(banned),
                "found banned {banned} in {clean_svg}"
            );
        }
        assert!(clean_svg.contains("<circle"));
    }

    #[test]
    fn f4_byte_range_and_if_match_parsing() {
        assert_eq!(parse_single_byte_range("bytes=0-3", 10), Ok((0, 3)));
        assert_eq!(parse_single_byte_range("bytes=5-99", 10), Ok((5, 9)));
        assert_eq!(parse_single_byte_range("bytes=4-", 10), Ok((4, 9)));
        assert_eq!(parse_single_byte_range("bytes=-3", 10), Ok((7, 9)));
        assert_eq!(
            parse_single_byte_range("bytes=10-12", 10),
            Err(RangeResolveError::NotSatisfiable)
        );
        assert_eq!(
            parse_single_byte_range("bytes=-0", 10),
            Err(RangeResolveError::NotSatisfiable)
        );
        assert_eq!(
            parse_single_byte_range("bytes=0-0", 0),
            Err(RangeResolveError::NotSatisfiable)
        );
        assert_eq!(
            parse_single_byte_range("bytes=0-1, 2-3", 10),
            Err(RangeResolveError::InvalidSyntax)
        );
        assert!(etag_matches_if_match("\"abc\"", "\"abc\""));
        assert!(!etag_matches_if_match("\"old\"", "\"new\""));
        assert!(!etag_matches_if_match("W/\"abc\"", "\"abc\""));
        assert!(etag_matches_if_range("\"abc\"", "\"abc\""));
        assert!(!etag_matches_if_range("\"old\"", "\"new\""));
    }

    #[test]
    fn f7_classify_flags_executables_and_sniffs_magic_bytes() {
        let plain = FileSnapshotMeta {
            dev: 1,
            ino: 1,
            size_bytes: 16,
            mtime_nanos: 1,
            unix_mode: Some(0o644),
            nlink: 1,
        };
        let exec_mode = FileSnapshotMeta {
            unix_mode: Some(0o755),
            ..plain.clone()
        };
        let (k, _, is_exec) = classify_file("scripts/run.sh", b"#!/bin/sh", &plain);
        assert_eq!(k, ViewerKind::Executable);
        assert!(is_exec);
        let (k, _, is_exec) = classify_file("Tool.app/Contents/Info.plist", b"abc", &plain);
        assert_eq!(k, ViewerKind::Executable);
        assert!(is_exec);
        let (k, _, is_exec) = classify_file("app.exe", b"abc", &plain);
        assert_eq!(k, ViewerKind::Executable);
        assert!(is_exec);
        let (k, _, is_exec) = classify_file("notes", b"plain text", &exec_mode);
        assert_eq!(k, ViewerKind::Executable);
        assert!(is_exec);
        let (k, mime, is_exec) = classify_file("photo.dat", b"\x89PNG\r\n\x1a\n1234", &plain);
        assert_eq!(k, ViewerKind::Image);
        assert_eq!(mime, "image/png");
        assert!(!is_exec);
        let (k, _, is_exec) = classify_file("photo.bin", b"\x89PNG\r\n\x1a\n1234", &plain);
        assert_eq!(k, ViewerKind::Executable);
        assert!(is_exec);
        let (k, mime, is_exec) = classify_file("fake.png", b"not a png", &plain);
        assert_eq!(k, ViewerKind::Binary);
        assert_eq!(mime, "application/octet-stream");
        assert!(!is_exec);
    }
}
