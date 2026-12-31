use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::content_filter::{is_valid_result_bytes, max_validated_bytes_for_ext};
use super::workdir_scan::{
    ChangedFile, ExclusionGuard, OpenSourceError, artifact_kind_for_name, finish_sha256_hex,
    is_target_extension, media_type_for_name, normalize_relative_name, normalized_extension,
    open_source_nofollow,
};
use crate::artifact_security::{
    PinnedDir, RenameNoReplaceOutcome, create_new_child_file_0600, ensure_child_dir_0700,
    file_dev_ino, is_eloop_error, is_nlink_single, open_child_file_readonly_nofollow,
    open_pinned_dir, rename_child_noreplace, set_dir_mode_0700, stat_child_nofollow,
    unlink_child_temp, unlink_child_verified,
};
use crate::disk_guard::{DiskGuard, MIN_FREE_DISK_BYTES as DISK_MIN_FREE_BYTES};
use crate::policy_shadow::is_forbidden_config_relative_path;

pub const MAX_RESULT_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_RESULT_FILES_PER_TURN: usize = 20;
pub const MAX_RESULT_TOTAL_BYTES_PER_TURN: u64 = 200 * 1024 * 1024;
pub const MIN_FREE_DISK_BYTES: u64 = DISK_MIN_FREE_BYTES;

const COPY_CHUNK_BYTES: usize = 64 * 1024;
const MAX_SESSION_SEGMENT_LEN: usize = 200;
const MAX_VALIDATED_CANDIDATES_PER_TURN: usize = 200;
const MAX_VALIDATED_READ_BYTES_PER_TURN: u64 = 48 * 1024 * 1024;
const MAX_VALIDATED_SCAN_DURATION: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct ValidatedScanLimits {
    max_candidates: usize,
    max_bytes: u64,
    max_duration: Duration,
}

const DEFAULT_VALIDATED_SCAN_LIMITS: ValidatedScanLimits = ValidatedScanLimits {
    max_candidates: MAX_VALIDATED_CANDIDATES_PER_TURN,
    max_bytes: MAX_VALIDATED_READ_BYTES_PER_TURN,
    max_duration: MAX_VALIDATED_SCAN_DURATION,
};

struct ValidatedScanState {
    limits: ValidatedScanLimits,
    candidates: usize,
    bytes_read: u64,
    elapsed: Duration,
}

impl ValidatedScanState {
    fn new(limits: ValidatedScanLimits) -> Self {
        Self {
            limits,
            candidates: 0,
            bytes_read: 0,
            elapsed: Duration::ZERO,
        }
    }

    fn begin_candidate(&mut self) -> Option<(u64, Duration)> {
        let remaining_bytes = self.limits.max_bytes.saturating_sub(self.bytes_read);
        let remaining_time = self.limits.max_duration.saturating_sub(self.elapsed);
        if self.candidates >= self.limits.max_candidates
            || remaining_bytes == 0
            || remaining_time.is_zero()
        {
            return None;
        }
        self.candidates = self.candidates.saturating_add(1);
        Some((remaining_bytes, remaining_time))
    }

    fn record_read(&mut self, len: u64, duration: Duration) {
        self.bytes_read = self.bytes_read.saturating_add(len);
        self.elapsed = self.elapsed.saturating_add(duration);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    FileTooLarge,
    TurnFileCountLimit,
    TurnTotalSizeLimit,
    ValidationScanLimit,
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
            Self::ValidationScanLimit => {
                "차트·노트북 검사 한도(200개, 읽기 합 48 MiB, 2초)를 넘어서 확인하지 못했어요."
            }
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
    pub(crate) stored_name: String,
    pub(crate) newly_created: bool,
    pub(crate) stored_dev: u64,
    pub(crate) stored_ino: u64,
}

#[derive(Debug, Default)]
pub struct CopyBatchResult {
    pub(crate) results_dir: Option<Arc<PinnedDir>>,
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

#[derive(Debug)]
pub struct StagedCopyBatch {
    batch: Option<CopyBatchResult>,
}

impl StagedCopyBatch {
    pub(crate) fn new(batch: CopyBatchResult) -> Self {
        Self { batch: Some(batch) }
    }

