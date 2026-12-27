use http::header::{CONTENT_SECURITY_POLICY, X_CONTENT_TYPE_OPTIONS};
use http::{HeaderValue, StatusCode};
use hyper::Response;

pub const SANDBOXED_ARTIFACT_CSP: &str = "default-src 'none'; sandbox";
pub const NOSNIFF_HEADER_VALUE: &str = "nosniff";

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_MAGIC: &[u8] = &[0xff, 0xd8, 0xff];
const GIF87A_MAGIC: &[u8] = b"GIF87a";
const GIF89A_MAGIC: &[u8] = b"GIF89a";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterImageKind {
    Png,
    Jpeg,
    Webp,
    Gif,
}

impl RasterImageKind {
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    pub fn from_mime(raw: &str) -> Option<Self> {
        match normalize_mime_type(raw).as_str() {
            "image/png" => Some(Self::Png),
            "image/jpeg" | "image/jpg" => Some(Self::Jpeg),
            "image/webp" => Some(Self::Webp),
            "image/gif" => Some(Self::Gif),
            _ => None,
        }
    }

    pub fn from_filename(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.ends_with(".png") {
            Some(Self::Png)
        } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            Some(Self::Jpeg)
        } else if lower.ends_with(".webp") {
            Some(Self::Webp)
        } else if lower.ends_with(".gif") {
            Some(Self::Gif)
        } else {
            None
        }
    }

    pub fn matches_magic(self, bytes: &[u8]) -> bool {
        match self {
            Self::Png => bytes.starts_with(PNG_MAGIC),
            Self::Jpeg => bytes.starts_with(JPEG_MAGIC),
            Self::Webp => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
            Self::Gif => bytes.starts_with(GIF87A_MAGIC) || bytes.starts_with(GIF89A_MAGIC),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadValidationError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

pub fn normalize_mime_type(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub fn with_sandboxed_artifact_headers<B>(mut response: Response<B>) -> Response<B> {
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOXED_ARTIFACT_CSP),
    );
    response.headers_mut().insert(
        X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static(NOSNIFF_HEADER_VALUE),
    );
    response
}

pub fn safe_inline_content_type(raw_mime: &str, bytes: &[u8]) -> (&'static str, bool) {
    match RasterImageKind::from_mime(raw_mime) {
        Some(kind) if kind.matches_magic(bytes) => (kind.mime_type(), true),
        _ => ("application/octet-stream", false),
    }
}

fn is_rfc5987_attr_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
        )
}

