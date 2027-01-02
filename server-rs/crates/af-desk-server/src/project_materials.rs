use std::collections::{BTreeSet, HashMap};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::material_refs::MaterialRef;
use af_desk_db::{DbError, DeskDb};
use af_protocol::policy::{
    fold_path_case, is_protected_write_target, normalize_slash_path, path_equals_or_under_folded,
    resolve_path_for_policy_strict, usual_path_spelling,
};
use af_skill_bundle::SkillBundleError;
use af_skill_bundle::fs_no_follow::{
    DirEntryKind, DirIdentity, PinnedDirHandle, dir_identity_for_existing_path,
};
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::chat_attachments::MAX_SINGLE_ATTACHMENT_BYTES;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{
    SCOPE_MOBILE_READONLY, SCOPE_QA_NODE, db_error_response_opts, run_db,
};
use crate::policy_shadow::{LoginGuard, is_forbidden_config_filename};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub mod doc_draft_sweep;
mod turn_input;

pub use turn_input::VerifiedMaterial;
pub use turn_input::{
    TurnMaterial, TurnRecipient, check_material_in_improvement_phase, prepend_turn_references,
    prompt_with_material, recheck_material, withdraw_unused_start,
};

const GENERAL_DOC_MAX_FILES: usize = 16;
const GENERAL_DOC_MAX_FILE_BYTES: u64 = 16 * 1024;
const GENERAL_DOC_MAX_TOTAL_BYTES: usize = 32 * 1024;
const GENERAL_DOC_MAX_DEPTH: usize = 8;
const GENERAL_DOC_MAX_ENTRIES: usize = 2_000;
const IGNORED_GENERAL_DOC_DIRS: &[&str] = &[
    ".git",
    ".agent-flow",
    ".claude",
    ".codex",
    ".gemini",
    ".agents",
    ".hg",
    ".svn",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    "node_modules",
    "target",
    ".next",
    "dist",
    "build",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
];

pub const DEFAULT_MATERIALS_LIMIT: usize = 20;
pub const MAX_MATERIALS_LIMIT: usize = 50;
pub const MAX_PREVIEW_BYTES: usize = 65_536;
pub const MAX_TITLE_CHARS: usize = 140;
pub const MAX_EXCERPT_CHARS: usize = 280;
const MAX_HASH_BYTES: u64 = 32 * 1024 * 1024;
const MAX_QUERY_SCAN_FILES: usize = 250;
const MAX_QUERY_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const MAX_WALK_ENTRIES: usize = 10_000;
const MAX_WALK_DEPTH: usize = 12;
const MAX_MATERIAL_REL_PATH_BYTES: usize = 4_096;
const MATERIAL_ID_PREFIX: &str = "m1_";
const MATERIALS_CACHE_TTL: Duration = Duration::from_secs(8);
const MAX_MATERIALS_CACHE_ENTRIES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MaterialsCacheKey {
    canonical_root: PathBuf,
    data_dir: PathBuf,
    project_id: String,
    query_normalized: String,
    limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaterialsCacheStamp {
    root_dev: u64,
    root_ino: u64,
    root_mtime_nanos: u128,
    subdir_mtimes: Vec<(String, u128)>,
}

struct MaterialsCacheEntry {
    cached_at: Instant,
    stamp: MaterialsCacheStamp,
    response: MaterialsListResponse,
}

fn materials_list_cache() -> &'static Mutex<HashMap<MaterialsCacheKey, MaterialsCacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<MaterialsCacheKey, MaterialsCacheEntry>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn invalidate_project_materials_cache(project_root: &Path) {
    let canonical =
        std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    if let Ok(mut guard) = materials_list_cache().lock() {
        guard.retain(|k, _| k.canonical_root != canonical && k.canonical_root != project_root);
    }
}

fn dir_mtime_nanos(path: &Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|mtime| mtime.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn compute_materials_cache_stamp(
    root_handle: &PinnedDirHandle,
    canon_root: &Path,
) -> MaterialsCacheStamp {
    let identity = root_handle.identity().ok();
    let root_dev = identity.map_or(0, |id| id.dev);
    let root_ino = identity.map_or(0, |id| id.ino);
    let root_mtime_nanos = dir_mtime_nanos(canon_root);
    let mut subdir_mtimes = Vec::new();
    if let Ok((entries, _)) = root_handle.read_dir_entries_no_follow(MAX_WALK_ENTRIES) {
        for entry in entries {
            if entry.kind == DirEntryKind::Directory
                && !is_protected_dir_segment(&entry.name)
                && !is_forbidden_config_filename(&entry.name)
            {
                subdir_mtimes.push((entry.name, entry.mtime_nanos));
            }
        }
        subdir_mtimes.sort_by(|a, b| a.0.cmp(&b.0));
    }
    MaterialsCacheStamp {
        root_dev,
        root_ino,
        root_mtime_nanos,
        subdir_mtimes,
    }
}

const PROTECTED_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws", "node_modules"];

const CODE_BASENAMES: &[&str] = &[
    "makefile",
    "dockerfile",
    "cargo.toml",
    "package.json",
    "tsconfig.json",
    "pyproject.toml",
    "go.mod",
    "gemfile",
    "cmakelists.txt",
    "justfile",
    "procfile",
];

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "java", "kt", "kts", "swift", "c",
    "cc", "cpp", "cxx", "h", "hh", "hpp", "cs", "rb", "php", "sh", "bash", "zsh", "fish", "sql",
    "html", "htm", "css", "scss", "less", "vue", "svelte", "dart", "scala", "ex", "exs", "zig",
    "lua", "pl", "r", "m", "mm", "gradle", "tf", "hcl", "proto", "graphql", "gql",
];

const DOCUMENT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdx", "doc", "docx", "pdf", "rtf", "odt", "pages", "tex", "adoc", "rst",
];

const NOTES_EXTENSIONS: &[&str] = &["txt", "org", "note", "memo"];

const DATA_EXTENSIONS: &[&str] = &[
    "json", "jsonl", "ndjson", "csv", "tsv", "yaml", "yml", "toml", "xml", "ini", "xlsx", "xls",
    "ods", "numbers",
];

const NOTES_STEM_MARKERS: &[&str] = &[
    "note",
    "notes",
    "memo",
    "meeting",
    "minutes",
    "journal",
    "diary",
    "todo",
    "checklist",
    "scratch",
    "메모",
    "회의록",
    "노트",
    "일지",
    "체크리스트",
];

const DOCUMENT_STEM_MARKERS: &[&str] = &[
    "draft",
    "report",
    "spec",
    "proposal",
    "article",
    "manuscript",
    "brief",
    "원고",
    "보고서",
    "기획",
    "초안",
];

const EXPLICIT_CODE_REQUEST_KINDS: &[&str] = &[
    "code_change",
    "code_edit",
    "code_diff",
    "pr_review",
    "git_merge",
    "branch_merge",
    "refactor",
    "diff_patch",
];

