use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::SkillBundleError;
use crate::store::paths::validate_rel_path;
use crate::store::{MAX_FILES, MAX_TEXT_FILE_BYTES, MAX_TOTAL_BYTES};

pub const MAX_DESK_SKILL_MD_BYTES: u64 = 64 * 1024;
const MAX_SKILL_TREE_DEPTH: usize = 16;
const FORBIDDEN_PATH_SEGMENTS: &[&str] = &[".git", ".agent-flow", "agent-flow"];

/// Opens a regular file relative to `root` without following symlinks at any segment.
pub fn read_regular_file_no_follow(
    root: &Path,
    rel_path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, SkillBundleError> {
    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.contains('\\')
        || rel_path.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative path: {rel_path}"),
        ));
    }

    let root_meta = fs::symlink_metadata(root)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!("Root directory is invalid or a symlink: {}", root.display()),
        ));
    }

    let mut cur = root.to_path_buf();
    let segments: Vec<&str> = rel_path.split('/').collect();
    for (idx, seg) in segments.iter().enumerate() {
        if seg.is_empty()
            || *seg == "."
            || *seg == ".."
            || FORBIDDEN_PATH_SEGMENTS
                .iter()
                .any(|f| seg.eq_ignore_ascii_case(f))
        {
            return Err(SkillBundleError::rejected(
                "path_escape",
                format!("Forbidden path segment '{seg}' in {rel_path}"),
            ));
        }
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur)?;
        if meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected at path segment: {}", cur.display()),
            ));
        }
        let is_last = idx + 1 == segments.len();
        if is_last {
            if !meta.file_type().is_file() {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Target is not a regular file: {}", cur.display()),
                ));
            }
        } else if !meta.file_type().is_dir() {
            return Err(SkillBundleError::rejected(
                "not_a_directory",
                format!("Intermediate segment is not a directory: {}", cur.display()),
            ));
        }
    }

    read_opened_regular_no_follow(&cur, max_bytes)
}

fn is_disallowed_entry_name(name: &str) -> bool {
    name.is_empty()
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || FORBIDDEN_PATH_SEGMENTS
            .iter()
            .any(|f| name.eq_ignore_ascii_case(f))
}

#[cfg(not(unix))]
fn collect_desk_skill_tree_no_follow(
    dir: &Path,
    prefix: &str,
    depth: usize,
    total_bytes: &mut u64,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), SkillBundleError> {
    if depth > MAX_SKILL_TREE_DEPTH {
        return Err(SkillBundleError::rejected(
            "nesting_too_deep",
            "Skill directory nesting exceeds maximum depth",
        ));
    }
    let _ = open_dir_no_follow(dir)?;
    let mut entries = Vec::new();
    for entry_res in fs::read_dir(dir)? {
        entries.push(entry_res?);
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            return Err(SkillBundleError::rejected(
                "unexpected_skill_files",
                format!("Non-UTF-8 file name in desk skill release: {name_os:?}"),
            ));
        };
        if is_disallowed_entry_name(name) {
            return Err(SkillBundleError::rejected(
                "unexpected_skill_files",
                format!("Disallowed entry '{name}' in desk skill release"),
            ));
        }
        let child = dir.join(name);
        let meta = fs::symlink_metadata(&child)?;
        if meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!(
                    "Symlink rejected in desk skill release: {}",
                    child.display()
                ),
            ));
        }
        let rel = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        if meta.file_type().is_dir() {
            collect_desk_skill_tree_no_follow(&child, &rel, depth + 1, total_bytes, out)?;
        } else if meta.file_type().is_file() {
            if out.len() >= MAX_FILES {
                return Err(SkillBundleError::rejected(
                    "too_many_files",
                    format!("Nara skill release exceeds {MAX_FILES} files"),
                ));
            }
            let max_for_file = if rel == "SKILL.md" {
                MAX_DESK_SKILL_MD_BYTES
            } else {
                MAX_TEXT_FILE_BYTES
            };
            let bytes = read_opened_regular_no_follow(&child, max_for_file)?;
            *total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if *total_bytes > MAX_TOTAL_BYTES {
                return Err(SkillBundleError::rejected(
                    "release_too_large",
                    format!("Nara skill release exceeds {MAX_TOTAL_BYTES} bytes"),
                ));
            }
            out.push((rel, bytes));
        } else {
            return Err(SkillBundleError::rejected(
                "non_regular_file",
                format!(
                    "Non-regular file in desk skill release: {}",
                    child.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Reads all regular files in a skill release directory without following symlinks at any level.
pub fn read_desk_skill_dir_tree_no_follow(
    dir: &Path,
) -> Result<Vec<(String, Vec<u8>)>, SkillBundleError> {
    let mut total_bytes = 0u64;
    let mut out = Vec::new();
    #[cfg(unix)]
    {
        let fd = open_dir_fd_no_follow(dir)?;
        collect_desk_skill_fd_no_follow(fd, "", 0, &mut total_bytes, &mut out)?;
    }
    #[cfg(not(unix))]
    {
        let dir_meta = fs::symlink_metadata(dir)?;
        if dir_meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Skill directory cannot be a symlink: {}", dir.display()),
            ));
        }
        if !dir_meta.file_type().is_dir() {
            return Err(SkillBundleError::rejected(
                "not_a_directory",
                format!("Skill path is not a directory: {}", dir.display()),
            ));
        }
        collect_desk_skill_tree_no_follow(dir, "", 0, &mut total_bytes, &mut out)?;
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Walks `rel_dir` under `repo_root` checking every component for symlinks and reads all regular files in the release tree.
pub fn read_desk_skill_tree_no_follow(
    repo_root: &Path,
    rel_dir: &str,
) -> Result<Vec<(String, Vec<u8>)>, SkillBundleError> {
    let target = walk_dir_no_follow_steps(repo_root, rel_dir, true, false)?;
    read_desk_skill_dir_tree_no_follow(&target)
}

#[cfg(unix)]
fn open_dir_fd_no_follow(dir: &Path) -> Result<rustix::fd::OwnedFd, SkillBundleError> {
    use rustix::fs::{Mode, OFlags};

    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::open(dir, flags, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(errno) => {
            if errno == rustix::io::Errno::LOOP {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Skill directory cannot be a symlink: {}", dir.display()),
                ));
            }
            match fs::symlink_metadata(dir) {
                Ok(meta) if meta.file_type().is_symlink() => Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Skill directory cannot be a symlink: {}", dir.display()),
                )),
                Ok(meta) if !meta.file_type().is_dir() => Err(SkillBundleError::rejected(
                    "not_a_directory",
                    format!("Skill path is not a directory: {}", dir.display()),
                )),
                _ => Err(SkillBundleError::Io(std::io::Error::from(errno))),
            }
        }
    }
}

