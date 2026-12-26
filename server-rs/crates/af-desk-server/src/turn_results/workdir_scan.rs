use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use af_protocol::policy::{
    fold_path_case, is_protected_write_target, normalize_slash_path, path_equals_or_under_folded,
    resolve_path_for_policy_strict,
};
use sha2::{Digest, Sha256};

use crate::artifact_security::{
    is_eloop_error, is_forbidden_secret_filename, open_readonly_nofollow,
};
use crate::git_env::git_std_command;
use crate::policy_shadow::{
    LoginGuard, collect_protected_login_dirs_with_home, is_forbidden_config_relative_path,
};
use crate::vault::scrub_std_command_env;

pub const START_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(3);
pub const PREHASH_TOTAL_BUDGET_BYTES: u64 = 32 * 1024 * 1024;
const END_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_PREHASH_FILE_BYTES: u64 = 20 * 1024 * 1024;
const HASH_CHUNK_BYTES: usize = 64 * 1024;
const MAX_GIT_STDOUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_GIT_STDERR_BYTES: usize = 64 * 1024;
const MAX_WALK_ENTRIES: usize = 100_000;

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "svg"];

pub const TARGET_EXTENSIONS: &[&str] = &[
    "md", "txt", "pdf", "html", "docx", "pptx", "csv", "tsv", "xlsx", "png", "jpg", "jpeg", "webp",
    "gif", "svg", "mp3", "wav", "m4a", "mp4", "mov", "webm",
];

fn resolve_path_for_guard(path: &Path) -> Option<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    resolve_path_for_policy_strict(&abs)
}

pub fn normalized_extension(rel_path: &str) -> Option<String> {
    Path::new(rel_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| !ext.is_empty())
        .map(str::to_ascii_lowercase)
}

pub fn is_target_extension(rel_path: &str) -> bool {
    normalized_extension(rel_path).is_some_and(|ext| TARGET_EXTENSIONS.contains(&ext.as_str()))
}

pub fn is_image_extension(rel_path: &str) -> bool {
    normalized_extension(rel_path).is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.as_str()))
}

pub fn artifact_kind_for_name(rel_path: &str) -> &'static str {
    if is_image_extension(rel_path) {
        "image"
    } else {
        "file"
    }
}

pub fn media_type_for_name(rel_path: &str) -> String {
    match normalized_extension(rel_path).as_deref() {
        Some("md") => "text/markdown".to_string(),
        Some("txt") => "text/plain".to_string(),
        Some("pdf") => "application/pdf".to_string(),
        Some("html") => "text/html".to_string(),
        Some("docx") => {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document".to_string()
        }
        Some("pptx") => {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation".to_string()
        }
        Some("csv") => "text/csv".to_string(),
        Some("tsv") => "text/tab-separated-values".to_string(),
        Some("xlsx") => {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_string()
        }
        Some("png") => "image/png".to_string(),
        Some("jpg" | "jpeg") => "image/jpeg".to_string(),
        Some("webp") => "image/webp".to_string(),
        Some("gif") => "image/gif".to_string(),
        Some("svg") => "image/svg+xml".to_string(),
        Some("mp3") => "audio/mpeg".to_string(),
        Some("wav") => "audio/wav".to_string(),
        Some("m4a") => "audio/mp4".to_string(),
        Some("mp4") => "video/mp4".to_string(),
        Some("mov") => "video/quicktime".to_string(),
        Some("webm") => "video/webm".to_string(),
        _ => "application/octet-stream".to_string(),
    }
}

