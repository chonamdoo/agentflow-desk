//! The controller's git (design §7.2 "제어기 git 호출 env", #122·#123).
//!
//! Every call runs the git pinned at install (`kit.json` `toolchain.git`,
//! no PATH lookup — design §13 grade (ii)) with a cleared environment: the
//! C locale, no system config, the kit gitconfig as the global config, no
//! replace objects or grafts, hooks/fsmonitor/commit-graph/gc/maintenance
//! off, signing off and a kit identity. Observations add
//! `GIT_OPTIONAL_LOCKS=0` (no index refresh, no `index.lock`); mutations
//! never carry it. The caller's locale never reaches git, and git's never
//! reaches anything else (the environment is per call).

use std::cell::Cell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use af_boundary::snapshot;
use af_install::kitjson::KitRecord;

const TIMEOUT: Duration = Duration::from_secs(60);

thread_local! {
    static CALL_DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// RAII guard capping all `Ctl` git invocations on the current thread to `deadline`
/// (CONTRACTS.md §3.5, §12).
pub struct DeadlineGuard {
    prev: Option<Instant>,
}

impl DeadlineGuard {
    pub fn enter(deadline: Instant) -> Self {
        let prev = CALL_DEADLINE.with(|c| {
            let old = c.get();
            let capped = match old {
                Some(p) => p.min(deadline),
                None => deadline,
            };
            c.set(Some(capped));
            old
        });
        Self { prev }
    }
}

impl Drop for DeadlineGuard {
    fn drop(&mut self) {
        CALL_DEADLINE.with(|c| c.set(self.prev));
    }
}

pub fn deadline_expired() -> bool {
    CALL_DEADLINE.with(|c| c.get().is_some_and(|d| Instant::now() >= d))
}

pub fn deadline_remaining() -> Option<Duration> {
    CALL_DEADLINE.with(|c| c.get().map(|d| d.saturating_duration_since(Instant::now())))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Observe,
    Mutate,
}

#[derive(Clone, Debug)]
pub struct Ctl {
    pub path: PathBuf,
    pub gitconfig: PathBuf,
}

/// A git call that did not answer: spawn failure, timeout or non-zero exit.
#[derive(Clone, Debug)]
pub struct Failure {
    pub detail: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

pub(crate) const CONFIG: [&str; 24] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "advice.graftFileDeprecated=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.commitGraph=false",
    "-c",
    "gc.auto=0",
    "-c",
    "gc.autoDetach=false",
    "-c",
    "maintenance.auto=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "tag.gpgsign=false",
    "-c",
    "user.name=agent-flow",
    "-c",
    "user.email=agent-flow@invalid",
];

impl Ctl {
    /// The pinned git of an installation; `None` without a pin (no PATH fallback).
    pub fn from_record(record: &KitRecord, common: &Path) -> Option<Ctl> {
        Some(Ctl {
            path: record.toolchain_path("git")?,
            gitconfig: common.join("agent-flow").join("gitconfig"),
        })
    }

    /// The same git for the boundary snapshot (observation env, with PDEATHSIG).
    pub fn snapshot_git(&self) -> snapshot::Git {
        snapshot::Git {
            path: self.path.clone(),
            gitconfig: self.gitconfig.clone(),
            spawn_fn: Some(af_sandbox::spawn_with_pdeathsig),
        }
    }

    /// Run git in `dir`: (exit code, stdout, stderr), or why it did not run.
    pub fn run(
        &self,
        dir: &Path,
        mode: Mode,
        args: &[&str],
    ) -> Result<(i32, Vec<u8>, Vec<u8>), Failure> {
        self.run_with(dir, mode, args, &[])
    }

    /// Run git in `dir` with raw `OsStr` arguments (preserves non-UTF-8 path bytes).
    pub fn run_os(
        &self,
        dir: &Path,
        mode: Mode,
        args: &[&std::ffi::OsStr],
    ) -> Result<(i32, Vec<u8>, Vec<u8>), Failure> {
        self.run_with_os(dir, mode, args, &[])
    }

    /// [`Ctl::run`] with extra environment (the verify checkout's private
    /// `GIT_INDEX_FILE`, design §7.1 v2.10.13).
    pub fn run_with(
        &self,
        dir: &Path,
        mode: Mode,
        args: &[&str],
        extra: &[(&str, &Path)],
    ) -> Result<(i32, Vec<u8>, Vec<u8>), Failure> {
        let os_args: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
        self.run_with_os(dir, mode, &os_args, extra)
    }

    /// [`Ctl::run_os`] with extra environment.
    pub fn run_with_os(
        &self,
        dir: &Path,
        mode: Mode,
        args: &[&std::ffi::OsStr],
        extra: &[(&str, &Path)],
    ) -> Result<(i32, Vec<u8>, Vec<u8>), Failure> {
        let mut command = Command::new(&self.path);
        command
            .args(CONFIG)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_GRAFT_FILE", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if mode == Mode::Observe {
            command.env("GIT_OPTIONAL_LOCKS", "0");
        }
        for (key, value) in extra {
            command.env(key, value);
        }
        if self.gitconfig.is_file() {
            command.env("GIT_CONFIG_GLOBAL", &self.gitconfig);
        } else {
            command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        }
        if let Some(home) = std::env::var_os("HOME") {
            command.env("HOME", home);
        }
        let what = args
            .first()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        if let Some(d) = CALL_DEADLINE.with(Cell::get)
            && Instant::now() >= d
        {
            return Err(Failure {
                detail: format!("git {what}: deadline exceeded"),
            });
        }
        let mut child = af_sandbox::spawn_with_pdeathsig(&mut command).map_err(|e| Failure {
            detail: format!("git {what}: cannot run {}: {e}", self.path.display()),
        })?;
        let mut stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let (out_tx, out_rx) = std::sync::mpsc::channel();
        let (err_tx, err_rx) = std::sync::mpsc::channel();
        let _out_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            let _ = out_tx.send(buf);
        });
        let _err_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.take(64 * 1024).read_to_end(&mut buf);
            let _ = err_tx.send(buf);
        });
        let start = Instant::now();
        // `CALL_DEADLINE` governs pre-spawn admission (`:176-182`) and `Mode::Observe` wait bounds;
        // once a `Mode::Mutate` command spawns, keep the full `TIMEOUT` so git is never SIGKILLed
        // mid-`index.lock` / ref `.lock` (`#85` B1).
        let call_deadline = match (mode, CALL_DEADLINE.with(Cell::get)) {
            (Mode::Observe, Some(d)) => (start + TIMEOUT).min(d),
            (Mode::Mutate, _) | (Mode::Observe, None) => start + TIMEOUT,
        };
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < call_deadline => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Failure {
                        detail: format!("git {what}: timed out"),
                    });
                }
            }
        };
        let drain_grace = call_deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(50));
        let out = out_rx.recv_timeout(drain_grace).map_err(|_| Failure {
            detail: format!("git {what}: timed out draining stdout"),
        })?;
        let err_grace = call_deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(50));
        let err = err_rx.recv_timeout(err_grace).unwrap_or_default();
        Ok((status.code().unwrap_or(-1), out, err))
    }

    /// stdout of a call that must exit 0.
    pub fn ok(&self, dir: &Path, mode: Mode, args: &[&str]) -> Result<Vec<u8>, Failure> {
        let (code, out, err) = self.run(dir, mode, args)?;
        if code == 0 {
            return Ok(out);
        }
        let what = args.first().copied().unwrap_or("");
        Err(Failure {
            detail: format!(
                "git {what} exited {code}: {}",
                // The first diagnostic line: `hint:` lines are advice (N8).
                String::from_utf8_lossy(&err)
                    .lines()
                    .find(|l| !l.starts_with("hint:"))
                    .unwrap_or("")
                    .trim()
            ),
        })
    }

    pub fn observe(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>, Failure> {
        self.ok(dir, Mode::Observe, args)
    }

    pub fn mutate(&self, dir: &Path, args: &[&str]) -> Result<Vec<u8>, Failure> {
        self.ok(dir, Mode::Mutate, args)
    }

    /// `rev-parse --verify --quiet <name>^{commit}`: the commit OID, `None`
    /// when the name does not resolve (exit 1), an error when git failed.
    pub fn commit_of(&self, dir: &Path, name: &str) -> Result<Option<String>, Failure> {
        let spec = format!("{name}^{{commit}}");
        let (code, out, err) = self.run(
            dir,
            Mode::Observe,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &spec,
            ],
        )?;
        match code {
            0 => Ok(Some(String::from_utf8_lossy(&out).trim().to_owned())),
            1 => Ok(None),
            _ => Err(Failure {
                detail: format!(
                    "git rev-parse exited {code}: {}",
                    String::from_utf8_lossy(&err).trim()
                ),
            }),
        }
    }

    pub fn is_ancestor(&self, dir: &Path, a: &str, b: &str) -> Result<bool, Failure> {
        let (code, _, err) = self.run(
            dir,
            Mode::Observe,
            &["merge-base", "--is-ancestor", "--end-of-options", a, b],
        )?;
        match code {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(Failure {
                detail: format!(
                    "git merge-base exited {code}: {}",
                    String::from_utf8_lossy(&err).trim()
                ),
            }),
        }
    }

    /// The commits of `range` (`a..b`), one OID per line.
    pub fn rev_list(&self, dir: &Path, range: &str) -> Result<Vec<String>, Failure> {
        let out = self.observe(dir, &["rev-list", "--end-of-options", range])?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .map(str::to_owned)
            .collect())
    }
}