#[cfg(unix)]
fn open_child_at_no_follow(
    parent: &rustix::fd::OwnedFd,
    name: &std::ffi::CStr,
    is_dir: bool,
    display_label: &str,
) -> Result<rustix::fd::OwnedFd, SkillBundleError> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};

    let base_flags = if is_dir {
        OFlags::DIRECTORY
    } else {
        OFlags::NONBLOCK
    };
    let flags = base_flags | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match openat(parent, name, flags, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(errno) => {
            if errno == rustix::io::Errno::LOOP {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Symlink rejected in desk skill release: {display_label}"),
                ));
            }
            if let Ok(st) = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
                let ftype = FileType::from_raw_mode(st.st_mode);
                if ftype == FileType::Symlink {
                    return Err(SkillBundleError::rejected(
                        "symlink_rejected",
                        format!("Symlink rejected in desk skill release: {display_label}"),
                    ));
                }
                if is_dir && ftype != FileType::Directory {
                    return Err(SkillBundleError::rejected(
                        "not_a_directory",
                        format!("Path segment is not a directory: {display_label}"),
                    ));
                }
                if !is_dir && ftype != FileType::RegularFile {
                    return Err(SkillBundleError::rejected(
                        "non_regular_file",
                        format!("Non-regular file in desk skill release: {display_label}"),
                    ));
                }
            }
            Err(SkillBundleError::Io(std::io::Error::from(errno)))
        }
    }
}

#[cfg(unix)]
fn dup_dir_fd_cloexec(fd: &rustix::fd::OwnedFd) -> Result<rustix::fd::OwnedFd, SkillBundleError> {
    rustix::io::fcntl_dupfd_cloexec(fd, 0)
        .map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))
}

#[cfg(unix)]
fn collect_desk_skill_fd_no_follow(
    fd: rustix::fd::OwnedFd,
    prefix: &str,
    depth: usize,
    total_bytes: &mut u64,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), SkillBundleError> {
    use rustix::fs::{AtFlags, Dir, FileType, statat};

    if depth > MAX_SKILL_TREE_DEPTH {
        return Err(SkillBundleError::rejected(
            "nesting_too_deep",
            "Skill directory nesting exceeds maximum depth",
        ));
    }
    let dup_fd = dup_dir_fd_cloexec(&fd)?;
    let mut dir =
        Dir::new(dup_fd).map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
    let mut entries = Vec::new();
    while let Some(entry_res) = dir.read() {
        let entry = entry_res.map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
        let raw = entry.file_name().to_bytes();
        if raw == b"." || raw == b".." {
            continue;
        }
        let mut kind = entry.file_type();
        if kind == FileType::Unknown {
            let st = statat(&fd, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
            kind = FileType::from_raw_mode(st.st_mode);
        }
        entries.push((entry.file_name().to_owned(), kind));
    }
    drop(dir);
    if entries.len() > 1 {
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    }

    for (cname, kind) in entries {
        let Ok(name) = cname.to_str() else {
            return Err(SkillBundleError::rejected(
                "unexpected_skill_files",
                format!("Non-UTF-8 file name in desk skill release: {cname:?}"),
            ));
        };
        if is_disallowed_entry_name(name) {
            return Err(SkillBundleError::rejected(
                "unexpected_skill_files",
                format!("Disallowed entry '{name}' in desk skill release"),
            ));
        }
        if kind == FileType::Symlink {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected in desk skill release: {name}"),
            ));
        }
        let rel = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        match kind {
            FileType::Directory => {
                if depth + 1 > MAX_SKILL_TREE_DEPTH {
                    return Err(SkillBundleError::rejected(
                        "nesting_too_deep",
                        "Skill directory nesting exceeds maximum depth",
                    ));
                }
                let child_fd = open_child_at_no_follow(&fd, &cname, true, &rel)?;
                collect_desk_skill_fd_no_follow(child_fd, &rel, depth + 1, total_bytes, out)?;
            }
            FileType::RegularFile => {
                if out.len() >= MAX_FILES {
                    return Err(SkillBundleError::rejected(
                        "too_many_files",
                        format!("Nara skill release exceeds {MAX_FILES} files"),
                    ));
                }
                let max_for_file = if rel == "SKILL.md" {
                    MAX_DESK_SKILL_MD_BYTES
                } else {
                    MAX_TEXT_FILE_BYTES
                };
                let child_fd = open_child_at_no_follow(&fd, &cname, false, &rel)?;
                let file = File::from(child_fd);
                let meta = file.metadata()?;
                if meta.file_type().is_symlink() {
                    return Err(SkillBundleError::rejected(
                        "symlink_rejected",
                        format!("Symlink rejected in desk skill release: {rel}"),
                    ));
                }
                if !meta.file_type().is_file() {
                    return Err(SkillBundleError::rejected(
                        "non_regular_file",
                        format!("Non-regular file in desk skill release: {rel}"),
                    ));
                }
                if meta.len() > max_for_file {
                    return Err(SkillBundleError::rejected(
                        "file_too_large",
                        format!("File exceeds {max_for_file} bytes: {rel}"),
                    ));
                }
                let bytes =
                    read_bounded_with_hint(file, meta.len(), max_for_file, Path::new(&rel))?;
                *total_bytes = total_bytes.saturating_add(bytes.len() as u64);
                if *total_bytes > MAX_TOTAL_BYTES {
                    return Err(SkillBundleError::rejected(
                        "release_too_large",
                        format!("Nara skill release exceeds {MAX_TOTAL_BYTES} bytes"),
                    ));
                }
                out.push((rel, bytes));
            }
            _ => {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Non-regular file in desk skill release: {rel}"),
                ));
            }
        }
    }
    Ok(())
}

