use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path};

use af_desk_db::bot_knowledge_folders::{
    BotKnowledgeFolderView, CreateKnowledgeFolderInput, KNOWLEDGE_ACCESS_NONE,
    KNOWLEDGE_ACCESS_READ_ONLY, KNOWLEDGE_ACCESS_READ_WRITE, KnowledgeFolderBindingRecord,
    KnowledgeFolderRecord, RecordKnowledgeFolderWriteEventInput, UpdateKnowledgeFolderInput,
    UpsertKnowledgeFolderBindingInput, is_valid_binding_access, is_valid_default_access,
    is_valid_knowledge_folder_id,
};
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::{DbError, DeskDb};
use af_protocol::policy::{
    fold_path_case, is_protected_write_target, path_equals_or_under_folded,
    resolve_path_for_policy_strict,
};
use af_redact::{is_bidi_or_invisible_control, redact_sensitive_text_untruncated};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::artifact_security::{
    PinnedDir, create_new_child_file_0600, ensure_child_dir_0700, file_dev_ino, is_eloop_error,
    is_forbidden_secret_filename, is_nlink_single, is_single_safe_component,
    open_child_dir_nofollow, open_child_file_readonly_nofollow, open_pinned_dir,
    rename_child_replace_nofollow, stat_child_nofollow, unlink_child_temp, visit_dir_names_pinned,
};
use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{
    SCOPE_MOBILE_READONLY, is_owner_approval_actor, parse_query_map, run_db,
};
use crate::mobile_project_scope::bot_in_scope;
use crate::policy_shadow::LoginGuard;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const MAX_NOTE_BYTES: u64 = 512 * 1024;
pub const MAX_LIST_ENTRIES: usize = 500;
pub const DEFAULT_LIST_ENTRIES: usize = 100;
pub const MAX_WALK_DEPTH: usize = 12;
pub const MAX_WALK_VISITED: usize = 5_000;
pub const MAX_SEARCH_FILES: usize = 250;
pub const MAX_SNIPPET_CHARS: usize = 240;

