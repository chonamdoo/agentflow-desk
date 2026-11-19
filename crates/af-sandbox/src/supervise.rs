//! Process supervision (design §6, §9; ledger #31·#186·#390).
//!
//! The child calls `setsid()` before `exec`: it leads a new session and
//! process group (`sid == pgid == pid`) and has no controlling terminal
//! (§9 v2.10.2 (a)). It is named by `(pid, start_time)`. On timeout the
//! whole group gets SIGTERM, then SIGKILL after the grace (5 s). When the
//! child exits by itself the rest of its group is terminated the same way.
//!
//! The supervisor is a child subreaper (§9 (d)): orphaned descendants are
//! re-parented to it. After the group is gone it enumerates its remaining
//! children in `/proc` (`ppid == self`) — descendants that left the group
//! with `setsid`/`setpgid`, re-parented once their parent died — and
//! SIGKILLs and reaps them until none is left. If any process is still
//! there after the reap limit the outcome says `unreaped: true`; cleanup is
//! never reported as complete when it is not.
//!
//! Precondition: the supervising process has no other children while
//! [`run`] is active (the `af` CLI supervises one command per process).
//!
//! Output beyond the per-stream limit is drained and discarded; the
//! truncation flag never changes the exit status or `timed_out`.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// SIGTERM → SIGKILL grace (§6).
pub const KILL_GRACE: Duration = Duration::from_secs(5);

/// How long to wait for SIGKILLed members to be reaped before giving up.
const KILL_REAP_LIMIT: Duration = Duration::from_secs(5);

const POLL_INTERVAL_MS: libc::c_int = 20;

/// Supervision limits.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub timeout: Duration,
    pub grace: Duration,
    /// Bytes kept per stream (stdout and stderr each).
    pub output_limit: usize,
}

/// What happened to one supervised command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub pid: Option<u32>,
    pub pgid: Option<u32>,
    /// `/proc/<pid>/stat` field 22 (clock ticks after boot).
    pub start_time: Option<u64>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub output_truncated: bool,
    /// errno of a failure before the program ran (exec or confinement).
    pub spawn_errno: Option<i32>,
    /// Group members still present after SIGKILL and the reap limit.
    pub unreaped: bool,
    /// Kernel ECHILD after group/reparented-descendant cleanup, from the
    /// original live Linux subreaper (not a PID liveness inference).
    pub quiescent: bool,
    /// Descendants that had left the group were found (and killed) after it
    /// was gone — the command did not end with its own process group.
    pub escaped: bool,
    /// The supervisor was interrupted (SIGINT·SIGTERM·SIGHUP with
    /// [`interrupt_handlers`] installed) and ended the command itself.
    pub interrupted: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Parse the start time (field 22) out of a `/proc/<pid>/stat` line. The
/// command name (field 2) may contain spaces and parentheses, so fields are
/// counted after the last `)`.
pub fn parse_start_time(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Parse the parent pid (field 4) out of a `/proc/<pid>/stat` line.
pub fn parse_ppid(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Pids whose parent is this process (including unreaped zombies).
#[cfg(target_os = "linux")]
fn own_children() -> Vec<libc::pid_t> {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| parse_ppid(&stat))
                == Some(me)
        })
        .filter_map(|pid| libc::pid_t::try_from(pid).ok())
        .collect()
}