const CODE_REQUEST_PHRASES: &[&str] = &[
    "pull request",
    "review pr",
    "pr review",
    "open a pr",
    "open pr",
    "merge pr",
    "merge the pr",
    "merge branch",
    "create branch",
    "checkout branch",
    "git diff",
    "git commit",
    "git merge",
    "git rebase",
    "git push",
    "code diff",
    "apply patch",
    "code change",
    "code changes",
    "refactor code",
    "modify code",
    "edit code",
    "fix bug in code",
    "run cargo test",
    "run unit tests",
    "코드 변경",
    "코드 수정",
    "코드 리팩터",
    "코드 리팩토링",
    "pr 검토",
    "pr 리뷰",
    "풀 리퀘스트",
    "브랜치 생성",
    "브랜치 병합",
    "브랜치 머지",
    "코드 병합",
    "병합 요청",
    "diff 패치",
    "디프 적용",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialKind {
    Document,
    Notes,
    Code,
    Data,
    Other,
}

impl MaterialKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Notes => "notes",
            Self::Code => "code",
            Self::Data => "data",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialListItem {
    pub material_id: String,
    pub project_id: String,
    pub rel_path: String,
    pub title: String,
    pub kind: MaterialKind,
    pub size_bytes: u64,
    pub mtime: String,
    pub sha256: String,
    pub excerpt: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialsListResponse {
    pub project_id: String,
    pub items: Vec<MaterialListItem>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaterialDetailResponse {
    pub material_id: String,
    pub project_id: String,
    pub rel_path: String,
    pub title: String,
    pub kind: MaterialKind,
    pub size_bytes: u64,
    pub mtime: String,
    pub sha256: String,
    pub excerpt: String,
    pub truncated: bool,
    pub preview_available: bool,
    pub content: Option<String>,
}

pub trait MaterialGuardHost: crate::mobile_project_guard::DeviceTokens {
    fn is_material_ref_guard_test_disabled(&self) -> bool;
}

#[derive(Clone, Copy)]
pub struct MaterialGuardContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub b2: &'a dyn MaterialGuardHost,
    pub data_dir: &'a Path,
    pub actor: &'a str,
    pub bearer_token: Option<&'a str>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum MaterialSendTarget<'a> {
    SessionCreate {
        target_project_id: Option<&'a str>,
    },
    SessionMessage {
        session_id: &'a str,
        body_project_id: Option<&'a str>,
    },
    HomeProjectRequest {
        target_project_id: Option<&'a str>,
        project_name: Option<&'a str>,
    },
    BotMessage {
        bot_id: &'a str,
        body_project_id: Option<&'a str>,
    },
    RoomMessage {
        room_id: &'a str,
        reply_target_bot_id: Option<&'a str>,
        explicit_target_bot_id: Option<&'a str>,
        deep_drill: bool,
        body_project_id: Option<&'a str>,
    },
}

enum MaterialsRoute {
    List {
        project_id: String,
    },
    Detail {
        project_id: String,
        material_id: String,
    },
}

#[derive(Debug, Clone)]
struct ParsedMaterialRef {
    id: String,
    project_id: String,
    sha256: String,
    kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestExecutionClass {
    General,
    CodeModificationOrGitOps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaterialFsError {
    PermissionDenied,
    Unavailable,
}

struct ReadMaterialSnapshot {
    rel_path: String,
    title: String,
    kind: MaterialKind,
    size_bytes: u64,
    mtime_nanos: u128,
    mtime_rfc3339: String,
    sha256: String,
    excerpt: String,
    truncated: bool,
    preview_available: bool,
    content: Option<String>,
    binary: Option<Vec<u8>>,
}

struct ProtectedScope {
    data_dir_folded: String,
    login_guard: LoginGuard,
    protected_dir_ids: BTreeSet<DirIdentity>,
}

impl ProtectedScope {
    fn for_data_dir(data_dir: &Path) -> Self {
        let home = std::env::var("HOME").ok();
        Self::for_data_dir_and_home(data_dir, home.as_deref())
    }

    fn for_data_dir_and_home(data_dir: &Path, home: Option<&str>) -> Self {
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

    fn is_abs_target_protected(&self, canon_target: &Path) -> bool {
        let Some(usual_target) = usual_path_spelling(canon_target) else {
            return true;
        };
        let target_norm = normalize_slash_path(&usual_target.to_string_lossy());
        let target_folded = fold_path_case(&target_norm);
        if path_equals_or_under_folded(&target_folded, &self.data_dir_folded) {
            return true;
        }
        self.login_guard.blocks_by_name(canon_target)
            || is_protected_write_target(&target_norm, &self.login_guard.resolved_dirs)
    }

    fn is_dir_identity_protected(&self, id: DirIdentity) -> bool {
        self.protected_dir_ids.contains(&id)
    }
}

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub struct MaterialRouteContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub actor: &'a str,
    pub bearer_token: Option<&'a str>,
    pub data_dir: &'a Path,
    pub mobile_tokens: &'a dyn crate::mobile_project_guard::DeviceTokens,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
}

fn bad_request(message: &str, ctx: &MaterialRouteContext<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        message,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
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
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

fn base64url_digit(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

fn base64url_decode_strict(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3 + 2);
    for chunk in bytes.chunks(4) {
        let v0 = u32::from(base64url_digit(chunk[0])?);
        let v1 = u32::from(base64url_digit(chunk[1])?);
        match chunk.len() {
            2 => {
                if (v1 & 0x0f) != 0 {
                    return None;
                }
                out.push(((v0 << 2) | (v1 >> 4)) as u8);
            }
            3 => {
                let v2 = u32::from(base64url_digit(chunk[2])?);
                if (v2 & 0x03) != 0 {
                    return None;
                }
                out.push(((v0 << 2) | (v1 >> 4)) as u8);
                out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            }
            4 => {
                let v2 = u32::from(base64url_digit(chunk[2])?);
                let v3 = u32::from(base64url_digit(chunk[3])?);
                out.push(((v0 << 2) | (v1 >> 4)) as u8);
                out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            }
            _ => return None,
        }
    }
    Some(out)
}

pub fn encode_material_id(rel_posix_path: &str) -> String {
    format!(
        "{MATERIAL_ID_PREFIX}{}",
        base64url_encode(rel_posix_path.as_bytes())
    )
}

pub fn decode_material_id(material_id: &str) -> Option<String> {
    let encoded = material_id.strip_prefix(MATERIAL_ID_PREFIX)?;
    if encoded.is_empty() || encoded.len() > MAX_MATERIAL_REL_PATH_BYTES * 2 {
        return None;
    }
    let raw = base64url_decode_strict(encoded)?;
    if raw.is_empty() || raw.len() > MAX_MATERIAL_REL_PATH_BYTES {
        return None;
    }
    let rel = String::from_utf8(raw).ok()?;
    validate_rel_posix_path(&rel)?;
    if encode_material_id(&rel) != material_id {
        return None;
    }
    Some(rel)
}

fn validate_rel_posix_path(rel: &str) -> Option<()> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
    {
        return None;
    }
    let mut has_seg = false;
    for (idx, seg) in rel.split('/').enumerate() {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        if idx == 0 && seg.contains(':') {
            return None;
        }
        has_seg = true;
    }
    has_seg.then_some(())
}

fn is_protected_dir_segment(segment: &str) -> bool {
    let folded = fold_path_case(segment);
    PROTECTED_DIR_SEGMENTS.contains(&folded.as_str())
}

fn is_forbidden_material_rel_path(rel_posix: &str) -> bool {
    if is_forbidden_config_filename(rel_posix) || is_protected_write_target(rel_posix, &[]) {
        return true;
    }
    for seg in rel_posix.split('/') {
        if is_protected_dir_segment(seg) || is_forbidden_config_filename(seg) {
            return true;
        }
    }
    false
}

fn map_bundle_fs_error(err: SkillBundleError) -> MaterialFsError {
    match err {
        SkillBundleError::Rejected { code, .. } => match code {
            "symlink_rejected" | "path_escape" | "non_regular_file" | "protected_dir" => {
                MaterialFsError::PermissionDenied
            }
            _ => MaterialFsError::Unavailable,
        },
        SkillBundleError::Io(io_err) => {
            if io_err.kind() == io::ErrorKind::PermissionDenied {
                MaterialFsError::PermissionDenied
            } else {
                MaterialFsError::Unavailable
            }
        }
        SkillBundleError::Json(_) => MaterialFsError::Unavailable,
    }
}

fn pin_project_root(
    project_root: &Path,
    scope: &ProtectedScope,
) -> Result<(PinnedDirHandle, PathBuf), MaterialFsError> {
    if scope.login_guard.blocks_by_name(project_root) {
        return Err(MaterialFsError::PermissionDenied);
    }
    let (handle, canon_root) =
        PinnedDirHandle::open_trusted_root_with_visitor(project_root, |_ancestor_path, dir_id| {
            if scope.is_dir_identity_protected(dir_id) {
                return Err(SkillBundleError::rejected(
                    "protected_dir",
                    "Protected directory rejected during root traversal",
                ));
            }
            Ok(())
        })
        .map_err(map_bundle_fs_error)?;
    if scope.is_abs_target_protected(&canon_root) {
        return Err(MaterialFsError::PermissionDenied);
    }
    Ok((handle, canon_root))
}

fn format_sha256_lower_hex(digest: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for &b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn system_time_to_nanos_and_rfc3339(ts: SystemTime) -> (u128, String) {
    let nanos = ts
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dt: DateTime<Utc> = DateTime::from(ts);
    (nanos, dt.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn sanitize_plain_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut last_was_space = true;
    let mut count = 0usize;
    for ch in raw.chars() {
        let mapped = if matches!(ch, '\r' | '\n' | '\t') {
            ' '
        } else if ch.is_control() {
            continue;
        } else {
            ch
        };
        if mapped.is_whitespace() {
            if !last_was_space {
                if count >= max_chars {
                    break;
                }
                out.push(' ');
                count += 1;
                last_was_space = true;
            }
        } else {
            if count >= max_chars {
                break;
            }
            out.push(mapped);
            count += 1;
            last_was_space = false;
        }
    }
    out.trim().to_string()
}

fn utf8_prefix_safe(bytes: &[u8]) -> Option<String> {
    if bytes.iter().take(8_192).any(|&b| b == 0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_string()),
        Err(err) => {
            if err.error_len().is_some() {
                return None;
            }
            let valid = err.valid_up_to();
            std::str::from_utf8(&bytes[..valid])
                .ok()
                .map(ToString::to_string)
        }
    }
}

fn classify_material_kind(rel_posix: &str, preview_text: Option<&str>) -> MaterialKind {
    let file_name = rel_posix.rsplit('/').next().unwrap_or(rel_posix);
    let lower_name = file_name.to_ascii_lowercase();
    if CODE_BASENAMES.contains(&lower_name.as_str()) {
        return MaterialKind::Code;
    }
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name)
        .to_lowercase();

    if let Some(ref ext) = ext {
        if CODE_EXTENSIONS.contains(&ext.as_str()) {
            return MaterialKind::Code;
        }
        if DOCUMENT_EXTENSIONS.contains(&ext.as_str()) {
            if NOTES_STEM_MARKERS.iter().any(|m| stem.contains(m)) {
                return MaterialKind::Notes;
            }
            return MaterialKind::Document;
        }
        if NOTES_EXTENSIONS.contains(&ext.as_str()) {
            if preview_text.is_some_and(|t| t.starts_with("#!")) {
                return MaterialKind::Code;
            }
            if DOCUMENT_STEM_MARKERS.iter().any(|m| stem.contains(m)) {
                return MaterialKind::Document;
            }
            return MaterialKind::Notes;
        }
        if DATA_EXTENSIONS.contains(&ext.as_str()) {
            return MaterialKind::Data;
        }
    }

    let Some(text) = preview_text else {
        return MaterialKind::Other;
    };
    let trimmed = text.trim_start();
    if trimmed.starts_with("#!") {
        return MaterialKind::Code;
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_ok()
    {
        return MaterialKind::Data;
    }
    if trimmed.starts_with("# ") {
        return MaterialKind::Document;
    }
    MaterialKind::Other
}

fn derive_title(rel_posix: &str, preview_text: Option<&str>) -> String {
    if let Some(text) = preview_text {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(heading) = trimmed.strip_prefix('#') {
                let cleaned = sanitize_plain_text(heading.trim_start_matches('#'), MAX_TITLE_CHARS);
                if !cleaned.is_empty() {
                    return cleaned;
                }
            }
            break;
        }
    }
    let basename = rel_posix.rsplit('/').next().unwrap_or(rel_posix);
    sanitize_plain_text(basename, MAX_TITLE_CHARS)
}

fn read_safe_material_from_pinned_root_with_hook<F>(
    root_handle: &PinnedDirHandle,
    canon_root: &Path,
    scope: &ProtectedScope,
    rel_posix: &str,
    on_step: F,
) -> Result<ReadMaterialSnapshot, MaterialFsError>
where
    F: FnMut(&str),
{
    read_pinned_material(root_handle, canon_root, scope, rel_posix, 0, on_step)
}

pub enum ProjectFileReadError {
    NotFound,
    NotRegularFile,
    TooLarge,
    PermissionDenied,
    Unavailable,
}

fn open_pinned_material_file_no_follow<F>(
    root_handle: &PinnedDirHandle,
    canon_root: &Path,
    scope: &ProtectedScope,
    rel_posix: &str,
    mut on_step: F,
) -> Result<(std::fs::File, std::fs::Metadata), SkillBundleError>
where
    F: FnMut(&str),
{
    if validate_rel_posix_path(rel_posix).is_none() || is_forbidden_material_rel_path(rel_posix) {
        return Err(SkillBundleError::rejected(
            "path_escape",
            "Forbidden or invalid relative path",
        ));
    }
    let segments: Vec<&str> = rel_posix.split('/').collect();
    let mut projected = canon_root.to_path_buf();
    for &seg in &segments {
        if is_protected_dir_segment(seg) || is_forbidden_config_filename(seg) {
            return Err(SkillBundleError::rejected(
                "protected_dir",
                format!("Protected segment blocked: {seg}"),
            ));
        }
        projected.push(seg);
        if scope.is_abs_target_protected(&projected) {
            return Err(SkillBundleError::rejected(
                "protected_dir",
                "Protected target blocked",
            ));
        }
    }

    root_handle.traverse_and_open_regular_file_no_follow(&segments, |seg, dir_handle| {
        let id = dir_handle.identity()?;
        if scope.is_dir_identity_protected(id) {
            return Err(SkillBundleError::rejected(
                "protected_dir",
                format!("Protected directory blocked during traversal: {seg}"),
            ));
        }
        on_step(seg);
        Ok(())
    })
}

fn map_bundle_project_read_error(err: SkillBundleError) -> ProjectFileReadError {
    match err {
        SkillBundleError::Rejected { code, .. } => match code {
            "non_regular_file" => ProjectFileReadError::NotRegularFile,
            "file_too_large" => ProjectFileReadError::TooLarge,
            "symlink_rejected" | "path_escape" | "protected_dir" => {
                ProjectFileReadError::PermissionDenied
            }
            _ => ProjectFileReadError::Unavailable,
        },
        SkillBundleError::Io(io_err) => match io_err.kind() {
            io::ErrorKind::NotFound => ProjectFileReadError::NotFound,
            _ => ProjectFileReadError::Unavailable,
        },
        SkillBundleError::Json(_) => ProjectFileReadError::Unavailable,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectFileIdentity {
    pub dev: u64,
    pub ino: u64,
    pub len: u64,
}

fn project_file_identity(meta: &std::fs::Metadata) -> ProjectFileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ProjectFileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
        }
    }
    #[cfg(not(unix))]
    {
        ProjectFileIdentity {
            dev: 0,
            ino: 0,
            len: meta.len(),
        }
    }
}

pub fn read_project_regular_file_no_follow_with_identity(
    project_root: &Path,
    data_dir: &Path,
    rel_posix: &str,
    max_bytes: usize,
) -> Result<
    (
        Vec<u8>,
        ProjectFileIdentity,
        af_skill_bundle::fs_no_follow::DirIdentity,
    ),
    ProjectFileReadError,
> {
    if validate_rel_posix_path(rel_posix).is_none() || is_forbidden_material_rel_path(rel_posix) {
        return Err(ProjectFileReadError::PermissionDenied);
    }
    let scope = ProtectedScope::for_data_dir(data_dir);
    let (root_handle, canon_root) =
        pin_project_root(project_root, &scope).map_err(|err| match err {
            MaterialFsError::PermissionDenied => ProjectFileReadError::PermissionDenied,
            MaterialFsError::Unavailable => ProjectFileReadError::Unavailable,
        })?;
    let root_id = root_handle
        .identity()
        .map_err(map_bundle_project_read_error)?;
    let (file, meta) =
        open_pinned_material_file_no_follow(&root_handle, &canon_root, &scope, rel_posix, |_| {})
            .map_err(map_bundle_project_read_error)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(ProjectFileReadError::NotRegularFile);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(ProjectFileReadError::PermissionDenied);
        }
    }
    let limit = max_bytes as u64;
    if meta.len() > limit {
        return Err(ProjectFileReadError::TooLarge);
    }
    let file_id = project_file_identity(&meta);
    let bytes = af_skill_bundle::fs_no_follow::read_bounded(file, limit, Path::new(rel_posix))
        .map_err(map_bundle_project_read_error)?;
    Ok((bytes, file_id, root_id))
}

pub fn read_project_regular_file_no_follow(
    project_root: &Path,
    data_dir: &Path,
    rel_posix: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, ProjectFileReadError> {
    read_project_regular_file_no_follow_with_identity(project_root, data_dir, rel_posix, max_bytes)
        .map(|(bytes, _, _)| bytes)
}

fn read_pinned_material<F>(
    root_handle: &PinnedDirHandle,
    canon_root: &Path,
    scope: &ProtectedScope,
    rel_posix: &str,
    keep_binary_bytes: usize,
    on_step: F,
) -> Result<ReadMaterialSnapshot, MaterialFsError>
where
    F: FnMut(&str),
{
    let (mut file, meta) =
        open_pinned_material_file_no_follow(root_handle, canon_root, scope, rel_posix, on_step)
            .map_err(map_bundle_fs_error)?;

    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(MaterialFsError::PermissionDenied);
    }
    let size_bytes = meta.len();
    if size_bytes > MAX_HASH_BYTES {
        return Err(MaterialFsError::Unavailable);
    }
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    let (mtime_nanos, mtime_rfc3339) = system_time_to_nanos_and_rfc3339(modified);

    let mut hasher = Sha256::new();
    let mut preview_buf = Vec::with_capacity(MAX_PREVIEW_BYTES.min(size_bytes as usize));
    let mut kept = Vec::new();
    let mut chunk = [0u8; 16_384];
    let mut total_read: u64 = 0;
    loop {
        let n = file
            .read(&mut chunk)
            .map_err(|_| MaterialFsError::Unavailable)?;
        if n == 0 {
            break;
        }
        total_read = total_read.saturating_add(n as u64);
        if total_read > MAX_HASH_BYTES {
            return Err(MaterialFsError::Unavailable);
        }
        hasher.update(&chunk[..n]);
        if preview_buf.len() < MAX_PREVIEW_BYTES {
            let take = (MAX_PREVIEW_BYTES - preview_buf.len()).min(n);
            preview_buf.extend_from_slice(&chunk[..take]);
        }
        if total_read <= keep_binary_bytes as u64 {
            kept.extend_from_slice(&chunk[..n]);
        }
    }

    let sha256 = format_sha256_lower_hex(&hasher.finalize());
    let preview_text = utf8_prefix_safe(&preview_buf);
    let kind = classify_material_kind(rel_posix, preview_text.as_deref());
    let title = derive_title(rel_posix, preview_text.as_deref());
    let excerpt = preview_text
        .as_deref()
        .map(|t| sanitize_plain_text(t, MAX_EXCERPT_CHARS))
        .unwrap_or_default();
    let preview_available = preview_text.is_some();
    let binary = (!preview_available && total_read > 0 && total_read <= keep_binary_bytes as u64)
        .then_some(kept);
    let truncated = match preview_text.as_ref() {
        Some(text) => total_read > text.len() as u64,
        None => total_read > MAX_PREVIEW_BYTES as u64,
    };

    Ok(ReadMaterialSnapshot {
        rel_path: rel_posix.to_string(),
        title,
        kind,
        size_bytes: total_read,
        mtime_nanos,
        mtime_rfc3339,
        sha256,
        excerpt,
        truncated,
        preview_available,
        content: preview_text,
        binary,
    })
}

fn read_safe_material_file(
    project_root: &Path,
    scope: &ProtectedScope,
    rel_posix: &str,
) -> Result<ReadMaterialSnapshot, MaterialFsError> {
    read_safe_material_keeping_binary(project_root, scope, rel_posix, 0)
}

fn read_safe_material_keeping_binary(
    project_root: &Path,
    scope: &ProtectedScope,
    rel_posix: &str,
    keep_binary_bytes: usize,
) -> Result<ReadMaterialSnapshot, MaterialFsError> {
    if validate_rel_posix_path(rel_posix).is_none() || is_forbidden_material_rel_path(rel_posix) {
        return Err(MaterialFsError::PermissionDenied);
    }
    let (root_handle, canon_root) = pin_project_root(project_root, scope)?;
    read_pinned_material(
        &root_handle,
        &canon_root,
        scope,
        rel_posix,
        keep_binary_bytes,
        |_| {},
    )
}

fn is_ignored_general_doc_dir(segment: &str) -> bool {
    let folded = fold_path_case(segment);
    IGNORED_GENERAL_DOC_DIRS.contains(&folded.as_str())
}

fn is_repo_instruction_doc(filename: &str) -> bool {
    matches!(
        fold_path_case(filename.trim()).as_str(),
        "agents.md" | "claude.md" | "gemini.md" | "agents.override.md" | "claude.local.md"
    )
}

fn is_allowed_general_doc_extension(filename: &str) -> bool {
    let Some(ext) = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
    else {
        return false;
    };
    DOCUMENT_EXTENSIONS.contains(&ext.as_str()) || NOTES_EXTENSIONS.contains(&ext.as_str())
}

fn is_forbidden_general_doc_segment(segment: &str) -> bool {
    segment.starts_with('.')
        || is_protected_dir_segment(segment)
        || is_ignored_general_doc_dir(segment)
        || is_forbidden_config_filename(segment)
        || crate::artifact_security::is_forbidden_secret_filename(segment)
}

fn read_pinned_general_doc_from_handle(
    root_handle: &PinnedDirHandle,
    canon_root: &Path,
    scope: &ProtectedScope,
    rel_posix: &str,
) -> Result<Option<ReadMaterialSnapshot>, MaterialFsError> {
    let (file, meta) =
        open_pinned_material_file_no_follow(root_handle, canon_root, scope, rel_posix, |_| {})
            .map_err(map_bundle_fs_error)?;
    if meta.file_type().is_symlink()
        || !meta.file_type().is_file()
        || !crate::artifact_security::is_nlink_single(&meta)
        || meta.len() > GENERAL_DOC_MAX_FILE_BYTES
    {
        return Ok(None);
    }
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    let (mtime_nanos, mtime_rfc3339) = system_time_to_nanos_and_rfc3339(modified);
    let mut buf =
        Vec::with_capacity((meta.len() as usize).min(GENERAL_DOC_MAX_FILE_BYTES as usize));
    file.take(GENERAL_DOC_MAX_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| MaterialFsError::Unavailable)?;
    if buf.len() as u64 > GENERAL_DOC_MAX_FILE_BYTES {
        return Ok(None);
    }
    let preview_text = utf8_prefix_safe(&buf);
    let Some(ref text) = preview_text else {
        return Ok(None);
    };
    let kind = classify_material_kind(rel_posix, Some(text.as_str()));
    if !matches!(kind, MaterialKind::Document | MaterialKind::Notes) {
        return Ok(None);
    }
    let sha256 = format_sha256_lower_hex(&Sha256::digest(&buf));
    let title = derive_title(rel_posix, Some(text.as_str()));
    let excerpt = sanitize_plain_text(text, MAX_EXCERPT_CHARS);
    Ok(Some(ReadMaterialSnapshot {
        rel_path: rel_posix.to_string(),
        title,
        kind,
        size_bytes: buf.len() as u64,
        mtime_nanos,
        mtime_rfc3339,
        sha256,
        excerpt,
        truncated: false,
        preview_available: true,
        content: preview_text,
        binary: None,
    }))
}

fn collect_allowed_general_doc_materials(
    project_root: &Path,
    data_dir: &Path,
) -> Result<Option<String>, MaterialFsError> {
    let scope = ProtectedScope::for_data_dir(data_dir);
    let (root_handle, canon_root) = pin_project_root(project_root, &scope)?;
    let mut visited = 0usize;
    let mut candidates: Vec<(String, u64)> = Vec::new();
    let initial_dir = root_handle
        .try_clone_cloexec()
        .map_err(map_bundle_fs_error)?;
    let mut stack: Vec<(PinnedDirHandle, String, usize)> = vec![(initial_dir, String::new(), 0)];

    while let Some((dir_handle, rel_prefix, depth)) = stack.pop() {
        let remaining = GENERAL_DOC_MAX_ENTRIES.saturating_sub(visited);
        if remaining == 0 {
            break;
        }
        let Ok((entries, _)) = dir_handle.read_dir_entries_no_follow(remaining) else {
            continue;
        };
        for entry in entries {
            visited = visited.saturating_add(1);
            if visited > GENERAL_DOC_MAX_ENTRIES {
                break;
            }
            let seg = entry.name.as_str();
            if is_forbidden_general_doc_segment(seg) {
                continue;
            }
            let rel_posix = if rel_prefix.is_empty() {
                seg.to_string()
            } else {
                format!("{rel_prefix}/{seg}")
            };
            if is_forbidden_material_rel_path(&rel_posix) {
                continue;
            }
            let projected = canon_root.join(&rel_posix);
            if scope.is_abs_target_protected(&projected) {
                continue;
            }
            match entry.kind {
                DirEntryKind::Directory => {
                    if depth >= GENERAL_DOC_MAX_DEPTH {
                        continue;
                    }
                    let Ok(child_dir) = dir_handle.open_child_dir_no_follow(seg) else {
                        continue;
                    };
                    let Ok(child_id) = child_dir.identity() else {
                        continue;
                    };
                    if scope.is_dir_identity_protected(child_id) {
                        continue;
                    }
                    stack.push((child_dir, rel_posix, depth + 1));
                }
                DirEntryKind::RegularFile => {
                    if is_repo_instruction_doc(seg)
                        || !is_allowed_general_doc_extension(seg)
                        || entry.size_bytes > GENERAL_DOC_MAX_FILE_BYTES
                    {
                        continue;
                    }
                    candidates.push((rel_posix, entry.size_bytes));
                }
                DirEntryKind::Symlink | DirEntryKind::Other => {}
            }
        }
    }

    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    let mut blocks = Vec::new();
    let mut total_bytes = 0usize;
    for (rel_posix, _) in candidates {
        if blocks.len() >= GENERAL_DOC_MAX_FILES {
            break;
        }
        let sep_len: usize = if blocks.is_empty() { 0 } else { 2 };
        if GENERAL_DOC_MAX_TOTAL_BYTES.saturating_sub(total_bytes) < sep_len.saturating_add(256) {
            break;
        }
        let Ok(Some(snap)) =
            read_pinned_general_doc_from_handle(&root_handle, &canon_root, &scope, &rel_posix)
        else {
            continue;
        };
        let block = turn_input::render_general_doc_material_block(&snap);
        let next_total = total_bytes
            .saturating_add(sep_len)
            .saturating_add(block.len());
        if next_total > GENERAL_DOC_MAX_TOTAL_BYTES {
            continue;
        }
        total_bytes = next_total;
        blocks.push(block);
    }

    if blocks.is_empty() {
        Ok(None)
    } else {
        Ok(Some(blocks.join("\n\n")))
    }
}

pub async fn prompt_with_general_doc_materials(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    prompt: &str,
    project_id: Option<&str>,
    phase: Option<&crate::providers::improvement_scope::ImprovementPhasePlan>,
) -> String {
    let Some(phase) = phase else {
        return prompt.to_string();
    };
    if phase.phase != crate::providers::improvement_scope::ImprovementPhase::Doc
        || phase.skip_reason != Some("general_project")
    {
        return prompt.to_string();
    }
    let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return prompt.to_string();
    };
    let pid_owned = pid.to_string();
    let project_root = run_db(db, move |d| {
        let project = match d.get_project(&pid_owned) {
            Ok(p) => p,
            Err(DbError::NotFound { .. }) => return Ok(None),
            Err(err) => return Err(err),
        };
        if project.archived_at.is_some()
            || project.project_mode != af_desk_db::models::ProjectMode::General
            || project.path.trim().is_empty()
        {
            return Ok(None);
        }
        Ok(Some(PathBuf::from(project.path)))
    })
    .await;
    let Ok(Some(project_root)) = project_root else {
        return prompt.to_string();
    };
    let data_dir = data_dir.to_path_buf();
    let collected = tokio::task::spawn_blocking(move || {
        collect_allowed_general_doc_materials(&project_root, &data_dir)
    })
    .await;
    match collected {
        Ok(Ok(Some(block))) => {
            crate::conversation_recall::prepend_one_shot_quote_block(prompt, &block)
        }
        _ => prompt.to_string(),
    }
}

#[cfg(test)]
fn list_project_materials_on_disk(
    project_id: &str,
    project_root: &Path,
    data_dir: &Path,
    limit: usize,
    query: Option<&str>,
) -> Result<MaterialsListResponse, MaterialFsError> {
    list_project_materials_on_disk_inner(project_id, project_root, data_dir, limit, query, false)
}

fn list_project_materials_on_disk_inner(
    project_id: &str,
    project_root: &Path,
    data_dir: &Path,
    limit: usize,
    query: Option<&str>,
    bypass_cache: bool,
) -> Result<MaterialsListResponse, MaterialFsError> {
    let scope = ProtectedScope::for_data_dir(data_dir);
    let (root_handle, canon_root) = pin_project_root(project_root, &scope)?;
    let query_lower = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let stamp = compute_materials_cache_stamp(&root_handle, &canon_root);
    let cache_key = MaterialsCacheKey {
        canonical_root: canon_root.clone(),
        data_dir: data_dir.to_path_buf(),
        project_id: project_id.to_string(),
        query_normalized: query_lower.clone().unwrap_or_default(),
        limit,
    };
    if bypass_cache {
        invalidate_project_materials_cache(&canon_root);
    } else if let Ok(guard) = materials_list_cache().lock()
        && let Some(entry) = guard.get(&cache_key)
        && entry.cached_at.elapsed() < MATERIALS_CACHE_TTL
        && entry.stamp == stamp
    {
        return Ok(entry.response.clone());
    }

    let mut visited = 0usize;
    let mut walk_truncated = false;
    let mut candidates: Vec<(u128, String, u64)> = Vec::new();
    let initial_dir = root_handle
        .try_clone_cloexec()
        .map_err(map_bundle_fs_error)?;
    let mut stack: Vec<(PinnedDirHandle, String, usize)> = vec![(initial_dir, String::new(), 0)];

    while let Some((dir_handle, rel_prefix, depth)) = stack.pop() {
        if depth > MAX_WALK_DEPTH {
            continue;
        }
        let remaining = MAX_WALK_ENTRIES.saturating_sub(visited);
        if remaining == 0 {
            walk_truncated = true;
            break;
        }
        let Ok((entries, dir_truncated)) = dir_handle.read_dir_entries_no_follow(remaining) else {
            continue;
        };
        if dir_truncated {
            walk_truncated = true;
        }
        for entry in entries {
            visited = visited.saturating_add(1);
            if visited > MAX_WALK_ENTRIES {
                walk_truncated = true;
                break;
            }
            let seg = entry.name.as_str();
            if is_protected_dir_segment(seg) || is_forbidden_config_filename(seg) {
                continue;
            }
            let rel_posix = if rel_prefix.is_empty() {
                seg.to_string()
            } else {
                format!("{rel_prefix}/{seg}")
            };
            if is_forbidden_material_rel_path(&rel_posix) {
                continue;
            }
            let projected = canon_root.join(&rel_posix);
            if scope.is_abs_target_protected(&projected) {
                continue;
            }
            match entry.kind {
                DirEntryKind::Directory => {
                    let Ok(child_dir) = dir_handle.open_child_dir_no_follow(seg) else {
                        continue;
                    };
                    let Ok(child_id) = child_dir.identity() else {
                        continue;
                    };
                    if scope.is_dir_identity_protected(child_id) {
                        continue;
                    }
                    stack.push((child_dir, rel_posix, depth + 1));
                }
                DirEntryKind::RegularFile => {
                    if entry.size_bytes <= MAX_HASH_BYTES {
                        candidates.push((entry.mtime_nanos, rel_posix, entry.size_bytes));
                    }
                }
                DirEntryKind::Symlink | DirEntryKind::Other => {}
            }
        }
        if walk_truncated {
            break;
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let max_unfiltered_reads = limit.saturating_mul(3).max(24);
    let mut matched: Vec<(u128, MaterialListItem)> = Vec::new();
    let mut more_available = walk_truncated;
    let mut scanned_files = 0usize;
    let mut scanned_bytes = 0u64;
    for (_, rel_posix, approx_size) in candidates {
        if query_lower.is_some() {
            if scanned_files >= MAX_QUERY_SCAN_FILES || scanned_bytes >= MAX_QUERY_SCAN_BYTES {
                more_available = true;
                break;
            }
            let next_bytes = scanned_bytes.saturating_add(approx_size);
            if next_bytes > MAX_QUERY_SCAN_BYTES {
                more_available = true;
                if approx_size > MAX_QUERY_SCAN_BYTES {
                    continue;
                }
                break;
            }
            scanned_files += 1;
        } else {
            if scanned_files >= max_unfiltered_reads {
                more_available = true;
                break;
            }
            scanned_files += 1;
        }
        let Ok(snap) = read_safe_material_from_pinned_root_with_hook(
            &root_handle,
            &canon_root,
            &scope,
            &rel_posix,
            |_| {},
        ) else {
            continue;
        };
        if query_lower.is_some() {
            scanned_bytes = scanned_bytes.saturating_add(snap.size_bytes.max(approx_size));
        }
        if let Some(ref needle) = query_lower {
            let hit = snap.rel_path.to_lowercase().contains(needle)
                || snap.title.to_lowercase().contains(needle)
                || snap.excerpt.to_lowercase().contains(needle);
            if !hit {
                continue;
            }
        }
        if matched.len() >= limit {
            more_available = true;
            break;
        }
        matched.push((
            snap.mtime_nanos,
            MaterialListItem {
                material_id: encode_material_id(&snap.rel_path),
                project_id: project_id.to_string(),
                rel_path: snap.rel_path,
                title: snap.title,
                kind: snap.kind,
                size_bytes: snap.size_bytes,
                mtime: snap.mtime_rfc3339,
                sha256: snap.sha256,
                excerpt: snap.excerpt,
                truncated: snap.truncated,
            },
        ));
    }

    matched.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.rel_path.cmp(&b.1.rel_path)));
    let items = matched.into_iter().map(|(_, item)| item).collect();
    let response = MaterialsListResponse {
        project_id: project_id.to_string(),
        items,
        truncated: more_available,
    };
    if let Ok(mut guard) = materials_list_cache().lock() {
        if guard.len() >= MAX_MATERIALS_CACHE_ENTRIES {
            guard.retain(|_, entry| entry.cached_at.elapsed() < MATERIALS_CACHE_TTL);
        }
        if guard.len() >= MAX_MATERIALS_CACHE_ENTRIES
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.cached_at)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(
            cache_key,
            MaterialsCacheEntry {
                cached_at: Instant::now(),
                stamp,
                response: response.clone(),
            },
        );
    }
    Ok(response)
}