    pub fn disarm(mut self) -> CopyBatchResult {
        self.batch.take().unwrap_or_default()
    }
}

impl Drop for StagedCopyBatch {
    fn drop(&mut self) {
        if let Some(batch) = self.batch.take() {
            cleanup_newly_created_files(batch.results_dir.as_deref(), &batch.copied);
        }
    }
}

pub(crate) fn cleanup_newly_created_files(results_dir: Option<&PinnedDir>, copied: &[CopiedFile]) {
    let Some(dir) = results_dir else {
        return;
    };
    for file in copied {
        if !file.newly_created {
            continue;
        }
        let _ = unlink_child_verified(dir, &file.stored_name, file.stored_dev, file.stored_ino);
    }
}

pub(crate) struct CopyRequest<'a> {
    pub(crate) root_dir: &'a PinnedDir,
    pub(crate) data_dir: &'a Path,
    pub(crate) home: Option<&'a str>,
    pub(crate) session_id: &'a str,
    pub(crate) turn_key: &'a str,
    pub(crate) changes: &'a [ChangedFile],
    pub(crate) disk_guard: &'a DiskGuard,
    pub(crate) cancelled: Option<&'a AtomicBool>,
}

pub async fn copy_changed_files_async(
    root_dir: Arc<PinnedDir>,
    data_dir: std::path::PathBuf,
    session_id: String,
    turn_key: String,
    changes: Vec<ChangedFile>,
    disk_guard: Arc<DiskGuard>,
    cancelled: Arc<AtomicBool>,
) -> Result<StagedCopyBatch, String> {
    tokio::task::spawn_blocking(move || {
        let home = std::env::var("HOME").ok();
        let mut res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_dir,
            data_dir: &data_dir,
            home: home.as_deref(),
            session_id: &session_id,
            turn_key: &turn_key,
            changes: &changes,
            disk_guard: &disk_guard,
            cancelled: Some(&cancelled),
        });
        if cancelled.load(Ordering::Acquire) {
            cleanup_newly_created_files(res.results_dir.as_deref(), &res.copied);
            res.copied.clear();
        }
        StagedCopyBatch::new(res)
    })
    .await
    .map_err(|err| format!("copy task join failed: {err}"))
}

pub(crate) fn copy_changed_files_with_root(req: CopyRequest<'_>) -> CopyBatchResult {
    copy_changed_files_with_limits(req, DEFAULT_VALIDATED_SCAN_LIMITS)
}