pub fn normalize_relative_name(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.chars().any(char::is_control)
        || raw.starts_with('/')
        || raw.starts_with('\\')
    {
        return None;
    }
    if Path::new(raw)
        .components()
        .any(|comp| matches!(comp, Component::Prefix(_) | Component::RootDir))
    {
        return None;
    }
    let replaced = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        if parts.is_empty()
            && seg.len() == 2
            && seg.as_bytes()[0].is_ascii_alphabetic()
            && seg.as_bytes()[1] == b':'
        {
            return None;
        }
        parts.push(seg);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub(crate) struct ExclusionGuard {
    login_guard: LoginGuard,
    protected_login_dirs: Vec<String>,
    canon_data_dir: Option<PathBuf>,
}

impl ExclusionGuard {
    pub(crate) fn new(data_dir: &Path, home: Option<&str>) -> Self {
        Self {
            login_guard: LoginGuard::for_home(data_dir, home),
            protected_login_dirs: collect_protected_login_dirs_with_home(data_dir, home),
            canon_data_dir: resolve_path_for_guard(data_dir),
        }
    }

    pub(crate) fn blocks_by_name(&self, path: &Path) -> bool {
        self.login_guard.blocks_by_name(path)
    }

    pub(crate) fn is_excluded_dir_segment(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            ".git" | ".agent-flow" | ".ssh" | ".aws" | ".gnupg" | ".kube"
        )
    }

    pub(crate) fn is_excluded_relative_path(&self, rel: &Path) -> bool {
        if is_protected_write_target(&rel.to_string_lossy(), &[])
            || is_forbidden_config_relative_path(rel)
        {
            return true;
        }
        for comp in rel.components() {
            match comp {
                Component::Normal(seg) => {
                    let Some(text) = seg.to_str() else {
                        return true;
                    };
                    if Self::is_excluded_dir_segment(text) {
                        return true;
                    }
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return true;
                }
            }
        }
        rel.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_forbidden_secret_filename)
    }

    pub(crate) fn is_excluded_abs_path(&self, abs: &Path) -> bool {
        if self.login_guard.blocks_by_name(abs) {
            return true;
        }
        let Some(resolved) = resolve_path_for_guard(abs) else {
            return true;
        };
        let Some(canon_data) = self.canon_data_dir.as_deref() else {
            return true;
        };
        if resolved.starts_with(canon_data) {
            return true;
        }
        let target_folded = fold_path_case(&normalize_slash_path(&resolved.to_string_lossy()));
        if self.protected_login_dirs.iter().any(|dir| {
            let dir_folded = fold_path_case(&normalize_slash_path(dir));
            path_equals_or_under_folded(&target_folded, &dir_folded)
        }) {
            return true;
        }
        resolved
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_forbidden_secret_filename)
    }
}

pub(crate) enum OpenSourceError {
    UnsafePath,
    InvalidPath,
    FileTooLarge,
    Io(String),
}