fn encode_rfc5987_utf8(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len() * 3);
    let mut utf8 = [0u8; 4];
    for ch in input.chars() {
        if ch.is_control() {
            encoded.push('_');
            continue;
        }
        for &byte in ch.encode_utf8(&mut utf8).as_bytes() {
            if is_rfc5987_attr_char(byte) {
                encoded.push(byte as char);
            } else {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    encoded
}

pub fn content_disposition_header(inline: bool, filename: &str) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let ascii_fallback: String = filename
        .chars()
        .map(|ch| {
            if matches!(ch, '\x20'..='\x7e') && ch != '"' && ch != '\\' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if filename.is_ascii() {
        format!("{kind}; filename=\"{ascii_fallback}\"")
    } else {
        let utf8_name = encode_rfc5987_utf8(filename);
        format!("{kind}; filename=\"{ascii_fallback}\"; filename*=UTF-8''{utf8_name}")
    }
}

pub fn validate_artifact_upload(
    content_type: Option<&str>,
    artifact_id: &str,
    bytes: &[u8],
) -> Result<(), UploadValidationError> {
    let declared_mime = content_type
        .map(normalize_mime_type)
        .filter(|value| !value.is_empty());
    let filename_kind = RasterImageKind::from_filename(artifact_id);

    if let Some(mime) = declared_mime.as_deref()
        && mime.starts_with("image/")
    {
        let Some(declared_kind) = RasterImageKind::from_mime(mime) else {
            return Err(UploadValidationError {
                status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                code: "unsupported_image_type",
                message: format!("Unsupported image media type: {mime}"),
            });
        };
        if let Some(ext_kind) = filename_kind
            && ext_kind != declared_kind
        {
            return Err(UploadValidationError {
                status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                code: "image_type_mismatch",
                message: format!(
                    "Artifact filename {artifact_id} does not match declared media type {}",
                    declared_kind.mime_type()
                ),
            });
        }
        if !declared_kind.matches_magic(bytes) {
            return Err(UploadValidationError {
                status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                code: "invalid_image_signature",
                message: format!(
                    "Uploaded payload does not match {} magic bytes",
                    declared_kind.mime_type()
                ),
            });
        }
        return Ok(());
    }

    if let Some(ext_kind) = filename_kind
        && !ext_kind.matches_magic(bytes)
    {
        return Err(UploadValidationError {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            code: "invalid_image_signature",
            message: format!(
                "Uploaded payload for {artifact_id} does not match {} magic bytes",
                ext_kind.mime_type()
            ),
        });
    }

    Ok(())
}

pub fn is_forbidden_secret_filename(name: &str) -> bool {
    af_adr_lint::rules::is_forbidden_secret_filename(name)
}

pub fn is_single_safe_component(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', '\0'])
        && !name.chars().any(char::is_control)
}

pub fn is_nlink_single(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() <= 1
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

pub fn file_dev_ino(meta: &std::fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        (0, 0)
    }
}

#[derive(Debug, Clone)]
pub struct ChildStat {
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
    pub len: u64,
    pub nlink: u64,
    pub dev: u64,
    pub ino: u64,
    pub mtime: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameNoReplaceOutcome {
    Renamed,
    AlreadyExists,
}

#[derive(Debug)]
pub struct PinnedDir {
    #[cfg(unix)]
    fd: std::os::fd::OwnedFd,
    path: std::path::PathBuf,
    dev: u64,
    ino: u64,
}

impl PinnedDir {
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn matches_live_path(&self) -> bool {
        let Ok(meta) = std::fs::symlink_metadata(&self.path) else {
            return false;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return false;
        }
        file_dev_ino(&meta) == (self.dev, self.ino)
    }
}

#[cfg(target_vendor = "apple")]
fn stat_dev_u64(st: &rustix::fs::Stat) -> u64 {
    i64::from(st.st_dev).cast_unsigned()
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn stat_dev_u64(st: &rustix::fs::Stat) -> u64 {
    st.st_dev
}

#[cfg(unix)]
fn stat_to_child_stat(st: rustix::fs::Stat) -> ChildStat {
    let ft = rustix::fs::FileType::from_raw_mode(st.st_mode);
    let mtime = if st.st_mtime >= 0 {
        let secs = u64::try_from(st.st_mtime).ok();
        let nsec = u32::try_from(st.st_mtime_nsec).ok();
        secs.zip(nsec)
            .and_then(|(s, ns)| std::time::UNIX_EPOCH.checked_add(std::time::Duration::new(s, ns)))
    } else {
        None
    };
    ChildStat {
        is_dir: ft == rustix::fs::FileType::Directory,
        is_file: ft == rustix::fs::FileType::RegularFile,
        is_symlink: ft == rustix::fs::FileType::Symlink,
        len: u64::try_from(st.st_size).unwrap_or(u64::MAX),
        nlink: u64::from(st.st_nlink),
        dev: stat_dev_u64(&st),
        ino: st.st_ino,
        mtime,
    }
}

#[cfg(unix)]
fn errno_to_io(err: rustix::io::Errno) -> std::io::Error {
    std::io::Error::from_raw_os_error(err.raw_os_error())
}

#[cfg(unix)]
pub fn open_pinned_dir(path: &std::path::Path) -> std::io::Result<PinnedDir> {
    use rustix::fs::{Mode, OFlags, fstat, open};
    let canon = std::fs::canonicalize(path)?;
    let lmeta = std::fs::symlink_metadata(&canon)?;
    if lmeta.file_type().is_symlink() || !lmeta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path is symlink or non-directory",
        ));
    }
    let fd = open(
        &canon,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_to_io)?;
    let st = fstat(&fd).map_err(errno_to_io)?;
    let cstat = stat_to_child_stat(st);
    if cstat.is_symlink || !cstat.is_dir {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "opened handle is not a directory",
        ));
    }
    let (dev, ino) = file_dev_ino(&lmeta);
    if (cstat.dev, cstat.ino) != (dev, ino) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "directory changed while opening",
        ));
    }
    Ok(PinnedDir {
        fd,
        path: canon,
        dev: cstat.dev,
        ino: cstat.ino,
    })
}

