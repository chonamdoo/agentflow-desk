use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use af_protocol::validate_coordinator_host_id;
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::client::ReportAttemptRequest;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

#[derive(Debug, Error)]
pub enum JournalError {
    #[error("invalid journal key segment: {0}")]
    InvalidSegment(String),
    #[error("attempt already has a durable journal entry")]
    AlreadyReserved,
    #[error("journal i/o error: {0}")]
    Io(String),
    #[error("journal parse error: {0}")]
    Parse(String),
}

pub use crate::process_identity::ProcessIdentity;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JournalState {
    Reserved {
        lease_id: String,
    },
    Starting {
        lease_id: String,
    },
    Gated {
        lease_id: String,
        process: Option<ProcessIdentity>,
    },
    Started {
        lease_id: String,
        process: Option<ProcessIdentity>,
    },
    Reporting {
        lease_id: String,
        body: Box<ReportAttemptRequest>,
        result_sha256: String,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        client_error_retries: u32,
    },
    CancelAcking {
        lease_id: String,
    },
    Completed {
        lease_id: String,
        outcome: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub app_qa_run_id: String,
    pub reserved_at: String,
    pub updated_at: String,
    #[serde(flatten)]
    pub state: JournalState,
}

impl JournalEntry {
    pub fn new_reserved(
        request_id: String,
        platform: String,
        attempt: i64,
        app_qa_run_id: String,
        lease_id: String,
    ) -> Self {
        let now = now_iso();
        Self {
            request_id,
            platform,
            attempt,
            app_qa_run_id,
            reserved_at: now.clone(),
            updated_at: now,
            state: JournalState::Reserved { lease_id },
        }
    }

    pub fn with_starting(&self, lease_id: String) -> Self {
        Self {
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            app_qa_run_id: self.app_qa_run_id.clone(),
            reserved_at: self.reserved_at.clone(),
            updated_at: now_iso(),
            state: JournalState::Starting { lease_id },
        }
    }

    pub fn with_gated(&self, lease_id: String, process: Option<ProcessIdentity>) -> Self {
        Self {
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            app_qa_run_id: self.app_qa_run_id.clone(),
            reserved_at: self.reserved_at.clone(),
            updated_at: now_iso(),
            state: JournalState::Gated { lease_id, process },
        }
    }

    pub fn with_started(&self, lease_id: String, process: Option<ProcessIdentity>) -> Self {
        Self {
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            app_qa_run_id: self.app_qa_run_id.clone(),
            reserved_at: self.reserved_at.clone(),
            updated_at: now_iso(),
            state: JournalState::Started { lease_id, process },
        }
    }

    pub fn with_reporting(
        &self,
        lease_id: String,
        body: ReportAttemptRequest,
        result_sha256: String,
    ) -> Self {
        self.with_reporting_retry(lease_id, body, result_sha256, 0)
    }

    pub fn with_reporting_retry(
        &self,
        lease_id: String,
        body: ReportAttemptRequest,
        result_sha256: String,
        client_error_retries: u32,
    ) -> Self {
        Self {
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            app_qa_run_id: self.app_qa_run_id.clone(),
            reserved_at: self.reserved_at.clone(),
            updated_at: now_iso(),
            state: JournalState::Reporting {
                lease_id,
                body: Box::new(body),
                result_sha256,
                client_error_retries,
            },
        }
    }

    pub fn with_cancel_acking(&self, lease_id: String) -> Self {
        Self {
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            app_qa_run_id: self.app_qa_run_id.clone(),
            reserved_at: self.reserved_at.clone(),
            updated_at: now_iso(),
            state: JournalState::CancelAcking { lease_id },
        }
    }

    pub fn with_completed(&self, lease_id: String, outcome: impl Into<String>) -> Self {
        Self {
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            app_qa_run_id: self.app_qa_run_id.clone(),
            reserved_at: self.reserved_at.clone(),
            updated_at: now_iso(),
            state: JournalState::Completed {
                lease_id,
                outcome: outcome.into(),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct JobJournal {
    dir: PathBuf,
    coordinator_host_id: Option<String>,
    strict_mode: bool,
}

impl JobJournal {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            coordinator_host_id: None,
            strict_mode: false,
        }
    }

    pub fn new_strict(dir: PathBuf) -> Self {
        Self {
            dir,
            coordinator_host_id: None,
            strict_mode: true,
        }
    }

    pub fn for_coordinator(
        base_dir: impl AsRef<Path>,
        coordinator_host_id: &str,
    ) -> Result<Self, JournalError> {
        let dir = coordinator_journal_dir(base_dir.as_ref(), coordinator_host_id)?;
        Ok(Self {
            dir,
            coordinator_host_id: Some(coordinator_host_id.to_string()),
            strict_mode: true,
        })
    }

    pub fn coordinator_host_id(&self) -> Option<&str> {
        self.coordinator_host_id.as_deref()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn entry_path(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
    ) -> Result<PathBuf, JournalError> {
        validate_segment(request_id)?;
        validate_segment(platform)?;
        if attempt < 1 {
            return Err(JournalError::InvalidSegment(attempt.to_string()));
        }
        Ok(self
            .dir
            .join(format!("{request_id}__{platform}__{attempt}.json")))
    }

    pub fn reserve_exclusive(&self, entry: &JournalEntry) -> Result<PathBuf, JournalError> {
        let path = self.entry_path(&entry.request_id, &entry.platform, entry.attempt)?;
        ensure_private_journal_dir(&self.dir, self.strict_mode)?;
        verify_existing_file_if_present(&path, self.strict_mode)?;

        let payload =
            serde_json::to_vec_pretty(entry).map_err(|err| JournalError::Parse(err.to_string()))?;

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }

        let mut file = match opts.open(&path) {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(JournalError::AlreadyReserved);
            }
            Err(err) => return Err(JournalError::Io(err.to_string())),
        };
        if let Err(err) = file.write_all(&payload).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(JournalError::Io(err.to_string()));
        }
        drop(file);
        sync_dir_best_effort(&self.dir);
        Ok(path)
    }

    pub fn update_atomic(&self, entry: &JournalEntry) -> Result<(), JournalError> {
        let path = self.entry_path(&entry.request_id, &entry.platform, entry.attempt)?;
        ensure_private_journal_dir(&self.dir, self.strict_mode)?;
        verify_existing_file_if_present(&path, self.strict_mode)?;
        let tmp_path = self.dir.join(format!(".tmp-journal-{}", Uuid::new_v4()));
        let payload =
            serde_json::to_vec_pretty(entry).map_err(|err| JournalError::Parse(err.to_string()))?;

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }

        let mut file = opts
            .open(&tmp_path)
            .map_err(|err| JournalError::Io(err.to_string()))?;
        if let Err(err) = file.write_all(&payload).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&tmp_path);
            return Err(JournalError::Io(err.to_string()));
        }
        drop(file);

        if let Err(err) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(JournalError::Io(err.to_string()));
        }
        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
        sync_dir_best_effort(&self.dir);
        Ok(())
    }

    pub fn list_entries(&self) -> Result<Vec<JournalEntry>, JournalError> {
        let strict_mode = self.strict_mode;
        if strict_mode
            && let Some(parent) = self.dir.parent()
            && !verify_existing_dir(parent, true)?
        {
            return Ok(Vec::new());
        }
        if !verify_existing_dir(&self.dir, strict_mode)? {
            return Ok(Vec::new());
        }
        let read_dir = match fs::read_dir(&self.dir) {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(JournalError::Io(err.to_string())),
        };
        let mut entries = Vec::new();
        for item in read_dir {
            let item = item.map_err(|err| JournalError::Io(err.to_string()))?;
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !name.ends_with(".json") {
                continue;
            }
            let entry_path = item.path();
            verify_existing_file(&entry_path, strict_mode)?;
            let raw =
                fs::read_to_string(&entry_path).map_err(|err| JournalError::Io(err.to_string()))?;
            let parsed: JournalEntry =
                serde_json::from_str(&raw).map_err(|err| JournalError::Parse(err.to_string()))?;
            entries.push(parsed);
        }
        entries.sort_by(|a, b| {
            (&a.request_id, &a.platform, a.attempt).cmp(&(&b.request_id, &b.platform, b.attempt))
        });
        Ok(entries)
    }
}

