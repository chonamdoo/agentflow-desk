use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use af_desk_db::write::new_uuid;
use af_factory_core::checks::GateEvalInput;
use af_factory_core::{
    FactoryLimits, GatePolicy, GateReport, ReviewManifest, VisionProtectedPathError,
    evaluate_gates_with_manifest, merge_protected_paths_into_limits, parse_vision_protected_paths,
};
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
    #[error("Disallowed vision target path: {0}")]
    InvalidVisionPath(String),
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
            Self::InvalidPath(_) => (StatusCode::BAD_REQUEST, "invalid_path"),
            Self::InvalidVisionPath(_) => (StatusCode::BAD_REQUEST, "invalid_vision_path"),
            Self::SymlinkRejected(_) => (StatusCode::FORBIDDEN, "symlink_rejected"),
            Self::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "vision_too_large"),
            Self::InvalidUtf8 => (StatusCode::BAD_REQUEST, "invalid_utf8"),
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

/// Validates an explicit `PUT /vision` target override, permitting only `.agent-flow/VISION.md` or root `VISION.md` (case-insensitive filename).
pub fn validate_allowed_vision_override_path(raw: &str) -> Result<PathBuf, VisionError> {
    let normalized = validate_relative_vision_path(raw)?;
    let parts: Vec<String> = normalized
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let allowed = match parts.as_slice() {
        [file] => file.eq_ignore_ascii_case("vision.md"),
        [dir, file] => dir == ".agent-flow" && file.eq_ignore_ascii_case("vision.md"),
        _ => false,
    };
    if !allowed {
        return Err(VisionError::InvalidVisionPath(format!(
            "Vision target must be '.agent-flow/VISION.md' or root 'VISION.md', got '{}'",
            rel_to_unix_string(&normalized)
        )));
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

fn map_open_error(path: &Path, err: std::io::Error) -> VisionError {
    #[cfg(unix)]
    if err.raw_os_error() == Some(libc::ELOOP) {
        return VisionError::SymlinkRejected(path.display().to_string());
    }
    VisionError::Io(err.to_string())
}

fn open_read_no_follow(path: &Path) -> Result<fs::File, VisionError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path).map_err(|err| map_open_error(path, err))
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
    let file = open_read_no_follow(path)?;
    let fd_meta = file
        .metadata()
        .map_err(|err| VisionError::Io(err.to_string()))?;
    if !fd_meta.is_file() {
        return Err(VisionError::InvalidPath(format!(
            "Vision target is not a regular file: {}",
            path.display()
        )));
    }
    if fd_meta.len() > MAX_VISION_BYTES {
        return Err(VisionError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(fd_meta.len().min(MAX_VISION_BYTES) as usize);
    file.take(MAX_VISION_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| VisionError::Io(err.to_string()))?;
    if bytes.len() as u64 > MAX_VISION_BYTES {
        return Err(VisionError::TooLarge);
    }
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

/// Atomically writes the project's vision file, honoring an explicit validated vision target override or resolving configured/root `VISION.md` safely inside the project root.
pub fn write_project_vision(
    project_root: &Path,
    configured_vision_path: &str,
    explicit_override_path: Option<&str>,
    content: &str,
) -> Result<VisionDocument, VisionError> {
    if content.len() as u64 > MAX_VISION_BYTES {
        return Err(VisionError::TooLarge);
    }
    let canonical_root = validate_project_root(project_root)?;

    let target_rel = if let Some(raw_override) = explicit_override_path {
        let explicit_rel = validate_allowed_vision_override_path(raw_override)?;
        let _ = inspect_contained_target(project_root, &canonical_root, &explicit_rel)?;
        explicit_rel
    } else {
        let configured_rel = validate_relative_vision_path(configured_vision_path)?;
        match inspect_contained_target(project_root, &canonical_root, &configured_rel)? {
            InspectedFile::Exists(_) => configured_rel,
            InspectedFile::Missing => {
                match find_case_insensitive_root_vision(project_root, &canonical_root)? {
                    Some((root_rel, _)) => root_rel,
                    None => configured_rel,
                }
            }
        }
    };

    let parent_dir = ensure_contained_parent_dirs(project_root, &canonical_root, &target_rel)?;
    let file_name = target_rel.file_name().ok_or_else(|| {
        VisionError::InvalidPath("Vision path must end with a file name".to_string())
    })?;
    let target_path = parent_dir.join(file_name);

    #[cfg(unix)]
    let existing_mode: Option<u32> = match fs::symlink_metadata(&target_path) {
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
            let _ = open_read_no_follow(&target_path)?;
            use std::os::unix::fs::PermissionsExt;
            Some(meta.permissions().mode() & 0o777)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(VisionError::Io(err.to_string())),
    };

    #[cfg(not(unix))]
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
            let _ = open_read_no_follow(&target_path)?;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(VisionError::Io(err.to_string())),
    }

    let tmp_path = parent_dir.join(format!(".vision.tmp-{}", new_uuid()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(existing_mode.unwrap_or(0o644));
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let write_res = options
        .open(&tmp_path)
        .and_then(|mut file| {
            file.write_all(content.as_bytes())?;
            #[cfg(unix)]
            if let Some(mode) = existing_mode {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            file.sync_all()
        })
        .map_err(|err| map_open_error(&tmp_path, err));
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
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

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VisionPolicyError {
    #[error(transparent)]
    Vision(#[from] VisionError),
    #[error("Invalid Vision protected path rule: {0}")]
    InvalidProtectedPaths(#[from] VisionProtectedPathError),
    #[error("A non-empty VISION.md document is required")]
    VisionRequired,
}

impl VisionPolicyError {
    pub fn http_status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            Self::Vision(err) => err.http_status_and_code(),
            Self::InvalidProtectedPaths(_) => {
                (StatusCode::BAD_REQUEST, "invalid_vision_protected_paths")
            }
            Self::VisionRequired => (StatusCode::CONFLICT, "vision_required"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProjectLimits {
    pub vision_path: String,
    pub vision_exists: bool,
    pub vision_non_empty: bool,
    pub vision_protected_paths: Vec<String>,
    pub effective_limits: FactoryLimits,
}

pub fn resolve_project_effective_limits(
    project_root: &Path,
    configured_vision_path: &str,
    base_limits: &FactoryLimits,
) -> Result<ResolvedProjectLimits, VisionPolicyError> {
    let doc = read_project_vision(project_root, configured_vision_path)?;
    let vision_non_empty = !doc.vision.trim().is_empty();
    let vision_protected_paths = parse_vision_protected_paths(&doc.vision)?;
    let effective_limits = merge_protected_paths_into_limits(base_limits, &vision_protected_paths);
    Ok(ResolvedProjectLimits {
        vision_path: doc.path,
        vision_exists: doc.exists,
        vision_non_empty,
        vision_protected_paths,
        effective_limits,
    })
}

pub struct ProjectDiffGateInput<'a> {
    pub project_root: &'a Path,
    pub configured_vision_path: &'a str,
    pub base_limits: &'a FactoryLimits,
    pub base_sha: &'a str,
    pub head_sha: &'a str,
    pub diff_text: &'a str,
    pub expected_paths: Option<&'a [String]>,
    pub diff_truncated: bool,
    pub comment_policy_violations: u32,
    pub comment_policy_summary: &'a [String],
}

pub fn evaluate_project_diff_gates(
    input: &ProjectDiffGateInput<'_>,
) -> Result<GateReport, VisionPolicyError> {
    Ok(evaluate_project_diff_gates_with_manifest(input)?.0)
}

pub fn evaluate_project_diff_gates_with_manifest(
    input: &ProjectDiffGateInput<'_>,
) -> Result<(GateReport, ReviewManifest), VisionPolicyError> {
    let resolved = resolve_project_effective_limits(
        input.project_root,
        input.configured_vision_path,
        input.base_limits,
    )?;
    if !(resolved.vision_exists && resolved.vision_non_empty) {
        return Err(VisionPolicyError::VisionRequired);
    }
    let gate_policy = GatePolicy::default();
    Ok(evaluate_gates_with_manifest(&GateEvalInput {
        base_sha: input.base_sha,
        head_sha: input.head_sha,
        diff_text: input.diff_text,
        expected_paths: input.expected_paths,
        diff_truncated: input.diff_truncated,
        vision_path: Some(&resolved.vision_path),
        limits: &resolved.effective_limits,
        gate_policy: &gate_policy,
        comment_policy_violations: input.comment_policy_violations,
        comment_policy_summary: input.comment_policy_summary,
    }))
}

pub fn check_project_protected_paths(
    project_root: &Path,
    configured_vision_path: &str,
    base_limits: &FactoryLimits,
    diff_text: &str,
) -> Result<Vec<String>, VisionPolicyError> {
    let report = evaluate_project_diff_gates(&ProjectDiffGateInput {
        project_root,
        configured_vision_path,
        base_limits,
        base_sha: "base",
        head_sha: "head",
        diff_text,
        expected_paths: None,
        diff_truncated: false,
        comment_policy_violations: 0,
        comment_policy_summary: &[],
    })?;
    Ok(report.protected_paths)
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

        let explicit_written = write_project_vision(
            &root,
            DEFAULT_VISION_REL_PATH,
            Some(DEFAULT_VISION_REL_PATH),
            "# Explicit Configured",
        )
        .expect("explicit configured write must not be overridden by root vision.md");
        assert_eq!(explicit_written.path, ".agent-flow/VISION.md");
        assert_eq!(
            fs::read_to_string(root.join("vision.md")).expect("root untouched"),
            "# Root Vision"
        );

        let from_configured =
            read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("configured wins");
        assert!(from_configured.exists);
        assert_eq!(from_configured.path, ".agent-flow/VISION.md");
        assert_eq!(from_configured.vision, "# Explicit Configured");

        let root_fresh = unique_dir("create");
        let written = write_project_vision(&root_fresh, DEFAULT_VISION_REL_PATH, None, "# Created")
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
    fn rejects_traversal_absolute_and_non_vision_override_paths() {
        for bad in [
            "../VISION.md",
            "/etc/passwd",
            "a/../../outside.md",
            "foo\0bar",
        ] {
            let err = validate_relative_vision_path(bad).expect_err("must reject");
            assert!(matches!(err, VisionError::InvalidPath(_)), "path={bad}");
        }
        for disallowed in [
            ".git/config",
            "package.json",
            ".envrc",
            "README.md",
            ".agent-flow/other.md",
        ] {
            let err = validate_allowed_vision_override_path(disallowed)
                .expect_err("non-vision override must be rejected");
            assert!(
                matches!(err, VisionError::InvalidVisionPath(_)),
                "disallowed={disallowed}"
            );
            assert_eq!(
                err.http_status_and_code(),
                (StatusCode::BAD_REQUEST, "invalid_vision_path")
            );
        }
        assert_eq!(
            VisionError::TooLarge.http_status_and_code(),
            (StatusCode::PAYLOAD_TOO_LARGE, "vision_too_large")
        );
        assert_eq!(
            VisionError::InvalidUtf8.http_status_and_code(),
            (StatusCode::BAD_REQUEST, "invalid_utf8")
        );
    }

    #[test]
    fn rejects_invalid_utf8_and_oversized_vision_files() {
        let root = unique_dir("invalid-utf8");
        fs::create_dir_all(root.join(".agent-flow")).expect("mkdir");
        fs::write(root.join(".agent-flow/VISION.md"), [0xff, 0xfe, 0xfd]).expect("write bad utf8");
        let err = read_project_vision(&root, DEFAULT_VISION_REL_PATH)
            .expect_err("invalid utf8 must fail");
        assert!(matches!(err, VisionError::InvalidUtf8));

        let huge = "a".repeat((MAX_VISION_BYTES as usize) + 1);
        let too_big = write_project_vision(&root, DEFAULT_VISION_REL_PATH, None, &huge)
            .expect_err("oversized write must fail");
        assert!(matches!(too_big, VisionError::TooLarge));

        let _ = fs::remove_dir_all(&root);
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

        let err_put = write_project_vision(&root, DEFAULT_VISION_REL_PATH, None, "overwrite")
            .expect_err("writing through symlinked root vision must fail");
        assert!(matches!(err_put, VisionError::SymlinkRejected(_)));
        assert_eq!(
            fs::read_to_string(&secret).expect("secret intact"),
            "SECRET"
        );

        fs::remove_file(root.join("VISION.md")).expect("remove symlink");
        symlink(&outside, root.join(".agent-flow")).expect("symlink .agent-flow dir");
        let err_dir = read_project_vision(&root, DEFAULT_VISION_REL_PATH)
            .expect_err("symlinked parent dir must fail");
        assert!(matches!(err_dir, VisionError::SymlinkRejected(_)));

        let err_dir_put = write_project_vision(&root, DEFAULT_VISION_REL_PATH, None, "escape")
            .expect_err("writing into symlinked parent dir must fail");
        assert!(matches!(err_dir_put, VisionError::SymlinkRejected(_)));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn resolves_and_enforces_vision_protected_paths_merged_with_defaults_and_limits() {
        let root = unique_dir("protected-merge");
        fs::create_dir_all(root.join(".agent-flow")).expect("mkdir .agent-flow");
        fs::write(
            root.join(".agent-flow/VISION.md"),
            "# 목표\n- 안전\n\n# 수정 금지 경로\n- auth/**\n\n## Protected Paths\n- `billing/**`\n",
        )
        .expect("write vision");
        let base_limits = FactoryLimits {
            daily_budget_usd: Some(25.0),
            protected_paths: vec!["infra/prod/**".to_string()],
            ..FactoryLimits::default()
        };
        let resolved =
            resolve_project_effective_limits(&root, DEFAULT_VISION_REL_PATH, &base_limits)
                .expect("resolve");
        assert!(resolved.vision_exists && resolved.vision_non_empty);
        assert_eq!(resolved.vision_path, ".agent-flow/VISION.md");
        assert_eq!(
            resolved.vision_protected_paths,
            vec!["auth/**", "billing/**"]
        );
        assert_eq!(
            resolved.effective_limits.protected_paths,
            vec!["infra/prod/**", "auth/**", "billing/**"]
        );
        let check = |p: &str| {
            let diff = format!(
                "diff --git a/{p} b/{p}\nnew file mode 100644\n--- /dev/null\n+++ b/{p}\n@@ -0,0 +1,1 @@\n+x\n"
            );
            check_project_protected_paths(&root, DEFAULT_VISION_REL_PATH, &base_limits, &diff)
        };
        for must_block in [
            "auth/login.rs",
            "billing/charge.rs",
            "infra/prod/deploy.yml",
            ".github/workflows/ci.yml",
            "LICENSE",
        ] {
            assert_eq!(check(must_block).expect("blocked"), vec![must_block]);
        }
        assert!(check("src/ok.rs").expect("allowed").is_empty());
        fs::write(
            root.join(".agent-flow/VISION.md"),
            "# 수정 금지 경로\n- ../escape/**\n",
        )
        .expect("write malformed");
        let err = check("src/ok.rs").expect_err("malformed must fail closed");
        assert!(matches!(err, VisionPolicyError::InvalidProtectedPaths(_)));
        assert_eq!(
            err.http_status_and_code(),
            (StatusCode::BAD_REQUEST, "invalid_vision_protected_paths")
        );
        fs::write(root.join(".agent-flow/VISION.md"), "  \n\t ").expect("write empty");
        assert_eq!(
            check("src/ok.rs").expect_err("whitespace-only vision must fail closed"),
            VisionPolicyError::VisionRequired
        );
        fs::remove_file(root.join(".agent-flow/VISION.md")).expect("remove vision");
        let missing_err = check("src/ok.rs").expect_err("missing vision must fail closed");
        assert_eq!(missing_err, VisionPolicyError::VisionRequired);
        assert_eq!(
            missing_err.http_status_and_code(),
            (StatusCode::CONFLICT, "vision_required")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_project_effective_limits_fails_closed_on_symlinked_vision() {
        use std::os::unix::fs::symlink;

        let root = unique_dir("protected-symlink");
        let outside = unique_dir("protected-outside");
        let outside_file = outside.join("leaked.md");
        fs::write(&outside_file, "# Protected Paths\n- leaked/**\n").expect("write outside");
        fs::create_dir_all(root.join(".agent-flow")).expect("mkdir .agent-flow");
        symlink(&outside_file, root.join(".agent-flow/VISION.md")).expect("symlink vision");
        let err = resolve_project_effective_limits(
            &root,
            DEFAULT_VISION_REL_PATH,
            &FactoryLimits::default(),
        )
        .expect_err("symlinked vision must fail closed");
        assert!(matches!(
            err,
            VisionPolicyError::Vision(VisionError::SymlinkRejected(_))
        ));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
