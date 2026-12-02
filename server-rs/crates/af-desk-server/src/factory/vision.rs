use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use af_desk_db::write::new_uuid;
use http::StatusCode;
use thiserror::Error;

/// Default relative path for a project's Dark Factory vision document.
pub const DEFAULT_VISION_REL_PATH: &str = ".agent-flow/VISION.md";

const MAX_VISION_BYTES: u64 = 2 * 1024 * 1024;

/// Disk-backed vision document payload returned by vision read/write operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisionDocument {
    pub path: String,
    pub exists: bool,
    pub vision: String,
}

/// Errors produced when validating, reading, or writing a project vision document.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VisionError {
    #[error("Invalid vision path: {0}")]
    InvalidPath(String),
    #[error("Refusing symlink in vision path: {0}")]
    SymlinkRejected(String),
    #[error("Vision document exceeds maximum size ({MAX_VISION_BYTES} bytes)")]
    TooLarge,
    #[error("Vision document is not valid UTF-8")]
    InvalidUtf8,
    #[error("Failed to access vision document: {0}")]
    Io(String),
}

impl VisionError {
    /// Maps this error to its HTTP status code and machine-readable error code.
    pub fn http_status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            Self::InvalidPath(_) | Self::TooLarge | Self::InvalidUtf8 => {
                (StatusCode::BAD_REQUEST, "invalid_path")
            }
            Self::SymlinkRejected(_) => (StatusCode::FORBIDDEN, "symlink_rejected"),
            Self::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "io_error"),
        }
    }
}

fn rel_to_unix_string(path: &Path) -> String {
    path.components()
        .filter_map(|comp| match comp {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Validates and normalizes a relative vision path confined inside a project root.
pub fn validate_relative_vision_path(raw: &str) -> Result<PathBuf, VisionError> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() {
        DEFAULT_VISION_REL_PATH
    } else {
        trimmed
    };
    if effective.contains('\0') || effective.starts_with('/') || effective.starts_with('\\') {
        return Err(VisionError::InvalidPath(
            "Vision path must be a relative path inside the project root".to_string(),
        ));
    }
    let mut normalized = PathBuf::new();
    for comp in Path::new(effective).components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.is_empty() || s.contains('\\') {
                    return Err(VisionError::InvalidPath(
                        "Vision path contains an invalid component".to_string(),
                    ));
                }
                normalized.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(VisionError::InvalidPath(
                    "Vision path must not traverse outside the project root".to_string(),
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(VisionError::InvalidPath(
            "Vision path must point to a file".to_string(),
        ));
    }
    Ok(normalized)
}

fn validate_project_root(project_root: &Path) -> Result<PathBuf, VisionError> {
    if project_root.as_os_str().is_empty() {
        return Err(VisionError::InvalidPath(
            "Project root directory is empty".to_string(),
        ));
    }
    let meta = fs::symlink_metadata(project_root).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            VisionError::InvalidPath(format!(
                "Project directory does not exist: {}",
                project_root.display()
            ))
        } else {
            VisionError::Io(err.to_string())
        }
    })?;
    if meta.file_type().is_symlink() {
        return Err(VisionError::SymlinkRejected(
            project_root.display().to_string(),
        ));
    }
    if !meta.is_dir() {
        return Err(VisionError::InvalidPath(format!(
            "Project root is not a directory: {}",
            project_root.display()
        )));
    }
    fs::canonicalize(project_root).map_err(|err| VisionError::Io(err.to_string()))
}

enum InspectedFile {
    Exists(PathBuf),
    Missing,
}

fn inspect_contained_target(
    project_root: &Path,
    canonical_root: &Path,
    rel: &Path,
) -> Result<InspectedFile, VisionError> {
    let parts: Vec<_> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        return Err(VisionError::InvalidPath(
            "Vision path must point to a file".to_string(),
        ));
    }

    let mut cursor = project_root.to_path_buf();
    for (idx, part) in parts.iter().enumerate() {
        let is_last = idx + 1 == parts.len();
        cursor.push(part);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(VisionError::SymlinkRejected(cursor.display().to_string()));
                }
                if is_last {
                    if !meta.is_file() {
                        return Err(VisionError::InvalidPath(format!(
                            "Vision target is not a regular file: {}",
                            cursor.display()
                        )));
                    }
                    let canonical_target = fs::canonicalize(&cursor)
                        .map_err(|err| VisionError::Io(err.to_string()))?;
                    if !canonical_target.starts_with(canonical_root) {
                        return Err(VisionError::InvalidPath(
                            "Vision target escapes project root".to_string(),
                        ));
                    }
                    return Ok(InspectedFile::Exists(cursor));
                }
                if !meta.is_dir() {
                    return Err(VisionError::InvalidPath(format!(
                        "Parent component is not a directory: {}",
                        cursor.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(InspectedFile::Missing);
            }
            Err(err) => return Err(VisionError::Io(err.to_string())),
        }
    }
    Err(VisionError::InvalidPath(
        "Vision path must point to a file".to_string(),
    ))
}

