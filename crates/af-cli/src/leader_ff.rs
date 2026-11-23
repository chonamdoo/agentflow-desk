//! `policy.leader_ff: on_done` (design §7.4, R13 D-M6; §32.x `feat/1b-multi`
//! 3) — the single leader fast-forward of INV-3 ("DONE 후 단일 ff").
//!
//! Called by the `done` transition under the run's ledger lock, right
//! before `run.done` (a `leader_ff.skipped` after the terminal record would
//! un-end the run). The leader branch moves only by an old-OID CAS
//! (`update-ref <b> <sha> <base>`) while the branch is still the run's
//! `integration_base_oid` and `base..sha` carries no commit another run's
//! int branch reaches; the index and working tree follow with a two-tree
//! `read-tree -m -u`, and when git refuses (user bytes in the way) the ref
//! is CAS'd back. The Decision never depends on the outcome: the run is DONE
//! either way (`next()` does not read the policy key).

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use af_core::ledger::Record;
use af_core::policy::LeaderFf;
use af_core::record::{LeaderFfSkipReason, Payload};

use crate::gitctl::{Ctl, Mode};

const ROLLBACK_MUTATE_HEADROOM: Duration = Duration::from_secs(2);

/// What the done transition did with the leader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `policy.leader_ff` is `never` (or absent): nothing was tried.
    Off,
    FastForwarded,
    Skipped(LeaderFfSkipReason),
    /// No installation or pinned git: nothing was tried (never recorded).
    ControlUnavailable,
}

impl Outcome {
    /// `continue`'s `observed.leader_ff` value (`None` = not reported).
    pub fn observed(self) -> Option<String> {
        match self {
            Outcome::Off => None,
            Outcome::FastForwarded => Some("fast_forwarded".to_owned()),
            Outcome::ControlUnavailable => Some("control_unavailable".to_owned()),
            Outcome::Skipped(reason) => Some(format!(
                "skipped:{}",
                serde_json::to_value(reason)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default()
            )),
        }
    }
}

fn pinned(records: &[Record]) -> LeaderFf {
    records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::PolicyPinned(limits) => limits.leader_ff,
            _ => None,
        })
        .unwrap_or_default()
}

fn base_of(records: &[Record]) -> Option<String> {
    records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => Some(c.integration_base_oid.clone()),
        _ => None,
    })
}

fn is_false(b: &bool) -> bool {
    !*b
}

mod pending_io {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use rustix::fs::{
        AtFlags, FileType, Mode, OFlags, fstat, fsync, openat, renameat, statat, unlinkat,
    };

    use crate::store::{arm_cleanup_sync, check_cleanup_deadline, finish_cleanup_sync};

    pub const PENDING_FILE: &str = "leader_ff.pending";
    pub const PENDING_SYNC: &str = "leader_ff.cleanup-sync.pending";
    const MAX_PENDING_BYTES: usize = 64 * 1024;
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    pub struct PendingLeaderFf {
        pub schema: u32,
        pub branch: String,
        pub base: String,
        pub sha: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub tx: Option<String>,
        #[serde(default, skip_serializing_if = "super::is_false")]
        pub must_rollback: bool,
    }

    #[derive(Debug)]
    pub enum ReadPending {
        Absent,
        Valid(PendingLeaderFf),
        Corrupt(String),
        Io(io::Error),
    }

    pub fn new_tx_id() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let pid = std::process::id();
        let start = af_sandbox::supervise::start_time_of(pid).unwrap_or(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        format!("{nanos}.{pid}.{start}.{seq}")
    }

    pub fn open_run_dir_nofollow(run_dir: &Path) -> io::Result<OwnedFd> {
        rustix::fs::open(run_dir, DIR_FLAGS, Mode::empty()).map_err(io::Error::from)
    }

