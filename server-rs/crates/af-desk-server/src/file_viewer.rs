use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_policy::ElevationGrant;
use af_protocol::file_guard::is_executable_name_and_mode;
use af_protocol::policy::{
    fold_path_case, is_protected_write_target, normalize_slash_path, path_equals_or_under_folded,
    resolve_path_for_policy_strict, usual_path_spelling,
};
use af_skill_bundle::SkillBundleError;
use af_skill_bundle::fs_no_follow::{
    DirEntryKind, DirIdentity, PinnedDirHandle, dir_identity_for_existing_path,
};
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
use crate::policy_shadow::LoginGuard;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const FILE_PREVIEW_CSP: &str = "default-src 'none'; img-src data:; sandbox";
pub const FILE_RAW_CSP: &str = "default-src 'none'; sandbox";
pub const CROSS_ORIGIN_RESOURCE_POLICY_HEADER: &str = "cross-origin-resource-policy";
pub const MAX_TEXT_PREVIEW_BYTES: u64 = 1024 * 1024;
pub const MAX_SVG_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_IMAGE_PREVIEW_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_PDF_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MEDIA_PREVIEW_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RAW_SERVE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RAW_OPEN_RANGE_CHUNK_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_CONFIG_FILE_BYTES: u64 = 2 * 1024 * 1024;
const ETAG_HASH_BUF_BYTES: usize = 64 * 1024;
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
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "filter",
    "feGaussianBlur",
    "feOffset",
    "feBlend",
    "feComposite",
    "feColorMatrix",
];

const SVG_ALLOWED_ATTRS: &[&str] = &[
    "xmlns",
    "viewBox",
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
    "gradientUnits",
    "gradientTransform",
    "patternUnits",
    "spreadMethod",
    "markerWidth",
    "markerHeight",
    "refX",
    "refY",
    "textLength",
    "lengthAdjust",
    "id",
    "font-family",
    "font-size",
    "font-weight",
    "text-anchor",
    "dominant-baseline",
    "dx",
    "dy",
    "preserveAspectRatio",
    "version",
    "stdDeviation",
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
    pub data_dir: &'a Path,
    pub ingress_mode: &'a IngressMode,
    pub actor: &'a str,
    pub grant: ElevationGrant,
    pub recall_scope: &'a RecallScope,
    pub raw_query: Option<&'a str>,
    pub headers: &'a HeaderMap,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

pub struct ViewerProtectedDirs {
    data_dir_folded: String,
    login_guard: LoginGuard,
    protected_dir_ids: BTreeSet<DirIdentity>,
}

impl ViewerProtectedDirs {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        let home = std::env::var("HOME").ok();
        Self::for_data_dir_and_home(data_dir, home.as_deref())
    }

    pub fn for_data_dir_and_home(data_dir: &Path, home: Option<&str>) -> Self {
        let resolved_data =
            resolve_path_for_policy_strict(data_dir).unwrap_or_else(|| data_dir.to_path_buf());
        let data_dir_folded =
            fold_path_case(&normalize_slash_path(&resolved_data.to_string_lossy()));
        let login_guard = LoginGuard::for_home(&resolved_data, home);
        let mut protected_dir_ids = BTreeSet::new();
        for candidate in [
            data_dir.to_path_buf(),
            resolved_data.clone(),
            data_dir.join("vault"),
            resolved_data.join("vault"),
        ] {
            if let Some(id) = dir_identity_for_existing_path(&candidate) {
                protected_dir_ids.insert(id);
            }
        }
        for dir in &login_guard.resolved_dirs {
            if let Some(id) = dir_identity_for_existing_path(Path::new(dir)) {
                protected_dir_ids.insert(id);
            }
        }
        Self {
            data_dir_folded,
            login_guard,
            protected_dir_ids,
        }
    }

    fn is_abs_target_protected(&self, target: &Path) -> bool {
        let Some(usual_target) = usual_path_spelling(target) else {
            return true;
        };
        let target_norm = normalize_slash_path(&usual_target.to_string_lossy());
        let target_folded = fold_path_case(&target_norm);
        if path_equals_or_under_folded(&target_folded, &self.data_dir_folded) {
            return true;
        }
        self.login_guard.blocks_by_name(target)
            || is_protected_write_target(&target_norm, &self.login_guard.resolved_dirs)
    }

    fn is_dir_protected(&self, id: DirIdentity, path: &Path) -> bool {
        self.protected_dir_ids.contains(&id) || self.is_abs_target_protected(path)
    }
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

fn verify_snapshot_unchanged(
    file: &File,
    snap: &FileSnapshotMeta,
    root: Option<&Path>,
    root_id: Option<DirIdentity>,
    context: &str,
) -> Result<(), ViewerError> {
    let meta = file
        .metadata()
        .map_err(|_| ViewerError::conflict("preview_changed", "File disappeared"))?;
    let after = FileSnapshotMeta::from_metadata(&meta);
    if !snap.same_snapshot(&after) {
        return Err(ViewerError::conflict("preview_changed", context));
    }
    let _ = verify_strict_regular_single_link(&meta)?;
    if let (Some(root_path), Some(expected_id)) = (root, root_id) {
        let (recheck_root, _) =
            PinnedDirHandle::open_trusted_root(root_path).map_err(map_skill_bundle_err)?;
        let recheck_id = recheck_root.identity().map_err(map_skill_bundle_err)?;
        if recheck_id != expected_id {
            return Err(ViewerError::conflict("preview_changed", context));
        }
    }
    Ok(())
}

fn new_strong_etag_hasher(snap: &FileSnapshotMeta) -> Sha256 {
    let mut hasher = Sha256::new();
    hasher.update(b"af-fv-etag-v2\0");
    hasher.update(snap.dev.to_be_bytes());
    hasher.update(b":");
    hasher.update(snap.ino.to_be_bytes());
    hasher.update(b":");
    hasher.update(snap.size_bytes.to_be_bytes());
    hasher.update(b":");
    hasher.update(snap.mtime_nanos.to_be_bytes());
    hasher.update(b":full:");
    hasher
}

fn compute_strong_etag(file: &mut File, snap: &FileSnapshotMeta) -> Result<String, ViewerError> {
    let mut hasher = new_strong_etag_hasher(snap);
    file.seek(SeekFrom::Start(0))
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot seek file"))?;
    let mut buf = [0u8; ETAG_HASH_BUF_BYTES];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > snap.size_bytes {
            return Err(ViewerError::conflict(
                "preview_changed",
                "File grew while hashing",
            ));
        }
        hasher.update(&buf[..n]);
    }
    if total != snap.size_bytes {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File changed while hashing",
        ));
    }
    verify_snapshot_unchanged(file, snap, None, None, "File changed while hashing")?;
    let digest = hasher.finalize();
    Ok(format!("\"{digest:x}\""))
}