#[cfg(not(unix))]
pub fn open_pinned_dir(path: &std::path::Path) -> std::io::Result<PinnedDir> {
    let canon = std::fs::canonicalize(path)?;
    let meta = std::fs::symlink_metadata(&canon)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path is symlink or non-directory",
        ));
    }
    Ok(PinnedDir {
        path: canon,
        dev: 0,
        ino: 0,
    })
}

#[cfg(unix)]
pub fn open_pinned_dir_exact(path: &std::path::Path) -> std::io::Result<PinnedDir> {
    use rustix::fs::{Mode, OFlags, fstat, open};
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_to_io)?;
    let st = fstat(&fd).map_err(errno_to_io)?;
    let cstat = stat_to_child_stat(st);
    if cstat.is_symlink || !cstat.is_dir {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "opened handle is not a directory",
        ));
    }
    let lmeta = std::fs::symlink_metadata(path)?;
    if lmeta.file_type().is_symlink() || !lmeta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path is symlink or non-directory",
        ));
    }
    let (dev, ino) = file_dev_ino(&lmeta);
    if (cstat.dev, cstat.ino) != (dev, ino) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "directory changed while opening",
        ));
    }
    Ok(PinnedDir {
        fd,
        path: path.to_path_buf(),
        dev: cstat.dev,
        ino: cstat.ino,
    })
}

#[cfg(not(unix))]
pub fn open_pinned_dir_exact(_path: &std::path::Path) -> std::io::Result<PinnedDir> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "exact no-follow directory pinning is unavailable on this platform",
    ))
}

#[cfg(unix)]
pub fn clone_dir_nofollow(dir: &PinnedDir) -> std::io::Result<PinnedDir> {
    use rustix::fs::{Mode, OFlags, fstat, openat};
    let fd = openat(
        &dir.fd,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_to_io)?;
    let st = fstat(&fd).map_err(errno_to_io)?;
    let cstat = stat_to_child_stat(st);
    if cstat.is_symlink || !cstat.is_dir || (cstat.dev, cstat.ino) != (dir.dev, dir.ino) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "pinned directory handle changed",
        ));
    }
    Ok(PinnedDir {
        fd,
        path: dir.path.clone(),
        dev: cstat.dev,
        ino: cstat.ino,
    })
}

#[cfg(not(unix))]
pub fn clone_dir_nofollow(_dir: &PinnedDir) -> std::io::Result<PinnedDir> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "pinned directory cloning requires unix openat",
    ))
}

#[cfg(unix)]
pub fn open_child_dir_nofollow(parent: &PinnedDir, name: &str) -> std::io::Result<PinnedDir> {
    use rustix::fs::{Mode, OFlags, fstat, openat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid directory segment",
        ));
    }
    let fd = openat(
        &parent.fd,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_to_io)?;
    let st = fstat(&fd).map_err(errno_to_io)?;
    let cstat = stat_to_child_stat(st);
    if cstat.is_symlink || !cstat.is_dir {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "child is not a directory",
        ));
    }
    Ok(PinnedDir {
        fd,
        path: parent.path.join(name),
        dev: cstat.dev,
        ino: cstat.ino,
    })
}