fn copy_changed_files_with_limits(
    req: CopyRequest<'_>,
    validated_limits: ValidatedScanLimits,
) -> CopyBatchResult {
    let CopyRequest {
        root_dir,
        data_dir,
        home,
        session_id,
        turn_key,
        changes,
        disk_guard,
        cancelled,
    } = req;
    let is_cancelled = || cancelled.is_some_and(|flag| flag.load(Ordering::Acquire));
    if changes.is_empty() || is_cancelled() {
        return CopyBatchResult::default();
    }
    if !is_valid_session_segment(session_id) {
        return skip_all(changes, SkipReason::InvalidPathOrSession, None);
    }
    let guard = ExclusionGuard::new(data_dir, home);
    if !root_dir.path().is_absolute()
        || root_dir.path().parent().is_none()
        || !root_dir.matches_live_path()
        || guard.is_excluded_abs_path(root_dir.path())
    {
        return skip_all(changes, SkipReason::UnsafePath, None);
    }

    let mut result = CopyBatchResult::default();
    let mut total_bytes: u64 = 0;
    let mut free_state: Option<Result<u64, (SkipReason, Option<String>)>> = None;
    let mut dir_state: Option<Result<Arc<PinnedDir>, (SkipReason, String)>> = None;
    let mut validated_scan = ValidatedScanState::new(validated_limits);

    for (seq, change) in changes.iter().enumerate() {
        if is_cancelled() {
            cleanup_newly_created_files(result.results_dir.as_deref(), &result.copied);
            result.copied.clear();
            return result;
        }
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
        let max_validated_bytes = max_validated_bytes_for_ext(&ext);
        let (source, expected_len) = match max_validated_bytes {
            Some(max_bytes) => {
                if change.previous_sha256.is_none() && change.size > max_bytes {
                    continue;
                }
                let Some((remaining_bytes, remaining_time)) = validated_scan.begin_candidate()
                else {
                    skip(&mut result, &name, SkipReason::ValidationScanLimit, None);
                    continue;
                };
                let read_started = Instant::now();
                let (mut file, open_len) =
                    match open_source_nofollow(root_dir, &name, &guard, max_bytes) {
                        Ok(pair) => pair,
                        Err(OpenSourceError::FileTooLarge) => {
                            validated_scan.record_read(0, read_started.elapsed());
                            continue;
                        }
                        Err(err) => {
                            validated_scan.record_read(0, read_started.elapsed());
                            let (r, d) = map_open_err(err);
                            skip(&mut result, &name, r, d);
                            continue;
                        }
                    };
                if open_len > remaining_bytes {
                    validated_scan.record_read(0, read_started.elapsed());
                    skip(&mut result, &name, SkipReason::ValidationScanLimit, None);
                    continue;
                }
                let read_cap = max_bytes.min(remaining_bytes);
                let read_deadline = read_started + remaining_time;
                let (bytes, read_len) =
                    match read_file_bounded_until(&mut file, read_cap, Some(read_deadline)) {
                        Ok(pair) => pair,
                        Err(BoundedReadError::TooLarge(read_len)) => {
                            validated_scan.record_read(read_len, read_started.elapsed());
                            if read_len <= max_bytes {
                                skip(&mut result, &name, SkipReason::ValidationScanLimit, None);
                            }
                            continue;
                        }
                        Err(BoundedReadError::TimedOut(read_len)) => {
                            validated_scan.record_read(read_len, read_started.elapsed());
                            skip(&mut result, &name, SkipReason::ValidationScanLimit, None);
                            continue;
                        }
                        Err(BoundedReadError::Io(e, read_len)) => {
                            validated_scan.record_read(read_len, read_started.elapsed());
                            skip(&mut result, &name, SkipReason::CopyError, Some(e));
                            continue;
                        }
                    };
                let is_valid = is_valid_result_bytes(&ext, &bytes);
                validated_scan.record_read(read_len, read_started.elapsed());
                if !is_valid {
                    continue;
                }
                let sha = sha256_hex(&bytes);
                if change.previous_sha256.as_deref() == Some(sha.as_str()) {
                    continue;
                }
                let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                (CopySource::Validated(bytes, sha), len)
            }
            None => match change.previous_sha256.as_deref() {
                Some(prev_sha) => {
                    let (mut file, _open_len) = match open_source_nofollow(
                        root_dir,
                        &name,
                        &guard,
                        MAX_RESULT_FILE_BYTES,
                    ) {
                        Ok(pair) => pair,
                        Err(err) => {
                            let (r, d) = map_open_err(err);
                            skip(&mut result, &name, r, d);
                            continue;
                        }
                    };
                    let (actual_len, actual_sha) =
                        match hash_file_bounded(&mut file, MAX_RESULT_FILE_BYTES) {
                            Ok(pair) => pair,
                            Err((r, d)) => {
                                skip(&mut result, &name, r, d);
                                continue;
                            }
                        };
                    if actual_sha == prev_sha {
                        continue;
                    }
                    if let Err(e) = file.seek(SeekFrom::Start(0)) {
                        skip(
                            &mut result,
                            &name,
                            SkipReason::CopyError,
                            Some(e.to_string()),
                        );
                        continue;
                    }
                    (CopySource::Stream(file, Some(actual_sha)), actual_len)
                }
                None => {
                    if let Some(r) = check_turn_quota(result.copied.len(), total_bytes, change.size)
                    {
                        skip(&mut result, &name, r, None);
                        continue;
                    }
                    let (file, open_len) = match open_source_nofollow(
                        root_dir,
                        &name,
                        &guard,
                        MAX_RESULT_FILE_BYTES,
                    ) {
                        Ok(pair) => pair,
                        Err(err) => {
                            let (r, d) = map_open_err(err);
                            skip(&mut result, &name, r, d);
                            continue;
                        }
                    };
                    (CopySource::Stream(file, None), open_len)
                }
            },
        };

        if let Some(r) = check_turn_quota(result.copied.len(), total_bytes, expected_len) {
            skip(&mut result, &name, r, None);
            continue;
        }
        let free = match ensure_free_space(&mut free_state, disk_guard, data_dir, session_id) {
            Ok(avail) => avail,
            Err((r, d)) => {
                skip(&mut result, &name, r, d);
                continue;
            }
        };
        if free < MIN_FREE_DISK_BYTES.saturating_add(expected_len) {
            skip(&mut result, &name, SkipReason::LowDiskSpace, None);
            continue;
        }

        let mut key_hasher = Sha256::new();
        key_hasher.update(format!("{session_id}\0{turn_key}\0{name}").as_bytes());
        let stored = format!("{}.{ext}", finish_sha256_hex(key_hasher));
        let rel_path = format!("artifacts/{session_id}/results/{stored}");
        if is_forbidden_config_relative_path(Path::new(&rel_path)) {
            skip(&mut result, &name, SkipReason::UnsafePath, None);
            continue;
        }

        let results_dir = match dir_state
            .get_or_insert_with(|| ensure_results_dir_pinned(data_dir, session_id))
        {
            Ok(dir) => Arc::clone(dir),
            Err((r, d)) => {
                skip(&mut result, &name, *r, Some(d.clone()));
                continue;
            }
        };
        if result.results_dir.is_none() {
            result.results_dir = Some(Arc::clone(&results_dir));
        }

        let tmp_name = format!(
            ".tmp-{}-{}-{seq}.part",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );
        let (mut tmp, tmp_guard) = match create_temp_file(&results_dir, &tmp_name) {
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
        let (bytes, sha256) = match source {
            CopySource::Validated(buf, sha) => {
                if let Err(e) = tmp.write_all(&buf) {
                    drop(tmp);
                    skip(
                        &mut result,
                        &name,
                        SkipReason::CopyError,
                        Some(e.to_string()),
                    );
                    continue;
                }
                (u64::try_from(buf.len()).unwrap_or(u64::MAX), sha)
            }
            CopySource::Stream(mut src, expected_sha) => {
                let (copied_len, copied_sha) =
                    match copy_stream(&mut src, &mut tmp, total_bytes, free) {
                        Ok(pair) => pair,
                        Err((r, d)) => {
                            drop(tmp);
                            skip(&mut result, &name, r, d);
                            continue;
                        }
                    };
                if let Some(ref exp_sha) = expected_sha
                    && &copied_sha != exp_sha
                {
                    drop(tmp);
                    skip(
                        &mut result,
                        &name,
                        SkipReason::CopyError,
                        Some("source changed during copy".to_string()),
                    );
                    continue;
                }
                (copied_len, copied_sha)
            }
        };
        let commit_meta = tmp
            .flush()
            .and_then(|()| tmp.sync_all())
            .and_then(|()| tmp.metadata())
            .map_err(|e| (SkipReason::CopyError, e.to_string()));
        let (stored_dev, stored_ino) = match commit_meta {
            Ok(meta) => file_dev_ino(&meta),
            Err((r, d)) => {
                drop(tmp);
                skip(&mut result, &name, r, Some(d));
                continue;
            }
        };
        drop(tmp);

        match rename_child_noreplace(&results_dir, &tmp_name, &stored) {
            Ok(RenameNoReplaceOutcome::Renamed) => {
                tmp_guard.disarm();
                if !results_dir.matches_live_path() {
                    let _ = unlink_child_verified(&results_dir, &stored, stored_dev, stored_ino);
                    skip(&mut result, &name, SkipReason::UnsafePath, None);
                    continue;
                }
                let verified = stat_child_nofollow(&results_dir, &stored)
                    .ok()
                    .is_some_and(|st| {
                        !st.is_symlink
                            && st.is_file
                            && st.nlink == 1
                            && st.dev == stored_dev
                            && st.ino == stored_ino
                    });
                if !verified {
                    let _ = unlink_child_verified(&results_dir, &stored, stored_dev, stored_ino);
                    skip(&mut result, &name, SkipReason::UnsafePath, None);
                    continue;
                }
                total_bytes = total_bytes.saturating_add(bytes);
                if let Some(Ok(avail)) = free_state.as_mut() {
                    *avail = avail.saturating_sub(bytes);
                }
                result.copied.push(CopiedFile {
                    kind: artifact_kind_for_name(&name),
                    media_type: media_type_for_name(&name),
                    name,
                    rel_path,
                    size_bytes: bytes,
                    sha256,
                    stored_name: stored,
                    newly_created: true,
                    stored_dev,
                    stored_ino,
                });
                if is_cancelled() {
                    cleanup_newly_created_files(result.results_dir.as_deref(), &result.copied);
                    result.copied.clear();
                    return result;
                }
            }
            Ok(RenameNoReplaceOutcome::AlreadyExists) => {
                drop(tmp_guard);
                if !results_dir.matches_live_path() {
                    skip(&mut result, &name, SkipReason::UnsafePath, None);
                    continue;
                }
                let existing_max = max_validated_bytes.unwrap_or(MAX_RESULT_FILE_BYTES);
                let validate_ext = max_validated_bytes.map(|_| ext.as_str());
                match inspect_existing_result(&results_dir, &stored, existing_max, validate_ext) {
                    Ok((existing_len, existing_sha, ex_dev, ex_ino)) => {
                        if total_bytes.saturating_add(existing_len)
                            > MAX_RESULT_TOTAL_BYTES_PER_TURN
                        {
                            skip(&mut result, &name, SkipReason::TurnTotalSizeLimit, None);
                            continue;
                        }
                        total_bytes = total_bytes.saturating_add(existing_len);
                        result.copied.push(CopiedFile {
                            kind: artifact_kind_for_name(&name),
                            media_type: media_type_for_name(&name),
                            name,
                            rel_path,
                            size_bytes: existing_len,
                            sha256: existing_sha,
                            stored_name: stored,
                            newly_created: false,
                            stored_dev: ex_dev,
                            stored_ino: ex_ino,
                        });
                    }
                    Err((r, d)) => skip(&mut result, &name, r, d),
                }
            }
            Err(e) => {
                skip(
                    &mut result,
                    &name,
                    SkipReason::CopyError,
                    Some(e.to_string()),
                );
            }
        }
    }
    if is_cancelled() {
        cleanup_newly_created_files(result.results_dir.as_deref(), &result.copied);
        result.copied.clear();
    }
    result
}

struct TempFileGuard {
    dir: Arc<PinnedDir>,
    name: String,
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
            let _ = unlink_child_temp(&self.dir, &self.name);
        }
    }
}

