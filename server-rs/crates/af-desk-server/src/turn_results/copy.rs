use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_skill_bundle::tree::sha256_lower_hex;
use sha2::{Digest, Sha256};

use super::workdir_scan::{
    ChangedFile, ExclusionGuard, OpenSourceError, artifact_kind_for_name, finish_sha256_hex,
    is_target_extension, media_type_for_name, normalize_relative_name, normalized_extension,
    open_source_nofollow,
};
use crate::disk_guard::{DiskGuard, MIN_FREE_DISK_BYTES as DISK_MIN_FREE_BYTES};
use crate::features::read_api::system_fs::is_forbidden_config_relative_path;

pub const MAX_RESULT_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_RESULT_FILES_PER_TURN: usize = 20;
pub const MAX_RESULT_TOTAL_BYTES_PER_TURN: u64 = 200 * 1024 * 1024;
pub const MIN_FREE_DISK_BYTES: u64 = DISK_MIN_FREE_BYTES;

const COPY_CHUNK_BYTES: usize = 64 * 1024;
const MAX_SESSION_SEGMENT_LEN: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    FileTooLarge,
    TurnFileCountLimit,
    TurnTotalSizeLimit,
    LowDiskSpace,
    DiskSpaceCheckFailed,
    UnsafePath,
    InvalidPathOrSession,
    CopyError,
}