pub(crate) fn coordinator_journal_dir_name(coordinator_host_id: &str) -> String {
    let digest = af_redact::sha256_hex(coordinator_host_id.as_bytes());
    let suffix = &digest[..16];
    format!("{}-{suffix}", coordinator_host_id.to_ascii_lowercase())
}

pub fn coordinator_journal_dir(
    base_dir: &Path,
    coordinator_host_id: &str,
) -> Result<PathBuf, JournalError> {
    validate_coordinator_host_id(coordinator_host_id)
        .map_err(|_| JournalError::InvalidSegment(coordinator_host_id.to_string()))?;
    let coordinators_root = base_dir.join("coordinators");
    let dir_name = coordinator_journal_dir_name(coordinator_host_id);
    if verify_existing_dir(&coordinators_root, true)? {
        let read_dir =
            fs::read_dir(&coordinators_root).map_err(|err| JournalError::Io(err.to_string()))?;
        for item in read_dir {
            let item = item.map_err(|err| JournalError::Io(err.to_string()))?;
            let existing = item.file_name().to_string_lossy().into_owned();
            if existing != dir_name && existing.eq_ignore_ascii_case(&dir_name) {
                return Err(JournalError::InvalidSegment(
                    coordinator_host_id.to_string(),
                ));
            }
        }
    }
    let resolved = coordinators_root.join(&dir_name);
    if resolved.parent() != Some(coordinators_root.as_path())
        || resolved.file_name().and_then(|n| n.to_str()) != Some(dir_name.as_str())
    {
        return Err(JournalError::InvalidSegment(
            coordinator_host_id.to_string(),
        ));
    }
    let _ = verify_existing_dir(&resolved, true)?;
    Ok(resolved)
}