#[cfg(not(unix))]
pub fn open_child_dir_nofollow(parent: &PinnedDir, name: &str) -> std::io::Result<PinnedDir> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid directory segment",
        ));
    }
    let child = parent.path.join(name);
    let meta = std::fs::symlink_metadata(&child)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "child is not a directory",
        ));
    }
    Ok(PinnedDir {
        path: child,
        dev: 0,
        ino: 0,
    })
}

#[cfg(unix)]
pub fn ensure_child_dir_0700(parent: &PinnedDir, name: &str) -> std::io::Result<PinnedDir> {
    use rustix::fs::{Mode, fchmod, mkdirat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid directory segment",
        ));
    }
    let mode = Mode::from_raw_mode(0o700);
    let created = match mkdirat(&parent.fd, name, mode) {
        Ok(()) => true,
        Err(rustix::io::Errno::EXIST) => false,
        Err(err) => return Err(errno_to_io(err)),
    };
    let dir = open_child_dir_nofollow(parent, name)?;
    if created {
        fchmod(&dir.fd, mode).map_err(errno_to_io)?;
    }
    Ok(dir)
}

#[cfg(not(unix))]
pub fn ensure_child_dir_0700(parent: &PinnedDir, name: &str) -> std::io::Result<PinnedDir> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid directory segment",
        ));
    }
    let child = parent.path.join(name);
    match std::fs::create_dir(&child) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    open_child_dir_nofollow(parent, name)
}

pub fn set_dir_mode_0700(dir: &PinnedDir) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, fchmod};
        fchmod(&dir.fd, Mode::from_raw_mode(0o700)).map_err(errno_to_io)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(unix)]
pub fn stat_child_nofollow(parent: &PinnedDir, name: &str) -> std::io::Result<ChildStat> {
    use rustix::fs::{AtFlags, statat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid entry segment",
        ));
    }
    let st = statat(&parent.fd, name, AtFlags::SYMLINK_NOFOLLOW).map_err(errno_to_io)?;
    Ok(stat_to_child_stat(st))
}

#[cfg(not(unix))]
pub fn stat_child_nofollow(parent: &PinnedDir, name: &str) -> std::io::Result<ChildStat> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid entry segment",
        ));
    }
    let meta = std::fs::symlink_metadata(parent.path.join(name))?;
    Ok(ChildStat {
        is_dir: meta.file_type().is_dir(),
        is_file: meta.file_type().is_file(),
        is_symlink: meta.file_type().is_symlink(),
        len: meta.len(),
        nlink: 1,
        dev: 0,
        ino: 0,
        mtime: meta.modified().ok(),
    })
}

#[cfg(unix)]
pub fn open_child_file_readonly_nofollow(
    parent: &PinnedDir,
    name: &str,
) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags, openat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid file segment",
        ));
    }
    let fd = openat(
        &parent.fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_to_io)?;
    Ok(std::fs::File::from(fd))
}

#[cfg(not(unix))]
pub fn open_child_file_readonly_nofollow(
    parent: &PinnedDir,
    name: &str,
) -> std::io::Result<std::fs::File> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid file segment",
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000);
    }
    opts.open(parent.path.join(name))
}

#[cfg(unix)]
pub fn create_new_child_file_0600(
    parent: &PinnedDir,
    name: &str,
) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags, openat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid file segment",
        ));
    }
    let fd = openat(
        &parent.fd,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(errno_to_io)?;
    Ok(std::fs::File::from(fd))
}

#[cfg(not(unix))]
pub fn create_new_child_file_0600(
    parent: &PinnedDir,
    name: &str,
) -> std::io::Result<std::fs::File> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid file segment",
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    opts.open(parent.path.join(name))
}