/// Kill and reap every remaining child (descendants that left the group
/// and were re-parented here). Returns false if some are left at the limit.
/// `(all gone, any found)`: whether no child is left, and whether there
/// was any to kill (a descendant that left the group).
fn kill_remaining_children(limit: Duration) -> (bool, bool) {
    let deadline = Instant::now() + limit;
    let mut found = false;
    loop {
        let children = own_children();
        if children.is_empty() {
            return (true, found);
        }
        found = true;
        for pid in &children {
            // SAFETY: kill/waitpid on our own children.
            unsafe {
                libc::kill(*pid, libc::SIGKILL);
                let mut status: libc::c_int = 0;
                libc::waitpid(*pid, &mut status, libc::WNOHANG);
            }
        }
        if Instant::now() >= deadline {
            return (own_children().is_empty(), found);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A kernel observation, never an unreadable `/proc` mapped to absence.
/// The caller must be the original exclusive child subreaper.
#[cfg(target_os = "linux")]
fn no_children() -> bool {
    let mut status = 0;
    loop {
        // SAFETY: wait only on this process's children, without blocking.
        let rc = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if rc > 0 {
            continue;
        }
        if rc < 0 && errno() == libc::EINTR {
            continue;
        }
        return rc < 0 && errno() == libc::ECHILD;
    }
}
#[cfg(not(target_os = "linux"))]
fn no_children() -> bool {
    false
}

/// The start time of a live (or not yet reaped) process.
#[cfg(target_os = "linux")]
pub fn start_time_of(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_start_time(&stat)
}

/// Whether `(pid, start_time)` still names a running process (§6: liveness
/// is decided by this pair only, never by the pid alone). A zombie (`Z`,
/// `X`) has ended: only its table entry waits for a parent that may never
/// reap it (a non-reaping PID 1 of a container adopts the orphans of a
/// killed supervisor), and its pid is not reused before that.
#[cfg(target_os = "linux")]
pub fn still_running(pid: u32, start_time: u64) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat_is_running(&stat, start_time))
}

/// [`still_running`] on a `/proc/<pid>/stat` line.
#[cfg(target_os = "linux")]
fn stat_is_running(stat: &str, start_time: u64) -> bool {
    let ended = stat
        .rfind(')')
        .and_then(|at| stat[at + 1..].split_whitespace().next())
        .is_none_or(|state| matches!(state, "Z" | "X" | "x"));
    !ended && parse_start_time(stat) == Some(start_time)
}

// --- macOS (§32.x feat/1b-darwin-port): libproc instead of /proc -----------------------

/// `pbi_status` of a zombie (`<sys/proc.h>` `SZOMB`).
#[cfg(target_os = "macos")]
const SZOMB: u32 = 5;

/// `proc_bsdinfo` of `pid`, or `None` when it is gone.
#[cfg(target_os = "macos")]
fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: proc_pidinfo writes at most `size` bytes into `info`.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::addr_of_mut!(info).cast(),
            size,
        )
    };
    (got == size).then_some(info)
}

/// Pids whose parent is this process (including unreaped zombies).
#[cfg(target_os = "macos")]
fn own_children() -> Vec<libc::pid_t> {
    let me = libc::c_int::try_from(std::process::id()).unwrap_or(0);
    let mut buf = vec![0 as libc::pid_t; 4096];
    let bytes = libc::c_int::try_from(buf.len() * std::mem::size_of::<libc::pid_t>()).unwrap_or(0);
    // SAFETY: proc_listchildpids fills at most `bytes` bytes of `buf`.
    let n = unsafe { libc::proc_listchildpids(me, buf.as_mut_ptr().cast(), bytes) };
    let count = usize::try_from(n).unwrap_or(0).min(buf.len());
    buf.truncate(count);
    buf.retain(|pid| *pid > 0);
    buf
}

/// The start time of a live (or not yet reaped) process: microseconds since
/// the epoch (an identity value — only ever compared for equality, §6).
#[cfg(target_os = "macos")]
pub fn start_time_of(pid: u32) -> Option<u64> {
    let info = bsd_info(pid)?;
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

/// Whether `(pid, start_time)` still names a running, non-zombie process.
#[cfg(target_os = "macos")]
pub fn still_running(pid: u32, start_time: u64) -> bool {
    bsd_info(pid).is_some_and(|info| {
        info.pbi_status != SZOMB
            && info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec == start_time
    })
}

/// macOS has no child subreaper: a descendant that leaves the group and is
/// re-parented to launchd is not seen here (it stays inside the sandbox it
/// inherited; §32.x feat/1b-darwin-port records the gap).
#[cfg(target_os = "macos")]
fn become_subreaper() -> io::Result<()> {
    Ok(())
}

/// The processes of session `sid` or process group `sid` (a reviewer leads
/// its own session), zombies excluded. Moved here from `af-cli` (§32.x
/// feat/1b-darwin-port) so that each system reads its own process table.
#[cfg(target_os = "linux")]
pub fn session_members(sid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // state ppid pgrp session …
        if fields.first() == Some(&"Z") {
            continue;
        }
        if fields.get(3).and_then(|s| s.parse::<u32>().ok()) == Some(sid)
            || fields.get(2).and_then(|s| s.parse::<u32>().ok()) == Some(sid)
        {
            out.push(pid);
        }
    }
    out
}

