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

use std::path::Path;

use af_core::ledger::Record;
use af_core::policy::LeaderFf;
use af_core::record::{LeaderFfSkipReason, Payload};

use crate::gitctl::{Ctl, Mode};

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

mod pending_io {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::path::Path;

    use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, openat, renameat, unlinkat};

    pub const PENDING_FILE: &str = "leader_ff.pending";
    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    #[derive(serde::Serialize, serde::Deserialize)]
    pub struct PendingLeaderFf {
        pub schema: u32,
        pub branch: String,
        pub base: String,
        pub sha: String,
    }

    pub fn open_run_dir_nofollow(run_dir: &Path) -> io::Result<OwnedFd> {
        rustix::fs::open(run_dir, DIR_FLAGS, Mode::empty()).map_err(io::Error::from)
    }

    pub fn write_atomic(run_dir: &Path, pending: &PendingLeaderFf) -> Result<(), String> {
        let dir_fd = open_run_dir_nofollow(run_dir).map_err(|e| format!("open run dir: {e}"))?;
        let mut bytes = serde_json::to_vec(pending).map_err(|e| format!("encode pending: {e}"))?;
        bytes.push(b'\n');
        let tmp = format!(".{PENDING_FILE}.{}.tmp", std::process::id());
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

    pub fn clear(run_dir: &Path) {
        if let Ok(dir_fd) = open_run_dir_nofollow(run_dir) {
            let _ = unlinkat(&dir_fd, PENDING_FILE, AtFlags::empty());
        }
    }

    pub fn read(dir_fd: &OwnedFd) -> Result<Option<PendingLeaderFf>, String> {
        let fd = match openat(
            dir_fd,
            PENDING_FILE,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(format!("open {PENDING_FILE}: {e}")),
        };
        let st = fstat(&fd).map_err(|e| format!("stat {PENDING_FILE}: {e}"))?;
        if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
            return Err(format!("{PENDING_FILE} is not a regular file"));
        }
        let mut bytes = Vec::new();
        File::from(fd)
            .take(64 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("read {PENDING_FILE}: {e}"))?;
        let p: PendingLeaderFf =
            serde_json::from_slice(&bytes).map_err(|e| format!("parse {PENDING_FILE}: {e}"))?;
        if p.schema != 1 || p.branch.is_empty() || p.base.is_empty() || p.sha.is_empty() {
            return Err(format!("invalid {PENDING_FILE} schema/fields"));
        }
        Ok(Some(p))
    }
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
}

impl FastForwardUndo {
    pub fn rollback(self, run: &str) {
        let msg = format!("agent-flow: leader_ff {run} rollback (run.done failed)");
        let upd = self.ctl.mutate(
            &self.leader,
            &[
                "update-ref",
                "-m",
                &msg,
                &self.branch,
                &self.base,
                &self.sha,
            ],
        );
        let ref_reverted = upd.is_ok()
            || self
                .ctl
                .commit_of(&self.leader, &self.branch)
                .ok()
                .flatten()
                .as_deref()
                != Some(self.sha.as_str());
        let tree_ok = leader_follows(&self.ctl, &self.leader, &self.base, &self.sha)
            || matches!(
                self.ctl.run(
                    &self.leader,
                    Mode::Mutate,
                    &["read-tree", "-m", "-u", &self.sha, &self.base],
                ),
                Ok((0, _, _))
            );
        if ref_reverted
            && tree_ok
            && let Some(ref rd) = self.run_dir
        {
            pending_io::clear(rd);
        }
    }
}

/// Remove `<run_dir>/leader_ff.pending` after `run.done` has committed cleanly.
pub fn clear_pending_in_run_dir(run_dir: &Path) {
    pending_io::clear(run_dir);
}

