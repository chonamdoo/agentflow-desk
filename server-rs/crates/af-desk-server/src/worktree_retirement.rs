use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use af_desk_db::{DeskDb, SessionRecord};
use af_skill_bundle::fs_no_follow::rename_no_replace;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::OwnedMutexGuard;
use tokio::task::JoinHandle;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::lsp_manager::{LspManager, WorktreeRetirementFence};
use crate::routes_batch1::run_db;
use crate::worktree_identity::{DirectoryId, PathBinding, WorktreeIdentity, WorktreeProbe};

const GIT_COMMAND_LIMIT: Duration = Duration::from_secs(60);
const GIT_KILL_LIMIT: Duration = Duration::from_secs(5);

static ACTIVE_CLEANUPS: LazyLock<Mutex<HashSet<DirectoryId>>> = LazyLock::new(Mutex::default);

struct CleanupClaim(DirectoryId);

impl CleanupClaim {
    fn acquire(identity: &WorktreeIdentity) -> Option<Self> {
        ACTIVE_CLEANUPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(identity.id())
            .then(|| Self(identity.id()))
    }
}

impl Drop for CleanupClaim {
    fn drop(&mut self) {
        ACTIVE_CLEANUPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRemovalOutcome {
    pub status: &'static str,
    pub message: Option<String>,
    pub preserved_at: Option<PathBuf>,
}

impl WorktreeRemovalOutcome {
    pub fn none() -> Self {
        Self::new("none", None)
    }

    pub fn kept(message: impl Into<String>) -> Self {
        Self::new("kept_changes", Some(message.into()))
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new("failed", Some(message.into()))
    }

    fn skipped(message: &str) -> Self {
        Self::new("skipped_external", Some(message.to_string()))
    }

    fn new(status: &'static str, message: Option<String>) -> Self {
        Self {
            status,
            message,
            preserved_at: None,
        }
    }

    pub fn is_removed(&self) -> bool {
        self.status == "removed"
    }

    pub fn to_json(&self) -> Value {
        json!({
            "status": self.status,
            "message": self.message,
        })
    }
}

pub struct WorktreeRetirement {
    pub approved_repo_root: Option<PathBuf>,
    pub probe: WorktreeProbe,
    pub lsp_manager: Option<Arc<LspManager>>,
}

pub struct SessionWorktreeCleanup {
    pub db: Arc<DeskDb>,
    pub realtime: Option<Arc<Batch4State>>,
    pub session_id: String,
    pub worktree_path: String,
    pub stale_cutoff: Option<String>,
    pub retirement: WorktreeRetirement,
}

pub struct SessionWorktreeCleanupResult {
    pub outcome: WorktreeRemovalOutcome,
    pub session: Option<SessionRecord>,
}

impl SessionWorktreeCleanup {
    pub fn begin(
        self,
        session_lease: Option<OwnedMutexGuard<()>>,
    ) -> JoinHandle<SessionWorktreeCleanupResult> {
        tokio::spawn(async move {
            let _session_lease = session_lease;
            let db = Arc::clone(&self.db);
            let realtime = self.realtime.clone();
            let result = self.run().await;
            if let Some(realtime) = realtime {
                sync_db_events_and_notify(&db, &realtime).await;
            }
            result
        })
    }

    async fn run(self) -> SessionWorktreeCleanupResult {
        let original = match &self.retirement.probe {
            WorktreeProbe::Present(original) => Arc::clone(original),
            WorktreeProbe::Missing => {
                let outcome = self.retirement.run().await;
                let (session_id, path) = (self.session_id, self.worktree_path);
                let session = run_db(&self.db, move |db| {
                    db.record_absent_worktree(&session_id, &path)
                })
                .await
                .ok()
                .flatten();
                return SessionWorktreeCleanupResult { outcome, session };
            }
            WorktreeProbe::Inaccessible(_) => {
                return SessionWorktreeCleanupResult {
                    outcome: self.retirement.run().await,
                    session: None,
                };
            }
        };
        let Some(_cleanup) = CleanupClaim::acquire(&original) else {
            return SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::kept(
                    "Another cleanup of this worktree is already running",
                ),
                session: None,
            };
        };
        if original.is_displaced() {
            return self.keep_replaced().await;
        }
        let (session_id, path, cutoff) = (
            self.session_id.clone(),
            self.worktree_path.clone(),
            self.stale_cutoff.clone(),
        );
        let claim = match run_db(&self.db, move |db| {
            db.claim_worktree_retirement(&session_id, &path, cutoff.as_deref())
        })
        .await
        {
            Ok(Some(claim)) => claim,
            Ok(None) => {
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::kept(
                        "Another session or running work still uses this worktree, so it was kept",
                    ),
                    session: None,
                };
            }
            Err(err) => {
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::kept(format!(
                        "Could not confirm that the worktree is unused, so it was kept: {err}"
                    )),
                    session: None,
                };
            }
        };
        match (&claim.recorded_identity, original.fingerprint()) {
            (Some(recorded), Some(current)) if *recorded == current => {}
            (Some(_), Some(_)) => return self.keep_replaced().await,
            _ => {
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::kept(
                        "Could not prove that this is the session's original worktree, so it was kept",
                    ),
                    session: None,
                };
            }
        }
        let has_live_terminal = self.realtime.as_ref().is_some_and(|realtime| {
            std::iter::once(&self.session_id)
                .chain(&claim.peer_ids)
                .any(|id| realtime.pty_sessions.has_live_terminal(id))
        });
        if has_live_terminal {
            return SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::kept(
                    "A terminal is still open for this worktree, so it was kept",
                ),
                session: None,
            };
        }
        let _fence = self.retirement.fence();
        let outcome = self.retirement.run().await;
        let session = record_cleanup(
            &self.db,
            self.session_id,
            self.worktree_path,
            claim.peer_ids.clone(),
            original,
            &outcome,
        )
        .await;
        SessionWorktreeCleanupResult { outcome, session }
    }

    async fn keep_replaced(self) -> SessionWorktreeCleanupResult {
        let (session_id, path) = (self.session_id, self.worktree_path);
        let session = run_db(&self.db, move |db| {
            db.record_replaced_worktree(&session_id, &path)
        })
        .await
        .ok();
        SessionWorktreeCleanupResult {
            outcome: WorktreeRemovalOutcome::kept(
                "The worktree path no longer holds the session's original worktree, so it was kept",
            ),
            session,
        }
    }
}