pub(crate) fn open_source_nofollow(
    canonical_root: &Path,
    norm_name: &str,
    guard: &ExclusionGuard,
    max_bytes: u64,
) -> Result<(File, u64), OpenSourceError> {
    let rel_path = Path::new(norm_name);
    if guard.is_excluded_relative_path(rel_path) {
        return Err(OpenSourceError::UnsafePath);
    }
    let comps: Vec<Component<'_>> = rel_path.components().collect();
    if comps.is_empty() {
        return Err(OpenSourceError::InvalidPath);
    }
    let last_idx = comps.len() - 1;
    let mut current_path = canonical_root.to_path_buf();
    let mut lstat_meta = None;
    for (idx, comp) in comps.iter().enumerate() {
        let Component::Normal(seg) = comp else {
            return Err(OpenSourceError::InvalidPath);
        };
        current_path.push(seg);
        let meta =
            fs::symlink_metadata(&current_path).map_err(|e| OpenSourceError::Io(e.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(OpenSourceError::UnsafePath);
        }
        if idx < last_idx {
            if !meta.file_type().is_dir() {
                return Err(OpenSourceError::UnsafePath);
            }
        } else {
            if !meta.file_type().is_file() {
                return Err(OpenSourceError::UnsafePath);
            }
            if meta.len() > max_bytes {
                return Err(OpenSourceError::FileTooLarge);
            }
            lstat_meta = Some(meta);
        }
    }
    let Some(lstat_meta) = lstat_meta else {
        return Err(OpenSourceError::InvalidPath);
    };

    let file = match open_readonly_nofollow(&current_path) {
        Ok(file) => file,
        Err(err) if is_eloop_error(&err) => {
            return Err(OpenSourceError::UnsafePath);
        }
        Err(err) => return Err(OpenSourceError::Io(err.to_string())),
    };
    let open_meta = file
        .metadata()
        .map_err(|e| OpenSourceError::Io(e.to_string()))?;
    if open_meta.file_type().is_symlink()
        || !open_meta.file_type().is_file()
        || !same_file_id(&lstat_meta, &open_meta)
    {
        return Err(OpenSourceError::UnsafePath);
    }
    if open_meta.len() > max_bytes {
        return Err(OpenSourceError::FileTooLarge);
    }
    let canon_target =
        fs::canonicalize(&current_path).map_err(|e| OpenSourceError::Io(e.to_string()))?;
    if !canon_target.starts_with(canonical_root) || guard.is_excluded_abs_path(&canon_target) {
        return Err(OpenSourceError::UnsafePath);
    }
    let canon_meta =
        fs::symlink_metadata(&canon_target).map_err(|e| OpenSourceError::Io(e.to_string()))?;
    if canon_meta.file_type().is_symlink()
        || !canon_meta.file_type().is_file()
        || !same_file_id(&canon_meta, &open_meta)
    {
        return Err(OpenSourceError::UnsafePath);
    }
    Ok((file, open_meta.len()))
}

#[cfg(unix)]
fn same_file_id(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file_id(_a: &fs::Metadata, _b: &fs::Metadata) -> bool {
    true
}

pub(crate) fn finish_sha256_hex(hasher: Sha256) -> String {
    let mut hex = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotEntry {
    pub size: u64,
    pub mtime: Option<SystemTime>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WorkdirSnapshot {
    pub canonical_root: PathBuf,
    pub entries: BTreeMap<String, SnapshotEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    InvalidWorkdir(String),
    ProtectedWorkdir,
    TimedOut,
    Io(String),
    Git(String),
    Join(String),
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidWorkdir(msg) => write!(f, "invalid workdir: {msg}"),
            Self::ProtectedWorkdir => f.write_str("workdir is protected"),
            Self::TimedOut => f.write_str("snapshot timed out"),
            Self::Io(msg) => write!(f, "snapshot io error: {msg}"),
            Self::Git(msg) => write!(f, "snapshot git error: {msg}"),
            Self::Join(msg) => write!(f, "snapshot task join error: {msg}"),
        }
    }
}

impl std::error::Error for SnapshotError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub name: String,
    pub size: u64,
    pub mtime: Option<SystemTime>,
    pub kind: ChangeKind,
    pub previous_sha256: Option<String>,
}

pub async fn capture_snapshot_async(
    workdir: PathBuf,
    data_dir: PathBuf,
) -> Result<WorkdirSnapshot, SnapshotError> {
    tokio::task::spawn_blocking(move || capture_snapshot(&workdir, &data_dir))
        .await
        .map_err(|err| SnapshotError::Join(err.to_string()))?
}

pub fn capture_snapshot(workdir: &Path, data_dir: &Path) -> Result<WorkdirSnapshot, SnapshotError> {
    let home = std::env::var("HOME").ok();
    capture_snapshot_inner(
        workdir,
        data_dir,
        home.as_deref(),
        Instant::now() + START_SNAPSHOT_TIMEOUT,
        true,
    )
}

pub fn diff_snapshots(before: &WorkdirSnapshot, after: &WorkdirSnapshot) -> Vec<ChangedFile> {
    let mut changed = Vec::new();
    for (name, after_entry) in &after.entries {
        match before.entries.get(name) {
            None => changed.push(ChangedFile {
                name: name.clone(),
                size: after_entry.size,
                mtime: after_entry.mtime,
                kind: ChangeKind::Added,
                previous_sha256: None,
            }),
            Some(prev)
                if prev.size != after_entry.size
                    || prev.mtime != after_entry.mtime
                    || after_entry.mtime.is_none() =>
            {
                changed.push(ChangedFile {
                    name: name.clone(),
                    size: after_entry.size,
                    mtime: after_entry.mtime,
                    kind: ChangeKind::Modified,
                    previous_sha256: (prev.size == after_entry.size)
                        .then(|| prev.sha256.clone())
                        .flatten(),
                });
            }
            Some(_) => {}
        }
    }
    changed
}

pub async fn capture_changed_files_async(
    before: WorkdirSnapshot,
    data_dir: PathBuf,
) -> Result<(WorkdirSnapshot, Vec<ChangedFile>), SnapshotError> {
    tokio::task::spawn_blocking(move || {
        let home = std::env::var("HOME").ok();
        let after = capture_snapshot_inner(
            &before.canonical_root,
            &data_dir,
            home.as_deref(),
            Instant::now() + END_SNAPSHOT_TIMEOUT,
            false,
        )?;
        let changed = diff_snapshots(&before, &after);
        Ok((after, changed))
    })
    .await
    .map_err(|err| SnapshotError::Join(err.to_string()))?
}

fn capture_snapshot_inner(
    workdir: &Path,
    data_dir: &Path,
    home: Option<&str>,
    deadline: Instant,
    prehash: bool,
) -> Result<WorkdirSnapshot, SnapshotError> {
    if workdir.as_os_str().is_empty() || workdir.to_string_lossy().contains('\0') {
        return Err(SnapshotError::InvalidWorkdir(
            "workdir path is empty or contains NUL".to_string(),
        ));
    }
    let guard = ExclusionGuard::new(data_dir, home);
    if guard.blocks_by_name(workdir) {
        return Err(SnapshotError::ProtectedWorkdir);
    }
    let canonical_root =
        fs::canonicalize(workdir).map_err(|err| SnapshotError::InvalidWorkdir(err.to_string()))?;
    let root_meta = fs::symlink_metadata(&canonical_root)
        .map_err(|err| SnapshotError::InvalidWorkdir(err.to_string()))?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(SnapshotError::InvalidWorkdir(
            "workdir must be a directory".to_string(),
        ));
    }
    if canonical_root.parent().is_none() || guard.is_excluded_abs_path(&canonical_root) {
        return Err(SnapshotError::ProtectedWorkdir);
    }

    let mut entries = match git_ls_files(&canonical_root, deadline)? {
        Some(paths) => collect_from_git_paths(&canonical_root, &paths, &guard, deadline)?,
        None => collect_by_walk(&canonical_root, &guard, deadline)?,
    };
    if prehash {
        prehash_smallest_entries(&canonical_root, &mut entries, &guard, deadline);
    }
    Ok(WorkdirSnapshot {
        canonical_root,
        entries,
    })
}