pub fn assert_desk_skill_dir_absent_no_follow(
    repo_root: &Path,
    rel_dir: &str,
) -> Result<(), SkillBundleError> {
    if rel_dir.is_empty()
        || rel_dir.starts_with('/')
        || rel_dir.contains('\\')
        || rel_dir.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative directory: {rel_dir}"),
        ));
    }
    let root_meta = fs::symlink_metadata(repo_root)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!(
                "Base directory is invalid or a symlink: {}",
                repo_root.display()
            ),
        ));
    }
    let segments: Vec<&str> = rel_dir.split('/').collect();
    for seg in &segments {
        let forbidden = FORBIDDEN_PATH_SEGMENTS
            .iter()
            .any(|f| seg.eq_ignore_ascii_case(f));
        if seg.is_empty() || *seg == "." || *seg == ".." || forbidden {
            return Err(SkillBundleError::rejected(
                "path_escape",
                format!("Forbidden path segment '{seg}' in {rel_dir}"),
            ));
        }
    }
    let mut cur = repo_root.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let is_last = idx + 1 == segments.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_last {
                    return Err(SkillBundleError::rejected(
                        "purged_release_present_on_disk",
                        format!(
                            "Purged release path must not exist on disk: {}",
                            cur.display()
                        ),
                    ));
                }
                if meta.file_type().is_symlink() {
                    return Err(SkillBundleError::rejected(
                        "symlink_rejected",
                        format!("Symlink rejected at path segment: {}", cur.display()),
                    ));
                }
                if !meta.file_type().is_dir() {
                    return Err(SkillBundleError::rejected(
                        "not_a_directory",
                        format!("Path segment is not a directory: {}", cur.display()),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

/// Walks an existing relative directory path under `base`, refusing symlinks at every segment.
pub fn walk_existing_dir_no_follow(
    base: &Path,
    rel_dir: &str,
    reject_forbidden_segments: bool,
) -> Result<PathBuf, SkillBundleError> {
    walk_dir_no_follow_steps(base, rel_dir, reject_forbidden_segments, true)
}

fn walk_dir_no_follow_steps(
    base: &Path,
    rel_dir: &str,
    reject_forbidden_segments: bool,
    check_last: bool,
) -> Result<PathBuf, SkillBundleError> {
    if rel_dir.is_empty()
        || rel_dir.starts_with('/')
        || rel_dir.contains('\\')
        || rel_dir.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative directory: {rel_dir}"),
        ));
    }
    let root_meta = fs::symlink_metadata(base)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!("Base directory is invalid or a symlink: {}", base.display()),
        ));
    }
    let mut cur = base.to_path_buf();
    let mut segments = rel_dir.split('/').peekable();
    while let Some(seg) = segments.next() {
        let forbidden = reject_forbidden_segments
            && FORBIDDEN_PATH_SEGMENTS
                .iter()
                .any(|f| seg.eq_ignore_ascii_case(f));
        if seg.is_empty() || seg == "." || seg == ".." || forbidden {
            return Err(SkillBundleError::rejected(
                "path_escape",
                format!("Forbidden path segment '{seg}' in {rel_dir}"),
            ));
        }
        cur.push(seg);
        let is_last = segments.peek().is_none();
        if is_last && !check_last {
            continue;
        }
        let meta = fs::symlink_metadata(&cur)?;
        if meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected at path segment: {}", cur.display()),
            ));
        }
        if !meta.file_type().is_dir() {
            return Err(SkillBundleError::rejected(
                "not_a_directory",
                format!("Path segment is not a directory: {}", cur.display()),
            ));
        }
    }
    Ok(cur)
}

/// Ensures every directory segment of `rel_dir` under `base` exists without following symlinks.
pub fn ensure_dir_chain_no_follow(base: &Path, rel_dir: &str) -> Result<PathBuf, SkillBundleError> {
    if rel_dir.is_empty()
        || rel_dir.starts_with('/')
        || rel_dir.contains('\\')
        || rel_dir.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative directory: {rel_dir}"),
        ));
    }
    let root_meta = fs::symlink_metadata(base)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!("Base directory is invalid or a symlink: {}", base.display()),
        ));
    }
    let mut cur = base.to_path_buf();
    for seg in rel_dir.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(SkillBundleError::rejected(
                "path_escape",
                format!("Unsafe directory segment '{seg}' in {rel_dir}"),
            ));
        }
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(SkillBundleError::rejected(
                        "symlink_rejected",
                        format!("Symlink rejected at directory: {}", cur.display()),
                    ));
                }
                if !meta.file_type().is_dir() {
                    return Err(SkillBundleError::rejected(
                        "not_a_directory",
                        format!("Path segment is not a directory: {}", cur.display()),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur)?;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(cur)
}

/// Writes `bytes` to `rel_path` under `skill_dir`, refusing symlinks at any parent or leaf segment.
pub fn write_skill_file_no_follow(
    skill_dir: &Path,
    rel_path: &str,
    bytes: &[u8],
) -> Result<PathBuf, SkillBundleError> {
    validate_rel_path(rel_path)?;
    let root_meta = fs::symlink_metadata(skill_dir)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!(
                "Skill directory is invalid or a symlink: {}",
                skill_dir.display()
            ),
        ));
    }
    let segments: Vec<&str> = rel_path.split('/').collect();
    let parent_dir = if segments.len() > 1 {
        ensure_dir_chain_no_follow(skill_dir, &segments[..segments.len() - 1].join("/"))?
    } else {
        skill_dir.to_path_buf()
    };
    let target = parent_dir.join(segments[segments.len() - 1]);
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected at target file: {}", target.display()),
            ));
        }
        if !meta.file_type().is_file() {
            return Err(SkillBundleError::rejected(
                "non_regular_file",
                format!("Target path is not a regular file: {}", target.display()),
            ));
        }
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = match opts.open(&target) {
        Ok(f) => f,
        Err(err) => {
            if fs::symlink_metadata(&target)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Symlink rejected at target file: {}", target.display()),
                ));
            }
            return Err(err.into());
        }
    };
    std::io::Write::write_all(&mut file, bytes)?;
    Ok(target)
}

#[cfg(windows)]
const WINDOWS_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
#[cfg(windows)]
const WINDOWS_BACKUP_SEMANTICS: u32 = 0x0200_0000;

fn no_follow_options(directory: bool) -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = if directory {
            libc::O_NOFOLLOW | libc::O_DIRECTORY
        } else {
            libc::O_NOFOLLOW
        };
        opts.custom_flags(flags);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let flags = if directory {
            WINDOWS_OPEN_REPARSE_POINT | WINDOWS_BACKUP_SEMANTICS
        } else {
            WINDOWS_OPEN_REPARSE_POINT
        };
        opts.custom_flags(flags);
    }
    #[cfg(not(any(unix, windows)))]
    let _ = directory;
    opts
}

fn open_no_follow(path: &Path, directory: bool) -> Result<(File, fs::Metadata), SkillBundleError> {
    let file = match no_follow_options(directory).open(path) {
        Ok(file) => file,
        Err(err) => {
            let swapped_for_symlink = fs::symlink_metadata(path)
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(false);
            if swapped_for_symlink {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Symlink rejected: {}", path.display()),
                ));
            }
            return Err(err.into());
        }
    };
    let meta = file.metadata()?;
    if meta.file_type().is_symlink() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!("Symlink rejected: {}", path.display()),
        ));
    }
    let kind_ok = if directory {
        meta.file_type().is_dir()
    } else {
        meta.file_type().is_file()
    };
    if !kind_ok {
        return Err(SkillBundleError::rejected(
            if directory {
                "not_a_directory"
            } else {
                "non_regular_file"
            },
            format!("Opened path has the wrong file type: {}", path.display()),
        ));
    }
    Ok((file, meta))
}

pub enum NoFollowTarget {
    File(File, fs::Metadata),
    Dir(Vec<(String, bool, u64, u128)>),
    Missing,
}