#[cfg(unix)]
pub fn rename_child_noreplace(
    parent: &PinnedDir,
    from: &str,
    to: &str,
) -> std::io::Result<RenameNoReplaceOutcome> {
    use rustix::fs::{RenameFlags, renameat_with};
    if !is_single_safe_component(from) || !is_single_safe_component(to) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid rename segment",
        ));
    }
    match renameat_with(&parent.fd, from, &parent.fd, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(RenameNoReplaceOutcome::Renamed),
        Err(rustix::io::Errno::EXIST) => Ok(RenameNoReplaceOutcome::AlreadyExists),
        Err(err) => Err(errno_to_io(err)),
    }
}

#[cfg(unix)]
pub fn rename_child_replace_nofollow(
    parent: &PinnedDir,
    from: &str,
    to: &str,
    expected_from_dev: u64,
    expected_from_ino: u64,
) -> std::io::Result<()> {
    use rustix::fs::renameat;
    if !is_single_safe_component(from) || !is_single_safe_component(to) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid rename segment",
        ));
    }
    let src_st = stat_child_nofollow(parent, from)?;
    if src_st.is_symlink
        || !src_st.is_file
        || src_st.nlink != 1
        || src_st.dev != expected_from_dev
        || src_st.ino != expected_from_ino
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "temporary source file changed before rename",
        ));
    }
    match stat_child_nofollow(parent, to) {
        Ok(st) => {
            if st.is_symlink || !st.is_file || st.nlink > 1 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "destination must be a regular single-link file",
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    renameat(&parent.fd, from, &parent.fd, to).map_err(errno_to_io)
}

#[cfg(not(unix))]
pub fn rename_child_replace_nofollow(
    _parent: &PinnedDir,
    from: &str,
    to: &str,
    _expected_from_dev: u64,
    _expected_from_ino: u64,
) -> std::io::Result<()> {
    if !is_single_safe_component(from) || !is_single_safe_component(to) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid rename segment",
        ));
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "atomic knowledge folder write requires unix openat/renameat",
    ))
}

#[cfg(not(unix))]
pub fn rename_child_noreplace(
    parent: &PinnedDir,
    from: &str,
    to: &str,
) -> std::io::Result<RenameNoReplaceOutcome> {
    if !is_single_safe_component(from) || !is_single_safe_component(to) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid rename segment",
        ));
    }
    let src = parent.path.join(from);
    let target = parent.path.join(to);
    match std::fs::hard_link(&src, &target) {
        Ok(()) => match std::fs::remove_file(&src) {
            Ok(()) => Ok(RenameNoReplaceOutcome::Renamed),
            Err(e) => {
                let _ = std::fs::remove_file(&target);
                Err(e)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(RenameNoReplaceOutcome::AlreadyExists)
        }
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
pub fn unlink_child_temp(parent: &PinnedDir, name: &str) -> std::io::Result<()> {
    use rustix::fs::{AtFlags, unlinkat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid unlink segment",
        ));
    }
    match unlinkat(&parent.fd, name, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(err) => Err(errno_to_io(err)),
    }
}

#[cfg(not(unix))]
pub fn unlink_child_temp(parent: &PinnedDir, name: &str) -> std::io::Result<()> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid unlink segment",
        ));
    }
    match std::fs::remove_file(parent.path.join(name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
pub fn unlink_child_verified(
    parent: &PinnedDir,
    name: &str,
    expected_dev: u64,
    expected_ino: u64,
) -> std::io::Result<bool> {
    use rustix::fs::{AtFlags, unlinkat};
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid unlink segment",
        ));
    }
    if expected_dev == 0 && expected_ino == 0 {
        return Ok(false);
    }
    let st = match stat_child_nofollow(parent, name) {
        Ok(st) => st,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if st.is_symlink
        || !st.is_file
        || st.nlink != 1
        || st.dev != expected_dev
        || st.ino != expected_ino
    {
        return Ok(false);
    }
    match unlinkat(&parent.fd, name, AtFlags::empty()) {
        Ok(()) => Ok(true),
        Err(rustix::io::Errno::NOENT) => Ok(false),
        Err(err) => Err(errno_to_io(err)),
    }
}