fn git_ls_files(
    canonical_root: &Path,
    deadline: Instant,
) -> Result<Option<Vec<String>>, SnapshotError> {
    let mut cmd = git_std_command();
    scrub_std_command_env(&mut cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(canonical_root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.quotepath=false",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(SnapshotError::Git(format!("failed to spawn git: {err}"))),
    };
    let (status, stdout, stderr) = wait_git_child(child, deadline)?;
    if !status.success() {
        let err_text = String::from_utf8_lossy(&stderr).to_ascii_lowercase();
        if err_text.contains("not a git repository") {
            return Ok(None);
        }
        return Err(SnapshotError::Git(format!(
            "git ls-files exited with {}: {}",
            status.code().unwrap_or(-1),
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    let paths = stdout
        .split(|&b| b == 0)
        .filter(|chunk| !chunk.is_empty())
        .filter_map(|chunk| std::str::from_utf8(chunk).ok())
        .map(str::to_string)
        .collect();
    Ok(Some(paths))
}

fn read_pipe_bounded<R: Read>(mut pipe: R, max_bytes: usize, overflow: &AtomicBool) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; HASH_CHUNK_BYTES];
    loop {
        if overflow.load(Ordering::Relaxed) {
            break;
        }
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let remaining = max_bytes.saturating_sub(buf.len());
                if n > remaining {
                    buf.extend_from_slice(&chunk[..remaining]);
                    overflow.store(true, Ordering::Relaxed);
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    buf
}

fn wait_git_child(
    mut child: Child,
    deadline: Instant,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), SnapshotError> {
    let overflow = Arc::new(AtomicBool::new(false));
    let stdout_pipe = child.stdout.take();
    let stdout_overflow = Arc::clone(&overflow);
    let stdout_handle = thread::spawn(move || {
        stdout_pipe
            .map(|pipe| read_pipe_bounded(pipe, MAX_GIT_STDOUT_BYTES, &stdout_overflow))
            .unwrap_or_default()
    });
    let stderr_pipe = child.stderr.take();
    let stderr_overflow = Arc::clone(&overflow);
    let stderr_handle = thread::spawn(move || {
        stderr_pipe
            .map(|pipe| read_pipe_bounded(pipe, MAX_GIT_STDERR_BYTES, &stderr_overflow))
            .unwrap_or_default()
    });

    let status = loop {
        if overflow.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Err(SnapshotError::Git(
                "git ls-files output exceeded limit".to_string(),
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(SnapshotError::TimedOut);
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(SnapshotError::Git(format!("git wait failed: {err}")));
            }
        }
    };
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    if overflow.load(Ordering::Relaxed) {
        return Err(SnapshotError::Git(
            "git ls-files output exceeded limit".to_string(),
        ));
    }
    Ok((status, stdout, stderr))
}

fn collect_from_git_paths(
    canonical_root: &Path,
    paths: &[String],
    guard: &ExclusionGuard,
    deadline: Instant,
) -> Result<BTreeMap<String, SnapshotEntry>, SnapshotError> {
    let mut entries = BTreeMap::new();
    for raw in paths {
        if Instant::now() >= deadline {
            return Err(SnapshotError::TimedOut);
        }
        let Some(rel) = normalize_relative_name(raw) else {
            continue;
        };
        if !is_target_extension(&rel) || guard.is_excluded_relative_path(Path::new(&rel)) {
            continue;
        }
        let Some(meta) = safe_regular_meta(canonical_root, &rel) else {
            continue;
        };
        let abs = canonical_root.join(&rel);
        if guard.is_excluded_abs_path(&abs) {
            continue;
        }
        entries.insert(
            rel,
            SnapshotEntry {
                size: meta.len(),
                mtime: meta.modified().ok(),
                sha256: None,
            },
        );
    }
    Ok(entries)
}

fn safe_regular_meta(canonical_root: &Path, rel: &str) -> Option<fs::Metadata> {
    let comps: Vec<Component<'_>> = Path::new(rel).components().collect();
    if comps.is_empty() {
        return None;
    }
    let last_idx = comps.len() - 1;
    let mut current = canonical_root.to_path_buf();
    for (idx, comp) in comps.iter().enumerate() {
        let Component::Normal(seg) = comp else {
            return None;
        };
        current.push(seg);
        let meta = fs::symlink_metadata(&current).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        if idx < last_idx {
            if !meta.file_type().is_dir() {
                return None;
            }
        } else {
            return meta.file_type().is_file().then_some(meta);
        }
    }
    None
}

fn collect_by_walk(
    canonical_root: &Path,
    guard: &ExclusionGuard,
    deadline: Instant,
) -> Result<BTreeMap<String, SnapshotEntry>, SnapshotError> {
    let mut entries = BTreeMap::new();
    let mut visited: usize = 0;
    let mut stack = vec![(String::new(), canonical_root.to_path_buf())];
    while let Some((parent_rel, dir_path)) = stack.pop() {
        if Instant::now() >= deadline {
            return Err(SnapshotError::TimedOut);
        }
        let read_dir = match fs::read_dir(&dir_path) {
            Ok(iter) => iter,
            Err(err)
                if matches!(
                    err.kind(),
                    ErrorKind::NotFound | ErrorKind::PermissionDenied
                ) =>
            {
                continue;
            }
            Err(err) => return Err(SnapshotError::Io(err.to_string())),
        };
        for item in read_dir {
            if Instant::now() >= deadline {
                return Err(SnapshotError::TimedOut);
            }
            visited = visited.saturating_add(1);
            if visited > MAX_WALK_ENTRIES {
                return Err(SnapshotError::Io(
                    "workdir entry limit exceeded".to_string(),
                ));
            }
            let entry = match item {
                Ok(entry) => entry,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::NotFound | ErrorKind::PermissionDenied
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(SnapshotError::Io(err.to_string())),
            };
            let raw_name = entry.file_name();
            let Some(name) = raw_name.to_str() else {
                continue;
            };
            if ExclusionGuard::is_excluded_dir_segment(name) {
                continue;
            }
            let child_path = entry.path();
            let meta = match fs::symlink_metadata(&child_path) {
                Ok(meta) => meta,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::NotFound | ErrorKind::PermissionDenied
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(SnapshotError::Io(err.to_string())),
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                continue;
            }
            let rel = if parent_rel.is_empty() {
                name.to_string()
            } else {
                format!("{parent_rel}/{name}")
            };
            let Some(rel) = normalize_relative_name(&rel) else {
                continue;
            };
            if file_type.is_dir() {
                if !guard.blocks_by_name(&child_path) {
                    stack.push((rel, child_path));
                }
            } else if file_type.is_file()
                && is_target_extension(&rel)
                && !guard.is_excluded_relative_path(Path::new(&rel))
                && !guard.is_excluded_abs_path(&child_path)
            {
                entries.insert(
                    rel,
                    SnapshotEntry {
                        size: meta.len(),
                        mtime: meta.modified().ok(),
                        sha256: None,
                    },
                );
            }
        }
    }
    Ok(entries)
}

fn prehash_smallest_entries(
    canonical_root: &Path,
    entries: &mut BTreeMap<String, SnapshotEntry>,
    guard: &ExclusionGuard,
    deadline: Instant,
) {
    let mut ordered: Vec<(u64, String)> = entries
        .iter()
        .filter(|(_, entry)| entry.size <= MAX_PREHASH_FILE_BYTES)
        .map(|(name, entry)| (entry.size, name.clone()))
        .collect();
    ordered.sort();

    let mut hashed_total: u64 = 0;
    let mut buf = [0u8; HASH_CHUNK_BYTES];
    for (size, name) in ordered {
        if Instant::now() >= deadline
            || hashed_total.saturating_add(size) > PREHASH_TOTAL_BUDGET_BYTES
        {
            break;
        }
        let Ok((mut file, open_len)) =
            open_source_nofollow(canonical_root, &name, guard, MAX_PREHASH_FILE_BYTES)
        else {
            continue;
        };
        if hashed_total.saturating_add(open_len) > PREHASH_TOTAL_BUDGET_BYTES {
            break;
        }
        let mut hasher = Sha256::new();
        let mut bytes_read: u64 = 0;
        let ok = loop {
            if Instant::now() >= deadline {
                return;
            }
            match file.read(&mut buf) {
                Ok(0) => break true,
                Ok(n) => {
                    let next = bytes_read.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                    if next > MAX_PREHASH_FILE_BYTES
                        || hashed_total.saturating_add(next) > PREHASH_TOTAL_BUDGET_BYTES
                    {
                        break false;
                    }
                    hasher.update(&buf[..n]);
                    bytes_read = next;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break false,
            }
        };
        if ok && bytes_read == open_len {
            hashed_total = hashed_total.saturating_add(bytes_read);
            if let Some(entry) = entries.get_mut(&name) {
                entry.sha256 = Some(finish_sha256_hex(hasher));
            }
        }
    }
}