impl SkipReason {
    pub const fn reason_ko(self) -> &'static str {
        match self {
            Self::FileTooLarge => "파일 하나가 20MB를 넘어서 담지 못했어요.",
            Self::TurnFileCountLimit => "한 턴에 담을 수 있는 20개를 넘어서 담지 못했어요.",
            Self::TurnTotalSizeLimit => "한 턴 전체 크기 200MB를 넘어서 담지 못했어요.",
            Self::LowDiskSpace => "저장 공간이 2GB보다 적어서 담지 못했어요.",
            Self::DiskSpaceCheckFailed => "저장 공간 여유를 확인하지 못해서 담지 못했어요.",
            Self::UnsafePath => "복사 중 경로가 바뀌었거나 안전하지 않은 링크라서 담지 못했어요.",
            Self::InvalidPathOrSession => "허용되지 않는 경로라서 담지 못했어요.",
            Self::CopyError => "파일을 읽거나 복사하다가 문제가 생겨서 담지 못했어요.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedFile {
    pub name: String,
    pub reason: SkipReason,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedFile {
    pub name: String,
    pub kind: &'static str,
    pub media_type: String,
    pub rel_path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyBatchResult {
    pub copied: Vec<CopiedFile>,
    pub skipped: Vec<SkippedFile>,
}

impl CopyBatchResult {
    pub fn notice_message(&self) -> Option<String> {
        if self.skipped.is_empty() {
            return None;
        }
        let mut counts: BTreeMap<SkipReason, usize> = BTreeMap::new();
        for item in &self.skipped {
            *counts.entry(item.reason).or_insert(0) += 1;
        }
        let mut lines = vec![format!("결과물 {}개를 담지 못했어요.", self.skipped.len())];
        lines.extend(
            counts
                .into_iter()
                .map(|(r, c)| format!("- {} ({c}개)", r.reason_ko())),
        );
        Some(lines.join("\n"))
    }
}

pub async fn copy_changed_files_async(
    canonical_root: PathBuf,
    data_dir: PathBuf,
    session_id: String,
    turn_key: String,
    changes: Vec<ChangedFile>,
    disk_guard: Arc<DiskGuard>,
) -> Result<CopyBatchResult, String> {
    tokio::task::spawn_blocking(move || {
        let root = &canonical_root;
        copy_changed_files(
            root,
            &data_dir,
            &session_id,
            &turn_key,
            &changes,
            &disk_guard,
        )
    })
    .await
    .map_err(|err| format!("copy task join failed: {err}"))
}

pub fn copy_changed_files(
    canonical_root: &Path,
    data_dir: &Path,
    session_id: &str,
    turn_key: &str,
    changes: &[ChangedFile],
    disk_guard: &DiskGuard,
) -> CopyBatchResult {
    let home = std::env::var("HOME").ok();
    copy_changed_files_with_home(
        canonical_root,
        data_dir,
        home.as_deref(),
        session_id,
        turn_key,
        changes,
        disk_guard,
    )
}

pub(crate) fn copy_changed_files_with_home(
    canonical_root: &Path,
    data_dir: &Path,
    home: Option<&str>,
    session_id: &str,
    turn_key: &str,
    changes: &[ChangedFile],
    disk_guard: &DiskGuard,
) -> CopyBatchResult {
    if changes.is_empty() {
        return CopyBatchResult::default();
    }
    if !is_valid_session_segment(session_id) {
        return skip_all(changes, SkipReason::InvalidPathOrSession, None);
    }
    let guard = ExclusionGuard::new(data_dir, home);
    let Ok(canon_root) = fs::canonicalize(canonical_root) else {
        return skip_all(changes, SkipReason::UnsafePath, None);
    };
    if !canonical_root.is_absolute()
        || canon_root.parent().is_none()
        || guard.is_excluded_abs_path(canonical_root)
        || guard.is_excluded_abs_path(&canon_root)
    {
        return skip_all(changes, SkipReason::UnsafePath, None);
    }
    let hint = data_dir.join("artifacts").join(session_id).join("results");
    let mut free = match disk_guard.available_bytes(nearest_existing_dir(&hint, data_dir)) {
        Ok(avail) if avail >= MIN_FREE_DISK_BYTES => avail,
        Ok(_) => return skip_all(changes, SkipReason::LowDiskSpace, None),
        Err(err) => return skip_all(changes, SkipReason::DiskSpaceCheckFailed, Some(err)),
    };

    let mut result = CopyBatchResult::default();
    let mut total_bytes: u64 = 0;
    let mut dir_state: Option<Result<(PathBuf, PathBuf), (SkipReason, String)>> = None;

    for (seq, change) in changes.iter().enumerate() {
        let Some(name) = normalize_relative_name(&change.name) else {
            skip(
                &mut result,
                &change.name,
                SkipReason::InvalidPathOrSession,
                None,
            );
            continue;
        };
        let Some(ext) = normalized_extension(&name).filter(|_| is_target_extension(&name)) else {
            skip(&mut result, &name, SkipReason::InvalidPathOrSession, None);
            continue;
        };
        let quota = change.previous_sha256.is_none();
        if let Some(r) = check_limits(result.copied.len(), total_bytes, free, change.size, quota) {
            skip(&mut result, &name, r, None);
            continue;
        }
        let open = open_source_nofollow(&canon_root, &name, &guard, MAX_RESULT_FILE_BYTES);
        let mut src = match open {
            Ok((file, _)) => file,
            Err(err) => {
                let (r, d) = map_open_err(err);
                skip(&mut result, &name, r, d);
                continue;
            }
        };
        let (canon_data, results_dir) =
            match dir_state.get_or_insert_with(|| ensure_results_dir(data_dir, session_id)) {
                Ok(pair) => (pair.0.clone(), pair.1.clone()),
                Err((r, d)) => {
                    skip(&mut result, &name, *r, Some(d.clone()));
                    continue;
                }
            };
        let key = format!("{session_id}\0{turn_key}\0{name}");
        let stored = format!("{}.{ext}", sha256_lower_hex(key.as_bytes()));
        let rel_path = format!("artifacts/{session_id}/results/{stored}");
        if is_forbidden_config_relative_path(Path::new(&rel_path)) {
            skip(&mut result, &name, SkipReason::UnsafePath, None);
            continue;
        }
        let tmp_path = results_dir.join(format!(
            ".tmp-{}-{}-{seq}.part",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let (mut tmp, tmp_guard) = match create_temp_file(&tmp_path) {
            Ok(pair) => pair,
            Err(e) => {
                skip(
                    &mut result,
                    &name,
                    SkipReason::CopyError,
                    Some(e.to_string()),
                );
                continue;
            }
        };
        let prev = change.previous_sha256.as_deref();
        let (bytes, sha256) = match copy_stream(&mut src, &mut tmp, total_bytes, free, prev) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                drop(tmp);
                continue;
            }
            Err((r, d)) => {
                drop(tmp);
                skip(&mut result, &name, r, d);
                continue;
            }
        };
        if !quota && let Some(r) = check_limits(result.copied.len(), total_bytes, free, bytes, true)
        {
            drop(tmp);
            skip(&mut result, &name, r, None);
            continue;
        }
        let commit = tmp
            .flush()
            .and_then(|()| tmp.sync_all())
            .map_err(|e| (SkipReason::CopyError, e.to_string()))
            .and_then(|()| {
                drop(tmp);
                verify_dir_safe(&results_dir, &canon_data, session_id)?;
                fs::rename(&tmp_path, results_dir.join(&stored))
                    .map_err(|e| (SkipReason::CopyError, e.to_string()))
            });
        if let Err((r, d)) = commit {
            skip(&mut result, &name, r, Some(d));
            continue;
        }
        tmp_guard.disarm();
        total_bytes = total_bytes.saturating_add(bytes);
        free = free.saturating_sub(bytes);
        result.copied.push(CopiedFile {
            kind: artifact_kind_for_name(&name),
            media_type: media_type_for_name(&name),
            name,
            rel_path,
            size_bytes: bytes,
            sha256,
        });
    }
    result
}

struct TempFileGuard {
    path: PathBuf,
    active: bool,
}
impl TempFileGuard {
    fn disarm(mut self) {
        self.active = false;
    }
}
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn map_open_err(err: OpenSourceError) -> (SkipReason, Option<String>) {
    match err {
        OpenSourceError::UnsafePath => (SkipReason::UnsafePath, None),
        OpenSourceError::InvalidPath => (SkipReason::InvalidPathOrSession, None),
        OpenSourceError::FileTooLarge => (SkipReason::FileTooLarge, None),
        OpenSourceError::Io(d) => (SkipReason::CopyError, Some(d)),
    }
}

fn check_limits(count: usize, total: u64, free: u64, size: u64, quota: bool) -> Option<SkipReason> {
    if size > MAX_RESULT_FILE_BYTES {
        return Some(SkipReason::FileTooLarge);
    }
    if !quota {
        return None;
    }
    if count >= MAX_RESULT_FILES_PER_TURN {
        Some(SkipReason::TurnFileCountLimit)
    } else if total.saturating_add(size) > MAX_RESULT_TOTAL_BYTES_PER_TURN {
        Some(SkipReason::TurnTotalSizeLimit)
    } else {
        (free < MIN_FREE_DISK_BYTES.saturating_add(size)).then_some(SkipReason::LowDiskSpace)
    }
}

fn skip(res: &mut CopyBatchResult, name: &str, reason: SkipReason, detail: Option<String>) {
    res.skipped.push(SkippedFile {
        name: name.to_string(),
        reason,
        detail,
    });
}
fn skip_all(changes: &[ChangedFile], r: SkipReason, detail: Option<String>) -> CopyBatchResult {
    let mut res = CopyBatchResult::default();
    for c in changes {
        skip(&mut res, &c.name, r, detail.clone());
    }
    res
}

fn is_valid_session_segment(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= MAX_SESSION_SEGMENT_LEN
        && !matches!(session_id, "." | "..")
        && !session_id.contains(['/', '\\', '\0'])
        && !session_id.chars().any(char::is_control)
        && !ExclusionGuard::is_excluded_dir_segment(session_id)
}

fn nearest_existing_dir<'a>(candidate: &'a Path, fallback: &'a Path) -> &'a Path {
    candidate
        .ancestors()
        .find(|p| p.exists())
        .unwrap_or(if fallback.exists() {
            fallback
        } else {
            Path::new("/")
        })
}

fn ensure_results_dir(
    data_dir: &Path,
    session_id: &str,
) -> Result<(PathBuf, PathBuf), (SkipReason, String)> {
    if !data_dir.exists() {
        fs::create_dir_all(data_dir)
            .map_err(|e| (SkipReason::CopyError, format!("create data dir: {e}")))?;
    }
    let canon_data = fs::canonicalize(data_dir)
        .map_err(|e| (SkipReason::CopyError, format!("canonicalize data dir: {e}")))?;
    let mut cur = canon_data.clone();
    for seg in ["artifacts", session_id, "results"] {
        cur.push(seg);
        if matches!(fs::symlink_metadata(&cur), Err(e) if e.kind() == ErrorKind::NotFound) {
            match fs::create_dir(&cur) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err((SkipReason::CopyError, format!("create results dir: {e}"))),
            }
        }
        let meta = fs::symlink_metadata(&cur)
            .map_err(|e| (SkipReason::CopyError, format!("inspect results dir: {e}")))?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err((
                SkipReason::UnsafePath,
                "results dir is symlink or non-dir".to_string(),
            ));
        }
    }
    verify_dir_safe(&cur, &canon_data, session_id)?;
    Ok((canon_data, cur))
}

fn verify_dir_safe(
    results_dir: &Path,
    canon_data: &Path,
    session_id: &str,
) -> Result<(), (SkipReason, String)> {
    let meta = fs::symlink_metadata(results_dir)
        .map_err(|e| (SkipReason::UnsafePath, format!("results dir changed: {e}")))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err((SkipReason::UnsafePath, "results dir replaced".to_string()));
    }
    let canon_results = fs::canonicalize(results_dir)
        .map_err(|e| (SkipReason::UnsafePath, format!("resolve results dir: {e}")))?;
    if canon_results
        != canon_data
            .join("artifacts")
            .join(session_id)
            .join("results")
    {
        return Err((SkipReason::UnsafePath, "results dir escaped".to_string()));
    }
    Ok(())
}