async fn record_cleanup(
    db: &Arc<DeskDb>,
    session_id: String,
    worktree_path: String,
    peer_ids: Vec<String>,
    original: Arc<WorktreeIdentity>,
    outcome: &WorktreeRemovalOutcome,
) -> Option<SessionRecord> {
    if outcome.preserved_at.is_some() || !original.is_displaced() {
        return None;
    }
    let removed = outcome.is_removed();
    run_db(db, move |db| {
        if removed && original.binding() == PathBinding::Missing {
            return db.mark_worktree_removed_for_path(&session_id, &worktree_path, &peer_ids);
        }
        if removed {
            for peer_id in &peer_ids {
                db.mark_session_worktree_removed(peer_id)?;
            }
            return db.mark_session_worktree_removed(&session_id);
        }
        db.record_replaced_worktree(&session_id, &worktree_path)
    })
    .await
    .ok()
}

impl WorktreeRetirement {
    fn fence(&self) -> Option<WorktreeRetirementFence> {
        let (Some(manager), WorktreeProbe::Present(identity)) = (&self.lsp_manager, &self.probe)
        else {
            return None;
        };
        (!is_repository_root(self.approved_repo_root.as_deref(), identity))
            .then(|| manager.fence_worktree(identity))
    }

    pub async fn run(self) -> WorktreeRemovalOutcome {
        let fence = self.fence();
        let identity = match self.probe {
            WorktreeProbe::Missing => {
                if let Some(manager) = &self.lsp_manager {
                    let _ = manager.begin_retire_displaced().await;
                }
                return WorktreeRemovalOutcome::none();
            }
            WorktreeProbe::Inaccessible(reason) => {
                return WorktreeRemovalOutcome::kept(format!(
                    "Could not access the worktree, so it was kept: {reason}"
                ));
            }
            WorktreeProbe::Present(identity) => identity,
        };
        if fence.is_some()
            && let Some(manager) = &self.lsp_manager
            && let Err(err) = manager.begin_retire_worktree(Arc::clone(&identity)).await
        {
            return WorktreeRemovalOutcome::kept(format!(
                "Could not stop the worktree's language servers, so it was kept: {err}"
            ));
        }
        match verify_worktree_removal(self.approved_repo_root.as_deref(), &identity).await {
            Ok(verified) => verified.remove().await,
            Err(kept) => kept,
        }
    }
}

fn is_repository_root(approved: Option<&Path>, identity: &WorktreeIdentity) -> bool {
    approved.is_some_and(|root| {
        matches!(
            WorktreeIdentity::capture(root),
            WorktreeProbe::Present(repo) if repo.same_directory(identity)
        )
    })
}

pub struct VerifiedWorktreeRemoval {
    repo: PathBuf,
    worktree: Arc<WorktreeIdentity>,
    admin: Arc<WorktreeIdentity>,
}

impl VerifiedWorktreeRemoval {
    pub async fn remove(self) -> WorktreeRemovalOutcome {
        if self.worktree.binding() != PathBinding::Same || self.admin.binding() != PathBinding::Same
        {
            return WorktreeRemovalOutcome::kept(
                "The worktree path no longer points to the verified worktree, so it was kept",
            );
        }
        match self.move_into_private().await {
            Ok(moved) => moved.finish().await,
            Err(kept) => kept,
        }
    }

    async fn move_into_private(self) -> Result<MovedWorktree, WorktreeRemovalOutcome> {
        let source = self.worktree.path().to_path_buf();
        let (Some(parent), Some(name)) = (source.parent(), source.file_name()) else {
            return Err(WorktreeRemovalOutcome::kept(
                "The worktree has no parent folder, so it was kept",
            ));
        };
        let private_path = parent.join(format!(".af-worktree-retire-{}", uuid::Uuid::new_v4()));
        DirBuilder::new()
            .mode(0o700)
            .create(&private_path)
            .map_err(|err| {
                WorktreeRemovalOutcome::kept(format!(
                    "Could not prepare a private folder, so the worktree was kept: {err}"
                ))
            })?;
        let private = match WorktreeIdentity::capture(&private_path) {
            WorktreeProbe::Present(private)
                if private.path() == private_path && private.same_filesystem(&self.worktree) =>
            {
                private
            }
            _ => {
                let _ = fs::remove_dir(&private_path);
                return Err(WorktreeRemovalOutcome::kept(
                    "Could not confirm a private folder on the same filesystem, so the worktree was kept",
                ));
            }
        };
        let moved = MovedWorktree {
            path: private_path.join(name),
            repo: self.repo,
            original: self.worktree,
            admin: self.admin,
            private,
        };
        let result = git_worktree(
            &moved.repo,
            "move",
            &[&source, &moved.path],
            GIT_COMMAND_LIMIT,
        )
        .await;
        if !git_has_stopped(&result) {
            return Err(moved.abandon("Git may still be moving the worktree"));
        }
        match git_failure(&result) {
            None => Ok(moved),
            Some(reason) if !entry_may_exist(&moved.path) => {
                let _ = moved.discard_private();
                Err(WorktreeRemovalOutcome::kept(format!(
                    "Git could not move the worktree aside, so it was kept: {reason}"
                )))
            }
            Some(reason) => Err(moved
                .restore(&format!(
                    "Git did not finish moving the worktree aside: {reason}"
                ))
                .await),
        }
    }
}

struct MovedWorktree {
    repo: PathBuf,
    original: Arc<WorktreeIdentity>,
    admin: Arc<WorktreeIdentity>,
    private: Arc<WorktreeIdentity>,
    path: PathBuf,
}

impl MovedWorktree {
    async fn finish(self) -> WorktreeRemovalOutcome {
        let current = match WorktreeIdentity::capture(&self.path) {
            WorktreeProbe::Present(current)
                if current.same_directory(&self.original)
                    && current.path() == self.path
                    && self.private.binding() == PathBinding::Same =>
            {
                current
            }
            _ => {
                return self
                    .restore("The moved folder is not the verified worktree")
                    .await;
            }
        };
        match verify_worktree_removal(Some(&self.repo), &current).await {
            Ok(verified) if verified.admin.same_directory(&self.admin) => {
                self.remove_with_git().await
            }
            Ok(_) => {
                self.restore("The git worktree registration changed after verification")
                    .await
            }
            Err(kept) => {
                let reason = kept
                    .message
                    .unwrap_or_else(|| "The moved worktree could not be verified".to_string());
                self.restore(&reason).await
            }
        }
    }

    async fn remove_with_git(self) -> WorktreeRemovalOutcome {
        match self.tracked_files().await {
            Ok(files) => self.remove_tracked(files).await,
            Err(reason) => self.restore(&reason).await,
        }
    }