fn ensure_free_space(
    free_state: &mut Option<Result<u64, (SkipReason, Option<String>)>>,
    disk_guard: &DiskGuard,
    data_dir: &Path,
    session_id: &str,
) -> Result<u64, (SkipReason, Option<String>)> {
    let entry = free_state.get_or_insert_with(|| {
        let hint = data_dir.join("artifacts").join(session_id).join("results");
        match disk_guard.available_bytes(nearest_existing_dir(&hint, data_dir)) {
            Ok(avail) if avail >= MIN_FREE_DISK_BYTES => Ok(avail),
            Ok(_) => Err((SkipReason::LowDiskSpace, None)),
            Err(err) => Err((SkipReason::DiskSpaceCheckFailed, Some(err))),
        }
    });
    entry.clone()
}

fn inspect_existing_result(
    results_dir: &PinnedDir,
    stored_name: &str,
    max_bytes: u64,
    validate_ext: Option<&str>,
) -> Result<(u64, String, u64, u64), CopyFailure> {
    let mut file = match open_child_file_readonly_nofollow(results_dir, stored_name) {
        Ok(file) => file,
        Err(err) if is_eloop_error(&err) => return Err((SkipReason::UnsafePath, None)),
        Err(err) => return Err((SkipReason::CopyError, Some(err.to_string()))),
    };
    let meta = file
        .metadata()
        .map_err(|e| (SkipReason::CopyError, Some(e.to_string())))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || !is_nlink_single(&meta) {
        return Err((SkipReason::UnsafePath, None));
    }
    let (dev, ino) = file_dev_ino(&meta);
    let (len, sha) = match validate_ext {
        Some(ext) => {
            let bytes = match read_file_bounded(&mut file, max_bytes) {
                Ok(bytes) => bytes,
                Err(BoundedReadError::TooLarge(_)) => return Err((SkipReason::UnsafePath, None)),
                Err(BoundedReadError::TimedOut(_)) => return Err((SkipReason::CopyError, None)),
                Err(BoundedReadError::Io(e, _)) => return Err((SkipReason::CopyError, Some(e))),
            };
            if !is_valid_result_bytes(ext, &bytes) {
                return Err((SkipReason::UnsafePath, None));
            }
            (
                u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                sha256_hex(&bytes),
            )
        }
        None => hash_file_bounded(&mut file, max_bytes)?,
    };
    Ok((len, sha, dev, ino))
}