fn decode_project_id(
    raw: &str,
    ctx: &MaterialRouteContext<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes())
        .map_err(|_| Box::new(bad_request("Invalid percent-encoding in project id", ctx)))?;
    let trimmed = decoded.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed == "."
        || trimmed.contains("..")
    {
        return Err(Box::new(bad_request("Project id is invalid", ctx)));
    }
    Ok(trimmed.to_string())
}

fn match_materials_route(
    trimmed: &str,
    ctx: &MaterialRouteContext<'_>,
) -> Option<Result<MaterialsRoute, Box<Response<Full<Bytes>>>>> {
    let rest = trimmed.strip_prefix("/projects/")?;
    let (raw_pid, tail) = rest.split_once('/')?;
    if tail == "materials" {
        return Some(
            decode_project_id(raw_pid, ctx).map(|project_id| MaterialsRoute::List { project_id }),
        );
    }
    if let Some(raw_material_id) = tail.strip_prefix("materials/") {
        return Some(decode_project_id(raw_pid, ctx).map(|project_id| {
            let material_id = crate::auth::decode_uri_component_strict(raw_material_id.as_bytes())
                .unwrap_or_else(|_| raw_material_id.to_string());
            MaterialsRoute::Detail {
                project_id,
                material_id,
            }
        }));
    }
    None
}