const ALLOWED_NOTE_EXTENSIONS: &[&str] = &["md", "markdown", "txt"];
const FORBIDDEN_DIR_SEGMENTS: &[&str] = &[
    ".obsidian",
    ".git",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".agent-flow",
    "agent-flow",
    "vault",
];
const FORBIDDEN_EXACT_ROOT_DIRS: &[&str] = &[
    "/",
    "/applications",
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/home",
    "/library",
    "/opt",
    "/private",
    "/private/etc",
    "/private/tmp",
    "/private/var",
    "/proc",
    "/root",
    "/sbin",
    "/sys",
    "/system",
    "/tmp",
    "/users",
    "/usr",
    "/var",
    "/volumes",
];
const FORBIDDEN_SYSTEM_PREFIXES: &[&str] = &[
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/private/etc",
    "/proc",
    "/root",
    "/sbin",
    "/sys",
    "/system",
    "/usr",
];
const FORBIDDEN_HOME_SUBDIRS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".config",
    ".local/share/keyrings",
    "library",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl FolderError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, message)
    }

    fn into_response(self, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
        json_error_opts(
            self.status,
            self.code,
            &self.message,
            ctx.csp_host,
            ctx.skip_csp,
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateFolderBody {
    label: String,
    root_path: String,
    #[serde(default)]
    default_access: Option<String>,
    #[serde(default)]
    confirmed_by_owner: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateFolderBody {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    default_access: Option<String>,
    #[serde(default)]
    confirmed_by_owner: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpsertBindingBody {
    access: String,
    #[serde(default)]
    allowed_subpaths: Vec<String>,
    #[serde(default)]
    confirmed_by_owner: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriteNoteBody {
    path: String,
    content: String,
    #[serde(default)]
    mode: Option<String>,
}

fn is_mobile_actor(actor: &str) -> bool {
    actor.starts_with("mobile:")
}

fn is_suspicious_unicode_segment(segment: &str) -> bool {
    segment.chars().any(|ch| {
        is_bidi_or_invisible_control(ch)
            || ch.is_control()
            || matches!(
                ch,
                '\u{ff0e}' | '\u{3002}' | '\u{2024}' | '\u{fe52}' | '\u{ff0f}' | '\u{ff3c}'
            )
            || ('\u{ff01}'..='\u{ff5e}').contains(&ch)
    })
}

pub fn is_forbidden_knowledge_filename(name: &str) -> bool {
    if is_suspicious_unicode_segment(name) || is_forbidden_secret_filename(name) {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || lower.starts_with(".env.")
        || lower.starts_with(".env")
        || lower.ends_with(".env")
        || lower.starts_with("credentials")
        || lower.starts_with("secrets")
        || lower.starts_with("secret.")
        || lower == "secret"
        || lower.starts_with("id_")
        || lower.ends_with(".key")
        || lower.ends_with(".pem")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || lower.ends_with(".crt")
        || lower.ends_with(".cer")
        || lower.ends_with(".keystore")
        || lower.ends_with(".jks")
        || lower.ends_with(".ppk")
        || lower.ends_with(".p8")
        || lower.ends_with(".mobileprovision")
        || lower.ends_with(".provisionprofile")
        || lower == "token"
        || lower.starts_with("token.")
        || lower.ends_with(".token")
}

fn is_forbidden_dir_segment(segment: &str) -> bool {
    if is_suspicious_unicode_segment(segment) {
        return true;
    }
    let lower = segment.to_ascii_lowercase();
    FORBIDDEN_DIR_SEGMENTS.contains(&lower.as_str()) || is_forbidden_knowledge_filename(segment)
}

fn has_allowed_note_extension(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            ALLOWED_NOTE_EXTENSIONS.contains(&lower.as_str())
        })
}

pub fn normalize_relative_subpath(raw: &str) -> Result<String, FolderError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
    {
        return Err(FolderError::forbidden(
            "invalid_knowledge_subpath",
            "Subpath must be a safe relative path without leading slash or backslashes.",
        ));
    }
    if is_suspicious_unicode_segment(trimmed) {
        return Err(FolderError::forbidden(
            "forbidden_knowledge_path",
            "Subpath contains forbidden control or obfuscated Unicode characters.",
        ));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || !is_single_safe_component(seg) {
            return Err(FolderError::forbidden(
                "path_traversal_forbidden",
                "Path traversal is forbidden in knowledge folder subpaths.",
            ));
        }
        if is_forbidden_dir_segment(seg) {
            return Err(FolderError::forbidden(
                "forbidden_knowledge_path",
                "Subpath references a protected directory or secret name.",
            ));
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err(FolderError::bad_request(
            "invalid_knowledge_subpath",
            "Subpath must contain at least one path segment.",
        ));
    }
    Ok(parts.join("/"))
}

pub fn normalize_relative_note_path(raw: &str) -> Result<Vec<String>, FolderError> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(FolderError::forbidden(
            "invalid_knowledge_note_path",
            "Note path must be a relative path inside the knowledge folder.",
        ));
    }
    if is_suspicious_unicode_segment(raw) {
        return Err(FolderError::forbidden(
            "forbidden_knowledge_path",
            "Note path contains forbidden control or obfuscated Unicode characters.",
        ));
    }
    let mut segments = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() {
            return Err(FolderError::forbidden(
                "invalid_knowledge_note_path",
                "Note path must not contain empty segments or trailing slashes.",
            ));
        }
        if seg == "." || seg == ".." || !is_single_safe_component(seg) {
            return Err(FolderError::forbidden(
                "path_traversal_forbidden",
                "Path traversal is forbidden in knowledge folder note paths.",
            ));
        }
        segments.push(seg.to_string());
    }
    if segments.is_empty() {
        return Err(FolderError::bad_request(
            "invalid_knowledge_note_path",
            "Note path is required.",
        ));
    }
    for dir_seg in &segments[..segments.len() - 1] {
        if is_forbidden_dir_segment(dir_seg) {
            return Err(FolderError::forbidden(
                "forbidden_knowledge_path",
                "Access to protected directories inside knowledge folders is forbidden.",
            ));
        }
    }
    let file_name = &segments[segments.len() - 1];
    if is_forbidden_knowledge_filename(file_name) {
        return Err(FolderError::forbidden(
            "forbidden_knowledge_file",
            "Access to secret, credential, or key files is forbidden.",
        ));
    }
    if !has_allowed_note_extension(file_name) {
        return Err(FolderError::forbidden(
            "unsupported_note_extension",
            "Only .md, .markdown, and .txt notes are allowed in shared knowledge folders.",
        ));
    }
    Ok(segments)
}

pub fn is_path_within_allowed_subpaths(rel_path: &str, allowed_subpaths: &[String]) -> bool {
    if allowed_subpaths.is_empty() {
        return true;
    }
    allowed_subpaths
        .iter()
        .any(|prefix| rel_path == prefix || rel_path.starts_with(&format!("{prefix}/")))
}

fn path_overlaps(candidate: &Path, protected: &Path) -> bool {
    let cand = fold_path_case(&candidate.to_string_lossy());
    let prot = fold_path_case(&protected.to_string_lossy());
    path_equals_or_under_folded(&cand, &prot) || path_equals_or_under_folded(&prot, &cand)
}

fn path_equals_folded(a: &Path, b: &Path) -> bool {
    fold_path_case(&a.to_string_lossy()) == fold_path_case(&b.to_string_lossy())
}

fn is_forbidden_root_path(canon: &Path, data_dir: &Path, home: Option<&str>) -> bool {
    let canon_folded = fold_path_case(&canon.to_string_lossy());
    let trimmed_root = canon_folded.trim_end_matches('/');
    let normalized_root = if trimmed_root.is_empty() {
        "/"
    } else {
        trimmed_root
    };
    if FORBIDDEN_EXACT_ROOT_DIRS.contains(&normalized_root) {
        return true;
    }
    if FORBIDDEN_SYSTEM_PREFIXES
        .iter()
        .any(|prefix| path_equals_or_under_folded(normalized_root, prefix))
    {
        return true;
    }

    for comp in canon.components() {
        if let Component::Normal(seg) = comp {
            let lower = seg.to_string_lossy().to_ascii_lowercase();
            if matches!(lower.as_str(), ".ssh" | ".aws" | ".gnupg" | "vault") {
                return true;
            }
        }
    }

    if let Some(resolved_data) = resolve_path_for_policy_strict(data_dir)
        && path_overlaps(canon, &resolved_data)
    {
        return true;
    }
    for env_key in [
        crate::config::AFDESK_HOME_ENV_VAR,
        crate::config::CODEDEN_HOME_ENV_VAR,
    ] {
        if let Ok(raw) = std::env::var(env_key) {
            let trimmed = raw.trim();
            if !trimmed.is_empty()
                && let Some(resolved_env) = resolve_path_for_policy_strict(Path::new(trimmed))
                && path_overlaps(canon, &resolved_env)
            {
                return true;
            }
        }
    }

    if let Some(home_raw) = home.map(str::trim).filter(|s| !s.is_empty())
        && let Some(resolved_home) = resolve_path_for_policy_strict(Path::new(home_raw))
    {
        if path_equals_folded(canon, &resolved_home) {
            return true;
        }
        for sub in FORBIDDEN_HOME_SUBDIRS {
            let protected = resolved_home.join(sub);
            if path_equals_or_under_folded(
                normalized_root,
                &fold_path_case(&protected.to_string_lossy()),
            ) {
                return true;
            }
        }
    }

    let guard = LoginGuard::for_home(data_dir, home);
    if guard.blocks_by_name(canon) {
        return true;
    }
    let protected_dirs = guard.into_dirs();
    if is_protected_write_target(&canon.to_string_lossy(), &protected_dirs) {
        return true;
    }
    for dir in &protected_dirs {
        let prot_path = Path::new(dir);
        if path_overlaps(canon, prot_path) {
            return true;
        }
    }
    false
}

pub fn validate_host_knowledge_root(
    raw_path: &str,
    data_dir: &Path,
    home: Option<&str>,
) -> Result<String, FolderError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(FolderError::bad_request(
            "invalid_knowledge_folder_path",
            "Knowledge folder rootPath must be a non-empty valid directory path.",
        ));
    }
    let candidate = Path::new(trimmed);
    if !candidate.is_absolute() {
        return Err(FolderError::bad_request(
            "invalid_knowledge_folder_path",
            "Knowledge folder rootPath must be an absolute directory path.",
        ));
    }
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(FolderError::forbidden(
            "path_traversal_forbidden",
            "Knowledge folder rootPath must not contain '..' segments.",
        ));
    }
    let lmeta = fs::symlink_metadata(candidate).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            FolderError::bad_request(
                "knowledge_folder_missing",
                "Knowledge folder path does not exist on the host.",
            )
        } else {
            FolderError::bad_request(
                "invalid_knowledge_folder_path",
                "Knowledge folder path could not be inspected.",
            )
        }
    })?;
    if lmeta.file_type().is_symlink() {
        return Err(FolderError::forbidden(
            "symlink_rejected",
            "Symlinks cannot be registered as shared knowledge folders.",
        ));
    }
    if !lmeta.file_type().is_dir() {
        return Err(FolderError::bad_request(
            "not_a_directory",
            "Knowledge folder path must be a directory.",
        ));
    }
    let pinned = open_pinned_dir(candidate).map_err(|err| {
        if is_eloop_error(&err) {
            FolderError::forbidden(
                "symlink_rejected",
                "Symlinks cannot be registered as shared knowledge folders.",
            )
        } else {
            FolderError::bad_request(
                "invalid_knowledge_folder_path",
                "Knowledge folder directory could not be opened safely.",
            )
        }
    })?;
    let canon = pinned.path().to_path_buf();
    if is_forbidden_root_path(&canon, data_dir, home) {
        return Err(FolderError::forbidden(
            "protected_knowledge_folder",
            "This host directory is protected and cannot be registered as a shared knowledge folder.",
        ));
    }
    let canon_str = canon.to_str().ok_or_else(|| {
        FolderError::bad_request(
            "invalid_knowledge_folder_path",
            "Knowledge folder path must be valid UTF-8.",
        )
    })?;
    Ok(canon_str.to_string())
}