#[cfg(unix)]
fn collect_dir_entries_from_fd(
    dir_fd: &rustix::fd::OwnedFd,
    max_entries: usize,
) -> Result<Vec<(String, bool, u64, u128)>, SkillBundleError> {
    use rustix::fs::{AtFlags, Dir, FileType, statat};

    let dup_fd = dup_dir_fd_cloexec(dir_fd)?;
    let reader = Dir::read_from(dup_fd).map_err(|e| SkillBundleError::Io(e.into()))?;
    let mut entries = Vec::new();
    for item in reader {
        let entry = item.map_err(|e| SkillBundleError::Io(e.into()))?;
        let name_bytes = entry.file_name().to_bytes();
        if name_bytes == b"." || name_bytes == b".." {
            continue;
        }
        let Ok(st) = statat(dir_fd, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) else {
            continue;
        };
        let ftype = FileType::from_raw_mode(st.st_mode);
        if ftype == FileType::Symlink {
            continue;
        }
        let is_dir = ftype == FileType::Directory;
        let is_file = ftype == FileType::RegularFile;
        if !is_dir && !is_file {
            continue;
        }
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        let len = if is_file {
            u64::try_from(st.st_size).unwrap_or(0)
        } else {
            0
        };
        let mtime_ms = u128::try_from(st.st_mtime)
            .unwrap_or(0)
            .saturating_mul(1_000)
            .saturating_add(u128::try_from(st.st_mtime_nsec).unwrap_or(0) / 1_000_000);
        entries.push((name, is_dir, len, mtime_ms));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.truncate(max_entries);
    Ok(entries)
}

#[cfg(unix)]
pub fn inspect_contained_target_no_follow(
    root: &Path,
    rel_path: &str,
    max_dir_entries: usize,
) -> Result<NoFollowTarget, SkillBundleError> {
    use rustix::fs::{AtFlags, FileType, statat};

    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.contains('\\')
        || rel_path.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative path: {rel_path}"),
        ));
    }
    let segments: Vec<&str> = rel_path.split('/').collect();
    if segments
        .iter()
        .any(|s| s.is_empty() || *s == "." || *s == "..")
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative path: {rel_path}"),
        ));
    }

    let mut cur_fd = open_dir_fd_no_follow(root)?;
    for (idx, seg) in segments.iter().enumerate() {
        let c_name = std::ffi::CString::new(*seg).map_err(|_| {
            SkillBundleError::rejected("path_escape", format!("Invalid segment: {seg}"))
        })?;
        let is_last = idx + 1 == segments.len();
        if !is_last {
            match open_child_at_no_follow(&cur_fd, &c_name, true, rel_path) {
                Ok(fd) => cur_fd = fd,
                Err(SkillBundleError::Io(ref err))
                    if err.kind() == std::io::ErrorKind::NotFound =>
                {
                    return Ok(NoFollowTarget::Missing);
                }
                Err(err) => return Err(err),
            }
            continue;
        }
        let st = match statat(&cur_fd, &c_name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(s) => s,
            Err(rustix::io::Errno::NOENT) => return Ok(NoFollowTarget::Missing),
            Err(errno) => return Err(SkillBundleError::Io(std::io::Error::from(errno))),
        };
        let ftype = FileType::from_raw_mode(st.st_mode);
        if ftype == FileType::Symlink {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected: {rel_path}"),
            ));
        }
        if ftype == FileType::Directory {
            let dir_fd = open_child_at_no_follow(&cur_fd, &c_name, true, rel_path)?;
            let entries = collect_dir_entries_from_fd(&dir_fd, max_dir_entries)?;
            return Ok(NoFollowTarget::Dir(entries));
        }
        if ftype == FileType::RegularFile {
            let file_fd = open_child_at_no_follow(&cur_fd, &c_name, false, rel_path)?;
            let file = File::from(file_fd);
            let meta = file.metadata()?;
            if !meta.file_type().is_file() {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Opened target is not a regular file: {rel_path}"),
                ));
            }
            return Ok(NoFollowTarget::File(file, meta));
        }
        return Err(SkillBundleError::rejected(
            "non_regular_file",
            format!("Target is not a regular file or directory: {rel_path}"),
        ));
    }
    Ok(NoFollowTarget::Missing)
}

#[cfg(unix)]
pub fn list_root_dir_entries_no_follow(
    root: &Path,
    max_entries: usize,
) -> Result<Vec<(String, bool, u64, u128)>, SkillBundleError> {
    let dir_fd = open_dir_fd_no_follow(root)?;
    collect_dir_entries_from_fd(&dir_fd, max_entries)
}

#[cfg(not(unix))]
pub fn inspect_contained_target_no_follow(
    root: &Path,
    rel_path: &str,
    max_dir_entries: usize,
) -> Result<NoFollowTarget, SkillBundleError> {
    let joined = root.join(rel_path);
    match fs::symlink_metadata(&joined) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(NoFollowTarget::Missing),
        Err(err) => Err(SkillBundleError::Io(err)),
        Ok(meta) if meta.file_type().is_symlink() => Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!("Symlink rejected: {rel_path}"),
        )),
        Ok(meta) if meta.file_type().is_dir() => {
            let entries = list_root_dir_entries_no_follow(&joined, max_dir_entries)?;
            Ok(NoFollowTarget::Dir(entries))
        }
        Ok(meta) if meta.file_type().is_file() => {
            let file = File::open(&joined)?;
            let fmeta = file.metadata()?;
            Ok(NoFollowTarget::File(file, fmeta))
        }
        Ok(_) => Err(SkillBundleError::rejected(
            "non_regular_file",
            format!("Target is not a regular file: {rel_path}"),
        )),
    }
}

#[cfg(not(unix))]
pub fn list_root_dir_entries_no_follow(
    root: &Path,
    max_entries: usize,
) -> Result<Vec<(String, bool, u64, u128)>, SkillBundleError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)?.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        let is_file = meta.is_file();
        if !is_dir && !is_file {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_millis());
        entries.push((name, is_dir, if is_file { meta.len() } else { 0 }, mtime_ms));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.truncate(max_entries);
    Ok(entries)
}

/// Opens a regular file without following a symlink at the last segment and returns the handle's own metadata.
pub fn open_regular_no_follow(path: &Path) -> Result<(File, fs::Metadata), SkillBundleError> {
    open_no_follow(path, false)
}

/// Opens a directory without following a symlink at the last segment and returns the handle's own metadata.
pub fn open_dir_no_follow(path: &Path) -> Result<(File, fs::Metadata), SkillBundleError> {
    open_no_follow(path, true)
}

/// Reads at most `max_bytes` from an opened file and fails if the file holds more.
pub fn read_bounded(file: File, max_bytes: u64, label: &Path) -> Result<Vec<u8>, SkillBundleError> {
    read_bounded_with_hint(file, 0, max_bytes, label)
}

fn read_bounded_with_hint(
    file: File,
    size_hint: u64,
    max_bytes: u64,
    label: &Path,
) -> Result<Vec<u8>, SkillBundleError> {
    let cap = usize::try_from(size_hint.min(max_bytes))
        .unwrap_or(0)
        .saturating_add(1);
    let mut buf = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(SkillBundleError::rejected(
            "file_too_large",
            format!("File exceeds {max_bytes} bytes: {}", label.display()),
        ));
    }
    Ok(buf)
}