    pub fn write_atomic(run_dir: &Path, pending: &PendingLeaderFf) -> Result<(), String> {
        let dir_fd = open_run_dir_nofollow(run_dir).map_err(|e| format!("open run dir: {e}"))?;
        let mut bytes = serde_json::to_vec(pending).map_err(|e| format!("encode pending: {e}"))?;
        bytes.push(b'\n');
        let pid = std::process::id();
        let start = af_sandbox::supervise::start_time_of(pid).unwrap_or(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = format!(".{PENDING_FILE}.{pid}.{start}.{seq}.tmp");
        let fd = openat(
            &dir_fd,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|e| format!("create {tmp}: {e}"))?;
        let res = (|| -> io::Result<()> {
            let mut f = File::from(fd);
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            renameat(&dir_fd, tmp.as_str(), &dir_fd, PENDING_FILE)?;
            fsync(&dir_fd)?;
            Ok(())
        })();
        if let Err(e) = res {
            let _ = unlinkat(&dir_fd, tmp.as_str(), AtFlags::empty());
            return Err(format!("write {PENDING_FILE}: {e}"));
        }
        Ok(())
    }

    pub fn exists_in(dir_fd: &OwnedFd) -> io::Result<bool> {
        match statat(dir_fd, PENDING_FILE, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => {
                if !FileType::from_raw_mode(st.st_mode).is_file() {
                    return Err(io::Error::other(format!(
                        "{PENDING_FILE} is not a regular file"
                    )));
                }
                Ok(true)
            }
            Err(rustix::io::Errno::NOENT) => Ok(false),
            Err(e) => Err(io::Error::from(e)),
        }
    }

    pub fn finish_pending_sync(dir_fd: &OwnedFd, deadline: Option<Instant>) -> io::Result<()> {
        finish_cleanup_sync(
            dir_fd,
            PENDING_SYNC,
            || check_cleanup_deadline(deadline),
            || fsync(dir_fd).map_err(Into::into),
        )
    }

    fn before_mutation(dir_fd: &OwnedFd, deadline: Option<Instant>) -> io::Result<()> {
        if deadline.is_some() {
            arm_cleanup_sync(dir_fd, PENDING_SYNC, || check_cleanup_deadline(deadline))?;
        }
        check_cleanup_deadline(deadline)
    }

    fn after_mutation(dir_fd: &OwnedFd, deadline: Option<Instant>) -> io::Result<()> {
        if deadline.is_some() {
            finish_pending_sync(dir_fd, deadline)
        } else {
            fsync(dir_fd).map_err(Into::into)
        }
    }

    pub fn clear_in(dir_fd: &OwnedFd, deadline: Option<Instant>) -> io::Result<()> {
        before_mutation(dir_fd, deadline)?;
        match unlinkat(dir_fd, PENDING_FILE, AtFlags::empty()) {
            Ok(()) => {}
            Err(rustix::io::Errno::NOENT) => return finish_pending_sync(dir_fd, deadline),
            Err(e) => return Err(io::Error::from(e)),
        }
        after_mutation(dir_fd, deadline)
    }

    pub fn clear(run_dir: &Path) -> io::Result<()> {
        let dir_fd = match open_run_dir_nofollow(run_dir) {
            Ok(fd) => fd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        clear_in(&dir_fd, None)
    }

    pub fn read_state(dir_fd: &OwnedFd) -> ReadPending {
        match statat(dir_fd, PENDING_FILE, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => {
                if !FileType::from_raw_mode(st.st_mode).is_file() {
                    return ReadPending::Corrupt(format!("{PENDING_FILE} is not a regular file"));
                }
            }
            Err(rustix::io::Errno::NOENT) => return ReadPending::Absent,
            Err(e) => return ReadPending::Io(io::Error::from(e)),
        }
        let fd = match openat(
            dir_fd,
            PENDING_FILE,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return ReadPending::Absent,
            Err(rustix::io::Errno::LOOP | rustix::io::Errno::ISDIR) => {
                return ReadPending::Corrupt(format!("{PENDING_FILE} is not a regular file"));
            }
            Err(e) => return ReadPending::Io(io::Error::from(e)),
        };
        let st = match fstat(&fd) {
            Ok(st) => st,
            Err(e) => return ReadPending::Io(io::Error::from(e)),
        };
        if !FileType::from_raw_mode(st.st_mode).is_file() {
            return ReadPending::Corrupt(format!("{PENDING_FILE} is not a regular file"));
        }
        let mut bytes = Vec::new();
        if let Err(e) = File::from(fd)
            .take((MAX_PENDING_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
        {
            return ReadPending::Io(e);
        }
        if bytes.len() > MAX_PENDING_BYTES {
            return ReadPending::Corrupt(format!(
                "{PENDING_FILE} exceeds {MAX_PENDING_BYTES} bytes"
            ));
        }
        let p: PendingLeaderFf = match serde_json::from_slice(&bytes) {
            Ok(p) => p,
            Err(e) => return ReadPending::Corrupt(format!("parse {PENDING_FILE}: {e}")),
        };
        if p.schema != 1 || p.branch.is_empty() || p.base.is_empty() || p.sha.is_empty() {
            return ReadPending::Corrupt(format!("invalid {PENDING_FILE} schema/fields"));
        }
        ReadPending::Valid(p)
    }

    pub fn quarantine_corrupt_in(
        dir_fd: &OwnedFd,
        deadline: Option<Instant>,
    ) -> io::Result<String> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut qname = format!("{PENDING_FILE}.corrupt-{ts}");
        match statat(dir_fd, qname.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => {}
            _ => {
                let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
                qname = format!("{PENDING_FILE}.corrupt-{ts}-{}-{seq}", std::process::id());
            }
        }
        before_mutation(dir_fd, deadline)?;
        renameat(dir_fd, PENDING_FILE, dir_fd, qname.as_str()).map_err(io::Error::from)?;
        after_mutation(dir_fd, deadline)?;
        Ok(qname)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RollbackOutcome {
    Reverted,
    ExternalFastForward,
    NotMovedByUs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TxProof {
    Proven,
    NotOurs,
    Ambiguous(String),
}

/// Undo token returned when [`attempt_reversible`] moved the leader ref,
/// allowing `interp` to roll back the leader ref & worktree before releasing
/// `run.lock` if the subsequent `run.done` ledger commit fails or is superseded
/// by `abort.intent` (INV-3, `#51` B1).
pub struct FastForwardUndo {
    ctl: Ctl,
    leader: std::path::PathBuf,
    run_dir: Option<std::path::PathBuf>,
    branch: String,
    base: String,
    sha: String,
    tx: String,
}

fn has_mutate_headroom() -> bool {
    crate::gitctl::deadline_remaining().is_none_or(|rem| rem >= ROLLBACK_MUTATE_HEADROOM)
}

fn check_mutate_headroom(phase: &str) -> Result<(), String> {
    if !has_mutate_headroom() {
        return Err(format!(
            "insufficient budget headroom (<{}s) before leader_ff {phase}; keeping {}",
            ROLLBACK_MUTATE_HEADROOM.as_secs(),
            pending_io::PENDING_FILE
        ));
    }
    Ok(())
}

fn symbolic_head(ctl: &Ctl, leader: &Path) -> Result<Option<String>, String> {
    if crate::gitctl::deadline_expired() {
        return Err("deadline exceeded before symbolic-ref HEAD".to_owned());
    }
    match ctl.run(leader, Mode::Observe, &["symbolic-ref", "--quiet", "HEAD"]) {
        Ok((0, out, _)) => Ok(Some(String::from_utf8_lossy(&out).trim().to_owned())),
        Ok((1, _, _)) => Ok(None),
        Ok((_, _, err)) => Err(format!(
            "symbolic-ref HEAD failed: {}",
            String::from_utf8_lossy(&err).trim()
        )),
        Err(e) => Err(e.to_string()),
    }
}

fn expected_ff_reflog_msg(run: &str, tx: Option<&str>) -> String {
    match tx {
        Some(tx) => format!("agent-flow: leader_ff {run} tx:{tx}"),
        None => format!("agent-flow: leader_ff {run}"),
    }
}

fn branch_reflog_proves_ff(
    ctl: &Ctl,
    leader: &Path,
    branch: &str,
    run: &str,
    sha: &str,
    tx: Option<&str>,
    top_only: bool,
) -> TxProof {
    let limit = if top_only { "2" } else { "32" };
    let out = match ctl.run(
        leader,
        Mode::Observe,
        &["log", "-g", "-n", limit, "--format=%H%x00%gs", branch, "--"],
    ) {
        Ok((0, out, _)) => out,
        Ok((code, _, err)) => {
            return TxProof::Ambiguous(format!(
                "git log -g {branch} exited {code}: {}",
                String::from_utf8_lossy(&err).trim()
            ));
        }
        Err(e) => return TxProof::Ambiguous(e.to_string()),
    };
    let lines: Vec<&[u8]> = out
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return TxProof::Ambiguous(format!("empty reflog for {branch}"));
    }
    let needle = expected_ff_reflog_msg(run, tx);
    let matches_entry = |line: &[u8]| -> bool {
        let Some(sep) = line.iter().position(|b| *b == 0) else {
            return false;
        };
        let oid = &line[..sep];
        let gs = &line[sep + 1..];
        oid == sha.as_bytes() && gs == needle.as_bytes()
    };
    if top_only {
        if matches_entry(lines[0]) {
            TxProof::Proven
        } else {
            TxProof::NotOurs
        }
    } else if tx.is_some() {
        if lines.iter().any(|l| matches_entry(l)) {
            TxProof::Proven
        } else {
            TxProof::NotOurs
        }
    } else {
        TxProof::Ambiguous("legacy leader_ff.pending without tx id".to_owned())
    }
}

#[allow(clippy::too_many_arguments)]
fn rollback_checked(
    ctl: &Ctl,
    leader: &Path,
    run: &str,
    branch: &str,
    base: &str,
    sha: &str,
    tx: Option<&str>,
    reason: &str,
) -> Result<RollbackOutcome, String> {
    if crate::gitctl::deadline_expired() {
        return Err("deadline exceeded before leader_ff rollback".to_owned());
    }
    let head = symbolic_head(ctl, leader)?;
    let cur = ctl
        .commit_of(leader, branch)
        .map_err(|e| format!("inspect leader branch {branch}: {e}"))?;
    match cur.as_deref() {
        Some(c) if c == sha => {
            match branch_reflog_proves_ff(ctl, leader, branch, run, sha, tx, true) {
                TxProof::Proven => {}
                TxProof::NotOurs => {
                    return Ok(RollbackOutcome::ExternalFastForward);
                }
                TxProof::Ambiguous(why) => {
                    return Err(format!(
                        "cannot verify leader_ff CAS ownership on {branch} ({why}); keeping {}",
                        pending_io::PENDING_FILE
                    ));
                }
            }
            if head.as_deref() != Some(branch) {
                return Err(format!(
                    "leader HEAD ({}) does not match pending branch {branch}; keeping {}",
                    head.as_deref().unwrap_or("detached"),
                    pending_io::PENDING_FILE
                ));
            }
            if !tree_at(ctl, leader, sha, base) {
                if !leader_follows(ctl, leader, sha, base) {
                    return Err(format!(
                        "leader worktree/index conflicts or has user/ignored bytes before leader_ff read-tree rollback; keeping {}",
                        pending_io::PENDING_FILE
                    ));
                }
                check_mutate_headroom("read-tree rollback")?;
                let _ = ctl.run(leader, Mode::Mutate, &["update-index", "-q", "--refresh"]);
                match ctl.run(leader, Mode::Mutate, &["read-tree", "-m", "-u", sha, base]) {
                    Ok((0, _, _)) => {}
                    Ok((_, _, err)) => {
                        return Err(format!(
                            "leader_ff rollback read-tree failed (keeping {}): {}",
                            pending_io::PENDING_FILE,
                            String::from_utf8_lossy(&err).trim()
                        ));
                    }
                    Err(e) => return Err(format!("leader_ff rollback read-tree failed: {e}")),
                }
                if !tree_at(ctl, leader, sha, base) {
                    return Err(format!(
                        "leader worktree/index still differs from base after read-tree rollback; keeping {}",
                        pending_io::PENDING_FILE
                    ));
                }
            }
            check_mutate_headroom("update-ref rollback")?;
            let msg = format!("agent-flow: leader_ff {run} rollback ({reason})");
            let upd = ctl.mutate(
                leader,
                &[
                    "-c",
                    "core.logAllRefUpdates=always",
                    "update-ref",
                    "-m",
                    &msg,
                    branch,
                    base,
                    sha,
                ],
            );
            let after = ctl
                .commit_of(leader, branch)
                .map_err(|e| format!("re-inspect leader branch {branch}: {e}"))?;
            if upd.is_err() || after.as_deref() != Some(base) {
                if after.as_deref() == Some(sha)
                    && has_mutate_headroom()
                    && leader_follows(ctl, leader, base, sha)
                {
                    let _ = ctl.run(leader, Mode::Mutate, &["read-tree", "-m", "-u", base, sha]);
                }
                return Err(format!(
                    "leader_ff CAS rollback failed on {branch}; keeping {}",
                    pending_io::PENDING_FILE
                ));
            }
            if !tree_at(ctl, leader, sha, base) {
                return Err(format!(
                    "leader worktree/index changed during rollback; keeping {}",
                    pending_io::PENDING_FILE
                ));
            }
            Ok(RollbackOutcome::Reverted)
        }
        Some(c) if c == base => {
            if tree_at(ctl, leader, sha, base) {
                return Ok(RollbackOutcome::Reverted);
            }
            match branch_reflog_proves_ff(ctl, leader, branch, run, sha, tx, false) {
                TxProof::Proven => {}
                TxProof::NotOurs => {
                    return Ok(RollbackOutcome::NotMovedByUs);
                }
                TxProof::Ambiguous(why) => {
                    return Err(format!(
                        "cannot verify whether leader_ff moved {branch} before crash ({why}); keeping {}",
                        pending_io::PENDING_FILE
                    ));
                }
            }
            if head.as_deref() != Some(branch) {
                return Err(format!(
                    "leader HEAD ({}) does not match pending branch {branch} for tree recovery; keeping {}",
                    head.as_deref().unwrap_or("detached"),
                    pending_io::PENDING_FILE
                ));
            }
            if !leader_follows(ctl, leader, sha, base) {
                return Err(format!(
                    "leader worktree/index conflicts or has user/ignored bytes before leader_ff tree recovery; keeping {}",
                    pending_io::PENDING_FILE
                ));
            }
            check_mutate_headroom("tree recovery")?;
            let _ = ctl.run(leader, Mode::Mutate, &["update-index", "-q", "--refresh"]);
            match ctl.run(leader, Mode::Mutate, &["read-tree", "-m", "-u", sha, base]) {
                Ok((0, _, _)) => {}
                Ok((_, _, err)) => {
                    return Err(format!(
                        "leader_ff tree recovery failed (keeping {}): {}",
                        pending_io::PENDING_FILE,
                        String::from_utf8_lossy(&err).trim()
                    ));
                }
                Err(e) => return Err(format!("leader_ff tree recovery failed: {e}")),
            }
            if !tree_at(ctl, leader, sha, base) {
                return Err(format!(
                    "leader worktree/index still differs from base after recovery; keeping {}",
                    pending_io::PENDING_FILE
                ));
            }
            Ok(RollbackOutcome::Reverted)
        }
        other => Err(format!(
            "leader branch {branch} moved externally ({}); keeping {}",
            other.unwrap_or("missing"),
            pending_io::PENDING_FILE
        )),
    }
}

impl FastForwardUndo {
    pub fn rollback(self, run: &str) -> Result<(), String> {
        rollback_checked(
            &self.ctl,
            &self.leader,
            run,
            &self.branch,
            &self.base,
            &self.sha,
            Some(&self.tx),
            "run.done failed",
        )?;
        if let Some(ref rd) = self.run_dir {
            pending_io::clear(rd)
                .map_err(|e| format!("clear {}: {e}", pending_io::PENDING_FILE))?;
        }
        Ok(())
    }
}

/// Return true if `<run_dir>/leader_ff.pending` exists (Fails closed on non-regular/IO error).
pub fn has_pending_in_run_dir(run_dir: &Path) -> std::io::Result<bool> {
    let dir_fd = match pending_io::open_run_dir_nofollow(run_dir) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    Ok(
        crate::store::cleanup_sync_pending(&dir_fd, pending_io::PENDING_SYNC)?
            || pending_io::exists_in(&dir_fd)?,
    )
}

/// Remove `<run_dir>/leader_ff.pending` after `run.done` has committed cleanly.
pub fn clear_pending_in_run_dir(run_dir: &Path) -> std::io::Result<()> {
    pending_io::clear(run_dir)
}

/// Recover or clear any `<common>/agent-flow/runs/<run>/leader_ff.pending` under `run.lock`
/// with an optional overall budget deadline (`#51` B1, CONTRACTS §0 / §2.3 / §3.5 / INV-3).
fn reconcile_pending_with_ctl(
    common: &Path,
    run: &str,
    run_done_present: bool,
    deadline: Option<Instant>,
    ctl_override: Option<(&Ctl, &Path)>,
) -> Result<(), String> {
    let _gd = deadline.map(crate::gitctl::DeadlineGuard::enter);
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let dir_fd = match pending_io::open_run_dir_nofollow(&run_dir) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("open run dir: {e}")),
    };
    pending_io::finish_pending_sync(&dir_fd, deadline)
        .map_err(|e| format!("sync {}: {e}", pending_io::PENDING_FILE))?;
    let pending = match pending_io::read_state(&dir_fd) {
        pending_io::ReadPending::Absent => return Ok(()),
        pending_io::ReadPending::Corrupt(why) => {
            let qname = pending_io::quarantine_corrupt_in(&dir_fd, deadline)
                .map_err(|e| format!("quarantine corrupt {}: {e}", pending_io::PENDING_FILE))?;
            eprintln!(
                "af: quarantined corrupt {} as {qname}: {why}",
                pending_io::PENDING_FILE
            );
            return Ok(());
        }
        pending_io::ReadPending::Io(e) => {
            return Err(format!("read {}: {e}", pending_io::PENDING_FILE));
        }
        pending_io::ReadPending::Valid(p) => p,
    };
    if run_done_present && !pending.must_rollback {
        crate::store::check_cleanup_deadline(deadline).map_err(|e| e.to_string())?;
        rustix::fs::fsync(&dir_fd).map_err(|e| {
            format!(
                "fsync run dir before clearing {}: {e}",
                pending_io::PENDING_FILE
            )
        })?;
        return pending_io::clear_in(&dir_fd, deadline)
            .map_err(|e| format!("clear {}: {e}", pending_io::PENDING_FILE));
    }
    let resolved;
    let (ctl, leader) = match ctl_override {
        Some((ctl, leader)) => (ctl, leader),
        None => {
            let Some(leader) = af_install::target::leader_of(common) else {
                return Err("leader_of unavailable for leader_ff rollback".to_owned());
            };
            let Some(ctl) = crate::lifecycle::ctl(common) else {
                return Err("git control unavailable for leader_ff rollback".to_owned());
            };
            resolved = (ctl, leader);
            (&resolved.0, resolved.1.as_path())
        }
    };
    rollback_checked(
        ctl,
        leader,
        run,
        &pending.branch,
        &pending.base,
        &pending.sha,
        pending.tx.as_deref(),
        "interrupted before run.done",
    )?;
    pending_io::clear_in(&dir_fd, deadline)
        .map_err(|e| format!("clear {}: {e}", pending_io::PENDING_FILE))
}

pub fn reconcile_pending_for_run_until(
    common: &Path,
    run: &str,
    run_done_present: bool,
    deadline: Option<Instant>,
) -> Result<(), String> {
    reconcile_pending_with_ctl(common, run, run_done_present, deadline, None)
}

/// Recover or clear any `<common>/agent-flow/runs/<run>/leader_ff.pending` under `run.lock`.
pub fn reconcile_pending_for_run(
    common: &Path,
    run: &str,
    run_done_present: bool,
) -> Result<(), String> {
    reconcile_pending_for_run_until(common, run, run_done_present, None)
}

/// Try the fast-forward for the run whose runtime directory is `root`
/// (`<common>/agent-flow/runs/<run>`) to the done `sha`, persisting `leader_ff.pending`
/// BEFORE updating the leader ref and returning an undo handle if this call moved
/// the leader branch from `base` to `sha`.
pub fn attempt_reversible(
    records: &[Record],
    root: &Path,
    run: &str,
    sha: &str,
) -> (Outcome, Option<FastForwardUndo>) {
    if pinned(records) != LeaderFf::OnDone {
        return (Outcome::Off, None);
    }
    let Some(common) = root.ancestors().nth(3) else {
        return (Outcome::ControlUnavailable, None);
    };
    let (Some(leader), Some(af_install::kitjson::Installed::Present(record))) = (
        af_install::target::leader_of(common),
        af_install::self_installation(),
    ) else {
        return (Outcome::ControlUnavailable, None);
    };
    let Some(ctl) = Ctl::from_record(&record, common) else {
        return (Outcome::ControlUnavailable, None);
    };
    let Some(base) = base_of(records) else {
        return (Outcome::Skipped(LeaderFfSkipReason::LeaderMoved), None);
    };
    fast_forward_reversible(ctl, leader, Some(root), run, &base, sha)
}

/// Try the fast-forward for the run whose runtime directory is `root`
/// (`<common>/agent-flow/runs/<run>`) to the done `sha`.
#[allow(dead_code)]
pub fn attempt(records: &[Record], root: &Path, run: &str, sha: &str) -> Outcome {
    attempt_reversible(records, root, run, sha).0
}

fn count(ctl: &Ctl, leader: &Path, args: &[&str]) -> Option<u64> {
    let out = ctl.observe(leader, args).ok()?;
    String::from_utf8_lossy(&out).trim().parse().ok()
}

/// The fast-forward itself (§32.x `feat/1b-multi` 3 steps (1)–(6)).
#[allow(dead_code)]
pub fn fast_forward(ctl: &Ctl, leader: &Path, run: &str, base: &str, sha: &str) -> Outcome {
    fast_forward_inner(ctl, leader, None, run, base, sha).0
}

fn fast_forward_reversible(
    ctl: Ctl,
    leader: std::path::PathBuf,
    run_dir: Option<&Path>,
    run: &str,
    base: &str,
    sha: &str,
) -> (Outcome, Option<FastForwardUndo>) {
    let (outcome, moved) = fast_forward_inner(&ctl, &leader, run_dir, run, base, sha);
    let undo = moved.map(|(branch, tx)| FastForwardUndo {
        ctl,
        leader,
        run_dir: run_dir.map(Path::to_path_buf),
        branch,
        base: base.to_owned(),
        sha: sha.to_owned(),
        tx,
    });
    (outcome, undo)
}

fn finish_forward_tree_after_cas(
    ctl: &Ctl,
    leader: &Path,
    run_dir: Option<&Path>,
    run: &str,
    pending: &pending_io::PendingLeaderFf,
) -> (Outcome, Option<(String, String)>) {
    let branch = pending.branch.as_str();
    let base = pending.base.as_str();
    let sha = pending.sha.as_str();
    let tx = pending.tx.as_deref().unwrap_or("");
    // (6) the index and working tree follow; git refuses to touch user bytes.
    match ctl.run(leader, Mode::Mutate, &["read-tree", "-m", "-u", base, sha]) {
        Ok((0, _, _)) => (
            Outcome::FastForwarded,
            Some((branch.to_owned(), tx.to_owned())),
        ),
        _ => {
            let back = format!("agent-flow: leader_ff {run} undone (leader_dirty)");
            let back_res = ctl.mutate(
                leader,
                &[
                    "-c",
                    "core.logAllRefUpdates=always",
                    "update-ref",
                    "-m",
                    &back,
                    branch,
                    base,
                    sha,
                ],
            );
            let after = ctl.commit_of(leader, branch).ok().flatten();
            let ref_reverted = back_res.is_ok() || after.as_deref() == Some(base);
            if let Some(rdir) = run_dir {
                if ref_reverted && !tree_at(ctl, leader, base, sha) {
                    let _ = pending_io::clear(rdir);
                } else if after.as_deref() == Some(sha) {
                    let mut rollback_marker = pending.clone();
                    rollback_marker.must_rollback = true;
                    let _ = pending_io::write_atomic(rdir, &rollback_marker);
                }
            }
            (Outcome::Skipped(LeaderFfSkipReason::LeaderDirty), None)
        }
    }
}

fn fast_forward_inner(
    ctl: &Ctl,
    leader: &Path,
    run_dir: Option<&Path>,
    run: &str,
    base: &str,
    sha: &str,
) -> (Outcome, Option<(String, String)>) {
    use LeaderFfSkipReason::*;
    // (1) the leader HEAD must be a branch.
    let Ok(head) = ctl.observe(leader, &["symbolic-ref", "-q", "HEAD"]) else {
        return (Outcome::Skipped(DetachedHead), None);
    };
    let branch = String::from_utf8_lossy(&head).trim().to_owned();
    if !branch.starts_with("refs/heads/") {
        return (Outcome::Skipped(DetachedHead), None);
    }
    let Ok(Some(now)) = ctl.commit_of(leader, &branch) else {
        return (Outcome::Skipped(LeaderMoved), None);
    };
    // (2) when the branch already points to `sha`, only treat it as ours if
    // our run holds a matching `leader_ff.pending` marker AND reflog proves our tx,
    // or in non-run-dir unit calls where the tree is already at `sha`.
    if now == sha {
        if let Some(rdir) = run_dir {
            let pending = pending_io::open_run_dir_nofollow(rdir).ok().and_then(|fd| {
                match pending_io::read_state(&fd) {
                    pending_io::ReadPending::Valid(p) => Some(p),
                    _ => None,
                }
            });
            let Some(p) = pending else {
                return (Outcome::Skipped(LeaderMoved), None);
            };
            let matches_marker = p.branch == branch && p.base == base && p.sha == sha;
            let proven = matches_marker
                && matches!(
                    branch_reflog_proves_ff(ctl, leader, &branch, run, sha, p.tx.as_deref(), true),
                    TxProof::Proven
                );
            if !proven {
                return (Outcome::Skipped(LeaderMoved), None);
            }
            let tx = p.tx.clone().unwrap_or_else(pending_io::new_tx_id);
            if tree_at(ctl, leader, base, sha) {
                return (Outcome::FastForwarded, Some((branch, tx)));
            }
            if !leader_follows(ctl, leader, base, sha) {
                return (Outcome::Skipped(LeaderDirty), None);
            }
            return match ctl.run(leader, Mode::Mutate, &["read-tree", "-m", "-u", base, sha]) {
                Ok((0, _, _)) if tree_at(ctl, leader, base, sha) => {
                    (Outcome::FastForwarded, Some((branch, tx)))
                }
                _ => {
                    if rollback_checked(
                        ctl,
                        leader,
                        run,
                        &branch,
                        base,
                        sha,
                        p.tx.as_deref(),
                        "undone (leader_dirty)",
                    )
                    .is_ok()
                    {
                        let _ = pending_io::clear(rdir);
                    } else {
                        let _ = pending_io::write_atomic(
                            rdir,
                            &pending_io::PendingLeaderFf {
                                schema: 1,
                                branch: branch.clone(),
                                base: base.to_owned(),
                                sha: sha.to_owned(),
                                tx: p.tx.clone(),
                                must_rollback: true,
                            },
                        );
                    }
                    (Outcome::Skipped(LeaderDirty), None)
                }
            };
        }
        return if tree_at(ctl, leader, base, sha) {
            (Outcome::FastForwarded, None)
        } else {
            (Outcome::Skipped(LeaderMoved), None)
        };
    }
    // (3) the leader is still where the run started.
    if now != base {
        return (Outcome::Skipped(LeaderMoved), None);
    }
    if !ctl.is_ancestor(leader, base, sha).unwrap_or(false) {
        return (Outcome::Skipped(LeaderMoved), None);
    }
    // (4) no other run's commits in base..sha.
    let own = format!("refs/heads/int-{run}");
    let others = ctl
        .observe(
            leader,
            &["for-each-ref", "--format=%(refname)", "refs/heads/int-*"],
        )
        .map(|o| {
            String::from_utf8_lossy(&o)
                .lines()
                .filter(|r| *r != own)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
    let Ok(others) = others else {
        return (Outcome::Skipped(OtherRunCommits), None);
    };
    let range = format!("^{base}");
    let Some(all) = count(ctl, leader, &["rev-list", "--count", sha, &range]) else {
        return (Outcome::Skipped(OtherRunCommits), None);
    };
    for other in &others {
        let without = format!("^{other}");
        match count(ctl, leader, &["rev-list", "--count", sha, &range, &without]) {
            Some(n) if n == all => {}
            _ => return (Outcome::Skipped(OtherRunCommits), None),
        }
    }
    // (6′) before the CAS: the paths the ff changes must hold the base
    // bytes in the leader (index and working tree), and an added path
    // must not exist at all — an ignored or untracked user file is
    // user bytes too (git's two-tree read-tree may treat ignored files
    // as expendable).
    if !leader_follows(ctl, leader, base, sha) {
        return (Outcome::Skipped(LeaderDirty), None);
    }
    // Durable pending marker with unique tx id BEFORE mutating leader HEAD (`#51` B1, `#83` B3).
    let tx = pending_io::new_tx_id();
    let pending_marker = pending_io::PendingLeaderFf {
        schema: 1,
        branch: branch.clone(),
        base: base.to_owned(),
        sha: sha.to_owned(),
        tx: Some(tx.clone()),
        must_rollback: false,
    };
    if let Some(rdir) = run_dir
        && pending_io::write_atomic(rdir, &pending_marker).is_err()
    {
        return (Outcome::ControlUnavailable, None);
    }
    // (5) the CAS with explicit tx proof in reflog (`#83` B3).
    let message = expected_ff_reflog_msg(run, Some(&tx));
    if ctl
        .mutate(
            leader,
            &[
                "-c",
                "core.logAllRefUpdates=always",
                "update-ref",
                "-m",
                &message,
                &branch,
                sha,
                base,
            ],
        )
        .is_err()
    {
        // Re-inspect before touching leader_ff.pending: if outcome is ambiguous, preserve marker.
        let cur_after = ctl.commit_of(leader, &branch);
        let proof = branch_reflog_proves_ff(ctl, leader, &branch, run, sha, Some(&tx), true);
        match (cur_after, proof) {
            (Ok(Some(ref c)), TxProof::Proven) if c == sha => {
                return finish_forward_tree_after_cas(ctl, leader, run_dir, run, &pending_marker);
            }
            (Ok(Some(ref c)), TxProof::NotOurs) if c != sha => {
                if let Some(rdir) = run_dir {
                    let _ = pending_io::clear(rdir);
                }
                return (Outcome::Skipped(CasLost), None);
            }
            _ => {
                return (Outcome::ControlUnavailable, None);
            }
        }
    }
    finish_forward_tree_after_cas(ctl, leader, run_dir, run, &pending_marker)
}

fn raw_path_from_bytes(bytes: &[u8]) -> Option<&Path> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(Path::new(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes).ok().map(Path::new)
    }
}

fn path_or_ancestor_collision(leader: &Path, rel: &Path) -> bool {
    if !matches!(
        std::fs::symlink_metadata(leader.join(rel)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    ) {
        return true;
    }
    for anc in rel.ancestors().skip(1) {
        if anc.as_os_str().is_empty() {
            break;
        }
        match std::fs::symlink_metadata(leader.join(anc)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(m) if !m.file_type().is_symlink() && m.is_dir() => {}
            _ => return true,
        }
    }
    false
}

fn diff_name_status_z(ctl: &Ctl, leader: &Path, other: &str, expected: &str) -> Option<Vec<u8>> {
    ctl.observe(
        leader,
        &[
            "diff",
            "--no-renames",
            "--name-status",
            "-z",
            other,
            expected,
            "--",
        ],
    )
    .ok()
}

fn run_diff_quiet(ctl: &Ctl, leader: &Path, cached: bool, tree: &str, paths: &[&OsStr]) -> bool {
    if paths.is_empty() {
        return true;
    }
    let mut args: Vec<&OsStr> = Vec::with_capacity(paths.len() + 6);
    args.push(OsStr::new("diff"));
    if cached {
        args.push(OsStr::new("--cached"));
    }
    args.push(OsStr::new("--quiet"));
    args.push(OsStr::new("--no-ext-diff"));
    args.push(OsStr::new(tree));
    args.push(OsStr::new("--"));
    args.extend_from_slice(paths);
    matches!(ctl.run_os(leader, Mode::Observe, &args), Ok((0, _, _)))
}

/// Whether the leader's index and working tree can follow `from..to`
/// without touching user bytes: every changed path holds `from`'s content
/// (index and working tree) and every added path is absent on disk and index.
fn leader_follows(ctl: &Ctl, leader: &Path, from: &str, to: &str) -> bool {
    let Some(out) = diff_name_status_z(ctl, leader, from, to) else {
        return false;
    };
    let fields: Vec<&[u8]> = out.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
    let mut changed: Vec<&OsStr> = Vec::new();
    let mut index_only: Vec<&OsStr> = Vec::new();
    for pair in fields.chunks(2) {
        let [status, path_bytes] = pair else {
            return false;
        };
        let Some(rel) = raw_path_from_bytes(path_bytes) else {
            return false;
        };
        if status.first() == Some(&b'A') {
            if path_or_ancestor_collision(leader, rel) {
                return false;
            }
            index_only.push(rel.as_os_str());
        } else {
            changed.push(rel.as_os_str());
            index_only.push(rel.as_os_str());
        }
    }
    run_diff_quiet(ctl, leader, false, from, &changed)
        && run_diff_quiet(ctl, leader, true, from, &index_only)
}

/// Whether the leader's index and working tree already match `expected` on all
/// paths changed in `other..expected`.
fn tree_at(ctl: &Ctl, leader: &Path, other: &str, expected: &str) -> bool {
    let Some(out) = diff_name_status_z(ctl, leader, other, expected) else {
        return false;
    };
    let fields: Vec<&[u8]> = out.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
    let mut work_paths: Vec<&OsStr> = Vec::new();
    let mut idx_paths: Vec<&OsStr> = Vec::new();
    for pair in fields.chunks(2) {
        let [status, path_bytes] = pair else {
            return false;
        };
        let Some(rel) = raw_path_from_bytes(path_bytes) else {
            return false;
        };
        if status.first() == Some(&b'D') {
            if path_or_ancestor_collision(leader, rel) {
                return false;
            }
            idx_paths.push(rel.as_os_str());
        } else {
            work_paths.push(rel.as_os_str());
            idx_paths.push(rel.as_os_str());
        }
    }
    run_diff_quiet(ctl, leader, false, expected, &work_paths)
        && run_diff_quiet(ctl, leader, true, expected, &idx_paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@e"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// A leader on `main` at `base` and an int branch `int-r` at `sha` with
    /// `added.txt`.
    fn repo(name: &str) -> (PathBuf, Ctl, String, String) {
        let dir = std::env::temp_dir().join(format!("af-leader-ff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-q", "-m", "base"]);
        let base = git(&dir, &["rev-parse", "HEAD"]);
        git(&dir, &["checkout", "-q", "-b", "int-r"]);
        std::fs::write(dir.join("added.txt"), "x\n").unwrap();
        git(&dir, &["add", "added.txt"]);
        git(&dir, &["commit", "-q", "-m", "work"]);
        let sha = git(&dir, &["rev-parse", "HEAD"]);
        git(&dir, &["checkout", "-q", "main"]);
        let ctl = Ctl {
            path: PathBuf::from("/usr/bin/git"),
            gitconfig: dir.join("no-gitconfig"),
        };
        (dir, ctl, base, sha)
    }

    #[test]
    fn the_fast_forward_moves_the_ref_and_the_tree_only_from_the_base() {
        let (dir, ctl, base, sha) = repo("ok");
        assert_eq!(
            fast_forward(&ctl, &dir, "r", &base, &sha),
            Outcome::FastForwarded
        );
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        assert_eq!(
            std::fs::read_to_string(dir.join("added.txt")).unwrap(),
            "x\n"
        );
        assert_eq!(git(&dir, &["status", "--porcelain"]), "");
        // A resumed transition (the ref moved already) is the same outcome.
        assert_eq!(
            fast_forward(&ctl, &dir, "r", &base, &sha),
            Outcome::FastForwarded
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_detached_moved_or_dirty_leader_is_skipped_and_left_as_it_is() {
        use LeaderFfSkipReason::*;
        let (dir, ctl, base, sha) = repo("skip");
        git(&dir, &["checkout", "-q", "--detach"]);
        assert_eq!(
            fast_forward(&ctl, &dir, "r", &base, &sha),
            Outcome::Skipped(DetachedHead)
        );
        git(&dir, &["checkout", "-q", "main"]);
        std::fs::write(dir.join("added.txt"), "mine\n").unwrap();
        assert_eq!(
            fast_forward(&ctl, &dir, "r", &base, &sha),
            Outcome::Skipped(LeaderDirty)
        );
        assert_eq!(git(&dir, &["rev-parse", "main"]), base);
        assert_eq!(
            std::fs::read_to_string(dir.join("added.txt")).unwrap(),
            "mine\n"
        );
        std::fs::remove_file(dir.join("added.txt")).unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        git(&dir, &["add", "b.txt"]);
        git(&dir, &["commit", "-q", "-m", "user"]);
        assert_eq!(
            fast_forward(&ctl, &dir, "r", &base, &sha),
            Outcome::Skipped(LeaderMoved)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_range_another_run_reaches_is_not_fast_forwarded() {
        let (dir, ctl, base, sha) = repo("other");
        git(&dir, &["branch", "int-other", &sha]);
        assert_eq!(
            fast_forward(&ctl, &dir, "r", &base, &sha),
            Outcome::Skipped(LeaderFfSkipReason::OtherRunCommits)
        );
        assert_eq!(git(&dir, &["rev-parse", "main"]), base);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_checked_preserves_pending_on_wrong_branch_or_dirty_conflict() {
        let (dir, ctl, base, sha) = repo("dirty_rollback");
        let run_dir = dir.join("run_dir");
        std::fs::create_dir_all(&run_dir).unwrap();
        let (out, undo) =
            fast_forward_reversible(ctl.clone(), dir.clone(), Some(&run_dir), "r", &base, &sha);
        assert_eq!(out, Outcome::FastForwarded);
        assert!(undo.is_some());
        assert!(has_pending_in_run_dir(&run_dir).unwrap());
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);

        // Wrong branch checked out at same SHA -> fail closed, leave checkout & pending intact!
        git(&dir, &["checkout", "-q", "-b", "other-branch"]);
        std::fs::write(
            dir.join("added.txt"),
            "user-other-branch
",
        )
        .unwrap();
        let pending_tx =
            match pending_io::read_state(&pending_io::open_run_dir_nofollow(&run_dir).unwrap()) {
                pending_io::ReadPending::Valid(p) => p.tx,
                other => panic!("expected valid pending, got {other:?}"),
            };
        let err = rollback_checked(
            &ctl,
            &dir,
            "r",
            "refs/heads/main",
            &base,
            &sha,
            pending_tx.as_deref(),
            "test",
        )
        .unwrap_err();
        assert!(err.contains("does not match pending branch"), "{err}");
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        assert_eq!(
            std::fs::read_to_string(dir.join("added.txt")).unwrap(),
            "user-other-branch
"
        );
        assert!(has_pending_in_run_dir(&run_dir).unwrap());

        // Back on main with dirty added.txt -> read-tree refuses BEFORE ref CAS -> ref stays sha & pending stays!
        std::fs::write(
            dir.join("added.txt"),
            "x
",
        )
        .unwrap();
        git(&dir, &["checkout", "-q", "main"]);
        std::fs::write(
            dir.join("added.txt"),
            "user-dirty
",
        )
        .unwrap();
        let err2 = rollback_checked(
            &ctl,
            &dir,
            "r",
            "refs/heads/main",
            &base,
            &sha,
            pending_tx.as_deref(),
            "test",
        )
        .unwrap_err();
        assert!(
            err2.contains("conflicts") || err2.contains("read-tree"),
            "{err2}"
        );
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        assert_eq!(
            std::fs::read_to_string(dir.join("added.txt")).unwrap(),
            "user-dirty
"
        );

        // Restore clean state -> undo succeeds cleanly & removes pending!
        std::fs::write(
            dir.join("added.txt"),
            "x
",
        )
        .unwrap();
        undo.unwrap().rollback("r").unwrap();
        assert_eq!(git(&dir, &["rev-parse", "main"]), base);
        assert!(!dir.join("added.txt").exists());
        assert!(!has_pending_in_run_dir(&run_dir).unwrap());

        // `now == sha` with run_dir but NO `leader_ff.pending` MUST NOT touch tree or reverse-CAS branch!
        git(&dir, &["update-ref", "refs/heads/main", &sha, &base]);
        let (out2, undo2) =
            fast_forward_reversible(ctl, dir.clone(), Some(&run_dir), "r", &base, &sha);
        assert_eq!(out2, Outcome::Skipped(LeaderFfSkipReason::LeaderMoved));
        assert!(undo2.is_none());
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_preserves_ignored_file_at_ff_deleted_path() {
        let dir = std::env::temp_dir().join(format!("af-leader-ff-ign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join(".gitignore"), "del.txt\n").unwrap();
        std::fs::write(dir.join("del.txt"), "base-tracked\n").unwrap();
        git(&dir, &["add", "-f", ".gitignore", "del.txt"]);
        git(&dir, &["commit", "-q", "-m", "base"]);
        let base = git(&dir, &["rev-parse", "HEAD"]);
        git(&dir, &["checkout", "-q", "-b", "int-r"]);
        git(&dir, &["rm", "-q", "del.txt"]);
        git(&dir, &["commit", "-q", "-m", "delete del.txt"]);
        let sha = git(&dir, &["rev-parse", "HEAD"]);
        git(&dir, &["checkout", "-q", "main"]);
        let ctl = Ctl {
            path: PathBuf::from("/usr/bin/git"),
            gitconfig: dir.join("no-gitconfig"),
        };
        let run_dir = dir.join(".agent-flow/runs/r");
        std::fs::create_dir_all(&run_dir).unwrap();
        let (out, undo) =
            fast_forward_reversible(ctl.clone(), dir.clone(), Some(&run_dir), "r", &base, &sha);
        assert_eq!(out, Outcome::FastForwarded);
        assert!(!dir.join("del.txt").exists());

        // User recreates `del.txt` as an ignored file after FF deleted the tracked file (`#83` B2).
        std::fs::write(dir.join("del.txt"), "user-ignored-bytes\n").unwrap();
        let err = undo.unwrap().rollback("r").unwrap_err();
        assert!(
            err.contains("conflicts") || err.contains("ignored"),
            "{err}"
        );
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        assert_eq!(
            std::fs::read_to_string(dir.join("del.txt")).unwrap(),
            "user-ignored-bytes\n"
        );
        assert!(has_pending_in_run_dir(&run_dir).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_does_not_revert_external_ff_matching_pre_cas_marker() {
        let (dir, ctl, base, sha) = repo("ext-ff");
        let common = dir.join(".git");
        let run_dir = common.join("agent-flow/runs/r");
        std::fs::create_dir_all(&run_dir).unwrap();
        // Simulate crash right after writing marker (pre-CAS): ref is still at `base`, no tx in reflog.
        pending_io::write_atomic(
            &run_dir,
            &pending_io::PendingLeaderFf {
                schema: 1,
                branch: "refs/heads/main".to_owned(),
                base: base.clone(),
                sha: sha.clone(),
                tx: Some("pre-cas-tx-id".to_owned()),
                must_rollback: false,
            },
        )
        .unwrap();
        // External user fast-forwards `main` to `sha`.
        git(&dir, &["merge", "--ff-only", "int-r"]);
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);

        // `now == sha` in forward path must NOT treat external FF as ours.
        let (out, undo) =
            fast_forward_reversible(ctl.clone(), dir.clone(), Some(&run_dir), "r", &base, &sha);
        assert_eq!(out, Outcome::Skipped(LeaderFfSkipReason::LeaderMoved));
        assert!(undo.is_none());

        // Rollback recovery must detect ExternalFastForward and NEVER revert user's `main`!
        let outcome = rollback_checked(
            &ctl,
            &dir,
            "r",
            "refs/heads/main",
            &base,
            &sha,
            Some("pre-cas-tx-id"),
            "test",
        )
        .unwrap();
        assert_eq!(outcome, RollbackOutcome::ExternalFastForward);
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        assert_eq!(
            std::fs::read_to_string(dir.join("added.txt")).unwrap(),
            "x\n"
        );
        // Full reconcile clears stale pre-CAS marker so aborted run converges cleanly.
        reconcile_pending_with_ctl(&common, "r", false, None, Some((&ctl, &dir))).unwrap();
        assert!(!has_pending_in_run_dir(&run_dir).unwrap());
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_marker_quarantined_and_tight_headroom_preserves_marker() {
        let (dir, ctl, base, sha) = repo("quarantine-headroom");
        let common = dir.join(".git");
        let run_dir = common.join("agent-flow/runs/r");
        std::fs::create_dir_all(&run_dir).unwrap();

        // 1. Corrupt JSON marker is quarantined on reconcile and clears convergence blocker (`#85` M4).
        std::fs::write(run_dir.join(pending_io::PENDING_FILE), "{not valid json\n").unwrap();
        reconcile_pending_for_run(&common, "r", false).unwrap();
        assert!(!has_pending_in_run_dir(&run_dir).unwrap());
        let quarantined: Vec<_> = std::fs::read_dir(&run_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("leader_ff.pending.corrupt-"))
            .collect();
        assert_eq!(quarantined.len(), 1, "{quarantined:?}");

        // 2. Pre-CAS crash + unrelated user edits on `base` preserves user edits and clears (`#85` m4).
        std::fs::write(dir.join("a.txt"), "user-edit-on-base\n").unwrap();
        pending_io::write_atomic(
            &run_dir,
            &pending_io::PendingLeaderFf {
                schema: 1,
                branch: "refs/heads/main".to_owned(),
                base: base.clone(),
                sha: sha.clone(),
                tx: Some("never-executed-tx".to_owned()),
                must_rollback: false,
            },
        )
        .unwrap();
        reconcile_pending_with_ctl(&common, "r", false, None, Some((&ctl, &dir))).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "user-edit-on-base\n"
        );
        assert!(!has_pending_in_run_dir(&run_dir).unwrap());
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();

        // 3. Tight deadline (<2s headroom) refuses mutating rollback & keeps marker without leaving index.lock (`#85` B1).
        let (out, undo) =
            fast_forward_reversible(ctl.clone(), dir.clone(), Some(&run_dir), "r", &base, &sha);
        assert_eq!(out, Outcome::FastForwarded);
        drop(undo);
        let tight = Instant::now() + Duration::from_millis(500);
        let err = reconcile_pending_with_ctl(&common, "r", false, Some(tight), Some((&ctl, &dir)))
            .unwrap_err();
        assert!(
            err.contains("headroom") || err.contains("deadline"),
            "{err}"
        );
        assert!(has_pending_in_run_dir(&run_dir).unwrap());
        assert!(!dir.join(".git/index.lock").exists());
        assert_eq!(git(&dir, &["rev-parse", "main"]), sha);
        // With adequate budget, rollback succeeds cleanly.
        reconcile_pending_with_ctl(&common, "r", false, None, Some((&ctl, &dir))).unwrap();
        assert_eq!(git(&dir, &["rev-parse", "main"]), base);
        assert!(!has_pending_in_run_dir(&run_dir).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