fn open_validated_root(
    root_path: &str,
    data_dir: &Path,
    home: Option<&str>,
) -> Result<PinnedDir, FolderError> {
    let checked = validate_host_knowledge_root(root_path, data_dir, home)?;
    open_pinned_dir(Path::new(&checked)).map_err(|err| {
        if is_eloop_error(&err) {
            FolderError::forbidden("symlink_rejected", "Knowledge folder symlink was rejected.")
        } else {
            FolderError::bad_request(
                "invalid_knowledge_folder_path",
                "Knowledge folder could not be opened safely.",
            )
        }
    })
}

fn binding_to_json(binding: &KnowledgeFolderBindingRecord) -> Value {
    json!({
        "folderId": binding.folder_id,
        "botId": binding.bot_id,
        "access": binding.access,
        "allowedSubpaths": binding.allowed_subpaths,
        "ownerConfirmed": binding.owner_confirmed,
        "updatedAt": binding.updated_at,
    })
}

fn folder_to_json(
    folder: &KnowledgeFolderRecord,
    include_root_path: bool,
    visible_bindings: Vec<Value>,
) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("folderId".to_string(), json!(folder.folder_id));
    obj.insert("label".to_string(), json!(folder.label));
    if include_root_path {
        obj.insert("rootPath".to_string(), json!(folder.root_path));
    }
    obj.insert("defaultAccess".to_string(), json!(folder.default_access));
    obj.insert("ownerConfirmed".to_string(), json!(folder.owner_confirmed));
    obj.insert("createdAt".to_string(), json!(folder.created_at));
    obj.insert("updatedAt".to_string(), json!(folder.updated_at));
    obj.insert("bindings".to_string(), Value::Array(visible_bindings));
    Value::Object(obj)
}

fn bot_folder_view_to_json(view: &BotKnowledgeFolderView, include_root_path: bool) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("folderId".to_string(), json!(view.folder_id));
    obj.insert("label".to_string(), json!(view.label));
    if include_root_path {
        obj.insert("rootPath".to_string(), json!(view.root_path));
    }
    obj.insert("defaultAccess".to_string(), json!(view.default_access));
    obj.insert("access".to_string(), json!(view.effective_access));
    obj.insert("explicitlyBound".to_string(), json!(view.explicitly_bound));
    obj.insert("allowedSubpaths".to_string(), json!(view.allowed_subpaths));
    obj.insert("ownerConfirmed".to_string(), json!(view.owner_confirmed));
    obj.insert("updatedAt".to_string(), json!(view.updated_at));
    Value::Object(obj)
}

fn filter_bindings_for_scope(
    db: &DeskDb,
    scope: &crate::approved_recall::RecallProjectScope,
    bindings: &[KnowledgeFolderBindingRecord],
) -> Result<Vec<Value>, DbError> {
    if !scope.is_restricted() {
        return Ok(bindings.iter().map(binding_to_json).collect());
    }
    let aliases = Registry::aliases(db)?;
    let mut kept = Vec::new();
    for binding in bindings {
        if bot_in_scope(db, &aliases, scope, &binding.bot_id)? {
            kept.push(binding_to_json(binding));
        }
    }
    Ok(kept)
}

fn read_regular_single_link_file_utf8(
    parent: &PinnedDir,
    file_name: &str,
) -> Result<String, FolderError> {
    let st = stat_child_nofollow(parent, file_name).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            FolderError::not_found("knowledge_note_not_found", "Knowledge note not found.")
        } else if is_eloop_error(&err) {
            FolderError::forbidden("symlink_rejected", "Symlinks are forbidden.")
        } else {
            FolderError::bad_request("invalid_knowledge_note_path", "Unable to inspect note.")
        }
    })?;
    if st.is_symlink {
        return Err(FolderError::forbidden(
            "symlink_rejected",
            "Symlinks are forbidden in knowledge folders.",
        ));
    }
    if !st.is_file {
        return Err(FolderError::bad_request(
            "not_a_file",
            "Knowledge note target must be a regular file.",
        ));
    }
    if st.nlink > 1 {
        return Err(FolderError::forbidden(
            "hardlink_rejected",
            "Hardlinked files are forbidden in knowledge folders.",
        ));
    }
    if st.len > MAX_NOTE_BYTES {
        return Err(FolderError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "note_too_large",
            format!("Knowledge note exceeds {MAX_NOTE_BYTES} bytes."),
        ));
    }
    let file = open_child_file_readonly_nofollow(parent, file_name).map_err(|err| {
        if is_eloop_error(&err) {
            FolderError::forbidden(
                "symlink_rejected",
                "Symlinks are forbidden in knowledge folders.",
            )
        } else if err.kind() == ErrorKind::NotFound {
            FolderError::not_found("knowledge_note_not_found", "Knowledge note not found.")
        } else {
            FolderError::bad_request("invalid_knowledge_note_path", "Unable to open note.")
        }
    })?;
    let meta = file.metadata().map_err(|_| {
        FolderError::bad_request("invalid_knowledge_note_path", "Unable to stat note.")
    })?;
    if !meta.file_type().is_file() || !is_nlink_single(&meta) {
        return Err(FolderError::forbidden(
            "hardlink_rejected",
            "Knowledge note must be a regular single-link file.",
        ));
    }
    if file_dev_ino(&meta) != (st.dev, st.ino) {
        return Err(FolderError::forbidden(
            "file_changed_while_opening",
            "Knowledge note changed while opening.",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_NOTE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FolderError::bad_request("note_read_failed", "Unable to read note."))?;
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(FolderError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "note_too_large",
            format!("Knowledge note exceeds {MAX_NOTE_BYTES} bytes."),
        ));
    }
    if bytes.contains(&0) {
        return Err(FolderError::bad_request(
            "invalid_note_encoding",
            "Knowledge note must not contain NUL bytes.",
        ));
    }
    String::from_utf8(bytes).map_err(|_| {
        FolderError::bad_request(
            "invalid_note_encoding",
            "Knowledge note must be valid UTF-8 text.",
        )
    })
}

