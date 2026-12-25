use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use af_desk_db::worktree_claims::{RetirementIntent, WorktreeOrigin, WorktreeRetirementClaim};
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_skill_bundle::fs_no_follow::rename_no_replace;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio::sync::OwnedMutexGuard;
use tokio::task::{JoinError, JoinHandle};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::factory::github_gh::GhCli;
use crate::lsp_manager::{LspManager, WorktreeRetirementFence};
use crate::routes_batch1::run_db;
use crate::worktree_identity::{DirectoryId, PathBinding, WorktreeIdentity, WorktreeProbe};

mod published_work;

pub(crate) use published_work::has_history_only_commits;

const GIT_COMMAND_LIMIT: Duration = Duration::from_secs(60);
const GIT_KILL_LIMIT: Duration = Duration::from_secs(5);
const OPEN_HANDLE_CHECK_LIMIT: Duration = Duration::from_secs(10);
const STAGED_GITFILE: &str = "retired-gitfile";
const REGISTRATION_FILES: [&str; 10] = [
    "AUTO_MERGE",
    "COMMIT_EDITMSG",
    "FETCH_HEAD",
    "HEAD",
    "MERGE_RR",
    "ORIG_HEAD",
    "commondir",
    "config.worktree",
    "gitdir",
    "index",
];
const REGISTRATION_FOLDERS: [(&str, &[&str]); 3] = [
    ("info", &["sparse-checkout"]),
    ("logs", &["HEAD"]),
    ("refs", &[]),
];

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
    pub reason: Option<&'static str>,
    pub message: Option<String>,
    pub preserved_at: Option<PathBuf>,
}

impl WorktreeRemovalOutcome {
    pub fn none() -> Self {
        Self::new("none", None, None)
    }

    pub fn none_with_reason(reason: &'static str) -> Self {
        Self::new("none", Some(reason), None)
    }

    pub fn kept(message: impl Into<String>) -> Self {
        Self::new("kept_changes", None, Some(message.into()))
    }

    pub fn kept_with_reason(reason: &'static str, message: impl Into<String>) -> Self {
        Self::new("kept_changes", Some(reason), Some(message.into()))
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new("failed", None, Some(message.into()))
    }

    pub fn failed_with_reason(reason: &'static str, message: impl Into<String>) -> Self {
        Self::new("failed", Some(reason), Some(message.into()))
    }

    pub fn skipped_with_reason(reason: &'static str, message: impl Into<String>) -> Self {
        Self::new("skipped_external", Some(reason), Some(message.into()))
    }