/// [`session_members`] on macOS: every pid from `proc_listallpids` whose
/// session or process group is `sid`, zombies excluded.
#[cfg(target_os = "macos")]
pub fn session_members(sid: u32) -> Vec<u32> {
    let Ok(want) = libc::pid_t::try_from(sid) else {
        return Vec::new();
    };
    let mut buf = vec![0 as libc::pid_t; 16384];
    let bytes = libc::c_int::try_from(buf.len() * std::mem::size_of::<libc::pid_t>()).unwrap_or(0);
    // SAFETY: proc_listallpids fills at most `bytes` bytes of `buf`.
    let n = unsafe { libc::proc_listallpids(buf.as_mut_ptr().cast(), bytes) };
    let count = usize::try_from(n).unwrap_or(0).min(buf.len());
    buf.truncate(count);
    buf.into_iter()
        .filter(|pid| *pid > 0)
        .filter_map(|pid| u32::try_from(pid).ok())
        .filter(|pid| {
            bsd_info(*pid).is_some_and(|info| {
                info.pbi_status != SZOMB
                    && (libc::pid_t::try_from(info.pbi_pgid).ok() == Some(want)
                        // SAFETY: getsid(2) on a pid; -1 for a gone process.
                        || unsafe { libc::getsid(libc::pid_t::try_from(*pid).unwrap_or(-1)) } == want)
            })
        })
        .collect()
}

fn errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor this process owns.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn become_subreaper() -> io::Result<()> {
    // SAFETY: prctl with constant integer arguments.
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn signal_group(pgid: u32, signal: libc::c_int) {
    let Ok(pgid) = libc::pid_t::try_from(pgid) else {
        return;
    };
    // SAFETY: kill(2) on a negative pgid; the group was created for this child.
    unsafe { libc::kill(-pgid, signal) };
}

/// One captured stream.
struct Stream {
    fd: Option<OwnedFd>,
    kept: Vec<u8>,
    truncated: bool,
}

impl Stream {
    fn new(fd: Option<OwnedFd>) -> Stream {
        Stream {
            fd,
            kept: Vec::new(),
            truncated: false,
        }
    }

    /// Read what is available without blocking. Closes the stream on EOF.
    fn drain(&mut self, limit: usize) {
        let Some(fd) = self.fd.as_ref().map(AsRawFd::as_raw_fd) else {
            return;
        };
        let mut buf = [0u8; 65536];
        loop {
            // SAFETY: `buf` is a valid writable buffer of the given length.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                let n = usize::try_from(n).unwrap_or(0);
                let room = limit.saturating_sub(self.kept.len());
                let take = room.min(n);
                self.kept.extend_from_slice(&buf[..take]);
                if take < n {
                    self.truncated = true;
                }
                continue;
            }
            if n == 0 {
                self.fd = None;
                return;
            }
            match errno() {
                libc::EINTR => continue,
                _ => return,
            }
        }
    }
}

fn wait_readable(streams: &[&Stream], timeout_ms: libc::c_int) {
    let mut fds: Vec<libc::pollfd> = streams
        .iter()
        .filter_map(|stream| stream.fd.as_ref())
        .map(|fd| libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    if fds.is_empty() {
        std::thread::sleep(Duration::from_millis(
            u64::try_from(timeout_ms).unwrap_or(0),
        ));
        return;
    }
    let count = libc::nfds_t::try_from(fds.len()).unwrap_or(0);
    // SAFETY: `fds` is a valid array of `count` pollfd structures.
    unsafe { libc::poll(fds.as_mut_ptr(), count, timeout_ms) };
}

/// The process group of the supervised child.
struct Group {
    pid: libc::pid_t,
    pgid: u32,
    status: Option<libc::c_int>,
}

impl Group {
    /// Reap every exited member of the group (the child itself and
    /// descendants re-parented to this subreaper).
    fn reap(&mut self) {
        let Ok(pgid) = libc::pid_t::try_from(self.pgid) else {
            return;
        };
        if self.status.is_none() {
            let mut status: libc::c_int = 0;
            // SAFETY: waitpid on our own child with WNOHANG.
            if unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) } == self.pid {
                self.status = Some(status);
            }
        }
        loop {
            let mut status: libc::c_int = 0;
            // SAFETY: waitpid on our own process group with WNOHANG.
            let reaped = unsafe { libc::waitpid(-pgid, &mut status, libc::WNOHANG) };
            if reaped > 0 {
                if reaped == self.pid {
                    self.status = Some(status);
                }
                continue;
            }
            if reaped < 0 && errno() == libc::EINTR {
                continue;
            }
            return;
        }
    }

    /// True once no process is left in the group.
    fn empty(&self) -> bool {
        let Ok(pgid) = libc::pid_t::try_from(self.pgid) else {
            return true;
        };
        // SAFETY: signal 0 only checks for existence.
        let rc = unsafe { libc::kill(-pgid, 0) };
        rc != 0 && errno() == libc::ESRCH
    }
}