fn verify_existing_dir(dir: &Path, strict_mode: bool) -> Result<bool, JournalError> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(JournalError::Io(err.to_string())),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(JournalError::Io(format!(
            "unsafe journal dir path: {}",
            dir.display()
        )));
    }
    #[cfg(unix)]
    if strict_mode {
        let mode = meta.permissions().mode() & 0o7777;
        if mode & 0o077 != 0 {
            return Err(JournalError::Io(format!(
                "insecure journal dir permissions {mode:#o}: {}",
                dir.display()
            )));
        }
    }
    let _ = strict_mode;
    Ok(true)
}

fn verify_existing_file_if_present(path: &Path, strict_mode: bool) -> Result<(), JournalError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(JournalError::Io(format!(
                    "unsafe journal entry path: {}",
                    path.display()
                )));
            }
            #[cfg(unix)]
            if strict_mode {
                let mode = meta.permissions().mode() & 0o7777;
                if mode & 0o077 != 0 {
                    return Err(JournalError::Io(format!(
                        "insecure journal entry permissions {mode:#o}: {}",
                        path.display()
                    )));
                }
            }
            let _ = strict_mode;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(JournalError::Io(err.to_string())),
    }
}

fn verify_existing_file(path: &Path, strict_mode: bool) -> Result<(), JournalError> {
    let meta = fs::symlink_metadata(path).map_err(|err| JournalError::Io(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(JournalError::Io(format!(
            "unsafe journal entry path: {}",
            path.display()
        )));
    }
    #[cfg(unix)]
    if strict_mode {
        let mode = meta.permissions().mode() & 0o7777;
        if mode & 0o077 != 0 {
            return Err(JournalError::Io(format!(
                "insecure journal entry permissions {mode:#o}: {}",
                path.display()
            )));
        }
    }
    let _ = strict_mode;
    Ok(())
}

fn ensure_private_journal_dir(dir: &Path, strict_mode: bool) -> Result<(), JournalError> {
    let parent_existed = if strict_mode && let Some(parent) = dir.parent() {
        verify_existing_dir(parent, true)?
    } else {
        true
    };
    let dir_existed = verify_existing_dir(dir, strict_mode)?;
    if !dir_existed {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(dir)
            .map_err(|err| JournalError::Io(err.to_string()))?;
    }
    #[cfg(unix)]
    {
        if strict_mode
            && !parent_existed
            && let Some(parent) = dir.parent()
        {
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
                .map_err(|err| JournalError::Io(err.to_string()))?;
            let mode = fs::symlink_metadata(parent)
                .map_err(|err| JournalError::Io(err.to_string()))?
                .permissions()
                .mode()
                & 0o7777;
            if mode != 0o700 {
                return Err(JournalError::Io(format!(
                    "insecure journal dir permissions {mode:#o}: {}",
                    parent.display()
                )));
            }
        }
        if !dir_existed {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .map_err(|err| JournalError::Io(err.to_string()))?;
            let mode = fs::symlink_metadata(dir)
                .map_err(|err| JournalError::Io(err.to_string()))?
                .permissions()
                .mode()
                & 0o7777;
            if mode != 0o700 {
                return Err(JournalError::Io(format!(
                    "insecure journal dir permissions {mode:#o}: {}",
                    dir.display()
                )));
            }
        }
    }
    Ok(())
}

fn validate_segment(raw: &str) -> Result<(), JournalError> {
    if raw.is_empty()
        || raw.len() > 128
        || raw.contains("..")
        || raw.contains('/')
        || raw.contains('\\')
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(JournalError::InvalidSegment(raw.to_string()));
    }
    Ok(())
}

