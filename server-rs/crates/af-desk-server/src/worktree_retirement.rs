use std::collections::HashSet;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use af_desk_db::{DeskDb, SessionRecord};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::OwnedMutexGuard;
use tokio::task::JoinHandle;

use crate::lsp_manager::LspManager;
use crate::routes_batch1::run_db;
use crate::worktree_identity::{DirectoryId, PathBinding, WorktreeIdentity, WorktreeProbe};

const GIT_COMMAND_LIMIT: Duration = Duration::from_secs(60);
const GIT_REMOVE_LIMIT: Duration = Duration::from_secs(600);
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
    pub session_id: String,
    pub worktree_path: String,
    pub peer_ids: Vec<String>,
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
            self.run().await
        })
    }

    async fn run(self) -> SessionWorktreeCleanupResult {
        let WorktreeProbe::Present(original) = &self.retirement.probe else {
            return SessionWorktreeCleanupResult {
                outcome: self.retirement.run().await,
                session: None,
            };
        };
        let original = Arc::clone(original);
        let Some(_claim) = CleanupClaim::acquire(&original) else {
            return SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::kept(
                    "Another cleanup of this worktree is already running",
                ),
                session: None,
            };
        };
        let outcome = self.retirement.run().await;
        let session = record_cleanup(
            &self.db,
            self.session_id,
            self.worktree_path,
            self.peer_ids,
            original,
            &outcome,
        )
        .await;
        SessionWorktreeCleanupResult { outcome, session }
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
        for peer_id in &peer_ids {
            db.mark_session_worktree_removed(peer_id)?;
        }
        db.mark_session_worktree_removed(&session_id)
    })
    .await
    .ok()
}

impl WorktreeRetirement {
    pub async fn run(self) -> WorktreeRemovalOutcome {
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
        let approved = self.approved_repo_root.as_deref();
        let lsp_manager = self
            .lsp_manager
            .filter(|_| !is_repository_root(approved, &identity));
        if let Some(manager) = &lsp_manager {
            let _ = manager.begin_retire_worktree(Arc::clone(&identity)).await;
        }
        let outcome = match verify_worktree_removal(approved, &identity).await {
            Ok(verified) => verified.remove().await,
            Err(kept) => kept,
        };
        if outcome.is_removed()
            && let Some(manager) = &lsp_manager
        {
            let _ = manager.begin_retire_worktree(identity).await;
        }
        outcome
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
        let result = git_worktree(&self.repo, "remove", &[&self.path], GIT_REMOVE_LIMIT).await;
        let interrupted = result.is_err();
        let reason = match git_failure(&result) {
            None if !entry_may_exist(&self.path) => {
                let message = self.discard_private().err().map(|err| {
                    format!(
                        "The worktree was removed, but its private folder remains at {}: {err}",
                        self.private.path().display()
                    )
                });
                return WorktreeRemovalOutcome::new("removed", message);
            }
            None => "Git finished, but the worktree folder still exists".to_string(),
            Some(reason) => format!("Git did not remove the worktree: {reason}"),
        };
        let mut outcome = self.restore(&reason).await;
        if interrupted {
            outcome.status = "failed";
        }
        outcome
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
        let mut location = self.path.clone();
        if let WorktreeProbe::Present(held) = WorktreeIdentity::capture(&self.path)
            && !entry_may_exist(target)
        {
            let _ =
                git_worktree(&self.repo, "move", &[&self.path, target], GIT_COMMAND_LIMIT).await;
            if holds_directory(target, &held) {
                let _ = self.discard_private();
                return WorktreeRemovalOutcome::kept(format!(
                    "{reason}. The worktree was moved back to its original path"
                ));
            }
            if let Some(name) = self.path.file_name() {
                let nested = target.join(name);
                if holds_directory(&nested, &held) {
                    location = nested;
                }
            }
        }
        let message = format!(
            "{reason}. The worktree could not be moved back and is preserved at {}",
            location.display()
        );
        eprintln!("worktree cleanup: {message}");
        let mut outcome = WorktreeRemovalOutcome::failed(message);
        outcome.preserved_at = Some(location);
        outcome
    }

    fn discard_private(&self) -> io::Result<()> {
        fs::remove_dir(self.private.path())
    }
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
        .spawn()?;
    let (Some(mut stdout_pipe), Some(mut stderr_pipe)) = (child.stdout.take(), child.stderr.take())
    else {
        return Err(io::Error::other("git output is unavailable"));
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
    match finished {
        Ok(result) => {
            let (_, _, status) = result?;
            Ok(Output {
                status,
                stdout,
                stderr,
            })
        }
        Err(_) => {
            let _ = tokio::time::timeout(GIT_KILL_LIMIT, child.kill()).await;
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("git did not finish within {} seconds", limit.as_secs()),
            ))
        }
    }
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
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .await
    {
        Some(stdout) if stdout.is_empty() => {}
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
                worktree_path: self.worktree.display().to_string(),
                peer_ids: Vec::new(),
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
    async fn worktree_retirement_removes_clean_worktree_with_ignored_files_and_registration() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.worktree.join("target")).expect("ignored dir");
        fs::write(fixture.worktree.join("target/out"), "built\n").expect("ignored file");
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