fn read_full_with_strong_etag(
    file: &mut File,
    snap: &FileSnapshotMeta,
    max_bytes: u64,
    root: &Path,
    root_id: DirIdentity,
) -> Result<(Vec<u8>, String), ViewerError> {
    if snap.size_bytes > max_bytes {
        return Err(ViewerError::too_large(
            "preview_too_large",
            "File exceeds maximum raw serving limit",
        ));
    }
    let cap = usize::try_from(snap.size_bytes)
        .map_err(|_| ViewerError::too_large("preview_too_large", "File exceeds platform limit"))?;
    let mut hasher = new_strong_etag_hasher(snap);
    file.seek(SeekFrom::Start(0))
        .map_err(|_| ViewerError::not_found("file_not_found", "Cannot seek file"))?;
    let mut body = Vec::with_capacity(cap);
    let mut buf = [0u8; ETAG_HASH_BUF_BYTES];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|_| ViewerError::not_found("file_not_found", "Cannot read file"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > snap.size_bytes || total > max_bytes {
            return Err(ViewerError::conflict(
                "preview_changed",
                "File grew while reading",
            ));
        }
        hasher.update(&buf[..n]);
        body.extend_from_slice(&buf[..n]);
    }
    if total != snap.size_bytes {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File changed while reading",
        ));
    }
    verify_snapshot_unchanged(
        file,
        snap,
        Some(root),
        Some(root_id),
        "File changed during transfer",
    )?;
    let digest = hasher.finalize();
    Ok((body, format!("\"{digest:x}\"")))
}

pub fn open_pinned_regular_file(
    root: &Path,
    segments: &[String],
) -> Result<(File, FileSnapshotMeta, DirIdentity), ViewerError> {
    open_pinned_regular_file_with_protected(root, segments, None)
}

pub fn open_pinned_regular_file_with_protected(
    root: &Path,
    segments: &[String],
    protected: Option<&ViewerProtectedDirs>,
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
    let (root_handle, resolved_root) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let root_id = root_handle.identity().map_err(map_skill_bundle_err)?;
    if protected.is_some_and(|pd| pd.is_dir_protected(root_id, &resolved_root)) {
        return Err(ViewerError::forbidden(
            "forbidden_file",
            "Access to protected directory is not allowed",
        ));
    }
    let seg_refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    let mut cur_path = resolved_root.clone();
    let (file, meta) = root_handle
        .traverse_and_open_regular_file_no_follow(&seg_refs, |seg, dir_handle| {
            if is_denied_segment(seg) {
                return Err(SkillBundleError::rejected(
                    "protected_dir",
                    "Protected directory blocked",
                ));
            }
            cur_path.push(seg);
            if let Some(pd) = protected {
                let dir_id = dir_handle.identity()?;
                if pd.is_dir_protected(dir_id, &cur_path) {
                    return Err(SkillBundleError::rejected(
                        "protected_dir",
                        "Protected directory blocked",
                    ));
                }
            }
            Ok(())
        })
        .map_err(map_skill_bundle_err)?;
    if let Some(leaf) = seg_refs.last() {
        cur_path.push(leaf);
        if protected.is_some_and(|pd| pd.is_abs_target_protected(&cur_path)) {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Access to protected or secret path is not allowed",
            ));
        }
    }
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

pub struct PinnedConfigFileRead {
    pub bytes: Vec<u8>,
    pub snap: FileSnapshotMeta,
}

pub enum ConfigFileReadOutcome {
    Missing,
    File(PinnedConfigFileRead),
}