fn sync_dir_best_effort(dir: &Path) {
    if let Ok(file) = File::open(dir) {
        let _ = file.sync_all();
    }
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-qa-journal-test-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        dir
    }

    #[test]
    fn coordinator_journals_isolate_identical_request_ids() {
        let base = temp_dir("isolate");
        let host_a = JobJournal::for_coordinator(&base, "gcp-pm-a").unwrap();
        let host_b = JobJournal::for_coordinator(&base, "gcp-pm-b").unwrap();

        assert_eq!(host_a.coordinator_host_id(), Some("gcp-pm-a"));
        assert_eq!(host_b.coordinator_host_id(), Some("gcp-pm-b"));
        assert_eq!(
            host_a.dir(),
            base.join("coordinators")
                .join(coordinator_journal_dir_name("gcp-pm-a"))
        );
        assert_eq!(
            host_b.dir(),
            base.join("coordinators")
                .join(coordinator_journal_dir_name("gcp-pm-b"))
        );

        let entry_a = JournalEntry::new_reserved(
            "req-42".to_string(),
            "ios".to_string(),
            1,
            "dq-req-42-ios-1".to_string(),
            "lease-same".to_string(),
        );
        let entry_b = JournalEntry::new_reserved(
            "req-42".to_string(),
            "ios".to_string(),
            1,
            "dq-req-42-ios-1".to_string(),
            "lease-same".to_string(),
        );

        let path_a = host_a.reserve_exclusive(&entry_a).unwrap();
        let path_b = host_b.reserve_exclusive(&entry_b).unwrap();
        assert_ne!(path_a, path_b);
        assert!(matches!(
            host_a.reserve_exclusive(&entry_a),
            Err(JournalError::AlreadyReserved)
        ));
        assert_eq!(host_a.list_entries().unwrap().len(), 1);
        assert_eq!(host_b.list_entries().unwrap().len(), 1);

        let legacy = JobJournal::new(base.clone());
        assert_eq!(legacy.coordinator_host_id(), None);
        assert!(legacy.reserve_exclusive(&entry_a).is_ok());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn coordinator_journal_rejects_traversal_and_case_collision() {
        let base = temp_dir("traversal");
        for bad in [
            "../evil",
            "..",
            ".",
            "a/b",
            "a\\b",
            "",
            "-leading",
            "trailing.",
            "bad\0id",
            "has space",
        ] {
            assert!(
                matches!(
                    JobJournal::for_coordinator(&base, bad),
                    Err(JournalError::InvalidSegment(_))
                ),
                "should reject coordinator_host_id={bad:?}"
            );
        }

        let journal_lower = JobJournal::for_coordinator(&base, "pm-host-a").unwrap();
        let journal_upper = JobJournal::for_coordinator(&base, "PM-HOST-A").unwrap();
        assert_ne!(journal_lower.dir(), journal_upper.dir());
        assert_ne!(
            journal_lower
                .dir()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase(),
            journal_upper
                .dir()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase()
        );

        let entry = JournalEntry::new_reserved(
            "req-1".to_string(),
            "ios".to_string(),
            1,
            "dq-1".to_string(),
            "lease-1".to_string(),
        );
        let lower_path = journal_lower.reserve_exclusive(&entry).unwrap();
        let upper_path = journal_upper.reserve_exclusive(&entry).unwrap();
        assert_ne!(lower_path, upper_path);
        assert_eq!(journal_lower.list_entries().unwrap().len(), 1);
        assert_eq!(journal_upper.list_entries().unwrap().len(), 1);

        let bad_base = temp_dir("readdir-fail");
        fs::write(bad_base.join("coordinators"), b"not-a-dir").unwrap();
        assert!(matches!(
            JobJournal::for_coordinator(&bad_base, "pm-host-a"),
            Err(JournalError::Io(_))
        ));

        let _ = fs::remove_dir_all(&bad_base);
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn journal_rejects_symlinks_and_group_world_accessible_dirs() {
        let base = temp_dir("perms");
        let coordinators = base.join("coordinators");
        fs::create_dir_all(&coordinators).unwrap();
        fs::set_permissions(&coordinators, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            JobJournal::for_coordinator(&base, "pm-host-a"),
            Err(JournalError::Io(_))
        ));

        fs::set_permissions(&coordinators, fs::Permissions::from_mode(0o700)).unwrap();
        let journal = JobJournal::for_coordinator(&base, "pm-host-a").unwrap();
        let entry = JournalEntry::new_reserved(
            "req-perm".to_string(),
            "ios".to_string(),
            1,
            "dq-perm".to_string(),
            "lease-perm".to_string(),
        );
        let entry_path = journal.reserve_exclusive(&entry).unwrap();
        assert_eq!(
            fs::symlink_metadata(&coordinators)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );
        assert_eq!(
            fs::symlink_metadata(journal.dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );

        fs::set_permissions(journal.dir(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(journal.list_entries(), Err(JournalError::Io(_))));
        assert!(matches!(
            journal.update_atomic(&entry),
            Err(JournalError::Io(_))
        ));

        fs::set_permissions(journal.dir(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&entry_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(journal.list_entries(), Err(JournalError::Io(_))));
        assert!(matches!(
            journal.update_atomic(&entry),
            Err(JournalError::Io(_))
        ));
        let strict = JobJournal::new_strict(journal.dir().to_path_buf());
        assert!(matches!(strict.list_entries(), Err(JournalError::Io(_))));
        assert!(matches!(
            strict.update_atomic(&entry),
            Err(JournalError::Io(_))
        ));

        let sym_base = temp_dir("sym");
        let real_target = temp_dir("sym-target");
        std::os::unix::fs::symlink(&real_target, sym_base.join("coordinators")).unwrap();
        assert!(matches!(
            JobJournal::for_coordinator(&sym_base, "pm-host-a"),
            Err(JournalError::Io(_))
        ));

        let sym_entry_base = temp_dir("sym-entry");
        let sym_journal = JobJournal::for_coordinator(&sym_entry_base, "pm-host-a").unwrap();
        ensure_private_journal_dir(sym_journal.dir(), true).unwrap();
        let target_file = sym_entry_base.join("outside.json");
        fs::write(&target_file, b"{}").unwrap();
        let bad_entry = sym_journal.entry_path("req-sym", "ios", 1).unwrap();
        std::os::unix::fs::symlink(&target_file, &bad_entry).unwrap();
        assert!(matches!(
            sym_journal.list_entries(),
            Err(JournalError::Io(_))
        ));

        let _ = fs::remove_dir_all(&sym_entry_base);
        let _ = fs::remove_dir_all(&real_target);
        let _ = fs::remove_dir_all(&sym_base);
        let _ = fs::remove_dir_all(&base);
    }
}
