use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use crate::decision_evidence::{MAX_EVIDENCE_LINE, validate_file_line_path};
use crate::decision_grounding_scalars::{GROUNDING_OK, classify_line_range};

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
    classify_line_range(
        u64::from(line),
        u64::from(line_end.unwrap_or(0)),
        line_end.is_some(),
        count as u64,
    ) == GROUNDING_OK
}

pub fn relative_segments(valid_path: &Path) -> Result<Vec<OsString>, &'static str> {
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
    Ok(segments)
}

#[cfg(unix)]
fn dir_identity(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(unix)]
fn classify_open_error(path: &Path, err: &std::io::Error) -> &'static str {
    if err.raw_os_error() == Some(libc::ELOOP)
        || std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
    {
        "path_escape"
    } else {
        "not_found"
    }
}

#[cfg(unix)]
fn open_regular_file(root: &Path, segments: &[OsString]) -> Result<File, &'static str> {
    if segments.is_empty() {
        return Err("invalid_format");
    }
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;
    let open = |path: &Path, flags: i32| -> Result<File, &'static str> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | flags)
            .open(path)
            .map_err(|err| classify_open_error(path, &err))
    };
    let mut held: Vec<(File, PathBuf)> = Vec::with_capacity(segments.len());
    let mut cur = root.to_path_buf();
    let last_idx = segments.len() - 1;
    for seg in &segments[..last_idx] {
        cur.push(seg);
        let dir = open(&cur, libc::O_DIRECTORY)?;
        held.push((dir, cur.clone()));
    }
    cur.push(&segments[last_idx]);
    let file = open(&cur, libc::O_NONBLOCK)?;
    let meta = file.metadata().map_err(|_| "not_found")?;
    if !meta.file_type().is_file() {
        return Err("not_found");
    }
    if meta.len() > MAX_EVIDENCE_CHECK_FILE_BYTES {
        return Err("too_large");
    }
    let still_same = |fd: &File, path: &Path| -> bool {
        let (Ok(opened), Ok(on_disk)) = (fd.metadata(), std::fs::symlink_metadata(path)) else {
            return false;
        };
        !on_disk.file_type().is_symlink() && dir_identity(&opened) == dir_identity(&on_disk)
    };
    if held.iter().all(|(dir, path)| still_same(dir, path)) && still_same(&file, &cur) {
        Ok(file)
    } else {
        Err("path_escape")
    }
}

#[cfg(not(unix))]
fn open_regular_file(root: &Path, segments: &[OsString]) -> Result<File, &'static str> {
    if segments.is_empty() {
        return Err("invalid_format");
    }
    let mut cur = root.to_path_buf();
    let last_idx = segments.len() - 1;
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let meta = std::fs::symlink_metadata(&cur).map_err(|_| "not_found")?;
        if meta.file_type().is_symlink() {
            return Err("path_escape");
        }
        if idx < last_idx && !meta.file_type().is_dir() {
            return Err("not_found");
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(&cur).map_err(|_| "not_found")?;
    let meta = file.metadata().map_err(|_| "not_found")?;
    if !meta.file_type().is_file() {
        return Err("not_found");
    }
    if meta.len() > MAX_EVIDENCE_CHECK_FILE_BYTES {
        return Err("too_large");
    }
    Ok(file)
}

