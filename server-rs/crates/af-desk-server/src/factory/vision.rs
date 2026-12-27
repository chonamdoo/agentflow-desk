use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_factory_core::checks::GateEvalInput;
use af_factory_core::{
    FactoryLimits, GatePolicy, GateReport, ReviewManifest, VisionProtectedPathError,
    build_protected_path_policy, evaluate_gates_with_manifest, merge_protected_paths_into_limits,
    parse_vision_protected_paths,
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
    pub rev: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionWriteError {
    Error(VisionError),
    InvalidExpectedRev(String),
    Conflict(VisionDocument),
}

impl From<VisionError> for VisionWriteError {
    fn from(value: VisionError) -> Self {
        Self::Error(value)
    }
}

struct VisionProjectState {
    write_seq: u64,
}

fn vision_boot_id() -> &'static str {
    static BOOT_ID: OnceLock<String> = OnceLock::new();
    BOOT_ID.get_or_init(|| {
        let raw = new_uuid().replace('-', "");
        raw.chars().take(12).collect()
    })
}

fn project_vision_lock(canonical_root: &Path) -> Arc<Mutex<VisionProjectState>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<VisionProjectState>>>>> =
        OnceLock::new();
    let table = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = table
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .entry(canonical_root.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(VisionProjectState { write_seq: 0 })))
        .clone()
}

fn compute_vision_rev(write_seq: u64, path: &str, exists: bool, vision: &str) -> String {
    let mut digest_input = Vec::with_capacity(path.len() + 1 + vision.len());
    digest_input.extend_from_slice(path.as_bytes());
    digest_input.push(0);
    digest_input.extend_from_slice(vision.as_bytes());
    let hash = sha256_lower_hex(&digest_input);
    let exists_flag = if exists { '1' } else { '0' };
    format!("v1:{}:{write_seq}:{exists_flag}:{hash}", vision_boot_id())
}

fn is_valid_rev_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 256
        && token != "*"
        && !token.starts_with("W/")
        && !token.starts_with("w/")
        && token
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b',' && b != b'\\' && b != b'*')
}