enum CopySource {
    Validated(Vec<u8>, String),
    Stream(File, Option<String>),
}

enum BoundedReadError {
    TooLarge(u64),
    TimedOut(u64),
    Io(String, u64),
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    finish_sha256_hex(hasher)
}

fn read_file_bounded(file: &mut File, max_bytes: u64) -> Result<Vec<u8>, BoundedReadError> {
    read_file_bounded_until(file, max_bytes, None).map(|(bytes, _)| bytes)
}

fn read_file_bounded_until(
    file: &mut File,
    max_bytes: u64,
    deadline: Option<Instant>,
) -> Result<(Vec<u8>, u64), BoundedReadError> {
    let limit = usize::try_from(max_bytes).map_err(|_| BoundedReadError::TooLarge(0))?;
    let mut out = Vec::new();
    let mut buf = [0u8; COPY_CHUNK_BYTES];
    let mut read_total: u64 = 0;
    loop {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(BoundedReadError::TimedOut(read_total));
        }
        let remaining = limit.saturating_sub(out.len());
        let max_chunk = remaining.saturating_add(1).min(buf.len());
        let n = match file.read(&mut buf[..max_chunk]) {
            Ok(0) => return Ok((out, read_total)),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(BoundedReadError::Io(e.to_string(), read_total)),
        };
        read_total = read_total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        if out.len().saturating_add(n) > limit {
            return Err(BoundedReadError::TooLarge(read_total));
        }
        out.extend_from_slice(&buf[..n]);
    }
}

fn hash_file_bounded(file: &mut File, max_bytes: u64) -> Result<(u64, String), CopyFailure> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; COPY_CHUNK_BYTES];
    let mut read_total: u64 = 0;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err((SkipReason::CopyError, Some(e.to_string()))),
        };
        let next = read_total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        if next > max_bytes {
            return Err((SkipReason::FileTooLarge, None));
        }
        hasher.update(&buf[..n]);
        read_total = next;
    }
    Ok((read_total, finish_sha256_hex(hasher)))
}

fn map_open_err(err: OpenSourceError) -> (SkipReason, Option<String>) {
    match err {
        OpenSourceError::UnsafePath => (SkipReason::UnsafePath, None),
        OpenSourceError::InvalidPath => (SkipReason::InvalidPathOrSession, None),
        OpenSourceError::FileTooLarge => (SkipReason::FileTooLarge, None),
        OpenSourceError::Io(d) => (SkipReason::CopyError, Some(d)),
    }
}