/// Recover or clear any `<common>/agent-flow/runs/<run>/leader_ff.pending` under `run.lock`
/// (`#51` B1, CONTRACTS §0 / §2.3 / INV-3):
/// - If `run_done_present` is `true`, `run.done` won cleanly so delete `leader_ff.pending`.
/// - Otherwise, if the leader branch still points to `sha`, CAS `update-ref <branch> <base> <sha>`
///   back to `base` and run two-tree `git read-tree -m -u <sha> <base>` (which preserves dirty user
///   changes cleanly; skipped when index & worktree are already at `base`).
pub fn reconcile_pending_for_run(
    common: &Path,
    run: &str,
    run_done_present: bool,
) -> Result<(), String> {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let dir_fd = match pending_io::open_run_dir_nofollow(&run_dir) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("open run dir: {e}")),
    };
    let Some(pending) = pending_io::read(&dir_fd)? else {
        return Ok(());
    };
    if run_done_present {
        pending_io::clear(&run_dir);
        return Ok(());
    }
    let Some(leader) = af_install::target::leader_of(common) else {
        return Err("leader_of unavailable for leader_ff rollback".to_owned());
    };
    let ctl = crate::lifecycle::ctl(common);
    let Some(ctl) = ctl else {
        return Err("git control unavailable for leader_ff rollback".to_owned());
    };
    let cur = ctl
        .commit_of(&leader, &pending.branch)
        .map_err(|e| format!("inspect leader branch {}: {e}", pending.branch))?;
    if cur.as_deref() == Some(pending.sha.as_str()) {
        let msg = format!("agent-flow: leader_ff {run} rollback (interrupted before run.done)");
        let upd = ctl.mutate(
            &leader,
            &[
                "update-ref",
                "-m",
                &msg,
                &pending.branch,
                &pending.base,
                &pending.sha,
            ],
        );
        if upd.is_err()
            && ctl
                .commit_of(&leader, &pending.branch)
                .ok()
                .flatten()
                .as_deref()
                == Some(pending.sha.as_str())
        {
            return Err(
                "leader_ff CAS rollback failed while branch still points to done sha".to_owned(),
            );
        }
        if !leader_follows(&ctl, &leader, &pending.base, &pending.sha) {
            let _ = ctl.run(
                &leader,
                Mode::Mutate,
                &["read-tree", "-m", "-u", &pending.sha, &pending.base],
            );
        }
    } else if cur.as_deref() == Some(pending.base.as_str())
        && !leader_follows(&ctl, &leader, &pending.base, &pending.sha)
    {
        let _ = ctl.run(
            &leader,
            Mode::Mutate,
            &["read-tree", "-m", "-u", &pending.sha, &pending.base],
        );
    }
    pending_io::clear(&run_dir);
    Ok(())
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
    let (outcome, moved_branch) = fast_forward_inner(&ctl, &leader, run_dir, run, base, sha);
    let undo = moved_branch.map(|branch| FastForwardUndo {
        ctl,
        leader,
        run_dir: run_dir.map(Path::to_path_buf),
        branch,
        base: base.to_owned(),
        sha: sha.to_owned(),
    });
    (outcome, undo)
}

fn fast_forward_inner(
    ctl: &Ctl,
    leader: &Path,
    run_dir: Option<&Path>,
    run: &str,
    base: &str,
    sha: &str,
) -> (Outcome, Option<String>) {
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
    let mut moved = false;
    // (2) a resumed done transition: the ref moved already — the tree follows.
    if now != sha {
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
        // Durable pending marker BEFORE mutating leader HEAD (`#51` B1).
        if let Some(rdir) = run_dir
            && pending_io::write_atomic(
                rdir,
                &pending_io::PendingLeaderFf {
                    schema: 1,
                    branch: branch.clone(),
                    base: base.to_owned(),
                    sha: sha.to_owned(),
                },
            )
            .is_err()
        {
            return (Outcome::ControlUnavailable, None);
        }
        // (5) the CAS.
        let message = format!("agent-flow: leader_ff {run}");
        if ctl
            .mutate(leader, &["update-ref", "-m", &message, &branch, sha, base])
            .is_err()
        {
            if let Some(rdir) = run_dir {
                pending_io::clear(rdir);
            }
            return (Outcome::Skipped(CasLost), None);
        }
        moved = true;
    }
    // (6) the index and working tree follow; git refuses to touch user bytes.
    match ctl.run(leader, Mode::Mutate, &["read-tree", "-m", "-u", base, sha]) {
        Ok((0, _, _)) => (Outcome::FastForwarded, moved.then_some(branch)),
        _ => {
            let back = format!("agent-flow: leader_ff {run} undone (leader_dirty)");
            let back_res = ctl.mutate(leader, &["update-ref", "-m", &back, &branch, base, sha]);
            if let Some(rdir) = run_dir
                && (back_res.is_ok()
                    || ctl.commit_of(leader, &branch).ok().flatten().as_deref() != Some(sha))
            {
                pending_io::clear(rdir);
            }
            (Outcome::Skipped(LeaderDirty), None)
        }
    }
}

/// Whether the leader's index and working tree can follow `base..sha`
/// without touching user bytes: every changed path holds the base content
/// (index and working tree) and every added path is absent.
fn leader_follows(ctl: &Ctl, leader: &Path, base: &str, sha: &str) -> bool {
    let Ok(out) = ctl.observe(
        leader,
        &[
            "diff",
            "--no-renames",
            "--name-status",
            "-z",
            base,
            sha,
            "--",
        ],
    ) else {
        return false;
    };
    let fields: Vec<&[u8]> = out.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
    let mut changed: Vec<String> = Vec::new();
    for pair in fields.chunks(2) {
        let [status, path] = pair else {
            return false;
        };
        let path = String::from_utf8_lossy(path).into_owned();
        if status.first() == Some(&b'A') {
            if std::fs::symlink_metadata(leader.join(&path)).is_ok() {
                return false;
            }
        } else {
            changed.push(path);
        }
    }
    if changed.is_empty() {
        return true;
    }
    let mut worktree = vec!["diff", "--quiet", "--no-ext-diff", base, "--"];
    let mut index = vec!["diff", "--cached", "--quiet", "--no-ext-diff", base, "--"];
    for path in &changed {
        worktree.push(path);
        index.push(path);
    }
    matches!(ctl.run(leader, Mode::Observe, &worktree), Ok((0, _, _)))
        && matches!(ctl.run(leader, Mode::Observe, &index), Ok((0, _, _)))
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
}