pub fn parse_expected_rev_token(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if !is_valid_rev_token(trimmed) {
        return Err("expectedRev must be a valid non-empty revision token".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn parse_if_match_rev(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed.starts_with("W/")
        || trimmed.starts_with("w/")
    {
        return Err("If-Match must contain a single strong vision revision token".to_string());
    }
    let unquoted = if trimmed.starts_with('"') || trimmed.ends_with('"') {
        if trimmed.len() < 2 || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
            return Err("If-Match header has malformed quotes".to_string());
        }
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    if !is_valid_rev_token(unquoted) {
        return Err("If-Match must contain a single strong vision revision token".to_string());
    }
    Ok(unquoted.to_string())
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
fn read_project_vision_locked(
    project_root: &Path,
    canonical_root: &Path,
    configured_vision_path: &str,
    write_seq: u64,
) -> Result<VisionDocument, VisionError> {
    let configured_rel = validate_relative_vision_path(configured_vision_path)?;

    if let InspectedFile::Exists(full_path) =
        inspect_contained_target(project_root, canonical_root, &configured_rel)?
    {
        let vision = read_verified_file(&full_path)?;
        let path = rel_to_unix_string(&configured_rel);
        let rev = compute_vision_rev(write_seq, &path, true, &vision);
        return Ok(VisionDocument {
            path,
            exists: true,
            vision,
            rev,
        });
    }

    if let Some((root_rel, full_path)) =
        find_case_insensitive_root_vision(project_root, canonical_root)?
    {
        let vision = read_verified_file(&full_path)?;
        let path = rel_to_unix_string(&root_rel);
        let rev = compute_vision_rev(write_seq, &path, true, &vision);
        return Ok(VisionDocument {
            path,
            exists: true,
            vision,
            rev,
        });
    }

    let path = rel_to_unix_string(&configured_rel);
    let rev = compute_vision_rev(write_seq, &path, false, "");
    Ok(VisionDocument {
        path,
        exists: false,
        vision: String::new(),
        rev,
    })
}

pub fn read_project_vision(
    project_root: &Path,
    configured_vision_path: &str,
) -> Result<VisionDocument, VisionError> {
    let canonical_root = validate_project_root(project_root)?;
    let lock = project_vision_lock(&canonical_root);
    let state = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    read_project_vision_locked(
        project_root,
        &canonical_root,
        configured_vision_path,
        state.write_seq,
    )
}

#[cfg(not(unix))]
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

#[derive(Debug)]
pub enum VisionCommitError<E> {
    Write(VisionWriteError),
    Commit(E),
    RollbackFailed {
        commit_error: E,
        rollback_error: String,
    },
}

#[cfg(unix)]
struct StagedSwap {
    dir_fd: std::os::fd::OwnedFd,
    dir_path: PathBuf,
    file_name: std::ffi::OsString,
    backup_name: Option<std::ffi::OsString>,
    staged_dev: u64,
    staged_ino: u64,
}

#[cfg(unix)]
fn stat_dev(st: &rustix::fs::Stat) -> u64 {
    u64::try_from(st.st_dev).unwrap_or(0)
}

#[cfg(not(unix))]
struct StagedSwap {
    target_path: PathBuf,
    backup_path: Option<PathBuf>,
}

#[cfg(unix)]
fn map_rustix_err(path: &Path, err: rustix::io::Errno) -> VisionError {
    if err == rustix::io::Errno::LOOP {
        return VisionError::SymlinkRejected(path.display().to_string());
    }
    VisionError::Io(std::io::Error::from(err).to_string())
}

#[cfg(unix)]
fn open_or_create_parent_dir_fd(
    canonical_root: &Path,
    rel: &Path,
) -> Result<(std::os::fd::OwnedFd, PathBuf), VisionError> {
    use rustix::fs::{Mode, OFlags, mkdirat, open, openat};
    use rustix::io::Errno;

    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut cur_fd = open(canonical_root, dir_flags, Mode::empty())
        .map_err(|e| map_rustix_err(canonical_root, e))?;
    let mut cur_path = canonical_root.to_path_buf();
    if let Some(parent_rel) = rel.parent() {
        for comp in parent_rel.components() {
            let Component::Normal(part) = comp else {
                continue;
            };
            let next_path = cur_path.join(part);
            let next_fd = match openat(&cur_fd, part, dir_flags, Mode::empty()) {
                Ok(fd) => fd,
                Err(Errno::LOOP) => {
                    return Err(VisionError::SymlinkRejected(
                        next_path.display().to_string(),
                    ));
                }
                Err(Errno::NOTDIR) => {
                    return Err(VisionError::InvalidPath(format!(
                        "Parent component is not a directory: {}",
                        next_path.display()
                    )));
                }
                Err(Errno::NOENT) => {
                    match mkdirat(&cur_fd, part, Mode::from_raw_mode(0o755)) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(e) => return Err(map_rustix_err(&next_path, e)),
                    }
                    openat(&cur_fd, part, dir_flags, Mode::empty()).map_err(|e| {
                        if e == Errno::NOTDIR {
                            VisionError::InvalidPath(format!(
                                "Parent component is not a directory: {}",
                                next_path.display()
                            ))
                        } else {
                            map_rustix_err(&next_path, e)
                        }
                    })?
                }
                Err(e) => return Err(map_rustix_err(&next_path, e)),
            };
            cur_fd = next_fd;
            cur_path = next_path;
        }
    }
    Ok((cur_fd, cur_path))
}

#[cfg(unix)]
fn stage_and_swap_vision(
    _project_root: &Path,
    canonical_root: &Path,
    target_rel: &Path,
    file_name: &std::ffi::OsStr,
    content: &str,
) -> Result<StagedSwap, VisionError> {
    use rustix::fs::{
        AtFlags, FileType, Mode, OFlags, fchmod, fstat, linkat, openat, renameat, statat, unlinkat,
    };
    use rustix::io::Errno;

    let (dir_fd, dir_path) = open_or_create_parent_dir_fd(canonical_root, target_rel)?;
    let target_path = dir_path.join(file_name);

    let existing = match statat(&dir_fd, file_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => {
            let ftype = FileType::from_raw_mode(st.st_mode);
            if ftype == FileType::Symlink {
                return Err(VisionError::SymlinkRejected(
                    target_path.display().to_string(),
                ));
            }
            if ftype != FileType::RegularFile {
                return Err(VisionError::InvalidPath(format!(
                    "Vision target is not a regular file: {}",
                    target_path.display()
                )));
            }
            let target_fd = openat(
                &dir_fd,
                file_name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|e| map_rustix_err(&target_path, e))?;
            let fd_st = fstat(&target_fd).map_err(|e| map_rustix_err(&target_path, e))?;
            if FileType::from_raw_mode(fd_st.st_mode) != FileType::RegularFile {
                return Err(VisionError::InvalidPath(format!(
                    "Vision target is not a regular file: {}",
                    target_path.display()
                )));
            }
            if fd_st.st_dev != st.st_dev || fd_st.st_ino != st.st_ino {
                return Err(VisionError::Io(format!(
                    "Vision target changed while inspecting: {}",
                    target_path.display()
                )));
            }
            Some((
                Mode::from_raw_mode(fd_st.st_mode & 0o777),
                fd_st.st_dev,
                fd_st.st_ino,
            ))
        }
        Err(Errno::NOENT) => None,
        Err(e) => return Err(map_rustix_err(&target_path, e)),
    };

    let tmp_name = std::ffi::OsString::from(format!(".vision.tmp-{}", new_uuid()));
    let tmp_path = dir_path.join(&tmp_name);
    let mode = existing
        .map(|(m, _, _)| m)
        .unwrap_or_else(|| Mode::from_raw_mode(0o644));
    let tmp_fd = openat(
        &dir_fd,
        &tmp_name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        mode,
    )
    .map_err(|e| map_rustix_err(&tmp_path, e))?;
    let mut tmp_file = fs::File::from(tmp_fd);
    let write_res = (|| -> Result<(u64, u64), VisionError> {
        tmp_file
            .write_all(content.as_bytes())
            .map_err(|e| VisionError::Io(e.to_string()))?;
        if let Some((orig_mode, _, _)) = existing {
            fchmod(&tmp_file, orig_mode).map_err(|e| map_rustix_err(&tmp_path, e))?;
        }
        tmp_file
            .sync_all()
            .map_err(|e| VisionError::Io(e.to_string()))?;
        let st = fstat(&tmp_file).map_err(|e| map_rustix_err(&tmp_path, e))?;
        Ok((stat_dev(&st), st.st_ino))
    })();
    drop(tmp_file);
    let (staged_dev, staged_ino) = match write_res {
        Ok(id) => id,
        Err(err) => {
            if let Err(cleanup_err) = unlinkat(&dir_fd, &tmp_name, AtFlags::empty()) {
                let msg = format!(
                    "failed to remove staged vision file {}: {}",
                    tmp_path.display(),
                    std::io::Error::from(cleanup_err)
                );
                eprintln!("{msg}");
                return Err(VisionError::Io(format!("{err}; {msg}")));
            }
            return Err(err);
        }
    };

    let backup_name = if let Some((_, target_dev, target_ino)) = existing {
        let candidate = std::ffi::OsString::from(format!(".vision.backup-{}", new_uuid()));
        let backup_path = dir_path.join(&candidate);
        if let Err(e) = linkat(&dir_fd, file_name, &dir_fd, &candidate, AtFlags::empty()) {
            let err = map_rustix_err(&target_path, e);
            if let Err(cleanup_err) = unlinkat(&dir_fd, &tmp_name, AtFlags::empty()) {
                let msg = format!(
                    "failed to remove staged vision file {}: {}",
                    tmp_path.display(),
                    std::io::Error::from(cleanup_err)
                );
                eprintln!("{msg}");
                return Err(VisionError::Io(format!("{err}; {msg}")));
            }
            return Err(err);
        }
        let verified = match statat(&dir_fd, &candidate, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => {
                FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                    && st.st_dev == target_dev
                    && st.st_ino == target_ino
            }
            Err(_) => false,
        };
        if !verified {
            let mut msg = format!(
                "Vision backup verification failed: {}",
                target_path.display()
            );
            let mut has_cleanup_err = false;
            if let Err(cleanup_err) = unlinkat(&dir_fd, &candidate, AtFlags::empty()) {
                let err_msg = format!(
                    "failed to remove vision backup {}: {}",
                    backup_path.display(),
                    std::io::Error::from(cleanup_err)
                );
                eprintln!("{err_msg}");
                msg = format!("{msg}; {err_msg}");
                has_cleanup_err = true;
            }
            if let Err(cleanup_err) = unlinkat(&dir_fd, &tmp_name, AtFlags::empty()) {
                let err_msg = format!(
                    "failed to remove staged vision file {}: {}",
                    tmp_path.display(),
                    std::io::Error::from(cleanup_err)
                );
                eprintln!("{err_msg}");
                msg = format!("{msg}; {err_msg}");
                has_cleanup_err = true;
            }
            if has_cleanup_err {
                return Err(VisionError::Io(msg));
            }
            return Err(VisionError::SymlinkRejected(
                target_path.display().to_string(),
            ));
        }
        Some(candidate)
    } else {
        None
    };

    if let Err(e) = renameat(&dir_fd, &tmp_name, &dir_fd, file_name) {
        let mut msg = std::io::Error::from(e).to_string();
        if let Err(cleanup_err) = unlinkat(&dir_fd, &tmp_name, AtFlags::empty()) {
            let err_msg = format!(
                "failed to remove staged vision file {}: {}",
                tmp_path.display(),
                std::io::Error::from(cleanup_err)
            );
            eprintln!("{err_msg}");
            msg = format!("{msg}; {err_msg}");
        }
        if let Some(backup) = backup_name
            && let Err(cleanup_err) = unlinkat(&dir_fd, &backup, AtFlags::empty())
        {
            let err_msg = format!(
                "failed to remove vision backup {}: {}",
                dir_path.join(&backup).display(),
                std::io::Error::from(cleanup_err)
            );
            eprintln!("{err_msg}");
            msg = format!("{msg}; {err_msg}");
        }
        return Err(VisionError::Io(msg));
    }

    Ok(StagedSwap {
        dir_fd,
        dir_path,
        file_name: file_name.to_os_string(),
        backup_name,
        staged_dev,
        staged_ino,
    })
}

#[cfg(all(unix, any(target_vendor = "apple", target_os = "linux")))]
fn rollback_existing_atomic(
    swap: &StagedSwap,
    backup_name: &std::ffi::OsStr,
) -> Result<(), String> {
    rollback_existing_atomic_with_hooks(swap, backup_name, || {}, || {})
}

#[cfg(all(unix, any(target_vendor = "apple", target_os = "linux")))]
fn rollback_existing_atomic_with_hooks(
    swap: &StagedSwap,
    backup_name: &std::ffi::OsStr,
    after_first_exchange: impl FnOnce(),
    before_second_exchange: impl FnOnce(),
) -> Result<(), String> {
    use rustix::fs::{AtFlags, FileType, RenameFlags, linkat, renameat_with, statat, unlinkat};

    let target_path = swap.dir_path.join(&swap.file_name);
    let backup_path = swap.dir_path.join(backup_name);
    let (orig_dev, orig_ino) = match statat(&swap.dir_fd, backup_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile => {
            (stat_dev(&st), st.st_ino)
        }
        Ok(_) => {
            let msg = format!(
                "failed to restore previous vision file at {}: backup {} is not a regular file",
                target_path.display(),
                backup_path.display()
            );
            eprintln!("{msg}");
            return Err(msg);
        }
        Err(err) => {
            let msg = format!(
                "failed to restore previous vision file at {}: could not inspect backup {}: {}",
                target_path.display(),
                backup_path.display(),
                std::io::Error::from(err)
            );
            eprintln!("{msg}");
            return Err(msg);
        }
    };
    let swap_name = std::ffi::OsString::from(format!(".vision.rollback-{}", new_uuid()));
    let swap_path = swap.dir_path.join(&swap_name);
    if let Err(err) = linkat(
        &swap.dir_fd,
        backup_name,
        &swap.dir_fd,
        &swap_name,
        AtFlags::empty(),
    ) {
        let msg = format!(
            "failed to prepare rollback link {} from {}: {}; backup preserved at {}",
            swap_path.display(),
            backup_path.display(),
            std::io::Error::from(err),
            backup_path.display()
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    if let Err(err) = renameat_with(
        &swap.dir_fd,
        &swap_name,
        &swap.dir_fd,
        &swap.file_name,
        RenameFlags::EXCHANGE,
    ) {
        let mut msg = format!(
            "failed to restore previous vision file from {} to {}: {}; backup preserved at {}",
            backup_path.display(),
            target_path.display(),
            std::io::Error::from(err),
            backup_path.display()
        );
        if let Err(cleanup_err) = unlinkat(&swap.dir_fd, &swap_name, AtFlags::empty()) {
            msg = format!(
                "{msg}; failed to remove rollback link {}: {}",
                swap_path.display(),
                std::io::Error::from(cleanup_err)
            );
        }
        eprintln!("{msg}");
        return Err(msg);
    }
    let swapped_matches = match statat(&swap.dir_fd, &swap_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => {
            FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                && stat_dev(&st) == swap.staged_dev
                && st.st_ino == swap.staged_ino
        }
        Err(_) => false,
    };
    if !swapped_matches {
        after_first_exchange();
        match statat(&swap.dir_fd, &swap.file_name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st)
                if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                    && stat_dev(&st) == orig_dev
                    && st.st_ino == orig_ino => {}
            Ok(_) => {
                let msg = format!(
                    "failed to restore previous vision file at {}: target changed concurrently before and during rollback; displaced concurrent file preserved at {}; backup preserved at {}",
                    target_path.display(),
                    swap_path.display(),
                    backup_path.display()
                );
                eprintln!("{msg}");
                return Err(msg);
            }
            Err(err) => {
                let msg = format!(
                    "failed to restore previous vision file at {}: target changed concurrently before rollback and current target could not be verified ({}); displaced concurrent file preserved at {}; backup preserved at {}",
                    target_path.display(),
                    std::io::Error::from(err),
                    swap_path.display(),
                    backup_path.display()
                );
                eprintln!("{msg}");
                return Err(msg);
            }
        }
        before_second_exchange();
        if let Err(swap_back_err) = renameat_with(
            &swap.dir_fd,
            &swap_name,
            &swap.dir_fd,
            &swap.file_name,
            RenameFlags::EXCHANGE,
        ) {
            let msg = format!(
                "failed to restore previous vision file at {}: target changed concurrently and restoring concurrent file from {} failed: {}; concurrent file preserved at {}; backup preserved at {}",
                target_path.display(),
                swap_path.display(),
                std::io::Error::from(swap_back_err),
                swap_path.display(),
                backup_path.display()
            );
            eprintln!("{msg}");
            return Err(msg);
        }
        match statat(&swap.dir_fd, &swap_name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st)
                if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                    && stat_dev(&st) == orig_dev
                    && st.st_ino == orig_ino =>
            {
                let mut msg = format!(
                    "failed to restore previous vision file at {}: target changed concurrently before rollback; backup preserved at {}",
                    target_path.display(),
                    backup_path.display()
                );
                if let Err(cleanup_err) = unlinkat(&swap.dir_fd, &swap_name, AtFlags::empty()) {
                    msg = format!(
                        "{msg}; failed to remove rollback link {}: {}",
                        swap_path.display(),
                        std::io::Error::from(cleanup_err)
                    );
                }
                eprintln!("{msg}");
                return Err(msg);
            }
            Ok(_) => {
                let msg = format!(
                    "failed to restore previous vision file at {}: target changed concurrently again during rollback; previous concurrent file placed at target, displaced concurrent file preserved at {}, backup preserved at {}",
                    target_path.display(),
                    swap_path.display(),
                    backup_path.display()
                );
                eprintln!("{msg}");
                return Err(msg);
            }
            Err(err) => {
                let msg = format!(
                    "failed to restore previous vision file at {}: target changed concurrently again during rollback and displaced file at {} could not be verified ({}); backup preserved at {}",
                    target_path.display(),
                    swap_path.display(),
                    std::io::Error::from(err),
                    backup_path.display()
                );
                eprintln!("{msg}");
                return Err(msg);
            }
        }
    }
    let mut cleanup_errors = Vec::new();
    if let Err(err) = unlinkat(&swap.dir_fd, &swap_name, AtFlags::empty()) {
        cleanup_errors.push(format!(
            "failed to remove swapped-out staged file {}: {}",
            swap_path.display(),
            std::io::Error::from(err)
        ));
    }
    if let Err(err) = unlinkat(&swap.dir_fd, backup_name, AtFlags::empty()) {
        cleanup_errors.push(format!(
            "failed to remove vision backup {}: {}",
            backup_path.display(),
            std::io::Error::from(err)
        ));
    }
    if !cleanup_errors.is_empty() {
        let msg = format!(
            "restored previous vision file at {}, but {}",
            target_path.display(),
            cleanup_errors.join("; ")
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    Ok(())
}

#[cfg(all(unix, any(target_vendor = "apple", target_os = "linux")))]
fn rollback_new_atomic(swap: &StagedSwap) -> Result<(), String> {
    use rustix::fs::{AtFlags, FileType, RenameFlags, renameat_with, statat, unlinkat};

    let target_path = swap.dir_path.join(&swap.file_name);
    let quarantine_name = std::ffi::OsString::from(format!(".vision.rollback-{}", new_uuid()));
    let quarantine_path = swap.dir_path.join(&quarantine_name);
    if let Err(err) = renameat_with(
        &swap.dir_fd,
        &swap.file_name,
        &swap.dir_fd,
        &quarantine_name,
        RenameFlags::NOREPLACE,
    ) {
        let msg = format!(
            "failed to remove newly written vision file {}: {}",
            target_path.display(),
            std::io::Error::from(err)
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    let matches_staged = match statat(&swap.dir_fd, &quarantine_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => {
            FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
                && stat_dev(&st) == swap.staged_dev
                && st.st_ino == swap.staged_ino
        }
        Err(_) => false,
    };
    if !matches_staged {
        if let Err(restore_err) = renameat_with(
            &swap.dir_fd,
            &quarantine_name,
            &swap.dir_fd,
            &swap.file_name,
            RenameFlags::NOREPLACE,
        ) {
            let msg = format!(
                "failed to remove newly written vision file {}: target changed concurrently and restoring it failed: {}; concurrent file preserved at {}",
                target_path.display(),
                std::io::Error::from(restore_err),
                quarantine_path.display()
            );
            eprintln!("{msg}");
            return Err(msg);
        }
        let msg = format!(
            "failed to remove newly written vision file {}: target changed concurrently before rollback",
            target_path.display()
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    if let Err(err) = unlinkat(&swap.dir_fd, &quarantine_name, AtFlags::empty()) {
        let msg = format!(
            "moved newly written vision file aside to {}, but failed to delete it: {}",
            quarantine_path.display(),
            std::io::Error::from(err)
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    Ok(())
}

#[cfg(unix)]
fn rollback_swapped_vision(swap: StagedSwap) -> Result<(), String> {
    use rustix::fs::{AtFlags, FileType, statat};

    let target_path = swap.dir_path.join(&swap.file_name);
    let backup_desc = swap
        .backup_name
        .as_ref()
        .map(|name| swap.dir_path.join(name).display().to_string());
    let cur_st = match statat(&swap.dir_fd, &swap.file_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(err) => {
            let msg = match backup_desc {
                Some(ref bp) => format!(
                    "failed to restore previous vision file at {} (could not verify target: {}); backup preserved at {bp}",
                    target_path.display(),
                    std::io::Error::from(err)
                ),
                None => format!(
                    "failed to remove newly written vision file {} (could not verify target: {})",
                    target_path.display(),
                    std::io::Error::from(err)
                ),
            };
            eprintln!("{msg}");
            return Err(msg);
        }
    };
    let identity_matches = FileType::from_raw_mode(cur_st.st_mode) == FileType::RegularFile
        && stat_dev(&cur_st) == swap.staged_dev
        && cur_st.st_ino == swap.staged_ino;
    if !identity_matches {
        let msg = match backup_desc {
            Some(ref bp) => format!(
                "failed to restore previous vision file at {}: target changed concurrently before rollback; backup preserved at {bp}",
                target_path.display()
            ),
            None => format!(
                "failed to remove newly written vision file {}: target changed concurrently before rollback",
                target_path.display()
            ),
        };
        eprintln!("{msg}");
        return Err(msg);
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    {
        if let Some(ref backup_name) = swap.backup_name {
            rollback_existing_atomic(&swap, backup_name)
        } else {
            rollback_new_atomic(&swap)
        }
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    {
        let msg = match backup_desc {
            Some(ref bp) => format!(
                "failed to restore previous vision file at {}: atomic rename exchange unsupported; backup preserved at {bp}",
                target_path.display()
            ),
            None => format!(
                "failed to remove newly written vision file {}: atomic noreplace rename unsupported",
                target_path.display()
            ),
        };
        eprintln!("{msg}");
        Err(msg)
    }
}

#[cfg(unix)]
fn finalize_swapped_vision(swap: StagedSwap) {
    use rustix::fs::{AtFlags, unlinkat};

    if let Some(backup_name) = swap.backup_name
        && let Err(cleanup_err) = unlinkat(&swap.dir_fd, &backup_name, AtFlags::empty())
    {
        eprintln!(
            "failed to remove vision backup {}: {}",
            swap.dir_path.join(&backup_name).display(),
            std::io::Error::from(cleanup_err)
        );
    }
}

#[cfg(not(unix))]
fn stage_and_swap_vision(
    project_root: &Path,
    canonical_root: &Path,
    target_rel: &Path,
    file_name: &std::ffi::OsStr,
    content: &str,
) -> Result<StagedSwap, VisionError> {
    let parent_dir = ensure_contained_parent_dirs(project_root, canonical_root, target_rel)?;
    let target_path = parent_dir.join(file_name);
    let target_existed = match fs::symlink_metadata(&target_path) {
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
            true
        }
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(err) => return Err(VisionError::Io(err.to_string())),
    };
    let tmp_path = parent_dir.join(format!(".vision.tmp-{}", new_uuid()));
    let write_res = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .and_then(|mut file| {
            file.write_all(content.as_bytes())?;
            file.sync_all()
        })
        .map_err(|err| map_open_error(&tmp_path, err));
    if let Err(err) = write_res {
        let returned = match fs::remove_file(&tmp_path) {
            Ok(()) => err,
            Err(cleanup_err) => {
                let msg = format!(
                    "failed to remove staged vision file {}: {cleanup_err}",
                    tmp_path.display()
                );
                eprintln!("{msg}");
                VisionError::Io(format!("{err}; {msg}"))
            }
        };
        return Err(returned);
    }
    let backup_path = if target_existed {
        let candidate = parent_dir.join(format!(".vision.backup-{}", new_uuid()));
        if let Err(err) = fs::hard_link(&target_path, &candidate) {
            let io_err = map_open_error(&target_path, err);
            if let Err(cleanup_err) = fs::remove_file(&tmp_path) {
                let msg = format!(
                    "failed to remove staged vision file {}: {cleanup_err}",
                    tmp_path.display()
                );
                eprintln!("{msg}");
                return Err(VisionError::Io(format!("{io_err}; {msg}")));
            }
            return Err(io_err);
        }
        Some(candidate)
    } else {
        None
    };
    if let Err(err) = fs::rename(&tmp_path, &target_path) {
        let mut msg = err.to_string();
        if let Err(cleanup_err) = fs::remove_file(&tmp_path) {
            let err_msg = format!(
                "failed to remove staged vision file {}: {cleanup_err}",
                tmp_path.display()
            );
            eprintln!("{err_msg}");
            msg = format!("{msg}; {err_msg}");
        }
        if let Some(backup) = backup_path
            && let Err(cleanup_err) = fs::remove_file(&backup)
        {
            let err_msg = format!(
                "failed to remove vision backup {}: {cleanup_err}",
                backup.display()
            );
            eprintln!("{err_msg}");
            msg = format!("{msg}; {err_msg}");
        }
        return Err(VisionError::Io(msg));
    }
    Ok(StagedSwap {
        target_path,
        backup_path,
    })
}

#[cfg(not(unix))]
fn rollback_swapped_vision(swap: StagedSwap) -> Result<(), String> {
    if let Some(backup) = swap.backup_path {
        if let Err(err) = fs::rename(&backup, &swap.target_path) {
            let msg = format!(
                "failed to restore previous vision file from {} to {}: {err}",
                backup.display(),
                swap.target_path.display()
            );
            eprintln!("{msg}");
            return Err(msg);
        }
    } else if let Err(err) = fs::remove_file(&swap.target_path) {
        let msg = format!(
            "failed to remove newly written vision file {}: {err}",
            swap.target_path.display()
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    Ok(())
}

#[cfg(not(unix))]
fn finalize_swapped_vision(swap: StagedSwap) {
    if let Some(backup) = swap.backup_path
        && let Err(cleanup_err) = fs::remove_file(&backup)
    {
        eprintln!(
            "failed to remove vision backup {}: {cleanup_err}",
            backup.display()
        );
    }
}

#[cfg(test)]
fn write_project_vision_conditional(
    project_root: &Path,
    configured_vision_path: &str,
    explicit_override_path: Option<&str>,
    content: &str,
    expected_rev: Option<&str>,
) -> Result<VisionDocument, VisionWriteError> {
    write_project_vision_conditional_with_commit(
        project_root,
        configured_vision_path,
        explicit_override_path,
        content,
        expected_rev,
        |_path, rename| rename(),
    )
    .map_err(|err| match err {
        VisionCommitError::Write(write_err) => write_err,
        VisionCommitError::Commit(vision_err) => VisionWriteError::Error(vision_err),
        VisionCommitError::RollbackFailed {
            commit_error,
            rollback_error,
        } => VisionWriteError::Error(VisionError::Io(format!("{commit_error}; {rollback_error}"))),
    })
}

pub fn write_project_vision_conditional_with_commit<E>(
    project_root: &Path,
    configured_vision_path: &str,
    explicit_override_path: Option<&str>,
    content: &str,
    expected_rev: Option<&str>,
    commit: impl FnOnce(&str, &mut dyn FnMut() -> Result<(), VisionError>) -> Result<(), E>,
) -> Result<VisionDocument, VisionCommitError<E>> {
    if content.len() as u64 > MAX_VISION_BYTES {
        return Err(VisionCommitError::Write(VisionWriteError::Error(
            VisionError::TooLarge,
        )));
    }
    let normalized_expected = match expected_rev {
        Some(raw) => Some(
            parse_expected_rev_token(raw)
                .map_err(|e| VisionCommitError::Write(VisionWriteError::InvalidExpectedRev(e)))?,
        ),
        None => None,
    };
    let canonical_root =
        validate_project_root(project_root).map_err(|e| VisionCommitError::Write(e.into()))?;
    let lock = project_vision_lock(&canonical_root);
    let mut state = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    if let Some(expected) = normalized_expected.as_deref() {
        let current = read_project_vision_locked(
            project_root,
            &canonical_root,
            configured_vision_path,
            state.write_seq,
        )
        .map_err(|e| VisionCommitError::Write(e.into()))?;
        if current.rev != expected {
            return Err(VisionCommitError::Write(VisionWriteError::Conflict(
                current,
            )));
        }
    }

    let target_rel = if let Some(raw_override) = explicit_override_path {
        let explicit_rel = validate_allowed_vision_override_path(raw_override)
            .map_err(|e| VisionCommitError::Write(e.into()))?;
        let _ = inspect_contained_target(project_root, &canonical_root, &explicit_rel)
            .map_err(|e| VisionCommitError::Write(e.into()))?;
        explicit_rel
    } else {
        let configured_rel = validate_relative_vision_path(configured_vision_path)
            .map_err(|e| VisionCommitError::Write(e.into()))?;
        match inspect_contained_target(project_root, &canonical_root, &configured_rel)
            .map_err(|e| VisionCommitError::Write(e.into()))?
        {
            InspectedFile::Exists(_) => configured_rel,
            InspectedFile::Missing => {
                match find_case_insensitive_root_vision(project_root, &canonical_root)
                    .map_err(|e| VisionCommitError::Write(e.into()))?
                {
                    Some((root_rel, _)) => root_rel,
                    None => configured_rel,
                }
            }
        }
    };

    let file_name = target_rel.file_name().ok_or_else(|| {
        VisionCommitError::Write(
            VisionError::InvalidPath("Vision path must end with a file name".to_string()).into(),
        )
    })?;
    let path = rel_to_unix_string(&target_rel);
    let mut swapped: Option<StagedSwap> = None;
    let mut rename_error: Option<VisionError> = None;
    let commit_res = commit(&path, &mut || {
        if swapped.is_some() {
            return Ok(());
        }
        match stage_and_swap_vision(
            project_root,
            &canonical_root,
            &target_rel,
            file_name,
            content,
        ) {
            Ok(s) => {
                swapped = Some(s);
                Ok(())
            }
            Err(err) => {
                rename_error = Some(err.clone());
                Err(err)
            }
        }
    });
    if let Err(err) = commit_res {
        let Some(swap) = swapped else {
            if let Some(r_err) = rename_error {
                return Err(VisionCommitError::Write(r_err.into()));
            }
            return Err(VisionCommitError::Commit(err));
        };
        if let Err(rollback_error) = rollback_swapped_vision(swap) {
            return Err(VisionCommitError::RollbackFailed {
                commit_error: err,
                rollback_error,
            });
        }
        return Err(VisionCommitError::Commit(err));
    }
    let swap = match swapped {
        Some(s) => s,
        None => {
            match stage_and_swap_vision(
                project_root,
                &canonical_root,
                &target_rel,
                file_name,
                content,
            ) {
                Ok(s) => s,
                Err(err) => return Err(VisionCommitError::Write(err.into())),
            }
        }
    };
    finalize_swapped_vision(swap);

    state.write_seq = state.write_seq.saturating_add(1);
    let rev = compute_vision_rev(state.write_seq, &path, true, content);

    Ok(VisionDocument {
        path,
        exists: true,
        vision: content.to_string(),
        rev,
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

pub fn resolve_start_protected_paths(
    project_root: &Path,
    configured_vision_path: &str,
    base_limits: &FactoryLimits,
) -> Result<Vec<String>, VisionPolicyError> {
    let resolved =
        resolve_project_effective_limits(project_root, configured_vision_path, base_limits)?;
    Ok(
        build_protected_path_policy(Some(&resolved.vision_path), &resolved.effective_limits)
            .policy_paths,
    )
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

#[cfg(test)]
fn evaluate_project_diff_gates(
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

#[cfg(test)]
fn check_project_protected_paths(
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

        let explicit_written = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            Some(DEFAULT_VISION_REL_PATH),
            "# Explicit Configured",
            None,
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
        let written = write_project_vision_conditional(
            &root_fresh,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Created",
            None,
        )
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
        let too_big =
            write_project_vision_conditional(&root, DEFAULT_VISION_REL_PATH, None, &huge, None)
                .expect_err("oversized write must fail");
        assert!(matches!(
            too_big,
            VisionWriteError::Error(VisionError::TooLarge)
        ));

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

        let err_put = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "overwrite",
            None,
        )
        .expect_err("writing through symlinked root vision must fail");
        assert!(matches!(
            err_put,
            VisionWriteError::Error(VisionError::SymlinkRejected(_))
        ));
        assert_eq!(
            fs::read_to_string(&secret).expect("secret intact"),
            "SECRET"
        );

        fs::remove_file(root.join("VISION.md")).expect("remove symlink");
        symlink(&outside, root.join(".agent-flow")).expect("symlink .agent-flow dir");
        let err_dir = read_project_vision(&root, DEFAULT_VISION_REL_PATH)
            .expect_err("symlinked parent dir must fail");
        assert!(matches!(err_dir, VisionError::SymlinkRejected(_)));

        let err_dir_put =
            write_project_vision_conditional(&root, DEFAULT_VISION_REL_PATH, None, "escape", None)
                .expect_err("writing into symlinked parent dir must fail");
        assert!(matches!(
            err_dir_put,
            VisionWriteError::Error(VisionError::SymlinkRejected(_))
        ));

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

    #[test]
    fn start_protected_paths_include_defaults_vision_limits_and_fail_closed() {
        let root = unique_dir("start-protected");
        let base_limits = FactoryLimits {
            protected_paths: vec!["infra/prod/**".to_string(), " ".to_string()],
            ..FactoryLimits::default()
        };
        let without_vision =
            resolve_start_protected_paths(&root, DEFAULT_VISION_REL_PATH, &base_limits)
                .expect("missing vision still yields defaults");
        assert_eq!(
            without_vision,
            vec![
                ".agent-flow/**",
                ".github/**",
                "LICENSE*",
                ".agent-flow/VISION.md",
                "infra/prod/**",
            ]
        );
        fs::create_dir_all(root.join(".agent-flow")).expect("mkdir .agent-flow");
        fs::write(
            root.join(".agent-flow/VISION.md"),
            "# 목표\n- 안전\n\n# 수정 금지 경로\n- auth/**\n- infra/prod/**\n\n## Protected Paths\n- `billing/**`\n",
        )
        .expect("write vision");
        let with_vision =
            resolve_start_protected_paths(&root, DEFAULT_VISION_REL_PATH, &base_limits)
                .expect("resolve with vision");
        assert_eq!(
            with_vision,
            vec![
                ".agent-flow/**",
                ".github/**",
                "LICENSE*",
                ".agent-flow/VISION.md",
                "infra/prod/**",
                "auth/**",
                "billing/**",
            ]
        );
        fs::write(
            root.join(".agent-flow/VISION.md"),
            "# Protected Paths\n- ../escape/**\n",
        )
        .expect("write malformed");
        let err = resolve_start_protected_paths(&root, DEFAULT_VISION_REL_PATH, &base_limits)
            .expect_err("malformed protected rule must fail closed");
        assert!(matches!(err, VisionPolicyError::InvalidProtectedPaths(_)));
        let missing_root = root.join("missing-root");
        assert!(
            resolve_start_protected_paths(&missing_root, DEFAULT_VISION_REL_PATH, &base_limits)
                .is_err()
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

    #[test]
    fn conditional_write_rejects_stale_aba_and_external_disk_edits() {
        let root = unique_dir("conditional-aba");
        let initial = read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("initial read");
        assert!(!initial.exists);
        assert!(initial.rev.starts_with("v1:"));

        let saved_a = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Vision A\n",
            Some(&initial.rev),
        )
        .expect("write A");
        assert!(saved_a.exists);
        assert_ne!(saved_a.rev, initial.rev);

        let conflict_stale = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Vision Stale\n",
            Some(&initial.rev),
        )
        .expect_err("stale rev must conflict");
        assert_eq!(conflict_stale, VisionWriteError::Conflict(saved_a.clone()));
        assert_eq!(
            fs::read_to_string(root.join(".agent-flow/VISION.md")).expect("disk"),
            "# Vision A\n"
        );

        let saved_b = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Vision B\n",
            Some(&saved_a.rev),
        )
        .expect("write B");
        let saved_a_again = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Vision A\n",
            Some(&saved_b.rev),
        )
        .expect("write A again");
        assert_ne!(saved_a_again.rev, saved_a.rev);

        let conflict_aba = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Vision ABA\n",
            Some(&saved_a.rev),
        )
        .expect_err("ABA must conflict");
        assert_eq!(
            conflict_aba,
            VisionWriteError::Conflict(saved_a_again.clone())
        );

        fs::write(root.join(".agent-flow/VISION.md"), "# External Edit\n").expect("external");
        let conflict_ext = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Overwrite External\n",
            Some(&saved_a_again.rev),
        )
        .expect_err("external edit must conflict");
        match conflict_ext {
            VisionWriteError::Conflict(current) => {
                assert_eq!(current.vision, "# External Edit\n");
                assert_ne!(current.rev, saved_a_again.rev);
            }
            other => panic!("expected Conflict, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&root);
    }

    fn assert_no_vision_temp_files(dirs: &[&Path]) {
        for dir in dirs {
            let temps: Vec<_> = fs::read_dir(dir)
                .expect("read dir")
                .filter_map(Result::ok)
                .filter(|e| {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    name.starts_with(".vision.tmp-")
                        || name.starts_with(".vision.backup-")
                        || name.starts_with(".vision.rollback-")
                })
                .collect();
            assert!(
                temps.is_empty(),
                "temp file leaked in {}: {temps:?}",
                dir.display()
            );
        }
    }

    #[test]
    fn conditional_write_with_commit_aborts_before_rename_and_cleans_temp_file() {
        let root = unique_dir("conditional-commit-abort");
        let base = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Initial\n",
            None,
        )
        .expect("initial");

        let err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            Some("VISION.md"),
            "# Should Not Land\n",
            Some(&base.rev),
            |_path, _rename| Err("project_archived"),
        )
        .expect_err("commit rejection must abort rename");
        assert!(matches!(err, VisionCommitError::Commit("project_archived")));

        let after = read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("read after");
        assert_eq!(after.vision, "# Initial\n");
        assert_eq!(after.rev, base.rev);
        assert!(!root.join("VISION.md").exists());
        assert_no_vision_temp_files(&[root.as_path(), root.join(".agent-flow").as_path()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn conditional_write_with_commit_restores_existing_and_removes_new_file_after_rename() {
        let root = unique_dir("conditional-commit-rollback");
        let vision_file = root.join(".agent-flow/VISION.md");
        let base = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Original\n",
            None,
        )
        .expect("initial");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&vision_file, fs::Permissions::from_mode(0o600)).expect("chmod");
        }

        let err_existing = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Overwritten\n",
            Some(&base.rev),
            |_path, rename| {
                rename().expect("rename existing");
                Err("db_commit_failed")
            },
        )
        .expect_err("post-rename commit error must fail");
        assert!(matches!(
            err_existing,
            VisionCommitError::Commit("db_commit_failed")
        ));
        assert_eq!(
            fs::read_to_string(&vision_file).expect("restored"),
            "# Original\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&vision_file)
                    .expect("meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }

        let err_new = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            Some("VISION.md"),
            "# New File\n",
            Some(&base.rev),
            |_path, rename| {
                rename().expect("rename new");
                Err("db_commit_failed")
            },
        )
        .expect_err("post-rename commit error on new file must fail");
        assert!(matches!(
            err_new,
            VisionCommitError::Commit("db_commit_failed")
        ));
        assert!(!root.join("VISION.md").exists());

        assert_no_vision_temp_files(&[root.as_path(), root.join(".agent-flow").as_path()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn conditional_write_with_commit_preserves_oversized_existing_file_without_reading() {
        let root = unique_dir("conditional-commit-oversized");
        let af_dir = root.join(".agent-flow");
        fs::create_dir_all(&af_dir).expect("mkdir");
        let vision_file = af_dir.join("VISION.md");
        let oversized_len = (MAX_VISION_BYTES as usize) + 1024;
        let mut payload = vec![b'X'; oversized_len];
        payload[0..8].copy_from_slice(b"HEADMARK");
        payload[oversized_len - 8..].copy_from_slice(b"TAILMARK");
        fs::write(&vision_file, &payload).expect("write oversized");
        #[cfg(unix)]
        let orig_ino = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&vision_file).expect("orig meta").ino()
        };

        let err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Small Replacement\n",
            None,
            |_path, rename| {
                rename().expect("rename oversized");
                Err("db_commit_failed")
            },
        )
        .expect_err("commit error must roll back oversized target");
        assert!(matches!(err, VisionCommitError::Commit("db_commit_failed")));

        let restored_meta = fs::metadata(&vision_file).expect("restored meta");
        assert_eq!(restored_meta.len(), oversized_len as u64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(restored_meta.ino(), orig_ino);
        }
        let restored = fs::read(&vision_file).expect("read restored oversized");
        assert_eq!(restored, payload);
        assert_no_vision_temp_files(&[root.as_path(), af_dir.as_path()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn conditional_write_with_commit_surfaces_rollback_restore_and_remove_errors() {
        let root = unique_dir("conditional-commit-rollback-err");
        let af_dir = root.join(".agent-flow");
        let vision_file = af_dir.join("VISION.md");
        let base = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Original\n",
            None,
        )
        .expect("initial");

        let restore_err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Replaced\n",
            Some(&base.rev),
            |_path, rename| {
                rename().expect("rename existing");
                fs::remove_file(&vision_file).expect("remove replaced file");
                fs::create_dir(&vision_file).expect("place blocking directory");
                fs::write(vision_file.join("blocker"), b"x").expect("write blocker");
                Err("db_commit_failed")
            },
        )
        .expect_err("failed restore must surface RollbackFailed");
        match restore_err {
            VisionCommitError::RollbackFailed {
                commit_error,
                rollback_error,
            } => {
                assert_eq!(commit_error, "db_commit_failed");
                assert!(
                    rollback_error.contains("failed to restore previous vision file"),
                    "unexpected rollback_error: {rollback_error}"
                );
            }
            other => panic!("expected RollbackFailed, got {other:?}"),
        }
        let backups: Vec<_> = fs::read_dir(&af_dir)
            .expect("read af_dir")
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".vision.backup-")
            })
            .collect();
        assert_eq!(backups.len(), 1, "original backup must remain for recovery");
        assert_eq!(
            fs::read_to_string(backups[0].path()).expect("backup content"),
            "# Original\n"
        );
        fs::remove_dir_all(&vision_file).expect("remove blocking dir");
        fs::remove_file(backups[0].path()).expect("cleanup backup");

        let root_vision = root.join("VISION.md");
        let remove_err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            Some("VISION.md"),
            "# Created\n",
            None,
            |_path, rename| {
                rename().expect("rename new");
                fs::remove_file(&root_vision).expect("remove created file");
                fs::create_dir(&root_vision).expect("place blocking dir");
                Err("db_commit_failed")
            },
        )
        .expect_err("failed removal must surface RollbackFailed");
        match remove_err {
            VisionCommitError::RollbackFailed {
                commit_error,
                rollback_error,
            } => {
                assert_eq!(commit_error, "db_commit_failed");
                assert!(
                    rollback_error.contains("failed to remove newly written vision file"),
                    "unexpected rollback_error: {rollback_error}"
                );
            }
            other => panic!("expected RollbackFailed, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn conditional_write_with_commit_refuses_rollback_on_concurrent_target_replacement() {
        let root = unique_dir("conditional-commit-concurrent-replace");
        let af_dir = root.join(".agent-flow");
        let vision_file = af_dir.join("VISION.md");
        let base = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Original\n",
            None,
        )
        .expect("initial");

        let replace_err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Staged\n",
            Some(&base.rev),
            |_path, rename| {
                rename().expect("rename existing");
                let external_tmp = af_dir.join(".external.tmp");
                fs::write(&external_tmp, "# Concurrent Winner\n").expect("write external");
                fs::rename(&external_tmp, &vision_file).expect("replace target");
                Err("db_commit_failed")
            },
        )
        .expect_err("concurrent replacement must refuse rollback");
        match replace_err {
            VisionCommitError::RollbackFailed {
                commit_error,
                rollback_error,
            } => {
                assert_eq!(commit_error, "db_commit_failed");
                assert!(
                    rollback_error.contains("changed concurrently"),
                    "unexpected rollback_error: {rollback_error}"
                );
            }
            other => panic!("expected RollbackFailed, got {other:?}"),
        }
        assert_eq!(
            fs::read_to_string(&vision_file).expect("winner preserved"),
            "# Concurrent Winner\n"
        );
        let backups: Vec<_> = fs::read_dir(&af_dir)
            .expect("read af_dir")
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".vision.backup-")
            })
            .collect();
        assert_eq!(backups.len(), 1, "original backup must remain for recovery");
        assert_eq!(
            fs::read_to_string(backups[0].path()).expect("backup content"),
            "# Original\n"
        );
        fs::remove_file(backups[0].path()).expect("cleanup backup");

        let root_vision = root.join("VISION.md");
        let new_replace_err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            Some("VISION.md"),
            "# Created Staged\n",
            None,
            |_path, rename| {
                rename().expect("rename new");
                let external_tmp = root.join(".external-root.tmp");
                fs::write(&external_tmp, "# Concurrent New Winner\n").expect("write external");
                fs::rename(&external_tmp, &root_vision).expect("replace new target");
                Err("db_commit_failed")
            },
        )
        .expect_err("concurrent replacement of new file must refuse unlink");
        match new_replace_err {
            VisionCommitError::RollbackFailed {
                commit_error,
                rollback_error,
            } => {
                assert_eq!(commit_error, "db_commit_failed");
                assert!(
                    rollback_error.contains("changed concurrently"),
                    "unexpected rollback_error: {rollback_error}"
                );
            }
            other => panic!("expected RollbackFailed, got {other:?}"),
        }
        assert_eq!(
            fs::read_to_string(&root_vision).expect("new winner preserved"),
            "# Concurrent New Winner\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(all(unix, any(target_vendor = "apple", target_os = "linux")))]
    #[test]
    fn post_precheck_race_window_preserves_concurrent_target_for_exchange_and_noreplace() {
        use std::os::unix::fs::MetadataExt;

        let root = unique_dir("conditional-commit-post-precheck-race");
        let af_dir = root.join(".agent-flow");
        fs::create_dir_all(&af_dir).expect("mkdir");
        let vision_file = af_dir.join("VISION.md");
        fs::write(&vision_file, "# Original\n").expect("seed original");
        let canonical_root = validate_project_root(&root).expect("canonical root");
        let target_rel = validate_relative_vision_path(DEFAULT_VISION_REL_PATH).expect("rel");
        let file_name = target_rel.file_name().expect("file name");

        let swap_existing = stage_and_swap_vision(
            &root,
            &canonical_root,
            &target_rel,
            file_name,
            "# Staged Existing\n",
        )
        .expect("stage existing");
        let backup_name = swap_existing
            .backup_name
            .clone()
            .expect("backup must exist");
        let external_tmp = af_dir.join(".external.tmp");
        fs::write(&external_tmp, "# Concurrent Winner\n").expect("write external");
        let winner_ino = fs::metadata(&external_tmp).expect("winner meta").ino();
        fs::rename(&external_tmp, &vision_file).expect("replace target");

        let exchange_err = rollback_existing_atomic(&swap_existing, &backup_name)
            .expect_err("post-precheck race must fail closed");
        assert!(
            exchange_err.contains("changed concurrently"),
            "unexpected error: {exchange_err}"
        );
        assert_eq!(
            fs::read_to_string(&vision_file).expect("winner preserved"),
            "# Concurrent Winner\n"
        );
        assert_eq!(
            fs::metadata(&vision_file).expect("winner meta").ino(),
            winner_ino
        );
        let backup_path = af_dir.join(&backup_name);
        assert_eq!(
            fs::read_to_string(&backup_path).expect("backup intact"),
            "# Original\n"
        );
        fs::remove_file(&backup_path).expect("cleanup backup");

        let new_rel = validate_allowed_vision_override_path("VISION.md").expect("new rel");
        let new_name = new_rel.file_name().expect("new file name");
        let root_vision = root.join("VISION.md");
        let swap_new =
            stage_and_swap_vision(&root, &canonical_root, &new_rel, new_name, "# Staged New\n")
                .expect("stage new");
        assert!(swap_new.backup_name.is_none());
        let external_new_tmp = root.join(".external-new.tmp");
        fs::write(&external_new_tmp, "# Concurrent New Winner\n").expect("write external new");
        let new_winner_ino = fs::metadata(&external_new_tmp)
            .expect("new winner meta")
            .ino();
        fs::rename(&external_new_tmp, &root_vision).expect("replace new target");

        let noreplace_err =
            rollback_new_atomic(&swap_new).expect_err("post-precheck new race must fail closed");
        assert!(
            noreplace_err.contains("changed concurrently"),
            "unexpected error: {noreplace_err}"
        );
        assert_eq!(
            fs::read_to_string(&root_vision).expect("new winner preserved"),
            "# Concurrent New Winner\n"
        );
        assert_eq!(
            fs::metadata(&root_vision).expect("new winner meta").ino(),
            new_winner_ino
        );
        assert_no_vision_temp_files(&[root.as_path(), af_dir.as_path()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(all(unix, any(target_vendor = "apple", target_os = "linux")))]
    #[test]
    fn rollback_double_exchange_race_preserves_original_backup_and_concurrent_file() {
        use std::os::unix::fs::MetadataExt;

        let root = unique_dir("rollback-double-exchange-race");
        let af_dir = root.join(".agent-flow");
        fs::create_dir_all(&af_dir).expect("mkdir");
        let vision_file = af_dir.join("VISION.md");
        fs::write(&vision_file, "# Original\n").expect("seed original");
        let orig_ino = fs::metadata(&vision_file).expect("orig meta").ino();
        let canonical_root = validate_project_root(&root).expect("canonical root");
        let target_rel = validate_relative_vision_path(DEFAULT_VISION_REL_PATH).expect("rel");
        let file_name = target_rel.file_name().expect("file name");

        let swap_early = stage_and_swap_vision(
            &root,
            &canonical_root,
            &target_rel,
            file_name,
            "# Staged Early\n",
        )
        .expect("stage early");
        let backup_early = swap_early.backup_name.clone().expect("backup early");
        let w1_tmp = af_dir.join(".w1-early.tmp");
        fs::write(&w1_tmp, "# Concurrent Winner 1\n").expect("write w1");
        let w1_ino = fs::metadata(&w1_tmp).expect("w1 meta").ino();
        fs::rename(&w1_tmp, &vision_file).expect("replace target with w1");
        let w2_tmp = af_dir.join(".w2-early.tmp");
        fs::write(&w2_tmp, "# Concurrent Winner 2\n").expect("write w2");
        let w2_ino = fs::metadata(&w2_tmp).expect("w2 meta").ino();

        let early_err = rollback_existing_atomic_with_hooks(
            &swap_early,
            &backup_early,
            || {
                fs::rename(&w2_tmp, &vision_file).expect("replace target with w2 before check");
            },
            || {},
        )
        .expect_err("double race before target check must fail closed");
        assert!(
            early_err.contains("changed concurrently before and during rollback"),
            "unexpected error: {early_err}"
        );
        assert!(
            early_err.contains("displaced concurrent file preserved at"),
            "unexpected error: {early_err}"
        );
        assert!(
            early_err.contains("backup preserved at"),
            "unexpected error: {early_err}"
        );
        assert_eq!(
            fs::read_to_string(&vision_file).expect("w2 stays on target"),
            "# Concurrent Winner 2\n"
        );
        assert_eq!(fs::metadata(&vision_file).expect("w2 meta").ino(), w2_ino);
        let backup_early_path = af_dir.join(&backup_early);
        assert_eq!(
            fs::read_to_string(&backup_early_path).expect("backup preserved"),
            "# Original\n"
        );
        assert_eq!(
            fs::metadata(&backup_early_path).expect("backup meta").ino(),
            orig_ino
        );
        let rollback_links: Vec<_> = fs::read_dir(&af_dir)
            .expect("read af_dir")
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".vision.rollback-")
            })
            .collect();
        assert_eq!(
            rollback_links.len(),
            1,
            "w1 must be preserved in rollback link"
        );
        assert_eq!(
            fs::read_to_string(rollback_links[0].path()).expect("w1 preserved"),
            "# Concurrent Winner 1\n"
        );
        assert_eq!(
            fs::metadata(rollback_links[0].path())
                .expect("w1 meta")
                .ino(),
            w1_ino
        );
        fs::remove_file(rollback_links[0].path()).expect("cleanup rollback link");
        fs::remove_file(&backup_early_path).expect("cleanup backup");

        fs::write(&vision_file, "# Original 2\n").expect("reseed original");
        let orig2_ino = fs::metadata(&vision_file).expect("orig2 meta").ino();
        let swap_late = stage_and_swap_vision(
            &root,
            &canonical_root,
            &target_rel,
            file_name,
            "# Staged Late\n",
        )
        .expect("stage late");
        let backup_late = swap_late.backup_name.clone().expect("backup late");
        let late_w1_tmp = af_dir.join(".w1-late.tmp");
        fs::write(&late_w1_tmp, "# Late Winner 1\n").expect("write late w1");
        let late_w1_ino = fs::metadata(&late_w1_tmp).expect("late w1 meta").ino();
        fs::rename(&late_w1_tmp, &vision_file).expect("replace target with late w1");
        let late_w2_tmp = af_dir.join(".w2-late.tmp");
        fs::write(&late_w2_tmp, "# Late Winner 2\n").expect("write late w2");
        let late_w2_ino = fs::metadata(&late_w2_tmp).expect("late w2 meta").ino();

        let late_err = rollback_existing_atomic_with_hooks(
            &swap_late,
            &backup_late,
            || {},
            || {
                fs::rename(&late_w2_tmp, &vision_file)
                    .expect("replace target with late w2 before second exchange");
            },
        )
        .expect_err("double race before second exchange must fail closed");
        assert!(
            late_err.contains("changed concurrently again during rollback"),
            "unexpected error: {late_err}"
        );
        assert!(
            late_err.contains("displaced concurrent file preserved at"),
            "unexpected error: {late_err}"
        );
        assert!(
            late_err.contains("backup preserved at"),
            "unexpected error: {late_err}"
        );
        assert_eq!(
            fs::read_to_string(&vision_file).expect("late w1 on target"),
            "# Late Winner 1\n"
        );
        assert_eq!(
            fs::metadata(&vision_file).expect("late w1 meta").ino(),
            late_w1_ino
        );
        let backup_late_path = af_dir.join(&backup_late);
        assert_eq!(
            fs::read_to_string(&backup_late_path).expect("backup intact"),
            "# Original 2\n"
        );
        assert_eq!(
            fs::metadata(&backup_late_path).expect("backup meta").ino(),
            orig2_ino
        );
        let late_links: Vec<_> = fs::read_dir(&af_dir)
            .expect("read af_dir")
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".vision.rollback-")
            })
            .collect();
        assert_eq!(
            late_links.len(),
            1,
            "late w2 must be preserved in rollback link"
        );
        assert_eq!(
            fs::read_to_string(late_links[0].path()).expect("late w2 preserved"),
            "# Late Winner 2\n"
        );
        assert_eq!(
            fs::metadata(late_links[0].path())
                .expect("late w2 meta")
                .ino(),
            late_w2_ino
        );
        fs::remove_file(late_links[0].path()).expect("cleanup late rollback link");
        fs::remove_file(&backup_late_path).expect("cleanup late backup");
        assert_no_vision_temp_files(&[root.as_path(), af_dir.as_path()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn conditional_write_with_commit_performs_zero_disk_writes_when_rejected_before_rename() {
        let root = unique_dir("conditional-commit-zero-writes");
        let err = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Should Never Touch Disk\n",
            None,
            |_path, _rename| {
                assert!(
                    !root.join(".agent-flow").exists(),
                    ".agent-flow must not be created before rename"
                );
                Err("project_archived")
            },
        )
        .expect_err("rejected commit must abort before any disk mutation");
        assert!(matches!(err, VisionCommitError::Commit("project_archived")));
        assert!(!root.join(".agent-flow").exists());
        let entries: Vec<_> = fs::read_dir(&root)
            .expect("read root")
            .filter_map(Result::ok)
            .collect();
        assert!(entries.is_empty(), "expected zero entries, got {entries:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn conditional_write_with_commit_happy_path_replaces_file_and_cleans_backup() {
        let root = unique_dir("conditional-commit-happy");
        let vision_file = root.join(".agent-flow/VISION.md");
        let base = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Before\n",
            None,
        )
        .expect("initial");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&vision_file, fs::Permissions::from_mode(0o600)).expect("chmod");
        }

        let updated = write_project_vision_conditional_with_commit(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# After\n",
            Some(&base.rev),
            |_path, rename| {
                rename().expect("rename");
                Ok::<(), &str>(())
            },
        )
        .expect("happy path");
        assert!(updated.exists);
        assert_eq!(updated.vision, "# After\n");
        assert_ne!(updated.rev, base.rev);
        assert_eq!(fs::read_to_string(&vision_file).expect("read"), "# After\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&vision_file)
                    .expect("meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        assert_no_vision_temp_files(&[root.as_path(), root.join(".agent-flow").as_path()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn conditional_write_accepts_exactly_one_concurrent_contender() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let root = unique_dir("conditional-race");
        let initial = read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("initial");
        let base = write_project_vision_conditional(
            &root,
            DEFAULT_VISION_REL_PATH,
            None,
            "# Base\n",
            Some(&initial.rev),
        )
        .expect("seed base");

        let contenders = 12usize;
        let barrier = Arc::new(Barrier::new(contenders));
        let handles: Vec<_> = (0..contenders)
            .map(|idx| {
                let dir = root.clone();
                let expected = base.rev.clone();
                let gate = Arc::clone(&barrier);
                thread::spawn(move || {
                    let text = format!("# Contender {idx}\n");
                    gate.wait();
                    write_project_vision_conditional(
                        &dir,
                        DEFAULT_VISION_REL_PATH,
                        None,
                        &text,
                        Some(&expected),
                    )
                })
            })
            .collect();

        let mut winners = Vec::new();
        let mut conflicts = Vec::new();
        for handle in handles {
            match handle.join().expect("thread join") {
                Ok(doc) => winners.push(doc),
                Err(VisionWriteError::Conflict(current)) => conflicts.push(current),
                Err(other) => panic!("unexpected write error: {other:?}"),
            }
        }
        assert_eq!(winners.len(), 1);
        assert_eq!(conflicts.len(), contenders - 1);
        let winner = &winners[0];
        for current in &conflicts {
            assert_eq!(current.vision, winner.vision);
            assert_eq!(current.rev, winner.rev);
        }
        let final_doc = read_project_vision(&root, DEFAULT_VISION_REL_PATH).expect("final read");
        assert_eq!(final_doc, *winner);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_if_match_rev_validates_strictly() {
        assert_eq!(
            parse_if_match_rev("\"v1:abc:1:1:deadbeef\"").expect("quoted"),
            "v1:abc:1:1:deadbeef"
        );
        assert_eq!(
            parse_if_match_rev("v1:abc:1:1:deadbeef").expect("unquoted"),
            "v1:abc:1:1:deadbeef"
        );
        for bad in [
            "",
            "   ",
            "*",
            "\"*\"",
            "W/\"v1:a\"",
            "\"a\", \"b\"",
            "\"unclosed",
        ] {
            assert!(
                parse_if_match_rev(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }
}