    async fn tracked_files(&self) -> Result<Vec<TrackedFile>, String> {
        if !holds_directory(&self.path, &self.original) {
            return Err("The moved folder is not the verified worktree".to_string());
        }
        let listed = self.pinned_git(&["ls-files", "-v", "-z"]).await?;
        let mut files = Vec::new();
        for entry in listed.split(|byte| *byte == 0) {
            let Some((tag, [b' ', name @ ..])) = entry.split_first() else {
                continue;
            };
            let relative = PathBuf::from(OsStr::from_bytes(name));
            match FileStamp::read(&self.path.join(&relative)) {
                Ok(stamp) if *tag == b'H' => files.push(TrackedFile { relative, stamp }),
                Err(err) if *tag == b'S' && err.kind() == io::ErrorKind::NotFound => {}
                Ok(_) => {
                    return Err(format!(
                        "Git does not check {} for changes",
                        relative.display()
                    ));
                }
                Err(err) => {
                    return Err(format!("Could not check {}: {err}", relative.display()));
                }
            }
        }
        let status = self
            .pinned_git(&[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignored=traditional",
            ])
            .await?;
        if !status.is_empty() {
            return Err("The worktree gained changes while it was being removed".to_string());
        }
        Ok(files)
    }

    async fn remove_tracked(self, files: Vec<TrackedFile>) -> WorktreeRemovalOutcome {
        let private = self.private.path().to_path_buf();
        let task = tokio::task::spawn_blocking(move || {
            let emptied = self.empty_folder(&files);
            (self, emptied)
        });
        match task.await {
            Ok((moved, Emptied::Removed)) => moved.unregister().await,
            Ok((moved, Emptied::Returned(reason))) => moved.restore(&reason).await,
            Ok((_, Emptied::Stranded(reason))) => preserved_outcome(&reason, private),
            Err(err) => preserved_outcome(&format!("The removal stopped: {err}"), private),
        }
    }

    fn empty_folder(&self, files: &[TrackedFile]) -> Emptied {
        let held = self
            .private
            .path()
            .join(format!("tracked-{}", uuid::Uuid::new_v4()));
        if let Err(err) = DirBuilder::new().mode(0o700).create(&held) {
            return Emptied::Returned(format!("Could not prepare the removal: {err}"));
        }
        let emptied = self
            .set_aside(files, &held)
            .and_then(|()| self.remove_tracked_folders(files))
            .and_then(|()| self.remove_emptied_folder());
        if let Err(reason) = emptied {
            return match self.put_back(files, &held) {
                Ok(()) => Emptied::Returned(reason),
                Err(err) => {
                    Emptied::Stranded(format!("{reason}. Some files could not be put back: {err}"))
                }
            };
        }
        let mut all_removed = true;
        for (index, file) in files.iter().enumerate() {
            let path = held.join(index.to_string());
            all_removed &= file.is_unchanged_at(&path) && fs::remove_file(&path).is_ok();
        }
        if !all_removed {
            return Emptied::Stranded(
                "Some files changed or could not be removed at the last step".to_string(),
            );
        }
        let _ = fs::remove_dir(&held);
        Emptied::Removed
    }

    fn set_aside(&self, files: &[TrackedFile], held: &Path) -> Result<(), String> {
        for (index, file) in files.iter().enumerate() {
            fs::rename(self.path.join(&file.relative), held.join(index.to_string()))
                .map_err(|err| format!("Could not set {} aside: {err}", file.relative.display()))?;
        }
        for (index, file) in files.iter().enumerate() {
            if !file.is_unchanged_at(&held.join(index.to_string())) {
                return Err(format!(
                    "{} was replaced or changed while the worktree was being removed",
                    file.relative.display()
                ));
            }
        }
        Ok(())
    }

    fn remove_tracked_folders(&self, files: &[TrackedFile]) -> Result<(), String> {
        let folders: BTreeSet<&Path> = files
            .iter()
            .flat_map(|file| file.relative.ancestors().skip(1))
            .filter(|folder| !folder.as_os_str().is_empty())
            .collect();
        for folder in folders.into_iter().rev() {
            if let Err(err) = fs::remove_dir(self.path.join(folder))
                && err.kind() != io::ErrorKind::NotFound
            {
                return Err(format!(
                    "The folder {} could not be removed: {err}",
                    folder.display()
                ));
            }
        }
        Ok(())
    }

    fn put_back(&self, files: &[TrackedFile], held: &Path) -> io::Result<()> {
        let mut result = Ok(());
        for (index, file) in files.iter().enumerate() {
            let source = held.join(index.to_string());
            if !entry_may_exist(&source) {
                continue;
            }
            let target = self.path.join(&file.relative);
            let returned = target
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| rename_no_replace(&source, &target));
            if returned.is_err() {
                result = returned;
            }
        }
        result?;
        fs::remove_dir(held)
    }

    async fn unregister(self) -> WorktreeRemovalOutcome {
        let unregistered =
            git_worktree(&self.repo, "remove", &[&self.path], GIT_COMMAND_LIMIT).await;
        let message = if let Some(reason) = git_failure(&unregistered) {
            Some(format!(
                "The worktree was removed, but its git registration remains: {reason}"
            ))
        } else {
            self.discard_private().err().map(|err| {
                format!(
                    "The worktree was removed, but its private folder remains at {}: {err}",
                    self.private.path().display()
                )
            })
        };
        WorktreeRemovalOutcome::new("removed", message)
    }

    async fn pinned_git(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut cmd = git_command(&self.path);
        cmd.env("GIT_DIR", self.admin.path())
            .env("GIT_WORK_TREE", &self.path)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "core.checkStat=default"])
            .args(["-c", "core.trustctime=true"])
            .args(args);
        let result = run_git(cmd, GIT_COMMAND_LIMIT).await;
        match (git_failure(&result), result) {
            (None, Ok(output)) => Ok(output.stdout),
            (reason, _) => Err(format!(
                "Git could not check the moved worktree: {}",
                reason.unwrap_or_default()
            )),
        }
    }

    fn remove_emptied_folder(&self) -> Result<(), String> {
        if !holds_directory(&self.path, &self.original) {
            return Err("The worktree was replaced while it was being removed".to_string());
        }
        let only_git_entry = fs::read_dir(&self.path)
            .and_then(|mut entries| {
                entries.try_fold(true, |only, entry| Ok(only && entry?.file_name() == ".git"))
            })
            .map_err(|err| format!("The emptied worktree could not be read: {err}"))?;
        if !only_git_entry {
            return Err("The worktree still holds files that git does not track".to_string());
        }
        let git_entry = self.path.join(".git");
        let held = self
            .admin
            .path()
            .join(format!("af-retired-gitfile-{}", uuid::Uuid::new_v4()));
        fs::rename(&git_entry, &held)
            .map_err(|err| format!("The worktree link could not be set aside: {err}"))?;
        let reason = if !self.is_own_gitfile(&held) {
            "The worktree link was replaced while it was being removed".to_string()
        } else if let Err(err) = fs::remove_dir(&self.path) {
            format!("The emptied worktree could not be removed: {err}")
        } else {
            return Ok(());
        };
        match fs::hard_link(&held, &git_entry) {
            Ok(()) => {
                let _ = fs::remove_file(&held);
                Err(reason)
            }
            Err(err) => Err(format!(
                "{reason}. Its link is preserved at {}: {err}",
                held.display()
            )),
        }
    }

    fn is_own_gitfile(&self, gitfile: &Path) -> bool {
        gitfile_target(gitfile, &self.path).is_some_and(|target| target == self.admin.path())
    }

    fn abandon(&self, reason: &str) -> WorktreeRemovalOutcome {
        let location = if entry_may_exist(&self.path) {
            self.path.clone()
        } else {
            self.original.path().to_path_buf()
        };
        preserved_outcome(reason, location)
    }

    async fn restore(self, reason: &str) -> WorktreeRemovalOutcome {
        if !entry_may_exist(&self.path) {
            let _ = self.discard_private();
            return WorktreeRemovalOutcome::failed(format!(
                "{reason}. The folder is no longer at {}",
                self.path.display()
            ));
        }
        let target = self.original.path();
        let may_return = registered_admin(&self.path)
            .is_some_and(|admin| !entry_may_exist(&admin.join("locked")));
        if may_return
            && let WorktreeProbe::Present(held) = WorktreeIdentity::capture(&self.path)
            && held.path() == self.path
            && rename_no_replace(&self.path, target).is_ok()
        {
            if !holds_directory(target, &held) {
                return preserved_outcome(reason, target.to_path_buf());
            }
            let repaired = git_worktree(&self.repo, "repair", &[target], GIT_COMMAND_LIMIT).await;
            let _ = self.discard_private();
            let mut message = format!("{reason}. The worktree was moved back to its original path");
            if registered_admin(target).is_none() {
                message.push_str(&format!(
                    ", but its git registration needs `git worktree repair`: {}",
                    git_failure(&repaired).unwrap_or_default()
                ));
            }
            return WorktreeRemovalOutcome::kept(message);
        }
        self.abandon(reason)
    }

    fn discard_private(&self) -> io::Result<()> {
        fs::remove_dir(self.private.path())
    }
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    device: u64,
    inode: u64,
    mode: u32,
    size: u64,
    modified: (i64, i64),
}

