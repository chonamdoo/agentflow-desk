use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use crate::decision_evidence::{MAX_EVIDENCE_LINE, validate_file_line_path};

pub const MAX_EVIDENCE_CHECK_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn is_forbidden_relative_path(path: &Path) -> bool {
    let bad_dir = path.components().any(|comp| match comp {
        Component::Normal(os) => {
            let low = os.to_string_lossy().to_ascii_lowercase();
            matches!(low.as_str(), ".git" | ".agent-flow")
        }
        _ => true,
    });
    let bad_name = path.file_name().is_some_and(|n| {
        let s = n.to_string_lossy().to_ascii_lowercase();
        s == ".env"
            || s.starts_with(".env.")
            || s.ends_with(".pem")
            || s.ends_with(".key")
            || s.starts_with("credentials")
            || s.ends_with(".p12")
    });
    bad_dir || bad_name
}

pub fn normalize_file_line_path(raw_path: &str) -> Result<PathBuf, &'static str> {
    let t = raw_path.trim();
    let b = t.as_bytes();
    let has_drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if t.starts_with(['/', '~', '\\']) || t.split(['/', '\\']).any(|s| s == "..") || has_drive {
        return Err("path_escape");
    }
    if t.contains('\\') {
        return Err("invalid_format");
    }
    let valid_path = validate_file_line_path(raw_path).ok_or("invalid_format")?;
    Ok(PathBuf::from(valid_path))
}

pub fn file_line_numbers_valid(line: u32, line_end: Option<u32>) -> bool {
    !(line == 0
        || line > MAX_EVIDENCE_LINE
        || line_end.is_some_and(|e| e < line || e > MAX_EVIDENCE_LINE))
}

pub fn lines_cover(count: usize, line: u32, line_end: Option<u32>) -> bool {
    (line as usize) <= count && line_end.is_none_or(|e| (e as usize) <= count)
}

pub fn count_file_lines(
    valid_path: &Path,
    canonical_root: Option<&Path>,
) -> Result<usize, &'static str> {
    let mut segments: Vec<OsString> = Vec::new();
    for comp in valid_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => segments.push(seg.to_os_string()),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("path_escape");
            }
        }
    }
    if segments.is_empty() {
        return Err("invalid_format");
    }
    let norm_rel: PathBuf = segments.iter().collect();
    if is_forbidden_relative_path(&norm_rel) {
        return Err("forbidden_path");
    }
    let root = canonical_root.ok_or("no_repo_root")?;
    let mut cur = root.to_path_buf();
    let last_idx = segments.len() - 1;
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur).map_err(|_| "not_found")?;
        if meta.file_type().is_symlink() {
            return Err("path_escape");
        }
        if idx < last_idx {
            if !meta.file_type().is_dir() {
                return Err("not_found");
            }
        } else if !meta.file_type().is_file() {
            return Err("not_found");
        } else if meta.len() > MAX_EVIDENCE_CHECK_FILE_BYTES {
            return Err("too_large");
        }
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(&cur).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(libc::ELOOP) {
            return "path_escape";
        }
        let _ = err;
        "not_found"
    })?;
    let meta = file.metadata().map_err(|_| "not_found")?;
    if meta.file_type().is_symlink() {
        return Err("path_escape");
    }
    if !meta.file_type().is_file() {
        return Err("not_found");
    }
    if meta.len() > MAX_EVIDENCE_CHECK_FILE_BYTES {
        return Err("too_large");
    }
    let mut reader = BufReader::new(file.take(MAX_EVIDENCE_CHECK_FILE_BYTES + 1));
    let (mut actual, mut total, mut buf) = (0usize, 0u64, Vec::new());
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|_| "not_found")?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_EVIDENCE_CHECK_FILE_BYTES {
            return Err("too_large");
        }
        actual = actual.saturating_add(1);
    }
    Ok(actual)
}

pub fn check_single_file_line(
    raw_path: &str,
    line: u32,
    line_end: Option<u32>,
    canonical_root: Option<&Path>,
) -> Result<(), &'static str> {
    let valid_path = normalize_file_line_path(raw_path)?;
    if !file_line_numbers_valid(line, line_end) {
        return Err("invalid_format");
    }
    let count = count_file_lines(&valid_path, canonical_root)?;
    if lines_cover(count, line, line_end) {
        Ok(())
    } else {
        Err("line_out_of_range")
    }
}