fn check_turn_quota(count: usize, total: u64, size: u64) -> Option<SkipReason> {
    if size > MAX_RESULT_FILE_BYTES {
        Some(SkipReason::FileTooLarge)
    } else if count >= MAX_RESULT_FILES_PER_TURN {
        Some(SkipReason::TurnFileCountLimit)
    } else if total.saturating_add(size) > MAX_RESULT_TOTAL_BYTES_PER_TURN {
        Some(SkipReason::TurnTotalSizeLimit)
    } else {
        None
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

fn ensure_results_dir_pinned(
    data_dir: &Path,
    session_id: &str,
) -> Result<Arc<PinnedDir>, (SkipReason, String)> {
    if !data_dir.exists() {
        std::fs::create_dir_all(data_dir)
            .map_err(|e| (SkipReason::CopyError, format!("create data dir: {e}")))?;
    }
    let data_pin = open_pinned_dir(data_dir)
        .map_err(|e| (SkipReason::UnsafePath, format!("pin data dir: {e}")))?;
    let mut cur = data_pin;
    for seg in ["artifacts", session_id, "results"] {
        cur = ensure_child_dir_0700(&cur, seg).map_err(|e| {
            let reason = if is_eloop_error(&e) || e.kind() == ErrorKind::InvalidInput {
                SkipReason::UnsafePath
            } else {
                SkipReason::CopyError
            };
            (reason, format!("ensure results dir {seg}: {e}"))
        })?;
    }
    set_dir_mode_0700(&cur)
        .map_err(|e| (SkipReason::CopyError, format!("chmod results dir: {e}")))?;
    Ok(Arc::new(cur))
}

fn create_temp_file(dir: &Arc<PinnedDir>, name: &str) -> std::io::Result<(File, TempFileGuard)> {
    let file = create_new_child_file_0600(dir, name)?;
    Ok((
        file,
        TempFileGuard {
            dir: Arc::clone(dir),
            name: name.to_string(),
            active: true,
        },
    ))
}

type CopyFailure = (SkipReason, Option<String>);

fn copy_stream(
    src: &mut File,
    dst: &mut File,
    total_bytes: u64,
    free: u64,
) -> Result<(u64, String), CopyFailure> {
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
        if let Some(r) = check_turn_quota(0, total_bytes, next) {
            return Err((r, None));
        }
        if free < MIN_FREE_DISK_BYTES.saturating_add(next) {
            return Err((SkipReason::LowDiskSpace, None));
        }
        dst.write_all(&buf[..n])
            .map_err(|e| (SkipReason::CopyError, Some(e.to_string())))?;
        hasher.update(&buf[..n]);
        copied = next;
    }
    Ok((copied, finish_sha256_hex(hasher)))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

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
        let root_pin = open_pinned_dir(&workdir).expect("pin workdir");
        let low = DiskGuard::new();
        low.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES - 1));
        let home = home_dir.to_str();
        let low_res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home,
            session_id: "s-low",
            turn_key: "t1",
            changes: &changes,
            disk_guard: &low,
            cancelled: None,
        });
        assert!(low_res.copied.is_empty() && low_res.skipped.len() == changes.len());
        assert!(low_res.notice_message().expect("low").contains("2GB"));
        assert!(!data_dir.join("artifacts").exists());
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home,
            session_id: "s-ok",
            turn_key: "t1",
            changes: &changes,
            disk_guard: &ok,
            cancelled: None,
        });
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(data_dir.join("artifacts/s-ok/results"))
                .expect("results meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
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
        let root_pin = open_pinned_dir(&workdir).expect("pin");
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let list = [added("report.md", 4)];
        let home = home_dir.to_str();
        let res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home,
            session_id: "s-sym",
            turn_key: "t1",
            changes: &list,
            disk_guard: &ok,
            cancelled: None,
        });
        assert!(res.copied.is_empty() && res.skipped.len() == 1);
        assert_eq!(res.skipped[0].reason, SkipReason::UnsafePath);
        assert!(!data_dir.join("artifacts").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_never_overwrites_existing_result_and_skips_unchanged_before_dir_create() {
        let base = temp_root("noreplace");
        let (workdir, data_dir, home_dir) = (base.join("w"), base.join("d"), base.join("h"));
        for d in [&workdir, &data_dir, &home_dir] {
            fs::create_dir_all(d).expect("mkdir");
        }
        let target = workdir.join("note.md");
        fs::write(&target, b"first").expect("write first");
        let mut h = Sha256::new();
        h.update(b"first");
        let first_sha = finish_sha256_hex(h);
        let root_pin = open_pinned_dir(&workdir).expect("pin");
        let home = home_dir.to_str();

        let low = DiskGuard::new();
        low.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES - 1));
        let unchanged = [ChangedFile {
            name: "note.md".to_string(),
            size: 5,
            mtime: None,
            kind: ChangeKind::Modified,
            previous_sha256: Some(first_sha.clone()),
        }];
        let unch_res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home,
            session_id: "s1",
            turn_key: "t1",
            changes: &unchanged,
            disk_guard: &low,
            cancelled: None,
        });
        assert!(unch_res.copied.is_empty() && unch_res.skipped.is_empty());
        assert!(!data_dir.join("artifacts").exists());

        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let first_changes = [added("note.md", 5)];
        let first_res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home,
            session_id: "s1",
            turn_key: "t1",
            changes: &first_changes,
            disk_guard: &ok,
            cancelled: None,
        });
        assert_eq!(first_res.copied.len(), 1);
        assert!(first_res.copied[0].newly_created);

        fs::write(&target, b"second-content").expect("overwrite src");
        let second_changes = [added("note.md", 14)];
        let second_res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home,
            session_id: "s1",
            turn_key: "t1",
            changes: &second_changes,
            disk_guard: &ok,
            cancelled: None,
        });
        assert_eq!(second_res.copied.len(), 1);
        assert!(!second_res.copied[0].newly_created);
        assert_eq!(second_res.copied[0].sha256, first_sha);
        let on_disk = fs::read(data_dir.join(&first_res.copied[0].rel_path)).expect("read stored");
        assert_eq!(on_disk, b"first");

        cleanup_newly_created_files(second_res.results_dir.as_deref(), &second_res.copied);
        assert!(data_dir.join(&first_res.copied[0].rel_path).exists());

        cleanup_newly_created_files(first_res.results_dir.as_deref(), &first_res.copied);
        assert!(!data_dir.join(&first_res.copied[0].rel_path).exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn already_exists_size_counts_toward_turn_total_cap() {
        let base = temp_root("existing-cap");
        let (workdir, data_dir, home_dir) = (base.join("w"), base.join("d"), base.join("h"));
        for d in [&workdir, &data_dir, &home_dir] {
            fs::create_dir_all(d).expect("mkdir");
        }
        let results_dir = data_dir.join("artifacts/s-cap/results");
        fs::create_dir_all(&results_dir).expect("mkdir results");
        let mut changes = Vec::new();
        for idx in 0..10 {
            let md_name = format!("big-{idx:02}.md");
            let src = File::create(workdir.join(&md_name)).expect("create src");
            src.set_len(MAX_RESULT_FILE_BYTES).expect("len src");
            let mut kh = Sha256::new();
            kh.update(format!("s-cap\0t1\0{md_name}").as_bytes());
            let stored = format!("{}.md", finish_sha256_hex(kh));
            let ex = File::create(results_dir.join(&stored)).expect("create existing");
            ex.set_len(MAX_RESULT_FILE_BYTES).expect("len existing");
            changes.push(added(&md_name, MAX_RESULT_FILE_BYTES));
        }
        fs::write(workdir.join("overflow.md"), b"x").expect("write overflow");
        changes.push(added("overflow.md", 1));
        let root_pin = open_pinned_dir(&workdir).expect("pin");
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 500 * 1024 * 1024));
        let res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home: home_dir.to_str(),
            session_id: "s-cap",
            turn_key: "t1",
            changes: &changes,
            disk_guard: &ok,
            cancelled: None,
        });
        assert_eq!(res.copied.len(), 10);
        assert!(res.copied.iter().all(|c| !c.newly_created));
        assert!(
            res.skipped
                .iter()
                .any(|s| s.name == "overflow.md" && s.reason == SkipReason::TurnTotalSizeLimit)
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn staged_copy_batch_drop_removes_only_newly_created_files_unless_disarmed() {
        let base = temp_root("staged-guard");
        let (workdir, data_dir, home_dir) = (base.join("w"), base.join("d"), base.join("h"));
        for d in [&workdir, &data_dir, &home_dir] {
            fs::create_dir_all(d).expect("mkdir");
        }
        fs::write(workdir.join("keep.md"), b"keep").expect("write keep");
        let root_pin = open_pinned_dir(&workdir).expect("pin");
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let keep_first = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home: home_dir.to_str(),
            session_id: "s-guard",
            turn_key: "t1",
            changes: &[added("keep.md", 4)],
            disk_guard: &ok,
            cancelled: None,
        });
        let keep_path = data_dir.join(&keep_first.copied[0].rel_path);
        assert!(keep_path.exists());

        fs::write(workdir.join("staged.md"), b"staged").expect("write staged");
        let mixed = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home: home_dir.to_str(),
            session_id: "s-guard",
            turn_key: "t1",
            changes: &[added("keep.md", 4), added("staged.md", 6)],
            disk_guard: &ok,
            cancelled: None,
        });
        let staged_path = data_dir.join(&mixed.copied[1].rel_path);
        assert!(staged_path.exists());
        assert!(!mixed.copied[0].newly_created);
        assert!(mixed.copied[1].newly_created);
        drop(StagedCopyBatch::new(mixed));
        assert!(keep_path.exists());
        assert!(!staged_path.exists());

        let disarmed_res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home: home_dir.to_str(),
            session_id: "s-guard",
            turn_key: "t1",
            changes: &[added("staged.md", 6)],
            disk_guard: &ok,
            cancelled: None,
        });
        let disarmed_path = data_dir.join(&disarmed_res.copied[0].rel_path);
        let committed = StagedCopyBatch::new(disarmed_res).disarm();
        drop(committed);
        assert!(disarmed_path.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn copy_filters_chart_json_and_notebooks_and_rejects_general_or_protected_json() {
        let base = temp_root("chart-notebook");
        let (workdir, data_dir, home_dir) = (base.join("w"), base.join("d"), base.join("h"));
        for d in [&workdir, &data_dir, &home_dir] {
            fs::create_dir_all(d).expect("mkdir");
        }
        let valid_chart = br#"{"schema":"nara.report.v1","title":"Poster","kpis":[{"label":"Total","value":184}]}"#;
        let valid_nb = br#"{"nbformat":4,"cells":[{"cell_type":"code","source":["print(1)"],"outputs":[{"output_type":"display_data","data":{"text/html":["<script>x</script>"],"text/plain":["ok"]}}]}]}"#;
        let settings_json = br#"{"theme":"dark","port":8080}"#;
        let bad_chart = br#"{"schema":"nara.report.v1","title":""}"#;
        let bad_nb = br#"{"nbformat":3,"cells":[]}"#;
        fs::write(workdir.join("poster-channel-chart.json"), valid_chart).expect("chart");
        fs::write(workdir.join("poster-analysis.ipynb"), valid_nb).expect("nb");
        fs::write(workdir.join("settings.json"), settings_json).expect("settings");
        fs::write(workdir.join("bad-chart.json"), bad_chart).expect("bad chart");
        fs::write(workdir.join("bad.ipynb"), bad_nb).expect("bad nb");
        fs::write(workdir.join("auth.json"), valid_chart).expect("auth");
        fs::write(workdir.join("note.md"), b"# Keep").expect("md");
        let root_pin = open_pinned_dir(&workdir).expect("pin");
        let ok = DiskGuard::new();
        ok.set_override_free_bytes(Some(MIN_FREE_DISK_BYTES + 10 * 1024 * 1024));
        let changes = [
            added("poster-channel-chart.json", valid_chart.len() as u64),
            added("poster-analysis.ipynb", valid_nb.len() as u64),
            added("settings.json", settings_json.len() as u64),
            added("bad-chart.json", bad_chart.len() as u64),
            added("bad.ipynb", bad_nb.len() as u64),
            added("auth.json", valid_chart.len() as u64),
            added("note.md", 6),
        ];
        let res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home: home_dir.to_str(),
            session_id: "s-json",
            turn_key: "t1",
            changes: &changes,
            disk_guard: &ok,
            cancelled: None,
        });
        let copied_names: Vec<&str> = res.copied.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            copied_names,
            vec![
                "poster-channel-chart.json",
                "poster-analysis.ipynb",
                "note.md"
            ]
        );
        assert_eq!(res.copied[0].media_type, "application/json");
        assert_eq!(res.copied[0].kind, "file");
        assert_eq!(res.copied[1].media_type, "application/x-ipynb+json");
        assert_eq!(res.copied[1].kind, "file");
        assert_eq!(res.skipped.len(), 1);
        assert_eq!(res.skipped[0].name, "auth.json");
        assert_eq!(res.skipped[0].reason, SkipReason::UnsafePath);

        let tamper_dir = data_dir.join("artifacts/s-tamper/results");
        fs::create_dir_all(&tamper_dir).expect("mkdir tamper");
        let mut kh = Sha256::new();
        kh.update(b"s-tamper\0t1\0poster-channel-chart.json");
        let stored = format!("{}.json", finish_sha256_hex(kh));
        fs::write(tamper_dir.join(&stored), settings_json).expect("write tampered");
        let tamper_res = copy_changed_files_with_root(CopyRequest {
            root_dir: &root_pin,
            data_dir: &data_dir,
            home: home_dir.to_str(),
            session_id: "s-tamper",
            turn_key: "t1",
            changes: &[added("poster-channel-chart.json", valid_chart.len() as u64)],
            disk_guard: &ok,
            cancelled: None,
        });
        assert!(tamper_res.copied.is_empty());
        assert_eq!(tamper_res.skipped.len(), 1);
        assert_eq!(tamper_res.skipped[0].reason, SkipReason::UnsafePath);

        let _ = fs::remove_dir_all(&base);
    }
}