fn create_temp_file(temp_path: &Path) -> std::io::Result<(File, TempFileGuard)> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    Ok((
        opts.open(temp_path)?,
        TempFileGuard {
            path: temp_path.to_path_buf(),
            active: true,
        },
    ))
}

fn copy_stream(
    src: &mut File,
    dst: &mut File,
    total_bytes: u64,
    free: u64,
    prev_sha: Option<&str>,
) -> Result<Option<(u64, String)>, (SkipReason, Option<String>)> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; COPY_CHUNK_BYTES];
    let mut copied: u64 = 0;
    loop {
        let n = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err((SkipReason::CopyError, Some(e.to_string()))),
        };
        let next = copied.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        if let Some(r) = check_limits(0, total_bytes, free, next, prev_sha.is_none()) {
            return Err((r, None));
        }
        dst.write_all(&buf[..n])
            .map_err(|e| (SkipReason::CopyError, Some(e.to_string())))?;
        hasher.update(&buf[..n]);
        copied = next;
    }
    let hex = finish_sha256_hex(hasher);
    Ok((prev_sha != Some(hex.as_str())).then_some((copied, hex)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn_results::workdir_scan::ChangeKind;

    fn temp_root(label: &str) -> PathBuf {
        let (pid, id) = (std::process::id(), uuid::Uuid::new_v4().simple());
        let dir = std::env::temp_dir().join(format!("af-rcopy-{label}-{pid}-{id}"));
        fs::create_dir_all(&dir).expect("temp root");
        dir
    }

    fn added(name: &str, size: u64) -> ChangedFile {
        ChangedFile {
            name: name.to_string(),
            size,
            mtime: None,
            kind: ChangeKind::Added,
            previous_sha256: None,
        }
    }

    #[test]
    fn copy_enforces_limits_low_disk_and_agent_flow_prefix() {
        let base = temp_root("limits");
        let workdir = base.join(".agent-flow").join("wt");
        let (data_dir, home_dir) = (base.join("data"), base.join("home"));
        for d in [
            workdir.join(".agent-flow"),
            data_dir.clone(),
            home_dir.clone(),
        ] {
            fs::create_dir_all(d).expect("mkdir");
        }
        fs::write(workdir.join(".agent-flow/inner.md"), b"skip").expect("inner");
        let big = File::create(workdir.join("huge.pdf")).expect("big");
        big.set_len(MAX_RESULT_FILE_BYTES + 1).expect("len");
        let mut changes = vec![
            added(".agent-flow/inner.md", 4),
            added("huge.pdf", MAX_RESULT_FILE_BYTES + 1),
        ];
        for idx in 0..21 {
            let name = format!("doc-{idx:02}.md");
            fs::write(workdir.join(&name), b"ok").expect("doc");
            changes.push(added(&name, 2));
        }
        let low = DiskGuard::new();
        low.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES - 1));
        let home = home_dir.to_str();
        let low_res =
            copy_changed_files_with_home(&workdir, &data_dir, home, "s-low", "t1", &changes, &low);
        assert!(low_res.copied.is_empty() && low_res.skipped.len() == changes.len());
        assert!(low_res.notice_message().expect("low").contains("2GB"));
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let res =
            copy_changed_files_with_home(&workdir, &data_dir, home, "s-ok", "t1", &changes, &ok);
        assert_eq!(res.copied.len(), MAX_RESULT_FILES_PER_TURN);
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason == SkipReason::UnsafePath)
        );
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason == SkipReason::FileTooLarge)
        );
        assert!(
            res.skipped
                .iter()
                .any(|s| s.reason == SkipReason::TurnFileCountLimit)
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn copy_blocks_file_swapped_to_symlink() {
        let base = temp_root("symlink");
        let (workdir, data_dir, home_dir) = (base.join("r"), base.join("d"), base.join("h"));
        for d in [&workdir, &data_dir, &home_dir] {
            fs::create_dir_all(d).expect("mkdir");
        }
        let (outside, target) = (base.join("secret.md"), workdir.join("report.md"));
        fs::write(&outside, b"secret").expect("outside");
        fs::write(&target, b"safe").expect("safe");
        fs::remove_file(&target).expect("remove");
        std::os::unix::fs::symlink(&outside, &target).expect("symlink");
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let list = [added("report.md", 4)];
        let home = home_dir.to_str();
        let res =
            copy_changed_files_with_home(&workdir, &data_dir, home, "s-sym", "t1", &list, &ok);
        assert!(res.copied.is_empty() && res.skipped.len() == 1);
        assert_eq!(res.skipped[0].reason, SkipReason::UnsafePath);
        assert!(!data_dir.join("artifacts").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