impl FileStamp {
    fn read(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            return Err(io::Error::other("a folder took the place of a file"));
        }
        Ok(Self {
            device: meta.dev(),
            inode: meta.ino(),
            mode: meta.mode(),
            size: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
        })
    }
}

struct TrackedFile {
    relative: PathBuf,
    stamp: FileStamp,
}

impl TrackedFile {
    fn is_unchanged_at(&self, path: &Path) -> bool {
        FileStamp::read(path).is_ok_and(|stamp| stamp == self.stamp)
    }
}

enum Emptied {
    Removed,
    Returned(String),
    Stranded(String),
}

fn preserved_outcome(reason: &str, location: PathBuf) -> WorktreeRemovalOutcome {
    let message = format!(
        "{reason}. The worktree could not be moved back and is preserved at {}",
        location.display()
    );
    eprintln!("worktree cleanup: {message}");
    let mut outcome = WorktreeRemovalOutcome::failed(message);
    outcome.preserved_at = Some(location);
    outcome
}

fn gitfile_target(gitfile: &Path, worktree: &Path) -> Option<PathBuf> {
    if !fs::symlink_metadata(gitfile).ok()?.is_file() {
        return None;
    }
    let raw = fs::read_to_string(gitfile).ok()?;
    let target = raw.trim().strip_prefix("gitdir:")?;
    fs::canonicalize(worktree.join(target.trim())).ok()
}

fn registered_admin(worktree: &Path) -> Option<PathBuf> {
    let git_entry = worktree.join(".git");
    gitfile_target(&git_entry, worktree).filter(|admin| admin_points_to_worktree(admin, &git_entry))
}

fn holds_directory(path: &Path, expected: &WorktreeIdentity) -> bool {
    matches!(
        WorktreeIdentity::capture(path),
        WorktreeProbe::Present(found) if found.path() == path && found.same_directory(expected)
    )
}

fn git_command(dir: &Path) -> Command {
    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "status.showUntrackedFiles=all"])
        .arg("-C")
        .arg(dir);
    cmd
}

async fn run_git(mut cmd: Command, limit: Duration) -> io::Result<Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let (Some(mut stdout_pipe), Some(mut stderr_pipe)) = (child.stdout.take(), child.stderr.take())
    else {
        return Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            "git output is unavailable and git may still be running",
        ));
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let finished = tokio::time::timeout(limit, async {
        tokio::try_join!(
            stdout_pipe.read_to_end(&mut stdout),
            stderr_pipe.read_to_end(&mut stderr),
            child.wait(),
        )
    })
    .await;
    let failure = match finished {
        Ok(Ok((_, _, status))) => {
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        Ok(Err(err)) => io::Error::other(format!("git output could not be read: {err}")),
        Err(_) => io::Error::new(
            io::ErrorKind::TimedOut,
            format!("git did not finish within {} seconds", limit.as_secs()),
        ),
    };
    let stopped = tokio::time::timeout(GIT_KILL_LIMIT, async {
        if child.try_wait()?.is_none() {
            child.kill().await?;
        }
        tokio::io::copy(&mut stdout_pipe, &mut tokio::io::sink()).await?;
        tokio::io::copy(&mut stderr_pipe, &mut tokio::io::sink()).await
    })
    .await;
    match stopped {
        Ok(Ok(_)) => Err(failure),
        _ => Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            format!("{failure}; git may still be running"),
        )),
    }
}

fn git_has_stopped(result: &io::Result<Output>) -> bool {
    !matches!(result, Err(err) if err.kind() == io::ErrorKind::ResourceBusy)
}

async fn git_worktree(
    repo: &Path,
    action: &str,
    paths: &[&Path],
    limit: Duration,
) -> io::Result<Output> {
    let mut cmd = git_command(repo);
    cmd.args(["worktree", action, "--"]).args(paths);
    run_git(cmd, limit).await
}

fn git_failure(result: &io::Result<Output>) -> Option<String> {
    match result {
        Ok(output) if output.status.success() => None,
        Ok(output) => Some(String::from_utf8_lossy(&output.stderr).trim().to_string()),
        Err(err) => Some(err.to_string()),
    }
}

async fn git_stdout(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = git_command(dir);
    cmd.args(args);
    let out = run_git(cmd, GIT_COMMAND_LIMIT).await.ok()?;
    out.status.success().then_some(out.stdout)
}