fn query_param(raw_query: Option<&str>, key: &str) -> Option<String> {
    let q = raw_query?;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn parse_limit_param(
    raw_query: Option<&str>,
    ctx: &MaterialRouteContext<'_>,
) -> Result<usize, Box<Response<Full<Bytes>>>> {
    let Some(raw) = query_param(raw_query, "limit") else {
        return Ok(DEFAULT_MATERIALS_LIMIT);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Box::new(bad_request(
            "Query parameter 'limit' must be a positive integer",
            ctx,
        )));
    }
    let parsed = trimmed
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| {
            Box::new(bad_request(
                "Query parameter 'limit' must be a positive integer",
                ctx,
            ))
        })?;
    Ok(parsed.clamp(1, MAX_MATERIALS_LIMIT))
}

fn parse_bool_param(
    raw_query: Option<&str>,
    key: &str,
    ctx: &MaterialRouteContext<'_>,
) -> Result<bool, Box<Response<Full<Bytes>>>> {
    let Some(raw) = query_param(raw_query, key) else {
        return Ok(false);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        _ => Err(Box::new(bad_request(
            &format!("Query parameter '{key}' must be a boolean"),
            ctx,
        ))),
    }
}

fn enforce_project_materials_access(
    project_id: &str,
    for_send: bool,
    ctx: &MaterialRouteContext<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    if let Some(bearer) = ctx.bearer_token.filter(|tok| tok.starts_with("cds_")) {
        let Some(verified) = ctx.mobile_tokens.verify_cds_token(bearer) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid token",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if verified.scope == SCOPE_QA_NODE {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This endpoint is not permitted for a qa:node session.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if !verified.allowed_project_ids.is_empty() {
            let scope = crate::approved_recall::RecallProjectScope::from_allowed(Some(
                verified.allowed_project_ids,
            ));
            let aliases =
                crate::features::read_api::registry::Registry::aliases(ctx.db).unwrap_or_default();
            if !scope.allows(Some(project_id), &aliases) {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "project_forbidden",
                    "This session is not permitted to access this project.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
        }
        if for_send && verified.scope == SCOPE_MOBILE_READONLY {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "readonly_forbidden",
                "Read-only mobile sessions cannot inspect materials for send.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }
    if for_send && ctx.actor == SCOPE_MOBILE_READONLY {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "readonly_forbidden",
            "Read-only mobile sessions cannot inspect materials for send.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(())
}

pub async fn handle(
    method: &Method,
    trimmed: &str,
    ctx: &MaterialRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let matched = match_materials_route(trimmed, ctx)?;
    if !matches!(*method, Method::GET | Method::HEAD) {
        return Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Project materials endpoints are read-only.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let route = match matched {
        Ok(route) => route,
        Err(resp) => return Some(*resp),
    };

    match route {
        MaterialsRoute::List { project_id } => {
            if let Err(resp) = enforce_project_materials_access(&project_id, false, ctx) {
                return Some(*resp);
            }
            let limit = match parse_limit_param(ctx.raw_query, ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            let query = query_param(ctx.raw_query, "q");
            let refresh = matches!(
                query_param(ctx.raw_query, "refresh").as_deref(),
                Some("1" | "true")
            );
            let pid_lookup = project_id.clone();
            let project = match run_db(ctx.db, move |db| {
                let project = db.get_project(&pid_lookup)?;
                if project.archived_at.is_some() {
                    return Err(DbError::NotFound {
                        code: "project_not_found",
                        message: format!("Project {pid_lookup} is archived"),
                    });
                }
                Ok(project)
            })
            .await
            {
                Ok(p) => p,
                Err(err) => return Some(db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)),
            };
            let project_root = PathBuf::from(&project.path);
            let data_dir = ctx.data_dir.to_path_buf();
            let listed = tokio::task::spawn_blocking(move || {
                list_project_materials_on_disk_inner(
                    &project_id,
                    &project_root,
                    &data_dir,
                    limit,
                    query.as_deref(),
                    refresh,
                )
            })
            .await;
            Some(match listed {
                Ok(Ok(payload)) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &payload,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Ok(Err(MaterialFsError::PermissionDenied)) => json_error_opts(
                    StatusCode::FORBIDDEN,
                    "material_permission_denied",
                    "Material access is denied.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Ok(Err(MaterialFsError::Unavailable)) => json_error_opts(
                    StatusCode::GONE,
                    "material_unavailable",
                    "Project directory is unavailable.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    &err.to_string(),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        MaterialsRoute::Detail {
            project_id,
            material_id,
        } => {
            let for_send = match parse_bool_param(ctx.raw_query, "forSend", ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            if let Err(resp) = enforce_project_materials_access(&project_id, for_send, ctx) {
                return Some(*resp);
            }
            let pid_lookup = project_id.clone();
            let project = match run_db(ctx.db, move |db| {
                let project = db.get_project(&pid_lookup)?;
                if project.archived_at.is_some() {
                    return Err(DbError::NotFound {
                        code: "project_not_found",
                        message: format!("Project {pid_lookup} is archived"),
                    });
                }
                Ok(project)
            })
            .await
            {
                Ok(p) => p,
                Err(err) => return Some(db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)),
            };
            let Some(rel_posix) = decode_material_id(&material_id) else {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "material_permission_denied",
                    "Material identifier is invalid or outside the project boundary.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            if is_forbidden_material_rel_path(&rel_posix) {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "material_permission_denied",
                    "Material path is restricted by security policy.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let project_root = PathBuf::from(&project.path);
            let data_dir = ctx.data_dir.to_path_buf();
            let read_res = tokio::task::spawn_blocking(move || {
                let scope = ProtectedScope::for_data_dir(&data_dir);
                read_safe_material_file(&project_root, &scope, &rel_posix)
            })
            .await;
            Some(match read_res {
                Ok(Ok(snap)) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &MaterialDetailResponse {
                        material_id: encode_material_id(&snap.rel_path),
                        project_id,
                        rel_path: snap.rel_path,
                        title: snap.title,
                        kind: snap.kind,
                        size_bytes: snap.size_bytes,
                        mtime: snap.mtime_rfc3339,
                        sha256: snap.sha256,
                        excerpt: snap.excerpt,
                        truncated: snap.truncated,
                        preview_available: snap.preview_available,
                        content: snap.content,
                    },
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Ok(Err(MaterialFsError::PermissionDenied)) => json_error_opts(
                    StatusCode::FORBIDDEN,
                    "material_permission_denied",
                    "Material access is denied.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Ok(Err(MaterialFsError::Unavailable)) => json_error_opts(
                    if for_send {
                        StatusCode::GONE
                    } else {
                        StatusCode::NOT_FOUND
                    },
                    if for_send {
                        "material_unavailable"
                    } else {
                        "material_not_found"
                    },
                    "Material file is unavailable.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    &err.to_string(),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
    }
}

fn is_lower_hex_64(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_material_ref(
    body: &Value,
    ctx: &MaterialGuardContext<'_>,
) -> Result<Option<ParsedMaterialRef>, Box<Response<Full<Bytes>>>> {
    let Some(raw) = body.get("materialRef") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let Some(obj) = raw.as_object() else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_material_ref",
            "materialRef must be an object.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    let read_req = |key: &str| -> Result<String, Box<Response<Full<Bytes>>>> {
        obj.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| {
                Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_material_ref",
                    &format!("materialRef.{key} is required."),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            })
    };
    let id = read_req("id")?;
    let project_id = read_req("projectId")?;
    let sha256 = read_req("sha256")?;
    let kind = read_req("kind")?;
    if !is_lower_hex_64(&sha256) {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_material_ref",
            "materialRef.sha256 must be a 64-character lowercase hex string.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(Some(ParsedMaterialRef {
        id,
        project_id,
        sha256,
        kind,
    }))
}

fn material_ref_guard_capability_rejection(
    ctx: &MaterialGuardContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    if ctx.b2.is_material_ref_guard_test_disabled() {
        return Some(crate::capability::unavailable_response(
            crate::capability::Capability::SessionsMaterialRefGuard,
            crate::capability::Reason::Disabled,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let row = crate::capability::rows()
        .find(|r| r.capability == crate::capability::Capability::SessionsMaterialRefGuard)?;
    let probe = crate::capability::ProbeCtx::default().with_data_dir(Some(ctx.data_dir));
    match (row.state)(&probe) {
        crate::capability::State::Available => None,
        crate::capability::State::Unavailable(reason) => {
            Some(crate::capability::unavailable_response(
                row.capability,
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
    }
}

fn extract_request_text(body: &Value) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for key in [
        "prompt", "content", "message", "body", "bodyText", "text", "purpose", "title", "brief",
        "task",
    ] {
        if let Some(s) = body
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(s);
        }
    }
    if let Some(input) = body.get("input").and_then(Value::as_object) {
        for key in ["text", "prompt", "content", "body", "brief", "task"] {
            if let Some(s) = input
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parts.push(s);
            }
        }
    }
    parts.join(" ")
}

fn classify_request_intent(body: &Value) -> RequestExecutionClass {
    for key in ["taskKind", "requestKind", "actionKind"] {
        if let Some(raw) = body
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let lower = raw.to_ascii_lowercase();
            if EXPLICIT_CODE_REQUEST_KINDS.contains(&lower.as_str()) {
                return RequestExecutionClass::CodeModificationOrGitOps;
            }
        }
    }
    let normalized = sanitize_plain_text(&extract_request_text(body), 4_000).to_lowercase();
    if CODE_REQUEST_PHRASES
        .iter()
        .any(|phrase| normalized.contains(phrase))
    {
        return RequestExecutionClass::CodeModificationOrGitOps;
    }
    RequestExecutionClass::General
}

fn is_material_compatible_with_request(
    live_kind: MaterialKind,
    request_class: RequestExecutionClass,
) -> bool {
    match request_class {
        RequestExecutionClass::General => true,
        RequestExecutionClass::CodeModificationOrGitOps => {
            matches!(live_kind, MaterialKind::Code | MaterialKind::Data)
        }
    }
}

fn verify_recipient_match_on_db(
    db: &DeskDb,
    material_project_id: &str,
    target: MaterialSendTarget<'_>,
) -> Result<(), (StatusCode, &'static str, String)> {
    let mismatch = |msg: &str| {
        (
            StatusCode::CONFLICT,
            "material_recipient_mismatch",
            msg.to_string(),
        )
    };
    let aliases = Registry::aliases(db).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            err.to_string(),
        )
    })?;
    let material_project_id = aliases.stored_id(material_project_id);
    let is_other_project = |id: &str| aliases.stored_id(id) != material_project_id;
    match target {
        MaterialSendTarget::SessionCreate { target_project_id } => {
            if target_project_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none_or(is_other_project)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the target session project.",
                ));
            }
            Ok(())
        }
        MaterialSendTarget::SessionMessage {
            session_id,
            body_project_id,
        } => {
            if let Some(bp) = body_project_id.map(str::trim).filter(|s| !s.is_empty())
                && is_other_project(bp)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the request projectId.",
                ));
            }
            let session = db.get_session(session_id).map_err(|err| match err {
                DbError::NotFound { code, message } => (StatusCode::NOT_FOUND, code, message),
                other => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "db_error",
                    other.to_string(),
                ),
            })?;
            if session
                .project_id
                .as_deref()
                .map(str::trim)
                .is_none_or(is_other_project)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the existing session's bound project.",
                ));
            }
            Ok(())
        }
        MaterialSendTarget::HomeProjectRequest {
            target_project_id,
            project_name,
        } => {
            if let Some(tpid) = target_project_id.map(str::trim).filter(|s| !s.is_empty()) {
                if is_other_project(tpid) {
                    return Err(mismatch(
                        "materialRef.projectId does not match targetProjectId.",
                    ));
                }
                return Ok(());
            }
            if let Some(name) = project_name.map(str::trim).filter(|s| !s.is_empty()) {
                let matches = db.find_active_projects_by_name(name).map_err(|err| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "db_error",
                        err.to_string(),
                    )
                })?;
                if let [only] = matches.as_slice()
                    && !is_other_project(&only.id)
                {
                    return Ok(());
                }
            }
            Err(mismatch(
                "materialRef.projectId does not match the resolved home target project.",
            ))
        }
        MaterialSendTarget::BotMessage {
            bot_id,
            body_project_id,
        } => {
            if let Some(bp) = body_project_id.map(str::trim).filter(|s| !s.is_empty())
                && is_other_project(bp)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the request projectId.",
                ));
            }
            let bot = db.get_bot(bot_id).map_err(|err| match err {
                DbError::NotFound { code, message } => (StatusCode::NOT_FOUND, code, message),
                other => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "db_error",
                    other.to_string(),
                ),
            })?;
            if matches!(
                bot.get("state").and_then(Value::as_str),
                Some("archived" | "deleted")
            ) {
                return Err(mismatch("Target bot is not active."));
            }
            if let Some(bot_pid) = bot
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && is_other_project(bot_pid)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the target bot's bound project.",
                ));
            }
            Ok(())
        }
        MaterialSendTarget::RoomMessage {
            room_id,
            reply_target_bot_id,
            explicit_target_bot_id,
            deep_drill,
            body_project_id,
        } => {
            if let Some(bp) = body_project_id.map(str::trim).filter(|s| !s.is_empty())
                && is_other_project(bp)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the request projectId.",
                ));
            }
            let snap = db
                .load_p4_room_execution_snapshot(room_id)
                .map_err(|err| match err {
                    DbError::NotFound { code, message } => (StatusCode::NOT_FOUND, code, message),
                    other => (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "db_error",
                        other.to_string(),
                    ),
                })?;
            if snap.state == "archived" {
                return Err(mismatch("Target room is archived."));
            }
            let mut active_members: Vec<(String, Option<String>)> = Vec::new();
            for member_id in &snap.members {
                if let Ok(bot) = db.get_bot(member_id)
                    && bot.get("state").and_then(Value::as_str) == Some("active")
                {
                    let bound_pid = bot
                        .get("projectId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    active_members.push((member_id.clone(), bound_pid));
                }
            }
            if active_members.is_empty() {
                return Err(mismatch("Target room has no active member bots."));
            }
            let validate_room_bot = |target_bid: &str| {
                let Some((_, bound_pid)) = active_members.iter().find(|(id, _)| id == target_bid)
                else {
                    return Err(mismatch(
                        "Specified target bot is not an active member of this room.",
                    ));
                };
                if let Some(bpid) = bound_pid
                    && is_other_project(bpid)
                {
                    return Err(mismatch(
                        "materialRef.projectId does not match the targeted room bot's project.",
                    ));
                }
                Ok(())
            };
            let reply_bot = reply_target_bot_id.map(str::trim).filter(|s| !s.is_empty());
            let explicit_bot = explicit_target_bot_id
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(eb) = explicit_bot {
                validate_room_bot(eb)?;
            }
            if let Some(rb) = reply_bot {
                validate_room_bot(rb)?;
                if let Some(eb) = explicit_bot
                    && eb != rb
                {
                    return Err(mismatch(
                        "Conflicting room target bots cannot both receive this materialRef.",
                    ));
                }
                if !deep_drill {
                    return Ok(());
                }
            }
            if let Some(coord_id) = snap.coordinator_bot_id.as_deref()
                && let Some((_, Some(coord_pid))) =
                    active_members.iter().find(|(id, _)| id == coord_id)
                && is_other_project(coord_pid)
            {
                return Err(mismatch(
                    "materialRef.projectId does not match the room coordinator bot's project.",
                ));
            }
            if active_members
                .iter()
                .any(|(_, pid)| pid.as_deref().is_some_and(is_other_project))
            {
                return Err(mismatch(
                    "materialRef.projectId conflicts with a targeted active room bot's bound project.",
                ));
            }
            Ok(())
        }
    }
}