pub fn count_segment_lines(
    segments: &[OsString],
    canonical_root: Option<&Path>,
) -> Result<usize, &'static str> {
    let root = canonical_root.ok_or("no_repo_root")?;
    let file = open_regular_file(root, segments)?;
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
    let segments = relative_segments(&valid_path)?;
    let count = count_segment_lines(&segments, canonical_root)?;
    if lines_cover(count, line, line_end) {
        Ok(())
    } else {
        Err("line_out_of_range")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct TempRoot(PathBuf);

    impl TempRoot {
        pub fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("af-flc-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).expect("create temp root");
            Self(fs::canonicalize(dir).expect("canonical temp root"))
        }

        fn write(&self, rel: &str, content: &[u8]) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, content).expect("write file");
        }

        fn check(&self, path: &str, line: u32, end: Option<u32>) -> Result<(), &'static str> {
            check_single_file_line(path, line, end, Some(&self.0))
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn file_line_check_accepts_lines_within_count_and_rejects_beyond() {
        let root = TempRoot::new();
        root.write("src/lib.rs", b"a\nb\nc");
        assert_eq!(root.check("src/lib.rs", 3, Some(3)), Ok(()));
        assert_eq!(root.check("./src/lib.rs", 1, Some(3)), Ok(()));
        assert_eq!(root.check("src/lib.rs", 4, None), Err("line_out_of_range"));
        assert_eq!(
            root.check("src/lib.rs", 1, Some(4)),
            Err("line_out_of_range")
        );
        assert_eq!(root.check("src/lib.rs", 0, None), Err("invalid_format"));
        assert_eq!(root.check("src/lib.rs", 3, Some(2)), Err("invalid_format"));
    }

    #[test]
    fn file_line_check_trailing_newline_adds_no_line() {
        let root = TempRoot::new();
        root.write("f.rs", b"a\nb\n");
        assert_eq!(root.check("f.rs", 2, None), Ok(()));
        assert_eq!(root.check("f.rs", 3, None), Err("line_out_of_range"));
    }

    #[test]
    fn file_line_check_lines_cover_agrees_with_scalar_verdict() {
        for count in 0..4usize {
            for line in 1..5u32 {
                for end in [None, Some(line), Some(line + 1)] {
                    let expected =
                        (line as usize) <= count && end.is_none_or(|e| (e as usize) <= count);
                    assert_eq!(lines_cover(count, line, end), expected);
                }
            }
        }
    }

    #[test]
    fn file_line_check_rejects_missing_escape_forbidden_and_non_regular() {
        let root = TempRoot::new();
        root.write("src/lib.rs", b"a\n");
        root.write(".env", b"a\n");
        root.write("key.pem", b"a\n");
        assert_eq!(root.check("src/none.rs", 1, None), Err("not_found"));
        assert_eq!(root.check("src", 1, None), Err("not_found"));
        assert_eq!(root.check("src/lib.rs/x", 1, None), Err("not_found"));
        assert_eq!(root.check("../x.rs", 1, None), Err("path_escape"));
        assert_eq!(root.check("/etc/passwd", 1, None), Err("path_escape"));
        assert_eq!(root.check(".env", 1, None), Err("forbidden_path"));
        assert_eq!(root.check("key.pem", 1, None), Err("forbidden_path"));
        assert_eq!(
            check_single_file_line("src/lib.rs", 1, None, None),
            Err("no_repo_root")
        );
    }

    #[test]
    fn file_line_check_enforces_size_cap_at_the_boundary() {
        let root = TempRoot::new();
        root.write(
            "big.txt",
            &vec![b'\n'; (MAX_EVIDENCE_CHECK_FILE_BYTES + 1) as usize],
        );
        root.write(
            "edge.txt",
            &vec![b'\n'; MAX_EVIDENCE_CHECK_FILE_BYTES as usize],
        );
        assert_eq!(root.check("big.txt", 1, None), Err("too_large"));
        assert_eq!(root.check("edge.txt", 1, None), Ok(()));
    }

    #[test]
    fn file_line_check_open_rejects_empty_segments() {
        let root = TempRoot::new();
        assert_eq!(
            open_regular_file(&root.0, &[]).err(),
            Some("invalid_format")
        );
        assert_eq!(
            count_segment_lines(&[], Some(&root.0)),
            Err("invalid_format")
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_line_check_rejects_leaf_symlink() {
        let root = TempRoot::new();
        let outside = TempRoot::new();
        outside.write("secret.txt", b"x\n");
        std::os::unix::fs::symlink(outside.0.join("secret.txt"), root.0.join("link.txt"))
            .expect("symlink");
        assert_eq!(root.check("link.txt", 1, None), Err("path_escape"));
    }

    #[cfg(unix)]
    #[test]
    fn file_line_check_rejects_intermediate_symlink_directory() {
        let root = TempRoot::new();
        let outside = TempRoot::new();
        outside.write("dir/secret.txt", b"x\ny\n");
        std::os::unix::fs::symlink(outside.0.join("dir"), root.0.join("linked")).expect("symlink");
        root.write("real/inner/f.rs", b"a\n");
        std::os::unix::fs::symlink(root.0.join("real"), root.0.join("alias")).expect("symlink");
        assert_eq!(root.check("linked/secret.txt", 1, None), Err("path_escape"));
        assert_eq!(root.check("alias/inner/f.rs", 1, None), Err("path_escape"));
        assert_eq!(root.check("real/inner/f.rs", 1, None), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn file_line_check_rejects_fifo_without_blocking() {
        let root = TempRoot::new();
        let fifo = root.0.join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success());
        assert_eq!(root.check("pipe", 1, None), Err("not_found"));
    }
}