fn find_case_insensitive_root_vision(
    project_root: &Path,
    canonical_root: &Path,
) -> Result<Option<(PathBuf, PathBuf)>, VisionError> {
    let entries = fs::read_dir(project_root).map_err(|err| VisionError::Io(err.to_string()))?;
    let mut matches: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| VisionError::Io(err.to_string()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("vision.md") {
            matches.push(name);
        }
    }
    if matches.is_empty() {
        return Ok(None);
    }
    matches.sort_by(|a, b| {
        let rank = |name: &str| match name {
            "VISION.md" => 0,
            "vision.md" => 1,
            "Vision.md" => 2,
            _ => 3,
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    let chosen_name = matches.remove(0);
    let rel = PathBuf::from(&chosen_name);
    match inspect_contained_target(project_root, canonical_root, &rel)? {
        InspectedFile::Exists(full) => Ok(Some((rel, full))),
        InspectedFile::Missing => Ok(None),
    }
}

fn read_verified_file(path: &Path) -> Result<String, VisionError> {
    let meta = fs::symlink_metadata(path).map_err(|err| VisionError::Io(err.to_string()))?;
    if meta.file_type().is_symlink() {
        return Err(VisionError::SymlinkRejected(path.display().to_string()));
    }
    if !meta.is_file() {
        return Err(VisionError::InvalidPath(format!(
            "Vision target is not a regular file: {}",
            path.display()
        )));
    }
    if meta.len() > MAX_VISION_BYTES {
        return Err(VisionError::TooLarge);
    }
    let bytes = fs::read(path).map_err(|err| VisionError::Io(err.to_string()))?;
    String::from_utf8(bytes).map_err(|_| VisionError::InvalidUtf8)
}

/// Reads the project's vision file using configured path first, then case-insensitive root `VISION.md`.
pub fn read_project_vision(
    project_root: &Path,
    configured_vision_path: &str,
) -> Result<VisionDocument, VisionError> {
    let canonical_root = validate_project_root(project_root)?;
    let configured_rel = validate_relative_vision_path(configured_vision_path)?;

    if let InspectedFile::Exists(full_path) =
        inspect_contained_target(project_root, &canonical_root, &configured_rel)?
    {
        let vision = read_verified_file(&full_path)?;
        return Ok(VisionDocument {
            path: rel_to_unix_string(&configured_rel),
            exists: true,
            vision,
        });
    }

    if let Some((root_rel, full_path)) =
        find_case_insensitive_root_vision(project_root, &canonical_root)?
    {
        let vision = read_verified_file(&full_path)?;
        return Ok(VisionDocument {
            path: rel_to_unix_string(&root_rel),
            exists: true,
            vision,
        });
    }

    Ok(VisionDocument {
        path: rel_to_unix_string(&configured_rel),
        exists: false,
        vision: String::new(),
    })
}

fn ensure_contained_parent_dirs(
    project_root: &Path,
    canonical_root: &Path,
    rel: &Path,
) -> Result<PathBuf, VisionError> {
    let Some(parent_rel) = rel.parent() else {
        return Ok(project_root.to_path_buf());
    };
    let mut cursor = project_root.to_path_buf();
    for comp in parent_rel.components() {
        let Component::Normal(part) = comp else {
            continue;
        };
        cursor.push(part);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(VisionError::SymlinkRejected(cursor.display().to_string()));
                }
                if !meta.is_dir() {
                    return Err(VisionError::InvalidPath(format!(
                        "Parent component is not a directory: {}",
                        cursor.display()
                    )));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir(&cursor).map_err(|e| VisionError::Io(e.to_string()))?;
            }
            Err(err) => return Err(VisionError::Io(err.to_string())),
        }
    }
    let canonical_parent =
        fs::canonicalize(&cursor).map_err(|err| VisionError::Io(err.to_string()))?;
    if !canonical_parent.starts_with(canonical_root) {
        return Err(VisionError::InvalidPath(
            "Vision parent directory escapes project root".to_string(),
        ));
    }
    Ok(cursor)
}

/// Atomically writes the project's vision file, resolving existing configured or root `VISION.md` or creating the configured target safely inside the project root.
pub fn write_project_vision(
    project_root: &Path,
    configured_vision_path: &str,
    content: &str,
) -> Result<VisionDocument, VisionError> {
    if content.len() as u64 > MAX_VISION_BYTES {
        return Err(VisionError::TooLarge);
    }
    let canonical_root = validate_project_root(project_root)?;
    let configured_rel = validate_relative_vision_path(configured_vision_path)?;

    let target_rel = match inspect_contained_target(project_root, &canonical_root, &configured_rel)? {
        InspectedFile::Exists(_) => configured_rel.clone(),
        InspectedFile::Missing => {
            match find_case_insensitive_root_vision(project_root, &canonical_root)? {
                Some((root_rel, _)) => root_rel,
                None => configured_rel.clone(),
            }
        }
    };

    let parent_dir = ensure_contained_parent_dirs(project_root, &canonical_root, &target_rel)?;
    let file_name = target_rel.file_name().ok_or_else(|| {
        VisionError::InvalidPath("Vision path must end with a file name".to_string())
    })?;
    let target_path = parent_dir.join(file_name);

    match fs::symlink_metadata(&target_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(VisionError::SymlinkRejected(
                    target_path.display().to_string(),
                ));
            }
            if !meta.is_file() {
                return Err(VisionError::InvalidPath(format!(
                    "Vision target is not a regular file: {}",
                    target_path.display()
                )));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(VisionError::Io(err.to_string())),
    }

    let tmp_path = parent_dir.join(format!(".vision.tmp-{}", new_uuid()));
    let write_res = (|| -> Result<(), std::io::Error> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(VisionError::Io(err.to_string()));
    }
    if let Err(err) = fs::rename(&tmp_path, &target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(VisionError::Io(err.to_string()));
    }

    Ok(VisionDocument {
        path: rel_to_unix_string(&target_rel),
        exists: true,
        vision: content.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn unique_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("af-vision-unit-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn resolves_configured_path_then_case_insensitive_root_then_creates_configured() {
        let root = unique_dir("order");
        let missing = read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("missing read");
        assert!(!missing.exists);
        assert_eq!(missing.path, DEFAULT_VISION_REL_PATH);
        assert!(missing.vision.is_empty());

        fs::write(root.join("vision.md"), "# Root Vision").expect("write root vision.md");
        let from_root = read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("root fallback");
        assert!(from_root.exists);
        assert_eq!(from_root.path, "vision.md");
        assert_eq!(from_root.vision, "# Root Vision");

        fs::create_dir_all(root.join(".agent-flow")).expect("mkdir .agent-flow");
        fs::write(root.join(".agent-flow/VISION.md"), "# Configured Vision")
            .expect("write configured");
        let from_configured =
            read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("configured wins");
        assert!(from_configured.exists);
        assert_eq!(from_configured.path, ".agent-flow/VISION.md");
        assert_eq!(from_configured.vision, "# Configured Vision");

        let root_fresh = unique_dir("create");
        let written = write_project_vision(&root_fresh, DEFAULT_VISION_REL_PATH, "# Created")
            .expect("write new vision");
        assert!(written.exists);
        assert_eq!(written.path, ".agent-flow/VISION.md");
        assert_eq!(
            fs::read_to_string(root_fresh.join(".agent-flow/VISION.md")).expect("read disk"),
            "# Created"
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root_fresh);
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        for bad in ["../VISION.md", "/etc/passwd", "a/../../outside.md", "foo\0bar"] {
            let err = validate_relative_vision_path(bad).expect_err("must reject");
            assert!(matches!(err, VisionError::InvalidPath(_)), "path={bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_file_and_symlink_parent_directory() {
        use std::os::unix::fs::symlink;

        let root = unique_dir("symlink");
        let outside = unique_dir("outside");
        let secret = outside.join("secret.md");
        fs::write(&secret, "SECRET").expect("write secret");

        symlink(&secret, root.join("VISION.md")).expect("symlink root VISION.md");
        let err = read_project_vision(&root, DEFAULT_VISION_REL_PATH)
            .expect_err("symlinked root vision must fail");
        assert!(matches!(err, VisionError::SymlinkRejected(_)));

        let err_put = write_project_vision(&root, DEFAULT_VISION_REL_PATH, "overwrite")
            .expect_err("writing through symlinked root vision must fail");
        assert!(matches!(err_put, VisionError::SymlinkRejected(_)));
        assert_eq!(fs::read_to_string(&secret).expect("secret intact"), "SECRET");

        fs::remove_file(root.join("VISION.md")).expect("remove symlink");
        symlink(&outside, root.join(".agent-flow")).expect("symlink .agent-flow dir");
        let err_dir = read_project_vision(&root, DEFAULT_VISION_REL_PATH)
            .expect_err("symlinked parent dir must fail");
        assert!(matches!(err_dir, VisionError::SymlinkRejected(_)));

        let err_dir_put = write_project_vision(&root, DEFAULT_VISION_REL_PATH, "escape")
            .expect_err("writing into symlinked parent dir must fail");
        assert!(matches!(err_dir_put, VisionError::SymlinkRejected(_)));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