/// Reads a regular file via `O_NOFOLLOW` on Unix and enforces `max_bytes`.
pub fn read_opened_regular_no_follow(
    path: &Path,
    max_bytes: u64,
) -> Result<Vec<u8>, SkillBundleError> {
    let (file, meta) = open_regular_no_follow(path)?;
    if meta.len() > max_bytes {
        return Err(SkillBundleError::rejected(
            "file_too_large",
            format!("File exceeds {max_bytes} bytes: {}", path.display()),
        ));
    }
    read_bounded_with_hint(file, meta.len(), max_bytes, path)
}

fn is_macos_root_alias(cur: &Path) -> bool {
    cfg!(target_os = "macos") && matches!(cur.to_str(), Some("/var" | "/tmp" | "/etc"))
}

fn verify_path_components_no_symlink(
    path: &Path,
    create_parents: bool,
) -> Result<(), SkillBundleError> {
    let mut cur = PathBuf::new();
    let components: Vec<Component<'_>> = path.components().collect();
    if components.is_empty() {
        return Err(SkillBundleError::rejected(
            "invalid_path",
            "Path must not be empty",
        ));
    }
    for (idx, comp) in components.iter().enumerate() {
        match comp {
            Component::ParentDir => {
                return Err(SkillBundleError::rejected(
                    "path_escape",
                    format!("Parent traversal '..' rejected in {}", path.display()),
                ));
            }
            other => cur.push(other.as_os_str()),
        }
        let is_last = idx + 1 == components.len();
        if matches!(
            comp,
            Component::RootDir | Component::Prefix(_) | Component::CurDir
        ) {
            continue;
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    if !is_last && is_macos_root_alias(&cur) {
                        continue;
                    }
                    return Err(SkillBundleError::rejected(
                        "symlink_rejected",
                        format!("Symlink rejected at path segment: {}", cur.display()),
                    ));
                }
                if !is_last && !meta.file_type().is_dir() {
                    return Err(SkillBundleError::rejected(
                        "not_a_directory",
                        format!("Ancestor segment is not a directory: {}", cur.display()),
                    ));
                }
                if is_last && !meta.file_type().is_file() {
                    return Err(SkillBundleError::rejected(
                        "non_regular_file",
                        format!("Target is not a regular file: {}", cur.display()),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if !is_last && create_parents {
                    fs::create_dir(&cur)?;
                } else if !is_last {
                    return Err(err.into());
                }
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

/// Appends one UTF-8 line to `path` after verifying no symlink exists in any ancestor or target segment, opening with `O_NOFOLLOW` on Unix.
pub fn append_line_no_follow(path: &Path, line: &[u8]) -> Result<(), SkillBundleError> {
    verify_path_components_no_symlink(path, true)?;
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = match opts.open(path) {
        Ok(file) => file,
        Err(err) => {
            #[cfg(unix)]
            if err.raw_os_error() == Some(libc::ELOOP) {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Symlink rejected at target: {}", path.display()),
                ));
            }
            return Err(err.into());
        }
    };
    let meta = file.metadata()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(SkillBundleError::rejected(
            "non_regular_file",
            format!("Target is not a regular file: {}", path.display()),
        ));
    }
    file.write_all(line)?;
    file.write_all(b"\n")?;
    file.flush()?;
    Ok(())
}

/// Reads a UTF-8 regular file after verifying no symlink exists in any ancestor or target segment, enforcing `max_bytes`.
pub fn read_utf8_no_follow_ancestors(
    path: &Path,
    max_bytes: u64,
) -> Result<String, SkillBundleError> {
    verify_path_components_no_symlink(path, false)?;
    let bytes = read_opened_regular_no_follow(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|_| {
        SkillBundleError::rejected(
            "invalid_utf8",
            format!("File is not valid UTF-8: {}", path.display()),
        )
    })
}

pub fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};

        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
        Ok(())
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    {
        let _ = (from, to);
        Err(std::io::Error::from(ErrorKind::Unsupported))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DirIdentity {
    pub dev: u64,
    pub ino: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirEntryKind {
    Directory,
    RegularFile,
    Symlink,
    Other,
}

#[derive(Debug, Clone)]
pub struct DirChildStat {
    pub name: String,
    pub kind: DirEntryKind,
    pub size_bytes: u64,
    pub mtime_nanos: u128,
}

pub struct PinnedDirHandle {
    #[cfg(unix)]
    fd: rustix::fd::OwnedFd,
    #[cfg(not(unix))]
    path: PathBuf,
}

fn validate_single_child_segment(name: &str) -> Result<(), SkillBundleError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe single path segment: {name}"),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn validate_single_posix_segment(name: &str) -> Result<(), SkillBundleError> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe single path segment: {name}"),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn unix_stat_mtime_nanos(st: &rustix::fs::Stat) -> u128 {
    let Ok(secs) = u128::try_from(st.st_mtime) else {
        return 0;
    };
    let nsecs = u128::try_from(st.st_mtime_nsec).unwrap_or(0);
    secs.saturating_mul(1_000_000_000).saturating_add(nsecs)
}

#[cfg(unix)]
fn unix_dir_identity_from_stat(st: &rustix::fs::Stat) -> DirIdentity {
    DirIdentity {
        dev: u64::try_from(st.st_dev).unwrap_or(0),
        ino: st.st_ino,
    }
}

#[cfg(unix)]
fn normalize_absolute_root_segments(
    path: &Path,
) -> Result<Vec<std::ffi::OsString>, SkillBundleError> {
    use std::path::Component;

    if !path.is_absolute() {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Root path must be absolute: {}", path.display()),
        ));
    }
    let mut segments: Vec<std::ffi::OsString> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(seg) => segments.push(seg.to_os_string()),
            Component::ParentDir | Component::Prefix(_) => {
                return Err(SkillBundleError::rejected(
                    "path_escape",
                    format!("Unsupported root path component: {}", path.display()),
                ));
            }
        }
    }
    #[cfg(target_os = "macos")]
    if matches!(
        segments.first().and_then(|s| s.to_str()),
        Some("tmp" | "var" | "etc")
    ) {
        segments.insert(0, std::ffi::OsString::from("private"));
    }
    Ok(segments)
}

impl PinnedDirHandle {
    pub fn open_trusted_root(path: &Path) -> Result<(Self, PathBuf), SkillBundleError> {
        Self::open_trusted_root_with_visitor(path, |_, _| Ok(()))
    }