pub fn read_pinned_config_file(
    base_dir: &Path,
    normalized_rel: &str,
    max_bytes: u64,
) -> Result<ConfigFileReadOutcome, ViewerError> {
    let trimmed = normalized_rel
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains('\\') || seg.contains('\0') {
            return Err(ViewerError::bad_request(
                "invalid_path",
                "Path escapes root directory",
            ));
        }
        segments.push(seg);
    }
    let Some(&leaf_name) = segments.last() else {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path must not be empty",
        ));
    };
    if is_forbidden_secret_filename_only(leaf_name) {
        return Err(ViewerError::forbidden(
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
        ));
    }
    let clean_rel = segments.join("/");
    let (mut file, snap) = match open_pinned_regular_file_unchecked_segments(base_dir, &clean_rel) {
        Ok(opened) => opened,
        Err(err) if err.status == StatusCode::NOT_FOUND => {
            return Ok(ConfigFileReadOutcome::Missing);
        }
        Err(err) => return Err(err),
    };
    if snap.size_bytes > max_bytes {
        return Err(ViewerError::too_large(
            "file_too_large",
            "File exceeds 2 MiB read limit",
        ));
    }
    let bytes = read_pinned_file_prefix(&mut file, &snap, max_bytes as usize)?;
    Ok(ConfigFileReadOutcome::File(PinnedConfigFileRead {
        bytes,
        snap,
    }))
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
    let root_id = root_handle.identity().map_err(map_skill_bundle_err)?;
    let (file, meta) = root_handle
        .traverse_and_open_regular_file_no_follow(&segments, |_, _| Ok(()))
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
    Ok((file, snap))
}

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
    #[cfg(not(unix))]
    if rel.contains('\\') {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path contains forbidden separator",
        ));
    }
    let trimmed = rel.trim_start_matches('/');
    let mut owned = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ViewerError::bad_request(
                "invalid_path",
                "Path escapes root directory",
            ));
        }
        if is_denied_segment(seg)
            || seg
                .split('\\')
                .filter(|s| !s.is_empty())
                .any(is_denied_segment)
        {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Access to protected or secret path is not allowed",
            ));
        }
        owned.push(seg.to_string());
    }
    if owned.is_empty() {
        return Err(ViewerError::bad_request(
            "invalid_path",
            "Path must not be empty",
        ));
    }
    #[cfg(unix)]
    if owned.iter().any(|seg| seg.contains('\\')) {
        let (root_handle, _) =
            PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
        let root_id = root_handle.identity().map_err(map_skill_bundle_err)?;
        let seg_refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let (file, meta) = root_handle
            .traverse_and_open_literal_regular_file_no_follow(&seg_refs, |seg, _| {
                if is_denied_segment(seg)
                    || seg
                        .split('\\')
                        .filter(|s| !s.is_empty())
                        .any(is_denied_segment)
                {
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
        return Ok((file, snap));
    }
    let (file, snap, _) = open_pinned_regular_file(root, &owned)?;
    Ok((file, snap))
}

pub fn read_pinned_file_bytes(
    root: &Path,
    rel: &str,
    max_bytes: u64,
) -> Result<(Vec<u8>, FileSnapshotMeta), ViewerError> {
    let segs = validate_relative_viewer_path(rel, None, false)?;
    let (mut file, snap, root_id) = open_pinned_regular_file(root, &segs)?;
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
    verify_snapshot_unchanged(
        &file,
        &snap,
        Some(root),
        Some(root_id),
        "File changed while reading",
    )?;
    if buf.len() as u64 != snap.size_bytes {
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
    verify_snapshot_unchanged(file, snap, None, None, "File changed while reading")?;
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

fn parse_single_byte_range_with_open_flag(
    header: &str,
    total_len: u64,
) -> Result<(u64, u64, bool), RangeResolveError> {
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
            Ok((start, end.min(total_len - 1), false))
        }
        ByteRangeSpec::From { start } => {
            if start >= total_len {
                return Err(RangeResolveError::NotSatisfiable);
            }
            Ok((start, total_len - 1, true))
        }
        ByteRangeSpec::Suffix { len } => {
            if len == 0 {
                return Err(RangeResolveError::NotSatisfiable);
            }
            let start = total_len.saturating_sub(len);
            Ok((start, total_len - 1, false))
        }
    }
}

pub fn parse_single_byte_range(
    header: &str,
    total_len: u64,
) -> Result<(u64, u64), RangeResolveError> {
    let (start, end, _) = parse_single_byte_range_with_open_flag(header, total_len)?;
    Ok((start, end))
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
            && let Some(rel_semi) = bytes[i + 1..bytes.len().min(i + 14)]
                .iter()
                .position(|&b| b == b';')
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

fn contains_css_url_call(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b"url" {
            let prev_is_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b'-');
            if !prev_is_ident {
                let mut j = i + 3;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'(' {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn is_safe_svg_fallback_color(token: &str) -> bool {
    if token.eq_ignore_ascii_case("none") {
        return true;
    }
    if let Some(hex) = token.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphabetic())
}

fn contains_dangerous_svg_css(decoded: &str, lower: &str, block_url_call: bool) -> bool {
    decoded.contains('\\')
        || decoded.contains("/*")
        || decoded.contains("//")
        || decoded.chars().any(char::is_control)
        || (block_url_call && contains_css_url_call(lower))
        || lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("javascript:")
        || lower.contains("vbscript:")
        || lower.contains("data:")
        || lower.contains("ftp://")
        || lower.contains("file:")
        || lower.contains("expression(")
        || lower.contains("@import")
}

fn is_safe_svg_fragment_ref(value: &str) -> bool {
    let decoded = decode_basic_html_entities(value);
    let trimmed = decoded.trim();
    let lower = trimmed.to_ascii_lowercase();
    if contains_dangerous_svg_css(&decoded, &lower, false) {
        return false;
    }
    if !contains_css_url_call(&lower) {
        return !is_forbidden_uri_value(trimmed);
    }
    if lower.matches("url(").count() != 1 || !lower.starts_with("url(") {
        return false;
    }
    let rest = &trimmed[4..];
    let Some(end) = rest.find(')') else {
        return false;
    };
    let inner = rest[..end].trim();
    let unquoted = if let Some(after_q) = inner.strip_prefix('"') {
        let Some(stripped) = after_q.strip_suffix('"') else {
            return false;
        };
        stripped
    } else if let Some(after_q) = inner.strip_prefix('\'') {
        let Some(stripped) = after_q.strip_suffix('\'') else {
            return false;
        };
        stripped
    } else if inner.contains('"') || inner.contains('\'') {
        return false;
    } else {
        inner
    };
    let Some(id) = unquoted.strip_prefix('#') else {
        return false;
    };
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return false;
    }
    let trailing = rest[end + 1..].trim();
    trailing.is_empty() || is_safe_svg_fallback_color(trailing)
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

fn find_declaration_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    let mut bracket_depth = 0usize;
    while i < bytes.len() {
        if quote.is_none() && bytes[i..].starts_with(b"<!--") {
            let after = i + 4;
            i = input[after..]
                .find("-->")
                .map(|pos| after + pos + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' => bracket_depth += 1,
                b']' => bracket_depth = bracket_depth.saturating_sub(1),
                b'>' if bracket_depth == 0 => return Some(i),
                _ => {}
            }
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
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '/')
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
        let Some(&canonical_name) = SVG_ALLOWED_ATTRS
            .iter()
            .find(|attr| attr.eq_ignore_ascii_case(&name))
        else {
            continue;
        };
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
                || contains_dangerous_svg_css(&decoded, &lower, true)
            {
                continue;
            }
        }
        out.push(' ');
        out.push_str(canonical_name);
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
        if input[lt..].starts_with("<![CDATA[") {
            let after = lt + 9;
            i = input[after..]
                .find("]]>")
                .map(|pos| after + pos + 3)
                .unwrap_or(input.len());
            continue;
        }
        if input[lt..].starts_with("<!") {
            let after = lt + 2;
            i = find_declaration_end(input, after)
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
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(top) = drop_stack.last() {
                if *top == close_name {
                    drop_stack.pop();
                }
                continue;
            }
            if let Some(&canonical_close) = allowed_tags
                .iter()
                .find(|t| t.eq_ignore_ascii_case(&close_name))
                && !void_tags.contains(&close_name.as_str())
            {
                out.push_str("</");
                out.push_str(canonical_close);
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
        let is_html_foreign_root = !is_svg && matches!(tag_name.as_str(), "svg" | "math");
        let effective_self_closing = self_closing && (is_svg || is_html_foreign_root);
        if !drop_stack.is_empty() {
            if !effective_self_closing
                && !void_tags.contains(&tag_name.as_str())
                && drop_stack.last().is_some_and(|top| *top == tag_name)
            {
                drop_stack.push(tag_name);
            }
            continue;
        }
        if drop_content_tags.contains(&tag_name.as_str()) {
            if !effective_self_closing && !void_tags.contains(&tag_name.as_str()) {
                drop_stack.push(tag_name);
            }
            continue;
        }
        let Some(&canonical_tag) = allowed_tags
            .iter()
            .find(|t| t.eq_ignore_ascii_case(&tag_name))
        else {
            continue;
        };
        let attrs = if is_svg {
            sanitize_svg_attrs(&tag_name, raw_attrs)
        } else {
            sanitize_html_attrs(&tag_name, raw_attrs)
        };
        out.push('<');
        out.push_str(canonical_tag);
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
    etag: String,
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
        etag,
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

fn handle_meta_blocking(
    root: &Path,
    segments: &[String],
    protected: &ViewerProtectedDirs,
) -> Result<FileMetaResponse, ViewerError> {
    let (mut file, snap, root_id) =
        open_pinned_regular_file_with_protected(root, segments, Some(protected))?;
    let head = read_pinned_file_prefix(&mut file, &snap, SNIFF_BYTES_LEN)?;
    let etag = compute_strong_etag(&mut file, &snap)?;
    verify_snapshot_unchanged(
        &file,
        &snap,
        Some(root),
        Some(root_id),
        "File changed while inspecting metadata",
    )?;
    let rel_path = segments.join("/");
    Ok(build_file_meta_response(rel_path, &snap, &head, etag))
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

fn precondition_failed_payload(etag: String) -> RawPayload {
    RawPayload {
        status: StatusCode::PRECONDITION_FAILED,
        content_type: "application/json".to_string(),
        content_disposition: String::new(),
        content_range: None,
        content_length: 0,
        etag,
        body: Vec::new(),
    }
}

fn handle_raw_blocking(
    root: &Path,
    segments: &[String],
    protected: &ViewerProtectedDirs,
    is_head: bool,
    if_match: Option<String>,
    if_range: Option<String>,
    range_header: Option<String>,
) -> Result<(RawPayload, Option<StatusCode>), ViewerError> {
    let (mut file, snap, root_id) =
        open_pinned_regular_file_with_protected(root, segments, Some(protected))?;
    let rel_path = segments.join("/");
    if !is_head && range_header.is_none() {
        let (body, etag) =
            read_full_with_strong_etag(&mut file, &snap, MAX_RAW_SERVE_BYTES, root, root_id)?;
        if let Some(im) = if_match.as_deref()
            && !etag_matches_if_match(im, &etag)
        {
            return Ok((
                precondition_failed_payload(etag),
                Some(StatusCode::PRECONDITION_FAILED),
            ));
        }
        let head = &body[..body.len().min(SNIFF_BYTES_LEN)];
        let meta = build_file_meta_response(rel_path, &snap, head, etag.clone());
        let (content_type, content_disposition) = raw_content_type_and_disposition(&meta);
        return Ok((
            RawPayload {
                status: StatusCode::OK,
                content_type,
                content_disposition,
                content_range: None,
                content_length: snap.size_bytes,
                etag,
                body,
            },
            None,
        ));
    }
    let head = read_pinned_file_prefix(&mut file, &snap, SNIFF_BYTES_LEN)?;
    let etag = compute_strong_etag(&mut file, &snap)?;
    let meta = build_file_meta_response(rel_path, &snap, &head, etag.clone());
    if let Some(im) = if_match.as_deref()
        && !etag_matches_if_match(im, &etag)
    {
        return Ok((
            precondition_failed_payload(etag),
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
        let (start, mut end, is_open_ended) =
            match parse_single_byte_range_with_open_flag(raw_range, snap.size_bytes) {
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
        if is_open_ended {
            end = end.min(start.saturating_add(MAX_RAW_OPEN_RANGE_CHUNK_BYTES - 1));
        }
        let body = if is_head {
            Vec::new()
        } else {
            read_exact_range(&mut file, &snap, start, end)?
        };
        verify_snapshot_unchanged(
            &file,
            &snap,
            Some(root),
            Some(root_id),
            "File changed during range transfer",
        )?;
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
        verify_snapshot_unchanged(
            &file,
            &snap,
            Some(root),
            Some(root_id),
            "File changed during transfer",
        )?;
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
    protected: &ViewerProtectedDirs,
) -> Result<PreviewPayload, ViewerError> {
    let (mut file, snap, root_id) =
        open_pinned_regular_file_with_protected(root, segments, Some(protected))?;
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
    verify_snapshot_unchanged(
        &file,
        &snap,
        Some(root),
        Some(root_id),
        "File changed during preview read",
    )?;
    if bytes.len() as u64 != snap.size_bytes {
        return Err(ViewerError::conflict(
            "preview_changed",
            "File changed during preview read",
        ));
    }
    let mut hasher = new_strong_etag_hasher(&snap);
    hasher.update(&bytes);
    let etag = format!("\"{:x}\"", hasher.finalize());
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
        etag,
        body: sanitized,
    })
}

fn handle_gallery_blocking(
    root: &Path,
    dir_segments: &[String],
    protected: &ViewerProtectedDirs,
) -> Result<GalleryResponse, ViewerError> {
    let (root_handle, resolved_root) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let root_id = root_handle.identity().map_err(map_skill_bundle_err)?;
    if protected.is_dir_protected(root_id, &resolved_root) {
        return Err(ViewerError::forbidden(
            "forbidden_file",
            "Access to protected directory is not allowed",
        ));
    }
    let mut current = root_handle;
    let mut cur_path = resolved_root;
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
        cur_path.push(seg);
        let dir_id = current.identity().map_err(map_skill_bundle_err)?;
        if protected.is_dir_protected(dir_id, &cur_path) {
            return Err(ViewerError::forbidden(
                "forbidden_file",
                "Access to protected directory is not allowed",
            ));
        }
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
        if protected.is_abs_target_protected(&cur_path.join(&entry.name)) {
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
        let (viewer_kind, mime_type, is_executable) = classify_file(&rel_path, &head, &snap);
        let max_preview_bytes = viewer_kind.max_preview_bytes();
        let previewable = !is_executable
            && viewer_kind != ViewerKind::Binary
            && snap.size_bytes <= max_preview_bytes;
        if !previewable {
            continue;
        }
        let Ok(etag) = compute_strong_etag(&mut file, &snap) else {
            continue;
        };
        let name = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_string();
        items.push(GalleryItem {
            index: 0,
            path: rel_path,
            name,
            size_bytes: snap.size_bytes,
            etag,
            viewer_kind,
            mime_type,
            is_executable,
            previewable,
            max_preview_bytes,
        });
        if items.len() >= MAX_GALLERY_ITEMS {
            truncated = true;
            break;
        }
    }
    let (recheck_root, _) =
        PinnedDirHandle::open_trusted_root(root).map_err(map_skill_bundle_err)?;
    let recheck_id = recheck_root.identity().map_err(map_skill_bundle_err)?;
    if recheck_id != root_id {
        return Err(ViewerError::conflict(
            "preview_changed",
            "Project root changed during gallery listing",
        ));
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
    let protected = ViewerProtectedDirs::for_data_dir(ctx.data_dir);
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
            let res = tokio::task::spawn_blocking(move || {
                handle_meta_blocking(&root, &segments, &protected)
            })
            .await;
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
                handle_raw_blocking(
                    &root,
                    &segments,
                    &protected,
                    is_head,
                    if_match,
                    if_range,
                    range_header,
                )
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
            let res = tokio::task::spawn_blocking(move || {
                handle_preview_blocking(&root, &segments, &protected)
            })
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
            let res = tokio::task::spawn_blocking(move || {
                handle_gallery_blocking(&root, &segments, &protected)
            })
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

        let fifo = root.join("pipe.fifo");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("spawn mkfifo");
        assert!(status.success(), "mkfifo failed: {status}");
        let fifo_err = open_pinned_regular_file(&root, &["pipe.fifo".to_string()])
            .err()
            .expect("fifo rejected");
        assert_eq!(fifo_err.status, StatusCode::FORBIDDEN);

        let bs_sym = root.join("sym\\bad.txt");
        symlink(&secret_out, &bs_sym).expect("backslash symlink");
        let bs_sym_err = open_regular_file_for_session_read(&root, "sym\\bad.txt")
            .err()
            .expect("backslash symlink rejected");
        assert_eq!(bs_sym_err.status, StatusCode::FORBIDDEN);
        let bs_missing_err = open_regular_file_for_session_read(&root, "dir\\missing.txt")
            .err()
            .expect("missing backslash file rejected");
        assert_eq!(bs_missing_err.status, StatusCode::NOT_FOUND);
        let bs_secret_err = open_regular_file_for_session_read(&root, "foo\\.env")
            .err()
            .expect("backslash secret rejected");
        assert_eq!(bs_secret_err.status, StatusCode::FORBIDDEN);
        let bs_ok = root.join("back\\slash.txt");
        fs::write(&bs_ok, b"bs-ok").expect("write backslash regular");
        let (_f, bs_snap) =
            open_regular_file_for_session_read(&root, "back\\slash.txt").expect("pinned bs ok");
        assert_eq!(bs_snap.size_bytes, 5);

        fs::remove_file(&hard).expect("remove hardlink");
        let (_f, snap, _) =
            open_pinned_regular_file(&root, &["safe.txt".to_string()]).expect("single link ok");
        assert_eq!(snap.nlink, 1);
        assert_eq!(snap.size_bytes, 5);

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn r2_dynamic_protected_dirs_block_data_dir_vault_and_login_dirs() {
        let root = unique_temp_dir("protected-dirs");
        let proj = root.join("proj");
        let data_dir = proj.join("nested-data");
        let vault_dir = data_dir.join("vault");
        let fake_home = root.join("home");
        let nested_login = proj.join(".claude");
        let home_login = fake_home.join(".codex");
        fs::create_dir_all(&vault_dir).expect("mkdir vault");
        fs::create_dir_all(&nested_login).expect("mkdir nested login");
        fs::create_dir_all(&home_login).expect("mkdir home login");
        fs::write(proj.join("ok.txt"), b"ok").expect("write ok");
        fs::write(data_dir.join("state.json"), b"{}").expect("write state");
        fs::write(vault_dir.join("master.key"), b"key").expect("write key");
        fs::write(nested_login.join("cred.json"), b"{}").expect("write cred");
        fs::write(home_login.join("auth.json"), b"{}").expect("write auth");

        let pd_nested = ViewerProtectedDirs::for_data_dir_and_home(&data_dir, fake_home.to_str());
        for blocked in [
            vec!["nested-data".to_string(), "state.json".to_string()],
            vec![
                "nested-data".to_string(),
                "vault".to_string(),
                "master.key".to_string(),
            ],
        ] {
            let err = open_pinned_regular_file_with_protected(&proj, &blocked, Some(&pd_nested))
                .err()
                .expect("protected nested dir blocked");
            assert_eq!(err.status, StatusCode::FORBIDDEN, "{blocked:?}");
        }
        let gal_err = handle_gallery_blocking(&proj, &["nested-data".to_string()], &pd_nested)
            .err()
            .expect("gallery blocks data_dir");
        assert_eq!(gal_err.status, StatusCode::FORBIDDEN);
        let ok_res = open_pinned_regular_file_with_protected(
            &proj,
            &["ok.txt".to_string()],
            Some(&pd_nested),
        );
        assert!(ok_res.is_ok(), "sibling ok file must stay readable");

        let pd_home_is_proj =
            ViewerProtectedDirs::for_data_dir_and_home(&root.join("other-data"), proj.to_str());
        let login_err = open_pinned_regular_file_with_protected(
            &proj,
            &[".claude".to_string(), "cred.json".to_string()],
            Some(&pd_home_is_proj),
        )
        .err()
        .expect("provider login dir blocked");
        assert_eq!(login_err.status, StatusCode::FORBIDDEN);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r2_is_local_owner_request_requires_all_guards() {
        let ok_scope: RecallScope = Ok(RecallProjectScope::Unrestricted);
        let restricted_scope: RecallScope =
            Ok(RecallProjectScope::Projects(vec!["p1".to_string()]));
        assert!(is_local_owner_request(
            &IngressMode::Local,
            "desktop_owner:local-human",
            ElevationGrant::Owner,
            &ok_scope,
        ));
        assert!(!is_local_owner_request(
            &IngressMode::SshAttach { attach_port: 4100 },
            "desktop_owner:local-human",
            ElevationGrant::Owner,
            &ok_scope,
        ));
        assert!(!is_local_owner_request(
            &IngressMode::TailscaleServe {
                host: "desk.tail.ts.net".to_string(),
            },
            "desktop_owner:local-human",
            ElevationGrant::Owner,
            &ok_scope,
        ));
        assert!(!is_local_owner_request(
            &IngressMode::Local,
            "mobile:device-1",
            ElevationGrant::Owner,
            &ok_scope,
        ));
        assert!(!is_local_owner_request(
            &IngressMode::Local,
            "desktop_owner",
            ElevationGrant::Owner,
            &ok_scope,
        ));
        assert!(!is_local_owner_request(
            &IngressMode::Local,
            "desktop_owner:local-human",
            ElevationGrant::MobileStandard,
            &ok_scope,
        ));
        assert!(!is_local_owner_request(
            &IngressMode::Local,
            "desktop_owner:local-human",
            ElevationGrant::Owner,
            &restricted_scope,
        ));
    }

    #[test]
    fn r2_svg_css_url_escaping_case_preservation_doctype_and_html_self_closing() {
        let evil_svg = r##"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "https://evil.example/xxe">]>
            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" preserveAspectRatio="xMidYMid meet">
                <defs>
                    <linearGradient id="g1" gradientUnits="userSpaceOnUse" spreadMethod="pad">
                        <stop offset="0%" stop-color="#000" />
                    </linearGradient>
                    <clipPath id="c1"><rect x="0" y="0" width="10" height="10" /></clipPath>
                    <filter id="ok"><feGaussianBlur stdDeviation="2" /></filter>
                </defs>
                <rect x="0" y="0" width="10" height="10" filter="url(#ok) url(https://evil.example/f.svg#x)" />
                <rect x="1" y="1" width="10" height="10" fill="url(#ok) url(//evil.example/a)" />
                <rect x="2" y="2" width="10" height="10" filter="u\72l(//evil.example/f.svg#x)" />
                <rect x="3" y="3" width="10" height="10" fill="url(#g1) #fff" stroke="url(#g1) none" clip-path="url(#c1)" />
                <text x="10" y="20" textLength="50" lengthAdjust="spacing" font-family="expression(alert(1))">hi</text>
                <text x="10" y="30" font-family="@import 'evil.css'">yo</text>
            </svg>"##;
        let clean_svg = sanitize_svg_document(evil_svg).expect("sanitize svg");
        assert!(!clean_svg.contains("]&gt;"), "doctype leaked: {clean_svg}");
        assert!(
            !clean_svg.contains("evil.example"),
            "evil url leaked: {clean_svg}"
        );
        assert!(
            !clean_svg.contains("u\\72l"),
            "css escape leaked: {clean_svg}"
        );
        assert!(
            !clean_svg.contains("expression("),
            "css expression leaked: {clean_svg}"
        );
        assert!(
            !clean_svg.contains("@import"),
            "css @import leaked: {clean_svg}"
        );
        for expected in [
            "viewBox=\"0 0 100 100\"",
            "preserveAspectRatio=\"xMidYMid meet\"",
            "<linearGradient",
            "</linearGradient>",
            "gradientUnits=\"userSpaceOnUse\"",
            "spreadMethod=\"pad\"",
            "<clipPath",
            "</clipPath>",
            "<feGaussianBlur",
            "stdDeviation=\"2\"",
            "fill=\"url(#g1) #fff\"",
            "stroke=\"url(#g1) none\"",
            "clip-path=\"url(#c1)\"",
            "textLength=\"50\"",
            "lengthAdjust=\"spacing\"",
        ] {
            assert!(
                clean_svg.contains(expected),
                "missing {expected} in {clean_svg}"
            );
        }

        for html_case in [
            "<p>ok</p><script/>alert(1)</script><p>after</p>",
            "<p>ok</p><style/>body{color:red}</style><p>after</p>",
            "<p>ok</p><script/x>alert(2)</script><p>after</p>",
            "<p>ok</p><svg/><p>after</p>",
            "<p>ok</p><math/><p>after</p>",
            "<p>ok</p><svg><svg/>dropped</svg><p>after</p>",
        ] {
            let clean = sanitize_html_document(html_case).expect("sanitize html");
            assert!(!clean.contains("alert("), "leaked script in {clean}");
            assert!(!clean.contains("color:red"), "leaked style in {clean}");
            assert!(!clean.contains("dropped"), "leaked svg body in {clean}");
            assert!(clean.contains("<p>ok</p>"), "dropped leading p in {clean}");
            assert!(
                clean.contains("<p>after</p>"),
                "dropped trailing p in {clean}"
            );
        }
        assert!(is_safe_svg_fragment_ref("url(#ok)"));
        assert!(is_safe_svg_fragment_ref("url(#ok) none"));
        assert!(is_safe_svg_fragment_ref("url(#ok) #0a1b2c"));
        assert!(is_safe_svg_fragment_ref("url(#ok) black"));
        assert!(!is_safe_svg_fragment_ref(
            "url(#ok) url(https://evil.example/f.svg#x)"
        ));
        assert!(!is_safe_svg_fragment_ref("url(#ok) url(//evil.example/a)"));
        assert!(!is_safe_svg_fragment_ref("u\\72l(//evil.example/f.svg#x)"));
        assert!(!is_safe_svg_fragment_ref("url(#ok) /* comment */"));
        assert!(!is_safe_svg_fragment_ref("url(#ok) red blue"));
    }

    #[cfg(unix)]
    #[test]
    fn r2_strong_etag_detects_same_size_same_mtime_and_rename_returns_conflict() {
        let root = unique_temp_dir("etag-rename");
        let target = root.join("same.txt");
        fs::write(&target, b"0123456789").expect("write v1");
        let fixed_time = fs::metadata(&target)
            .expect("meta v1")
            .modified()
            .expect("mtime v1");

        let pd = ViewerProtectedDirs::for_data_dir_and_home(&root.join("data"), None);
        let m1 = handle_meta_blocking(&root, &["same.txt".to_string()], &pd).expect("meta v1");

        let f = fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .expect("open write");
        use std::io::Write;
        (&f).write_all(b"abcdefghij").expect("overwrite same len");
        f.set_modified(fixed_time).expect("restore mtime");
        drop(f);

        let m2 = handle_meta_blocking(&root, &["same.txt".to_string()], &pd).expect("meta v2");
        assert_eq!(m1.size_bytes, m2.size_bytes);
        assert_ne!(
            m1.etag, m2.etag,
            "same size/mtime overwrite must change ETag"
        );

        let (payload, special) = handle_raw_blocking(
            &root,
            &["same.txt".to_string()],
            &pd,
            false,
            Some(m1.etag.clone()),
            None,
            None,
        )
        .expect("raw if-match stale");
        assert_eq!(special, Some(StatusCode::PRECONDITION_FAILED));
        assert_eq!(payload.status, StatusCode::PRECONDITION_FAILED);

        let (open_file, snap, _) =
            open_pinned_regular_file(&root, &["same.txt".to_string()]).expect("open for rename");
        let replacement = root.join("same.tmp");
        fs::write(&replacement, b"REPLACED!!").expect("write replacement");
        fs::rename(&replacement, &target).expect("atomic rename");
        let conflict_err = verify_snapshot_unchanged(&open_file, &snap, None, None, "renamed")
            .expect_err("renamed file must fail");
        assert_eq!(conflict_err.status, StatusCode::CONFLICT);
        assert_eq!(conflict_err.code, "preview_changed");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn single_pass_full_get_matches_meta_and_head_and_enforces_cap() {
        let root = unique_temp_dir("single-pass-full-get");
        let pd = ViewerProtectedDirs::for_data_dir_and_home(&root.join("data"), None);

        let empty_path = root.join("empty.txt");
        fs::write(&empty_path, b"").expect("write empty");
        let multi_chunk_path = root.join("notes.txt");
        let multi_chunk_bytes: Vec<u8> = (0..(ETAG_HASH_BUF_BYTES * 2 + 37))
            .map(|i| b'a' + (i % 26) as u8)
            .collect();
        fs::write(&multi_chunk_path, &multi_chunk_bytes).expect("write multi chunk");

        for (name, expected) in [
            ("empty.txt", &[][..]),
            ("notes.txt", multi_chunk_bytes.as_slice()),
        ] {
            let segs = vec![name.to_string()];
            let meta = handle_meta_blocking(&root, &segs, &pd).expect("meta");
            let (head_payload, head_special) =
                handle_raw_blocking(&root, &segs, &pd, true, None, None, None).expect("head");
            let (get_payload, get_special) =
                handle_raw_blocking(&root, &segs, &pd, false, None, None, None).expect("get");
            assert_eq!(head_special, None);
            assert_eq!(get_special, None);
            assert_eq!(head_payload.status, StatusCode::OK);
            assert_eq!(get_payload.status, StatusCode::OK);
            assert_eq!(get_payload.etag, meta.etag);
            assert_eq!(get_payload.etag, head_payload.etag);
            assert_eq!(get_payload.content_length, expected.len() as u64);
            assert_eq!(head_payload.content_length, expected.len() as u64);
            assert_eq!(get_payload.content_type, head_payload.content_type);
            assert_eq!(
                get_payload.content_disposition,
                head_payload.content_disposition
            );
            assert!(head_payload.body.is_empty());
            assert_eq!(get_payload.body.as_slice(), expected);

            let (matched_payload, matched_special) = handle_raw_blocking(
                &root,
                &segs,
                &pd,
                false,
                Some(meta.etag.clone()),
                None,
                None,
            )
            .expect("if-match ok");
            assert_eq!(matched_special, None);
            assert_eq!(matched_payload.status, StatusCode::OK);
            assert_eq!(matched_payload.etag, meta.etag);
            assert_eq!(matched_payload.body.as_slice(), expected);

            let (stale_payload, stale_special) = handle_raw_blocking(
                &root,
                &segs,
                &pd,
                false,
                Some("\"stale-etag\"".to_string()),
                None,
                None,
            )
            .expect("if-match stale");
            assert_eq!(stale_special, Some(StatusCode::PRECONDITION_FAILED));
            assert_eq!(stale_payload.status, StatusCode::PRECONDITION_FAILED);
            assert_eq!(stale_payload.etag, meta.etag);
            assert!(stale_payload.body.is_empty());

            let resp = build_raw_http_response(get_payload, None, None, false);
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers().get(ETAG).and_then(|v| v.to_str().ok()),
                Some(meta.etag.as_str())
            );
            assert_eq!(
                resp.headers()
                    .get(CONTENT_SECURITY_POLICY)
                    .and_then(|v| v.to_str().ok()),
                Some(FILE_RAW_CSP)
            );
            assert_eq!(
                resp.headers()
                    .get(CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("private, no-store")
            );
            assert_eq!(
                resp.headers()
                    .get(http::header::X_CONTENT_TYPE_OPTIONS)
                    .and_then(|v| v.to_str().ok()),
                Some("nosniff")
            );
            assert_eq!(
                resp.headers()
                    .get(CROSS_ORIGIN_RESOURCE_POLICY_HEADER)
                    .and_then(|v| v.to_str().ok()),
                Some("same-origin")
            );
        }

        let oversized_path = root.join("oversized.bin");
        let oversized = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&oversized_path)
            .expect("create oversized");
        oversized
            .set_len(MAX_RAW_SERVE_BYTES + 1)
            .expect("set oversized len");
        drop(oversized);
        let err = match handle_raw_blocking(
            &root,
            &["oversized.bin".to_string()],
            &pd,
            false,
            None,
            None,
            None,
        ) {
            Ok(_) => panic!("oversized must fail"),
            Err(err) => err,
        };
        assert_eq!(err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(err.code, "preview_too_large");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn r2_full_get_oversized_stale_if_match_fails_fast_413() {
        let root = unique_temp_dir("oversized-stale-if-match");
        let pd = ViewerProtectedDirs::for_data_dir_and_home(&root.join("data"), None);
        let oversized_path = root.join("oversized.bin");
        let oversized = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&oversized_path)
            .expect("create oversized");
        oversized
            .set_len(MAX_RAW_SERVE_BYTES + 1)
            .expect("set oversized len");
        drop(oversized);

        let err = match handle_raw_blocking(
            &root,
            &["oversized.bin".to_string()],
            &pd,
            false,
            Some("\"stale\"".to_string()),
            None,
            None,
        ) {
            Ok(_) => panic!("oversized full GET with stale If-Match must fail fast"),
            Err(err) => err,
        };
        assert_eq!(err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(err.code, "preview_too_large");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn r2_read_full_with_strong_etag_detects_growth_shrink_and_root_swap() {
        use std::io::Write;
        use std::os::unix::fs::symlink;

        let root = unique_temp_dir("read-full-mutations");

        let grow_path = root.join("grow.txt");
        fs::write(&grow_path, b"hello").expect("write grow");
        let (mut grow_file, grow_snap, grow_root_id) =
            open_pinned_regular_file(&root, &["grow.txt".to_string()]).expect("open grow");
        let mut grow_writer = fs::OpenOptions::new()
            .append(true)
            .open(&grow_path)
            .expect("open grow append");
        grow_writer.write_all(b"world").expect("append grow");
        drop(grow_writer);
        let grow_err = read_full_with_strong_etag(
            &mut grow_file,
            &grow_snap,
            MAX_RAW_SERVE_BYTES,
            &root,
            grow_root_id,
        )
        .expect_err("growth must conflict");
        assert_eq!(grow_err.status, StatusCode::CONFLICT);
        assert_eq!(grow_err.code, "preview_changed");

        let shrink_path = root.join("shrink.txt");
        fs::write(&shrink_path, b"hello world").expect("write shrink");
        let (mut shrink_file, shrink_snap, shrink_root_id) =
            open_pinned_regular_file(&root, &["shrink.txt".to_string()]).expect("open shrink");
        let shrink_writer = fs::OpenOptions::new()
            .write(true)
            .open(&shrink_path)
            .expect("open shrink write");
        shrink_writer.set_len(3).expect("truncate shrink");
        drop(shrink_writer);
        let shrink_err = read_full_with_strong_etag(
            &mut shrink_file,
            &shrink_snap,
            MAX_RAW_SERVE_BYTES,
            &root,
            shrink_root_id,
        )
        .expect_err("shrink must conflict");
        assert_eq!(shrink_err.status, StatusCode::CONFLICT);
        assert_eq!(shrink_err.code, "preview_changed");

        let _ = fs::remove_dir_all(&root);

        let swap_parent = unique_temp_dir("read-full-root-swap");
        let swap_root = swap_parent.join("root");
        let moved_root = swap_parent.join("moved");
        let other_root = swap_parent.join("other");
        fs::create_dir_all(&swap_root).expect("create swap root");
        fs::create_dir_all(&other_root).expect("create other root");
        fs::write(swap_root.join("doc.txt"), b"payload").expect("write doc");

        let (mut swap_file, swap_snap, swap_root_id) =
            open_pinned_regular_file(&swap_root, &["doc.txt".to_string()]).expect("open doc");
        fs::rename(&swap_root, &moved_root).expect("move root");
        symlink(&other_root, &swap_root).expect("symlink root");
        let symlink_err = read_full_with_strong_etag(
            &mut swap_file,
            &swap_snap,
            MAX_RAW_SERVE_BYTES,
            &swap_root,
            swap_root_id,
        )
        .expect_err("symlinked root swap must be forbidden");
        assert_eq!(symlink_err.status, StatusCode::FORBIDDEN);
        assert_eq!(symlink_err.code, "forbidden_file");

        fs::remove_file(&swap_root).expect("remove root symlink");
        fs::create_dir_all(&swap_root).expect("create replacement root dir");
        let dir_swap_err = read_full_with_strong_etag(
            &mut swap_file,
            &swap_snap,
            MAX_RAW_SERVE_BYTES,
            &swap_root,
            swap_root_id,
        )
        .expect_err("replaced root dir must conflict");
        assert_eq!(dir_swap_err.status, StatusCode::CONFLICT);
        assert_eq!(dir_swap_err.code, "preview_changed");

        let _ = fs::remove_dir_all(&swap_parent);
    }

    #[cfg(unix)]
    #[test]
    fn r3_full_streaming_etag_detects_over_16_mib_middle_gap_change() {
        let root = unique_temp_dir("etag-full-stream");
        let target = root.join("large.bin");
        let size = 17u64 * 1024 * 1024;
        let f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&target)
            .expect("create large");
        f.set_len(size).expect("set_len");
        let fixed_time = f.metadata().expect("meta").modified().expect("mtime");
        drop(f);

        let pd = ViewerProtectedDirs::for_data_dir_and_home(&root.join("data"), None);
        let m1 = handle_meta_blocking(&root, &["large.bin".to_string()], &pd).expect("meta v1");

        let mut f = fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .expect("open write");
        use std::io::Write;
        f.seek(SeekFrom::Start(1024 * 1024)).expect("seek gap");
        f.write_all(b"Z").expect("flip gap byte");
        f.set_modified(fixed_time).expect("restore mtime");
        drop(f);

        let m2 = handle_meta_blocking(&root, &["large.bin".to_string()], &pd).expect("meta v2");
        assert_eq!(m1.size_bytes, m2.size_bytes);
        assert_ne!(
            m1.etag, m2.etag,
            "full streaming ETag must detect >16 MiB middle-gap change"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn r2_open_ended_range_chunks_at_4_mib() {
        let root = unique_temp_dir("range-chunk");
        let path = root.join("big.bin");
        let len = (MAX_RAW_OPEN_RANGE_CHUNK_BYTES as usize) + 1024;
        fs::write(&path, vec![b'x'; len]).expect("write big");
        let pd = ViewerProtectedDirs::for_data_dir_and_home(&root.join("data"), None);
        let (payload, special) = handle_raw_blocking(
            &root,
            &["big.bin".to_string()],
            &pd,
            false,
            None,
            None,
            Some("bytes=0-".to_string()),
        )
        .expect("open range");
        assert_eq!(special, None);
        assert_eq!(payload.status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(payload.content_length, MAX_RAW_OPEN_RANGE_CHUNK_BYTES);
        assert_eq!(payload.body.len() as u64, MAX_RAW_OPEN_RANGE_CHUNK_BYTES);
        assert_eq!(
            payload.content_range.as_deref(),
            Some(format!("bytes 0-{}/{}", MAX_RAW_OPEN_RANGE_CHUNK_BYTES - 1, len).as_str())
        );
        let _ = fs::remove_dir_all(&root);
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