    fn new(status: &'static str, reason: Option<&'static str>, message: Option<String>) -> Self {
        Self {
            status,
            reason,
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
            "reason": self.reason,
            "message": self.message,
        })
    }

    pub fn manual_error_spec(&self) -> (http::StatusCode, &'static str) {
        use http::StatusCode;
        match self.reason {
            Some("missing") => (StatusCode::NOT_FOUND, "worktree_missing"),
            Some("already_removed") => (StatusCode::CONFLICT, "worktree_removed"),
            Some("session_unarchived") => (StatusCode::CONFLICT, "session_not_archived"),
            Some("path_changed") => (StatusCode::CONFLICT, "worktree_binding_mismatch"),
            Some("identity_unavailable") => (StatusCode::CONFLICT, "worktree_identity_unavailable"),
            Some("identity_mismatch") => (StatusCode::CONFLICT, "worktree_identity_mismatch"),
            Some("active_session") => (StatusCode::CONFLICT, "worktree_active_session"),
            Some("open_terminal") => (StatusCode::CONFLICT, "worktree_open_terminal"),
            Some("dirty_files") => (StatusCode::CONFLICT, "worktree_dirty_files"),
            Some("ignored_files") => (StatusCode::CONFLICT, "worktree_ignored_files"),
            Some("git_locked") => (StatusCode::CONFLICT, "worktree_git_locked"),
            Some("cleanup_busy") => (StatusCode::CONFLICT, "worktree_retiring"),
            Some("open_handles") => (StatusCode::CONFLICT, "worktree_open_handles"),
            Some("unapproved_repository") => {
                (StatusCode::CONFLICT, "worktree_unapproved_repository")
            }
            Some("unsafe_worktree") => (StatusCode::CONFLICT, "worktree_unsafe"),
            Some("inspection_failed") => (
                StatusCode::SERVICE_UNAVAILABLE,
                "worktree_inspection_failed",
            ),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "worktree_removal_failed"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum SessionCleanupIntent {
    Archive,
    Ttl {
        cutoff: String,
    },
    Manual {
        project_id: String,
        expected_fingerprint: String,
    },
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
    pub intent: SessionCleanupIntent,
    pub retirement: WorktreeRetirement,
}

pub struct SessionWorktreeCleanupResult {
    pub outcome: WorktreeRemovalOutcome,
    pub session: Option<SessionRecord>,
}

impl SessionWorktreeCleanupResult {
    pub fn unfinished_log_line(&self, session_id: &str) -> Option<String> {
        let WorktreeRemovalOutcome {
            status,
            reason,
            message,
            ..
        } = &self.outcome;
        if self.outcome.is_removed() {
            return self.session.is_none().then(|| {
                format!(
                    "worktree cleanup: session {session_id} still points at a worktree that was removed"
                )
            });
        }
        let reason = reason.unwrap_or(*status);
        let detail = message
            .as_deref()
            .map(|message| format!(": {message}"))
            .unwrap_or_default();
        Some(format!(
            "worktree cleanup: session {session_id} was not cleaned up ({reason}){detail}"
        ))
    }
}

fn outcome_from_claim_error(err: DbError) -> WorktreeRemovalOutcome {
    match err {
        DbError::Conflict {
            code: "external_origin",
            message,
        } => WorktreeRemovalOutcome::skipped_with_reason("external_origin", message),
        DbError::Conflict {
            code: "unknown_origin",
            message,
        } => WorktreeRemovalOutcome::skipped_with_reason("unknown_origin", message),
        DbError::Conflict {
            code: "af_worktree_forbidden",
            message,
        } => WorktreeRemovalOutcome::skipped_with_reason("unapproved_repository", message),
        DbError::Conflict {
            code: "worktree_removed",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("already_removed", message),
        DbError::Conflict {
            code: "session_not_archived",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("session_unarchived", message),
        DbError::Conflict {
            code: "worktree_binding_mismatch",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("path_changed", message),
        DbError::Conflict {
            code: "worktree_identity_unavailable",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("identity_unavailable", message),
        DbError::Conflict {
            code: "worktree_identity_mismatch",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("identity_mismatch", message),
        DbError::Conflict {
            code: "worktree_active_session",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("active_session", message),
        DbError::Conflict {
            code: "worktree_retiring",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("cleanup_busy", message),
        DbError::Conflict {
            code: "worktree_inspection_failed",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("inspection_failed", message),
        DbError::NotFound {
            code: "worktree_missing",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("missing", message),
        DbError::NotFound {
            code: "session_not_found",
            message,
        } => WorktreeRemovalOutcome::kept_with_reason("path_changed", message),
        other => WorktreeRemovalOutcome::kept_with_reason(
            "inspection_failed",
            format!("Could not confirm that the worktree is unused, so it was kept: {other}"),
        ),
    }
}

fn origin_preserved_outcome(origin: WorktreeOrigin) -> WorktreeRemovalOutcome {
    match origin {
        WorktreeOrigin::External => WorktreeRemovalOutcome::skipped_with_reason(
            "external_origin",
            "This worktree was registered externally and was kept.",
        ),
        WorktreeOrigin::Unknown | WorktreeOrigin::DeskCreated => {
            WorktreeRemovalOutcome::skipped_with_reason(
                "unknown_origin",
                "This worktree was kept because its origin is unknown.",
            )
        }
    }
}

async fn wait_for_detached<T>(work: JoinHandle<T>) -> T {
    match work.await {
        Ok(value) => value,
        Err(err) => match err.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => std::future::pending().await,
        },
    }
}

impl SessionWorktreeCleanup {
    pub fn begin(
        self,
        session_lease: Option<OwnedMutexGuard<()>>,
    ) -> JoinHandle<SessionWorktreeCleanupResult> {
        self.begin_with_github(session_lease, GhCli::new())
    }

    pub fn begin_with_github(
        self,
        session_lease: Option<OwnedMutexGuard<()>>,
        github: GhCli,
    ) -> JoinHandle<SessionWorktreeCleanupResult> {
        let work = tokio::spawn(async move {
            let _session_lease = session_lease;
            let db = Arc::clone(&self.db);
            let realtime = self.realtime.clone();
            let result = self.run(&github).await;
            if let Some(realtime) = realtime {
                sync_db_events_and_notify(&db, &realtime).await;
            }
            result
        });
        tokio::spawn(wait_for_detached(work))
    }

    async fn run(self, github: &GhCli) -> SessionWorktreeCleanupResult {
        let is_manual = matches!(self.intent, SessionCleanupIntent::Manual { .. });
        if !is_manual {
            let sid_origin = self.session_id.clone();
            match run_db(&self.db, move |db| {
                let session = db.get_session(&sid_origin)?;
                let origin = db.get_session_worktree_origin(&sid_origin)?;
                Ok((session, origin))
            })
            .await
            {
                Ok((session, _)) if session.is_af_bound() => {
                    return SessionWorktreeCleanupResult {
                        outcome: WorktreeRemovalOutcome::skipped_with_reason(
                            "unapproved_repository",
                            "af-bound session worktrees are managed by af gc and were kept.",
                        ),
                        session: None,
                    };
                }
                Ok((session, _)) if session.worktree_removed_at.is_some() => {
                    return SessionWorktreeCleanupResult {
                        outcome: WorktreeRemovalOutcome::none_with_reason("already_removed"),
                        session: None,
                    };
                }
                Ok((_, origin)) if origin != WorktreeOrigin::DeskCreated => {
                    return SessionWorktreeCleanupResult {
                        outcome: origin_preserved_outcome(origin),
                        session: None,
                    };
                }
                Ok(_) => {}
                Err(err) => {
                    return SessionWorktreeCleanupResult {
                        outcome: outcome_from_claim_error(err),
                        session: None,
                    };
                }
            }
        }
        let original = match &self.retirement.probe {
            WorktreeProbe::Present(original) => Arc::clone(original),
            WorktreeProbe::Missing => {
                if is_manual {
                    let (session_id, path, intent) = (
                        self.session_id.clone(),
                        self.worktree_path.clone(),
                        self.intent.clone(),
                    );
                    let err = run_db(&self.db, move |db| {
                        let db_intent = match &intent {
                            SessionCleanupIntent::Archive => RetirementIntent::Archive,
                            SessionCleanupIntent::Ttl { cutoff } => {
                                RetirementIntent::Ttl { cutoff }
                            }
                            SessionCleanupIntent::Manual {
                                project_id,
                                expected_fingerprint,
                            } => RetirementIntent::Manual {
                                project_id,
                                expected_fingerprint,
                            },
                        };
                        db.claim_worktree_retirement_for(&session_id, &path, db_intent)
                            .map(|_| ())
                    })
                    .await;
                    let outcome = match err {
                        Err(db_err) => outcome_from_claim_error(db_err),
                        Ok(()) => WorktreeRemovalOutcome::kept_with_reason(
                            "missing",
                            "Registered worktree directory does not exist",
                        ),
                    };
                    return SessionWorktreeCleanupResult {
                        outcome,
                        session: None,
                    };
                }
                let _ = self.retirement.run_to_end().await;
                let (session_id, path) = (self.session_id, self.worktree_path);
                let session = run_db(&self.db, move |db| {
                    db.record_absent_worktree(&session_id, &path)
                })
                .await
                .ok()
                .flatten();
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::none_with_reason("missing"),
                    session,
                };
            }
            WorktreeProbe::Inaccessible(reason) => {
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::kept_with_reason(
                        "inspection_failed",
                        format!("Could not access the worktree, so it was kept: {reason}"),
                    ),
                    session: None,
                };
            }
        };
        let Some(_cleanup) = CleanupClaim::acquire(&original) else {
            return SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::kept_with_reason(
                    "cleanup_busy",
                    "Another cleanup of this worktree is already running",
                ),
                session: None,
            };
        };
        if original.is_displaced() && !is_manual {
            return self.keep_replaced(None).await;
        }
        let (session_id, path, intent) = (
            self.session_id.clone(),
            self.worktree_path.clone(),
            self.intent.clone(),
        );
        let claim = match run_db(&self.db, move |db| {
            let db_intent = match &intent {
                SessionCleanupIntent::Archive => RetirementIntent::Archive,
                SessionCleanupIntent::Ttl { cutoff } => RetirementIntent::Ttl { cutoff },
                SessionCleanupIntent::Manual {
                    project_id,
                    expected_fingerprint,
                } => RetirementIntent::Manual {
                    project_id,
                    expected_fingerprint,
                },
            };
            db.claim_worktree_retirement_for(&session_id, &path, db_intent)
        })
        .await
        {
            Ok(claim) => claim,
            Err(DbError::Conflict {
                code: "worktree_identity_mismatch",
                message,
            }) => {
                if !is_manual {
                    let (sid_r, path_r) = (self.session_id.clone(), self.worktree_path.clone());
                    let session = run_db(&self.db, move |db| {
                        db.record_replaced_worktree(&sid_r, &path_r, None)
                    })
                    .await
                    .ok();
                    return SessionWorktreeCleanupResult {
                        outcome: WorktreeRemovalOutcome::kept_with_reason(
                            "identity_mismatch",
                            message,
                        ),
                        session,
                    };
                }
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::kept_with_reason("identity_mismatch", message),
                    session: None,
                };
            }
            Err(err) => {
                return SessionWorktreeCleanupResult {
                    outcome: outcome_from_claim_error(err),
                    session: None,
                };
            }
        };
        match original.fingerprint() {
            Some(current) if current == claim.verified_fingerprint => {}
            Some(_) => return self.keep_replaced(Some(claim)).await,
            None => {
                return SessionWorktreeCleanupResult {
                    outcome: WorktreeRemovalOutcome::kept_with_reason(
                        "identity_unavailable",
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
                || [Path::new(self.worktree_path.trim()), original.path()]
                    .into_iter()
                    .any(|path| realtime.pty_sessions.has_live_terminal_under(path))
        });
        if has_live_terminal {
            return SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::kept_with_reason(
                    "open_terminal",
                    "A terminal is still open for this worktree, so it was kept",
                ),
                session: None,
            };
        }
        let Some(_workspace_lease) =
            crate::workspace_isolation::try_acquire_workspace_write_lease(original.path())
        else {
            return SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::kept_with_reason(
                    "cleanup_busy",
                    "Another workspace operation is running on this worktree, so it was kept",
                ),
                session: None,
            };
        };
        let _fence = self.retirement.fence();
        let claim = Arc::new(claim);
        let verification = self.retirement.verify();
        let checked = async {
            let verified = verification.await?;
            if !is_manual {
                published_work::ensure_published(&self.db, &claim, original.path(), github).await?;
            }
            Ok::<_, WorktreeRemovalOutcome>(verified)
        };
        let outcome = remove_claimed_worktree(&self.db, &claim, checked)
            .await
            .unwrap_or_else(|kept| kept);
        match record_cleanup(
            &self.db,
            self.session_id,
            self.worktree_path,
            Some(claim),
            original,
            &outcome,
        )
        .await
        {
            Ok(session) => SessionWorktreeCleanupResult { outcome, session },
            Err(err) => SessionWorktreeCleanupResult {
                outcome: WorktreeRemovalOutcome::failed(format!(
                    "The worktree was removed, but recording completion failed: {err}"
                )),
                session: None,
            },
        }
    }

    async fn keep_replaced(
        self,
        claim: Option<WorktreeRetirementClaim>,
    ) -> SessionWorktreeCleanupResult {
        let (session_id, path) = (self.session_id, self.worktree_path);
        let session = run_db(&self.db, move |db| {
            db.record_replaced_worktree(&session_id, &path, claim.as_ref())
        })
        .await
        .ok();
        SessionWorktreeCleanupResult {
            outcome: WorktreeRemovalOutcome::kept_with_reason(
                "identity_mismatch",
                "The worktree path no longer holds the session's original worktree, so it was kept",
            ),
            session,
        }
    }
}

async fn recheck_claim(
    db: &Arc<DeskDb>,
    claim: &Arc<WorktreeRetirementClaim>,
) -> Result<(), WorktreeRemovalOutcome> {
    let held = Arc::clone(claim);
    run_db(db, move |db| db.recheck_worktree_retirement(&held))
        .await
        .map_err(outcome_from_claim_error)
}

async fn remove_claimed_worktree(
    db: &Arc<DeskDb>,
    claim: &Arc<WorktreeRetirementClaim>,
    verification: impl Future<Output = Result<VerifiedWorktreeRemoval, WorktreeRemovalOutcome>>,
) -> Result<WorktreeRemovalOutcome, WorktreeRemovalOutcome> {
    recheck_claim(db, claim).await?;
    let verified = verification.await?;
    recheck_claim(db, claim).await?;
    Ok(verified.remove().await)
}

async fn record_cleanup(
    db: &Arc<DeskDb>,
    session_id: String,
    worktree_path: String,
    claim: Option<Arc<WorktreeRetirementClaim>>,
    original: Arc<WorktreeIdentity>,
    outcome: &WorktreeRemovalOutcome,
) -> Result<Option<SessionRecord>, DbError> {
    if outcome.preserved_at.is_some() || !original.is_displaced() {
        return Ok(None);
    }
    if outcome.is_removed() && original.binding() == PathBinding::Missing {
        let Some(claim) = claim else {
            return Ok(None);
        };
        let updated = run_db(db, move |db| db.finish_worktree_retirement(&claim)).await?;
        return Ok(Some(updated));
    }
    if !outcome.is_removed() && original.binding() == PathBinding::Replaced {
        return run_db(db, move |db| {
            db.record_replaced_worktree(&session_id, &worktree_path, claim.as_deref())
        })
        .await
        .map(Some);
    }
    Ok(None)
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
        wait_for_detached(tokio::spawn(self.run_to_end())).await
    }

    async fn run_to_end(self) -> WorktreeRemovalOutcome {
        let _fence = self.fence();
        match self.verify().await {
            Ok(verified) => verified.remove().await,
            Err(kept) => kept,
        }
    }

    async fn verify(self) -> Result<VerifiedWorktreeRemoval, WorktreeRemovalOutcome> {
        let fence = self.fence();
        let identity = match self.probe {
            WorktreeProbe::Missing => {
                if let Some(manager) = &self.lsp_manager {
                    let _ = manager.begin_retire_displaced().await;
                }
                return Err(WorktreeRemovalOutcome::none());
            }
            WorktreeProbe::Inaccessible(reason) => {
                return Err(WorktreeRemovalOutcome::kept_with_reason(
                    "inspection_failed",
                    format!("Could not access the worktree, so it was kept: {reason}"),
                ));
            }
            WorktreeProbe::Present(identity) => identity,
        };
        if fence.is_some()
            && let Some(manager) = &self.lsp_manager
            && let Err(err) = manager.begin_retire_worktree(Arc::clone(&identity)).await
        {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "cleanup_busy",
                format!("Could not stop the worktree's language servers, so it was kept: {err}"),
            ));
        }
        verify_worktree_removal(self.approved_repo_root.as_deref(), &identity).await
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

struct VerifiedWorktreeRemoval {
    repo: PathBuf,
    worktree: Arc<WorktreeIdentity>,
    admin: Arc<WorktreeIdentity>,
}

impl VerifiedWorktreeRemoval {
    async fn remove(self) -> WorktreeRemovalOutcome {
        if self.worktree.binding() != PathBinding::Same || self.admin.binding() != PathBinding::Same
        {
            return WorktreeRemovalOutcome::kept_with_reason(
                "identity_mismatch",
                "The worktree path no longer points to the verified worktree, so it was kept",
            );
        }
        let mut allowed_fds = HashSet::new();
        allowed_fds.insert(self.worktree.raw_fd());
        allowed_fds.insert(self.admin.raw_fd());
        let roots = vec![
            self.worktree.path().to_path_buf(),
            self.admin.path().to_path_buf(),
        ];
        if let Err(reason) = ensure_no_external_open_handles(&roots, &allowed_fds).await {
            return WorktreeRemovalOutcome::kept_with_reason(
                "open_handles",
                format!("{reason}, so it was kept"),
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
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "inspection_failed",
                "The worktree has no parent folder, so it was kept",
            ));
        };
        let private_path = parent.join(format!(".af-worktree-retire-{}", uuid::Uuid::new_v4()));
        DirBuilder::new()
            .mode(0o700)
            .create(&private_path)
            .map_err(|err| {
                WorktreeRemovalOutcome::kept_with_reason(
                    "inspection_failed",
                    format!("Could not prepare a private folder, so the worktree was kept: {err}"),
                )
            })?;
        let private = match WorktreeIdentity::capture(&private_path) {
            WorktreeProbe::Present(private)
                if private.path() == private_path && private.same_filesystem(&self.worktree) =>
            {
                private
            }
            _ => {
                let _ = fs::remove_dir(&private_path);
                return Err(WorktreeRemovalOutcome::kept_with_reason(
                    "inspection_failed",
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
                Err(WorktreeRemovalOutcome::kept_with_reason(
                    "git_locked",
                    format!("Git could not move the worktree aside, so it was kept: {reason}"),
                ))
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
        let verified_same = match verify_worktree_removal(Some(&self.repo), &current).await {
            Ok(verified) => Ok(verified.admin.same_directory(&self.admin)),
            Err(kept) => Err(kept),
        };
        drop(current);
        match verified_same {
            Ok(true) => self.remove_with_git().await,
            Ok(false) => {
                self.restore("The git worktree registration changed after verification")
                    .await
            }
            Err(kept) => {
                let git_may_run = kept.preserved_at.is_some();
                let reason = kept
                    .message
                    .unwrap_or_else(|| "The moved worktree could not be verified".to_string());
                self.stop(if git_may_run {
                    CheckFailure::GitStillRunning(reason)
                } else {
                    CheckFailure::Rejected(reason)
                })
                .await
            }
        }
    }

    async fn stop(self, failure: CheckFailure) -> WorktreeRemovalOutcome {
        match failure {
            CheckFailure::Rejected(reason) => self.restore(&reason).await,
            CheckFailure::GitStillRunning(reason) => self.abandon(&reason),
        }
    }

    async fn remove_with_git(self) -> WorktreeRemovalOutcome {
        match self.tracked_files().await {
            Ok(snapshot) => self.remove_tracked(snapshot).await,
            Err(failure) => self.stop(failure).await,
        }
    }

    async fn tracked_files(&self) -> Result<TrackedSnapshot, CheckFailure> {
        if !holds_directory(&self.path, &self.original) || self.admin.binding() != PathBinding::Same
        {
            return Err(CheckFailure::Rejected(
                "The moved folder is not the verified worktree".to_string(),
            ));
        }
        if entry_may_exist(&self.admin.path().join("locked"))
            || entry_may_exist(&self.admin.path().join("index.lock"))
            || entry_may_exist(&self.admin.path().join("modules"))
        {
            return Err(CheckFailure::Rejected(
                "The git worktree registration is locked or busy".to_string(),
            ));
        }
        let gitfile_path = self.path.join(".git");
        let gitfile_raw = FileStamp::read(&gitfile_path)
            .ok()
            .filter(|stamp| stamp.is_regular && self.is_own_gitfile(&gitfile_path))
            .and_then(|_| fs::read(&gitfile_path).ok())
            .ok_or_else(|| {
                CheckFailure::Rejected(
                    "The worktree link changed while it was being checked".to_string(),
                )
            })?;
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
                    return Err(CheckFailure::Rejected(format!(
                        "Git does not check {} for changes",
                        relative.display()
                    )));
                }
                Err(err) => {
                    return Err(CheckFailure::Rejected(format!(
                        "Could not check {}: {err}",
                        relative.display()
                    )));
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
            return Err(CheckFailure::Rejected(
                "The worktree gained changes while it was being removed".to_string(),
            ));
        }
        let head_oid_bytes = self
            .pinned_git(&["rev-parse", "--verify", "HEAD^{commit}"])
            .await?;
        let head_oid = String::from_utf8(head_oid_bytes)
            .map_err(|err| CheckFailure::Rejected(format!("Invalid HEAD commit id: {err}")))?
            .trim()
            .to_string();
        if head_oid.is_empty() {
            return Err(CheckFailure::Rejected(
                "Could not confirm HEAD commit for the worktree".to_string(),
            ));
        }
        let head_raw = fs::read(self.admin.path().join("HEAD")).map_err(|err| {
            CheckFailure::Rejected(format!("Could not read worktree HEAD: {err}"))
        })?;
        let index_state = capture_index_snapshot(&self.admin.path().join("index"))
            .map_err(CheckFailure::Rejected)?;
        Ok(TrackedSnapshot {
            files,
            head_oid,
            head_raw,
            gitfile_raw,
            index_state,
        })
    }

    async fn remove_tracked(self, snapshot: TrackedSnapshot) -> WorktreeRemovalOutcome {
        let private = self.private.path().to_path_buf();
        match self.empty(snapshot).await {
            Ok((moved, Emptied::Removed(quarantined))) => moved.unregister(quarantined),
            Ok((moved, Emptied::Returned(reason))) => moved.restore(&reason).await,
            Ok((_, Emptied::Stranded(reason))) => preserved_outcome(&reason, private),
            Err(err) => preserved_outcome(&format!("The removal stopped: {err}"), private),
        }
    }

    async fn empty(self, snapshot: TrackedSnapshot) -> Result<(Self, Emptied), JoinError> {
        tokio::task::spawn_blocking(move || {
            let emptied = self.empty_folder(&snapshot, None);
            (self, emptied)
        })
        .await
    }

    fn empty_folder(
        &self,
        snapshot: &TrackedSnapshot,
        before_unlink: Option<&dyn Fn(&Path)>,
    ) -> Emptied {
        let files = &snapshot.files;
        let held = self
            .private
            .path()
            .join(format!("tracked-{}", uuid::Uuid::new_v4()));
        if let Err(err) = DirBuilder::new().mode(0o700).create(&held) {
            return Emptied::Returned(format!("Could not prepare the removal: {err}"));
        }
        let prepared = self
            .set_aside(files, &held)
            .map_err(CheckFailure::Rejected)
            .and_then(|stamps| {
                tokio::runtime::Handle::current().block_on(self.verify_held(&held))?;
                ensure_held_unchanged(files, &stamps, &held).map_err(CheckFailure::Rejected)?;
                let quarantined =
                    tokio::runtime::Handle::current().block_on(self.quarantine_admin(snapshot))?;
                let finalized = self
                    .verify_open_handles(&quarantined)
                    .and_then(|()| ensure_held_unchanged(files, &stamps, &held))
                    .and_then(|()| verify_quarantined_index_stamp(&quarantined))
                    .and_then(|()| remove_tracked_folders(&self.path, files))
                    .and_then(|()| self.remove_emptied_folder(Some(&snapshot.gitfile_raw)));
                match finalized {
                    Ok(()) => Ok((stamps, quarantined)),
                    Err(reason) => {
                        let rollback_err = quarantined.rollback().err();
                        let combined = match rollback_err {
                            Some(err) => format!("{reason}. {err}"),
                            None => reason,
                        };
                        Err(CheckFailure::Rejected(combined))
                    }
                }
            });
        let (stamps, quarantined) = match prepared {
            Ok(pair) => pair,
            Err(CheckFailure::GitStillRunning(reason)) => return Emptied::Stranded(reason),
            Err(CheckFailure::Rejected(reason)) => {
                return match self.put_back(files, &held) {
                    Ok(()) => Emptied::Returned(reason),
                    Err(err) => Emptied::Stranded(format!(
                        "{reason}. Some files could not be put back: {err}"
                    )),
                };
            }
        };
        if let Err(reason) = ensure_held_unchanged(files, &stamps, &held) {
            let notice = rollback_or_note(quarantined);
            return Emptied::Stranded(join_notice(reason, notice));
        }
        let recovery_root = self.private.path().join("recovered");
        for (removed_count, (file, stamp)) in files.iter().zip(&stamps).enumerate() {
            let path = held.join(&file.relative);
            if let Err(reason) =
                unlink_held_entry(&path, &file.relative, stamp, &recovery_root, before_unlink)
            {
                let notice = rollback_or_note(quarantined);
                let detail = if removed_count > 0 {
                    format!(
                        "{reason}. {removed_count} previously verified clean tracked file(s) were already unlinked and can be restored from HEAD"
                    )
                } else {
                    reason
                };
                return Emptied::Stranded(join_notice(detail, notice));
            }
        }
        let _ = remove_tracked_folders(&held, files);
        let _ = fs::remove_dir(&held);
        Emptied::Removed(quarantined)
    }

    fn verify_open_handles(&self, quarantined: &QuarantinedAdmin) -> Result<(), String> {
        let mut allowed_fds = HashSet::new();
        allowed_fds.insert(self.original.raw_fd());
        allowed_fds.insert(self.private.raw_fd());
        let mut roots = vec![self.private.path().to_path_buf()];
        if let QuarantinedAdmin::Isolated { staging_parent, .. } = quarantined {
            allowed_fds.insert(self.admin.raw_fd());
            roots.push(staging_parent.clone());
        }
        tokio::runtime::Handle::current()
            .block_on(ensure_no_external_open_handles(&roots, &allowed_fds))
    }

    async fn quarantine_admin(
        &self,
        snapshot: &TrackedSnapshot,
    ) -> Result<QuarantinedAdmin, CheckFailure> {
        let admin = self.admin.path();
        if self.admin.binding() != PathBinding::Same || self.private.binding() != PathBinding::Same
        {
            return Err(CheckFailure::Rejected(
                "The git worktree registration changed before removal".to_string(),
            ));
        }
        if entry_may_exist(&admin.join("locked"))
            || entry_may_exist(&admin.join("index.lock"))
            || entry_may_exist(&admin.join("modules"))
        {
            return Err(CheckFailure::Rejected(
                "The git worktree registration became locked or busy".to_string(),
            ));
        }
        let (Some(common), Some(admin_name), Ok(registered)) = (
            admin.parent().and_then(Path::parent),
            admin.file_name(),
            fs::read_to_string(admin.join("gitdir")),
        ) else {
            return Err(CheckFailure::Rejected(
                "Could not confirm the git worktree registration".to_string(),
            ));
        };
        if !self.is_registered_path(&registered) {
            return Err(CheckFailure::Rejected(
                "The git worktree registration points elsewhere".to_string(),
            ));
        }
        let staging_parent = common.join(format!(".af-retired-worktree-{}", uuid::Uuid::new_v4()));
        DirBuilder::new()
            .mode(0o700)
            .create(&staging_parent)
            .map_err(|err| {
                CheckFailure::Rejected(format!("Could not prepare registration quarantine: {err}"))
            })?;
        let retired_dir = staging_parent.join(admin_name);
        if let Err(err) = rename_no_replace(admin, &retired_dir) {
            let _ = fs::remove_dir(&staging_parent);
            return Err(CheckFailure::Rejected(format!(
                "Could not quarantine git worktree registration: {err}"
            )));
        }
        let verified = self
            .verify_quarantined_admin(&retired_dir, common, &registered, snapshot)
            .await;
        if let Err(failure) = verified {
            return match failure {
                CheckFailure::GitStillRunning(reason) => {
                    Err(CheckFailure::GitStillRunning(format!(
                        "{reason}. Quarantined git registration remains at {}",
                        retired_dir.display()
                    )))
                }
                CheckFailure::Rejected(reason) => {
                    let rollback = rename_no_replace(&retired_dir, admin);
                    if rollback.is_ok() {
                        let _ = fs::remove_dir(&staging_parent);
                        Err(CheckFailure::Rejected(reason))
                    } else {
                        Err(CheckFailure::Rejected(format!(
                            "{reason}. Quarantined git registration remains at {}",
                            retired_dir.display()
                        )))
                    }
                }
            };
        }
        match known_registration_files(&retired_dir) {
            Some(files) => Ok(QuarantinedAdmin::Isolated {
                original_admin: admin.to_path_buf(),
                staging_parent,
                retired_dir,
                files,
                index_state: snapshot.index_state,
            }),
            None => {
                let returned = rename_no_replace(&retired_dir, admin).is_ok();
                if returned {
                    let _ = fs::remove_dir(&staging_parent);
                }
                Ok(QuarantinedAdmin::Preserved {
                    location: if returned {
                        admin.to_path_buf()
                    } else {
                        retired_dir
                    },
                    returned,
                })
            }
        }
    }

    async fn verify_quarantined_admin(
        &self,
        retired_dir: &Path,
        common: &Path,
        registered: &str,
        snapshot: &TrackedSnapshot,
    ) -> Result<(), CheckFailure> {
        if !holds_directory(retired_dir, &self.admin)
            || fs::read_to_string(retired_dir.join("gitdir"))
                .ok()
                .as_deref()
                != Some(registered)
            || entry_may_exist(&retired_dir.join("locked"))
            || entry_may_exist(&retired_dir.join("index.lock"))
            || entry_may_exist(&retired_dir.join("modules"))
        {
            return Err(CheckFailure::Rejected(
                "The git worktree registration changed while being quarantined".to_string(),
            ));
        }
        if fs::read(retired_dir.join("HEAD")).ok().as_deref() != Some(snapshot.head_raw.as_slice())
        {
            return Err(CheckFailure::Rejected(
                "HEAD changed while the worktree was being removed".to_string(),
            ));
        }
        let index_path = retired_dir.join("index");
        match &snapshot.index_state {
            Some(expected) => {
                VerifiedOpenFile::open(
                    index_path.clone(),
                    PathBuf::from("index"),
                    &expected.stamp,
                    Some(&expected.sha256),
                )
                .map_err(CheckFailure::Rejected)?;
            }
            None => {
                if entry_may_exist(&index_path) {
                    return Err(CheckFailure::Rejected(
                        "The git index appeared while the worktree was being removed".to_string(),
                    ));
                }
            }
        }
        let head_now = self
            .git_on_admin(
                retired_dir,
                common,
                &index_path,
                &["rev-parse", "--verify", "HEAD^{commit}"],
            )
            .await?;
        let head_now = String::from_utf8(head_now)
            .map_err(|err| CheckFailure::Rejected(format!("Invalid quarantined HEAD: {err}")))?;
        if head_now.trim() != snapshot.head_oid {
            return Err(CheckFailure::Rejected(
                "HEAD commit changed while the worktree was being removed".to_string(),
            ));
        }
        let cached_diff = self
            .git_on_admin(
                retired_dir,
                common,
                &index_path,
                &["diff-index", "--cached", "HEAD"],
            )
            .await?;
        if !cached_diff.is_empty() {
            return Err(CheckFailure::Rejected(
                "The real git index gained staged changes while the worktree was being removed"
                    .to_string(),
            ));
        }
        let unmerged = self
            .git_on_admin(
                retired_dir,
                common,
                &index_path,
                &["ls-files", "--unmerged", "-z"],
            )
            .await?;
        if !unmerged.is_empty() {
            return Err(CheckFailure::Rejected(
                "The real git index has unmerged entries".to_string(),
            ));
        }
        let listed = self
            .git_on_admin(retired_dir, common, &index_path, &["ls-files", "-v", "-z"])
            .await?;
        let expected_paths: HashSet<&Path> = snapshot
            .files
            .iter()
            .map(|file| file.relative.as_path())
            .collect();
        let mut seen_paths = HashSet::new();
        for entry in listed.split(|byte| *byte == 0) {
            let Some((tag, [b' ', name @ ..])) = entry.split_first() else {
                continue;
            };
            let relative = PathBuf::from(OsStr::from_bytes(name));
            if *tag == b'H' {
                if !expected_paths.contains(relative.as_path()) {
                    return Err(CheckFailure::Rejected(format!(
                        "The real git index gained {}",
                        relative.display()
                    )));
                }
                seen_paths.insert(relative);
            } else if *tag != b'S' {
                return Err(CheckFailure::Rejected(format!(
                    "The real git index changed flags for {}",
                    relative.display()
                )));
            }
        }
        if seen_paths.len() != expected_paths.len() {
            return Err(CheckFailure::Rejected(
                "The real git index entries changed while the worktree was being removed"
                    .to_string(),
            ));
        }
        Ok(())
    }

    async fn git_on_admin(
        &self,
        admin_dir: &Path,
        common: &Path,
        index_path: &Path,
        args: &[&str],
    ) -> Result<Vec<u8>, CheckFailure> {
        let mut cmd = git_command(admin_dir);
        cmd.env("GIT_DIR", admin_dir)
            .env("GIT_COMMON_DIR", common)
            .env("GIT_INDEX_FILE", index_path)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "core.checkStat=default"])
            .args(["-c", "core.trustctime=true"])
            .args(args);
        checked_output(run_git(cmd, GIT_COMMAND_LIMIT).await)
    }

    fn set_aside(&self, files: &[TrackedFile], held: &Path) -> Result<Vec<FileStamp>, String> {
        for file in files {
            let target = held.join(&file.relative);
            target
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| rename_no_replace(&self.path.join(&file.relative), &target))
                .map_err(|err| format!("Could not set {} aside: {err}", file.relative.display()))?;
        }
        files
            .iter()
            .map(|file| {
                FileStamp::read(&held.join(&file.relative))
                    .ok()
                    .filter(|stamp| file.stamp.matches_after_rename(stamp))
                    .ok_or_else(|| changed_during_removal(file))
            })
            .collect()
    }

    async fn verify_held(&self, held: &Path) -> Result<(), CheckFailure> {
        let index = self
            .private
            .path()
            .join(format!("index-{}", uuid::Uuid::new_v4()));
        let verified = self.compare_held_with_head(held, &index).await;
        if !matches!(verified, Err(CheckFailure::GitStillRunning(_))) {
            let _ = fs::remove_file(&index);
        }
        verified
    }

    async fn compare_held_with_head(&self, held: &Path, index: &Path) -> Result<(), CheckFailure> {
        self.git_on(held, Some(index), &["read-tree", "HEAD"])
            .await?;
        self.git_on(
            held,
            Some(index),
            &["update-index", "--ignore-missing", "--really-refresh"],
        )
        .await
        .map_err(|failure| match failure {
            CheckFailure::Rejected(err) => CheckFailure::Rejected(format!(
                "Tracked files do not match git after the worktree was moved: {err}"
            )),
            running => running,
        })?;
        let unknown = self
            .git_on(held, Some(index), &["ls-files", "--others", "-z"])
            .await?;
        if !unknown.is_empty() {
            return Err(CheckFailure::Rejected(
                "The worktree holds files that git no longer tracks".to_string(),
            ));
        }
        Ok(())
    }

    fn put_back(&self, files: &[TrackedFile], held: &Path) -> io::Result<()> {
        let mut result = Ok(());
        for file in files {
            let source = held.join(&file.relative);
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
        let _ = remove_tracked_folders(held, files);
        fs::remove_dir(held)
    }

    fn unregister(self, quarantined: QuarantinedAdmin) -> WorktreeRemovalOutcome {
        let registration = self.finish_quarantined_admin(quarantined).err();
        let folder = self
            .discard_staged_gitfile()
            .and_then(|()| self.discard_private())
            .err()
            .map(|err| {
                format!(
                    "its private folder remains at {}: {err}",
                    self.private.path().display()
                )
            });
        let notices: Vec<String> = registration.into_iter().chain(folder).collect();
        let message = (!notices.is_empty())
            .then(|| format!("The worktree was removed, but {}", notices.join("; ")));
        WorktreeRemovalOutcome::new("removed", None, message)
    }

    fn finish_quarantined_admin(&self, quarantined: QuarantinedAdmin) -> Result<(), String> {
        let (staging_parent, retired_dir, files, index_state) = match quarantined {
            QuarantinedAdmin::Preserved { location, .. } => {
                return Err(format!(
                    "its git registration could not be confirmed as unused and remains at {}",
                    location.display()
                ));
            }
            QuarantinedAdmin::Isolated {
                staging_parent,
                retired_dir,
                files,
                index_state,
                ..
            } => (staging_parent, retired_dir, files, index_state),
        };
        if !holds_directory(&retired_dir, &self.admin) {
            return Err(format!(
                "its git registration changed and remains at {}",
                retired_dir.display()
            ));
        }
        let Some(current_files) = known_registration_files(&retired_dir) else {
            return Err(format!(
                "its git registration gained unknown files and remains at {}",
                retired_dir.display()
            ));
        };
        let expected_set: HashSet<&PathBuf> = files.iter().collect();
        let current_set: HashSet<&PathBuf> = current_files.iter().collect();
        if current_set != expected_set {
            return Err(format!(
                "its git registration entries changed and remain at {}",
                retired_dir.display()
            ));
        }
        let recovery_root = self.private.path().join("recovered-admin");
        if let Some(expected_idx) = index_state {
            let index_path = retired_dir.join("index");
            let mut opened = VerifiedOpenFile::open(
                index_path,
                PathBuf::from("index"),
                &expected_idx.stamp,
                Some(&expected_idx.sha256),
            )
            .map_err(|err| {
                format!(
                    "its git registration index changed and remains at {}: {err}",
                    retired_dir.display()
                )
            })?;
            unlink_verified_file(&mut opened, &recovery_root, None).map_err(|err| {
                format!(
                    "part of its git registration remains at {}: {err}",
                    retired_dir.display()
                )
            })?;
        }
        let remaining: Vec<PathBuf> = files
            .into_iter()
            .filter(|file| file.as_os_str() != "index")
            .collect();
        remove_registration_files(&retired_dir, &remaining).map_err(|err| {
            format!(
                "part of its git registration remains at {}: {err}",
                retired_dir.display()
            )
        })?;
        let _ = fs::remove_dir(&staging_parent);
        Ok(())
    }

    fn is_registered_path(&self, registered: &str) -> bool {
        let git_entry = self.admin.path().join(registered.trim());
        let Some(worktree) = git_entry.parent() else {
            return false;
        };
        git_entry.file_name() == Some(OsStr::new(".git"))
            && worktree.file_name() == self.path.file_name()
            && worktree
                .parent()
                .and_then(|parent| fs::canonicalize(parent).ok())
                .is_some_and(|parent| parent == self.private.path())
    }

    async fn pinned_git(&self, args: &[&str]) -> Result<Vec<u8>, CheckFailure> {
        self.git_on(&self.path, None, args).await
    }

    async fn git_on(
        &self,
        work_tree: &Path,
        fresh_index: Option<&Path>,
        args: &[&str],
    ) -> Result<Vec<u8>, CheckFailure> {
        let mut cmd = git_command(work_tree);
        cmd.env("GIT_DIR", self.admin.path())
            .env("GIT_WORK_TREE", work_tree)
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "core.checkStat=default"])
            .args(["-c", "core.trustctime=true"]);
        if let Some(index) = fresh_index {
            cmd.env("GIT_INDEX_FILE", index)
                .args(["-c", "core.sparseCheckout=false"])
                .args(["-c", "core.splitIndex=false"])
                .args(["-c", "core.ignoreStat=false"]);
        }
        cmd.args(args);
        checked_output(run_git(cmd, GIT_COMMAND_LIMIT).await)
    }

    fn remove_emptied_folder(&self, expected_gitfile: Option<&[u8]>) -> Result<(), String> {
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
        let held = self.staged_gitfile();
        rename_no_replace(&git_entry, &held)
            .map_err(|err| format!("The worktree link could not be set aside: {err}"))?;
        let own_gitfile = match expected_gitfile {
            Some(expected) => {
                FileStamp::read(&held).is_ok_and(|stamp| stamp.is_regular)
                    && fs::read(&held).ok().as_deref() == Some(expected)
            }
            None => self.is_own_gitfile(&held),
        };
        let reason = if !own_gitfile {
            "The worktree link was replaced while it was being removed".to_string()
        } else if let Err(err) = fs::remove_dir(&self.path) {
            format!("The emptied worktree could not be removed: {err}")
        } else {
            return Ok(());
        };
        Err(self.return_gitfile(reason))
    }

    fn staged_gitfile(&self) -> PathBuf {
        self.private.path().join(STAGED_GITFILE)
    }

    fn return_gitfile(&self, reason: String) -> String {
        let held = self.staged_gitfile();
        match rename_no_replace(&held, &self.path.join(".git")) {
            Ok(()) => reason,
            Err(err) => format!(
                "{reason}. Its link is preserved at {}: {err}",
                held.display()
            ),
        }
    }

    fn discard_staged_gitfile(&self) -> io::Result<()> {
        match fs::remove_file(self.staged_gitfile()) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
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
        let admin = self.admin.path();
        let may_return = registered_admin(&self.path).as_deref() == Some(admin)
            && !entry_may_exist(&admin.join("locked"))
            && self.admin.binding() == PathBinding::Same
            && holds_directory(&self.path, &self.original);
        if may_return && rename_no_replace(&self.path, target).is_ok() {
            if !holds_directory(target, &self.original) {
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    device: u64,
    inode: u64,
    nlink: u64,
    is_regular: bool,
    mode: u32,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl FileStamp {
    fn from_metadata(meta: &fs::Metadata) -> io::Result<Self> {
        let kind = meta.file_type();
        if kind.is_dir() {
            return Err(io::Error::other("a folder took the place of a file"));
        }
        if !kind.is_file() && !kind.is_symlink() {
            return Err(io::Error::other("an unsupported file type is present"));
        }
        if meta.nlink() != 1 {
            return Err(io::Error::other(
                "file has multiple hard links and may be shared elsewhere",
            ));
        }
        Ok(Self {
            device: meta.dev(),
            inode: meta.ino(),
            nlink: meta.nlink(),
            is_regular: kind.is_file(),
            mode: meta.mode(),
            size: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }

    fn read(path: &Path) -> io::Result<Self> {
        Self::from_metadata(&fs::symlink_metadata(path)?)
    }

    fn matches_after_rename(&self, current: &Self) -> bool {
        let expected = Self {
            changed: current.changed,
            ..*self
        };
        *current == expected
    }
}

struct TrackedFile {
    relative: PathBuf,
    stamp: FileStamp,
}

#[derive(Clone, Copy)]
struct IndexSnapshot {
    stamp: FileStamp,
    sha256: [u8; 32],
}

struct TrackedSnapshot {
    files: Vec<TrackedFile>,
    head_oid: String,
    head_raw: Vec<u8>,
    gitfile_raw: Vec<u8>,
    index_state: Option<IndexSnapshot>,
}

enum QuarantinedAdmin {
    Isolated {
        original_admin: PathBuf,
        staging_parent: PathBuf,
        retired_dir: PathBuf,
        files: Vec<PathBuf>,
        index_state: Option<IndexSnapshot>,
    },
    Preserved {
        location: PathBuf,
        returned: bool,
    },
}

impl QuarantinedAdmin {
    fn rollback(self) -> Result<(), String> {
        match self {
            Self::Isolated {
                original_admin,
                staging_parent,
                retired_dir,
                ..
            } => {
                rename_no_replace(&retired_dir, &original_admin).map_err(|err| {
                    format!(
                        "Could not return git registration from {}: {err}",
                        retired_dir.display()
                    )
                })?;
                let _ = fs::remove_dir(&staging_parent);
                Ok(())
            }
            Self::Preserved { returned: true, .. } => Ok(()),
            Self::Preserved {
                location,
                returned: false,
            } => Err(format!(
                "Quarantined git registration remains at {}",
                location.display()
            )),
        }
    }
}

struct VerifiedOpenFile {
    path: PathBuf,
    relative: PathBuf,
    stamp: FileStamp,
    sha256: [u8; 32],
    file: File,
}

impl VerifiedOpenFile {
    fn open(
        path: PathBuf,
        relative: PathBuf,
        expected: &FileStamp,
        expected_sha: Option<&[u8; 32]>,
    ) -> Result<Self, String> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(&path)
            .map_err(|err| format!("Could not open {}: {err}", relative.display()))?;
        let before = file
            .metadata()
            .and_then(|meta| FileStamp::from_metadata(&meta))
            .map_err(|err| format!("Could not inspect {}: {err}", relative.display()))?;
        if !before.is_regular || before != *expected {
            return Err(format!(
                "{} changed before final removal",
                relative.display()
            ));
        }
        let sha256 = hash_file_from_start(&mut file)
            .map_err(|err| format!("Could not hash {}: {err}", relative.display()))?;
        if expected_sha.is_some_and(|want| *want != sha256) {
            return Err(format!(
                "{} content changed before final removal",
                relative.display()
            ));
        }
        let after = file
            .metadata()
            .and_then(|meta| FileStamp::from_metadata(&meta))
            .map_err(|err| format!("Could not re-inspect {}: {err}", relative.display()))?;
        let linked = FileStamp::read(&path)
            .map_err(|err| format!("Could not verify path {}: {err}", relative.display()))?;
        if after != *expected || linked != *expected {
            return Err(format!(
                "{} changed while being verified",
                relative.display()
            ));
        }
        Ok(Self {
            path,
            relative,
            stamp: *expected,
            sha256,
            file,
        })
    }
}

fn hash_file_from_start(file: &mut File) -> io::Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

fn capture_index_snapshot(index_path: &Path) -> Result<Option<IndexSnapshot>, String> {
    let stamp = match FileStamp::read(index_path) {
        Ok(stamp) if stamp.is_regular => stamp,
        Ok(_) => {
            return Err("The git index is not a regular single-link file".to_string());
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("Could not inspect git index: {err}")),
    };
    let opened = VerifiedOpenFile::open(
        index_path.to_path_buf(),
        PathBuf::from("index"),
        &stamp,
        None,
    )?;
    Ok(Some(IndexSnapshot {
        stamp: opened.stamp,
        sha256: opened.sha256,
    }))
}

fn verify_quarantined_index_stamp(quarantined: &QuarantinedAdmin) -> Result<(), String> {
    let QuarantinedAdmin::Isolated {
        retired_dir,
        index_state,
        ..
    } = quarantined
    else {
        return Ok(());
    };
    let index_path = retired_dir.join("index");
    match index_state {
        Some(expected) => {
            if !FileStamp::read(&index_path).is_ok_and(|current| current == expected.stamp) {
                return Err(
                    "The real git index changed after quarantine while the worktree was being removed"
                        .to_string(),
                );
            }
        }
        None => {
            if entry_may_exist(&index_path) {
                return Err(
                    "The real git index appeared after quarantine while the worktree was being removed"
                        .to_string(),
                );
            }
        }
    }
    Ok(())
}

fn recover_open_file(
    file: &mut File,
    recovery_root: &Path,
    relative: &Path,
) -> Result<PathBuf, String> {
    let destination = recovery_root.join(relative);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "Could not prepare recovery folder for {}: {err}",
                relative.display()
            )
        })?;
    }
    file.seek(SeekFrom::Start(0)).map_err(|err| {
        format!(
            "Could not rewind {} for recovery: {err}",
            relative.display()
        )
    })?;
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&destination)
        .map_err(|err| {
            format!(
                "Could not create recovery file {}: {err}",
                destination.display()
            )
        })?;
    io::copy(file, &mut out)
        .and_then(|_| out.sync_all())
        .map_err(|err| {
            format!(
                "Could not write recovery file {}: {err}",
                destination.display()
            )
        })?;
    Ok(destination)
}

fn unlink_verified_file(
    opened: &mut VerifiedOpenFile,
    recovery_root: &Path,
    before_unlink: Option<&dyn Fn(&Path)>,
) -> Result<(), String> {
    let before_fd = opened
        .file
        .metadata()
        .and_then(|meta| FileStamp::from_metadata(&meta))
        .map_err(|err| format!("Could not recheck {}: {err}", opened.relative.display()))?;
    let before_path = FileStamp::read(&opened.path).map_err(|err| {
        format!(
            "Could not recheck path {}: {err}",
            opened.relative.display()
        )
    })?;
    if before_fd != opened.stamp || before_path != opened.stamp {
        return Err(format!(
            "{} changed before final unlink",
            opened.relative.display()
        ));
    }
    if let Some(hook) = before_unlink {
        hook(&opened.path);
    }
    fs::remove_file(&opened.path).map_err(|err| {
        format!(
            "{} could not be removed at the last step: {err}",
            opened.relative.display()
        )
    })?;
    let post_meta = opened.file.metadata().ok();
    let post_sha = hash_file_from_start(&mut opened.file).ok();
    let intact = post_meta.as_ref().is_some_and(|meta| {
        meta.len() == opened.stamp.size
            && (meta.mtime(), meta.mtime_nsec()) == opened.stamp.modified
            && meta.nlink() == 0
    }) && post_sha.is_some_and(|sha| sha == opened.sha256);
    if intact {
        return Ok(());
    }
    match recover_open_file(&mut opened.file, recovery_root, &opened.relative) {
        Ok(saved) => Err(format!(
            "{} changed during final removal and its latest contents were recovered to {}",
            opened.relative.display(),
            saved.display()
        )),
        Err(err) => Err(format!(
            "{} changed during final removal and recovery failed: {err}",
            opened.relative.display()
        )),
    }
}

fn unlink_held_entry(
    path: &Path,
    relative: &Path,
    stamp: &FileStamp,
    recovery_root: &Path,
    before_unlink: Option<&dyn Fn(&Path)>,
) -> Result<(), String> {
    if !stamp.is_regular {
        let unchanged = FileStamp::read(path).is_ok_and(|current| current == *stamp);
        if !unchanged {
            return Err(format!("{} changed at the last step", relative.display()));
        }
        if let Some(hook) = before_unlink {
            hook(path);
        }
        return fs::remove_file(path).map_err(|err| {
            format!(
                "{} could not be removed at the last step: {err}",
                relative.display()
            )
        });
    }
    let mut opened =
        VerifiedOpenFile::open(path.to_path_buf(), relative.to_path_buf(), stamp, None)?;
    unlink_verified_file(&mut opened, recovery_root, before_unlink)
}

fn rollback_or_note(quarantined: QuarantinedAdmin) -> Option<String> {
    quarantined.rollback().err()
}

fn join_notice(reason: String, notice: Option<String>) -> String {
    match notice {
        Some(extra) => format!("{reason}. {extra}"),
        None => reason,
    }
}

#[cfg(any(target_vendor = "apple", test))]
fn parse_lsof_open_handles(
    stdout: &[u8],
    self_pid: u32,
    allowed_fds: &HashSet<RawFd>,
) -> Result<bool, String> {
    let text = std::str::from_utf8(stdout)
        .map_err(|err| format!("Could not parse open-handle output: {err}"))?;
    let mut current_pid: Option<u32> = None;
    let mut observed_own_fds = HashSet::new();
    for line in text.lines() {
        if let Some(pid_raw) = line.strip_prefix('p') {
            current_pid = Some(
                pid_raw
                    .parse::<u32>()
                    .map_err(|err| format!("Could not parse open-handle pid: {err}"))?,
            );
        } else if let Some(fd_raw) = line.strip_prefix('f') {
            let Some(pid) = current_pid else {
                return Err("Open-handle output omitted process id".to_string());
            };
            if pid != self_pid {
                return Ok(true);
            }
            let Ok(fd_num) = fd_raw.parse::<RawFd>() else {
                return Ok(true);
            };
            if !allowed_fds.contains(&fd_num) {
                return Ok(true);
            }
            observed_own_fds.insert(fd_num);
        }
    }
    if observed_own_fds != *allowed_fds {
        return Err(
            "Open-handle inspection could not confirm this process's own directory handles"
                .to_string(),
        );
    }
    Ok(false)
}

#[cfg(target_vendor = "apple")]
async fn ensure_no_external_open_handles(
    roots: &[PathBuf],
    allowed_fds: &HashSet<RawFd>,
) -> Result<(), String> {
    let mut cmd = crate::git_env::command_tokio_without_git_env("/usr/sbin/lsof");
    cmd.args(["-n", "-P", "-F", "pf"]);
    for root in roots {
        cmd.arg("+D").arg(root);
    }
    let output = run_git(cmd, OPEN_HANDLE_CHECK_LIMIT).await.map_err(|err| {
        format!("Could not verify that no process holds worktree files open: {err}")
    })?;
    let exit_ok = output
        .status
        .code()
        .is_some_and(|code| code == 0 || code == 1);
    if !exit_ok || !output.stderr.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Could not confirm open file handles before removal: {}",
            stderr.trim()
        ));
    }
    if parse_lsof_open_handles(&output.stdout, std::process::id(), allowed_fds)? {
        return Err("Another process or handle still has files open in this worktree".to_string());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn linux_makedev(major: u64, minor: u64) -> u64 {
    ((major & 0x0000_0fff) << 8)
        | ((major & 0xffff_f000) << 32)
        | (minor & 0x0000_00ff)
        | ((minor & 0xffff_ff00) << 12)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_maps_has_mapped_inode(maps: &str, target_ids: &HashSet<(u64, u64)>) -> bool {
    for line in maps.lines() {
        let mut fields = line.split_ascii_whitespace();
        let (Some(_addr), Some(_perms), Some(_offset), Some(dev_raw), Some(ino_raw)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        let Ok(inode) = ino_raw.parse::<u64>() else {
            continue;
        };
        if inode == 0 {
            continue;
        }
        let Some((maj_raw, min_raw)) = dev_raw.split_once(':') else {
            continue;
        };
        let (Ok(major), Ok(minor)) = (
            u64::from_str_radix(maj_raw, 16),
            u64::from_str_radix(min_raw, 16),
        ) else {
            continue;
        };
        if target_ids.contains(&(linux_makedev(major, minor), inode))
            || target_ids
                .iter()
                .any(|(_, target_ino)| *target_ino == inode)
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn collect_tree_inodes(root: &Path, ids: &mut HashSet<(u64, u64)>) -> io::Result<()> {
    let meta = fs::symlink_metadata(root)?;
    ids.insert((meta.dev(), meta.ino()));
    if !meta.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let child_meta = fs::symlink_metadata(&path)?;
        ids.insert((child_meta.dev(), child_meta.ino()));
        if child_meta.is_dir() {
            collect_tree_inodes(&path, ids)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn ensure_no_external_open_handles(
    roots: &[PathBuf],
    allowed_fds: &HashSet<RawFd>,
) -> Result<(), String> {
    let mut target_ids = HashSet::new();
    for root in roots {
        collect_tree_inodes(root, &mut target_ids)
            .map_err(|err| format!("Could not index worktree files for handle check: {err}"))?;
    }
    let self_pid = std::process::id();
    let mut observed_own_fds = HashSet::new();
    let proc_entries = fs::read_dir("/proc")
        .map_err(|err| format!("Could not inspect /proc for open handles: {err}"))?;
    for entry in proc_entries {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let proc_dir = entry.path();
        for special in ["cwd", "root"] {
            if let Ok(meta) = fs::metadata(proc_dir.join(special))
                && target_ids.contains(&(meta.dev(), meta.ino()))
            {
                return Err("Another process or handle still references this worktree".to_string());
            }
        }
        let fd_dir = proc_dir.join("fd");
        let fds = match fs::read_dir(&fd_dir) {
            Ok(fds) => fds,
            Err(err) if pid == self_pid => {
                return Err(format!(
                    "Could not inspect own open file descriptors: {err}"
                ));
            }
            Err(_) => continue,
        };
        for fd_entry in fds.flatten() {
            let Ok(meta) = fs::metadata(fd_entry.path()) else {
                continue;
            };
            if !target_ids.contains(&(meta.dev(), meta.ino())) {
                continue;
            }
            if pid == self_pid
                && let Ok(fd_num) = fd_entry.file_name().to_string_lossy().parse::<RawFd>()
                && allowed_fds.contains(&fd_num)
            {
                observed_own_fds.insert(fd_num);
                continue;
            }
            return Err(
                "Another process or handle still has files open in this worktree".to_string(),
            );
        }
        match fs::read_to_string(proc_dir.join("maps")) {
            Ok(maps) => {
                if parse_proc_maps_has_mapped_inode(&maps, &target_ids) {
                    return Err(
                        "Another process still has a worktree file mapped in memory".to_string()
                    );
                }
            }
            Err(err) if pid == self_pid => {
                return Err(format!("Could not inspect own memory mappings: {err}"));
            }
            Err(_) => {}
        }
    }
    if observed_own_fds != *allowed_fds {
        return Err(
            "Open-handle inspection could not confirm this process's own directory handles"
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
async fn ensure_no_external_open_handles(
    _roots: &[PathBuf],
    _allowed_fds: &HashSet<RawFd>,
) -> Result<(), String> {
    Err("Open file handle verification is unsupported on this platform".to_string())
}

fn changed_during_removal(file: &TrackedFile) -> String {
    format!(
        "{} was replaced or changed while the worktree was being removed",
        file.relative.display()
    )
}

fn ensure_held_unchanged(
    files: &[TrackedFile],
    stamps: &[FileStamp],
    held: &Path,
) -> Result<(), String> {
    for (file, stamp) in files.iter().zip(stamps) {
        if !FileStamp::read(&held.join(&file.relative)).is_ok_and(|current| current == *stamp) {
            return Err(changed_during_removal(file));
        }
    }
    Ok(())
}

fn remove_tracked_folders(base: &Path, files: &[TrackedFile]) -> Result<(), String> {
    let folders: BTreeSet<&Path> = files
        .iter()
        .flat_map(|file| file.relative.ancestors().skip(1))
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    for folder in folders.into_iter().rev() {
        if let Err(err) = fs::remove_dir(base.join(folder))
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

fn known_registration_files(admin: &Path) -> Option<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(admin).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let entry_path = entry.path();
        let meta = fs::symlink_metadata(&entry_path).ok()?;
        if !meta.is_dir() {
            if !REGISTRATION_FILES.contains(&name.as_str()) || !meta.is_file() || meta.nlink() != 1
            {
                return None;
            }
            files.push(PathBuf::from(name));
            continue;
        }
        let (folder, allowed) = REGISTRATION_FOLDERS
            .iter()
            .find(|(folder, _)| *folder == name)?;
        for nested in fs::read_dir(&entry_path).ok()? {
            let nested = nested.ok()?;
            let nested_name = nested.file_name().into_string().ok()?;
            let nested_meta = fs::symlink_metadata(nested.path()).ok()?;
            if nested_meta.is_dir()
                || !nested_meta.is_file()
                || nested_meta.nlink() != 1
                || !allowed.contains(&nested_name.as_str())
            {
                return None;
            }
            files.push(Path::new(folder).join(nested_name));
        }
    }
    Some(files)
}

fn remove_registration_files(admin: &Path, files: &[PathBuf]) -> io::Result<()> {
    for file in files {
        fs::remove_file(admin.join(file))?;
    }
    for (folder, _) in REGISTRATION_FOLDERS {
        match fs::remove_dir(admin.join(folder)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    fs::remove_dir(admin)
}

enum Emptied {
    Removed(QuarantinedAdmin),
    Returned(String),
    Stranded(String),
}

#[derive(Debug)]
enum CheckFailure {
    Rejected(String),
    GitStillRunning(String),
}

fn checked_output(result: io::Result<Output>) -> Result<Vec<u8>, CheckFailure> {
    let has_stopped = git_has_stopped(&result);
    match (git_failure(&result), result) {
        (None, Ok(output)) => Ok(output.stdout),
        (reason, _) => {
            let message = format!(
                "Git could not check the moved worktree: {}",
                reason.unwrap_or_default()
            );
            Err(if has_stopped {
                CheckFailure::Rejected(message)
            } else {
                CheckFailure::GitStillRunning(message)
            })
        }
    }
}

fn kept_while_git_runs(worktree: &Path, err: &io::Error) -> WorktreeRemovalOutcome {
    let mut outcome = WorktreeRemovalOutcome::kept_with_reason(
        "git_locked",
        format!("Git may still be checking the worktree, so it was kept: {err}"),
    );
    outcome.preserved_at = Some(worktree.to_path_buf());
    outcome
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

async fn write_git_stdin(stdin: Option<ChildStdin>, input: Option<&[u8]>) -> io::Result<()> {
    let (Some(mut pipe), Some(bytes)) = (stdin, input) else {
        return Ok(());
    };
    let written = match pipe.write_all(bytes).await {
        Ok(()) => pipe.shutdown().await,
        Err(err) => Err(err),
    };
    drop(pipe);
    match written {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(err) => Err(err),
    }
}

async fn run_git(cmd: Command, limit: Duration) -> io::Result<Output> {
    run_git_with_stdin(cmd, None, limit).await
}

async fn run_git_with_stdin(
    mut cmd: Command,
    input: Option<&[u8]>,
    limit: Duration,
) -> io::Result<Output> {
    let stdin_cfg = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = cmd
        .stdin(stdin_cfg)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdin_pipe = if input.is_some() {
        let Some(pipe) = child.stdin.take() else {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "git input is unavailable and git may still be running",
            ));
        };
        Some(pipe)
    } else {
        None
    };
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
            write_git_stdin(stdin_pipe, input),
            stdout_pipe.read_to_end(&mut stdout),
            stderr_pipe.read_to_end(&mut stderr),
            child.wait(),
        )
    })
    .await;
    let failure = match finished {
        Ok(Ok((_, _, _, status))) => {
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

fn stdout_unless_running(result: io::Result<Output>) -> io::Result<Option<Vec<u8>>> {
    match result {
        Ok(out) => Ok(out.status.success().then_some(out.stdout)),
        Err(err) if err.kind() == io::ErrorKind::ResourceBusy => Err(err),
        Err(_) => Ok(None),
    }
}

pub(crate) async fn git_stdout(dir: &Path, args: &[&str]) -> io::Result<Option<Vec<u8>>> {
    git_stdout_with_stdin(dir, args, None).await
}

async fn git_stdout_with_stdin(
    dir: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
) -> io::Result<Option<Vec<u8>>> {
    let mut cmd = git_command(dir);
    cmd.args(args);
    stdout_unless_running(run_git_with_stdin(cmd, stdin, GIT_COMMAND_LIMIT).await)
}

pub(crate) async fn resolve_git_path(dir: &Path, flag: &str) -> io::Result<Option<PathBuf>> {
    let Some(stdout) = git_stdout(dir, &["rev-parse", flag]).await? else {
        return Ok(None);
    };
    let raw = String::from_utf8_lossy(&stdout).trim().to_string();
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(fs::canonicalize(dir.join(raw)).ok())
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

async fn verify_worktree_removal(
    approved_repo_root: Option<&Path>,
    worktree: &Arc<WorktreeIdentity>,
) -> Result<VerifiedWorktreeRemoval, WorktreeRemovalOutcome> {
    let Some(repo_root) = approved_repo_root.filter(|p| p.is_dir()) else {
        return Err(WorktreeRemovalOutcome::skipped_with_reason(
            "unapproved_repository",
            "Skipped teardown for worktree without an approved project repository",
        ));
    };
    let Ok(canon_repo) = fs::canonicalize(repo_root) else {
        return Err(WorktreeRemovalOutcome::skipped_with_reason(
            "unapproved_repository",
            "Skipped teardown because repository or worktree path could not be resolved",
        ));
    };
    let canon_wt = worktree.path();
    if canon_wt == canon_repo {
        return Err(WorktreeRemovalOutcome::skipped_with_reason(
            "unapproved_repository",
            "Skipped teardown because worktree path points to the main repository root",
        ));
    }
    let git_entry = canon_wt.join(".git");
    let is_linked_gitfile = fs::symlink_metadata(&git_entry)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false);
    if !is_linked_gitfile {
        return Err(WorktreeRemovalOutcome::skipped_with_reason(
            "unapproved_repository",
            "Skipped teardown because target is not a linked git worktree",
        ));
    }
    let still_running = |err: io::Error| kept_while_git_runs(canon_wt, &err);
    let (Some(repo_common), Some(wt_common), Some(wt_toplevel), Some(admin_path)) = (
        resolve_git_path(&canon_repo, "--git-common-dir")
            .await
            .map_err(still_running)?,
        resolve_git_path(canon_wt, "--git-common-dir")
            .await
            .map_err(still_running)?,
        resolve_git_path(canon_wt, "--show-toplevel")
            .await
            .map_err(still_running)?,
        resolve_git_path(canon_wt, "--git-dir")
            .await
            .map_err(still_running)?,
    ) else {
        return Err(WorktreeRemovalOutcome::skipped_with_reason(
            "unapproved_repository",
            "Skipped teardown because git common directory could not be verified",
        ));
    };
    if repo_common != wt_common
        || wt_toplevel != canon_wt
        || admin_path.parent() != Some(repo_common.join("worktrees").as_path())
    {
        return Err(WorktreeRemovalOutcome::skipped_with_reason(
            "unapproved_repository",
            "Skipped teardown because worktree belongs to an unapproved external repository",
        ));
    }
    let WorktreeProbe::Present(admin) = WorktreeIdentity::capture(&admin_path) else {
        return Err(WorktreeRemovalOutcome::kept_with_reason(
            "inspection_failed",
            "Could not confirm the git worktree registration, so the worktree was kept",
        ));
    };
    if !admin_points_to_worktree(admin.path(), &git_entry) {
        return Err(WorktreeRemovalOutcome::kept_with_reason(
            "identity_mismatch",
            "The git registration points to another worktree, so the worktree was kept",
        ));
    }
    if entry_may_exist(&admin.path().join("locked")) {
        return Err(WorktreeRemovalOutcome::kept_with_reason(
            "git_locked",
            "The git worktree is locked, so it was kept",
        ));
    }
    if contains_other_worktree(&repo_common, admin.path(), canon_wt).unwrap_or(true) {
        return Err(WorktreeRemovalOutcome::kept_with_reason(
            "unsafe_worktree",
            "The worktree contains another worktree or that could not be ruled out, so it was kept",
        ));
    }
    let has_submodules = entry_may_exist(&admin.path().join("modules"))
        || git_stdout(canon_wt, &["ls-files", "--stage"])
            .await
            .map_err(still_running)?
            .is_none_or(|stdout| {
                stdout
                    .split(|byte| *byte == b'\n')
                    .any(|line| line.starts_with(b"160000 "))
            });
    if has_submodules {
        return Err(WorktreeRemovalOutcome::kept_with_reason(
            "unsafe_worktree",
            "The worktree contains submodules or its index could not be read, so it was kept",
        ));
    }
    if git_stdout(canon_wt, &["symbolic-ref", "-q", "HEAD"])
        .await
        .map_err(still_running)?
        .is_none()
    {
        let Some(head_raw) = git_stdout(canon_wt, &["rev-parse", "--verify", "HEAD^{commit}"])
            .await
            .map_err(still_running)?
        else {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "unsafe_worktree",
                "Could not verify the detached HEAD commit before removal, so the worktree was kept",
            ));
        };
        let head_oid = String::from_utf8_lossy(&head_raw).trim().to_string();
        if head_oid.is_empty() {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "unsafe_worktree",
                "Could not verify the detached HEAD commit before removal, so the worktree was kept",
            ));
        }
        let Some(unpreserved) = git_stdout(
            canon_wt,
            &["rev-list", &head_oid, "--not", "--exclude=HEAD", "--all"],
        )
        .await
        .map_err(still_running)?
        else {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "unsafe_worktree",
                "Could not verify whether detached HEAD commits are preserved by a ref, so the worktree was kept",
            ));
        };
        if !unpreserved.iter().all(u8::is_ascii_whitespace) {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "unsafe_worktree",
                "The worktree has detached HEAD commits not reachable from any ref, so it was kept",
            ));
        }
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
    .map_err(still_running)?
    {
        Some(stdout) if stdout.is_empty() => {}
        Some(stdout)
            if stdout
                .split(|byte| *byte == b'\n')
                .all(|line| line.is_empty() || line.starts_with(b"!! ")) =>
        {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "ignored_files",
                "The worktree holds files that git ignores, so it was kept",
            ));
        }
        Some(_) => {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "dirty_files",
                "The worktree has uncommitted or untracked changes, so it was kept",
            ));
        }
        None => {
            return Err(WorktreeRemovalOutcome::kept_with_reason(
                "inspection_failed",
                "Could not confirm clean git status before removal, so the worktree was kept",
            ));
        }
    }
    published_work::ensure_history_preserved(canon_wt).await?;
    if worktree.binding() != PathBinding::Same || admin.binding() != PathBinding::Same {
        return Err(WorktreeRemovalOutcome::kept_with_reason(
            "identity_mismatch",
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
    use crate::pty_registry::{ManagedPtyEntry, PtySessionSharedState, ScrollbackBuffer};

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
            let (project, _) = db
                .create_project(&json!({
                    "name": "wt-fixture",
                    "path": self.repo.display().to_string()
                }))
                .expect("create project");
            let identity = self.identity();
            let worktree_path = identity.path().display().to_string();
            let fingerprint = identity.fingerprint().expect("fingerprint");
            let session_id = af_desk_db::write::new_uuid();
            let proof = af_desk_db::worktree_claims::CreatedWorktree {
                session_id: session_id.clone(),
                project_id: project.id.clone(),
                path: worktree_path.clone(),
                fingerprint,
            };
            let (session, _) = db
                .create_derived_session_with_worktree(
                    &json!({
                        "id": session_id,
                        "projectId": project.id,
                        "role": "agent",
                        "provider": "claude",
                        "cwd": worktree_path,
                        "worktreePath": worktree_path
                    }),
                    None,
                    None,
                    af_desk_db::UsageInitiatorKind::Unknown,
                    &proof,
                )
                .expect("create session");
            db.set_session_archived(&session.id, true).expect("archive");
            let cleanup = self.cleanup_for(&db, &session.id);
            (cleanup, db, session.id)
        }

        fn cleanup_for(&self, db: &Arc<DeskDb>, session_id: &str) -> SessionWorktreeCleanup {
            SessionWorktreeCleanup {
                db: Arc::clone(db),
                session_id: session_id.to_string(),
                realtime: None,
                worktree_path: self.worktree.display().to_string(),
                intent: SessionCleanupIntent::Archive,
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
        fs::rename(&fixture.worktree, fixture.root.join("moved")).expect("move original");
        fixture.add_worktree();

        let result = fixture
            .cleanup_for(&db, &session_id)
            .begin(None)
            .await
            .expect("cleanup task");

        assert_eq!(result.outcome.status, "kept_changes");
        assert_eq!(result.outcome.reason, Some("identity_mismatch"));
        assert!(fixture.worktree.join("README.md").exists());
        assert!(
            result
                .session
                .is_some_and(|session| session.worktree_removed_at.is_none())
        );
        assert_eq!(
            db.get_session_worktree_retire_state(&session_id)
                .expect("retire state"),
            af_desk_db::worktree_claims::WorktreeRetireState::Replaced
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
        sync_db_events_and_notify(&db, &realtime).await;
        let mut events = realtime.subscribe();
        let mut cleanup = fixture.cleanup_for(&db, &session_id);
        cleanup.realtime = Some(realtime);

        let result = cleanup.begin(None).await.expect("cleanup task");

        assert_eq!(result.outcome.status, "none");
        assert_eq!(result.outcome.reason, Some("missing"));
        assert!(
            result
                .session
                .is_some_and(|session| session.worktree_removed_at.is_none())
        );
        assert_eq!(
            db.get_session_worktree_retire_state(&session_id)
                .expect("retire state"),
            af_desk_db::worktree_claims::WorktreeRetireState::Missing
        );
        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            seen.push(event.event_type.clone());
        }
        assert!(
            !seen.iter().any(|kind| kind == "session.updated"),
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
    async fn worktree_retirement_preserves_a_replacement_moved_inside_the_last_check_gap() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        let original = fixture.root.join("moved");
        fs::rename(&fixture.worktree, &original).expect("move original");
        fixture.add_worktree();
        let replacement = fixture.identity();
        let Ok(moved) = verified.move_into_private().await else {
            panic!("git moves the registered replacement");
        };
        let path = moved.path.clone();

        let outcome = moved.finish().await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(holds_directory(&path, &replacement));
        assert!(path.join("README.md").exists());
        assert!(original.join("README.md").exists());
        assert!(!fixture.worktree.exists());
    }

    #[tokio::test]
    async fn worktree_retirement_never_restores_with_a_replaced_registration() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        let admin = moved.admin.path().to_path_buf();
        let old_admin = fixture.root.join("old-admin");
        fs::rename(&admin, &old_admin).expect("take registration");
        fs::create_dir(&admin).expect("new registration");
        for entry in fs::read_dir(&old_admin).expect("registration entries") {
            let entry = entry.expect("registration entry");
            fs::rename(entry.path(), admin.join(entry.file_name())).expect("move entry");
        }
        assert_eq!(registered_admin(&path), Some(admin));

        let outcome = moved.restore("stopped").await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(path.join("README.md").exists());
        assert!(!fixture.worktree.exists());
    }

    #[tokio::test]
    async fn worktree_retirement_never_restores_while_git_may_still_run() {
        let busy = || io::Error::from(io::ErrorKind::ResourceBusy);
        let timed_out = || io::Error::from(io::ErrorKind::TimedOut);
        assert!(matches!(
            checked_output(Err(timed_out())),
            Err(CheckFailure::Rejected(_))
        ));
        assert!(matches!(stdout_unless_running(Err(timed_out())), Ok(None)));
        assert!(stdout_unless_running(Err(busy())).is_err());
        let fixture = Fixture::new();
        let kept = kept_while_git_runs(&fixture.worktree, &busy());
        assert_eq!(kept.status, "kept_changes");
        assert_eq!(kept.preserved_at, Some(fixture.worktree.clone()));
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        let failure = checked_output(Err(busy())).expect_err("git may still run");
        assert!(matches!(failure, CheckFailure::GitStillRunning(_)));

        let outcome = moved.stop(failure).await;

        assert_eq!(outcome.status, "failed", "{outcome:?}");
        assert_eq!(outcome.preserved_at, Some(path.clone()));
        assert!(path.join("README.md").exists());
        assert!(!fixture.worktree.exists());
    }

    async fn set_tracked_files_aside(moved: &MovedWorktree) {
        let snapshot = moved.tracked_files().await.expect("clean files");
        let held = moved.private.path().join("held");
        fs::create_dir(&held).expect("held folder");
        moved.set_aside(&snapshot.files, &held).expect("set aside");
        remove_tracked_folders(&moved.path, &snapshot.files).expect("remove folders");
    }

    #[tokio::test]
    async fn worktree_retirement_stages_the_link_in_the_private_folder() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        set_tracked_files_aside(&moved).await;

        moved.remove_emptied_folder(None).expect("remove folder");

        assert!(!moved.path.exists());
        assert!(moved.staged_gitfile().is_file());
        assert!(moved.staged_gitfile().starts_with(moved.private.path()));
        assert!(known_registration_files(moved.admin.path()).is_some());
        moved.discard_staged_gitfile().expect("discard link");
        assert!(!moved.staged_gitfile().exists());
    }

    #[tokio::test]
    async fn worktree_retirement_returns_a_replaced_link_without_overwriting() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        set_tracked_files_aside(&moved).await;
        let git_entry = moved.path.join(".git");
        fs::write(&git_entry, "gitdir: /elsewhere\n").expect("replace link");

        assert!(moved.remove_emptied_folder(None).is_err());

        let link = |path: &Path| fs::read_to_string(path).expect("link");
        assert_eq!(link(&git_entry), "gitdir: /elsewhere\n");
        assert!(!moved.staged_gitfile().exists());

        fs::write(moved.staged_gitfile(), "staged\n").expect("staged link");
        let reason = moved.return_gitfile("stopped".to_string());
        assert!(reason.contains(&moved.staged_gitfile().display().to_string()));
        assert_eq!(link(&git_entry), "gitdir: /elsewhere\n");
        assert_eq!(link(&moved.staged_gitfile()), "staged\n");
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
    async fn worktree_retirement_keeps_head_history_only_commit_added_after_verification() {
        let fixture = Fixture::new();
        let path = fixture.worktree.to_str().expect("utf8 path");
        fixture.git(&["-C", path, "checkout", "-b", "feat-late"]);
        let verified = fixture.verified().await;

        fixture.git(&["-C", path, "checkout", "--detach"]);
        fixture.git(&["-C", path, "commit", "--allow-empty", "-m", "late"]);
        let late_out = crate::git_env::git_std_command()
            .arg("-C")
            .arg(&fixture.worktree)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("late HEAD");
        assert!(late_out.status.success(), "{late_out:?}");
        let late_sha = String::from_utf8_lossy(&late_out.stdout).trim().to_string();
        fixture.git(&["-C", path, "checkout", "feat-late"]);

        let outcome = verified.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(
            outcome
                .message
                .as_deref()
                .is_some_and(|message| message.contains("its own HEAD history")),
            "{outcome:?}"
        );
        assert!(fixture.worktree.join("README.md").exists());
        assert!(registered_admin(&fixture.worktree).is_some());
        assert_eq!(fixture.private_folders(), 0);
        let head_log = crate::git_env::git_std_command()
            .arg("-C")
            .arg(&fixture.worktree)
            .args(["log", "-g", "--format=%H", "HEAD", "--"])
            .output()
            .expect("HEAD reflog");
        assert!(head_log.status.success(), "{head_log:?}");
        assert!(
            String::from_utf8_lossy(&head_log.stdout)
                .lines()
                .any(|sha| sha == late_sha),
            "{head_log:?}"
        );
        let cat_file = crate::git_env::git_std_command()
            .arg("-C")
            .arg(&fixture.repo)
            .args(["cat-file", "-t", &late_sha])
            .output()
            .expect("late commit object");
        assert!(cat_file.status.success(), "{cat_file:?}");
        assert_eq!(String::from_utf8_lossy(&cat_file.stdout).trim(), "commit");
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
        let snapshot = moved.tracked_files().await.expect("clean files");
        assert_eq!(snapshot.files.len(), 3);
        let src = moved.path.join("src");
        fs::rename(&src, fixture.root.join("old-src")).expect("take subdirectory");
        fs::create_dir_all(src.join("deep")).expect("new subdirectory");
        fs::write(src.join("deep/lib.txt"), "newcome\n").expect("same name and size");

        let outcome = moved.remove_tracked(snapshot).await;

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

    fn edit_with_restored_time(path: &Path) {
        let before = FileStamp::read(path).expect("stamp before");
        let modified = fs::metadata(path)
            .and_then(|meta| meta.modified())
            .expect("modified time");
        fs::write(path, "changed\n").expect("same size edit");
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(modified))
            .expect("restore time");
        let after = FileStamp::read(path).expect("stamp after");
        assert!(before.matches_after_rename(&after));
    }

    #[tokio::test]
    async fn worktree_retirement_returns_a_same_size_edit_with_restored_time() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let snapshot = moved.tracked_files().await.expect("clean files");
        edit_with_restored_time(&moved.path.join("README.md"));

        let outcome = moved.remove_tracked(snapshot).await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert_eq!(
            fs::read_to_string(fixture.worktree.join("README.md")).expect("edit"),
            "changed\n"
        );
        assert!(fixture.worktree.join("src/deep/lib.txt").exists());
        assert!(registered_admin(&fixture.worktree).is_some());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_detects_an_edit_after_the_held_content_check() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let snapshot = moved.tracked_files().await.expect("clean files");
        let held = moved.private.path().join("held");
        fs::create_dir(&held).expect("held folder");
        let stamps = moved.set_aside(&snapshot.files, &held).expect("set aside");
        moved.verify_held(&held).await.expect("held content");
        ensure_held_unchanged(&snapshot.files, &stamps, &held).expect("unchanged files");

        edit_with_restored_time(&held.join("README.md"));

        assert!(ensure_held_unchanged(&snapshot.files, &stamps, &held).is_err());
        assert!(moved.verify_held(&held).await.is_err());
        moved.put_back(&snapshot.files, &held).expect("put back");
        assert_eq!(
            fs::read_to_string(moved.path.join("README.md")).expect("edit"),
            "changed\n"
        );
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_a_new_registration_at_the_vacated_path() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let path = moved.path.clone();
        let snapshot = moved.tracked_files().await.expect("clean files");
        let (moved, emptied) = moved.empty(snapshot).await.expect("removal task");
        let Emptied::Removed(quarantined) = emptied else {
            panic!("expected emptied worktree");
        };
        assert!(!path.exists());
        fixture.git(&[
            "worktree",
            "add",
            "--force",
            "--detach",
            path.to_str().expect("utf8 path"),
            "HEAD",
        ]);
        let ignored = path.join("target/credentials");
        fs::create_dir(path.join("target")).expect("ignored folder");
        fs::write(&ignored, "keep\n").expect("ignored file");

        let outcome = moved.unregister(quarantined);

        assert!(outcome.is_removed(), "{outcome:?}");
        assert!(outcome.message.is_some());
        assert_eq!(fs::read_to_string(&ignored).expect("ignored"), "keep\n");
        assert!(path.join("README.md").exists());
        assert!(registered_admin(&path).is_some());
    }

    #[tokio::test]
    async fn worktree_retirement_leaves_a_registration_with_unknown_content() {
        let fixture = Fixture::new();
        let verified = fixture.verified().await;
        let admin = verified.admin.path().to_path_buf();
        fs::write(admin.join("notes"), "keep\n").expect("unknown entry");

        let outcome = verified.remove().await;

        assert!(outcome.is_removed(), "{outcome:?}");
        assert!(
            outcome
                .message
                .is_some_and(|message| message.contains(&admin.display().to_string()))
        );
        assert!(admin.join("notes").exists());
        assert!(admin.join("HEAD").exists());
        assert!(!fixture.worktree.exists());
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

    fn terminal(
        session_id: Option<String>,
    ) -> (ManagedPtyEntry, Arc<Mutex<PtySessionSharedState>>) {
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
            session_id,
            cmd_tx: tokio::sync::mpsc::channel(1).0,
            state: Arc::clone(&state),
            detach_notify: Arc::new(tokio::sync::Notify::new()),
            task: tokio::spawn(std::future::pending()),
        };
        (entry, state)
    }

    #[tokio::test]
    async fn worktree_retirement_waits_for_terminals_without_a_session() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        let realtime = Arc::new(Batch4State::default());
        let clean = || {
            let mut cleanup = fixture.cleanup_for(&db, &session_id);
            cleanup.realtime = Some(Arc::clone(&realtime));
            cleanup.begin(None)
        };
        let launch = realtime
            .pty_sessions
            .begin_launch(None, &fixture.worktree.join("src"))
            .expect("launch");

        let pending = clean().await.expect("cleanup during launch");
        assert_eq!(pending.outcome.status, "kept_changes");

        let (entry, state) = terminal(None);
        assert!(launch.register("pty-loose".to_string(), entry).is_ok());
        drop(launch);
        let running = clean().await.expect("cleanup during terminal");
        assert_eq!(running.outcome.status, "kept_changes");
        assert!(running.session.is_none());
        assert!(fixture.worktree.join("README.md").exists());

        state.lock().expect("terminal state").exited = true;
        let finished = clean().await.expect("cleanup after terminal");
        assert!(finished.outcome.is_removed(), "{:?}", finished.outcome);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worktree_retirement_ttl_rechecks_the_session_changed_after_the_claim() {
        let set_updated_at = "UPDATE sessions SET updated_at = ?2 WHERE id = ?1";
        let set_pr = "UPDATE sessions SET pr = ?2 WHERE id = ?1";
        let set_fingerprint = "UPDATE desk_flags SET value = json_set(value, '$.id', ?2) \
             WHERE key = 'session_worktree_identity:' || ?1";
        let past_cutoff = "2026-02-01T00:00:01Z";
        let active = Some("active_session");
        for (sql, value, is_dirty, reason) in [
            (set_updated_at, past_cutoff, false, active),
            (set_updated_at, past_cutoff, true, active),
            (set_pr, r#"{"state":"open"}"#, false, active),
            (set_pr, r#"{"state":"merged"}"#, false, None),
            (
                set_fingerprint,
                "v2|1:1|1|1:1:1:/changed",
                false,
                Some("identity_mismatch"),
            ),
        ] {
            let is_kept = reason.is_some();
            let fixture = Fixture::new();
            if is_dirty {
                fs::write(fixture.worktree.join("draft.txt"), "draft\n").expect("dirty file");
            }
            let (mut cleanup, db, session_id) = fixture.session_cleanup();
            let path = cleanup.worktree_path.clone();
            let update = |sql: &str, value: &str| {
                let changed = db
                    .with_conn(|conn| Ok(conn.execute(sql, [session_id.as_str(), value])?))
                    .expect("update row");
                assert_eq!(changed, 1, "{sql}");
            };
            update(set_updated_at, "2026-01-01T00:00:00Z");
            let realtime = Arc::new(Batch4State::default());
            let (entry, state) = terminal(Some(session_id.clone()));
            assert!(
                realtime
                    .pty_sessions
                    .insert_entry("pty-ttl".to_string(), entry)
                    .is_ok()
            );
            cleanup.realtime = Some(realtime);
            cleanup.intent = SessionCleanupIntent::Ttl {
                cutoff: "2026-02-01T00:00:00Z".to_string(),
            };

            let task = {
                let mut terminal_state = state.lock().expect("terminal state");
                let task = cleanup.begin(None);
                while af_desk_db::worktree_claims::ensure_paths_not_retiring(&[&path]).is_ok() {
                    assert!(!task.is_finished(), "cleanup must claim the worktree");
                    std::thread::yield_now();
                }
                update(sql, value);
                terminal_state.exited = true;
                task
            };
            let result = task.await.expect("cleanup task");

            assert!(af_desk_db::worktree_claims::ensure_paths_not_retiring(&[&path]).is_ok());
            assert_eq!(result.outcome.reason, reason, "{:?}", result.outcome);
            assert_eq!(result.outcome.is_removed(), !is_kept);
            assert_eq!(result.session.is_none(), is_kept);
            assert_eq!(fixture.worktree.is_dir(), is_kept);
            assert_eq!(fixture.worktree.join("README.md").exists(), is_kept);
            let session = db.get_session(&session_id).expect("session");
            assert_eq!(session.worktree_removed_at.is_none(), is_kept);
            assert_eq!(fixture.private_folders(), 0);
        }
    }

    #[tokio::test]
    async fn worktree_retirement_ttl_rechecks_the_session_changed_during_verification() {
        let past_cutoff = "2026-02-01T00:00:01Z";
        let fixture = Fixture::new();
        let (cleanup, db, session_id) = fixture.session_cleanup();
        let set_updated_at = |value: &str| {
            let changed = db
                .with_conn(|conn| {
                    Ok(conn.execute(
                        "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
                        [session_id.as_str(), value],
                    )?)
                })
                .expect("update session");
            assert_eq!(changed, 1);
        };
        set_updated_at("2026-01-01T00:00:00Z");
        let path = cleanup.worktree_path;
        let retirement = cleanup.retirement;
        let WorktreeProbe::Present(original) = &retirement.probe else {
            panic!("worktree must exist");
        };
        let original = Arc::clone(original);
        let claim = db
            .claim_worktree_retirement_for(
                &session_id,
                &path,
                RetirementIntent::Ttl {
                    cutoff: "2026-02-01T00:00:00Z",
                },
            )
            .expect("ttl claim");
        let claim = Arc::new(claim);

        let outcome = remove_claimed_worktree(&db, &claim, async {
            let verified = retirement.verify().await;
            set_updated_at(past_cutoff);
            verified
        })
        .await
        .unwrap_or_else(|kept| kept);
        let recorded = record_cleanup(
            &db,
            session_id.clone(),
            path,
            Some(claim),
            original,
            &outcome,
        )
        .await
        .expect("record cleanup");

        assert_eq!(outcome.reason, Some("active_session"), "{outcome:?}");
        assert_eq!(outcome.status, "kept_changes");
        assert!(recorded.is_none());
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
        let session = db.get_session(&session_id).expect("session");
        assert_eq!(session.updated_at, past_cutoff);
        assert!(session.worktree_removed_at.is_none());
    }

    #[test]
    fn worktree_retirement_log_line_names_the_session_and_why_it_was_kept() {
        for (outcome, expected) in [
            (
                WorktreeRemovalOutcome::kept_with_reason("open_handles", "Files are still open"),
                "worktree cleanup: session s-1 was not cleaned up (open_handles): Files are still open",
            ),
            (
                WorktreeRemovalOutcome::failed("disk error"),
                "worktree cleanup: session s-1 was not cleaned up (failed): disk error",
            ),
            (
                WorktreeRemovalOutcome::none_with_reason("missing"),
                "worktree cleanup: session s-1 was not cleaned up (missing)",
            ),
            (
                WorktreeRemovalOutcome::none_with_reason("already_removed"),
                "worktree cleanup: session s-1 was not cleaned up (already_removed)",
            ),
            (
                WorktreeRemovalOutcome::none(),
                "worktree cleanup: session s-1 was not cleaned up (none)",
            ),
            (
                WorktreeRemovalOutcome::new("removed", None, None),
                "worktree cleanup: session s-1 still points at a worktree that was removed",
            ),
        ] {
            let result = SessionWorktreeCleanupResult {
                outcome,
                session: None,
            };
            assert_eq!(result.unfinished_log_line("s-1").as_deref(), Some(expected));
        }
    }

    #[test]
    fn worktree_retirement_log_line_is_silent_after_a_recorded_removal() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        let result = SessionWorktreeCleanupResult {
            outcome: WorktreeRemovalOutcome::new("removed", None, None),
            session: Some(db.get_session(&session_id).expect("session")),
        };
        assert_eq!(result.unfinished_log_line(&session_id), None);
    }

    #[tokio::test]
    async fn worktree_retirement_scheduler_waits_for_live_terminals() {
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
        let (entry, state) = terminal(Some(session_id));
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
    async fn worktree_retirement_holds_its_claim_after_the_returned_task_is_aborted() {
        let fixture = Fixture::new();
        let (cleanup, db, session_id) = fixture.session_cleanup();
        let id = fixture.identity().id();
        let is_claimed = || {
            ACTIVE_CLEANUPS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&id)
        };
        let task = cleanup.begin(None);
        tokio::time::timeout(Duration::from_secs(20), async {
            while !is_claimed() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cleanup must start");
        task.abort();
        assert!(task.await.is_err_and(|err| err.is_cancelled()));

        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let claimed = is_claimed();
                let session = db.get_session(&session_id).expect("session");
                if session.worktree_removed_at.is_some() {
                    break;
                }
                assert!(claimed, "the claim must outlive the aborted task");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            while is_claimed() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("cleanup must finish after the abort");
        assert!(!fixture.worktree.exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_run_finishes_after_its_future_is_dropped() {
        let fixture = Fixture::new();
        let retirement = WorktreeRetirement {
            approved_repo_root: Some(fixture.repo.clone()),
            probe: WorktreeIdentity::capture(&fixture.worktree),
            lsp_manager: None,
        };
        assert!(
            tokio::time::timeout(Duration::ZERO, retirement.run())
                .await
                .is_err()
        );

        tokio::time::timeout(Duration::from_secs(20), async {
            while fixture.worktree.exists() || fixture.private_folders() > 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("removal must finish without its caller");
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
            None,
            original,
            &outcome,
        )
        .await
        .expect("record cleanup");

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
        assert!(removed_at(&session_id).is_none());
        assert!(removed_at(&newcomer.id).is_none());
        assert_eq!(
            db.get_session_worktree_retire_state(&session_id)
                .expect("retire state"),
            af_desk_db::worktree_claims::WorktreeRetireState::Replaced
        );
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_hard_linked_tracked_files() {
        let fixture = Fixture::new();
        let alias = fixture.root.join("shared-alias.txt");
        fs::hard_link(fixture.worktree.join("README.md"), &alias).expect("external hard link");

        let outcome = fixture.verified().await.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fs::read_to_string(&alias).expect("alias"), "initial\n");
        assert_eq!(fixture.private_folders(), 0);

        fs::remove_file(&alias).expect("remove external alias");
        fs::write(fixture.repo.join("COPY.md"), "initial\n").expect("second tracked file");
        fixture.git(&["add", "COPY.md"]);
        fixture.git(&["commit", "-m", "second"]);
        let head_out = crate::git_env::git_std_command()
            .arg("-C")
            .arg(&fixture.repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("repo HEAD");
        assert!(head_out.status.success(), "{head_out:?}");
        let new_head = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
        let path = fixture.worktree.to_str().expect("utf8 path");
        fixture.git(&["-C", path, "checkout", "--detach", &new_head]);
        fs::remove_file(fixture.worktree.join("COPY.md")).expect("replace copy with link");
        fs::hard_link(
            fixture.worktree.join("README.md"),
            fixture.worktree.join("COPY.md"),
        )
        .expect("internal hard link");

        let outcome = fixture.verified().await.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("README.md").exists());
        assert!(fixture.worktree.join("COPY.md").exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_worktree_with_open_file_handle() {
        use std::io::Write;

        let fixture = Fixture::new();
        let mut handle = OpenOptions::new()
            .read(true)
            .write(true)
            .open(fixture.worktree.join("README.md"))
            .expect("open writable handle");

        let outcome = fixture.verified().await.remove().await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
        handle.seek(SeekFrom::Start(0)).expect("seek");
        handle.write_all(b"written!\n").expect("late write");
        handle.sync_all().expect("sync");
        drop(handle);
        assert_eq!(
            fs::read_to_string(fixture.worktree.join("README.md")).expect("read written"),
            "written!\n"
        );
    }

    #[tokio::test]
    async fn worktree_retirement_recovers_late_write_between_final_check_and_unlink() {
        use std::io::Write;

        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let private = moved.private.path().to_path_buf();
        let snapshot = moved.tracked_files().await.expect("clean files");

        let emptied = tokio::task::spawn_blocking(move || {
            let hook = |path: &Path| {
                if path.file_name() == Some(OsStr::new("README.md")) {
                    let modified = fs::metadata(path)
                        .and_then(|meta| meta.modified())
                        .expect("mtime");
                    let mut writer = OpenOptions::new()
                        .write(true)
                        .open(path)
                        .expect("open writer");
                    writer
                        .write_all(b"changed\n")
                        .expect("late same-size write");
                    writer.sync_all().expect("sync");
                    writer.set_modified(modified).expect("restore mtime");
                }
            };
            moved.empty_folder(&snapshot, Some(&hook))
        })
        .await
        .expect("empty task");

        let Emptied::Stranded(reason) = emptied else {
            panic!("late write before unlink must strand and recover");
        };
        assert!(reason.contains("recovered"), "{reason}");
        let recovered = private.join("recovered/README.md");
        assert!(
            recovered.is_file(),
            "recovered file must exist at {}",
            recovered.display()
        );
        assert_eq!(
            fs::read_to_string(&recovered).expect("recovered content"),
            "changed\n"
        );
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_late_changes_in_the_real_git_index() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let admin = moved.admin.path().to_path_buf();
        let snapshot = moved.tracked_files().await.expect("clean files");

        let rm_out = crate::git_env::git_std_command()
            .env("GIT_DIR", &admin)
            .env("GIT_WORK_TREE", &moved.path)
            .args(["rm", "--cached", "README.md"])
            .output()
            .expect("late index change");
        assert!(rm_out.status.success(), "{rm_out:?}");

        let outcome = moved.remove_tracked(snapshot).await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("README.md").exists());
        assert!(registered_admin(&fixture.worktree).is_some());
        assert_eq!(fixture.private_folders(), 0);
        let diff_out = crate::git_env::git_std_command()
            .arg("-C")
            .arg(&fixture.worktree)
            .args(["diff", "--cached", "--name-only"])
            .output()
            .expect("staged diff");
        assert_eq!(
            String::from_utf8_lossy(&diff_out.stdout).trim(),
            "README.md"
        );
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_late_index_lock_and_head_change() {
        let fixture = Fixture::new();
        let moved = fixture.moved().await;
        let admin = moved.admin.path().to_path_buf();
        let snapshot = moved.tracked_files().await.expect("clean files");
        fs::write(admin.join("index.lock"), "busy").expect("late lock");

        let outcome = moved.remove_tracked(snapshot).await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("README.md").exists());
        assert!(admin.join("index.lock").exists());
        assert_eq!(fixture.private_folders(), 0);

        fs::remove_file(admin.join("index.lock")).expect("remove lock");
        let moved = fixture.moved().await;
        let admin = moved.admin.path().to_path_buf();
        let snapshot = moved.tracked_files().await.expect("clean files");
        let commit_out = crate::git_env::git_std_command()
            .env("GIT_DIR", &admin)
            .env("GIT_WORK_TREE", &moved.path)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--allow-empty",
                "-m",
                "late",
            ])
            .output()
            .expect("late commit");
        assert!(commit_out.status.success(), "{commit_out:?}");

        let outcome = moved.remove_tracked(snapshot).await;

        assert_eq!(outcome.status, "kept_changes", "{outcome:?}");
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);
    }

    #[tokio::test]
    async fn worktree_retirement_keeps_worktree_while_workspace_write_lease_is_held() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        let lease =
            crate::workspace_isolation::acquire_workspace_write_lease(&fixture.worktree).await;

        let blocked = fixture
            .cleanup_for(&db, &session_id)
            .begin(None)
            .await
            .expect("cleanup while leased");
        assert_eq!(
            blocked.outcome.status, "kept_changes",
            "{:?}",
            blocked.outcome
        );
        assert!(blocked.session.is_none());
        assert!(fixture.worktree.join("README.md").exists());
        assert_eq!(fixture.private_folders(), 0);

        drop(lease);
        let finished = fixture
            .cleanup_for(&db, &session_id)
            .begin(None)
            .await
            .expect("cleanup after lease release");
        assert!(finished.outcome.is_removed(), "{:?}", finished.outcome);
        assert!(!fixture.worktree.exists());
    }

    #[tokio::test]
    async fn worktree_retirement_manual_refuses_open_terminal_without_killing_it() {
        let fixture = Fixture::new();
        let (_, db, session_id) = fixture.session_cleanup();
        let session = db.get_session(&session_id).expect("session");
        let project_id = session.project_id.expect("project id");
        let wt_path = session.worktree_path.expect("worktree path");
        let fp = db
            .get_session_worktree_identity(&session_id, &wt_path)
            .expect("identity query")
            .expect("registered identity");
        let expected_fp = af_desk_db::worktree_claims::expected_worktree_fingerprint(
            &session_id,
            &project_id,
            &wt_path,
            &fp,
        )
        .expect("expected fp");
        let realtime = Arc::new(Batch4State::default());
        let (entry, _state) = terminal(Some(session_id.clone()));
        assert!(
            realtime
                .pty_sessions
                .insert_entry("pty-manual".to_string(), entry)
                .is_ok()
        );
        let result = SessionWorktreeCleanup {
            db: Arc::clone(&db),
            realtime: Some(Arc::clone(&realtime)),
            session_id: session_id.clone(),
            worktree_path: wt_path,
            intent: SessionCleanupIntent::Manual {
                project_id,
                expected_fingerprint: expected_fp,
            },
            retirement: WorktreeRetirement {
                approved_repo_root: Some(fixture.repo.clone()),
                probe: WorktreeIdentity::capture(&fixture.worktree),
                lsp_manager: None,
            },
        }
        .begin(None)
        .await
        .expect("manual cleanup task");
        assert_eq!(result.outcome.reason, Some("open_terminal"));
        assert_eq!(
            result.outcome.manual_error_spec(),
            (http::StatusCode::CONFLICT, "worktree_open_terminal")
        );
        assert!(fixture.worktree.join("README.md").exists());
        assert!(realtime.pty_sessions.has_live_terminal(&session_id));
        assert!(
            db.get_session(&session_id)
                .expect("session after refuse")
                .worktree_removed_at
                .is_none()
        );
    }

    #[test]
    fn worktree_retirement_manual_error_spec_maps_rejection_codes() {
        for (reason, expected_status, expected_code) in [
            (
                "open_handles",
                http::StatusCode::CONFLICT,
                "worktree_open_handles",
            ),
            (
                "unapproved_repository",
                http::StatusCode::CONFLICT,
                "worktree_unapproved_repository",
            ),
            (
                "unsafe_worktree",
                http::StatusCode::CONFLICT,
                "worktree_unsafe",
            ),
            (
                "git_locked",
                http::StatusCode::CONFLICT,
                "worktree_git_locked",
            ),
            (
                "dirty_files",
                http::StatusCode::CONFLICT,
                "worktree_dirty_files",
            ),
            (
                "ignored_files",
                http::StatusCode::CONFLICT,
                "worktree_ignored_files",
            ),
            ("missing", http::StatusCode::NOT_FOUND, "worktree_missing"),
            (
                "already_removed",
                http::StatusCode::CONFLICT,
                "worktree_removed",
            ),
            (
                "inspection_failed",
                http::StatusCode::SERVICE_UNAVAILABLE,
                "worktree_inspection_failed",
            ),
        ] {
            let outcome = WorktreeRemovalOutcome::kept_with_reason(reason, "blocked");
            assert_eq!(
                outcome.manual_error_spec(),
                (expected_status, expected_code),
                "reason={reason}"
            );
        }
    }

    #[test]
    fn worktree_retirement_lsof_parser_fails_closed_when_own_fds_are_missing() {
        let allowed: HashSet<RawFd> = [3, 4].into_iter().collect();
        assert!(parse_lsof_open_handles(b"", 100, &allowed).is_err());
        assert!(parse_lsof_open_handles(b"p100\nf3\n", 100, &allowed).is_err());
        assert_eq!(
            parse_lsof_open_handles(b"p100\nf3\nf4\n", 100, &allowed),
            Ok(false)
        );
        assert_eq!(
            parse_lsof_open_handles(b"p100\nf3\nf4\nf5\n", 100, &allowed),
            Ok(true)
        );
        assert_eq!(
            parse_lsof_open_handles(b"p100\nf3\nf4\np200\nf3\n", 100, &allowed),
            Ok(true)
        );
        assert_eq!(
            parse_lsof_open_handles(b"p100\nf3\nf4\nftxt\n", 100, &allowed),
            Ok(true)
        );
    }

    #[test]
    fn worktree_retirement_proc_maps_parser_detects_mapped_inodes() {
        let dev = linux_makedev(0x08, 0x01);
        let targets: HashSet<(u64, u64)> = [(dev, 123456)].into_iter().collect();
        let clean = "7f0000-7f1000 r-xp 00000000 00:00 0 [vdso]\n\
                     7f2000-7f3000 rw-p 00000000 08:01 999999 /tmp/other\n";
        assert!(!parse_proc_maps_has_mapped_inode(clean, &targets));
        let mapped = "7f0000-7f1000 r-xp 00000000 00:00 0 [vdso]\n\
                      7f2000-7f3000 rw-s 00000000 08:01 123456 /tmp/wt/README.md (deleted)\n";
        assert!(parse_proc_maps_has_mapped_inode(mapped, &targets));
        let btrfs_subvol = "7f2000-7f3000 rw-s 00000000 00:2a 123456 /tmp/wt/README.md\n";
        assert!(parse_proc_maps_has_mapped_inode(btrfs_subvol, &targets));
    }
}