    pub fn open_trusted_root_with_visitor<F>(
        path: &Path,
        mut on_dir: F,
    ) -> Result<(Self, PathBuf), SkillBundleError>
    where
        F: FnMut(&Path, DirIdentity) -> Result<(), SkillBundleError>,
    {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;

            let segments = normalize_absolute_root_segments(path)?;
            let mut resolved = PathBuf::from("/");
            let mut current = Self {
                fd: open_dir_fd_no_follow(Path::new("/"))?,
            };
            let root_id = current.identity()?;
            on_dir(&resolved, root_id)?;

            for seg in segments {
                let cname = std::ffi::CString::new(seg.as_bytes()).map_err(|_| {
                    SkillBundleError::rejected(
                        "path_escape",
                        format!("NUL byte in root path segment: {}", path.display()),
                    )
                })?;
                let seg_label = seg.to_string_lossy();
                let next_fd = open_child_at_no_follow(&current.fd, &cname, true, &seg_label)?;
                resolved.push(&seg);
                current = Self { fd: next_fd };
                let id = current.identity()?;
                on_dir(&resolved, id)?;
            }
            Ok((current, resolved))
        }
        #[cfg(not(unix))]
        {
            let (_, meta) = open_dir_no_follow(path)?;
            if !meta.file_type().is_dir() {
                return Err(SkillBundleError::rejected(
                    "not_a_directory",
                    format!("Root path is not a directory: {}", path.display()),
                ));
            }
            let handle = Self {
                path: path.to_path_buf(),
            };
            let id = handle.identity()?;
            on_dir(path, id)?;
            Ok((handle, path.to_path_buf()))
        }
    }

    pub fn try_clone_cloexec(&self) -> Result<Self, SkillBundleError> {
        #[cfg(unix)]
        {
            let fd = dup_dir_fd_cloexec(&self.fd)?;
            Ok(Self { fd })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                path: self.path.clone(),
            })
        }
    }

    pub fn identity(&self) -> Result<DirIdentity, SkillBundleError> {
        #[cfg(unix)]
        {
            let st = rustix::fs::fstat(&self.fd)
                .map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
            Ok(unix_dir_identity_from_stat(&st))
        }
        #[cfg(not(unix))]
        {
            Ok(DirIdentity { dev: 0, ino: 0 })
        }
    }

    pub fn open_child_dir_no_follow(&self, name: &str) -> Result<Self, SkillBundleError> {
        validate_single_child_segment(name)?;
        #[cfg(unix)]
        {
            let cname = std::ffi::CString::new(name).map_err(|_| {
                SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {name}"))
            })?;
            let fd = open_child_at_no_follow(&self.fd, &cname, true, name)?;
            Ok(Self { fd })
        }
        #[cfg(not(unix))]
        {
            let child = self.path.join(name);
            let (_, meta) = open_dir_no_follow(&child)?;
            if !meta.file_type().is_dir() {
                return Err(SkillBundleError::rejected(
                    "not_a_directory",
                    format!("Path segment is not a directory: {name}"),
                ));
            }
            Ok(Self { path: child })
        }
    }

    pub fn create_or_open_child_dir_no_follow(&self, name: &str) -> Result<Self, SkillBundleError> {
        validate_single_child_segment(name)?;
        #[cfg(unix)]
        {
            use rustix::fs::{Mode, mkdirat};

            let cname = std::ffi::CString::new(name).map_err(|_| {
                SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {name}"))
            })?;
            match mkdirat(&self.fd, &cname, Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(SkillBundleError::Io(std::io::Error::from(errno))),
            }
            self.open_child_dir_no_follow(name)
        }
        #[cfg(not(unix))]
        {
            let child = self.path.join(name);
            match fs::create_dir(&child) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
                Err(err) => return Err(SkillBundleError::Io(err)),
            }
            self.open_child_dir_no_follow(name)
        }
    }

    pub fn open_child_regular_file_no_follow(
        &self,
        name: &str,
    ) -> Result<(File, fs::Metadata), SkillBundleError> {
        validate_single_child_segment(name)?;
        #[cfg(unix)]
        {
            let cname = std::ffi::CString::new(name).map_err(|_| {
                SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {name}"))
            })?;
            let fd = open_child_at_no_follow(&self.fd, &cname, false, name)?;
            let file = File::from(fd);
            let meta = file.metadata()?;
            if meta.file_type().is_symlink() {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Symlink rejected: {name}"),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Not a regular file: {name}"),
                ));
            }
            Ok((file, meta))
        }
        #[cfg(not(unix))]
        {
            let child = self.path.join(name);
            open_regular_no_follow(&child)
        }
    }

    pub fn read_dir_entries_no_follow(
        &self,
        max_entries: usize,
    ) -> Result<(Vec<DirChildStat>, bool), SkillBundleError> {
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};

            let iter_fd = openat(
                &self.fd,
                c".",
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
            let mut dir =
                Dir::new(iter_fd).map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
            let mut out = Vec::new();
            let mut truncated = false;
            while let Some(entry_res) = dir.read() {
                let entry =
                    entry_res.map_err(|err| SkillBundleError::Io(std::io::Error::from(err)))?;
                let raw = entry.file_name().to_bytes();
                if raw == b"." || raw == b".." {
                    continue;
                }
                if out.len() >= max_entries {
                    truncated = true;
                    break;
                }
                let Ok(name) = entry.file_name().to_str() else {
                    continue;
                };
                if validate_single_child_segment(name).is_err() {
                    continue;
                }
                let Ok(st) = statat(&self.fd, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) else {
                    continue;
                };
                let kind = match FileType::from_raw_mode(st.st_mode) {
                    FileType::Directory => DirEntryKind::Directory,
                    FileType::RegularFile => DirEntryKind::RegularFile,
                    FileType::Symlink => DirEntryKind::Symlink,
                    _ => DirEntryKind::Other,
                };
                let size_bytes = u64::try_from(st.st_size).unwrap_or(0);
                let mtime_nanos = unix_stat_mtime_nanos(&st);
                out.push(DirChildStat {
                    name: name.to_string(),
                    kind,
                    size_bytes,
                    mtime_nanos,
                });
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok((out, truncated))
        }
        #[cfg(not(unix))]
        {
            use std::time::UNIX_EPOCH;

            let mut out = Vec::new();
            let mut truncated = false;
            for entry_res in fs::read_dir(&self.path)? {
                let Ok(entry) = entry_res else {
                    continue;
                };
                if out.len() >= max_entries {
                    truncated = true;
                    break;
                }
                let os_name = entry.file_name();
                let Some(name) = os_name.to_str() else {
                    continue;
                };
                if validate_single_child_segment(name).is_err() {
                    continue;
                }
                let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                let kind = if meta.file_type().is_symlink() {
                    DirEntryKind::Symlink
                } else if meta.file_type().is_dir() {
                    DirEntryKind::Directory
                } else if meta.file_type().is_file() {
                    DirEntryKind::RegularFile
                } else {
                    DirEntryKind::Other
                };
                let mtime_nanos = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                out.push(DirChildStat {
                    name: name.to_string(),
                    kind,
                    size_bytes: meta.len(),
                    mtime_nanos,
                });
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok((out, truncated))
        }
    }

    pub fn traverse_and_open_regular_file_no_follow<F>(
        &self,
        segments: &[&str],
        mut on_intermediate_dir: F,
    ) -> Result<(File, fs::Metadata), SkillBundleError>
    where
        F: FnMut(&str, &PinnedDirHandle) -> Result<(), SkillBundleError>,
    {
        if segments.is_empty() {
            return Err(SkillBundleError::rejected(
                "path_escape",
                "Empty relative path segments",
            ));
        }
        let mut current = self.try_clone_cloexec()?;
        for &seg in &segments[..segments.len() - 1] {
            let next = current.open_child_dir_no_follow(seg)?;
            on_intermediate_dir(seg, &next)?;
            current = next;
        }
        let leaf = segments[segments.len() - 1];
        current.open_child_regular_file_no_follow(leaf)
    }

    #[cfg(unix)]
    pub fn traverse_and_open_literal_regular_file_no_follow<F>(
        &self,
        segments: &[&str],
        mut on_intermediate_dir: F,
    ) -> Result<(File, fs::Metadata), SkillBundleError>
    where
        F: FnMut(&str, &PinnedDirHandle) -> Result<(), SkillBundleError>,
    {
        if segments.is_empty() {
            return Err(SkillBundleError::rejected(
                "path_escape",
                "Empty relative path segments",
            ));
        }
        let mut current = self.try_clone_cloexec()?;
        for &seg in &segments[..segments.len() - 1] {
            validate_single_posix_segment(seg)?;
            let cname = std::ffi::CString::new(seg).map_err(|_| {
                SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {seg}"))
            })?;
            let fd = open_child_at_no_follow(&current.fd, &cname, true, seg)?;
            let next = Self { fd };
            on_intermediate_dir(seg, &next)?;
            current = next;
        }
        let leaf = segments[segments.len() - 1];
        validate_single_posix_segment(leaf)?;
        let cname = std::ffi::CString::new(leaf).map_err(|_| {
            SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {leaf}"))
        })?;
        let fd = open_child_at_no_follow(&current.fd, &cname, false, leaf)?;
        let file = File::from(fd);
        let meta = file.metadata()?;
        if meta.file_type().is_symlink() {
            return Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Symlink rejected: {leaf}"),
            ));
        }
        if !meta.file_type().is_file() {
            return Err(SkillBundleError::rejected(
                "non_regular_file",
                format!("Not a regular file: {leaf}"),
            ));
        }
        Ok((file, meta))
    }

    pub fn create_child_regular_file_new_no_follow(
        &self,
        name: &str,
    ) -> Result<File, SkillBundleError> {
        validate_single_child_segment(name)?;
        #[cfg(unix)]
        {
            use rustix::fs::{Mode, OFlags, openat};

            let cname = std::ffi::CString::new(name).map_err(|_| {
                SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {name}"))
            })?;
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let fd =
                openat(&self.fd, &cname, flags, Mode::from_raw_mode(0o600)).map_err(|errno| {
                    if errno == rustix::io::Errno::LOOP {
                        SkillBundleError::rejected(
                            "symlink_rejected",
                            format!("Symlink rejected: {name}"),
                        )
                    } else {
                        SkillBundleError::Io(std::io::Error::from(errno))
                    }
                })?;
            let file = File::from(fd);
            let meta = file.metadata()?;
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Not a regular file: {name}"),
                ));
            }
            Ok(file)
        }
        #[cfg(not(unix))]
        {
            let child = self.path.join(name);
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&child)?;
            Ok(file)
        }
    }

    pub fn unlink_child_regular_file_no_follow(&self, name: &str) -> Result<(), SkillBundleError> {
        validate_single_child_segment(name)?;
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, FileType, statat, unlinkat};

            let cname = std::ffi::CString::new(name).map_err(|_| {
                SkillBundleError::rejected("path_escape", format!("NUL byte in segment: {name}"))
            })?;
            let st = match statat(&self.fd, &cname, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => st,
                Err(rustix::io::Errno::NOENT) => return Ok(()),
                Err(errno) => return Err(SkillBundleError::Io(std::io::Error::from(errno))),
            };
            match FileType::from_raw_mode(st.st_mode) {
                FileType::RegularFile => {}
                FileType::Symlink => {
                    return Err(SkillBundleError::rejected(
                        "symlink_rejected",
                        format!("Symlink rejected: {name}"),
                    ));
                }
                _ => {
                    return Err(SkillBundleError::rejected(
                        "non_regular_file",
                        format!("Not a regular file: {name}"),
                    ));
                }
            }
            match unlinkat(&self.fd, &cname, AtFlags::empty()) {
                Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
                Err(errno) => Err(SkillBundleError::Io(std::io::Error::from(errno))),
            }
        }
        #[cfg(not(unix))]
        {
            let child = self.path.join(name);
            let meta = match fs::symlink_metadata(&child) {
                Ok(m) => m,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(SkillBundleError::Io(e)),
            };
            if meta.file_type().is_symlink() {
                return Err(SkillBundleError::rejected(
                    "symlink_rejected",
                    format!("Symlink rejected: {name}"),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(SkillBundleError::rejected(
                    "non_regular_file",
                    format!("Not a regular file: {name}"),
                ));
            }
            match fs::remove_file(&child) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                Err(e) => Err(SkillBundleError::Io(e)),
            }
        }
    }
}