fn read_note_at(
    root: &PinnedDir,
    segments: &[String],
) -> Result<(String, bool, usize, String), FolderError> {
    let mut cur_storage: Option<PinnedDir> = None;
    for dir_seg in &segments[..segments.len() - 1] {
        let parent = cur_storage.as_ref().unwrap_or(root);
        let next = open_child_dir_nofollow(parent, dir_seg).map_err(|err| {
            if is_eloop_error(&err) {
                FolderError::forbidden(
                    "symlink_rejected",
                    "Symlinks are forbidden in knowledge folder paths.",
                )
            } else if err.kind() == ErrorKind::NotFound {
                FolderError::not_found("knowledge_note_not_found", "Knowledge note not found.")
            } else {
                FolderError::bad_request(
                    "invalid_knowledge_note_path",
                    "Unable to traverse knowledge folder directory.",
                )
            }
        })?;
        cur_storage = Some(next);
    }
    let parent = cur_storage.as_ref().unwrap_or(root);
    let file_name = &segments[segments.len() - 1];
    let raw_content = read_regular_single_link_file_utf8(parent, file_name)?;
    let byte_len = raw_content.len();
    let sha256 = sha256_lower_hex(raw_content.as_bytes());
    let redacted_content = redact_sensitive_text_untruncated(&raw_content);
    let redacted = redacted_content != raw_content;
    Ok((redacted_content, redacted, byte_len, sha256))
}

fn build_search_snippet(text: &str, needle_lower: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let match_idx = lower.find(needle_lower)?;
    let prefix_chars = text[..match_idx].chars().count();
    let start_char = prefix_chars.saturating_sub(60);
    let snippet: String = text
        .chars()
        .skip(start_char)
        .take(MAX_SNIPPET_CHARS)
        .collect();
    Some(snippet.replace(['\r', '\n'], " "))
}

fn list_notes_in_root(
    root: &PinnedDir,
    allowed_subpaths: &[String],
    prefix: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> Result<(Vec<Value>, bool), FolderError> {
    let normalized_prefix = prefix
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_relative_subpath)
        .transpose()?;
    let needle = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let mut stack: Vec<(PinnedDir, String, usize)> = Vec::new();
    let mut results = Vec::new();
    let mut truncated = false;
    let mut visited = 0usize;
    let mut searched_files = 0usize;
    let mut seen_dirs: BTreeSet<String> = BTreeSet::new();

    if !root.matches_live_path() {
        return Err(FolderError::forbidden(
            "knowledge_folder_changed",
            "Knowledge folder changed on disk; read refused.",
        ));
    }
    let start_dir = match open_pinned_dir(root.path()) {
        Ok(dir) => dir,
        Err(_) => {
            return Err(FolderError::forbidden(
                "knowledge_folder_unavailable",
                "Knowledge folder is unavailable or changed unexpectedly.",
            ));
        }
    };
    stack.push((start_dir, String::new(), 0));

    while let Some((dir, rel_dir, depth)) = stack.pop() {
        if visited >= MAX_WALK_VISITED || results.len() >= limit {
            truncated = true;
            break;
        }
        let mut names = Vec::new();
        let _ = visit_dir_names_pinned(&dir, |maybe_name| {
            let Some(name) = maybe_name else {
                return Ok(true);
            };
            names.push(name.to_string());
            Ok(names.len() < MAX_WALK_VISITED)
        });
        names.sort();
        for name in names {
            if visited >= MAX_WALK_VISITED || results.len() >= limit {
                truncated = true;
                break;
            }
            visited += 1;
            if is_suspicious_unicode_segment(&name) || !is_single_safe_component(&name) {
                continue;
            }
            let rel_path = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            let Ok(st) = stat_child_nofollow(&dir, &name) else {
                continue;
            };
            if st.is_symlink {
                continue;
            }
            if st.is_dir {
                if depth >= MAX_WALK_DEPTH || is_forbidden_dir_segment(&name) {
                    continue;
                }
                if !allowed_subpaths.is_empty() {
                    let could_contain_allowed = allowed_subpaths.iter().any(|allowed| {
                        allowed == &rel_path
                            || rel_path.starts_with(&format!("{allowed}/"))
                            || allowed.starts_with(&format!("{rel_path}/"))
                    });
                    if !could_contain_allowed {
                        continue;
                    }
                }
                if let Some(ref pfx) = normalized_prefix {
                    let could_match_prefix = pfx == &rel_path
                        || rel_path.starts_with(&format!("{pfx}/"))
                        || pfx.starts_with(&format!("{rel_path}/"));
                    if !could_match_prefix {
                        continue;
                    }
                }
                if seen_dirs.insert(rel_path.clone())
                    && let Ok(child_dir) = open_child_dir_nofollow(&dir, &name)
                {
                    stack.push((child_dir, rel_path, depth + 1));
                }
                continue;
            }
            if !st.is_file || st.nlink > 1 || st.len > MAX_NOTE_BYTES {
                continue;
            }
            if is_forbidden_knowledge_filename(&name) || !has_allowed_note_extension(&name) {
                continue;
            }
            if !is_path_within_allowed_subpaths(&rel_path, allowed_subpaths) {
                continue;
            }
            if let Some(ref pfx) = normalized_prefix
                && rel_path != *pfx
                && !rel_path.starts_with(&format!("{pfx}/"))
            {
                continue;
            }
            let snippet = if let Some(ref q) = needle {
                let path_matches = rel_path.to_lowercase().contains(q);
                if path_matches {
                    None
                } else {
                    if searched_files >= MAX_SEARCH_FILES {
                        truncated = true;
                        continue;
                    }
                    searched_files += 1;
                    let Ok(raw) = read_regular_single_link_file_utf8(&dir, &name) else {
                        continue;
                    };
                    let redacted = redact_sensitive_text_untruncated(&raw);
                    let Some(snip) = build_search_snippet(&redacted, q) else {
                        continue;
                    };
                    Some(snip)
                }
            } else {
                None
            };
            results.push(json!({
                "path": rel_path,
                "name": name,
                "byteLen": st.len,
                "snippet": snippet,
            }));
        }
    }
    results.sort_by(|a, b| {
        a.get("path")
            .and_then(Value::as_str)
            .cmp(&b.get("path").and_then(Value::as_str))
    });
    Ok((results, truncated))
}