async fn resolve_git_path(dir: &Path, flag: &str) -> Option<PathBuf> {
    let stdout = git_stdout(dir, &["rev-parse", flag]).await?;
    let raw = String::from_utf8_lossy(&stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    fs::canonicalize(dir.join(raw)).ok()
}

fn admin_points_to_worktree(admin: &Path, git_entry: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(admin.join("gitdir")) else {
        return false;
    };
    match (
        fs::canonicalize(admin.join(raw.trim())),
        fs::canonicalize(git_entry),
    ) {
        (Ok(registered), Ok(actual)) => registered == actual,
        _ => false,
    }
}

fn contains_other_worktree(
    repo_common: &Path,
    own_admin: &Path,
    worktree: &Path,
) -> io::Result<bool> {
    if repo_common.starts_with(worktree) {
        return Ok(true);
    }
    for entry in fs::read_dir(repo_common.join("worktrees"))? {
        let admin = entry?.path();
        if admin == own_admin {
            continue;
        }
        let raw = match fs::read_to_string(admin.join("gitdir")) {
            Ok(raw) => raw,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err),
        };
        if fs::canonicalize(admin.join(raw.trim())).is_ok_and(|path| path.starts_with(worktree)) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn entry_may_exist(path: &Path) -> bool {
    !matches!(
        fs::symlink_metadata(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound
    )
}

pub async fn verify_worktree_removal(
    approved_repo_root: Option<&Path>,
    worktree: &Arc<WorktreeIdentity>,
) -> Result<VerifiedWorktreeRemoval, WorktreeRemovalOutcome> {
    let Some(repo_root) = approved_repo_root.filter(|p| p.is_dir()) else {
        return Err(WorktreeRemovalOutcome::skipped(
            "Skipped teardown for worktree without an approved project repository",
        ));
    };
    let Ok(canon_repo) = fs::canonicalize(repo_root) else {
        return Err(WorktreeRemovalOutcome::skipped(
            "Skipped teardown because repository or worktree path could not be resolved",
        ));
    };
    let canon_wt = worktree.path();
    if canon_wt == canon_repo {
        return Err(WorktreeRemovalOutcome::skipped(
            "Skipped teardown because worktree path points to the main repository root",
        ));
    }
    let git_entry = canon_wt.join(".git");
    let is_linked_gitfile = fs::symlink_metadata(&git_entry)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false);
    if !is_linked_gitfile {
        return Err(WorktreeRemovalOutcome::skipped(
            "Skipped teardown because target is not a linked git worktree",
        ));
    }
    let (Some(repo_common), Some(wt_common), Some(wt_toplevel), Some(admin_path)) = (
        resolve_git_path(&canon_repo, "--git-common-dir").await,
        resolve_git_path(canon_wt, "--git-common-dir").await,
        resolve_git_path(canon_wt, "--show-toplevel").await,
        resolve_git_path(canon_wt, "--git-dir").await,
    ) else {
        return Err(WorktreeRemovalOutcome::skipped(
            "Skipped teardown because git common directory could not be verified",
        ));
    };
    if repo_common != wt_common
        || wt_toplevel != canon_wt
        || admin_path.parent() != Some(repo_common.join("worktrees").as_path())
    {
        return Err(WorktreeRemovalOutcome::skipped(
            "Skipped teardown because worktree belongs to an unapproved external repository",
        ));
    }
    let WorktreeProbe::Present(admin) = WorktreeIdentity::capture(&admin_path) else {
        return Err(WorktreeRemovalOutcome::kept(
            "Could not confirm the git worktree registration, so the worktree was kept",
        ));
    };
    if !admin_points_to_worktree(admin.path(), &git_entry) {
        return Err(WorktreeRemovalOutcome::kept(
            "The git registration points to another worktree, so the worktree was kept",
        ));
    }
    if entry_may_exist(&admin.path().join("locked")) {
        return Err(WorktreeRemovalOutcome::kept(
            "The git worktree is locked, so it was kept",
        ));
    }
    if contains_other_worktree(&repo_common, admin.path(), canon_wt).unwrap_or(true) {
        return Err(WorktreeRemovalOutcome::kept(
            "The worktree contains another worktree or that could not be ruled out, so it was kept",
        ));
    }
    let has_submodules = entry_may_exist(&admin.path().join("modules"))
        || git_stdout(canon_wt, &["ls-files", "--stage"])
            .await
            .is_none_or(|stdout| {
                stdout
                    .split(|byte| *byte == b'\n')
                    .any(|line| line.starts_with(b"160000 "))
            });
    if has_submodules {
        return Err(WorktreeRemovalOutcome::kept(
            "The worktree contains submodules or its index could not be read, so it was kept",
        ));
    }
    match git_stdout(
        canon_wt,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored=traditional",
        ],
    )
    .await
    {
        Some(stdout) if stdout.is_empty() => {}
        Some(stdout)
            if stdout
                .split(|byte| *byte == b'\n')
                .all(|line| line.is_empty() || line.starts_with(b"!! ")) =>
        {
            return Err(WorktreeRemovalOutcome::kept(
                "The worktree holds files that git ignores, so it was kept",
            ));
        }
        Some(_) => {
            return Err(WorktreeRemovalOutcome::kept(
                "The worktree has uncommitted or untracked changes, so it was kept",
            ));
        }
        None => {
            return Err(WorktreeRemovalOutcome::kept(
                "Could not confirm clean git status before removal, so the worktree was kept",
            ));
        }
    }
    if worktree.binding() != PathBinding::Same || admin.binding() != PathBinding::Same {
        return Err(WorktreeRemovalOutcome::kept(
            "The worktree was replaced during verification, so it was kept",
        ));
    }
    Ok(VerifiedWorktreeRemoval {
        repo: canon_repo,
        worktree: Arc::clone(worktree),
        admin,
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct Fixture {
        root: PathBuf,
        repo: PathBuf,
        worktree: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("af-wt-retire-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).expect("temp root");
            let root = fs::canonicalize(root).expect("canonical root");
            let repo = root.join("repo");
            fs::create_dir(&repo).expect("repo dir");
            let fixture = Self {
                worktree: root.join("wt"),
                repo,
                root,
            };
            fixture.git(&["init"]);
            fs::write(fixture.repo.join("README.md"), "initial\n").expect("readme");
            fs::write(fixture.repo.join(".gitignore"), "target/\n").expect("gitignore");
            fs::create_dir_all(fixture.repo.join("src/deep")).expect("source dirs");
            fs::write(fixture.repo.join("src/deep/lib.txt"), "tracked\n").expect("source");
            fixture.git(&["add", "."]);
            fixture.git(&["commit", "-m", "init"]);
            fixture.add_worktree();
            fixture
        }

        fn git(&self, args: &[&str]) {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&self.repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("spawn git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
        }

        fn add_worktree(&self) {
            let path = self.worktree.to_str().expect("utf8 path");
            self.git(&["worktree", "add", "--force", "--detach", path, "HEAD"]);
        }

        fn identity(&self) -> Arc<WorktreeIdentity> {
            match WorktreeIdentity::capture(&self.worktree) {
                WorktreeProbe::Present(identity) => identity,
                other => panic!("worktree must exist: {other:?}"),
            }
        }

        fn session_cleanup(&self) -> (SessionWorktreeCleanup, Arc<DeskDb>, String) {
            let migrations = af_desk_db::test_support::migrations_dir();
            let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
            let worktree_path = self.worktree.display().to_string();
            let (session, _) = db
                .create_session(
                    &json!({
                        "provider": "claude",
                        "cwd": worktree_path,
                        "worktreePath": worktree_path
                    }),
                    af_desk_db::UsageInitiatorKind::Unknown,
                )
                .expect("create session");
            let cleanup = self.cleanup_for(&db, &session.id);
            (cleanup, db, session.id)
        }

        fn cleanup_for(&self, db: &Arc<DeskDb>, session_id: &str) -> SessionWorktreeCleanup {
            SessionWorktreeCleanup {
                db: Arc::clone(db),
                session_id: session_id.to_string(),
                realtime: None,
                worktree_path: self.worktree.display().to_string(),
                stale_cutoff: None,
                retirement: WorktreeRetirement {
                    approved_repo_root: Some(self.repo.clone()),
                    probe: WorktreeIdentity::capture(&self.worktree),
                    lsp_manager: None,
                },
            }
        }

        async fn verified(&self) -> VerifiedWorktreeRemoval {
            match verify_worktree_removal(Some(&self.repo), &self.identity()).await {
                Ok(verified) => verified,
                Err(outcome) => panic!("clean worktree must verify: {outcome:?}"),
            }
        }

        async fn moved(&self) -> MovedWorktree {
            match self.verified().await.move_into_private().await {
                Ok(moved) => moved,
                Err(outcome) => panic!("clean worktree must move: {outcome:?}"),
            }
        }

        fn private_folders(&self) -> usize {
            fs::read_dir(&self.root)
                .expect("root entries")
                .filter(|entry| {
                    entry
                        .as_ref()
                        .expect("root entry")
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".af-worktree-retire-")
                })
                .count()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn worktree_retirement_preserves_ignored_files_and_nested_repositories() {
        for nested_repo in [false, true] {
            let fixture = Fixture::new();
            let ignored = fixture.worktree.join("target/private");
            fs::create_dir_all(&ignored).expect("ignored dir");
            if nested_repo {
                fixture.git(&["init", ignored.to_str().expect("utf8 path")]);
            }
            fs::write(ignored.join("credentials"), "keep\n").expect("ignored file");

            let outcome = fixture
                .session_cleanup()
                .0
                .begin(None)
                .await
                .expect("cleanup task")
                .outcome;

            assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
            assert!(ignored.join("credentials").exists());
            assert!(fixture.worktree.join("README.md").exists());
            assert_eq!(fixture.private_folders(), 0);
        }
    }

    #[tokio::test]
    async fn worktree_retirement_returns_ignored_and_nested_content_added_after_the_move() {
        let fixture = Fixture::new();
        let nested = fixture.worktree.join("target/nested");
        let path = nested.to_str().expect("utf8 path");
        let verified = fixture.verified().await;
        fixture.git(&["worktree", "add", "--detach", path, "HEAD"]);
        let Ok(moved) = verified.move_into_private().await else {
            panic!("git moves a worktree that holds ignored content");
        };

        let outcome = moved.remove_with_git().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(nested.join("README.md").exists());
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_never_empties_a_clean_worktree_swapped_into_private() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        let original = fixture.root.join("taken");
        fs::rename(&path, &original).expect("take original");
        let other = fixture.root.join("other");
        fixture.git(&[
            "worktree",
            "add",
            "--detach",
            other.to_str().expect("utf8 path"),
            "HEAD",
        ]);
        fs::rename(&other, &path).expect("swap in another worktree");

        let outcome = moved.remove_with_git().await;

        assert!(!outcome.is_removed(), "{outcome:?}");
        let survivors = [&path, &fixture.worktree, &original]
            .into_iter()
            .filter(|dir| dir.join("README.md").exists())
            .count();
        assert_eq!(survivors, 2);
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_a_worktree_replaced_before_the_archive() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        db.set_session_archived(&session_id, true).expect("archive");
        fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move original");
        fixture.add_worktree();

        let result = fixture
            .cleanup_for(&db, &session_id)
            .begin(None)
            .await
            .expect("cleanup task");

        assert_eq!(result.outcome.status, "kept_changes");
        assert!(fixture.worktree.join("README.md").exists());
        assert!(
            result
                .session
                .is_some_and(|session| session.worktree_removed_at.is_some())
        );
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_a_worktree_that_gained_a_live_session() {
        let fixture = Fixture::new();
        let (cleanup, db, session_id) = fixture.session_cleanup();
        let path = fixture.worktree.display().to_string();
        db.create_session(
            &json!({ "provider": "claude", "cwd": path }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("late co-owner");

        let result = cleanup.begin(None).await.expect("cleanup task");

        assert_eq!(result.outcome.status, "kept_changes");
        assert!(fixture.worktree.join("README.md").exists());
        let session = db.get_session(&session_id).expect("session");
        assert!(session.worktree_removed_at.is_none());
    }

    #[tokio::test]
    async fn worktree_retirement_publishes_the_recorded_absence() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move original");
        let realtime = Arc::new(Batch4State::default());
        let mut events = realtime.subscribe();
        let mut cleanup = fixture.cleanup_for(&db, &session_id);
        cleanup.realtime = Some(realtime);

        let result = cleanup.begin(None).await.expect("cleanup task");

        assert_eq!(result.outcome.status, "none");
        assert!(result.session.is_some());
        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            seen.push(event.event_type.clone());
        }
        assert!(
            seen.iter().any(|kind| kind == "session.updated"),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn worktree_retirement_reports_git_children_that_outlive_the_limit() {
        let mut cmd = crate::git_env::command_tokio_without_git_env("sh");
        cmd.args(["-c", "sleep 8 & wait"]);

        let result = run_git(cmd, Duration::from_millis(200)).await;

        assert!(result.is_err());
        assert!(!git_has_stopped(&result));
    }

    #[tokio::test]
    async fn worktree_retirement_removes_clean_worktree_and_registration() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        let admin = verified.admin.path().to_path_buf();

        let outcome = verified.remove().await;

        assert!(outcome.is_removed(), "{outcome:?}");
        assert_eq!(outcome.message, None);
        assert!(!fixture.worktree.exists());
        assert!(!admin.exists());
        assert!(fixture.repo.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_moves_into_an_owner_only_sibling_folder() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;

        let mode = fs::metadata(moved.private.path())
            .expect("private folder")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        assert_eq!(moved.private.path().parent(), Some(fixture.root.as_path()));
        assert!(!fixture.worktree.exists());
        assert!(holds_directory(&moved.path, &moved.original));
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_same_path_same_head_replacement_after_verification() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        let moved = fixture.root.join("moved");
        fs::rename(&fixture.worktree, &moved).expect("move original");
        fixture.add_worktree();

        let outcome = verified.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(moved.join("README.md").exists());
        assert!(fixture.worktree.join("README.md").exists());
        fixture.verified().await;
    }

    #[tokio::test]
    async fn worktree_retirement_returns_a_replacement_moved_inside_the_last_check_gap() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        let original = fixture.root.join("moved");
        fs::rename(&fixture.worktree, &original).expect("move original");
        fixture.add_worktree();
        let replacement = fixture.identity();
        let Ok(moved) = verified.move_into_private().await else {
            panic!("git moves the registered replacement");
        };

        let outcome = moved.finish().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert_eq!(replacement.binding(), PathBinding::Same);
        assert!(original.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
        fixture.verified().await;
    }

    #[tokio::test]
    async fn worktree_retirement_never_deletes_a_folder_swapped_in_after_the_move() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        let original = fixture.root.join("taken");
        fs::rename(&path, &original).expect("take original");
        fs::create_dir(&path).expect("swapped folder");
        fs::write(path.join("notes.txt"), "other\n").expect("swapped file");

        let outcome = moved.finish().await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(path.join("notes.txt").exists());
        assert!(original.join("README.md").exists());
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_files_written_after_verification() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        fs::write(fixture.worktree.join("draft.txt"), "late\n").expect("late file");

        let outcome = verified.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("draft.txt").exists());
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_git_refuses_late_untracked_file_after_the_last_check() {
        let fixture = Fixture::new();
        fixture.git(&["config", "status.showUntrackedFiles", "no"]);
        let moved = fixture.moved().await;
        let original = Arc::clone(&moved.original);
        fs::write(moved.path.join("draft.txt"), "late\n").expect("late file");

        let outcome = moved.remove_with_git().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert_eq!(original.binding(), PathBinding::Same);
        assert_eq!(
            fs::read_to_string(fixture.worktree.join("draft.txt")).expect("late file"),
            "late\n"
        );
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_returns_a_subdirectory_swapped_after_the_last_check() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let files = moved.tracked_files().await.expect("clean files");
        assert_eq!(files.len(), 3);
        let src = moved.path.join("src");
        fs::rename(&src, fixture.root.join("old-src")).expect("take subdirectory");
        fs::create_dir_all(src.join("deep")).expect("new subdirectory");
        fs::write(src.join("deep/lib.txt"), "newcome\n").expect("same name and size");

        let outcome = moved.remove_tracked(files).await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert_eq!(
            fs::read_to_string(fixture.worktree.join("src/deep/lib.txt")).expect("new content"),
            "newcome\n"
        );
        assert!(fixture.root.join("old-src/deep/lib.txt").exists());
        assert!(fixture.worktree.join("README.md").exists());
        assert!(registered_admin(&fixture.worktree).is_some());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_files_hidden_from_git_status() {
        let fixture = Fixture::new();
        let path = fixture.worktree.to_str().expect("utf8 path");
        fixture.git(&[
            "-C",
            path,
            "update-index",
            "--assume-unchanged",
            "README.md",
        ]);
        fs::write(fixture.worktree.join("README.md"), "hidden edit\n").expect("hidden edit");

        let outcome = fixture.verified().await.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert_eq!(
            fs::read_to_string(fixture.worktree.join("README.md")).expect("hidden edit"),
            "hidden edit\n"
        );
    }

    #[tokio::test]
    async fn worktree_retirement_restore_never_replaces_a_new_empty_folder() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        fs::create_dir(&fixture.worktree).expect("newcomer");
        let newcomer = fixture.identity();

        let outcome = moved.restore("stopped").await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(path.join("README.md").exists());
        assert_eq!(newcomer.binding(), PathBinding::Same);
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_sessions_without_a_complete_creation_identity() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        let key = format!("session_worktree_identity:{session_id}");
        let path = fixture.worktree.display().to_string();
        for value in [
            Some(json!({ "path": path }).to_string()),
            Some(json!({ "path": "/elsewhere", "id": "1:1" }).to_string()),
            Some("not json".to_string()),
            None,
        ] {
            db.with_conn(|conn| {
                match &value {
                    Some(value) => conn.execute(
                        "UPDATE desk_flags SET value = ?2 WHERE key = ?1",
                        [&key, value],
                    )?,
                    None => conn.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?,
                };
                Ok(())
            })
            .expect("legacy identity");

            let result = fixture
                .cleanup_for(&db, &session_id)
                .begin(None)
                .await
                .expect("cleanup task");

            assert_eq!(result.outcome.status, "kept_changes", "{value:?}");
            assert!(result.session.is_none());
            assert!(fixture.worktree.join("README.md").exists());
            let session = db.get_session(&session_id).expect("session");
            assert!(session.worktree_removed_at.is_none());
        }
    }

    #[tokio::test]
    async fn worktree_retirement_scheduler_waits_for_live_terminals() {
        use crate::pty_registry::{ManagedPtyEntry, PtySessionSharedState, ScrollbackBuffer};

        let fixture = Fixture::new();
        let (_, db, _) = fixture.session_cleanup();
        let data_dir = fixture.root.join("data");
        fs::create_dir(&data_dir).expect("data dir");
        db.patch_settings_json(
            &data_dir,
            &json!({ "worktrees": { "cleanup": true, "afterDays": 3 } }),
        )
        .expect("enable cleanup");
        let (project, _) = db
            .create_project(&json!({
                "name": "terminals",
                "path": fixture.repo.display().to_string()
            }))
            .expect("project");
        let session_id = db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET project_id = ?1, updated_at = '2020-01-01T00:00:00Z'",
                    [&project.id],
                )?;
                Ok(conn.query_row("SELECT id FROM sessions", [], |row| row.get::<_, String>(0))?)
            })
            .expect("stale session");
        let realtime = Arc::new(Batch4State::default());
        let state = Arc::new(Mutex::new(PtySessionSharedState {
            scrollback: ScrollbackBuffer::new(16),
            cols: 80,
            rows: 24,
            active_client: None,
            detached_at: None,
            exited: false,
            exit_code: None,
            exited_at: None,
        }));
        let entry = ManagedPtyEntry {
            pid: 0,
            session_id: Some(session_id),
            cmd_tx: tokio::sync::mpsc::channel(1).0,
            state: Arc::clone(&state),
            detach_notify: Arc::new(tokio::sync::Notify::new()),
            task: tokio::spawn(std::future::pending()),
        };
        assert!(
            realtime
                .pty_sessions
                .insert_entry("pty-test".to_string(), entry)
                .is_ok()
        );
        let tick = || {
            crate::schedule::run_worktree_cleanup_tick(
                &db,
                &data_dir,
                af_desk_db::write::now_millis(),
                None,
                Some(Arc::clone(&realtime)),
            )
        };

        assert_eq!(tick().await, 0);
        assert!(fixture.worktree.join("README.md").exists());

        state.lock().expect("terminal state").exited = true;
        assert_eq!(tick().await, 1);
        assert!(!fixture.worktree.exists());
    }

    #[tokio::test]
    async fn worktree_retirement_reports_preserved_location_when_original_path_is_taken() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        fs::write(path.join("draft.txt"), "late\n").expect("late file");
        fs::create_dir(&fixture.worktree).expect("newcomer");
        fs::write(fixture.worktree.join("new.txt"), "new\n").expect("newcomer file");

        let outcome = moved.finish().await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(
            outcome
                .message
                .is_some_and(|message| message.contains(&path.display().to_string()))
        );
        assert!(path.join("draft.txt").exists());
        let newcomer: Vec<_> = fs::read_dir(&fixture.worktree)
            .expect("newcomer entries")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(newcomer, ["new.txt"]);
    }

    #[tokio::test]
    async fn worktree_retirement_preserves_a_worktree_locked_after_the_move() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        fixture.git(&["worktree", "lock", path.to_str().expect("utf8 path")]);

        let outcome = moved.finish().await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(path.join("README.md").exists());
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_a_worktree_holding_another_ignored_worktree() {
        let fixture = Fixture::new();
        let nested = fixture.worktree.join("target/nested");
        let path = nested.to_str().expect("utf8 path");
        fixture.git(&["worktree", "add", "--detach", path, "HEAD"]);

        let outcome = fixture
            .session_cleanup()
            .0
            .begin(None)
            .await
            .expect("cleanup task")
            .outcome;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(nested.join("README.md").exists());
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_locked_and_inaccessible_worktrees() {
        let fixture = Fixture::new();
        let path = fixture.worktree.to_str().expect("utf8 path");
        fixture.git(&["worktree", "lock", path]);
        let locked = WorktreeRetirement {
            approved_repo_root: Some(fixture.repo.clone()),
            probe: WorktreeIdentity::capture(&fixture.worktree),
            lsp_manager: None,
        }
        .run()
        .await;
        assert_eq!(locked.status, "kept_changes", "{locked:?}");
        assert!(fixture.worktree.join("README.md").exists());

        for (probe, expected) in [
            (WorktreeProbe::Missing, "none"),
            (
                WorktreeProbe::Inaccessible("permission denied".to_string()),
                "kept_changes",
            ),
        ] {
            let outcome = WorktreeRetirement {
                approved_repo_root: Some(fixture.repo.clone()),
                probe,
                lsp_manager: None,
            }
            .run()
            .await;
            assert_eq!(outcome.status, expected);
        }
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_worktrees_with_submodules() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        fs::create_dir(verified.admin.path().join("modules")).expect("modules");

        let outcome = verified.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(outcome.preserved_at.is_none());
        assert!(fixture.worktree.join("README.md").exists());
    }

    #[tokio::test]
    async fn worktree_retirement_stops_git_at_the_time_limit() {
        let mut cmd = crate::git_env::command_tokio_without_git_env("sleep");
        cmd.arg("30");

        let err = run_git(cmd, Duration::from_millis(50))
            .await
            .expect_err("the limit must end the command");

        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn worktree_retirement_finishes_after_the_requester_is_cancelled() {
        let fixture = Fixture::new();
        let (cleanup, db, session_id) = fixture.session_cleanup();
        let requester = tokio::spawn(async move { cleanup.begin(None).await });
        tokio::task::yield_now().await;
        requester.abort();
        assert!(requester.await.is_err_and(|err| err.is_cancelled()));

        tokio::time::timeout(Duration::from_secs(20), async {
            while db
                .get_session(&session_id)
                .expect("session")
                .worktree_removed_at
                .is_none()
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("cleanup must finish without its requester");
        assert!(!fixture.worktree.exists());
    }

    #[tokio::test]
    async fn worktree_retirement_duplicate_request_leaves_the_running_cleanup_alone() {
        let fixture = Fixture::new();
        let (duplicate, db, session_id) = fixture.session_cleanup();
        let running = CleanupClaim::acquire(&fixture.identity()).expect("first claim");

        let result = duplicate.begin(None).await.expect("duplicate task");

        assert_eq!(result.outcome.status, "kept_changes");
        assert!(result.session.is_none());
        assert!(fixture.worktree.join("README.md").exists());
        drop(running);
        let result = fixture
            .cleanup_for(&db, &session_id)
            .begin(None)
            .await
            .expect("cleanup task");
        assert!(result.outcome.is_removed(), "{:?}", result.outcome);
        assert!(result.session.is_some());
    }

    #[tokio::test]
    async fn worktree_retirement_does_not_record_preserved_content_as_removed() {
        let fixture = Fixture::new();
        let (cleanup, db, session_id) = fixture.session_cleanup();
        let moved = fixture.moved().await;
        let original = Arc::clone(&moved.original);
        let mut outcome = WorktreeRemovalOutcome::failed("preserved");
        outcome.preserved_at = Some(moved.path.clone());

        let session = record_cleanup(
            &db,
            session_id.clone(),
            cleanup.worktree_path,
            Vec::new(),
            original,
            &outcome,
        )
        .await;

        assert!(session.is_none());
        let stored = db.get_session(&session_id).expect("session");
        assert!(stored.worktree_removed_at.is_none());
    }

    #[tokio::test]
    async fn worktree_retirement_releases_the_session_from_a_replaced_path() {
        let fixture = Fixture::new();
        let (cleanup, db, session_id) = fixture.session_cleanup();
        fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move original");
        fixture.add_worktree();
        let (newcomer, _) = db
            .create_session(
                &json!({
                    "provider": "claude",
                    "cwd": fixture.worktree.display().to_string(),
                    "worktreePath": fixture.worktree.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("replacement session");

        let result = cleanup.begin(None).await.expect("cleanup task");

        assert!(!result.outcome.is_removed(), "{:?}", result.outcome);
        assert!(fixture.worktree.join("README.md").exists());
        let removed_at = |id: &str| db.get_session(id).expect("session").worktree_removed_at;
        assert!(removed_at(&session_id).is_some());
        assert!(removed_at(&newcomer.id).is_none());
    }
}