pub fn dir_identity_for_existing_path(path: &Path) -> Option<DirIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let meta = fs::metadata(path).ok()?;
        if !meta.file_type().is_dir() {
            return None;
        }
        Some(DirIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    use rustix::io::{FdFlags, fcntl_getfd};

    use super::{
        DirEntryKind, PinnedDirHandle, dir_identity_for_existing_path, dup_dir_fd_cloexec,
        open_dir_fd_no_follow, rename_no_replace,
    };

    fn fresh_temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-pinned-dir-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn rename_no_replace_never_overwrites_an_empty_folder() {
        let base = fresh_temp_dir("no-replace");
        let from = base.join("from");
        let to = base.join("to");
        fs::create_dir(&from).expect("source");
        fs::create_dir(&to).expect("newcomer");
        let newcomer = dir_identity_for_existing_path(&to);

        let err = rename_no_replace(&from, &to).expect_err("target exists");

        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(from.is_dir());
        assert_eq!(dir_identity_for_existing_path(&to), newcomer);
        fs::remove_dir(&to).expect("remove newcomer");
        rename_no_replace(&from, &to).expect("free target");
        assert!(!from.exists());
        assert!(to.is_dir());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn dup_dir_fd_cloexec_preserves_fd_cloexec_flag() {
        let dir = std::env::temp_dir();
        let fd = open_dir_fd_no_follow(&dir).expect("open temp dir");
        assert!(
            fcntl_getfd(&fd)
                .expect("getfd original")
                .contains(FdFlags::CLOEXEC)
        );
        let duped = dup_dir_fd_cloexec(&fd).expect("dup cloexec");
        assert!(
            fcntl_getfd(&duped)
                .expect("getfd duped")
                .contains(FdFlags::CLOEXEC)
        );
    }

    #[test]
    fn pinned_dir_handle_rejects_symlinks_fifo_and_intermediate_dir_swap() {
        let base = fresh_temp_dir("toctou");
        let root_dir = base.join("root");
        let outside_dir = base.join("outside");
        fs::create_dir_all(root_dir.join("sub/nested")).expect("nested");
        fs::create_dir_all(outside_dir.join("nested")).expect("outside nested");
        fs::write(root_dir.join("sub/nested/ok.txt"), b"IN_TREE_OK").expect("write ok");
        fs::write(outside_dir.join("nested/ok.txt"), b"OUTSIDE_SECRET").expect("write secret");
        symlink(
            outside_dir.join("nested/ok.txt"),
            root_dir.join("sub/link.txt"),
        )
        .expect("file symlink");
        symlink(&outside_dir, root_dir.join("linked_dir")).expect("dir symlink");

        let fifo_path = root_dir.join("pipe.fifo");
        assert!(create_test_fifo(&fifo_path), "expected fifo test fixture");

        let (root_handle, _canon) =
            PinnedDirHandle::open_trusted_root(&root_dir).expect("open root");
        assert_eq!(
            Some(root_handle.identity().expect("root id")),
            dir_identity_for_existing_path(&root_dir)
        );

        let (entries, truncated) = root_handle
            .read_dir_entries_no_follow(100)
            .expect("list root");
        assert!(!truncated);
        assert!(
            entries
                .iter()
                .any(|e| e.name == "linked_dir" && e.kind == DirEntryKind::Symlink)
        );
        assert!(
            entries
                .iter()
                .any(|e| e.name == "pipe.fifo" && e.kind == DirEntryKind::Other)
        );

        let (mut ok_file, _) = root_handle
            .traverse_and_open_regular_file_no_follow(&["sub", "nested", "ok.txt"], |_, _| Ok(()))
            .expect("normal nested file must open");
        let mut ok_buf = String::new();
        ok_file.read_to_string(&mut ok_buf).expect("read ok");
        assert_eq!(ok_buf, "IN_TREE_OK");

        let file_sym_err = root_handle
            .traverse_and_open_regular_file_no_follow(&["sub", "link.txt"], |_, _| Ok(()))
            .expect_err("final symlink must fail");
        assert_eq!(file_sym_err.code(), "symlink_rejected");

        let dir_sym_err = root_handle
            .traverse_and_open_regular_file_no_follow(
                &["linked_dir", "nested", "ok.txt"],
                |_, _| Ok(()),
            )
            .expect_err("intermediate dir symlink must fail");
        assert_eq!(dir_sym_err.code(), "symlink_rejected");

        let fifo_err = root_handle
            .traverse_and_open_regular_file_no_follow(&["pipe.fifo"], |_, _| Ok(()))
            .expect_err("fifo must fail without blocking");
        assert_eq!(fifo_err.code(), "non_regular_file");

        let swapped_backup = base.join("sub-original");
        let (mut pinned_after_swap, _) = root_handle
            .traverse_and_open_regular_file_no_follow(&["sub", "nested", "ok.txt"], |seg, _| {
                if seg == "sub" {
                    fs::rename(root_dir.join("sub"), &swapped_backup).expect("rename sub");
                    symlink(&outside_dir, root_dir.join("sub")).expect("swap sub to symlink");
                }
                Ok(())
            })
            .expect("already-pinned fd must remain on original in-tree dir");
        let mut pinned_buf = String::new();
        pinned_after_swap
            .read_to_string(&mut pinned_buf)
            .expect("read pinned");
        assert_eq!(pinned_buf, "IN_TREE_OK");

        let post_swap_err = root_handle
            .traverse_and_open_regular_file_no_follow(&["sub", "nested", "ok.txt"], |_, _| Ok(()))
            .expect_err("subsequent open after swap must reject symlink");
        assert_eq!(post_swap_err.code(), "symlink_rejected");

        let _ = fs::remove_dir_all(&base);
    }

    fn expect_open_err(
        res: Result<(PinnedDirHandle, std::path::PathBuf), crate::SkillBundleError>,
        msg: &str,
    ) -> crate::SkillBundleError {
        match res {
            Ok(_) => panic!("{msg}"),
            Err(err) => err,
        }
    }

    #[test]
    fn pinned_dir_handle_rejects_root_ancestor_symlink_and_swap_and_repeats_readdir() {
        let base = fresh_temp_dir("root-ancestor");
        let parent_dir = base.join("parent");
        let proj_dir = parent_dir.join("project");
        let outside_dir = base.join("outside");
        let outside_proj = outside_dir.join("project");
        fs::create_dir_all(&proj_dir).expect("create project");
        fs::create_dir_all(&outside_proj).expect("create outside project");
        fs::write(proj_dir.join("alpha.txt"), b"IN_TREE_ALPHA").expect("write alpha");
        fs::write(proj_dir.join("beta.txt"), b"IN_TREE_BETA").expect("write beta");
        fs::write(outside_proj.join("alpha.txt"), b"OUTSIDE_ALPHA").expect("write outside");

        let linked_parent = base.join("linked-parent");
        symlink(&outside_dir, &linked_parent).expect("symlink ancestor");
        let linked_err = expect_open_err(
            PinnedDirHandle::open_trusted_root(&linked_parent.join("project")),
            "ancestor symlink must be rejected",
        );
        assert_eq!(linked_err.code(), "symlink_rejected");

        let relative_err = expect_open_err(
            PinnedDirHandle::open_trusted_root(Path::new("relative/project")),
            "relative root must be rejected",
        );
        assert_eq!(relative_err.code(), "path_escape");

        let backup_parent = base.join("parent-original");
        let (pinned_proj, _) =
            PinnedDirHandle::open_trusted_root_with_visitor(&proj_dir, |visited, _| {
                if visited.file_name().and_then(|n| n.to_str()) == Some("parent") {
                    fs::rename(&parent_dir, &backup_parent).expect("rename parent");
                    symlink(&outside_dir, &parent_dir).expect("swap parent to symlink");
                }
                Ok(())
            })
            .expect("already-pinned ancestor fd stays on original project");

        let (mut pinned_file, _) = pinned_proj
            .open_child_regular_file_no_follow("alpha.txt")
            .expect("open alpha via pinned project");
        let mut content = String::new();
        pinned_file
            .read_to_string(&mut content)
            .expect("read alpha");
        assert_eq!(content, "IN_TREE_ALPHA");

        let (first_entries, first_trunc) = pinned_proj
            .read_dir_entries_no_follow(100)
            .expect("first readdir");
        let (second_entries, second_trunc) = pinned_proj
            .read_dir_entries_no_follow(100)
            .expect("second readdir on same handle");
        assert!(!first_trunc);
        assert!(!second_trunc);
        let first_names: Vec<&str> = first_entries.iter().map(|e| e.name.as_str()).collect();
        let second_names: Vec<&str> = second_entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(first_names, vec!["alpha.txt", "beta.txt"]);
        assert_eq!(second_names, first_names);

        let after_swap_err = expect_open_err(
            PinnedDirHandle::open_trusted_root(&proj_dir),
            "re-opening swapped ancestor must reject symlink",
        );
        assert_eq!(after_swap_err.code(), "symlink_rejected");

        let _ = fs::remove_dir_all(&base);
    }

    fn create_test_fifo(path: &Path) -> bool {
        std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .is_ok_and(|s| s.success())
    }
}