#[cfg(unix)]
fn write_note_atomic_pinned(
    root: &PinnedDir,
    segments: &[String],
    content: &str,
    append: bool,
) -> Result<(usize, String), FolderError> {
    if !root.matches_live_path() {
        return Err(FolderError::forbidden(
            "knowledge_folder_changed",
            "Knowledge folder changed on disk; write refused.",
        ));
    }
    let mut cur_storage: Option<PinnedDir> = None;
    for dir_seg in &segments[..segments.len() - 1] {
        let parent = cur_storage.as_ref().unwrap_or(root);
        let next = ensure_child_dir_0700(parent, dir_seg).map_err(|err| {
            if is_eloop_error(&err) {
                FolderError::forbidden(
                    "symlink_rejected",
                    "Symlinks are forbidden in knowledge folder paths.",
                )
            } else {
                FolderError::bad_request(
                    "knowledge_write_failed",
                    "Unable to prepare target directory in knowledge folder.",
                )
            }
        })?;
        cur_storage = Some(next);
    }
    let parent = cur_storage.as_ref().unwrap_or(root);
    let file_name = &segments[segments.len() - 1];

    let existing_for_append = match stat_child_nofollow(parent, file_name) {
        Ok(st) => {
            if st.is_symlink {
                return Err(FolderError::forbidden(
                    "symlink_rejected",
                    "Cannot write over a symlink.",
                ));
            }
            if !st.is_file {
                return Err(FolderError::bad_request(
                    "not_a_file",
                    "Knowledge note target must be a regular file.",
                ));
            }
            if st.nlink > 1 {
                return Err(FolderError::forbidden(
                    "hardlink_rejected",
                    "Cannot write over a hardlinked file.",
                ));
            }
            if append {
                Some(read_regular_single_link_file_utf8(parent, file_name)?)
            } else {
                None
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) if is_eloop_error(&err) => {
            return Err(FolderError::forbidden(
                "symlink_rejected",
                "Cannot write over a symlink.",
            ));
        }
        Err(_) => {
            return Err(FolderError::bad_request(
                "knowledge_write_failed",
                "Unable to inspect target note.",
            ));
        }
    };

    let final_bytes = match existing_for_append {
        Some(mut prev) => {
            if (prev.len() as u64).saturating_add(content.len() as u64) > MAX_NOTE_BYTES {
                return Err(FolderError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "note_too_large",
                    format!("Appended knowledge note would exceed {MAX_NOTE_BYTES} bytes."),
                ));
            }
            prev.push_str(content);
            prev.into_bytes()
        }
        None => content.as_bytes().to_vec(),
    };
    if final_bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(FolderError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "note_too_large",
            format!("Knowledge note exceeds {MAX_NOTE_BYTES} bytes."),
        ));
    }

    let tmp_name = format!(".af-kf-tmp-{}", Uuid::new_v4().simple());
    let mut tmp_file = create_new_child_file_0600(parent, &tmp_name).map_err(|_| {
        FolderError::bad_request(
            "knowledge_write_failed",
            "Unable to create temporary file in knowledge folder.",
        )
    })?;
    let write_res = tmp_file
        .write_all(&final_bytes)
        .and_then(|()| tmp_file.sync_all());
    drop(tmp_file);
    if write_res.is_err() {
        let _ = unlink_child_temp(parent, &tmp_name);
        return Err(FolderError::bad_request(
            "knowledge_write_failed",
            "Unable to write temporary note file.",
        ));
    }
    if let Err(err) = rename_child_replace_nofollow(parent, &tmp_name, file_name) {
        let _ = unlink_child_temp(parent, &tmp_name);
        if is_eloop_error(&err) || err.kind() == ErrorKind::PermissionDenied {
            return Err(FolderError::forbidden(
                "symlink_rejected",
                "Refused to replace a symlink or hardlinked target.",
            ));
        }
        return Err(FolderError::bad_request(
            "knowledge_write_failed",
            "Unable to commit knowledge note atomically.",
        ));
    }
    let sha256 = sha256_lower_hex(&final_bytes);
    Ok((final_bytes.len(), sha256))
}

#[cfg(not(unix))]
fn write_note_atomic_pinned(
    _root: &PinnedDir,
    _segments: &[String],
    _content: &str,
    _append: bool,
) -> Result<(usize, String), FolderError> {
    Err(FolderError::new(
        StatusCode::NOT_IMPLEMENTED,
        "unsupported_platform",
        "Atomic knowledge folder writes require Unix openat/O_NOFOLLOW support.",
    ))
}

fn require_owner_actor(actor: &str) -> Result<(), FolderError> {
    if is_owner_approval_actor(actor) {
        Ok(())
    } else {
        Err(FolderError::forbidden(
            "owner_required",
            "Only the desktop owner can manage shared knowledge folders or bindings.",
        ))
    }
}