/// The registered checkouts (`git worktree list --porcelain -z`): path,
/// branch (full ref) or `None` when detached. A registry that cannot be
/// listed is an error, never an empty list (#126).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
}

pub fn worktrees(ctl: &Ctl, leader: &Path) -> Result<Vec<Registered>, Failure> {
    let out = ctl.observe(leader, &["worktree", "list", "--porcelain", "-z"])?;
    let mut list = Vec::new();
    let mut current: Option<Registered> = None;
    for field in out.split(|b| *b == 0) {
        let text = String::from_utf8_lossy(field);
        if text.is_empty() {
            if let Some(done) = current.take() {
                list.push(done);
            }
            continue;
        }
        if let Some(path) = text.strip_prefix("worktree ") {
            if let Some(done) = current.take() {
                list.push(done);
            }
            current = Some(Registered {
                path: PathBuf::from(path),
                head: None,
                branch: None,
            });
        } else if let Some(entry) = current.as_mut() {
            if let Some(oid) = text.strip_prefix("HEAD ") {
                entry.head = Some(oid.to_owned());
            } else if let Some(branch) = text.strip_prefix("branch ") {
                entry.branch = Some(branch.to_owned());
            }
        }
    }
    if let Some(done) = current.take() {
        list.push(done);
    }
    Ok(list)
}
