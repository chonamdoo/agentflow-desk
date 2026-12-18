use std::path::{Component, Path, PathBuf};

use http::StatusCode;
use url::Url;

use super::LspError;
use crate::swarm_scope_core::PROTECTED_ROOT_DIRS;

const EXTRA_PROTECTED_SEGMENTS: &[&str] = &[".ssh", ".gnupg", ".aws", ".kube", ".npmrc", ".netrc"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CanonicalWorktreeRoot(PathBuf);

impl CanonicalWorktreeRoot {
    pub fn parse(raw: &str) -> Result<Self, LspError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_worktree_root",
                "Worktree root path is empty or contains invalid bytes",
            ));
        }
        let candidate = Path::new(trimmed);
        if !candidate.is_absolute() {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_worktree_root",
                "Worktree root path must be absolute",
            ));
        }
        if contains_parent_traversal(candidate) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "path_traversal_blocked",
                "Worktree root path cannot contain parent traversal",
            ));
        }
        if has_protected_segment(candidate) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "protected_path_blocked",
                "Worktree root points into a protected directory",
            ));
        }
        let meta = std::fs::symlink_metadata(candidate).map_err(|_| {
            LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_worktree_root",
                "Worktree root directory does not exist",
            )
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "invalid_worktree_root",
                "Worktree root must be a real directory, not a symlink",
            ));
        }
        let canonical = std::fs::canonicalize(candidate).map_err(|_| {
            LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_worktree_root",
                "Could not canonicalize worktree root",
            )
        })?;
        if canonical.parent().is_none() {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "protected_path_blocked",
                "Filesystem root cannot be used as an LSP worktree root",
            ));
        }
        if has_protected_segment(&canonical) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "protected_path_blocked",
                "Canonical worktree root points into a protected directory",
            ));
        }
        Ok(Self(canonical))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn ensure_present(&self) -> Result<(), LspError> {
        let unchanged = std::fs::canonicalize(&self.0).is_ok_and(|current| current == self.0);
        if unchanged && self.0.is_dir() {
            return Ok(());
        }
        Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_worktree_root",
            "Worktree root directory does not exist",
        ))
    }

    pub fn to_file_uri(&self) -> Result<String, LspError> {
        path_to_file_uri(&self.0)
    }

    pub fn resolve_document(&self, raw_path: &str) -> Result<PathBuf, LspError> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_document_path",
                "Document path is empty or contains invalid bytes",
            ));
        }
        let input = Path::new(trimmed);
        if contains_parent_traversal(input) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "path_traversal_blocked",
                "Document path traversal outside worktree is blocked",
            ));
        }
        let joined = if input.is_absolute() {
            input.to_path_buf()
        } else {
            self.0.join(input)
        };
        let rel = self.extract_relative_without_following_child_symlinks(&joined)?;
        if rel.as_os_str().is_empty() {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_document_path",
                "Document path must point to a file inside the worktree",
            ));
        }
        let mut cursor = self.0.clone();
        for comp in rel.components() {
            match comp {
                Component::Normal(seg) => {
                    if is_protected_segment_os(seg) {
                        return Err(LspError::new(
                            StatusCode::FORBIDDEN,
                            "protected_path_blocked",
                            "Access to protected path is blocked",
                        ));
                    }
                    cursor.push(seg);
                    let meta = std::fs::symlink_metadata(&cursor).map_err(|_| {
                        LspError::new(
                            StatusCode::NOT_FOUND,
                            "document_not_found",
                            "Document path does not exist in worktree",
                        )
                    })?;
                    if meta.file_type().is_symlink() {
                        return Err(LspError::new(
                            StatusCode::FORBIDDEN,
                            "symlink_escape_blocked",
                            "Symlink path inside worktree is blocked",
                        ));
                    }
                }
                Component::CurDir => {}
                _ => {
                    return Err(LspError::new(
                        StatusCode::FORBIDDEN,
                        "path_traversal_blocked",
                        "Invalid path component in document path",
                    ));
                }
            }
        }
        let canonical_doc = std::fs::canonicalize(&cursor).map_err(|_| {
            LspError::new(
                StatusCode::NOT_FOUND,
                "document_not_found",
                "Could not resolve document path",
            )
        })?;
        if !canonical_doc.starts_with(&self.0) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "path_escape_blocked",
                "Resolved document escapes worktree root",
            ));
        }
        let final_meta = std::fs::symlink_metadata(&canonical_doc).map_err(|_| {
            LspError::new(
                StatusCode::NOT_FOUND,
                "document_not_found",
                "Could not inspect resolved document",
            )
        })?;
        if final_meta.file_type().is_symlink() || !final_meta.is_file() {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_document_path",
                "Document path must refer to a regular file",
            ));
        }
        Ok(canonical_doc)
    }

    fn extract_relative_without_following_child_symlinks(
        &self,
        joined: &Path,
    ) -> Result<PathBuf, LspError> {
        if let Ok(rel) = joined.strip_prefix(&self.0) {
            return Ok(rel.to_path_buf());
        }
        let mut prefix = PathBuf::new();
        let components: Vec<Component<'_>> = joined.components().collect();
        for (idx, comp) in components.iter().enumerate() {
            prefix.push(comp.as_os_str());
            if let Ok(canon_prefix) = std::fs::canonicalize(&prefix)
                && canon_prefix == self.0
            {
                let mut rel = PathBuf::new();
                for tail in &components[idx + 1..] {
                    rel.push(tail.as_os_str());
                }
                return Ok(rel);
            }
        }
        Err(LspError::new(
            StatusCode::FORBIDDEN,
            "path_escape_blocked",
            "Document path is outside the worktree root",
        ))
    }

    pub fn normalize_returned_uri(&self, uri: &str) -> Option<String> {
        let path = file_uri_to_path(uri)?;
        let canonical = std::fs::canonicalize(&path).ok()?;
        if !canonical.starts_with(&self.0) {
            return None;
        }
        let rel = canonical.strip_prefix(&self.0).ok()?;
        if rel.as_os_str().is_empty() || has_protected_segment(rel) {
            return None;
        }
        Some(rel.to_string_lossy().replace('\\', "/"))
    }
}