#[cfg(not(unix))]
pub fn unlink_child_verified(
    _parent: &PinnedDir,
    name: &str,
    _expected_dev: u64,
    _expected_ino: u64,
) -> std::io::Result<bool> {
    if !is_single_safe_component(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid unlink segment",
        ));
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "verified unlink requires unix inode/nlink metadata",
    ))
}

#[cfg(unix)]
pub fn visit_dir_names_pinned<F>(dir: &PinnedDir, mut on_entry: F) -> std::io::Result<()>
where
    F: FnMut(Option<&str>) -> std::io::Result<bool>,
{
    use rustix::fs::{Dir, Mode, OFlags, openat};
    let iter_fd = openat(
        &dir.fd,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(errno_to_io)?;
    let reader = Dir::read_from(iter_fd).map_err(errno_to_io)?;
    for entry_res in reader {
        let entry = entry_res.map_err(errno_to_io)?;
        let name = entry.file_name().to_str().ok();
        if matches!(name, Some("." | "..")) {
            continue;
        }
        if !on_entry(name)? {
            break;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn visit_dir_names_pinned<F>(dir: &PinnedDir, mut on_entry: F) -> std::io::Result<()>
where
    F: FnMut(Option<&str>) -> std::io::Result<bool>,
{
    for entry in std::fs::read_dir(&dir.path)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let name = file_name.to_str();
        if matches!(name, Some("." | "..")) {
            continue;
        }
        if !on_entry(name)? {
            break;
        }
    }
    Ok(())
}

pub fn is_eloop_error(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(libc::ELOOP)
    }
    #[cfg(not(unix))]
    {
        let _ = err;
        false
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use http::StatusCode;
    use http::header::{CONTENT_SECURITY_POLICY, X_CONTENT_TYPE_OPTIONS};
    use http_body_util::Full;
    use hyper::Response;

    use super::{
        HeaderValue, NOSNIFF_HEADER_VALUE, RasterImageKind, SANDBOXED_ARTIFACT_CSP,
        content_disposition_header, safe_inline_content_type, validate_artifact_upload,
        with_sandboxed_artifact_headers,
    };

    const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    const VALID_JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
    const VALID_WEBP: &[u8] = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
    const VALID_GIF87: &[u8] = b"GIF87a\x01\x00\x01\x00";
    const VALID_GIF89: &[u8] = b"GIF89a\x01\x00\x01\x00";

    #[test]
    fn with_sandboxed_artifact_headers_enforces_sandbox_csp_and_nosniff() {
        let base = Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_SECURITY_POLICY, "default-src 'self'")
            .body(Full::new(Bytes::from_static(b"<svg/>")))
            .expect("build response");

        let hardened = with_sandboxed_artifact_headers(base);

        assert_eq!(
            hardened
                .headers()
                .get(CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(SANDBOXED_ARTIFACT_CSP)
        );
        assert_eq!(
            hardened
                .headers()
                .get(X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some(NOSNIFF_HEADER_VALUE)
        );
    }

    #[test]
    fn safe_inline_content_type_allows_verified_raster_and_downgrades_active_types() {
        assert_eq!(
            safe_inline_content_type("image/png", VALID_PNG),
            ("image/png", true)
        );
        assert_eq!(
            safe_inline_content_type("IMAGE/JPEG; charset=binary", VALID_JPEG),
            ("image/jpeg", true)
        );
        assert_eq!(
            safe_inline_content_type("image/webp", VALID_WEBP),
            ("image/webp", true)
        );
        assert_eq!(
            safe_inline_content_type("image/gif", VALID_GIF89),
            ("image/gif", true)
        );
        assert_eq!(
            safe_inline_content_type("image/svg+xml", b"<svg onload=alert(1)/>"),
            ("application/octet-stream", false)
        );
        assert_eq!(
            safe_inline_content_type("text/html", b"<!doctype html><script>alert(1)</script>"),
            ("application/octet-stream", false)
        );
        assert_eq!(
            safe_inline_content_type("image/png", b"<script>alert(1)</script>"),
            ("application/octet-stream", false)
        );
    }

    #[test]
    fn validate_artifact_upload_accepts_valid_raster_magic_bytes() {
        assert_eq!(
            validate_artifact_upload(Some("image/png"), "shot.png", VALID_PNG),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/jpeg; charset=binary"), "shot.jpg", VALID_JPEG),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/webp"), "shot.webp", VALID_WEBP),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/gif"), "shot.gif", VALID_GIF87),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("image/gif"), "shot.gif", VALID_GIF89),
            Ok(())
        );
        assert_eq!(
            validate_artifact_upload(Some("application/json"), "summary.json", b"{}"),
            Ok(())
        );
    }

    #[test]
    fn validate_artifact_upload_rejects_forged_or_unsupported_images() {
        let script_png =
            validate_artifact_upload(Some("image/png"), "shot.png", b"<script>alert(1)</script>")
                .expect_err("script body with image/png must fail");
        assert_eq!(script_png.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(script_png.code, "invalid_image_signature");

        let svg_header = validate_artifact_upload(
            Some("image/svg+xml"),
            "shot.svg",
            b"<svg onload=alert(1)></svg>",
        )
        .expect_err("image/svg+xml upload must fail");
        assert_eq!(svg_header.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(svg_header.code, "unsupported_image_type");

        let no_ct_spoof =
            validate_artifact_upload(None, "shot.png", b"<html><script>alert(1)</script></html>")
                .expect_err("png filename with html body must fail");
        assert_eq!(no_ct_spoof.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(no_ct_spoof.code, "invalid_image_signature");

        let ext_mismatch = validate_artifact_upload(Some("image/jpeg"), "shot.png", VALID_JPEG)
            .expect_err("filename/content-type mismatch must fail");
        assert_eq!(ext_mismatch.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(ext_mismatch.code, "image_type_mismatch");

        let fake_webp =
            validate_artifact_upload(Some("image/webp"), "shot.webp", b"RIFF\x24\x00\x00\x00AVI ")
                .expect_err("non-WEBP RIFF must fail");
        assert_eq!(fake_webp.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(fake_webp.code, "invalid_image_signature");
    }

    #[test]
    fn raster_kind_rejects_truncated_headers_without_panicking() {
        assert!(!RasterImageKind::Png.matches_magic(b"\x89PNG"));
        assert!(!RasterImageKind::Jpeg.matches_magic(&[0xff, 0xd8]));
        assert!(!RasterImageKind::Webp.matches_magic(b"RIFF1234"));
        assert!(!RasterImageKind::Gif.matches_magic(b"GIF8"));
        assert_eq!(
            content_disposition_header(false, "a\"b\\c\r\n.html"),
            "attachment; filename=\"a_b_c__.html\""
        );
    }

    #[test]
    fn content_disposition_header_sanitizes_control_chars_and_preserves_utf8() {
        let korean = content_disposition_header(false, "결과.png");
        assert_eq!(
            korean,
            "attachment; filename=\"__.png\"; filename*=UTF-8''%EA%B2%B0%EA%B3%BC.png"
        );
        assert!(HeaderValue::try_from(korean.as_str()).is_ok());

        let control = content_disposition_header(false, "bad\x00name\x7f.png");
        assert_eq!(control, "attachment; filename=\"bad_name_.png\"");
        assert!(HeaderValue::try_from(control.as_str()).is_ok());

        let mixed = content_disposition_header(true, "결과 \x00\x7f\"\\.png");
        assert_eq!(
            mixed,
            "inline; filename=\"__ ____.png\"; filename*=UTF-8''%EA%B2%B0%EA%B3%BC%20__%22%5C.png"
        );
        assert!(HeaderValue::try_from(mixed.as_str()).is_ok());
    }
}