pub async fn verify_material_ref_for_send(
    ctx: &MaterialGuardContext<'_>,
    body: &Value,
    target: MaterialSendTarget<'_>,
) -> Result<Option<VerifiedMaterial>, Box<Response<Full<Bytes>>>> {
    if body.get("materialRef").is_none_or(Value::is_null) {
        return Ok(None);
    }
    if let Some(resp) = material_ref_guard_capability_rejection(ctx) {
        return Err(Box::new(resp));
    }
    let Some(material_ref) = parse_material_ref(body, ctx)? else {
        return Ok(None);
    };
    let aliases = match run_db(ctx.db, Registry::aliases).await {
        Ok(aliases) => aliases,
        Err(err) => {
            return Err(Box::new(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                &err.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    };
    let stored_project_id = aliases.stored_id(&material_ref.project_id).to_string();

    if ctx.actor == SCOPE_MOBILE_READONLY {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "readonly_forbidden",
            "Read-only mobile sessions cannot send messages with material references.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if let Some(bearer) = ctx.bearer_token.filter(|tok| tok.starts_with("cds_")) {
        let Some(verified) = ctx.b2.verify_cds_token(bearer) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid token",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if verified.scope == SCOPE_QA_NODE {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This endpoint is not permitted for a qa:node session.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if verified.scope == SCOPE_MOBILE_READONLY {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "readonly_forbidden",
                "Read-only mobile sessions cannot send messages with material references.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        let scope = crate::approved_recall::RecallProjectScope::from_allowed(Some(
            verified.allowed_project_ids,
        ));
        if !scope.allows(Some(&stored_project_id), &aliases) {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "project_forbidden",
                "This session is not permitted to access the referenced material's project.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }

    let Some(rel_posix) = decode_material_id(&material_ref.id) else {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "material_permission_denied",
            "materialRef.id is invalid or outside the project boundary.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    if is_forbidden_material_rel_path(&rel_posix) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "material_permission_denied",
            "Referenced material path is restricted by security policy.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    let pid_lookup = stored_project_id.clone();
    let project_path = match run_db(ctx.db, move |db| {
        let project = db.get_project(&pid_lookup)?;
        if project.archived_at.is_some() {
            return Ok(None);
        }
        Ok(Some(PathBuf::from(project.path)))
    })
    .await
    {
        Ok(Some(path)) => path,
        Ok(None) | Err(DbError::NotFound { .. }) => {
            return Err(Box::new(json_error_opts(
                StatusCode::GONE,
                "material_unavailable",
                "Referenced material project is unavailable.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        Err(err) => {
            return Err(Box::new(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                &err.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    };

    let data_dir = ctx.data_dir.to_path_buf();
    let rel_for_fs = rel_posix.clone();
    let read_res = tokio::task::spawn_blocking(move || {
        let scope = ProtectedScope::for_data_dir(&data_dir);
        read_safe_material_keeping_binary(
            &project_path,
            &scope,
            &rel_for_fs,
            MAX_SINGLE_ATTACHMENT_BYTES,
        )
    })
    .await;

    let live = match read_res {
        Ok(Ok(snap)) => snap,
        Ok(Err(MaterialFsError::PermissionDenied)) => {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "material_permission_denied",
                "Referenced material cannot be read under security policy.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        Ok(Err(MaterialFsError::Unavailable)) => {
            return Err(Box::new(json_error_opts(
                StatusCode::GONE,
                "material_unavailable",
                "Referenced material no longer exists or is unreadable.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        Err(err) => {
            return Err(Box::new(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                &err.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    };

    if material_ref.sha256 != live.sha256 || material_ref.kind != live.kind.as_str() {
        return Err(Box::new(json_error_opts(
            StatusCode::CONFLICT,
            "material_version_mismatch",
            "Referenced material changed on disk or its kind does not match the live file.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    let mat_pid = stored_project_id.clone();
    let owned_target = OwnedSendTarget::from_ref(target);
    let recipient_res = run_db(ctx.db, move |db| {
        Ok(verify_recipient_match_on_db(
            db,
            &mat_pid,
            owned_target.as_ref(),
        ))
    })
    .await;
    match recipient_res {
        Ok(Ok(())) => {}
        Ok(Err((status, code, message))) => {
            return Err(Box::new(json_error_opts(
                status,
                code,
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        Err(err) => {
            return Err(Box::new(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "db_error",
                &err.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }

    let request_class = classify_request_intent(body);
    if !is_material_compatible_with_request(live.kind, request_class) {
        return Err(Box::new(json_error_opts(
            StatusCode::CONFLICT,
            "material_request_mismatch",
            "This request asks for code or git operations that do not match the live material kind.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    Ok(Some(VerifiedMaterial::new(
        MaterialRef {
            id: material_ref.id,
            project_id: stored_project_id,
            sha256: material_ref.sha256,
            kind: material_ref.kind,
        },
        &live,
    )))
}

enum OwnedSendTarget {
    SessionCreate {
        target_project_id: Option<String>,
    },
    SessionMessage {
        session_id: String,
        body_project_id: Option<String>,
    },
    HomeProjectRequest {
        target_project_id: Option<String>,
        project_name: Option<String>,
    },
    BotMessage {
        bot_id: String,
        body_project_id: Option<String>,
    },
    RoomMessage {
        room_id: String,
        reply_target_bot_id: Option<String>,
        explicit_target_bot_id: Option<String>,
        deep_drill: bool,
        body_project_id: Option<String>,
    },
}

impl OwnedSendTarget {
    fn from_ref(target: MaterialSendTarget<'_>) -> Self {
        match target {
            MaterialSendTarget::SessionCreate { target_project_id } => Self::SessionCreate {
                target_project_id: target_project_id.map(ToString::to_string),
            },
            MaterialSendTarget::SessionMessage {
                session_id,
                body_project_id,
            } => Self::SessionMessage {
                session_id: session_id.to_string(),
                body_project_id: body_project_id.map(ToString::to_string),
            },
            MaterialSendTarget::HomeProjectRequest {
                target_project_id,
                project_name,
            } => Self::HomeProjectRequest {
                target_project_id: target_project_id.map(ToString::to_string),
                project_name: project_name.map(ToString::to_string),
            },
            MaterialSendTarget::BotMessage {
                bot_id,
                body_project_id,
            } => Self::BotMessage {
                bot_id: bot_id.to_string(),
                body_project_id: body_project_id.map(ToString::to_string),
            },
            MaterialSendTarget::RoomMessage {
                room_id,
                reply_target_bot_id,
                explicit_target_bot_id,
                deep_drill,
                body_project_id,
            } => Self::RoomMessage {
                room_id: room_id.to_string(),
                reply_target_bot_id: reply_target_bot_id.map(ToString::to_string),
                explicit_target_bot_id: explicit_target_bot_id.map(ToString::to_string),
                deep_drill,
                body_project_id: body_project_id.map(ToString::to_string),
            },
        }
    }

    fn as_ref(&self) -> MaterialSendTarget<'_> {
        match self {
            Self::SessionCreate { target_project_id } => MaterialSendTarget::SessionCreate {
                target_project_id: target_project_id.as_deref(),
            },
            Self::SessionMessage {
                session_id,
                body_project_id,
            } => MaterialSendTarget::SessionMessage {
                session_id,
                body_project_id: body_project_id.as_deref(),
            },
            Self::HomeProjectRequest {
                target_project_id,
                project_name,
            } => MaterialSendTarget::HomeProjectRequest {
                target_project_id: target_project_id.as_deref(),
                project_name: project_name.as_deref(),
            },
            Self::BotMessage {
                bot_id,
                body_project_id,
            } => MaterialSendTarget::BotMessage {
                bot_id,
                body_project_id: body_project_id.as_deref(),
            },
            Self::RoomMessage {
                room_id,
                reply_target_bot_id,
                explicit_target_bot_id,
                deep_drill,
                body_project_id,
            } => MaterialSendTarget::RoomMessage {
                room_id,
                reply_target_bot_id: reply_target_bot_id.as_deref(),
                explicit_target_bot_id: explicit_target_bot_id.as_deref(),
                deep_drill: *deep_drill,
                body_project_id: body_project_id.as_deref(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::{
        MAX_QUERY_SCAN_FILES, MaterialFsError, MaterialKind, ProtectedScope, RequestExecutionClass,
        classify_material_kind, classify_request_intent, decode_material_id, encode_material_id,
        is_forbidden_material_rel_path, is_material_compatible_with_request,
        list_project_materials_on_disk, pin_project_root, read_safe_material_file,
        read_safe_material_from_pinned_root_with_hook,
    };

    fn fresh_temp_root(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("af-materials-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    #[test]
    fn material_id_roundtrip_and_traversal_rejection() {
        let encoded = encode_material_id("docs/draft.md");
        assert_eq!(
            decode_material_id(&encoded).as_deref(),
            Some("docs/draft.md")
        );

        for invalid in [
            "docs/draft.md",
            "m1_",
            &encode_material_id("../secret.txt"),
            &encode_material_id("/etc/passwd"),
            &encode_material_id("docs//draft.md"),
            &encode_material_id("docs\\draft.md"),
            &encode_material_id("C:secret.txt"),
        ] {
            assert!(
                decode_material_id(invalid).is_none(),
                "expected invalid materialId: {invalid}"
            );
        }
    }

    #[test]
    fn classifier_distinguishes_kinds_and_blocks_code_ops_on_non_code_materials() {
        assert_eq!(
            classify_material_kind("docs/launch-draft.md", Some("# Launch Plan\nDetails")),
            MaterialKind::Document
        );
        assert_eq!(
            classify_material_kind("notes/event-memo.md", Some("Checklist notes")),
            MaterialKind::Notes
        );
        assert_eq!(
            classify_material_kind("src/main.rs", Some("fn main() {}")),
            MaterialKind::Code
        );
        assert_eq!(
            classify_material_kind("data/budget.csv", Some("item,cost\n")),
            MaterialKind::Data
        );

        let pr_req = json!({ "content": "이 원고로 코드 변경하고 PR 검토해줘" });
        assert_eq!(
            classify_request_intent(&pr_req),
            RequestExecutionClass::CodeModificationOrGitOps
        );
        assert!(!is_material_compatible_with_request(
            MaterialKind::Document,
            classify_request_intent(&pr_req)
        ));
        assert!(!is_material_compatible_with_request(
            MaterialKind::Notes,
            classify_request_intent(&pr_req)
        ));
        assert!(is_material_compatible_with_request(
            MaterialKind::Code,
            classify_request_intent(&pr_req)
        ));

        let edit_doc_req = json!({ "content": "이 초안 문서 문단을 다듬고 요약해줘" });
        assert_eq!(
            classify_request_intent(&edit_doc_req),
            RequestExecutionClass::General
        );
        assert!(is_material_compatible_with_request(
            MaterialKind::Document,
            classify_request_intent(&edit_doc_req)
        ));

        for field_req in [
            json!({ "body": "이 원고로 코드 변경하고 PR 검토해줘" }),
            json!({ "brief": "Please review pr and merge branch" }),
            json!({ "task": "Apply patch and refactor code" }),
        ] {
            assert_eq!(
                classify_request_intent(&field_req),
                RequestExecutionClass::CodeModificationOrGitOps,
                "{field_req}"
            );
        }
    }

    #[test]
    fn query_scan_budget_bounds_full_file_hashing_and_marks_truncated() {
        let root = fresh_temp_root("query-budget");
        let data_dir = root.join("data");
        let proj_dir = root.join("proj");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&proj_dir).expect("proj dir");
        for idx in 0..=MAX_QUERY_SCAN_FILES {
            fs::write(
                proj_dir.join(format!("doc-{idx:03}.md")),
                format!("# Note {idx}\nbody"),
            )
            .expect("write doc");
        }
        let resp = list_project_materials_on_disk(
            "proj-budget",
            &proj_dir,
            &data_dir,
            20,
            Some("never-matching-needle-xyz"),
        )
        .expect("list materials");
        assert!(resp.items.is_empty());
        assert!(resp.truncated);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn forbidden_rel_paths_cover_secrets_and_protected_dirs() {
        for blocked in [
            ".env",
            ".env.local",
            "sub/.ENV.production",
            ".git/config",
            ".agent-flow/state.json",
            ".ssh/id_rsa",
            "certs/server.pem",
            "certs/private.key",
            "node_modules/pkg/index.js",
            "secrets.json",
            "credentials.json",
        ] {
            assert!(
                is_forbidden_material_rel_path(blocked),
                "expected forbidden: {blocked}"
            );
        }
        for allowed in [
            "docs/draft.md",
            "notes/event.txt",
            "src/app.ts",
            "budget.csv",
        ] {
            assert!(
                !is_forbidden_material_rel_path(allowed),
                "expected allowed: {allowed}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn pinned_root_openat_blocks_intermediate_dir_swap_toctou_and_nested_data_dir() {
        let root = fresh_temp_root("openat-toctou");
        let proj_dir = root.join("proj");
        let nested_data_dir = proj_dir.join("runtime-data");
        let outside_dir = root.join("outside");
        fs::create_dir_all(proj_dir.join("docs/sub")).expect("docs/sub");
        fs::create_dir_all(nested_data_dir.join("vault")).expect("nested data/vault");
        fs::create_dir_all(outside_dir.join("sub")).expect("outside/sub");

        fs::write(proj_dir.join("docs/sub/note.md"), b"# Safe Note\nin-tree").expect("safe note");
        fs::write(nested_data_dir.join("vault/secret.md"), b"VAULT_SECRET").expect("vault secret");
        fs::write(outside_dir.join("sub/note.md"), b"OUTSIDE_TOCTOU_LEAK").expect("outside secret");

        let fifo_path = proj_dir.join("docs/stream.fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo_path)
                .status()
                .is_ok_and(|s| s.success()),
            "mkfifo fixture"
        );

        let scope = ProtectedScope::for_data_dir(&nested_data_dir);
        let listed = list_project_materials_on_disk("p1", &proj_dir, &nested_data_dir, 20, None)
            .expect("list ok");
        assert_eq!(listed.items.len(), 1);
        assert_eq!(listed.items[0].rel_path, "docs/sub/note.md");

        assert_eq!(
            read_safe_material_file(&proj_dir, &scope, "runtime-data/vault/secret.md").err(),
            Some(MaterialFsError::PermissionDenied)
        );
        assert_eq!(
            read_safe_material_file(&proj_dir, &scope, "docs/stream.fifo").err(),
            Some(MaterialFsError::PermissionDenied)
        );

        let (root_handle, canon_root) = pin_project_root(&proj_dir, &scope).expect("pin root");
        let backup_docs = root.join("docs-original");
        let snap = read_safe_material_from_pinned_root_with_hook(
            &root_handle,
            &canon_root,
            &scope,
            "docs/sub/note.md",
            |seg| {
                if seg == "docs" {
                    fs::rename(proj_dir.join("docs"), &backup_docs).expect("rename docs");
                    symlink(&outside_dir, proj_dir.join("docs")).expect("swap docs to symlink");
                }
            },
        )
        .expect("already-pinned intermediate fd stays on original in-tree dir");
        assert_eq!(snap.content.as_deref(), Some("# Safe Note\nin-tree"));
        assert!(
            !snap
                .content
                .unwrap_or_default()
                .contains("OUTSIDE_TOCTOU_LEAK")
        );

        assert_eq!(
            read_safe_material_file(&proj_dir, &scope, "docs/sub/note.md").err(),
            Some(MaterialFsError::PermissionDenied)
        );
        let after_swap_list =
            list_project_materials_on_disk("p1", &proj_dir, &nested_data_dir, 20, None)
                .expect("list after swap");
        assert!(after_swap_list.items.is_empty());

        let linked_parent = root.join("linked-parent");
        symlink(&outside_dir, &linked_parent).expect("symlink ancestor");
        let linked_proj = linked_parent.join("sub");
        assert_eq!(
            pin_project_root(&linked_proj, &scope).err(),
            Some(MaterialFsError::PermissionDenied)
        );
        assert_eq!(
            read_safe_material_file(&linked_proj, &scope, "note.md").err(),
            Some(MaterialFsError::PermissionDenied)
        );
        assert_eq!(
            list_project_materials_on_disk("p1", &linked_proj, &nested_data_dir, 20, None).err(),
            Some(MaterialFsError::PermissionDenied)
        );

        let protected_child_proj = nested_data_dir.join("vault/nested-proj");
        fs::create_dir_all(&protected_child_proj).expect("create protected child proj");
        assert_eq!(
            pin_project_root(&protected_child_proj, &scope).err(),
            Some(MaterialFsError::PermissionDenied)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn protected_scope_blocks_every_registered_provider_settings_dir_under_home() {
        for name in crate::providers::registered_descriptors()
            .flat_map(crate::providers::ProviderDescriptor::credential_file_names)
        {
            assert!(super::is_forbidden_material_rel_path(name), "{name}");
            assert!(!super::is_forbidden_material_rel_path(&format!(
                "docs/{name}.md"
            )));
        }
        let root = std::env::temp_dir().join(format!(
            "af-material-provider-scope-{}",
            uuid::Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        let home_path = root.join("home");
        fs::create_dir_all(&data_dir).expect("create data_dir");
        let settings_dir = home_path.join(".synthetic");
        let store_dir = home_path.join(".synthetic-store");
        let linked_store_dir = root.join("linked-store");
        for dir in [
            &settings_dir,
            &store_dir,
            &linked_store_dir,
            &home_path.join(".config"),
        ] {
            fs::create_dir_all(dir).expect("create home dir");
        }
        std::os::unix::fs::symlink(&linked_store_dir, home_path.join(".config/synthetic"))
            .expect("link store dir");
        let scope = ProtectedScope::for_data_dir_and_home(&data_dir, home_path.to_str());
        let login_dirs = crate::policy_shadow::collect_protected_login_dirs_with_home(
            &data_dir,
            home_path.to_str(),
        );
        let resolved_home = fs::canonicalize(&home_path).expect("canonicalize home");
        for descriptor in crate::providers::registered_descriptors() {
            for dir in descriptor.private_home_dirs() {
                let resolved_root =
                    super::normalize_slash_path(&resolved_home.join(dir).to_string_lossy());
                let login = login_dirs
                    .iter()
                    .find(|login| {
                        **login == resolved_root || login.starts_with(&format!("{resolved_root}/"))
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "{} missing protected login dir under {resolved_root}: {login_dirs:?}",
                            descriptor.id
                        )
                    });
                let sample = std::path::PathBuf::from(login).join("token.json");
                assert!(
                    scope.is_abs_target_protected(&sample),
                    "{} should be protected: {}",
                    descriptor.id,
                    sample.display()
                );
                let sibling =
                    std::path::PathBuf::from(format!("{resolved_root}-notes")).join("readme.md");
                assert!(
                    !scope.is_abs_target_protected(&sibling),
                    "{} sibling should stay allowed: {}",
                    descriptor.id,
                    sibling.display()
                );
            }
        }
        let known = |dir: &std::path::Path| {
            super::dir_identity_for_existing_path(dir)
                .is_some_and(|id| scope.is_dir_identity_protected(id))
        };
        assert!(known(&settings_dir));
        assert!(!known(&store_dir));
        for rejected in [
            store_dir.clone(),
            store_dir.join("missing"),
            linked_store_dir,
        ] {
            assert_eq!(
                pin_project_root(&rejected, &scope).err(),
                Some(MaterialFsError::PermissionDenied),
                "{}",
                rejected.display()
            );
        }
        #[cfg(target_os = "macos")]
        {
            fs::create_dir_all(resolved_home.join("notes")).expect("create notes dir");
            let resolved_data = fs::canonicalize(&data_dir).expect("canonicalize data_dir");
            let spelled_data = format!("/System/Volumes/Data{}", resolved_data.display());
            let spelled_scope = ProtectedScope::for_data_dir_and_home(
                std::path::Path::new(&spelled_data),
                home_path.to_str(),
            );
            for data_scope in [&scope, &spelled_scope] {
                for target in [
                    resolved_data.join("a.md"),
                    format!("{spelled_data}/a.md").into(),
                ] {
                    assert!(
                        data_scope.is_abs_target_protected(&target),
                        "{}",
                        target.display()
                    );
                }
            }
            for (dir, protected) in [
                (".synthetic", true),
                (".synthetic-store", true),
                ("notes", false),
            ] {
                let usual = resolved_home.join(dir);
                let on_data_volume =
                    std::path::PathBuf::from(format!("/System/Volumes/Data{}", usual.display()));
                assert_eq!(
                    pin_project_root(&on_data_volume, &scope).err(),
                    protected.then_some(MaterialFsError::PermissionDenied),
                    "{dir}"
                );
                for prefix in ["/System/Volumes/Data", "/.nofollow", "/.resolve/1"] {
                    let target =
                        std::path::PathBuf::from(format!("{prefix}{}/a.md", usual.display()));
                    assert_eq!(
                        scope.is_abs_target_protected(&target),
                        protected,
                        "{}",
                        target.display()
                    );
                }
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn materials_cache_hits_invalidates_on_mtime_and_bounds_unfiltered_reads() {
        let root =
            std::env::temp_dir().join(format!("af-materials-cache-{}", uuid::Uuid::new_v4()));
        let proj = root.join("proj");
        let data = root.join("data");
        fs::create_dir_all(&proj).expect("proj");
        fs::create_dir_all(&data).expect("data");
        fs::write(proj.join("notes.md"), "# First\nhello world\n").expect("write");

        let first =
            list_project_materials_on_disk("p-cache", &proj, &data, 20, None).expect("first list");
        assert_eq!(first.items.len(), 1);
        let second =
            list_project_materials_on_disk("p-cache", &proj, &data, 20, None).expect("cached list");
        assert_eq!(second.items.len(), 1);
        assert_eq!(first.items[0].sha256, second.items[0].sha256);

        fs::write(proj.join("second.md"), "# Second\nnew doc\n").expect("write second");
        super::invalidate_project_materials_cache(&proj);
        let after = list_project_materials_on_disk("p-cache", &proj, &data, 20, None)
            .expect("after invalidation");
        assert_eq!(after.items.len(), 2);

        let sub = proj.join("sub");
        fs::create_dir_all(&sub).expect("sub");
        let before_sub_file =
            list_project_materials_on_disk("p-cache", &proj, &data, 20, None).expect("with sub");
        assert_eq!(before_sub_file.items.len(), 2);
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(sub.join("deep.md"), "# Deep\ninside subdir\n").expect("deep");
        let after_sub_file =
            list_project_materials_on_disk("p-cache", &proj, &data, 20, None).expect("after sub");
        assert_eq!(after_sub_file.items.len(), 3);

        let _ = fs::remove_dir_all(&root);
    }
}