enum Phase {
    Running,
    Terminating {
        term_at: Instant,
        kill_at: Option<Instant>,
    },
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_interrupt(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

/// Route SIGINT·SIGTERM·SIGHUP to a flag the supervision loop watches (the
/// supervisor then ends the command's group and its escaped descendants
/// and reports `interrupted`), or back to the default disposition.
pub fn interrupt_handlers(install: bool) {
    let handler: libc::sighandler_t = if install {
        on_interrupt as extern "C" fn(libc::c_int) as libc::sighandler_t
    } else {
        libc::SIG_DFL
    };
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: sigaction with a handler that only stores to an atomic.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(sig, &action, std::ptr::null_mut());
        }
    }
}

/// Spawn `cmd` with `PR_SET_PDEATHSIG(SIGKILL)` installed in the child before
/// `exec` (Linux; non-Linux spawns directly). If the parent already died
/// between `fork` and `prctl` (re-parented to PID 1 or a subreaper), the child
/// exits immediately with code 127.
#[cfg(target_os = "linux")]
pub fn spawn_with_pdeathsig(cmd: &mut Command) -> io::Result<std::process::Child> {
    let parent_pid = libc::pid_t::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: `prctl(PR_SET_PDEATHSIG, SIGKILL)`, `getppid`, and `_exit` are
    // async-signal-safe with zero heap allocation.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent_pid {
                libc::_exit(127);
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// Spawn `cmd` directly on non-Linux hosts without `PR_SET_PDEATHSIG`.
#[cfg(not(target_os = "linux"))]
pub fn spawn_with_pdeathsig(cmd: &mut Command) -> io::Result<std::process::Child> {
    cmd.spawn()
}

/// Spawn `cmd` detached as a double-forked grandchild in its own session (`setsid`) with
/// stdio redirected to `/dev/null`, immediately reaping the intermediate child so callers
/// never accumulate zombie guard processes (CONTRACTS.md §6.6, #114 #3).
pub fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid()`, `fork()`, and `_exit()` are async-signal-safe with zero heap
    // allocation. The intermediate child exits 0 immediately after spawning the grandchild;
    // the parent reaps the intermediate child via `child.wait()` below.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 => Ok(()),
                _ => libc::_exit(0),
            }
        });
    }
    let mut intermediate = cmd.spawn()?;
    let _ = intermediate.wait();
    Ok(())
}

/// Whether an interrupt arrived since the handlers were installed.
pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// Spawn `command` in a new session with captured output and supervise it
/// to the end. `confine` runs in the child after `setsid()`, before `exec`.
pub fn run<F>(command: Command, limits: Limits, confine: F) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_observed(command, limits, confine, &mut |_, _| {})
}

/// [`run`], telling `on_start` the child's `(pid, start_time)` once it runs
/// (a caller records it so a later process can confirm it is gone).
pub fn run_observed<F>(
    command: Command,
    limits: Limits,
    confine: F,
    on_start: &mut dyn FnMut(u32, Option<u64>),
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_inner(command, limits, confine, on_start, None)
}

/// An identified child waiting before confinement and exec. Its new session
/// and process group both have `pid` as their identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub boot_epoch: crate::epoch::BootEpoch,
    pub pid: u32,
    pub start_time: u64,
    pub pgid: u32,
}

impl ProcessIdentity {
    /// Durable managed recovery must reject a foreign/unobserved boot epoch
    /// before consulting a reusable PID/start pair. An error means unknown.
    pub fn still_running(self) -> io::Result<bool> {
        self.boot_epoch.require_current()?;
        Ok(still_running(self.pid, self.start_time))
    }
}

/// Hold the child before exec until `admit` accepts its identity. A managed
/// caller must durably publish exclusive ownership in that callback. An error,
/// panic, or loss of the parent closes the gate without running worker code.
/// This primitive does not publish an ownership receipt itself.
pub fn run_admitted<F>(
    command: Command,
    limits: Limits,
    confine: F,
    admit: &mut dyn FnMut(ProcessIdentity) -> io::Result<()>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_inner(command, limits, confine, &mut |_, _| {}, Some(admit))
}

type Admission<'a> = &'a mut dyn FnMut(ProcessIdentity) -> io::Result<()>;

fn above_stdio(channel: UnixStream) -> io::Result<UnixStream> {
    if channel.as_raw_fd() > libc::STDERR_FILENO {
        return Ok(channel);
    }
    loop {
        // SAFETY: duplicate an owned, open descriptor before any fork. The
        // new descriptor belongs to the returned stream and is close-on-exec.
        let fd = unsafe { libc::fcntl(channel.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
        if fd >= 0 {
            // SAFETY: successful fcntl returned a new exclusively owned fd.
            return Ok(unsafe { UnixStream::from_raw_fd(fd) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// The command inherits only its standard streams (allow-list: 0, 1, 2).
/// Every other descriptor — including one the supervisor's own parent left
/// without close-on-exec — is marked close-on-exec as the last pre-exec
/// step, so it closes at `exec` while the standard library's exec-error
/// channel still works.
///
/// Without `close_range(CLOSE_RANGE_CLOEXEC)` (older Linux, Darwin) the open
/// descriptors are enumerated, never bounded by `RLIMIT_NOFILE`: lowering
/// that limit does not close descriptors already open above it. A sweep
/// that cannot enumerate fails the launch.
struct FdSweep {
    /// Darwin `proc_pidinfo(PROC_PIDLISTFDS)` output, allocated before fork.
    #[cfg(target_os = "macos")]
    listed: Vec<libc::proc_fdinfo>,
}

impl FdSweep {
    /// Prepare the sweep before fork (the child side only makes system calls).
    fn new() -> io::Result<FdSweep> {
        #[cfg(target_os = "macos")]
        {
            let entry = std::mem::size_of::<libc::proc_fdinfo>();
            // SAFETY: a NULL buffer asks for the size the listing needs now.
            let needed = unsafe {
                libc::proc_pidinfo(
                    libc::getpid(),
                    libc::PROC_PIDLISTFDS,
                    0,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if needed < 0 {
                return Err(io::Error::last_os_error());
            }
            // Room for descriptors opened between this call and fork.
            let capacity = (needed as usize / entry) * 2 + 256;
            // SAFETY: proc_fdinfo is plain old data; zero is a valid value.
            let listed = vec![unsafe { std::mem::zeroed::<libc::proc_fdinfo>() }; capacity];
            Ok(FdSweep { listed })
        }
        #[cfg(not(target_os = "macos"))]
        Ok(FdSweep {})
    }

    /// Runs between fork and exec: system calls only, no allocation.
    fn inherit_only_standard_streams(&mut self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            const CLOSE_RANGE_CLOEXEC: libc::c_uint = 1 << 2;
            // SAFETY: close_range only changes descriptor flags of this process.
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_close_range,
                    3 as libc::c_uint,
                    libc::c_uint::MAX,
                    CLOSE_RANGE_CLOEXEC,
                )
            };
            if rc == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL)) {
                return Err(error);
            }
            sweep_proc_self_fd()
        }
        #[cfg(target_os = "macos")]
        {
            let bytes =
                libc::c_int::try_from(self.listed.len() * std::mem::size_of::<libc::proc_fdinfo>())
                    .map_err(|_| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
            // SAFETY: the buffer was allocated before fork with `bytes` bytes.
            let used = unsafe {
                libc::proc_pidinfo(
                    libc::getpid(),
                    libc::PROC_PIDLISTFDS,
                    0,
                    self.listed.as_mut_ptr().cast(),
                    bytes,
                )
            };
            if used <= 0 {
                return Err(io::Error::last_os_error());
            }
            // A full buffer may be a truncated listing: refuse rather than miss one.
            if used >= bytes {
                return Err(io::Error::from_raw_os_error(libc::EOVERFLOW));
            }
            let count = used as usize / std::mem::size_of::<libc::proc_fdinfo>();
            for info in &self.listed[..count] {
                mark_cloexec(info.proc_fd)?;
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Err(io::Error::from_raw_os_error(libc::ENOSYS))
        }
    }
}

/// Mark one descriptor close-on-exec; stdio stays inherited, and a
/// descriptor that closed meanwhile (EBADF) needs nothing.
fn mark_cloexec(fd: libc::c_int) -> io::Result<()> {
    if fd < 3 {
        return Ok(());
    }
    // SAFETY: F_SETFD on a descriptor number of this process.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EBADF) {
            return Err(error);
        }
    }
    Ok(())
}

/// Linux without close_range: enumerate `/proc/self/fd` with getdents64 into
/// a stack buffer. Every listed descriptor (including the directory's own,
/// closed right after) is marked.
#[cfg(target_os = "linux")]
fn sweep_proc_self_fd() -> io::Result<()> {
    // SAFETY: open with a NUL-terminated path and constant flags.
    let dir = unsafe {
        libc::open(
            c"/proc/self/fd".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if dir < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buf = [0u8; 4096];
    let result = loop {
        // SAFETY: getdents64 writes at most `buf.len()` bytes into `buf`.
        let n = unsafe { libc::syscall(libc::SYS_getdents64, dir, buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            break Err(io::Error::last_os_error());
        }
        if n == 0 {
            break Ok(());
        }
        let mut at = 0usize;
        let mut failed = None;
        while at + 19 <= n as usize {
            // struct linux_dirent64: d_ino u64, d_off i64, d_reclen u16, d_type u8, d_name.
            let reclen = u16::from_ne_bytes([buf[at + 16], buf[at + 17]]) as usize;
            if reclen == 0 || at + reclen > n as usize {
                failed = Some(io::Error::from_raw_os_error(libc::EIO));
                break;
            }
            let mut fd: libc::c_int = 0;
            let mut digits = 0;
            for &b in &buf[at + 19..at + reclen] {
                if b == 0 {
                    break;
                }
                if !b.is_ascii_digit() {
                    digits = 0;
                    break;
                }
                fd = fd
                    .saturating_mul(10)
                    .saturating_add(libc::c_int::from(b - b'0'));
                digits += 1;
            }
            if digits > 0
                && let Err(error) = mark_cloexec(fd)
            {
                failed = Some(error);
                break;
            }
            at += reclen;
        }
        if let Some(error) = failed {
            break Err(error);
        }
    };
    // SAFETY: `dir` was opened above and is closed exactly once.
    unsafe { libc::close(dir) };
    result
}

// Only async-signal-safe syscalls run on the child side of this handshake.
fn child_admission(fd: RawFd, parent_fd: RawFd) -> io::Result<()> {
    // SAFETY: these descriptors were allocated before spawn. The parent's
    // endpoint must not survive in the child: parent death must yield EOF.
    unsafe { libc::close(parent_fd) };
    let pid = std::process::id().to_ne_bytes();
    let mut written = 0;
    while written < pid.len() {
        // SAFETY: the remaining initialized bytes are valid for this write.
        let n = unsafe { libc::write(fd, pid[written..].as_ptr().cast(), pid.len() - written) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if n == 0 {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        written += usize::try_from(n).unwrap_or(0);
    }
    let mut release = 0_u8;
    loop {
        // SAFETY: release is a writable byte; the descriptor remains open.
        let n = unsafe { libc::read(fd, (&raw mut release).cast(), 1) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        return if n == 1 && release == 1 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(libc::ECANCELED))
        };
    }
}

enum SpawnFailure {
    Spawn(io::Error),
    Admission(io::Error),
}

fn spawn_admitted(
    mut command: Command,
    channel: UnixStream,
    boot_epoch: crate::epoch::BootEpoch,
    admit: Admission<'_>,
) -> Result<std::process::Child, SpawnFailure> {
    use std::io::{Read, Write};
    // Command::spawn waits for exec. Run that wait on a scoped thread so the
    // controller can publish the child's ownership while exec is still held.
    std::thread::scope(move |scope| {
        // A local owner ensures unwinding the callback closes the channel
        // BEFORE scope joins the blocked spawn thread.
        let mut channel = channel;
        let spawn = scope.spawn(move || command.spawn());
        let mut callback_ran = false;
        let accepted = (|| {
            let mut bytes = [0_u8; 4];
            channel.read_exact(&mut bytes)?;
            let pid = u32::from_ne_bytes(bytes);
            let start_time =
                start_time_of(pid).ok_or_else(|| io::Error::other("child identity unavailable"))?;
            let raw_pid = libc::pid_t::try_from(pid)
                .map_err(|_| io::Error::other("child identity invalid"))?;
            // SAFETY: read-only process-group observation of the waiting child.
            if pid == 0 || unsafe { libc::getpgid(raw_pid) } != raw_pid {
                return Err(io::Error::other("child process group unavailable"));
            }
            if interrupted() {
                return Err(io::Error::from_raw_os_error(libc::EINTR));
            }
            callback_ran = true;
            admit(ProcessIdentity {
                boot_epoch,
                pid,
                start_time,
                pgid: pid,
            })?;
            if interrupted() {
                return Err(io::Error::from_raw_os_error(libc::EINTR));
            }
            channel.write_all(&[1])
        })();
        drop(channel);
        let spawned = spawn
            .join()
            .map_err(|_| SpawnFailure::Spawn(io::Error::other("spawn thread failed")))?;
        if let Err(error) = accepted {
            if callback_ran {
                return Err(SpawnFailure::Admission(error));
            }
            // A failed chdir/setsid occurs before the handshake writes its PID.
            // EOF is a symptom; preserve the actual child-side spawn error.
            // The inverse: the parent refused before the callback (identity,
            // interrupt) and closed the gate, so the child's ECANCELED is
            // only the symptom of that refusal (R3).
            return match spawned {
                Err(child) if child.raw_os_error() == Some(libc::ECANCELED) => {
                    Err(SpawnFailure::Admission(error))
                }
                Err(error) => Err(SpawnFailure::Spawn(error)),
                Ok(_) => Err(SpawnFailure::Admission(error)),
            };
        }
        spawned.map_err(SpawnFailure::Spawn)
    })
}

fn run_inner<F>(
    mut command: Command,
    limits: Limits,
    mut confine: F,
    on_start: &mut dyn FnMut(u32, Option<u64>),
    admit: Option<Admission<'_>>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    // Observe before creating a child. Failure never falls back to a bare
    // PID/start receipt; legacy observed executions do not use this path.
    let boot_epoch = admit
        .as_ref()
        .map(|_| crate::epoch::current())
        .transpose()?;
    become_subreaper()?;
    let (parent, child_gate) = if admit.is_some() {
        let (parent, child) = UnixStream::pair()?;
        // Command installs its standard streams before pre_exec. Endpoints
        // allocated as 0/1/2 would be replaced, so pin both above stdio.
        let parent = above_stdio(parent)?;
        let child = above_stdio(child)?;
        (Some(parent), Some(child))
    } else {
        (None, None)
    };
    let parent_fd = parent.as_ref().map(AsRawFd::as_raw_fd);
    let mut sweep = FdSweep::new()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: between fork and exec this only issues system calls: setsid(),
    // `confine` (see `backend::Prepared::confine_in_child`), which takes no
    // locks and does not allocate on its success path, and the descriptor
    // sweep, whose buffer was allocated above.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if let Some(gate) = &child_gate {
                child_admission(gate.as_raw_fd(), parent_fd.expect("admission endpoint"))?;
            }
            confine()?;
            sweep.inherit_only_standard_streams()
        })
    };

    let spawned = if let Some(admit) = admit {
        spawn_admitted(
            command,
            parent.expect("admission endpoint"),
            boot_epoch.expect("admission epoch"),
            admit,
        )
    } else {
        command.spawn().map_err(SpawnFailure::Spawn)
    };
    let mut child = match spawned {
        Ok(child) => child,
        Err(SpawnFailure::Admission(error)) => return Err(error),
        Err(SpawnFailure::Spawn(error)) => {
            let Some(errno) = error.raw_os_error() else {
                return Err(error);
            };
            return Ok(Outcome {
                spawn_errno: Some(errno),
                ..Outcome::default()
            });
        }
    };
    let started = Instant::now();
    let pid = child.id();
    // Read before any wait: the child is at worst an unreaped zombie here.
    let start_time = start_time_of(pid);
    on_start(pid, start_time);
    let mut out = Stream::new(child.stdout.take().map(OwnedFd::from));
    let mut err = Stream::new(child.stderr.take().map(OwnedFd::from));
    for stream in [&out, &err] {
        if let Some(fd) = &stream.fd {
            set_nonblocking(fd.as_raw_fd())?;
        }
    }
    let mut group = Group {
        pid: libc::pid_t::try_from(pid).unwrap_or(libc::pid_t::MAX),
        pgid: pid,
        status: None,
    };
    let mut timed_out = false;
    let mut was_interrupted = false;
    let mut unreaped = false;
    let mut phase = Phase::Running;
    loop {
        out.drain(limits.output_limit);
        err.drain(limits.output_limit);
        group.reap();
        let now = Instant::now();
        match phase {
            Phase::Running => {
                if interrupted() && group.status.is_none() {
                    // Interrupted: no grace — the group goes now.
                    was_interrupted = true;
                    signal_group(group.pgid, libc::SIGKILL);
                    phase = Phase::Terminating {
                        term_at: now,
                        kill_at: Some(now),
                    };
                    continue;
                }
                if group.status.is_some() || now.duration_since(started) >= limits.timeout {
                    timed_out = group.status.is_none();
                    signal_group(group.pgid, libc::SIGTERM);
                    phase = Phase::Terminating {
                        term_at: now,
                        kill_at: None,
                    };
                    continue;
                }
            }
            Phase::Terminating { term_at, kill_at } => {
                if group.status.is_some() && group.empty() {
                    break;
                }
                match kill_at {
                    None if now.duration_since(term_at) >= limits.grace => {
                        signal_group(group.pgid, libc::SIGKILL);
                        phase = Phase::Terminating {
                            term_at,
                            kill_at: Some(now),
                        };
                        continue;
                    }
                    Some(at) if now.duration_since(at) >= KILL_REAP_LIMIT => {
                        unreaped = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
        wait_readable(&[&out, &err], POLL_INTERVAL_MS);
    }
    let (gone, escaped) = kill_remaining_children(KILL_REAP_LIMIT);
    if !gone {
        unreaped = true;
    }
    out.drain(limits.output_limit);
    err.drain(limits.output_limit);
    // Never wait on the std handle: the child was reaped above.
    drop(child);

    let (exit_code, signal) = match group.status {
        Some(status) if libc::WIFEXITED(status) => (Some(libc::WEXITSTATUS(status)), None),
        Some(status) if libc::WIFSIGNALED(status) => (None, Some(libc::WTERMSIG(status))),
        _ => (None, None),
    };
    Ok(Outcome {
        pid: Some(pid),
        pgid: Some(group.pgid),
        start_time,
        exit_code,
        signal,
        timed_out,
        output_truncated: out.truncated || err.truncated,
        spawn_errno: None,
        unreaped,
        escaped,
        interrupted: was_interrupted,
        quiescent: gone && group.status.is_some() && no_children(),
        stdout: out.kept,
        stderr: err.kept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_time_is_field_22_counted_after_the_command_name() {
        let line = "4242 (fixture) odd) name) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        assert_eq!(parse_start_time(line), Some(987_654));
        assert_eq!(parse_start_time("4242 (fixture) S 1"), None);
        assert_eq!(parse_start_time("no parenthesis"), None);
        assert_eq!(parse_ppid(line), Some(1));
        assert_eq!(parse_ppid("7 (a) b) R 42 7"), Some(42));
    }

    #[test]
    fn this_process_is_identified_by_pid_and_start_time() {
        let pid = std::process::id();
        let start = start_time_of(pid).expect("own stat");
        assert!(still_running(pid, start));
        assert!(!still_running(pid, start + 1));
    }

    /// macOS (§32.x feat/1b-darwin-port): an exited, not yet reaped child is
    /// a zombie — no longer running under its `(pid, start_time)`.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_unreaped_exited_child_is_no_longer_running() {
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        let start = start_time_of(pid).expect("child info");
        let deadline = Instant::now() + Duration::from_secs(10);
        while still_running(pid, start) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!still_running(pid, start));
        assert!(own_children().contains(&libc::pid_t::try_from(pid).unwrap()));
        child.wait().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_zombie_is_no_longer_running() {
        let running = "4242 (fixture) odd) name) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        assert!(stat_is_running(running, 987_654));
        assert!(!stat_is_running(running, 987_655));
        for ended in ["Z", "X", "x"] {
            let line = running.replacen(") S ", &format!(") {ended} "), 1);
            assert!(!stat_is_running(&line, 987_654), "{ended}");
        }
        assert!(!stat_is_running("no parenthesis", 987_654));
    }

    #[test]
    fn stream_keeps_at_most_the_limit_and_flags_truncation() {
        use std::io::Write as _;
        let (reader, mut writer) = std::io::pipe().expect("pipe");
        let fd = OwnedFd::from(reader);
        set_nonblocking(fd.as_raw_fd()).expect("nonblocking");
        writer.write_all(b"fixture-output").expect("write");
        let mut stream = Stream::new(Some(fd));
        stream.drain(7);
        assert_eq!(stream.kept, b"fixture");
        assert!(stream.truncated);
        assert!(stream.fd.is_some(), "still open while the writer lives");
        drop(writer);
        stream.drain(7);
        assert!(stream.fd.is_none(), "EOF closes the stream");

        let (reader, mut writer) = std::io::pipe().expect("pipe");
        writer.write_all(b"short").expect("write");
        drop(writer);
        let mut quiet = Stream::new(Some(OwnedFd::from(reader)));
        quiet.drain(7);
        assert_eq!(quiet.kept, b"short");
        assert!(!quiet.truncated);
    }
}
