use std::collections::BTreeMap;
use std::ffi::OsStr;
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

use super::content_filter::{
    is_valid_result_bytes, max_validated_bytes_for_ext, max_validated_bytes_for_name,
};
use crate::artifact_security::{
    PinnedDir, file_dev_ino, is_eloop_error, is_forbidden_secret_filename, is_nlink_single,
    is_single_safe_component, open_child_dir_nofollow, open_child_file_readonly_nofollow,
    open_pinned_dir, stat_child_nofollow, visit_dir_names_pinned,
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
    "md", "txt", "pdf", "html", "docx", "pptx", "csv", "tsv", "xlsx", "json", "ipynb", "png",
    "jpg", "jpeg", "webp", "gif", "svg", "mp3", "wav", "m4a", "mp4", "mov", "webm",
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
        Some("json") => "application/json".to_string(),
        Some("ipynb") => "application/x-ipynb+json".to_string(),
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

fn split_safe_segments(norm_name: &str) -> Option<Vec<&str>> {
    let mut segs = Vec::new();
    for comp in Path::new(norm_name).components() {
        let Component::Normal(os_seg) = comp else {
            return None;
        };
        let seg = os_seg.to_str()?;
        if seg.is_empty() || matches!(seg, "." | "..") {
            return None;
        }
        segs.push(seg);
    }
    (!segs.is_empty()).then_some(segs)
}

fn open_parent_dir_pinned(
    root_dir: &PinnedDir,
    segs: &[&str],
) -> Result<(Option<PinnedDir>, String), OpenSourceError> {
    let (file_name, parent_segs) = segs.split_last().ok_or(OpenSourceError::InvalidPath)?;
    let mut current: Option<PinnedDir> = None;
    for seg in parent_segs {
        let parent_ref = current.as_ref().unwrap_or(root_dir);
        let st = match stat_child_nofollow(parent_ref, seg) {
            Ok(st) => st,
            Err(err) if is_eloop_error(&err) => return Err(OpenSourceError::UnsafePath),
            Err(err) => return Err(OpenSourceError::Io(err.to_string())),
        };
        if st.is_symlink || !st.is_dir {
            return Err(OpenSourceError::UnsafePath);
        }
        let next = match open_child_dir_nofollow(parent_ref, seg) {
            Ok(dir) => dir,
            Err(err) if is_eloop_error(&err) => return Err(OpenSourceError::UnsafePath),
            Err(err) => return Err(OpenSourceError::Io(err.to_string())),
        };
        current = Some(next);
    }
    Ok((current, (*file_name).to_string()))
}

pub(crate) fn open_source_nofollow(
    root_dir: &PinnedDir,
    norm_name: &str,
    guard: &ExclusionGuard,
    max_bytes: u64,
) -> Result<(File, u64), OpenSourceError> {
    let rel_path = Path::new(norm_name);
    if guard.is_excluded_relative_path(rel_path) {
        return Err(OpenSourceError::UnsafePath);
    }
    let segs = split_safe_segments(norm_name).ok_or(OpenSourceError::InvalidPath)?;
    let (parent_owned, file_name) = open_parent_dir_pinned(root_dir, &segs)?;
    let parent_ref = parent_owned.as_ref().unwrap_or(root_dir);

    let lstat = match stat_child_nofollow(parent_ref, &file_name) {
        Ok(st) => st,
        Err(err) if is_eloop_error(&err) => return Err(OpenSourceError::UnsafePath),
        Err(err) => return Err(OpenSourceError::Io(err.to_string())),
    };
    if lstat.is_symlink || !lstat.is_file || lstat.nlink > 1 {
        return Err(OpenSourceError::UnsafePath);
    }
    if lstat.len > max_bytes {
        return Err(OpenSourceError::FileTooLarge);
    }

    let file = match open_child_file_readonly_nofollow(parent_ref, &file_name) {
        Ok(file) => file,
        Err(err) if is_eloop_error(&err) => return Err(OpenSourceError::UnsafePath),
        Err(err) => return Err(OpenSourceError::Io(err.to_string())),
    };
    let open_meta = file
        .metadata()
        .map_err(|e| OpenSourceError::Io(e.to_string()))?;
    if open_meta.file_type().is_symlink()
        || !open_meta.file_type().is_file()
        || !is_nlink_single(&open_meta)
        || file_dev_ino(&open_meta) != (lstat.dev, lstat.ino)
    {
        return Err(OpenSourceError::UnsafePath);
    }
    if open_meta.len() > max_bytes {
        return Err(OpenSourceError::FileTooLarge);
    }
    if !root_dir.matches_live_path() || guard.is_excluded_abs_path(&root_dir.path().join(norm_name))
    {
        return Err(OpenSourceError::UnsafePath);
    }
    Ok((file, open_meta.len()))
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

#[derive(Debug)]
pub struct WorkdirSnapshot {
    pub root_dir: Arc<PinnedDir>,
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
        None,
    )
}

pub fn diff_snapshots(before: &WorkdirSnapshot, after: &WorkdirSnapshot) -> Vec<ChangedFile> {
    let mut changed = Vec::new();
    let mut deferred = Vec::new();
    for (name, after_entry) in &after.entries {
        match before.entries.get(name) {
            None => changed.push(ChangedFile {
                name: name.clone(),
                size: after_entry.size,
                mtime: after_entry.mtime,
                kind: ChangeKind::Added,
                previous_sha256: None,
            }),
            Some(prev) if prev.size != after_entry.size => changed.push(ChangedFile {
                name: name.clone(),
                size: after_entry.size,
                mtime: after_entry.mtime,
                kind: ChangeKind::Modified,
                previous_sha256: None,
            }),
            Some(prev) => {
                let mtime_changed = prev.mtime != after_entry.mtime;
                if let Some(prev_sha) = prev.sha256.as_ref() {
                    let entry = ChangedFile {
                        name: name.clone(),
                        size: after_entry.size,
                        mtime: after_entry.mtime,
                        kind: ChangeKind::Modified,
                        previous_sha256: Some(prev_sha.clone()),
                    };
                    if mtime_changed {
                        changed.push(entry);
                    } else {
                        deferred.push(entry);
                    }
                } else if mtime_changed && max_validated_bytes_for_name(name).is_some() {
                    changed.push(ChangedFile {
                        name: name.clone(),
                        size: after_entry.size,
                        mtime: after_entry.mtime,
                        kind: ChangeKind::Modified,
                        previous_sha256: None,
                    });
                }
            }
        }
    }
    changed.extend(deferred);
    changed
}

pub async fn capture_changed_files_async(
    before: WorkdirSnapshot,
    data_dir: PathBuf,
) -> Result<(WorkdirSnapshot, Vec<ChangedFile>), SnapshotError> {
    tokio::task::spawn_blocking(move || {
        let home = std::env::var("HOME").ok();
        let after = capture_snapshot_inner(
            before.root_dir.path(),
            &data_dir,
            home.as_deref(),
            Instant::now() + END_SNAPSHOT_TIMEOUT,
            false,
            Some(Arc::clone(&before.root_dir)),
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
    existing_root: Option<Arc<PinnedDir>>,
) -> Result<WorkdirSnapshot, SnapshotError> {
    let guard = ExclusionGuard::new(data_dir, home);
    let root_dir = match existing_root {
        Some(pinned) => {
            if !pinned.matches_live_path() {
                return Err(SnapshotError::InvalidWorkdir(
                    "workdir replaced during turn".to_string(),
                ));
            }
            if pinned.path().parent().is_none() || guard.is_excluded_abs_path(pinned.path()) {
                return Err(SnapshotError::ProtectedWorkdir);
            }
            pinned
        }
        None => {
            if workdir.as_os_str().is_empty() || workdir.to_string_lossy().contains('\0') {
                return Err(SnapshotError::InvalidWorkdir(
                    "workdir path is empty or contains NUL".to_string(),
                ));
            }
            if guard.blocks_by_name(workdir) {
                return Err(SnapshotError::ProtectedWorkdir);
            }
            let pinned = open_pinned_dir(workdir)
                .map_err(|e| SnapshotError::InvalidWorkdir(e.to_string()))?;
            if pinned.path().parent().is_none() || guard.is_excluded_abs_path(pinned.path()) {
                return Err(SnapshotError::ProtectedWorkdir);
            }
            Arc::new(pinned)
        }
    };

    let mut entries = match git_ls_files(&root_dir, deadline, None)? {
        Some(paths) => collect_from_git_paths(&root_dir, &paths, &guard, deadline)?,
        None => collect_by_walk(&root_dir, &guard, deadline)?,
    };
    if prehash {
        prehash_smallest_entries(&root_dir, &mut entries, &guard, deadline);
    }
    Ok(WorkdirSnapshot { root_dir, entries })
}

fn has_git_marker_in_ancestors(start: &Path) -> bool {
    start
        .ancestors()
        .any(|dir| fs::symlink_metadata(dir.join(".git")).is_ok())
}

fn configure_git_cmd(cmd: &mut std::process::Command, root_path: &Path) {
    scrub_std_command_env(cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .arg("-C")
        .arg(root_path);
}

fn git_is_inside_work_tree(
    root_path: &Path,
    deadline: Instant,
    git_bin: Option<&OsStr>,
) -> Result<bool, SnapshotError> {
    let mut cmd = match git_bin {
        Some(bin) => std::process::Command::new(bin),
        None => git_std_command(),
    };
    configure_git_cmd(&mut cmd, root_path);
    cmd.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "rev-parse",
        "--is-inside-work-tree",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return if has_git_marker_in_ancestors(root_path) {
                Err(SnapshotError::Git(
                    "git unavailable in git repository".to_string(),
                ))
            } else {
                Ok(false)
            };
        }
        Err(err) => return Err(SnapshotError::Git(format!("failed to spawn git: {err}"))),
    };
    let (status, stdout, stderr) = wait_git_child(child, deadline)?;
    if status.success() {
        return Ok(String::from_utf8_lossy(&stdout).trim() == "true");
    }
    if status.code() == Some(128) && !has_git_marker_in_ancestors(root_path) {
        return Ok(false);
    }
    let err_text = String::from_utf8_lossy(&stderr).trim().to_string();
    Err(SnapshotError::Git(format!(
        "git rev-parse exited with {}: {err_text}",
        status.code().unwrap_or(-1)
    )))
}

fn git_ls_files(
    root_dir: &PinnedDir,
    deadline: Instant,
    git_bin: Option<&OsStr>,
) -> Result<Option<Vec<String>>, SnapshotError> {
    if !root_dir.matches_live_path() {
        return Err(SnapshotError::InvalidWorkdir(
            "workdir replaced during turn".to_string(),
        ));
    }
    let mut cmd = match git_bin {
        Some(bin) => std::process::Command::new(bin),
        None => git_std_command(),
    };
    configure_git_cmd(&mut cmd, root_dir.path());
    cmd.args([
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
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return if has_git_marker_in_ancestors(root_dir.path()) {
                Err(SnapshotError::Git(
                    "git unavailable in git repository".to_string(),
                ))
            } else {
                Ok(None)
            };
        }
        Err(err) => return Err(SnapshotError::Git(format!("failed to spawn git: {err}"))),
    };
    let (status, stdout, stderr) = wait_git_child(child, deadline)?;
    if !status.success() {
        if !git_is_inside_work_tree(root_dir.path(), deadline, git_bin)? {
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
    root_dir: &PinnedDir,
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
        let Some(segs) = split_safe_segments(&rel) else {
            continue;
        };
        let Ok((parent_owned, file_name)) = open_parent_dir_pinned(root_dir, &segs) else {
            continue;
        };
        let parent_ref = parent_owned.as_ref().unwrap_or(root_dir);
        let Ok(st) = stat_child_nofollow(parent_ref, &file_name) else {
            continue;
        };
        if st.is_symlink || !st.is_file || st.nlink > 1 {
            continue;
        }
        if max_validated_bytes_for_name(&rel).is_some_and(|max_bytes| st.len > max_bytes) {
            continue;
        }
        if !root_dir.matches_live_path() {
            return Err(SnapshotError::InvalidWorkdir(
                "workdir replaced during turn".to_string(),
            ));
        }
        if guard.is_excluded_abs_path(&root_dir.path().join(&rel)) {
            continue;
        }
        entries.insert(
            rel,
            SnapshotEntry {
                size: st.len,
                mtime: st.mtime,
                sha256: None,
            },
        );
    }
    Ok(entries)
}

fn open_subdir_nofollow(root_dir: &PinnedDir, rel: &str) -> Result<PinnedDir, SnapshotError> {
    let segs = split_safe_segments(rel)
        .ok_or_else(|| SnapshotError::InvalidWorkdir("invalid subdir path".to_string()))?;
    let mut current: Option<PinnedDir> = None;
    for seg in segs {
        let parent_ref = current.as_ref().unwrap_or(root_dir);
        let next = open_child_dir_nofollow(parent_ref, seg)
            .map_err(|err| SnapshotError::Io(err.to_string()))?;
        current = Some(next);
    }
    current.ok_or_else(|| SnapshotError::InvalidWorkdir("empty subdir path".to_string()))
}

fn collect_by_walk(
    root_dir: &Arc<PinnedDir>,
    guard: &ExclusionGuard,
    deadline: Instant,
) -> Result<BTreeMap<String, SnapshotEntry>, SnapshotError> {
    let mut entries = BTreeMap::new();
    let mut visited: usize = 0;
    let mut stack: Vec<String> = vec![String::new()];
    while let Some(parent_rel) = stack.pop() {
        if Instant::now() >= deadline {
            return Err(SnapshotError::TimedOut);
        }
        if !root_dir.matches_live_path() {
            return Err(SnapshotError::InvalidWorkdir(
                "workdir replaced during turn".to_string(),
            ));
        }
        let owned_sub = if parent_rel.is_empty() {
            None
        } else {
            match open_subdir_nofollow(root_dir, &parent_rel) {
                Ok(dir) => Some(dir),
                Err(_) => continue,
            }
        };
        let dir_handle = owned_sub.as_ref().unwrap_or(root_dir.as_ref());
        let mut walk_err: Option<SnapshotError> = None;
        let visit_res = visit_dir_names_pinned(dir_handle, |maybe_name| {
            if Instant::now() >= deadline {
                walk_err = Some(SnapshotError::TimedOut);
                return Ok(false);
            }
            visited = visited.saturating_add(1);
            if visited > MAX_WALK_ENTRIES {
                walk_err = Some(SnapshotError::Io(
                    "workdir entry limit exceeded".to_string(),
                ));
                return Ok(false);
            }
            let Some(name) = maybe_name else {
                return Ok(true);
            };
            if !is_single_safe_component(name) || ExclusionGuard::is_excluded_dir_segment(name) {
                return Ok(true);
            }
            let st = match stat_child_nofollow(dir_handle, name) {
                Ok(st) => st,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::InvalidInput
                    ) || is_eloop_error(&err) =>
                {
                    return Ok(true);
                }
                Err(err) => {
                    walk_err = Some(SnapshotError::Io(err.to_string()));
                    return Ok(false);
                }
            };
            if st.is_symlink {
                return Ok(true);
            }
            let rel = if parent_rel.is_empty() {
                name.to_string()
            } else {
                format!("{parent_rel}/{name}")
            };
            let Some(rel) = normalize_relative_name(&rel) else {
                return Ok(true);
            };
            if st.is_dir {
                let child_path = dir_handle.path().join(name);
                if !guard.blocks_by_name(&child_path) {
                    stack.push(rel);
                }
            } else if st.is_file
                && st.nlink <= 1
                && is_target_extension(&rel)
                && max_validated_bytes_for_name(&rel).is_none_or(|max_bytes| st.len <= max_bytes)
                && !guard.is_excluded_relative_path(Path::new(&rel))
            {
                if !root_dir.matches_live_path() {
                    walk_err = Some(SnapshotError::InvalidWorkdir(
                        "workdir replaced during turn".to_string(),
                    ));
                    return Ok(false);
                }
                if !guard.is_excluded_abs_path(&root_dir.path().join(&rel)) {
                    entries.insert(
                        rel,
                        SnapshotEntry {
                            size: st.len,
                            mtime: st.mtime,
                            sha256: None,
                        },
                    );
                }
            }
            Ok(true)
        });
        if let Some(err) = walk_err {
            return Err(err);
        }
        if let Err(err) = visit_res {
            if matches!(
                err.kind(),
                ErrorKind::NotFound | ErrorKind::PermissionDenied
            ) {
                continue;
            }
            return Err(SnapshotError::Io(err.to_string()));
        }
    }
    Ok(entries)
}

fn prehash_smallest_entries(
    root_dir: &PinnedDir,
    entries: &mut BTreeMap<String, SnapshotEntry>,
    guard: &ExclusionGuard,
    deadline: Instant,
) {
    let mut regular: Vec<(u64, String)> = Vec::new();
    let mut validated: Vec<(u64, String, String, u64)> = Vec::new();
    for (name, entry) in &*entries {
        match normalized_extension(name)
            .and_then(|ext| max_validated_bytes_for_ext(&ext).map(|limit| (ext, limit)))
        {
            Some((ext, max_bytes)) if entry.size <= max_bytes => {
                validated.push((entry.size, name.clone(), ext, max_bytes));
            }
            None if entry.size <= MAX_PREHASH_FILE_BYTES => {
                regular.push((entry.size, name.clone()));
            }
            _ => {}
        }
    }
    regular.sort();
    validated.sort();

    let mut hashed_total: u64 = 0;
    let mut buf = [0u8; HASH_CHUNK_BYTES];
    for (size, name) in regular {
        if Instant::now() >= deadline
            || hashed_total.saturating_add(size) > PREHASH_TOTAL_BUDGET_BYTES
        {
            break;
        }
        let Ok((mut file, open_len)) =
            open_source_nofollow(root_dir, &name, guard, MAX_PREHASH_FILE_BYTES)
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
                        bytes_read = next;
                        break false;
                    }
                    hasher.update(&buf[..n]);
                    bytes_read = next;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break false,
            }
        };
        hashed_total = hashed_total.saturating_add(bytes_read);
        if ok
            && bytes_read == open_len
            && let Some(entry) = entries.get_mut(&name)
        {
            entry.sha256 = Some(finish_sha256_hex(hasher));
        }
    }

    for (size, name, ext, max_bytes) in validated {
        if Instant::now() >= deadline
            || hashed_total.saturating_add(size) > PREHASH_TOTAL_BUDGET_BYTES
        {
            break;
        }
        let Ok((mut file, open_len)) = open_source_nofollow(root_dir, &name, guard, max_bytes)
        else {
            continue;
        };
        if hashed_total.saturating_add(open_len) > PREHASH_TOTAL_BUDGET_BYTES {
            continue;
        }
        let mut raw = Vec::with_capacity(usize::try_from(open_len).unwrap_or(0));
        let mut bytes_read: u64 = 0;
        let ok = loop {
            if Instant::now() >= deadline {
                return;
            }
            match file.read(&mut buf) {
                Ok(0) => break true,
                Ok(n) => {
                    let next = bytes_read.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                    if next > max_bytes
                        || hashed_total.saturating_add(next) > PREHASH_TOTAL_BUDGET_BYTES
                    {
                        bytes_read = next;
                        break false;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    bytes_read = next;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break false,
            }
        };
        hashed_total = hashed_total.saturating_add(bytes_read);
        if ok
            && bytes_read == open_len
            && is_valid_result_bytes(&ext, &raw)
            && let Some(entry) = entries.get_mut(&name)
        {
            let mut hasher = Sha256::new();
            hasher.update(&raw);
            entry.sha256 = Some(finish_sha256_hex(hasher));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "af-wscan-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn git_missing_in_git_repo_errors_instead_of_walking_ignored_files() {
        let base = temp_dir("git-missing");
        let repo = base.join("repo");
        let data = base.join("data");
        fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::write(repo.join("ignored.md"), b"secret").expect("write ignored");
        let root = open_pinned_dir(&repo).expect("pin repo");
        let missing_git = OsStr::new("/nonexistent/af-missing-git-bin");
        let err = git_ls_files(
            &root,
            Instant::now() + Duration::from_secs(2),
            Some(missing_git),
        )
        .expect_err("must fail closed when git is missing in git repo");
        assert!(matches!(err, SnapshotError::Git(_)), "{err:?}");

        let plain = base.join("plain");
        fs::create_dir_all(&plain).expect("mkdir plain");
        let plain_root = open_pinned_dir(&plain).expect("pin plain");
        let res = git_ls_files(
            &plain_root,
            Instant::now() + Duration::from_secs(2),
            Some(missing_git),
        )
        .expect("non-git dir may fall back to walk");
        assert!(res.is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn diff_detects_same_size_same_mtime_rewrite_when_prehashed_and_skips_unhashed_touch() {
        let base = temp_dir("diff-rules");
        let root = Arc::new(open_pinned_dir(&base).expect("pin"));
        let ts = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut before_entries = BTreeMap::new();
        before_entries.insert(
            "hashed.md".to_string(),
            SnapshotEntry {
                size: 4,
                mtime: Some(ts),
                sha256: Some("aaaa".to_string()),
            },
        );
        before_entries.insert(
            "unhashed.md".to_string(),
            SnapshotEntry {
                size: 100,
                mtime: Some(ts),
                sha256: None,
            },
        );
        let mut after_entries = BTreeMap::new();
        after_entries.insert(
            "hashed.md".to_string(),
            SnapshotEntry {
                size: 4,
                mtime: Some(ts),
                sha256: None,
            },
        );
        after_entries.insert(
            "unhashed.md".to_string(),
            SnapshotEntry {
                size: 100,
                mtime: Some(ts + Duration::from_secs(5)),
                sha256: None,
            },
        );
        let before = WorkdirSnapshot {
            root_dir: Arc::clone(&root),
            entries: before_entries,
        };
        let after = WorkdirSnapshot {
            root_dir: root,
            entries: after_entries,
        };
        let changes = diff_snapshots(&before, &after);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].name, "hashed.md");
        assert_eq!(changes[0].previous_sha256.as_deref(), Some("aaaa"));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn open_source_rejects_hard_link() {
        let base = temp_dir("hardlink");
        let workdir = base.join("wt");
        let data = base.join("data");
        fs::create_dir_all(&workdir).expect("mkdir wt");
        fs::create_dir_all(&data).expect("mkdir data");
        let outside = base.join("outside.md");
        fs::write(&outside, b"top-secret").expect("write outside");
        let link = workdir.join("leak.md");
        fs::hard_link(&outside, &link).expect("hard link");
        let root = open_pinned_dir(&workdir).expect("pin");
        let guard = ExclusionGuard::new(&data, None);
        let res = open_source_nofollow(&root, "leak.md", &guard, 1024);
        assert!(matches!(res, Err(OpenSourceError::UnsafePath)));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn open_source_and_walk_fail_closed_when_workdir_replaced() {
        let base = temp_dir("replaced");
        let workdir = base.join("wt");
        let moved = base.join("wt-moved");
        let data = base.join("data");
        fs::create_dir_all(&workdir).expect("mkdir wt");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::write(workdir.join("note.md"), b"hello").expect("write note");
        let root = Arc::new(open_pinned_dir(&workdir).expect("pin"));
        fs::rename(&workdir, &moved).expect("rename workdir");
        fs::create_dir_all(&workdir).expect("recreate impostor");
        let guard = ExclusionGuard::new(&data, None);
        assert!(matches!(
            open_source_nofollow(&root, "note.md", &guard, 1024),
            Err(OpenSourceError::UnsafePath)
        ));
        let walk_err = collect_by_walk(&root, &guard, Instant::now() + Duration::from_secs(2))
            .expect_err("walk must fail closed when workdir replaced");
        assert!(matches!(walk_err, SnapshotError::InvalidWorkdir(_)));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn collect_by_walk_skips_backslash_filename_and_keeps_valid_files() {
        let base = temp_dir("backslash");
        let workdir = base.join("wt");
        let data = base.join("data");
        fs::create_dir_all(&workdir).expect("mkdir wt");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::write(workdir.join("good.md"), b"ok").expect("write good");
        fs::write(workdir.join("bad\\name.md"), b"skip").expect("write bad");
        let root = Arc::new(open_pinned_dir(&workdir).expect("pin"));
        let guard = ExclusionGuard::new(&data, None);
        let entries = collect_by_walk(&root, &guard, Instant::now() + Duration::from_secs(2))
            .expect("walk should skip bad filename");
        assert!(entries.contains_key("good.md"));
        assert!(!entries.contains_key("bad\\name.md"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn prehash_includes_valid_notebooks_skips_settings_and_walk_skips_oversized() {
        let base = temp_dir("skip-prehash-json");
        let workdir = base.join("wt");
        let data = base.join("data");
        fs::create_dir_all(&workdir).expect("mkdir wt");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::write(workdir.join("settings.json"), br#"{"a":1}"#).expect("write json");
        fs::write(
            workdir.join("notes.ipynb"),
            br#"{"nbformat":4,"cells":[{"cell_type":"raw","source":"x"}]}"#,
        )
        .expect("write ipynb");
        fs::write(workdir.join("doc.md"), b"ok").expect("write md");
        let big = File::create(workdir.join("big.json")).expect("create big json");
        big.set_len(super::super::content_filter::MAX_CHART_FILE_BYTES + 1)
            .expect("len big json");
        let root = Arc::new(open_pinned_dir(&workdir).expect("pin"));
        let guard = ExclusionGuard::new(&data, None);
        let mut entries =
            collect_by_walk(&root, &guard, Instant::now() + Duration::from_secs(2)).expect("walk");
        assert!(entries.contains_key("settings.json"));
        assert!(entries.contains_key("notes.ipynb"));
        assert!(entries.contains_key("doc.md"));
        assert!(!entries.contains_key("big.json"));
        prehash_smallest_entries(
            &root,
            &mut entries,
            &guard,
            Instant::now() + Duration::from_secs(2),
        );
        assert!(entries["doc.md"].sha256.is_some());
        assert!(entries["settings.json"].sha256.is_none());
        assert!(entries["notes.ipynb"].sha256.is_some());
        let _ = fs::remove_dir_all(&base);
    }
}
