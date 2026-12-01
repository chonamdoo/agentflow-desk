use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::Path;

use crate::SkillBundleError;

pub const MAX_DESK_SKILL_MD_BYTES: u64 = 64 * 1024;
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

/// Walks `rel_dir` under `repo_root` checking every component for symlinks and reads the single `SKILL.md`.
pub fn read_single_desk_skill_subpath_no_follow(
    repo_root: &Path,
    rel_dir: &str,
) -> Result<Vec<u8>, SkillBundleError> {
    if rel_dir.is_empty()
        || rel_dir.starts_with('/')
        || rel_dir.contains('\\')
        || rel_dir.contains('\0')
    {
        return Err(SkillBundleError::rejected(
            "path_escape",
            format!("Unsafe relative skill directory: {rel_dir}"),
        ));
    }
    let root_meta = fs::symlink_metadata(repo_root)?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SkillBundleError::rejected(
            "symlink_rejected",
            format!(
                "Repository root is invalid or a symlink: {}",
                repo_root.display()
            ),
        ));
    }
    let mut cur = repo_root.to_path_buf();
    for seg in rel_dir.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || FORBIDDEN_PATH_SEGMENTS
                .iter()
                .any(|f| seg.eq_ignore_ascii_case(f))
        {
            return Err(SkillBundleError::rejected(
                "path_escape",
                format!("Forbidden path segment '{seg}' in {rel_dir}"),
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
        if !meta.file_type().is_dir() {
            return Err(SkillBundleError::rejected(
                "not_a_directory",
                format!("Skill path segment is not a directory: {}", cur.display()),
            ));
        }
    }
    read_single_desk_skill_dir_no_follow(&cur)
}

/// Verifies a `desk` skill directory contains no symlinks and strictly a single `SKILL.md` regular file.
pub fn read_single_desk_skill_dir_no_follow(dir: &Path) -> Result<Vec<u8>, SkillBundleError> {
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

    let mut entries = Vec::new();
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        entries.push(entry);
    }
    if entries.len() != 1 {
        return Err(SkillBundleError::rejected(
            "unexpected_skill_files",
            format!(
                "Desk skill release directory must contain only SKILL.md (found {} entries)",
                entries.len()
            ),
        ));
    }

    let name_os = entries[0].file_name();
    if name_os.to_str() != Some("SKILL.md") {
        return Err(SkillBundleError::rejected(
            "unexpected_skill_files",
            format!("Unexpected file in desk skill release: {:?}", name_os),
        ));
    }

    read_regular_file_no_follow(dir, "SKILL.md", MAX_DESK_SKILL_MD_BYTES)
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
    let mut buf = Vec::new();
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
    read_bounded(file, max_bytes, path)
}
