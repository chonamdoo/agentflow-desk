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
                    format!("Desk skill release exceeds {MAX_FILES} files"),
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
                    format!("Desk skill release exceeds {MAX_TOTAL_BYTES} bytes"),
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
        Err(errno) => match fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_symlink() => Err(SkillBundleError::rejected(
                "symlink_rejected",
                format!("Skill directory cannot be a symlink: {}", dir.display()),
            )),
            Ok(meta) if !meta.file_type().is_dir() => Err(SkillBundleError::rejected(
                "not_a_directory",
                format!("Skill path is not a directory: {}", dir.display()),
            )),
            _ => Err(SkillBundleError::Io(std::io::Error::from(errno))),
        },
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
                        format!("Desk skill release exceeds {MAX_FILES} files"),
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
                        format!("Desk skill release exceeds {MAX_TOTAL_BYTES} bytes"),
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

#[cfg(all(test, unix))]
mod tests {
    use rustix::io::{FdFlags, fcntl_getfd};

    use super::{dup_dir_fd_cloexec, open_dir_fd_no_follow};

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
}