fn query_or_body_owner_confirmed(
    ctx: &Batch3Context<'_>,
    q: &std::collections::BTreeMap<String, String>,
) -> bool {
    if q.get("confirmedByOwner")
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    {
        return true;
    }
    if ctx.body.is_empty() {
        return false;
    }
    serde_json::from_slice::<Value>(ctx.body)
        .ok()
        .and_then(|v| v.get("confirmedByOwner").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn env_home() -> Option<String> {
    std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub async fn handle_registry_route(
    method: &Method,
    sub: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if sub != "/knowledge-folders" && !sub.starts_with("/knowledge-folders/") {
        return None;
    }
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);
    let include_root_path = !is_mobile_actor(ctx.actor);
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let home = env_home();
    let data_dir = ctx.db.data_dir().unwrap_or(ctx.data_dir).to_path_buf();

    if sub == "/knowledge-folders" {
        match *method {
            Method::GET => {
                let res = run_db(ctx.db, move |db| {
                    let folders = db.list_knowledge_folders()?;
                    let mut items = Vec::with_capacity(folders.len());
                    for folder in &folders {
                        let visible_bindings =
                            filter_bindings_for_scope(db, &scope, &folder.bindings)?;
                        items.push(folder_to_json(folder, include_root_path, visible_bindings));
                    }
                    Ok(items)
                })
                .await;
                return Some(match res {
                    Ok(folders) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "folders": folders }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            Method::POST => {
                if let Err(err) = require_owner_actor(ctx.actor) {
                    return Some(err.into_response(ctx));
                }
                let raw = match ctx.parse_json() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let parsed: CreateFolderBody = match serde_json::from_value(raw) {
                    Ok(body) => body,
                    Err(_) => {
                        return Some(
                            FolderError::bad_request(
                                "invalid_knowledge_folder",
                                "Expected JSON body {label, rootPath, defaultAccess?, confirmedByOwner}.",
                            )
                            .into_response(ctx),
                        );
                    }
                };
                if !parsed.confirmed_by_owner {
                    return Some(
                        FolderError::forbidden(
                            "owner_confirmation_required",
                            "Registering a shared knowledge folder requires confirmedByOwner: true.",
                        )
                        .into_response(ctx),
                    );
                }
                let default_access = parsed
                    .default_access
                    .as_deref()
                    .unwrap_or(KNOWLEDGE_ACCESS_NONE)
                    .to_string();
                if !is_valid_default_access(&default_access) {
                    return Some(
                        FolderError::bad_request(
                            "invalid_knowledge_folder_access",
                            "defaultAccess must be 'none' or 'read_only'. Write access must be granted per bot.",
                        )
                        .into_response(ctx),
                    );
                }
                let canon_root = match validate_host_knowledge_root(
                    &parsed.root_path,
                    &data_dir,
                    home.as_deref(),
                ) {
                    Ok(path) => path,
                    Err(err) => return Some(err.into_response(ctx)),
                };
                let actor = ctx.actor.to_string();
                let res = run_db(ctx.db, move |db| {
                    db.create_knowledge_folder(CreateKnowledgeFolderInput {
                        label: &parsed.label,
                        root_path: &canon_root,
                        default_access: &default_access,
                        owner_confirmed: true,
                        actor: &actor,
                    })
                })
                .await;
                return Some(match res {
                    Ok(folder) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        let bindings = folder.bindings.iter().map(binding_to_json).collect();
                        json_response_opts(
                            StatusCode::CREATED,
                            &json!({ "folder": folder_to_json(&folder, true, bindings) }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            _ => {
                return Some(ctx.err(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    "Only GET and POST are supported on /api/bots/knowledge-folders.",
                ));
            }
        }
    }

    let folder_id = sub.strip_prefix("/knowledge-folders/")?;
    if folder_id.is_empty() || folder_id.contains('/') {
        return None;
    }
    if !is_valid_knowledge_folder_id(folder_id) {
        return Some(
            FolderError::bad_request("invalid_knowledge_folder", "Invalid knowledge folder id.")
                .into_response(ctx),
        );
    }

    match *method {
        Method::GET => {
            let fid = folder_id.to_string();
            let res = run_db(ctx.db, move |db| {
                let folder = db.get_knowledge_folder(&fid)?;
                let visible_bindings = filter_bindings_for_scope(db, &scope, &folder.bindings)?;
                Ok(folder_to_json(&folder, include_root_path, visible_bindings))
            })
            .await;
            Some(match res {
                Ok(folder) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "folder": folder }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            })
        }
        Method::PATCH => {
            if let Err(err) = require_owner_actor(ctx.actor) {
                return Some(err.into_response(ctx));
            }
            let raw = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let parsed: UpdateFolderBody = match serde_json::from_value(raw) {
                Ok(body) => body,
                Err(_) => {
                    return Some(
                        FolderError::bad_request(
                            "invalid_knowledge_folder",
                            "Expected JSON body {label?, defaultAccess?, confirmedByOwner}.",
                        )
                        .into_response(ctx),
                    );
                }
            };
            if !parsed.confirmed_by_owner {
                return Some(
                    FolderError::forbidden(
                        "owner_confirmation_required",
                        "Updating a shared knowledge folder requires confirmedByOwner: true.",
                    )
                    .into_response(ctx),
                );
            }
            if let Some(ref access) = parsed.default_access
                && !is_valid_default_access(access)
            {
                return Some(
                    FolderError::bad_request(
                        "invalid_knowledge_folder_access",
                        "defaultAccess must be 'none' or 'read_only'. Write access must be granted per bot.",
                    )
                    .into_response(ctx),
                );
            }
            let fid = folder_id.to_string();
            let actor = ctx.actor.to_string();
            let res = run_db(ctx.db, move |db| {
                db.update_knowledge_folder(UpdateKnowledgeFolderInput {
                    folder_id: &fid,
                    label: parsed.label.as_deref(),
                    default_access: parsed.default_access.as_deref(),
                    owner_confirmed: true,
                    actor: &actor,
                })
            })
            .await;
            Some(match res {
                Ok(folder) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    let bindings = folder.bindings.iter().map(binding_to_json).collect();
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "folder": folder_to_json(&folder, true, bindings) }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        Method::DELETE => {
            if let Err(err) = require_owner_actor(ctx.actor) {
                return Some(err.into_response(ctx));
            }
            if !query_or_body_owner_confirmed(ctx, &q) {
                return Some(
                    FolderError::forbidden(
                        "owner_confirmation_required",
                        "Deleting a shared knowledge folder requires confirmedByOwner: true.",
                    )
                    .into_response(ctx),
                );
            }
            let fid = folder_id.to_string();
            let actor = ctx.actor.to_string();
            let res = run_db(ctx.db, move |db| {
                db.delete_knowledge_folder(&fid, true, &actor)
            })
            .await;
            Some(match res {
                Ok(()) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true, "folderId": folder_id }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        _ => Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Only GET, PATCH, and DELETE are supported on /api/bots/knowledge-folders/:id.",
        )),
    }
}

pub async fn handle_bot_knowledge_folder_route(
    bot_id: String,
    tail: &str,
    method: &Method,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if tail != "knowledge-folders" && !tail.starts_with("knowledge-folders/") {
        return None;
    }
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);
    let include_root_path = !is_mobile_actor(ctx.actor);
    let home = env_home();
    let data_dir = ctx.db.data_dir().unwrap_or(ctx.data_dir).to_path_buf();

    if tail == "knowledge-folders" {
        if *method != Method::GET {
            return Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Only GET is supported on /api/bots/:id/knowledge-folders.",
            ));
        }
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.list_bot_knowledge_folders(&bid)).await;
        return Some(match res {
            Ok(views) => {
                let items: Vec<Value> = views
                    .iter()
                    .map(|v| bot_folder_view_to_json(v, include_root_path))
                    .collect();
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "folders": items }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    let rest = tail.strip_prefix("knowledge-folders/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let folder_id = parts.first().copied().unwrap_or("");
    if !is_valid_knowledge_folder_id(folder_id) {
        return Some(
            FolderError::bad_request("invalid_knowledge_folder", "Invalid knowledge folder id.")
                .into_response(ctx),
        );
    }

    match parts.as_slice() {
        [fid] => match *method {
            Method::GET => {
                let bid = bot_id.clone();
                let fid_s = (*fid).to_string();
                let res = run_db(ctx.db, move |db| {
                    db.resolve_bot_knowledge_folder_access(&bid, &fid_s)
                })
                .await;
                Some(match res {
                    Ok(view) => json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "botId": bot_id,
                            "folder": bot_folder_view_to_json(&view, include_root_path),
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::PUT => {
                if let Err(err) = require_owner_actor(ctx.actor) {
                    return Some(err.into_response(ctx));
                }
                let raw = match ctx.parse_json() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let parsed: UpsertBindingBody = match serde_json::from_value(raw) {
                    Ok(body) => body,
                    Err(_) => {
                        return Some(
                            FolderError::bad_request(
                                "invalid_knowledge_folder_binding",
                                "Expected JSON body {access, allowedSubpaths?, confirmedByOwner}.",
                            )
                            .into_response(ctx),
                        );
                    }
                };
                if !is_valid_binding_access(&parsed.access) {
                    return Some(
                        FolderError::bad_request(
                            "invalid_knowledge_folder_access",
                            "access must be 'none', 'read_only', or 'read_write'.",
                        )
                        .into_response(ctx),
                    );
                }
                if !parsed.confirmed_by_owner {
                    return Some(
                        FolderError::forbidden(
                            "owner_confirmation_required",
                            "Updating a bot knowledge folder binding requires confirmedByOwner: true.",
                        )
                        .into_response(ctx),
                    );
                }
                let mut normalized_subpaths = Vec::with_capacity(parsed.allowed_subpaths.len());
                for raw_sub in &parsed.allowed_subpaths {
                    match normalize_relative_subpath(raw_sub) {
                        Ok(norm) => {
                            if !normalized_subpaths.contains(&norm) {
                                normalized_subpaths.push(norm);
                            }
                        }
                        Err(err) => return Some(err.into_response(ctx)),
                    }
                }
                let bid = bot_id.clone();
                let fid_s = (*fid).to_string();
                let actor = ctx.actor.to_string();
                let res = run_db(ctx.db, move |db| {
                    db.upsert_knowledge_folder_binding(UpsertKnowledgeFolderBindingInput {
                        folder_id: &fid_s,
                        bot_id: &bid,
                        access: &parsed.access,
                        allowed_subpaths: &normalized_subpaths,
                        owner_confirmed: true,
                        actor: &actor,
                    })
                })
                .await;
                Some(match res {
                    Ok(binding) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        json_response_opts(
                            StatusCode::OK,
                            &json!({ "binding": binding_to_json(&binding) }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::DELETE => {
                if let Err(err) = require_owner_actor(ctx.actor) {
                    return Some(err.into_response(ctx));
                }
                if !query_or_body_owner_confirmed(ctx, &q) {
                    return Some(
                        FolderError::forbidden(
                            "owner_confirmation_required",
                            "Removing a bot knowledge folder binding requires confirmedByOwner: true.",
                        )
                        .into_response(ctx),
                    );
                }
                let bid = bot_id.clone();
                let fid_s = (*fid).to_string();
                let actor = ctx.actor.to_string();
                let res = run_db(ctx.db, move |db| {
                    db.delete_knowledge_folder_binding(&fid_s, &bid, true, &actor)
                })
                .await;
                Some(match res {
                    Ok(()) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true, "botId": bot_id, "folderId": fid }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Only GET, PUT, and DELETE are supported on /api/bots/:id/knowledge-folders/:folderId.",
            )),
        },
        [fid, "notes"] => {
            if *method != Method::GET {
                return Some(ctx.err(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    "Only GET is supported on /notes.",
                ));
            }
            let bid = bot_id.clone();
            let fid_s = (*fid).to_string();
            let view = match run_db(ctx.db, move |db| {
                db.resolve_bot_knowledge_folder_access(&bid, &fid_s)
            })
            .await
            {
                Ok(view) => view,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            if view.effective_access == KNOWLEDGE_ACCESS_NONE {
                return Some(
                    FolderError::forbidden(
                        "knowledge_folder_forbidden",
                        "This bot does not have access to this knowledge folder.",
                    )
                    .into_response(ctx),
                );
            }
            let root = match open_validated_root(&view.root_path, &data_dir, home.as_deref()) {
                Ok(root) => root,
                Err(err) => return Some(err.into_response(ctx)),
            };
            let limit = q
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .map(|n| n.clamp(1, MAX_LIST_ENTRIES))
                .unwrap_or(DEFAULT_LIST_ENTRIES);
            let prefix = q.get("prefix").map(String::as_str);
            let search = q.get("q").map(String::as_str);
            let (notes, truncated) = match list_notes_in_root(
                &root,
                &view.allowed_subpaths,
                prefix,
                search,
                limit,
            ) {
                Ok(res) => res,
                Err(err) => return Some(err.into_response(ctx)),
            };
            Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "botId": bot_id,
                    "folderId": fid,
                    "access": view.effective_access,
                    "notes": notes,
                    "truncated": truncated,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        [fid, "note"] => match *method {
            Method::GET => {
                let raw_path = q.get("path").map(String::as_str).unwrap_or("");
                let segments = match normalize_relative_note_path(raw_path) {
                    Ok(segs) => segs,
                    Err(err) => return Some(err.into_response(ctx)),
                };
                let rel_path = segments.join("/");
                let bid = bot_id.clone();
                let fid_s = (*fid).to_string();
                let view = match run_db(ctx.db, move |db| {
                    db.resolve_bot_knowledge_folder_access(&bid, &fid_s)
                })
                .await
                {
                    Ok(view) => view,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if view.effective_access == KNOWLEDGE_ACCESS_NONE {
                    return Some(
                        FolderError::forbidden(
                            "knowledge_folder_forbidden",
                            "This bot does not have access to this knowledge folder.",
                        )
                        .into_response(ctx),
                    );
                }
                if !is_path_within_allowed_subpaths(&rel_path, &view.allowed_subpaths) {
                    return Some(
                        FolderError::forbidden(
                            "knowledge_subpath_forbidden",
                            "Requested note is outside this bot's allowed subpaths.",
                        )
                        .into_response(ctx),
                    );
                }
                let root = match open_validated_root(&view.root_path, &data_dir, home.as_deref()) {
                    Ok(root) => root,
                    Err(err) => return Some(err.into_response(ctx)),
                };
                let (content, redacted, byte_len, sha256) = match read_note_at(&root, &segments) {
                    Ok(data) => data,
                    Err(err) => return Some(err.into_response(ctx)),
                };
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "botId": bot_id,
                        "folderId": fid,
                        "path": rel_path,
                        "content": content,
                        "redacted": redacted,
                        "byteLen": byte_len,
                        "sha256": sha256,
                        "access": view.effective_access,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                if ctx.actor == SCOPE_MOBILE_READONLY {
                    return Some(
                        FolderError::forbidden(
                            "readonly_forbidden",
                            "Read-only mobile sessions cannot write knowledge folder notes.",
                        )
                        .into_response(ctx),
                    );
                }
                let estop_active = match run_db(ctx.db, |db| db.is_estop_active()).await {
                    Ok(active) => active,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if estop_active {
                    return Some(
                        FolderError::forbidden(
                            "estop_active",
                            "Emergency stop is active; knowledge folder writes are blocked.",
                        )
                        .into_response(ctx),
                    );
                }
                let raw = match ctx.parse_json() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let parsed: WriteNoteBody = match serde_json::from_value(raw) {
                    Ok(body) => body,
                    Err(_) => {
                        return Some(
                            FolderError::bad_request(
                                "invalid_knowledge_note_write",
                                "Expected JSON body {path, content, mode?: 'write' | 'append'}.",
                            )
                            .into_response(ctx),
                        );
                    }
                };
                let mode = parsed.mode.as_deref().unwrap_or("write");
                let append = match mode {
                    "write" => false,
                    "append" => true,
                    _ => {
                        return Some(
                            FolderError::bad_request(
                                "invalid_knowledge_note_write",
                                "mode must be 'write' or 'append'.",
                            )
                            .into_response(ctx),
                        );
                    }
                };
                if parsed.content.contains('\0') {
                    return Some(
                        FolderError::bad_request(
                            "invalid_note_encoding",
                            "Note content must not contain NUL bytes.",
                        )
                        .into_response(ctx),
                    );
                }
                let segments = match normalize_relative_note_path(&parsed.path) {
                    Ok(segs) => segs,
                    Err(err) => return Some(err.into_response(ctx)),
                };
                let rel_path = segments.join("/");
                let bid = bot_id.clone();
                let fid_s = (*fid).to_string();
                let view = match run_db(ctx.db, move |db| {
                    db.resolve_bot_knowledge_folder_access(&bid, &fid_s)
                })
                .await
                {
                    Ok(view) => view,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if view.effective_access != KNOWLEDGE_ACCESS_READ_WRITE || !view.owner_confirmed {
                    return Some(
                        FolderError::forbidden(
                            "knowledge_folder_write_forbidden",
                            "This bot does not have owner-confirmed read_write access to this knowledge folder.",
                        )
                        .into_response(ctx),
                    );
                }
                if !is_path_within_allowed_subpaths(&rel_path, &view.allowed_subpaths) {
                    return Some(
                        FolderError::forbidden(
                            "knowledge_subpath_forbidden",
                            "Target note is outside this bot's allowed subpaths.",
                        )
                        .into_response(ctx),
                    );
                }
                let root = match open_validated_root(&view.root_path, &data_dir, home.as_deref()) {
                    Ok(root) => root,
                    Err(err) => return Some(err.into_response(ctx)),
                };
                let (byte_len, sha256) =
                    match write_note_atomic_pinned(&root, &segments, &parsed.content, append) {
                        Ok(res) => res,
                        Err(err) => return Some(err.into_response(ctx)),
                    };
                let ev_fid = (*fid).to_string();
                let ev_bid = bot_id.clone();
                let ev_rel = rel_path.clone();
                let ev_mode = mode.to_string();
                let ev_sha = sha256.clone();
                let ev_actor = ctx.actor.to_string();
                let _ = run_db(ctx.db, move |db| {
                    db.record_knowledge_folder_write_event(RecordKnowledgeFolderWriteEventInput {
                        folder_id: &ev_fid,
                        bot_id: &ev_bid,
                        rel_path: &ev_rel,
                        mode: &ev_mode,
                        byte_len,
                        sha256: &ev_sha,
                        actor: &ev_actor,
                    })
                })
                .await;
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "botId": bot_id,
                        "folderId": fid,
                        "path": rel_path,
                        "mode": mode,
                        "byteLen": byte_len,
                        "sha256": sha256,
                        "access": KNOWLEDGE_ACCESS_READ_WRITE,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Only GET and PUT are supported on /note.",
            )),
        },
        _ => None,
    }
}

pub fn bot_knowledge_access_is_read_only(access: &str) -> bool {
    access == KNOWLEDGE_ACCESS_READ_ONLY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subpath_and_note_path_validation_fail_closed() {
        assert_eq!(
            normalize_relative_subpath("team/notes/").expect("ok"),
            "team/notes"
        );
        assert_eq!(
            normalize_relative_note_path("회의록/주간정리.md").expect("korean note"),
            vec!["회의록", "주간정리.md"]
        );
        assert_eq!(
            normalize_relative_note_path("docs/guide.markdown").expect("markdown ext"),
            vec!["docs", "guide.markdown"]
        );
        assert_eq!(
            normalize_relative_note_path("notes/plain.txt").expect("txt ext"),
            vec!["notes", "plain.txt"]
        );

        for bad_sub in [
            "",
            "/etc",
            "../secret",
            "team/../other",
            "team\\notes",
            ".obsidian/plugins",
            ".git",
            ".ssh",
            ".aws",
            ".gnupg",
            "vault",
            "team/.env",
            "team/．ｅｎｖ",
            "team/a\u{202e}b",
        ] {
            assert!(
                normalize_relative_subpath(bad_sub).is_err(),
                "expected subpath rejection for {bad_sub:?}"
            );
        }

        for bad_note in [
            "",
            "/abs.md",
            "../escape.md",
            "dir/../escape.md",
            "dir\\escape.md",
            "dir/",
            ".obsidian/plugins/p.md",
            ".obsidian/app.json",
            ".git/HEAD",
            ".env",
            ".env.local",
            "notes/.env.md",
            "credentials.md",
            "secrets.txt",
            "id_ed25519.md",
            "server.key",
            "notes/．ｅｎｖ.md",
            "notes/evil\u{202e}md.txt",
            "notes/script.js",
            "notes/run.sh",
        ] {
            assert!(
                normalize_relative_note_path(bad_note).is_err(),
                "expected note path rejection for {bad_note:?}"
            );
        }

        let allowed = vec!["team/notes".to_string()];
        assert!(is_path_within_allowed_subpaths("team/notes/a.md", &allowed));
        assert!(is_path_within_allowed_subpaths(
            "team/notes/sub/b.md",
            &allowed
        ));
        assert!(!is_path_within_allowed_subpaths(
            "team/notes2/c.md",
            &allowed
        ));
        assert!(!is_path_within_allowed_subpaths("other/d.md", &allowed));
        assert!(is_path_within_allowed_subpaths("any/e.md", &[]));
    }

    #[test]
    fn host_root_validation_rejects_protected_dirs_and_symlinks() {
        let base = std::env::temp_dir().join(format!("af-kf-unit-{}", Uuid::new_v4()));
        let data_dir = base.join("data");
        let home_dir = base.join("home");
        let ssh_dir = home_dir.join(".ssh");
        let vault_seg = base.join("vault");
        let good_dir = base.join("obsidian-kb");
        let link_dir = base.join("kb-link");
        let file_path = base.join("not-a-dir.md");
        for dir in [&data_dir, &home_dir, &ssh_dir, &vault_seg, &good_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::write(&file_path, "hello").expect("write");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&good_dir, &link_dir).expect("symlink");

        let home_s = home_dir.to_string_lossy().to_string();
        assert!(validate_host_knowledge_root("/", &data_dir, Some(&home_s)).is_err());
        assert!(validate_host_knowledge_root("/etc", &data_dir, Some(&home_s)).is_err());
        assert!(validate_host_knowledge_root(&home_s, &data_dir, Some(&home_s)).is_err());
        assert!(
            validate_host_knowledge_root(&ssh_dir.to_string_lossy(), &data_dir, Some(&home_s))
                .is_err()
        );
        assert!(
            validate_host_knowledge_root(&data_dir.to_string_lossy(), &data_dir, Some(&home_s))
                .is_err()
        );
        assert!(
            validate_host_knowledge_root(&vault_seg.to_string_lossy(), &data_dir, Some(&home_s))
                .is_err()
        );
        assert!(
            validate_host_knowledge_root(&file_path.to_string_lossy(), &data_dir, Some(&home_s))
                .is_err()
        );
        assert!(
            validate_host_knowledge_root(
                &base.join("missing").to_string_lossy(),
                &data_dir,
                Some(&home_s)
            )
            .is_err()
        );
        #[cfg(unix)]
        assert!(
            validate_host_knowledge_root(&link_dir.to_string_lossy(), &data_dir, Some(&home_s))
                .is_err()
        );
        assert!(
            validate_host_knowledge_root(&good_dir.to_string_lossy(), &data_dir, Some(&home_s))
                .is_ok()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn note_size_limit_rejects_oversized_read_and_write() {
        let base = std::env::temp_dir().join(format!("af-kf-size-{}", Uuid::new_v4()));
        fs::create_dir_all(&base).expect("mkdir");
        let oversize = "x".repeat(MAX_NOTE_BYTES as usize + 1);
        fs::write(base.join("big.md"), &oversize).expect("write big");
        let root = open_pinned_dir(&base).expect("open root");

        let read_err = read_regular_single_link_file_utf8(&root, "big.md").expect_err("too large");
        assert_eq!(read_err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(read_err.code, "note_too_large");

        let write_err =
            write_note_atomic_pinned(&root, &["new_big.md".to_string()], &oversize, false)
                .expect_err("write too large");
        assert_eq!(write_err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(write_err.code, "note_too_large");

        let _ = fs::remove_dir_all(&base);
    }
}