pub fn path_to_file_uri(path: &Path) -> Result<String, LspError> {
    Url::from_file_path(path)
        .map(|u| u.to_string())
        .map_err(|_| {
            LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_document_path",
                "Could not convert path to file URI",
            )
        })
}

pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let parsed = Url::parse(uri).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    parsed.to_file_path().ok()
}

fn contains_parent_traversal(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

fn is_protected_segment_str(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    PROTECTED_ROOT_DIRS.iter().any(|s| *s == lower)
        || EXTRA_PROTECTED_SEGMENTS.iter().any(|s| *s == lower)
        || lower == ".env"
        || lower.starts_with(".env.")
}

fn is_protected_segment_os(seg: &std::ffi::OsStr) -> bool {
    seg.to_str().is_some_and(is_protected_segment_str)
}

pub(crate) fn has_protected_segment(path: &Path) -> bool {
    path.components().any(|comp| match comp {
        Component::Normal(seg) => is_protected_segment_os(seg),
        _ => false,
    })
}

pub(crate) fn has_protected_pattern_segment(pattern: &str) -> bool {
    for raw_seg in pattern.split('/').filter(|s| !s.is_empty()) {
        let lower = raw_seg.to_ascii_lowercase();
        if is_protected_segment_str(&lower) || lower.starts_with(".env") {
            return true;
        }
        if lower != "**" && lower != "*" && (lower.contains('*') || lower.contains('?')) {
            for target in PROTECTED_ROOT_DIRS
                .iter()
                .chain(EXTRA_PROTECTED_SEGMENTS.iter())
                .chain([".env", ".env.local"].iter())
            {
                if crate::swarm_scope_core::glob_matches(&lower, target) {
                    return true;
                }
            }
        }
    }
    false
}
