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

use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

/// SIGTERM → SIGKILL grace (§6).
pub const KILL_GRACE: Duration = Duration::from_secs(5);

/// How long to wait for SIGKILLed members to be reaped before giving up.
const KILL_REAP_LIMIT: Duration = Duration::from_secs(5);

const POLL_INTERVAL_MS: libc::c_int = 20;
const LEADER_EXIT_PROBE_LIMIT: Duration = Duration::from_millis(20);
const MAX_DRAIN_PER_TICK: usize = 64 * 1024;
const FINAL_DRAIN_TIME: Duration = Duration::from_millis(200);
const FINAL_DRAIN_BYTES_EACH: usize = 256 * 1024;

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
    /// The supervisor ended the command after interruption or controller exit.
    pub interrupted: bool,
    /// A descendant still held an output pipe after the main process exited.
    pub leftover_output_pipes: bool,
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

#[cfg(target_os = "linux")]
fn ppid_and_pgrp_of(pid: u32) -> Option<(u32, u32, u64)> {
    let stat = proc_stat_of(pid)?;
    Some((stat.ppid, stat.pgrp, stat.start_time))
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
        .filter(|pid| proc_stat_of(*pid).is_some_and(|stat| stat.ppid == me))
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

#[cfg(target_os = "linux")]
pub fn read_proc_stat(pid: u32) -> io::Result<String> {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
}

/// The start time of a live (or not yet reaped) process.
#[cfg(target_os = "linux")]
pub fn start_time_of(pid: u32) -> Option<u64> {
    Some(proc_stat_of(pid)?.start_time)
}

/// Whether `(pid, start_time)` still names a running process (§6: liveness
/// is decided by this pair only, never by the pid alone). A zombie (`Z`,
/// `X`) has ended: only its table entry waits for a parent that may never
/// reap it (a non-reaping PID 1 of a container adopts the orphans of a
/// killed supervisor), and its pid is not reused before that.
#[cfg(target_os = "linux")]
pub fn still_running(pid: u32, start_time: u64) -> bool {
    proc_stat_of(pid).is_some_and(|stat| stat.start_time == start_time && stat.live())
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcStat {
    pub pid: u32,
    pub state: char,
    pub ppid: u32,
    pub pgrp: u32,
    pub sid: u32,
    pub start_time: u64,
}

#[cfg(target_os = "linux")]
impl ProcStat {
    pub fn live(&self) -> bool {
        !matches!(self.state, 'Z' | 'X' | 'x')
    }
}

#[cfg(target_os = "linux")]
fn parse_proc_stat(pid: u32, stat: &[u8]) -> Option<ProcStat> {
    let prefix_end = stat.iter().position(|&byte| byte == b' ')?;
    if std::str::from_utf8(&stat[..prefix_end])
        .ok()?
        .parse::<u32>()
        .ok()?
        != pid
    {
        return None;
    }
    let comm_and_tail = stat[prefix_end..].strip_prefix(b" (")?;
    let comm_end = comm_and_tail.iter().rposition(|&byte| byte == b')')?;
    let rest = std::str::from_utf8(comm_and_tail[comm_end + 1..].strip_prefix(b" ")?).ok()?;
    let mut fields = rest.split_ascii_whitespace();
    let [state] = *fields.next()?.as_bytes() else {
        return None;
    };
    if !state.is_ascii_alphabetic() {
        return None;
    }
    let ppid = fields.next()?.parse().ok()?;
    let pgrp = fields.next()?.parse().ok()?;
    let sid = fields.next()?.parse().ok()?;
    for _ in 0..15 {
        let field = fields.next()?;
        let digits = field.strip_prefix('-').unwrap_or(field);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
    }
    let start_time = fields.next()?.parse().ok()?;
    Some(ProcStat {
        pid,
        state: char::from(state),
        ppid,
        pgrp,
        sid,
        start_time,
    })
}

#[cfg(target_os = "linux")]
pub fn proc_stat_of(pid: u32) -> Option<ProcStat> {
    read_parsed_proc_stat(pid).ok()
}

#[cfg(target_os = "linux")]
fn read_parsed_proc_stat(pid: u32) -> io::Result<ProcStat> {
    let stat = std::fs::read(format!("/proc/{pid}/stat"))?;
    parse_proc_stat(pid, &stat)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid proc stat"))
}

#[cfg(target_os = "linux")]
pub fn proc_stat_checked(pid: u32) -> io::Result<Option<ProcStat>> {
    use rustix::io::Errno;
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    match read_parsed_proc_stat(pid) {
        Ok(stat) => Ok(Some(stat)),
        Err(error)
            if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH))
                && i32::try_from(pid)
                    .ok()
                    .and_then(Pid::from_raw)
                    .is_some_and(|pid| {
                        matches!(pidfd_open(pid, PidfdFlags::empty()), Err(Errno::SRCH))
                    }) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(target_os = "linux")]
pub fn list_proc_stats(deadline: std::time::Instant) -> io::Result<Vec<ProcStat>> {
    crate::groups::check_deadline(deadline)?;
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        crate::groups::check_deadline(deadline)?;
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if let Some(st) = proc_stat_of(pid) {
            out.push(st);
        }
    }
    Ok(out)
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

    /// Read at most `max_bytes` without blocking so a continuous pipe flood
    /// cannot starve `waitpid()`, `getppid()`, `INTERRUPTED`, or timeout checks.
    /// Returns `(bytes_read, hit_cap)`.
    fn drain_bounded(&mut self, limit: usize, max_bytes: usize) -> (usize, bool) {
        let Some(fd) = self.fd.as_ref().map(AsRawFd::as_raw_fd) else {
            return (0, false);
        };
        let mut buf = [0u8; 65536];
        let mut total_read = 0usize;
        for _ in 0..16 {
            if total_read >= max_bytes {
                return (total_read, true);
            }
            let chunk = buf.len().min(max_bytes.saturating_sub(total_read));
            // SAFETY: `buf[..chunk]` is a valid writable buffer.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), chunk) };
            if n > 0 {
                let n = usize::try_from(n).unwrap_or(0);
                total_read = total_read.saturating_add(n);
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
                return (total_read, false);
            }
            match errno() {
                libc::EINTR => continue,
                libc::EAGAIN => return (total_read, false),
                _ => {
                    self.truncated = true;
                    self.fd = None;
                    return (total_read, false);
                }
            }
        }
        (total_read, true)
    }

    fn writer_closed(&self) -> bool {
        let Some(fd) = self.fd.as_ref() else {
            return true;
        };
        let mut poll_fd = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poll_fd` is a valid writable pollfd.
        (unsafe { libc::poll(&mut poll_fd, 1, 0) }) == 1 && poll_fd.revents & libc::POLLHUP != 0
    }
}

fn drain_output_batch(out: &mut Stream, err: &mut Stream, limit: usize, batch: usize) {
    out.drain_bounded(limit, batch);
    err.drain_bounded(limit, batch);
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
    fn exited_unreaped(&self) -> io::Result<bool> {
        // Keep the exited leader's PID reserved until the helper has sent its
        // final group signal.
        // SAFETY: waitid observes only our child, and writes into valid siginfo.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            if libc::waitid(
                libc::P_PID,
                self.pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            ) == 0
            {
                Ok(info.si_pid() != 0)
            } else {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    Ok(false)
                } else {
                    Err(err)
                }
            }
        }
    }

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

static INTERRUPTED: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_interrupt(signal: libc::c_int) {
    INTERRUPTED.store(signal, Ordering::SeqCst);
}

/// Route SIGINT·SIGTERM·SIGHUP to a flag the supervision loop watches (the
/// supervisor then ends the command's group and its escaped descendants
/// and reports `interrupted`), or back to the default disposition.
struct InterruptSigState {
    explicit_refs: usize,
    temp_refs: usize,
    /// Original dispositions saved before the first install for each signal;
    /// restored strictly when `explicit_refs == 0 && temp_refs == 0` so nested
    /// explicit and temporary guards never clobber an outer guard's handlers
    /// (`#152` minor, `#153` m11).
    saved: Vec<(libc::c_int, libc::sigaction)>,
}

static INTERRUPT_SIG_LOCK: std::sync::Mutex<InterruptSigState> =
    std::sync::Mutex::new(InterruptSigState {
        explicit_refs: 0,
        temp_refs: 0,
        saved: Vec::new(),
    });

fn install_interrupt_sigs_locked(state: &mut InterruptSigState, only_if_dfl: bool) {
    let handler = on_interrupt as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        if state.saved.iter().any(|(s, _)| *s == sig) {
            continue;
        }
        // SAFETY: sigaction with a handler that only stores to an atomic.
        unsafe {
            let mut cur: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(sig, std::ptr::null(), &mut cur) != 0 {
                continue;
            }
            if only_if_dfl && cur.sa_sigaction != libc::SIG_DFL {
                continue;
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            let mut prev: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(sig, &action, &mut prev) == 0 {
                state.saved.push((sig, prev));
            }
        }
    }
}

fn restore_interrupt_sigs_if_unused_locked(state: &mut InterruptSigState) {
    if state.explicit_refs > 0 || state.temp_refs > 0 {
        return;
    }
    for (sig, prev) in state.saved.drain(..) {
        // SAFETY: `prev` was captured from sigaction before our first install.
        unsafe {
            libc::sigaction(sig, &prev, std::ptr::null_mut());
        }
    }
}

/// Route SIGINT·SIGTERM·SIGHUP to a flag the supervision loop watches, or
/// decrement the reference count and restore saved dispositions once no
/// explicit or temporary guard remains active.
pub fn interrupt_handlers(install: bool) {
    let mut state = INTERRUPT_SIG_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if install {
        install_interrupt_sigs_locked(&mut state, false);
        state.explicit_refs += 1;
    } else {
        state.explicit_refs = state.explicit_refs.saturating_sub(1);
        restore_interrupt_sigs_if_unused_locked(&mut state);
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
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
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

/// Trigger a process-wide group-stop by sending `SIGSTOP` directly to the
/// calling thread (`raise(SIGSTOP)` -> `tgkill` on Linux), so the calling
/// thread enters group-stop before returning instead of racing ahead while
/// another thread handles a process-directed `SIGSTOP`. Separate child
/// processes are not stopped.
pub fn stop_self_thread() {
    // SAFETY: POSIX `raise(SIGSTOP)` is async-signal-safe and targets the
    // calling thread (`tgkill(pid, tid, SIGSTOP)` on Linux).
    unsafe {
        libc::raise(libc::SIGSTOP);
    }
}

/// Ignore `SIGPIPE` and `SIGHUP` for `af abort` (CONTRACTS.md §6.4 step 0) so
/// a broken output pipe or terminal hangup never aborts step 2..6 mid-flight.
pub fn ignore_sigpipe_and_sighup() {
    #[cfg(unix)]
    // SAFETY: `SIG_IGN` has no custom signal handler and is POSIX async-signal-safe.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
}

#[cfg(target_os = "linux")]
struct FlockSigState {
    active: usize,
    sig: libc::c_int,
    prev: libc::sigaction,
}

#[cfg(target_os = "linux")]
static FLOCK_SIG_STATE: std::sync::Mutex<Option<FlockSigState>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
extern "C" fn on_flock_intr(_sig: libc::c_int) {}

#[cfg(target_os = "linux")]
struct FlockSigGuard {
    sig: libc::c_int,
}

#[cfg(target_os = "linux")]
impl FlockSigGuard {
    fn acquire() -> Option<Self> {
        let min = libc::SIGRTMIN();
        let max = libc::SIGRTMAX();
        let mut candidates = [0; 3];
        let mut n_cand = 0usize;
        if min > 0 && min + 4 <= max {
            candidates[n_cand] = min + 4;
            n_cand += 1;
        }
        if min > 0 && min + 5 <= max {
            candidates[n_cand] = min + 5;
            n_cand += 1;
        }
        candidates[n_cand] = libc::SIGURG;
        n_cand += 1;

        let our_handler = on_flock_intr as extern "C" fn(libc::c_int) as libc::sighandler_t;
        let mut guard = FLOCK_SIG_STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match guard.as_mut() {
            Some(state) if state.active > 0 => {
                // Verify our handler is still active; never overwrite an external handler (#83 m2).
                // SAFETY: querying current sigaction with `ptr::null()` has no side effects.
                unsafe {
                    let mut cur: libc::sigaction = std::mem::zeroed();
                    if libc::sigaction(state.sig, std::ptr::null(), &mut cur) != 0
                        || cur.sa_sigaction != our_handler
                        || (cur.sa_flags & libc::SA_RESTART) != 0
                    {
                        return None;
                    }
                }
                state.active += 1;
                Some(Self { sig: state.sig })
            }
            _ => {
                // Only claim a signal currently using `SIG_DFL` so non-default handlers are never
                // clobbered (#83 m2). Save `prev` and restore on last Drop.
                for &cand in &candidates[..n_cand] {
                    unsafe {
                        let mut cur: libc::sigaction = std::mem::zeroed();
                        if libc::sigaction(cand, std::ptr::null(), &mut cur) != 0 {
                            continue;
                        }
                        if cur.sa_sigaction != libc::SIG_DFL {
                            continue;
                        }
                        let mut prev: libc::sigaction = std::mem::zeroed();
                        let mut action: libc::sigaction = std::mem::zeroed();
                        action.sa_sigaction = our_handler;
                        libc::sigemptyset(&mut action.sa_mask);
                        action.sa_flags = 0;
                        if libc::sigaction(cand, &action, &mut prev) != 0 {
                            continue;
                        }
                        if prev.sa_sigaction != libc::SIG_DFL {
                            let _ = libc::sigaction(cand, &prev, std::ptr::null_mut());
                            continue;
                        }
                        *guard = Some(FlockSigState {
                            active: 1,
                            sig: cand,
                            prev,
                        });
                        return Some(Self { sig: cand });
                    }
                }
                None
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for FlockSigGuard {
    fn drop(&mut self) {
        let mut guard = FLOCK_SIG_STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(state) = guard.as_mut() {
            state.active = state.active.saturating_sub(1);
            if state.active == 0 {
                let prev = state.prev;
                let sig = state.sig;
                *guard = None;
                // SAFETY: `prev` came from `libc::sigaction` when `active` became 1.
                unsafe {
                    let _ = libc::sigaction(sig, &prev, std::ptr::null_mut());
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct SigMaskGuard {
    prev: libc::sigset_t,
}

#[cfg(target_os = "linux")]
impl SigMaskGuard {
    fn change(how: libc::c_int, sig: libc::c_int) -> Option<Self> {
        // SAFETY: Stack-allocated `sigset_t`; restores `prev` in `Drop` when unblock succeeds.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            let mut prev: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, sig);
            if libc::pthread_sigmask(how, &set, &mut prev) != 0 {
                return None;
            }
            Some(Self { prev })
        }
    }

    fn unblock(sig: libc::c_int) -> Option<Self> {
        Self::change(libc::SIG_UNBLOCK, sig)
    }

    fn block(sig: libc::c_int) -> Option<Self> {
        Self::change(libc::SIG_BLOCK, sig)
    }
}

#[cfg(target_os = "linux")]
impl Drop for SigMaskGuard {
    fn drop(&mut self) {
        // SAFETY: Restores original signal mask captured on this thread.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.prev, std::ptr::null_mut());
        }
    }
}

#[cfg(target_os = "linux")]
struct TtyForegroundGuard {
    prev_pgrp: rustix::process::Pid,
    worker_pgrp: rustix::process::Pid,
}

#[cfg(target_os = "linux")]
impl TtyForegroundGuard {
    fn take(worker_pgid: u32) -> Option<Self> {
        use std::io::IsTerminal;
        if !std::io::stdin().is_terminal() {
            return None;
        }
        let target = i32::try_from(worker_pgid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)?;
        let _mask = SigMaskGuard::block(libc::SIGTTOU)?;
        let stdin_fd = rustix::stdio::stdin();
        let prev_pgrp = rustix::termios::tcgetpgrp(stdin_fd).ok()?;
        if prev_pgrp != rustix::process::getpgrp() {
            return None;
        }
        rustix::termios::tcsetpgrp(stdin_fd, target).ok()?;
        Some(Self {
            prev_pgrp,
            worker_pgrp: target,
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for TtyForegroundGuard {
    fn drop(&mut self) {
        let Some(_mask) = SigMaskGuard::block(libc::SIGTTOU) else {
            return;
        };
        let stdin_fd = rustix::stdio::stdin();
        if rustix::termios::tcgetpgrp(stdin_fd) == Ok(self.worker_pgrp) {
            let _ = rustix::termios::tcsetpgrp(stdin_fd, self.prev_pgrp);
        }
    }
}

/// Attempt one exclusive `flock` slice up to `slice`.
///
/// On Linux, when already contended, blocks inside kernel `flock(LOCK_EX)`
/// (visible in `/proc/locks` wait chains `->`) while a watchdog thread wakes
/// the calling thread at `deadline` (captured on the caller thread) via a
/// refcounted, non-restarting signal whose prior disposition is restored on
/// exit. Thread-spawn failure falls back cleanly to a bounded `try_lock` wait.
/// Returns `Ok(true)` if acquired, `Ok(false)` on slice timeout/EINTR.
pub fn flock_exclusive_slice(file: &std::fs::File, slice: std::time::Duration) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => return Ok(true),
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
        Err(std::fs::TryLockError::WouldBlock) => {}
    }
    if slice.is_zero() {
        return Ok(false);
    }
    let deadline = std::time::Instant::now() + slice;
    #[cfg(target_os = "linux")]
    if let Some(sig_guard) = FlockSigGuard::acquire()
        && let Some(mask_guard) = SigMaskGuard::unblock(sig_guard.sig)
    {
        use std::os::fd::AsRawFd;
        let sig = sig_guard.sig;
        // SAFETY: `pthread_self()` handle stays valid until the watchdog thread is joined below.
        let tid = unsafe { libc::pthread_self() as usize };
        let state = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let state_w = std::sync::Arc::clone(&state);
        if let Ok(handle) = std::thread::Builder::new()
            .name("af-flock-wake".into())
            .spawn(move || {
                let (lock, cvar) = &*state_w;
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                while !*guard {
                    let now = std::time::Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let (g, _) = cvar
                        .wait_timeout(guard, deadline.saturating_duration_since(now))
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard = g;
                }
                while !*guard {
                    // Target only the waiting thread; repeat every 5ms until `flock` returns so
                    // a signal arriving right before the syscall cannot miss waking the wait.
                    // SAFETY: Caller has not returned yet and joins this thread before returning.
                    unsafe {
                        libc::pthread_kill(tid as libc::pthread_t, sig);
                    }
                    let (g, _) = cvar
                        .wait_timeout(guard, std::time::Duration::from_millis(5))
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard = g;
                }
            })
        {
            // SAFETY: `file` is an open fd valid across the blocking `flock` call.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            let err = if rc == 0 {
                None
            } else {
                Some(io::Error::last_os_error())
            };
            {
                let (lock, cvar) = &*state;
                let mut guard = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *guard = true;
                cvar.notify_all();
            }
            let _ = handle.join();
            drop(mask_guard);
            drop(sig_guard);
            return match err {
                None => Ok(true),
                Some(e) if e.raw_os_error() == Some(libc::EINTR) => Ok(false),
                Some(e) => Err(e),
            };
        }
        drop(mask_guard);
        drop(sig_guard);
    }
    let rem = deadline.saturating_duration_since(std::time::Instant::now());
    if !rem.is_zero() {
        std::thread::sleep(rem.min(std::time::Duration::from_millis(50)));
    }
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Duplicate an inherited file descriptor with `FD_CLOEXEC` set atomically
/// (`fcntl(fd, F_DUPFD_CLOEXEC, 0)`), preserving open file flags (`O_APPEND`)
/// and supporting pipes, regular files, and Unix sockets.
pub fn dup_fd_to_file(fd: i32) -> io::Result<std::fs::File> {
    if fd < 0 {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    // SAFETY: `F_DUPFD_CLOEXEC` duplicates an existing fd or returns -1/EBADF.
    let duped = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if duped < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `duped` is a newly created, uniquely owned fd.
    Ok(unsafe { std::os::fd::FromRawFd::from_raw_fd(duped) })
}

/// 상속된 디스크립터를 복제하고 원본도 다음 exec에서 닫히게 한다.
#[cfg(target_os = "linux")]
pub fn dup_inherited_fd_to_file(fd: i32) -> io::Result<std::fs::File> {
    mark_cloexec(fd)?;
    dup_fd_to_file(fd)
}

fn spawn_detached_stdio(cmd: &mut Command, stdin: Stdio) -> io::Result<std::process::Child> {
    cmd.stdin(stdin).stdout(Stdio::null()).stderr(Stdio::null());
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
    cmd.spawn()
}

fn spawn_detached_with(cmd: &mut Command, input: Option<&[u8]>) -> io::Result<()> {
    let (stdin, writer) = match input {
        Some(_) => {
            let (reader, writer) = io::pipe()?;
            set_nonblocking(writer.as_raw_fd())?;
            (Stdio::from(reader), Some(writer))
        }
        None => (Stdio::null(), None),
    };
    let mut intermediate = spawn_detached_stdio(cmd, stdin)?;
    cmd.stdin(Stdio::null());
    let write_res = match (writer, input) {
        (Some(mut w), Some(bytes)) => {
            let mut offset = 0;
            let res = loop {
                if offset >= bytes.len() {
                    break Ok(());
                }
                match w.write(&bytes[offset..]) {
                    Ok(0) => break Ok(()),
                    Ok(n) => offset += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::BrokenPipe
                        ) =>
                    {
                        break Ok(());
                    }
                    Err(e) => break Err(e),
                }
            };
            drop(w);
            res
        }
        _ => Ok(()),
    };
    let _ = intermediate.wait();
    write_res
}

pub fn spawn_detached_with_stdio(cmd: &mut Command, stdin: Stdio) -> io::Result<()> {
    let mut intermediate = spawn_detached_stdio(cmd, stdin)?;
    let _ = intermediate.wait();
    Ok(())
}

/// Spawn `cmd` detached as a double-forked grandchild in its own session (`setsid`) with
/// stdio redirected to `/dev/null`, immediately reaping the intermediate child so callers
/// never accumulate zombie guard processes (CONTRACTS.md §6.6, #114 #3).
pub fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    spawn_detached_with(cmd, None)
}

/// Spawn `cmd` detached like [`spawn_detached`], delivering `input` over a non-blocking stdin pipe
/// so slow or blocked grandchildren never stall the caller.
pub fn spawn_detached_with_input(cmd: &mut Command, input: &[u8]) -> io::Result<()> {
    spawn_detached_with(cmd, Some(input))
}

/// Spawn `cmd` in a new session (`setsid`) and collect its output.
pub fn output_in_new_session(mut cmd: Command) -> io::Result<std::process::Output> {
    // SAFETY: `setsid()` is async-signal-safe and requires only that the child is not a process group leader.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.output()
}

#[cfg(not(target_os = "linux"))]
pub fn enter_directory(cmd: &mut Command, dir: std::os::fd::BorrowedFd<'_>) -> io::Result<()> {
    let dir = rustix::io::fcntl_dupfd_cloexec(dir, 3)?;
    // SAFETY: `fchdir` is async-signal-safe and the closure owns the descriptor it reads.
    unsafe {
        cmd.pre_exec(move || rustix::process::fchdir(&dir).map_err(io::Error::from));
    }
    Ok(())
}

/// Terminate an entire process group (`kill(-pid, SIGKILL)`) when `pid > 1` (#168 M2).
pub fn kill_pgrp(pid: u32) {
    if pid <= 1 {
        return;
    }
    if let Ok(raw) = libc::pid_t::try_from(pid) {
        // SAFETY: signaling a dedicated child process group (`process_group(0)`) with SIGKILL.
        unsafe {
            let _ = libc::kill(-raw, libc::SIGKILL);
        }
    }
}

/// Build a `Command` that executes the exact already-opened, verified regular file `fd`
/// via `/proc/self/fd/<fd>` on Linux. For ELF binaries (`is_shebang == false`), `FD_CLOEXEC`
/// stays set so the kernel opens the fd during `execve` and closes it automatically before
/// entering user space (zero leaked fd). For `#!` scripts (`is_shebang == true`), `FD_CLOEXEC`
/// is cleared only in the forked child so the kernel interpreter can open `/proc/self/fd/<fd>`
/// (#158 B11, #168 m6).
#[cfg(target_os = "linux")]
pub fn command_from_verified_fd(
    fd: &std::os::fd::OwnedFd,
    argv0: &std::path::Path,
    is_shebang: bool,
) -> Command {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let raw_fd = fd.as_raw_fd();
    let mut cmd = Command::new(format!("/proc/self/fd/{raw_fd}"));
    cmd.arg0(argv0);
    if is_shebang {
        // SAFETY: `fcntl(raw_fd, F_SETFD, ...)` is async-signal-safe with zero heap allocation or locks.
        unsafe {
            cmd.pre_exec(move || {
                let flags = libc::fcntl(raw_fd, libc::F_GETFD);
                if flags < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::fcntl(raw_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    cmd
}

/// Non-Linux fallback for [`command_from_verified_fd`].
#[cfg(not(target_os = "linux"))]
pub fn command_from_verified_fd(
    _fd: &std::os::fd::OwnedFd,
    argv0: &std::path::Path,
    _is_shebang: bool,
) -> Command {
    Command::new(argv0)
}

/// Return the current user's login shell from `getpwuid(getuid())` (CONTRACTS.md §14).
pub fn current_user_login_shell() -> Option<String> {
    // SAFETY: `getuid()` is always safe. `getpwuid()` returns either NULL or a pointer to a
    // static passwd struct whose `pw_shell` field is a NUL-terminated C string (or NULL).
    // We copy the bytes immediately into an owned String before returning.
    unsafe {
        let uid = libc::getuid();
        let pw = libc::getpwuid(uid);
        if pw.is_null() {
            return None;
        }
        let shell_ptr = (*pw).pw_shell;
        if shell_ptr.is_null() {
            return None;
        }
        let shell = std::ffi::CStr::from_ptr(shell_ptr).to_str().ok()?.trim();
        (!shell.is_empty()).then(|| shell.to_owned())
    }
}

pub fn named_user_home(login: &str) -> Option<std::path::PathBuf> {
    use std::ffi::{CStr, CString, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    let login = CString::new(login).ok()?;
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buffer = [0u8; 16 * 1024];
    let mut result = std::ptr::null_mut();
    // SAFETY: getpwnam_r에 유효한 쓰기 버퍼를 넘기고, 성공한 조회의 홈 경로만 버퍼가 살아 있는 동안 복사한다.
    unsafe {
        if libc::getpwnam_r(
            login.as_ptr(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut result,
        ) != 0
            || result.is_null()
            || (*result).pw_dir.is_null()
        {
            return None;
        }
        let path = PathBuf::from(OsStr::from_bytes(
            CStr::from_ptr((*result).pw_dir).to_bytes(),
        ));
        path.is_absolute().then_some(path)
    }
}

/// Whether an interrupt arrived since the handlers were installed.
pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst) != 0
}

#[cfg(target_os = "linux")]
pub fn interrupt_signal() -> Option<rustix::process::Signal> {
    rustix::process::Signal::from_named_raw(INTERRUPTED.load(Ordering::SeqCst))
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
    run_inner::<_, ()>(command, limits, confine, on_start, None, true, None)
}

pub enum ParentRun {
    NotStarted(Option<io::Error>),
    Started(io::Result<Outcome>),
}

/// Supervise a command in a helper that must stop its owned descendants if
/// its controller exits. The helper stays alive to complete bounded cleanup.
/// As with [`run`], the helper must have no other children.
pub fn run_for_parent(command: Command, limits: Limits, parent: rustix::process::Pid) -> ParentRun {
    let mut started = false;
    let result = run_inner::<_, ()>(
        command,
        limits,
        || Ok(()),
        &mut |_, _| started = true,
        None,
        true,
        Some(parent),
    );
    if started {
        return ParentRun::Started(result);
    }
    let error = match result {
        Ok(outcome) => outcome.spawn_errno.map(io::Error::from_raw_os_error),
        Err(error) => Some(error),
    };
    ParentRun::NotStarted(error)
}

/// Grade A in-worker-leaf execution (CONTRACTS.md §4.3(3)): runs `command` in
/// its own session (`setsid`) WITHOUT `PR_SET_CHILD_SUBREAPER` and WITHOUT
/// adopted-child PID kills; timeout/interrupt signals strictly `-pgid` only.
pub fn run_observed_pgid_only<F>(
    command: Command,
    limits: Limits,
    confine: F,
    on_start: &mut dyn FnMut(u32, Option<u64>),
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_inner::<_, ()>(command, limits, confine, on_start, None, false, None)
}

/// An identified child waiting before confinement and exec.
///
/// In `StdioMode::Pipe` and non-leaf paths, the child starts a new session so
/// `pgid == pid`. In Grade A `StdioMode::Inherit` mode, the child stays in the
/// supervisor/terminal foreground process group (no `setsid()`), so `pgid` is
/// reported as `0` (not a targetable worker PGID; `Outcome.pgid` is `None`,
/// and Grade A terminates processes strictly via cgroup `leaf.kill()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub boot_epoch: crate::epoch::BootEpoch,
    pub pid: u32,
    pub start_time: u64,
    pub pgid: u32,
    pub group_keeper: Option<crate::groups::GroupKeeperIdentity>,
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
    admit: &mut (dyn FnMut(ProcessIdentity) -> io::Result<()> + Send),
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_admitted_with_guard(command, limits, confine, admit)
}

pub(crate) fn run_admitted_with_guard<F, G>(
    command: Command,
    limits: Limits,
    confine: F,
    admit: Admission<'_, G>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_inner(
        command,
        limits,
        confine,
        &mut |_, _| {},
        Some(admit),
        true,
        None,
    )
}

/// Standard stream handling for Grade A leaf admission (CONTRACTS.md §4.5, M0 K2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StdioMode {
    /// Inherit stdin/stdout/stderr and controlling terminal without `setsid()`.
    Inherit,
    /// Redirect stdin from `/dev/null`, capture stdout/stderr pipes, and start a new session.
    Pipe,
}

/// Outcome of a post-admission leaf cleanup step (CONTRACTS.md §4.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeafCleanupStatus {
    /// `true` iff the leaf is verified empty (or ownership was ceded cleanly).
    pub emptied: bool,
    /// `true` iff the leaf directory was removed (or ownership was ceded).
    pub removed: bool,
}

/// Why post-admission cleanup was triggered for a Grade A supervised leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostCleanupReason {
    ChildExited,
    ParentDied,
    Interrupted,
    TimedOut,
    SetupError,
}

/// Callback signature for caller-verified post-admission leaf cleanup
/// (CONTRACTS.md §4.5: acquire run lock -> verify `<run>/scope/<leaf>.json`
/// receipt ownership -> kill & remove ONLY if still owned).
pub type PostCleanupHook<'a> = &'a mut (
            dyn FnMut(&crate::cgroup::Leaf, PostCleanupReason) -> io::Result<LeafCleanupStatus>
                + Send
        );

/// How a Grade A supervisor tears down its leaf AFTER admission commits
/// (admission byte `1` sent).
///
/// Pre-admission errors/refusals kill the leaf directly. A verified caller
/// removes the empty leaf while it still holds the run lock. Post-admission
/// teardown occurs after the gate lock is released,
/// so `af scope exec` (K3) passes [`LeafPostCleanup::Verified`] to enforce
/// CONTRACTS.md §4.5 run-lock + receipt ownership verification.
pub enum LeafPostCleanup<'a> {
    /// Direct Grade A teardown: `leaf.kill()` -> reap -> `leaf.remove()`.
    /// Appropriate for standalone callers/tests without a run lock or receipt.
    Direct,
    /// Caller-controlled §4.5 teardown hook. `af-sandbox` never calls
    /// `leaf.kill()` or `leaf.remove()` directly after admission commits; it
    /// delegates teardown strictly to this hook.
    Verified(PostCleanupHook<'a>),
}

/// Parameters for Grade A leaf-admitted execution (CONTRACTS.md §4.5, §5.1, §5.4).
pub struct LeafAdmission<'a> {
    pub leaf: &'a crate::cgroup::Leaf,
    pub stdio: StdioMode,
    /// When `true`, install §5.4 Landlock cgroup2 write-blocking (plus
    /// `clone3 -> ENOSYS` seccomp restriction and `Inherit` stdio cgroup2 FD
    /// rejection) in `pre_exec`.
    pub confine: bool,
    /// Maximum time the parent waits to observe the child PID in `leaf.members()`.
    /// Clamped to `limits.timeout`.
    pub join_timeout: Duration,
    /// Optional expected parent PID of the supervisor (captured at process start
    /// so reparenting before entering `run_admitted_in_leaf` is still detected).
    /// When `None`, `getppid()` is captured on entry.
    pub expected_ppid: Option<u32>,
    /// Post-admission cleanup policy (CONTRACTS.md §4.5).
    pub post_cleanup: LeafPostCleanup<'a>,
    /// Optional hook invoked immediately AFTER admission byte `1` is written
    /// (CONTRACTS.md §5.1 step 7: write receipt -> send admit byte -> release
    /// `run.lock`). Never invoked if admission fails or is refused.
    pub after_admit_byte: Option<&'a mut (dyn FnMut() + Send)>,
    /// Optional verified executable fd to preserve across `FdSweep` so Linux
    /// `/proc/self/fd/<fd>` execution works for `#!` shebang scripts as well as ELFs (#158 B11).
    pub verified_exec_fd: Option<i32>,
}

impl<'a> LeafAdmission<'a> {
    /// Construct a [`LeafAdmission`] with `expected_ppid: None`,
    /// `post_cleanup: LeafPostCleanup::Direct`, and `after_admit_byte: None`.
    pub fn new(
        leaf: &'a crate::cgroup::Leaf,
        stdio: StdioMode,
        confine: bool,
        join_timeout: Duration,
    ) -> Self {
        Self {
            leaf,
            stdio,
            confine,
            join_timeout,
            expected_ppid: None,
            post_cleanup: LeafPostCleanup::Direct,
            after_admit_byte: None,
            verified_exec_fd: None,
        }
    }

    /// Preserve a verified read-only executable fd across `FdSweep` so `/proc/self/fd/<fd>`
    /// execution works for `#!` shebang scripts as well as ELF binaries (#158 B11).
    pub fn with_verified_exec_fd(mut self, fd: Option<i32>) -> Self {
        self.verified_exec_fd = fd;
        self
    }

    /// Pin the supervisor's expected parent PID so reparenting before entering
    /// `run_admitted_in_leaf` triggers immediate teardown.
    pub fn with_expected_ppid(mut self, ppid: u32) -> Self {
        self.expected_ppid = Some(ppid);
        self
    }

    /// Delegate post-admission leaf teardown to a caller-supplied §4.5
    /// run-lock / receipt-verified cleanup hook.
    pub fn with_post_cleanup(mut self, hook: PostCleanupHook<'a>) -> Self {
        self.post_cleanup = LeafPostCleanup::Verified(hook);
        self
    }

    /// Run `cb` immediately after admission byte `1` is transmitted to the
    /// child (CONTRACTS.md §5.1 step 7 lock release ordering).
    pub fn with_after_admit_byte(mut self, cb: &'a mut (dyn FnMut() + Send)) -> Self {
        self.after_admit_byte = Some(cb);
        self
    }
}

pub type GroupPostCleanupHook<'a> =
    &'a mut (dyn FnMut(PostCleanupReason) -> io::Result<LeafCleanupStatus> + Send);

pub struct GroupAdmission<'a> {
    pub stdio: StdioMode,
    pub join_timeout: Duration,
    pub expected_ppid: Option<u32>,
    pub after_admit_byte: Option<&'a mut (dyn FnMut() + Send)>,
    pub post_cleanup: Option<GroupPostCleanupHook<'a>>,
    pub before_reap: Option<&'a mut (dyn FnMut(ProcessIdentity) + Send)>,
    pub verified_exec_fd: Option<i32>,
}

impl<'a> GroupAdmission<'a> {
    pub fn new(stdio: StdioMode) -> Self {
        Self {
            stdio,
            join_timeout: Duration::from_secs(5),
            expected_ppid: None,
            after_admit_byte: None,
            post_cleanup: None,
            before_reap: None,
            verified_exec_fd: None,
        }
    }

    pub fn with_join_timeout(mut self, timeout: Duration) -> Self {
        self.join_timeout = timeout;
        self
    }

    pub fn with_expected_ppid(mut self, ppid: u32) -> Self {
        self.expected_ppid = Some(ppid);
        self
    }

    pub fn with_verified_exec_fd(mut self, fd: Option<i32>) -> Self {
        self.verified_exec_fd = fd;
        self
    }

    pub fn with_after_admit_byte(mut self, cb: &'a mut (dyn FnMut() + Send)) -> Self {
        self.after_admit_byte = Some(cb);
        self
    }

    pub fn with_post_cleanup(mut self, hook: GroupPostCleanupHook<'a>) -> Self {
        self.post_cleanup = Some(hook);
        self
    }

    pub fn with_before_reap(mut self, hook: &'a mut (dyn FnMut(ProcessIdentity) + Send)) -> Self {
        self.before_reap = Some(hook);
        self
    }
}

pub fn run_admitted_in_group(
    command: Command,
    limits: Limits,
    opts: GroupAdmission<'_>,
    admit: &mut (dyn FnMut(ProcessIdentity) -> io::Result<()> + Send),
) -> io::Result<Outcome> {
    run_admitted_in_group_confined(command, limits, opts, || Ok(()), admit)
}

#[cfg(target_os = "linux")]
pub(crate) fn run_admitted_in_group_confined<F>(
    command: Command,
    limits: Limits,
    opts: GroupAdmission<'_>,
    confine_extra: F,
    admit: &mut (dyn FnMut(ProcessIdentity) -> io::Result<()> + Send),
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_target_inner(
        command,
        limits,
        TargetAdmission::Group(opts),
        confine_extra,
        false,
        admit,
    )
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn run_admitted_in_group_confined<F>(
    _command: Command,
    _limits: Limits,
    _opts: GroupAdmission<'_>,
    _confine_extra: F,
    _admit: &mut (dyn FnMut(ProcessIdentity) -> io::Result<()> + Send),
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Grade C group admission is only supported on Linux",
    ))
}

pub struct SpawnedPgrp {
    child: std::process::Child,
    pub pid: u32,
    pub pgid: u32,
    pub start_time: u64,
    reaped: bool,
}

impl SpawnedPgrp {
    pub fn take_stdin(&mut self) -> Option<std::process::ChildStdin> {
        self.child.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<std::process::ChildStderr> {
        self.child.stderr.take()
    }

    pub fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }
}

impl Drop for SpawnedPgrp {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            self.reaped = true;
            return;
        }
        let pgid = self.pgid as libc::pid_t;
        if pgid > 1 {
            // SAFETY: signaling the dedicated process group created by setpgid(0, 0).
            unsafe {
                let _ = libc::kill(-pgid, libc::SIGKILL);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.try_wait();
    }
}

pub(crate) unsafe fn spawn_pgrp_piped_with_confinement<F>(
    mut command: Command,
    mut confine: F,
) -> io::Result<SpawnedPgrp>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    use std::os::unix::process::CommandExt as _;

    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: `setpgid(0, 0)` is async-signal-safe and the caller upholds the
    // pre-exec async-signal-safety contract on `confine`.
    unsafe {
        command.pre_exec(move || {
            if libc::setpgid(0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            confine()
        });
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    let Some(start_time) = start_time_of(pid).filter(|t| *t != 0) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other(
            "cannot read spawned child start_time for process-identity verification",
        ));
    };
    Ok(SpawnedPgrp {
        child,
        pid,
        pgid: pid,
        start_time,
        reaped: false,
    })
}

pub fn spawn_pgrp_piped(command: Command) -> io::Result<SpawnedPgrp> {
    // SAFETY: `|| Ok(())` performs no syscalls, locks, or allocations.
    unsafe { spawn_pgrp_piped_with_confinement(command, || Ok(())) }
}

#[cfg(target_os = "macos")]
pub fn terminate_pgrp_quiescent(
    spawned: &mut SpawnedPgrp,
    worktree: Option<&std::path::Path>,
    deadline: Instant,
) -> io::Result<bool> {
    let pid = spawned.pid as libc::pid_t;
    let unique_id = crate::groups::child_unique_id(pid, spawned.start_time);
    let group = crate::groups::WorkerGroup {
        pgid: spawned.pgid as libc::pid_t,
        child: pid,
        child_start: spawned.start_time,
        group_start: Some(spawned.start_time),
        child_unique_id: unique_id,
        worktree,
    };
    let mut term = crate::groups::Termination::worker(group);
    let cleared = term.wait(deadline)?;
    let reaped = wait_reap_until(&mut spawned.child, deadline)?;
    if reaped {
        spawned.reaped = true;
    }
    Ok(cleared && reaped)
}

#[cfg(target_os = "linux")]
pub fn terminate_pgrp_quiescent(
    spawned: &mut SpawnedPgrp,
    _worktree: Option<&std::path::Path>,
    deadline: Instant,
) -> io::Result<bool> {
    let pgid = spawned.pgid as libc::pid_t;
    // SAFETY: signaling the dedicated process group we created via setpgid(0, 0).
    unsafe {
        let _ = libc::kill(-pgid, libc::SIGTERM);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    let grace = Instant::now() + remaining.min(Duration::from_secs(2)) / 2;
    let mut killed = false;
    let mut reaped = spawned.child.try_wait()?.is_some();
    loop {
        if !reaped {
            reaped = spawned.child.try_wait()?.is_some();
        }
        if reaped {
            spawned.reaped = true;
        }
        let group_live = {
            // SAFETY: signal 0 probes whether any member of the process group exists.
            let rc = unsafe { libc::kill(-pgid, 0) };
            rc == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
        };
        if reaped && !group_live {
            return Ok(true);
        }
        let now = Instant::now();
        if !killed && (now >= grace || now >= deadline) {
            // SAFETY: escalating to SIGKILL on our dedicated process group after grace/deadline.
            unsafe {
                let _ = libc::kill(-pgid, libc::SIGKILL);
            }
            killed = true;
        }
        if now >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(20).min(deadline - now));
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn terminate_pgrp_quiescent(
    spawned: &mut SpawnedPgrp,
    _worktree: Option<&std::path::Path>,
    deadline: Instant,
) -> io::Result<bool> {
    let _ = spawned.child.kill();
    let reaped = wait_reap_until(&mut spawned.child, deadline)?;
    if reaped {
        spawned.reaped = true;
    }
    Ok(reaped)
}

#[cfg(not(target_os = "linux"))]
fn wait_reap_until(child: &mut std::process::Child, deadline: Instant) -> io::Result<bool> {
    loop {
        if child.try_wait()?.is_some() {
            return Ok(true);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(10).min(deadline - now));
    }
}

/// Run `command` admitted inside a Grade A cgroup v2 leaf (CONTRACTS.md §4.5,
/// §5.1 steps 5–7, §5.4).
///
/// - Forks on the calling (main) thread so `PR_SET_PDEATHSIG(SIGKILL)` binds to
///   the supervisor thread rather than an ephemeral scoped thread.
/// - Child `pre_exec` order: `PR_SET_PDEATHSIG(SIGKILL)` -> `getppid()` check ->
///   optional `setsid()` (`Pipe` only) -> stdio cgroup2 fd check (`Inherit` +
///   `confine`, fail-closed defense-in-depth per IMPLEMENTER-GUIDE §3.11) ->
///   4-byte `getpid()` disambiguation write -> `leaf.join_self()` -> optional
///   §5.4 Landlock + `clone3 -> ENOSYS` seccomp confinement -> wait for
///   admission byte -> close-on-exec fd sweep.
/// - Parent verifies exact child PID membership via kernel `leaf.members()`
///   (works even when the scope is frozen) before running `admit` and sending
///   the admission byte.
/// - Supervisor sets `PR_SET_PDEATHSIG(SIGTERM)` on itself (restoring prior
///   setting and draining any blocked pending `SIGTERM` on exit) and polls
///   `getppid()` for parent death.
/// - Pre-admission failures kill the leaf directly. Verified callers remove it
///   under their run lock. Post-admission teardown runs via `opts.post_cleanup` (`Direct` or §4.5
///   `Verified` hook; never signaling process groups or calling
///   `kill_remaining_children`).
pub fn run_admitted_in_leaf(
    command: Command,
    limits: Limits,
    opts: LeafAdmission<'_>,
    admit: &mut (dyn FnMut(ProcessIdentity) -> io::Result<()> + Send),
) -> io::Result<Outcome> {
    // SAFETY: `|| Ok(())` performs no allocation, locks, or syscalls.
    unsafe { run_admitted_in_leaf_confined(command, limits, opts, || Ok(()), admit) }
}

/// [`run_admitted_in_leaf`] with an additional `pre_exec` confinement hook
/// (used by [`crate::execute_admitted_in_leaf`]).
///
/// # Safety
/// `confine_extra` runs in the forked child between `fork()` and `exec()`
/// (`CommandExt::pre_exec`). It MUST be async-signal-safe: it must not acquire
/// locks, allocate on the heap, or call non-async-signal-safe libc/Rust APIs.
pub unsafe fn run_admitted_in_leaf_confined<F>(
    command: Command,
    limits: Limits,
    opts: LeafAdmission<'_>,
    confine_extra: F,
    admit: &mut (dyn FnMut(ProcessIdentity) -> io::Result<()> + Send),
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    // SAFETY: forwarding the caller's pre-exec safety contract.
    unsafe {
        run_admitted_in_leaf_with_confinement(command, limits, opts, confine_extra, false, admit)
    }
}

#[cfg(target_os = "linux")]
pub(crate) unsafe fn run_admitted_in_leaf_with_confinement<F>(
    command: Command,
    limits: Limits,
    opts: LeafAdmission<'_>,
    confine_extra: F,
    confine_before_admission: bool,
    admit: Admission<'_>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_target_inner(
        command,
        limits,
        TargetAdmission::Leaf(opts),
        confine_extra,
        confine_before_admission,
        admit,
    )
}

#[cfg(target_os = "macos")]
pub(crate) unsafe fn run_admitted_in_leaf_with_confinement<F>(
    command: Command,
    limits: Limits,
    opts: LeafAdmission<'_>,
    confine_extra: F,
    _confine_before_admission: bool,
    admit: Admission<'_>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    run_leaf_macos(command, limits, opts, confine_extra, admit)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) unsafe fn run_admitted_in_leaf_with_confinement<F>(
    _command: Command,
    _limits: Limits,
    _opts: LeafAdmission<'_>,
    _confine_extra: F,
    _confine_before_admission: bool,
    _admit: Admission<'_>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Grade A cgroup v2 leaf admission is only supported on Linux",
    ))
}

pub(crate) type Admission<'a, G = ()> =
    &'a mut (dyn FnMut(ProcessIdentity) -> io::Result<G> + Send);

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
            sweep_proc_self_fd(mark_cloexec)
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

#[cfg(target_os = "linux")]
fn sweep_proc_self_fd(mut visit: impl FnMut(RawFd) -> io::Result<()>) -> io::Result<()> {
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
            if reclen <= 19 || at + reclen > n as usize {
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
                && fd != dir
                && let Err(error) = visit(fd)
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
    if unsafe { libc::close(dir) } != 0 && result.is_ok() {
        return Err(io::Error::last_os_error());
    }
    result
}

#[cfg(target_os = "linux")]
pub(crate) fn close_inherited_fds_except_lease() -> io::Result<()> {
    for (first, last) in [(0_u32, 2_u32), (4_u32, u32::MAX)] {
        // SAFETY: Valid unsigned descriptor ranges exclude the lease descriptor.
        let rc = unsafe { libc::syscall(libc::SYS_close_range, first, last, 0_u32) };
        if rc != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ENOSYS) {
                return Err(error);
            }
            return sweep_proc_self_fd(|fd| {
                if fd == 3 {
                    return Ok(());
                }
                // SAFETY: The child owns this inherited descriptor from its own FD table.
                if unsafe { libc::close(fd) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    Ok(())
}

fn send_child_bytes(fd: RawFd, bytes: &[u8]) -> io::Result<()> {
    let mut written = 0;
    while written < bytes.len() {
        // SAFETY: the remaining initialized bytes are valid for this write.
        let n = unsafe { libc::write(fd, bytes[written..].as_ptr().cast(), bytes.len() - written) };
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
        written += n as usize;
    }
    Ok(())
}

// Only async-signal-safe syscalls run on the child side of this handshake.
fn child_admission(fd: RawFd, parent_fd: RawFd) -> io::Result<()> {
    // SAFETY: descriptors were allocated before spawn; EOF must detect parent death.
    unsafe { libc::close(parent_fd) };
    send_child_bytes(fd, &std::process::id().to_ne_bytes())?;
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

/// Wait for the single admission release byte (`1`) on `fd`, closing the
/// parent's endpoint first. Async-signal-safe, zero heap allocation.
#[cfg(target_os = "linux")]
fn child_wait_admit(fd: RawFd, parent_fd: RawFd) -> io::Result<()> {
    // SAFETY: descriptors allocated before spawn; parent's endpoint must not
    // survive in the child so parent death yields EOF immediately.
    unsafe { libc::close(parent_fd) };
    let mut release = 0_u8;
    loop {
        // SAFETY: `release` is a valid 1-byte buffer on this stack frame.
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

fn send_admission<G>(channel: &mut UnixStream, guard: G) -> io::Result<()> {
    use std::io::Write;

    let sent = channel.write_all(&[1]);
    drop(guard);
    sent
}

fn spawn_admitted<G>(
    mut command: Command,
    channel: UnixStream,
    boot_epoch: crate::epoch::BootEpoch,
    admit: Admission<'_, G>,
) -> Result<std::process::Child, SpawnFailure> {
    use std::io::Read;
    // Calling (main) thread runs `command.spawn()` so `PR_SET_PDEATHSIG` binds
    // to this long-lived thread, while the scoped thread runs the admission
    // handshake and callback (CONTRACTS.md §4.5, M0 K2 #1).
    std::thread::scope(|scope| {
        let admit_thread = scope.spawn(move || -> (bool, io::Result<()>) {
            // Local owner ensures unwinding the callback closes `channel`
            // BEFORE `scope` finishes, unblocking `command.spawn()` immediately.
            let mut channel = channel;
            let mut callback_ran = false;
            let res = (|| {
                let mut bytes = [0_u8; 4];
                channel.read_exact(&mut bytes)?;
                let pid = u32::from_ne_bytes(bytes);
                let start_time = start_time_of(pid)
                    .ok_or_else(|| io::Error::other("child identity unavailable"))?;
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
                let guard = admit(ProcessIdentity {
                    boot_epoch,
                    pid,
                    start_time,
                    pgid: pid,
                    group_keeper: None,
                })?;
                if interrupted() {
                    return Err(io::Error::from_raw_os_error(libc::EINTR));
                }
                send_admission(&mut channel, guard)
            })();
            drop(channel);
            (callback_ran, res)
        });

        let spawned = command.spawn();
        // Drop `command` immediately so the parent's copy of `child_gate`
        // inside `pre_exec` closes on early spawn failure, waking `admit_thread`.
        drop(command);

        let (callback_ran, accepted) = match admit_thread.join() {
            Ok(pair) => pair,
            Err(payload) => {
                if let Ok(mut child) = spawned {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                std::panic::resume_unwind(payload);
            }
        };

        if let Err(error) = accepted {
            if let Ok(mut child) = spawned {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SpawnFailure::Admission(error));
            }
            if callback_ran {
                return Err(SpawnFailure::Admission(error));
            }
            return match spawned {
                Err(child) if child.raw_os_error() == Some(libc::ECANCELED) => {
                    Err(SpawnFailure::Admission(error))
                }
                Err(error) => Err(SpawnFailure::Spawn(error)),
                Ok(_) => unreachable!(),
            };
        }
        spawned.map_err(SpawnFailure::Spawn)
    })
}

/// RAII guard installing `on_interrupt` for SIGINT/SIGTERM/SIGHUP if they are
/// currently `SIG_DFL` (so `PR_SET_PDEATHSIG(SIGTERM)` triggers clean Grade A
/// leaf teardown rather than immediate termination), sharing refcount state
/// with [`interrupt_handlers`] and restoring prior handlers on final drop.
#[cfg(target_os = "linux")]
struct TempInterruptGuard;

#[cfg(target_os = "linux")]
impl TempInterruptGuard {
    fn install() -> Self {
        let mut state = INTERRUPT_SIG_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.explicit_refs == 0 && state.temp_refs == 0 {
            INTERRUPTED.store(0, Ordering::Release);
        }
        install_interrupt_sigs_locked(&mut state, true);
        state.temp_refs += 1;
        Self
    }
}

#[cfg(target_os = "linux")]
impl Drop for TempInterruptGuard {
    fn drop(&mut self) {
        let mut state = INTERRUPT_SIG_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.temp_refs = state.temp_refs.saturating_sub(1);
        restore_interrupt_sigs_if_unused_locked(&mut state);
    }
}

/// RAII guard setting `PR_SET_PDEATHSIG(SIGTERM)` on the supervisor thread and
/// restoring the previous setting on drop. Must be declared AFTER
/// [`TempInterruptGuard`] so `PR_SET_PDEATHSIG` is cleared and any blocked
/// pending `SIGTERM` from parent death is drained BEFORE `SIGTERM` reverts to
/// `SIG_DFL`.
///
/// Note: Linux `PR_SET_PDEATHSIG` triggers when the *parent thread* that
/// forked this process exits; callers should spawn supervisors from a thread
/// that outlives supervision (or pass `expected_ppid` accordingly).
#[cfg(target_os = "linux")]
struct PdeathsigGuard {
    prev: libc::c_int,
    initial_ppid: libc::pid_t,
}

#[cfg(target_os = "linux")]
impl PdeathsigGuard {
    fn install_sigterm(initial_ppid: libc::pid_t) -> io::Result<Self> {
        let mut prev: libc::c_int = 0;
        // SAFETY: PR_GET_PDEATHSIG writes a c_int to arg2; args 3-5 are 0.
        if unsafe {
            libc::prctl(
                libc::PR_GET_PDEATHSIG,
                (&mut prev as *mut libc::c_int) as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: PR_SET_PDEATHSIG takes signal as c_ulong; args 3-5 are 0.
        if unsafe {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { prev, initial_ppid })
    }
}

#[cfg(target_os = "linux")]
impl Drop for PdeathsigGuard {
    fn drop(&mut self) {
        // SAFETY: restoring previous PR_SET_PDEATHSIG value on thread exit.
        unsafe {
            let _ = libc::prctl(
                libc::PR_SET_PDEATHSIG,
                self.prev as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            );
            // If the caller had SIGTERM blocked while our parent died,
            // PR_SET_PDEATHSIG(SIGTERM) may have queued a pending SIGTERM that
            // would later kill the caller once SIG_DFL is restored and unblocked.
            // Drain that pending SIGTERM without blocking.
            if libc::getppid() != self.initial_ppid {
                let mut cur_mask: libc::sigset_t = std::mem::zeroed();
                let mut pending: libc::sigset_t = std::mem::zeroed();
                if libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut cur_mask) == 0
                    && libc::sigismember(&cur_mask, libc::SIGTERM) == 1
                    && libc::sigpending(&mut pending) == 0
                    && libc::sigismember(&pending, libc::SIGTERM) == 1
                {
                    let mut term_set: libc::sigset_t = std::mem::zeroed();
                    libc::sigemptyset(&mut term_set);
                    libc::sigaddset(&mut term_set, libc::SIGTERM);
                    let zero_ts = libc::timespec {
                        tv_sec: 0,
                        tv_nsec: 0,
                    };
                    let _ = libc::sigtimedwait(&term_set, std::ptr::null_mut(), &zero_ts);
                }
            }
        }
    }
}

/// Full leaf-lifetime in-process lock keyed by leaf directory `(st_dev, st_ino)`.
/// Prevents two threads in the same process from concurrently admitting or
/// tearing down the exact same leaf, rejects same-thread re-entrant calls
/// immediately (no self-deadlock), and bounds waiting by `deadline`.
#[cfg(target_os = "linux")]
struct LeafSpawnLock {
    id: (u64, u64),
}

#[cfg(target_os = "linux")]
type LeafSpawnRegistry = (
    std::sync::Mutex<std::collections::BTreeMap<(u64, u64), std::thread::ThreadId>>,
    std::sync::Condvar,
);

#[cfg(target_os = "linux")]
static ACTIVE_LEAF_SPAWNS: std::sync::LazyLock<LeafSpawnRegistry> =
    std::sync::LazyLock::new(|| {
        (
            std::sync::Mutex::new(std::collections::BTreeMap::new()),
            std::sync::Condvar::new(),
        )
    });

#[cfg(target_os = "linux")]
impl LeafSpawnLock {
    fn try_acquire(id: (u64, u64), deadline: Instant) -> io::Result<Self> {
        let me = std::thread::current().id();
        let (lock, cvar) = &*ACTIVE_LEAF_SPAWNS;
        let mut active = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if let Some(&owner) = active.get(&id) {
                if owner == me {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "re-entrant admission on the same cgroup leaf",
                    ));
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "timed out waiting for in-process leaf lock",
                    ));
                }
                let remaining = deadline.saturating_duration_since(now);
                let (guard, _) = cvar
                    .wait_timeout(active, remaining)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                active = guard;
                continue;
            }
            active.insert(id, me);
            return Ok(Self { id });
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for LeafSpawnLock {
    fn drop(&mut self) {
        let (lock, cvar) = &*ACTIVE_LEAF_SPAWNS;
        let mut active = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        active.remove(&self.id);
        cvar.notify_all();
    }
}

/// Async-signal-safe, fail-closed check refusing any open `cgroup2` (or
/// unverifiable) descriptor on stdio FDs `0..=2` in confined
/// `StdioMode::Inherit` launches (defense-in-depth for CONTRACTS.md §5.4 /
/// IMPLEMENTER-GUIDE §3.11). Only closed descriptors (`EBADF`) or descriptors
/// verified by `fstatfs` to have `f_type != CGROUP2_SUPER_MAGIC` are allowed.
#[cfg(target_os = "linux")]
fn check_no_cgroup2_stdio() -> io::Result<()> {
    for fd in 0..=2 {
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `fstatfs` is a raw syscall writing into our stack `statfs`.
        let rc = unsafe { libc::fstatfs(fd, &mut st) };
        if rc == 0 {
            #[allow(clippy::unnecessary_cast)]
            if (st.f_type as u64) == crate::landlock::CGROUP2_SUPER_MAGIC {
                return Err(io::Error::from_raw_os_error(libc::EPERM));
            }
        } else {
            let err = errno();
            if err != libc::EBADF {
                return Err(io::Error::from_raw_os_error(err));
            }
        }
    }
    Ok(())
}

/// SAFETY helper for `libc::getppid()` (always safe, never fails on Linux).
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[inline]
fn current_ppid() -> libc::pid_t {
    // SAFETY: `getppid(2)` has no preconditions and never fails.
    unsafe { libc::getppid() }
}

#[cfg(target_os = "linux")]
fn channel_peer_closed(fd: RawFd) -> bool {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLHUP | libc::POLLERR,
        revents: 0,
    };
    // SAFETY: valid single pollfd on stack.
    let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
    rc > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR)) != 0
}

#[cfg(target_os = "linux")]
fn read_admission_bytes<const N: usize>(
    channel_fd: RawFd,
    initial_ppid: libc::pid_t,
    spawn_done: &AtomicBool,
    deadline: Instant,
) -> io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    let mut off = 0usize;
    while off < buf.len() {
        if interrupted() || current_ppid() != initial_ppid {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for child on admission channel",
            ));
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, 5) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: channel_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: valid single pollfd on stack.
        let prc = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
        if prc < 0 {
            if errno() == libc::EINTR {
                continue;
            }
            return Err(io::Error::last_os_error());
        }
        if prc == 0 {
            if spawn_done.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "child exited during admission handshake",
                ));
            }
            continue;
        }
        if (pfd.revents & libc::POLLIN) != 0 {
            // SAFETY: `buf[off..]` is a valid writable slice.
            let n =
                unsafe { libc::read(channel_fd, buf[off..].as_mut_ptr().cast(), buf.len() - off) };
            if n > 0 {
                off += n as usize;
                continue;
            }
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "admission channel closed during child handshake",
                ));
            }
            if errno() == libc::EINTR {
                continue;
            }
            return Err(io::Error::last_os_error());
        }
        if (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "child exited during admission handshake",
            ));
        }
    }
    Ok(buf)
}

#[cfg(target_os = "linux")]
fn read_exact_child_pid(
    channel_fd: RawFd,
    initial_ppid: libc::pid_t,
    spawn_done: &AtomicBool,
    deadline: Instant,
) -> io::Result<u32> {
    let raw = libc::pid_t::from_le_bytes(read_admission_bytes(
        channel_fd,
        initial_ppid,
        spawn_done,
        deadline,
    )?);
    u32::try_from(raw)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| io::Error::other(format!("invalid child pid {raw} on admission channel")))
}

/// Poll kernel `leaf.members()` until `exact_pid` appears in `<leaf>/cgroup.procs`
/// (works even when the scope is frozen because membership is observed from the
/// kernel rather than any post-join child notification).
#[cfg(target_os = "linux")]
fn wait_exact_pid_in_leaf(
    leaf: &crate::cgroup::Leaf,
    params: &LeafSpawnParams<'_>,
    exact_pid: u32,
    my_pid: u32,
    channel_fd: RawFd,
    spawn_done: &AtomicBool,
    deadline: Instant,
) -> io::Result<ProcessIdentity> {
    let mut poll_step = Duration::from_micros(100);
    let max_step = Duration::from_millis(5);
    loop {
        let members = leaf.members()?;
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for exact child pid in leaf.members()",
            ));
        }
        if members.contains(&exact_pid)
            && let Some((ppid, pgid, start_time)) = ppid_and_pgrp_of(exact_pid)
            && ppid == my_pid
        {
            return Ok(ProcessIdentity {
                boot_epoch: params.boot_epoch,
                pid: exact_pid,
                start_time,
                pgid: if params.inherit_stdio { 0 } else { pgid },
                group_keeper: None,
            });
        }
        if interrupted() || current_ppid() != params.initial_ppid {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        if spawn_done.load(Ordering::Acquire) || channel_peer_closed(channel_fd) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "child exited before appearing in leaf.members()",
            ));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for exact child pid in leaf.members()",
            ));
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(poll_step.min(remaining));
        poll_step = (poll_step * 2).min(max_step);
    }
}

/// Kill the leaf (and, if known, our own direct child `exact_pid`) repeatedly
/// until the calling thread's `Command::spawn()` has returned (`spawn_done == true`),
/// strictly bounded by `kill_deadline` so a persistent error or pre-join child
/// hang can never deadlock the supervisor.
#[cfg(target_os = "linux")]
fn kill_leaf_until_spawn_done(
    leaf: &crate::cgroup::Leaf,
    exact_pid: Option<u32>,
    spawn_done: &AtomicBool,
    kill_deadline: Instant,
) -> io::Result<bool> {
    let mut step = Duration::from_micros(200);
    let max_step = Duration::from_millis(5);
    let mut last_res: io::Result<bool> = Ok(false);
    while !spawn_done.load(Ordering::Acquire) {
        let now = Instant::now();
        if now >= kill_deadline {
            return last_res;
        }
        let slice_dl = (now + Duration::from_millis(50)).min(kill_deadline);
        last_res = leaf.kill(slice_dl);
        // If our direct child hung before `join_self()` or `leaf.kill()` failed,
        // signal ONLY our own direct child pid (verified ppid == self) so its
        // CLOEXEC exec pipe closes and `Command::spawn()` unblocks.
        if !spawn_done.load(Ordering::Acquire)
            && let Some(pid) = exact_pid
            && let Some((ppid, _, _)) = ppid_and_pgrp_of(pid)
            && ppid == std::process::id()
            && let Ok(raw) = libc::pid_t::try_from(pid)
        {
            // SAFETY: signaling our own verified direct child PID.
            unsafe {
                let _ = libc::kill(raw, libc::SIGKILL);
            }
        }
        if spawn_done.load(Ordering::Acquire) {
            break;
        }
        let rem = kill_deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return last_res;
        }
        std::thread::sleep(step.min(rem));
        step = (step * 2).min(max_step);
    }
    let final_dl = Instant::now() + KILL_REAP_LIMIT.min(Duration::from_secs(2));
    leaf.kill(final_dl)
}

/// Bounded reap for `std::process::Child` so reject/mismatch/unwind paths never
/// block indefinitely on `Child::wait()`.
#[cfg(target_os = "linux")]
fn reap_child_bounded(
    child: &mut std::process::Child,
    limit: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + limit;
    let mut step = Duration::from_millis(1);
    let max_step = Duration::from_millis(5);
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Some(st),
            Ok(None) => {}
            Err(_) => return None,
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        std::thread::sleep(step.min(deadline.saturating_duration_since(now)));
        step = (step * 2).min(max_step);
    }
}

/// RAII guard that unconditionally flips `spawn_done = true` when dropped,
/// ensuring even an unwind inside `Command::spawn()` wakes `admit_thread`
/// before `std::thread::scope` joins it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct SpawnDoneGuard<'a>(&'a AtomicBool);

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for SpawnDoneGuard<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[cfg(target_os = "linux")]
enum TargetAdmission<'a> {
    Leaf(LeafAdmission<'a>),
    Group(GroupAdmission<'a>),
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
enum TargetCleanupPolicy<'a> {
    Leaf(LeafPostCleanup<'a>),
    #[cfg(target_os = "linux")]
    GroupDirect,
    #[cfg(target_os = "linux")]
    GroupVerified(GroupPostCleanupHook<'a>),
}

#[cfg(target_os = "linux")]
fn signal_group_safe(pgid: u32, self_pgid: u32, sig: rustix::process::Signal) {
    if pgid <= 1 || pgid == self_pgid {
        return;
    }
    if let Ok(raw) = i32::try_from(pgid)
        && let Some(p) = rustix::process::Pid::from_raw(raw)
    {
        let _ = rustix::process::kill_process_group(p, sig);
    }
}

#[cfg(target_os = "linux")]
fn pgrp_is_empty(pgid: u32) -> bool {
    if pgid <= 1 {
        return true;
    }
    let Ok(pgid_t) = libc::pid_t::try_from(pgid) else {
        return true;
    };
    let g = Group {
        pid: pgid_t,
        pgid,
        status: None,
    };
    g.empty()
}

#[cfg(target_os = "linux")]
fn wait_exact_pid_in_group(
    params: &LeafSpawnParams<'_>,
    exact_pid: u32,
    my_pid: u32,
    channel_fd: RawFd,
    spawn_done: &AtomicBool,
    deadline: Instant,
) -> io::Result<ProcessIdentity> {
    let mut poll_step = Duration::from_micros(100);
    let max_step = Duration::from_millis(5);
    loop {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for exact child pid group",
            ));
        }
        if let Some(st) = proc_stat_of(exact_pid)
            && st.ppid == my_pid
            && st.pgrp == exact_pid
            && st.pgrp != params.self_pgid
        {
            return Ok(ProcessIdentity {
                boot_epoch: params.boot_epoch,
                pid: exact_pid,
                start_time: st.start_time,
                pgid: st.pgrp,
                group_keeper: None,
            });
        }
        if interrupted() || current_ppid() != params.initial_ppid {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        if spawn_done.load(Ordering::Acquire) || channel_peer_closed(channel_fd) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "child exited before establishing process group",
            ));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for exact child pid group",
            ));
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(poll_step.min(remaining));
        poll_step = (poll_step * 2).min(max_step);
    }
}

#[cfg(target_os = "linux")]
fn kill_direct_child(pid: u32, start_time: u64, deadline: Instant) {
    if let Some(stat) = proc_stat_of(pid)
        && stat.ppid == std::process::id()
        && start_time == stat.start_time
    {
        crate::groups::signal_verified_pid(
            pid,
            stat.start_time,
            rustix::process::Signal::KILL,
            deadline,
        );
    }
}

#[cfg(target_os = "linux")]
fn kill_group_until_spawn_done(
    exact_pid: Option<u32>,
    self_pgid: u32,
    spawn_done: &AtomicBool,
    kill_deadline: Instant,
) -> io::Result<bool> {
    let mut step = Duration::from_micros(200);
    let max_step = Duration::from_millis(5);
    while !spawn_done.load(Ordering::Acquire) {
        if Instant::now() >= kill_deadline {
            return Ok(false);
        }
        if let Some(pid) = exact_pid
            && let Some(st) = proc_stat_of(pid)
            && st.ppid == std::process::id()
        {
            if st.pgrp == pid {
                signal_group_safe(st.pgrp, self_pgid, rustix::process::Signal::KILL);
            }
            if let Ok(raw) = i32::try_from(pid)
                && let Some(p) = rustix::process::Pid::from_raw(raw)
            {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
            }
        }
        if spawn_done.load(Ordering::Acquire) {
            break;
        }
        let rem = kill_deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Ok(false);
        }
        std::thread::sleep(step.min(rem));
        step = (step * 2).min(max_step);
    }
    if let Some(pid) = exact_pid {
        signal_group_safe(pid, self_pgid, rustix::process::Signal::KILL);
        return Ok(pgrp_is_empty(pid));
    }
    Ok(true)
}

#[cfg(target_os = "linux")]
fn run_phase2_verified_loop<F>(
    exact_pid: u32,
    exact_start_time: u64,
    spawn_done: &AtomicBool,
    mut call_hook: F,
) -> io::Result<LeafCleanupStatus>
where
    F: FnMut() -> io::Result<LeafCleanupStatus>,
{
    let budget_deadline = Instant::now() + Duration::from_secs(2);
    let mut step = Duration::from_millis(20);
    let max_step = Duration::from_millis(200);
    let last_res = loop {
        let call_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut call_hook));
        let res = match call_res {
            Ok(Ok(st)) => {
                if st.emptied || spawn_done.load(Ordering::Acquire) {
                    break Ok(st);
                }
                Ok(st)
            }
            Ok(Err(e)) => {
                if spawn_done.load(Ordering::Acquire) {
                    break Err(e);
                }
                Err(e)
            }
            Err(_) => {
                // Never bypass §4.5 with blind leaf.kill() on hook panic!
                break Err(io::Error::other("verified post-cleanup hook panicked"));
            }
        };
        let now = Instant::now();
        if now >= budget_deadline {
            break res;
        }
        std::thread::sleep(step.min(budget_deadline.saturating_duration_since(now)));
        step = (step * 2).min(max_step);
    };

    // If `Command::spawn()` is STILL blocked on the pre-exec CLOEXEC
    // pipe after the bounded Verified budget, signal ONLY our own
    // verified direct child PID (`ppid == self`) — NEVER the leaf —
    // so `spawn()` unblocks cleanly without violating §4.5.
    let unblock_deadline = Instant::now() + Duration::from_secs(2);
    while !spawn_done.load(Ordering::Acquire) && Instant::now() < unblock_deadline {
        kill_direct_child(exact_pid, exact_start_time, unblock_deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    last_res
}

#[cfg(target_os = "linux")]
struct LeafSpawnParams<'a> {
    leaf: Option<&'a crate::cgroup::Leaf>,
    keeper_slot: &'a std::sync::Mutex<Option<crate::groups::GroupKeeper>>,
    keeper_confirmation: Option<UnixStream>,
    self_pgid: u32,
    initial_ppid: libc::pid_t,
    inherit_stdio: bool,
    confine_before_admission: bool,
    join_deadline: Instant,
    overall_deadline: Instant,
    boot_epoch: crate::epoch::BootEpoch,
}

/// Pre-admission RAII guard: if any fallible setup step before admission
/// commits (byte `1` sent) returns early, kills and removes the leaf cleanly
/// (CONTRACTS.md §5.1 step 5).
#[cfg(target_os = "linux")]
struct PreAdmitLeafGuard<'a> {
    leaf: Option<&'a crate::cgroup::Leaf>,
    admitted: &'a AtomicBool,
    remove_unadmitted: bool,
}

#[cfg(target_os = "linux")]
impl Drop for PreAdmitLeafGuard<'_> {
    fn drop(&mut self) {
        if !self.admitted.load(Ordering::Acquire)
            && let Some(leaf) = self.leaf
        {
            let _ = leaf.kill(Instant::now() + KILL_REAP_LIMIT);
            if self.remove_unadmitted {
                let _ = leaf.remove();
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct SpawnUnblockGuard<'a> {
    leaf: Option<&'a crate::cgroup::Leaf>,
    exact_pid: &'a std::sync::atomic::AtomicU32,
    exact_start_time: &'a std::sync::atomic::AtomicU64,
    spawn_done: &'a AtomicBool,
    armed: bool,
}

#[cfg(target_os = "linux")]
impl Drop for SpawnUnblockGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let pid = self.exact_pid.load(Ordering::Acquire);
            if let Some(leaf) = self.leaf {
                let _ = kill_leaf_until_spawn_done(
                    leaf,
                    (pid > 0).then_some(pid),
                    self.spawn_done,
                    Instant::now() + KILL_REAP_LIMIT,
                );
            } else {
                kill_direct_child(
                    pid,
                    self.exact_start_time.load(Ordering::Acquire),
                    Instant::now() + KILL_REAP_LIMIT,
                );
            }
        }
    }
}

/// Runs post-admission leaf cleanup strictly respecting [`LeafPostCleanup::Direct`]
/// vs [`LeafPostCleanup::Verified`] (CONTRACTS.md §4.5). Never falls back to
/// blind `leaf.kill()`/`leaf.remove()` if a `Verified` hook refuses, errors, or
/// panics.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct PostCleanupRunner<'a> {
    leaf: Option<&'a crate::cgroup::Leaf>,
    #[cfg(target_os = "linux")]
    self_pgid: u32,
    #[cfg(target_os = "linux")]
    group_pgid: std::sync::atomic::AtomicU32,
    was_direct: AtomicBool,
    policy: std::sync::Mutex<Option<TargetCleanupPolicy<'a>>>,
    result: std::sync::Mutex<Option<io::Result<LeafCleanupStatus>>>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl<'a> PostCleanupRunner<'a> {
    fn new(
        leaf: Option<&'a crate::cgroup::Leaf>,
        self_pgid: u32,
        policy: TargetCleanupPolicy<'a>,
    ) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = self_pgid;
        #[cfg(target_os = "linux")]
        let was_direct = matches!(
            policy,
            TargetCleanupPolicy::Leaf(LeafPostCleanup::Direct) | TargetCleanupPolicy::GroupDirect
        );
        #[cfg(not(target_os = "linux"))]
        let was_direct = matches!(policy, TargetCleanupPolicy::Leaf(LeafPostCleanup::Direct));
        Self {
            leaf,
            #[cfg(target_os = "linux")]
            self_pgid,
            #[cfg(target_os = "linux")]
            group_pgid: std::sync::atomic::AtomicU32::new(0),
            was_direct: AtomicBool::new(was_direct),
            policy: std::sync::Mutex::new(Some(policy)),
            result: std::sync::Mutex::new(None),
        }
    }

    #[cfg(target_os = "linux")]
    fn set_group_pgid(&self, pgid: u32) {
        self.group_pgid.store(pgid, Ordering::Release);
    }

    /// Execute Phase 2 post-admit cleanup while `Command::spawn()` has not yet
    /// returned (`!spawn_done`).
    ///
    /// - `Direct`: runs `kill_leaf_until_spawn_done`.
    /// - `Verified`: retries the caller's §4.5 hook with short backoff up to a
    ///   bounded budget while `!spawn_done` and the hook returns `emptied: false`
    ///   or `Err` (catching panics without falling back to blind `leaf.kill()`).
    ///   If `spawn_done` is still false after the budget, sends `SIGKILL` ONLY
    ///   to our own verified direct child PID (`exact_pid`, never the leaf!) so
    ///   `Command::spawn()` never deadlocks while respecting §4.5 ownership.
    #[cfg(target_os = "linux")]
    fn run_for_phase2(
        &self,
        reason: PostCleanupReason,
        exact_pid: u32,
        exact_start_time: u64,
        spawn_done: &AtomicBool,
    ) -> io::Result<LeafCleanupStatus> {
        let taken = self
            .policy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(policy) = taken else {
            return self.cached_result();
        };

        let outcome = match policy {
            TargetCleanupPolicy::Leaf(LeafPostCleanup::Direct) => {
                let Some(leaf) = self.leaf else {
                    return Ok(LeafCleanupStatus {
                        emptied: false,
                        removed: false,
                    });
                };
                let emptied = kill_leaf_until_spawn_done(
                    leaf,
                    Some(exact_pid),
                    spawn_done,
                    Instant::now() + KILL_REAP_LIMIT,
                )
                .unwrap_or(false);
                let removed = leaf.remove().unwrap_or(false);
                Ok(LeafCleanupStatus { emptied, removed })
            }
            TargetCleanupPolicy::GroupDirect => {
                let emptied = kill_group_until_spawn_done(
                    Some(exact_pid),
                    self.self_pgid,
                    spawn_done,
                    Instant::now() + KILL_REAP_LIMIT,
                )
                .unwrap_or(false);
                Ok(LeafCleanupStatus {
                    emptied,
                    removed: emptied,
                })
            }
            TargetCleanupPolicy::Leaf(LeafPostCleanup::Verified(hook)) => {
                let Some(leaf) = self.leaf else {
                    return Ok(LeafCleanupStatus {
                        emptied: false,
                        removed: false,
                    });
                };
                run_phase2_verified_loop(exact_pid, exact_start_time, spawn_done, || {
                    hook(leaf, reason)
                })
            }
            TargetCleanupPolicy::GroupVerified(hook) => {
                run_phase2_verified_loop(exact_pid, exact_start_time, spawn_done, || hook(reason))
            }
        };

        self.store_result(&outcome);
        outcome
    }

    fn run_once(
        &self,
        reason: PostCleanupReason,
        raw_pid: Option<libc::pid_t>,
        child_status: &mut Option<libc::c_int>,
    ) -> io::Result<LeafCleanupStatus> {
        let taken = self
            .policy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(policy) = taken else {
            let mut guard = self
                .result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let is_direct = self.was_direct.load(Ordering::Acquire);
            if let Some(pid) = raw_pid {
                let should_wait = matches!(
                    guard.as_ref(),
                    Some(Ok(LeafCleanupStatus { emptied: true, .. }))
                );
                if should_wait {
                    let reap_deadline = Instant::now() + Duration::from_secs(2);
                    while child_status.is_none() && Instant::now() < reap_deadline {
                        reap_direct_child(pid, child_status);
                        if child_status.is_some() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                } else {
                    reap_direct_child(pid, child_status);
                }
            }
            if is_direct
                && let Some(leaf) = self.leaf
                && let Some(Ok(st)) = guard.as_mut()
                && !st.removed
            {
                st.removed = leaf.remove().unwrap_or(false);
            }
            return match guard.as_ref() {
                Some(Ok(st)) => Ok(*st),
                Some(Err(e)) => Err(io::Error::new(e.kind(), e.to_string())),
                None => Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                }),
            };
        };

        let outcome = match policy {
            TargetCleanupPolicy::Leaf(LeafPostCleanup::Direct) => {
                let Some(leaf) = self.leaf else {
                    return Ok(LeafCleanupStatus {
                        emptied: false,
                        removed: false,
                    });
                };
                let emptied = leaf.kill(Instant::now() + KILL_REAP_LIMIT).unwrap_or(false);
                if let Some(pid) = raw_pid {
                    let reap_deadline = Instant::now() + Duration::from_secs(2);
                    while child_status.is_none() && Instant::now() < reap_deadline {
                        reap_direct_child(pid, child_status);
                        if child_status.is_some() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                let removed = leaf.remove().unwrap_or(false);
                Ok(LeafCleanupStatus { emptied, removed })
            }
            #[cfg(target_os = "linux")]
            TargetCleanupPolicy::GroupDirect => {
                let pgid = self.group_pgid.load(Ordering::Acquire);
                signal_group_safe(pgid, self.self_pgid, rustix::process::Signal::TERM);
                let term_dl = Instant::now() + Duration::from_secs(2);
                while !pgrp_is_empty(pgid) && Instant::now() < term_dl {
                    if let Some(pid) = raw_pid {
                        reap_direct_child(pid, child_status);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                if !pgrp_is_empty(pgid) {
                    signal_group_safe(pgid, self.self_pgid, rustix::process::Signal::KILL);
                    let kill_dl = Instant::now() + KILL_REAP_LIMIT;
                    while !pgrp_is_empty(pgid) && Instant::now() < kill_dl {
                        if let Some(pid) = raw_pid {
                            reap_direct_child(pid, child_status);
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                if let Some(pid) = raw_pid {
                    reap_direct_child(pid, child_status);
                }
                let emptied = pgrp_is_empty(pgid);
                Ok(LeafCleanupStatus {
                    emptied,
                    removed: emptied,
                })
            }
            TargetCleanupPolicy::Leaf(LeafPostCleanup::Verified(hook)) => {
                let Some(leaf) = self.leaf else {
                    return Ok(LeafCleanupStatus {
                        emptied: false,
                        removed: false,
                    });
                };
                let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    hook(leaf, reason)
                })) {
                    Ok(r) => r,
                    Err(_) => Err(io::Error::other("verified post-cleanup hook panicked")),
                };
                if let Some(pid) = raw_pid {
                    let should_wait = matches!(res, Ok(LeafCleanupStatus { emptied: true, .. }));
                    if should_wait {
                        let reap_budget = if reason == PostCleanupReason::Interrupted {
                            Duration::from_millis(200)
                        } else {
                            Duration::from_secs(2)
                        };
                        let reap_deadline = Instant::now() + reap_budget;
                        while child_status.is_none() && Instant::now() < reap_deadline {
                            reap_direct_child(pid, child_status);
                            if child_status.is_some() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    } else {
                        reap_direct_child(pid, child_status);
                    }
                }
                res
            }
            #[cfg(target_os = "linux")]
            TargetCleanupPolicy::GroupVerified(hook) => {
                let res =
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(reason))) {
                        Ok(r) => r,
                        Err(_) => Err(io::Error::other("verified post-cleanup hook panicked")),
                    };
                if let Some(pid) = raw_pid {
                    let should_wait = matches!(res, Ok(LeafCleanupStatus { emptied: true, .. }));
                    if should_wait {
                        let reap_budget = if reason == PostCleanupReason::Interrupted {
                            Duration::from_millis(200)
                        } else {
                            Duration::from_secs(2)
                        };
                        let reap_deadline = Instant::now() + reap_budget;
                        while child_status.is_none() && Instant::now() < reap_deadline {
                            reap_direct_child(pid, child_status);
                            if child_status.is_some() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    } else {
                        reap_direct_child(pid, child_status);
                    }
                }
                res
            }
        };

        self.store_result(&outcome);
        outcome
    }

    fn store_result(&self, outcome: &io::Result<LeafCleanupStatus>) {
        let mut cached = self
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match outcome {
            Ok(st) => *cached = Some(Ok(*st)),
            Err(e) => *cached = Some(Err(io::Error::new(e.kind(), e.to_string()))),
        }
    }

    #[cfg(target_os = "linux")]
    fn cached_result(&self) -> io::Result<LeafCleanupStatus> {
        let guard = self
            .result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match guard.as_ref() {
            Some(Ok(st)) => Ok(*st),
            Some(Err(e)) => Err(io::Error::new(e.kind(), e.to_string())),
            None => Ok(LeafCleanupStatus {
                emptied: false,
                removed: false,
            }),
        }
    }
}

/// RAII guard for post-admission setup errors or post-admit unwinds inside
/// `spawn_admitted_in_leaf` / `set_nonblocking()`. Delegates strictly to
/// [`PostCleanupRunner`] (never bypassing §4.5 `Verified` policy) and is
/// disarmed ONLY AFTER the normal teardown call completes.
#[cfg(target_os = "linux")]
struct LeafPostCleanupGuard<'r, 'a> {
    runner: &'r PostCleanupRunner<'a>,
    admitted: &'r AtomicBool,
    raw_pid: Option<libc::pid_t>,
    armed: bool,
}

#[cfg(target_os = "linux")]
impl Drop for LeafPostCleanupGuard<'_, '_> {
    fn drop(&mut self) {
        if self.armed && self.admitted.load(Ordering::Acquire) {
            let mut st = None;
            let _ = self
                .runner
                .run_once(PostCleanupReason::SetupError, self.raw_pid, &mut st);
        }
    }
}

/// Bounded final drain of buffered stdout/stderr bytes so an escaped
/// descendant holding pipe write ends open (e.g. `confine=false`) can never
/// hang supervisor exit. Subtracts actual bytes read (`n`) and sets
/// `truncated = true` if reading stops due to cap or deadline before EOF
/// (preserving regression ledger #186).
fn drain_final_bounded(
    out: &mut Stream,
    err: &mut Stream,
    limit: usize,
    max_time: Duration,
    max_bytes_each: usize,
) {
    let deadline = Instant::now() + max_time;
    let mut out_left = max_bytes_each;
    let mut err_left = max_bytes_each;
    let mut out_hit_cap = false;
    let mut err_hit_cap = false;
    let mut hit_deadline = false;
    while (out.fd.is_some() && out_left > 0) || (err.fd.is_some() && err_left > 0) {
        let mut progressed = false;
        if out.fd.is_some() && out_left > 0 {
            let chunk = out_left.min(64 * 1024);
            let (read_n, more) = out.drain_bounded(limit, chunk);
            out_left = out_left.saturating_sub(read_n);
            if more {
                progressed = true;
                if out_left == 0 {
                    out_hit_cap = true;
                }
            }
        }
        if err.fd.is_some() && err_left > 0 {
            let chunk = err_left.min(64 * 1024);
            let (read_n, more) = err.drain_bounded(limit, chunk);
            err_left = err_left.saturating_sub(read_n);
            if more {
                progressed = true;
                if err_left == 0 {
                    err_hit_cap = true;
                }
            }
        }
        if !progressed {
            break;
        }
        if Instant::now() >= deadline {
            hit_deadline = true;
            break;
        }
    }
    if out.fd.is_some() && (out_hit_cap || hit_deadline) {
        out.truncated = true;
    }
    if err.fd.is_some() && (err_hit_cap || hit_deadline) {
        err.truncated = true;
    }
}

#[cfg(target_os = "linux")]
enum PostAdmitWatch {
    Normal {
        inherit_grace_deadline: Option<Instant>,
    },
    Aborted {
        timed_out: bool,
        interrupted: bool,
        reason: PostCleanupReason,
    },
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
const INHERIT_INTERRUPT_GRACE: Duration = Duration::from_secs(2);

#[cfg(target_os = "linux")]
fn spawn_admitted_in_leaf(
    mut command: Command,
    channel: UnixStream,
    mut params: LeafSpawnParams<'_>,
    admitted_flag: &AtomicBool,
    post_cleanup: &PostCleanupRunner<'_>,
    mut after_admit_byte: Option<&mut (dyn FnMut() + Send)>,
    admit: Admission<'_>,
) -> Result<
    (
        std::process::Child,
        ProcessIdentity,
        PostAdmitWatch,
        Option<TtyForegroundGuard>,
    ),
    SpawnFailure,
> {
    use std::io::Write;
    let my_pid = std::process::id();
    let spawn_done = AtomicBool::new(false);
    let observed_pid = std::sync::atomic::AtomicU32::new(0);
    let observed_start_time = std::sync::atomic::AtomicU64::new(0);
    let leaf = params.leaf;
    let initial_ppid = params.initial_ppid;
    let overall_deadline = params.overall_deadline;
    let join_deadline = params.join_deadline;
    let inherit_stdio = params.inherit_stdio;

    std::thread::scope(|scope| {
        let spawn_done_ref = &spawn_done;
        let observed_pid_ref = &observed_pid;
        let observed_start_time_ref = &observed_start_time;
        let admit_thread = scope.spawn(
            move || {
                // Drop order: `abort_guard` is declared BEFORE `channel` so
                // `channel` drops FIRST on unwind/return, unblocking unfrozen
                // children on EOF before `abort_guard` kills frozen children.
                let mut abort_guard = SpawnUnblockGuard {
                    leaf,
                    exact_pid: observed_pid_ref,
                    exact_start_time: observed_start_time_ref,
                    spawn_done: spawn_done_ref,
                    armed: true,
                };
                let mut channel = Some(channel);
                let mut tty_guard: Option<TtyForegroundGuard> = None;
                let mut callback_ran = false;
                let mut callback_ok = false;
                let mut admitted = false;

                let res = (|| -> io::Result<(ProcessIdentity, PostAdmitWatch, Option<TtyForegroundGuard>)> {
                    let chan_fd = channel.as_ref().unwrap().as_raw_fd();
                    // 1. Read exact 4-byte child PID sent BEFORE `join_self()`.
                    let exact_pid =
                        read_exact_child_pid(chan_fd, initial_ppid, spawn_done_ref, join_deadline)?;
                    if let Some(stat) = proc_stat_of(exact_pid)
                        && stat.ppid == my_pid
                    {
                        observed_start_time_ref.store(stat.start_time, Ordering::Release);
                    }
                    observed_pid_ref.store(exact_pid, Ordering::Release);
                    if params.confine_before_admission
                        && read_admission_bytes::<1>(
                            chan_fd, initial_ppid, spawn_done_ref, join_deadline,
                        )? != [1]
                    {
                        return Err(io::Error::from_raw_os_error(libc::EPROTO));
                    }
                    // 2. Observe that exact PID in kernel `leaf.members()`.
                    let mut identity = if let Some(leaf_ref) = params.leaf {
                        wait_exact_pid_in_leaf(
                            leaf_ref,
                            &params,
                            exact_pid,
                            my_pid,
                            chan_fd,
                            spawn_done_ref,
                            join_deadline,
                        )?
                    } else {
                        wait_exact_pid_in_group(
                            &params,
                            exact_pid,
                            my_pid,
                            chan_fd,
                            spawn_done_ref,
                            join_deadline,
                        )?
                    };
                    post_cleanup.set_group_pgid(identity.pgid);
                    if interrupted() || current_ppid() != initial_ppid {
                        return Err(io::Error::from_raw_os_error(libc::EINTR));
                    }
                    if Instant::now() >= overall_deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "overall execution timeout elapsed before admission callback",
                        ));
                    }
                    let keeper = if let Some(confirmation) = params.keeper_confirmation.take() {
                        let (keeper, stamp) = crate::groups::GroupKeeper::start(
                            identity,
                            confirmation.as_raw_fd(),
                            join_deadline.min(overall_deadline),
                        )?;
                        identity.group_keeper = Some(stamp);
                        Some(keeper)
                    } else {
                        None
                    };
                    callback_ran = true;
                    admit(identity)?;
                    callback_ok = true;
                    if interrupted() || current_ppid() != initial_ppid {
                        return Err(io::Error::from_raw_os_error(libc::EINTR));
                    }
                    if Instant::now() >= overall_deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "overall execution timeout elapsed during admission callback",
                        ));
                    }
                    if params.leaf.is_none() && inherit_stdio {
                        tty_guard = TtyForegroundGuard::take(identity.pgid);
                    }
                    if keeper.as_ref().is_some_and(|keeper| !keeper.live()) {
                        return Err(io::Error::other("worker group keeper exited before admission"));
                    }
                    channel.as_mut().unwrap().write_all(&[1])?;
                    admitted = true;
                    admitted_flag.store(true, Ordering::Release);
                    abort_guard.armed = false;
                    if let Some(mut keeper) = keeper {
                        keeper.retained = true;
                        *params.keeper_slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(keeper);
                    }
                    drop(channel.take());
                    // CONTRACTS.md §5.1 step 7: post-admit-byte callback
                    // (e.g. K3 releasing `run.lock` strictly AFTER byte `1`).
                    if let Some(cb) = after_admit_byte.as_mut() {
                        cb();
                    }

                    // Phase 2 watchdog: stay alive until `command.spawn()`
                    // returns so an external freeze right after byte `1` cannot
                    // hang the supervisor. Honors CONTRACTS.md §4.5 and carries
                    // any armed `inherit_grace_dl` directly into the main loop.
                    let mut step = Duration::from_micros(100);
                    let max_step = Duration::from_millis(5);
                    let mut inherit_grace_dl: Option<Instant> = None;
                    while !spawn_done_ref.load(Ordering::Acquire) {
                        let now = Instant::now();
                        let parent_dead = current_ppid() != initial_ppid;
                        if parent_dead {
                            let _ = post_cleanup.run_for_phase2(
                                PostCleanupReason::ParentDied,
                                exact_pid,
                                identity.start_time,
                                spawn_done_ref,
                            );
                            return Ok((
                                identity,
                                PostAdmitWatch::Aborted {
                                    timed_out: false,
                                    interrupted: true,
                                    reason: PostCleanupReason::ParentDied,
                                },
                                tty_guard.take(),
                            ));
                        }
                        if interrupted() {
                            if inherit_stdio {
                                let dl =
                                    *inherit_grace_dl.get_or_insert(now + INHERIT_INTERRUPT_GRACE);
                                if now >= dl {
                                    let _ = post_cleanup.run_for_phase2(
                                        PostCleanupReason::Interrupted,
                                        exact_pid,
                                        identity.start_time,
                                        spawn_done_ref,
                                    );
                                    return Ok((
                                        identity,
                                        PostAdmitWatch::Aborted {
                                            timed_out: false,
                                            interrupted: true,
                                            reason: PostCleanupReason::Interrupted,
                                        },
                                        tty_guard.take(),
                                    ));
                                }
                            } else {
                                let _ = post_cleanup.run_for_phase2(
                                    PostCleanupReason::Interrupted,
                                    exact_pid,
                                    identity.start_time,
                                    spawn_done_ref,
                                );
                                return Ok((
                                    identity,
                                    PostAdmitWatch::Aborted {
                                        timed_out: false,
                                        interrupted: true,
                                        reason: PostCleanupReason::Interrupted,
                                    },
                                    tty_guard.take(),
                                ));
                            }
                        } else if now >= overall_deadline {
                            let _ = post_cleanup.run_for_phase2(
                                PostCleanupReason::TimedOut,
                                exact_pid,
                                identity.start_time,
                                spawn_done_ref,
                            );
                            return Ok((
                                identity,
                                PostAdmitWatch::Aborted {
                                    timed_out: true,
                                    interrupted: false,
                                    reason: PostCleanupReason::TimedOut,
                                },
                                tty_guard.take(),
                            ));
                        }
                        std::thread::sleep(step);
                        step = (step * 2).min(max_step);
                    }
                    Ok((
                        identity,
                        PostAdmitWatch::Normal {
                            inherit_grace_deadline: inherit_grace_dl,
                        },
                        tty_guard.take(),
                    ))
                })();

                drop(tty_guard);
                drop(channel.take());
                drop(abort_guard);
                (callback_ran, callback_ok, admitted, res)
            },
        );

        // RAII guard ensures `spawn_done = true` even if `command.spawn()` or
        // `drop(command)` unwinds, before `thread::scope` joins `admit_thread`.
        let spawned = {
            let _done_guard = SpawnDoneGuard(&spawn_done);
            let res = command.spawn();
            drop(command);
            res
        };

        let (callback_ran, callback_ok, admitted, accepted) = match admit_thread.join() {
            Ok(tuple) => tuple,
            Err(payload) => {
                // Only run direct leaf cleanup if admission had NOT committed;
                // once admitted, NEVER bypass §4.5 `Verified` policy on panic.
                if !admitted_flag.load(Ordering::Acquire) {
                    if let Some(leaf) = leaf {
                        let _ = leaf.kill(Instant::now() + KILL_REAP_LIMIT);
                    } else {
                        let pid = observed_pid.load(Ordering::Acquire);
                        if pid > 0 {
                            kill_direct_child(
                                pid,
                                observed_start_time.load(Ordering::Acquire),
                                Instant::now() + KILL_REAP_LIMIT,
                            );
                        }
                    }
                    if let Ok(mut child) = spawned {
                        let _ = reap_child_bounded(&mut child, Duration::from_secs(2));
                    }
                } else if let Ok(mut child) = spawned {
                    let _ = reap_child_bounded(&mut child, Duration::from_secs(2));
                }
                std::panic::resume_unwind(payload);
            }
        };

        match accepted {
            Ok((identity, watch, tty_guard)) => match spawned {
                Ok(mut child) => {
                    if child.id() != identity.pid {
                        let mut st = None;
                        let _ = post_cleanup.run_once(PostCleanupReason::SetupError, None, &mut st);
                        drop(tty_guard);
                        let _ = reap_child_bounded(&mut child, Duration::from_secs(2));
                        return Err(SpawnFailure::Admission(io::Error::other(format!(
                            "leaf admission pid mismatch: observed {} != spawned {}",
                            identity.pid,
                            child.id()
                        ))));
                    }
                    Ok((child, identity, watch, tty_guard))
                }
                Err(err) => {
                    if admitted {
                        let mut st = None;
                        let _ = post_cleanup.run_once(PostCleanupReason::SetupError, None, &mut st);
                        drop(tty_guard);
                    } else {
                        drop(tty_guard);
                        if let Some(leaf) = leaf {
                            let _ = leaf.kill(Instant::now() + KILL_REAP_LIMIT);
                        } else {
                            let pid = observed_pid.load(Ordering::Acquire);
                            if pid > 0 {
                                kill_direct_child(
                                    pid,
                                    observed_start_time.load(Ordering::Acquire),
                                    Instant::now() + KILL_REAP_LIMIT,
                                );
                            }
                        }
                    }
                    Err(SpawnFailure::Spawn(err))
                }
            },
            Err(error) => {
                if let Some(leaf) = leaf {
                    let _ = leaf.kill(Instant::now() + KILL_REAP_LIMIT);
                } else {
                    let pid = observed_pid.load(Ordering::Acquire);
                    if pid > 0 {
                        kill_direct_child(
                            pid,
                            observed_start_time.load(Ordering::Acquire),
                            Instant::now() + KILL_REAP_LIMIT,
                        );
                    }
                }
                if let Ok(mut child) = spawned {
                    let _ = reap_child_bounded(&mut child, Duration::from_secs(2));
                    return Err(SpawnFailure::Admission(error));
                }
                if callback_ran && !callback_ok {
                    return Err(SpawnFailure::Admission(error));
                }
                match spawned {
                    Err(child) if child.raw_os_error() == Some(libc::ECANCELED) => {
                        Err(SpawnFailure::Admission(error))
                    }
                    Err(child) => Err(SpawnFailure::Spawn(child)),
                    Ok(_) => unreachable!(),
                }
            }
        }
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn reap_direct_child(pid: libc::pid_t, status: &mut Option<libc::c_int>) {
    if status.is_some() {
        return;
    }
    let mut raw: libc::c_int = 0;
    loop {
        // SAFETY: non-blocking waitpid on our own direct child pid.
        let rc = unsafe { libc::waitpid(pid, &mut raw, libc::WNOHANG) };
        if rc == pid {
            *status = Some(raw);
            return;
        }
        if rc < 0 && errno() == libc::EINTR {
            continue;
        }
        return;
    }
}

#[cfg(target_os = "linux")]
fn run_target_inner<F>(
    mut command: Command,
    limits: Limits,
    opts: TargetAdmission<'_>,
    mut confine_extra: F,
    confine_before_admission: bool,
    admit: Admission<'_>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    let (
        leaf_opt,
        stdio,
        confine,
        join_timeout,
        expected_ppid,
        after_admit_byte,
        verified_exec_fd,
        cleanup_policy,
        mut before_reap,
    ) = match opts {
        TargetAdmission::Leaf(leaf_opts) => {
            let policy = match leaf_opts.post_cleanup {
                LeafPostCleanup::Direct => TargetCleanupPolicy::Leaf(LeafPostCleanup::Direct),
                LeafPostCleanup::Verified(h) => {
                    TargetCleanupPolicy::Leaf(LeafPostCleanup::Verified(h))
                }
            };
            (
                Some(leaf_opts.leaf),
                leaf_opts.stdio,
                leaf_opts.confine,
                leaf_opts.join_timeout,
                leaf_opts.expected_ppid,
                leaf_opts.after_admit_byte,
                leaf_opts.verified_exec_fd,
                policy,
                None,
            )
        }
        TargetAdmission::Group(group_opts) => {
            let policy = match group_opts.post_cleanup {
                Some(h) => TargetCleanupPolicy::GroupVerified(h),
                None => TargetCleanupPolicy::GroupDirect,
            };
            (
                None,
                group_opts.stdio,
                false,
                group_opts.join_timeout,
                group_opts.expected_ppid,
                group_opts.after_admit_byte,
                group_opts.verified_exec_fd,
                policy,
                group_opts.before_reap,
            )
        }
    };
    // Capture observed parent PID and unified overall deadline at the VERY TOP
    // of entry (before `LeafSpawnLock` or `boot_epoch`) so parent death during
    // startup is never masked by reparenting.
    let observed_ppid = current_ppid();
    let initial_ppid = match expected_ppid {
        Some(expected) => libc::pid_t::try_from(expected).unwrap_or(-1),
        None => observed_ppid,
    };
    let started = Instant::now();
    let overall_deadline = started + limits.timeout;
    let join_deadline = (started + join_timeout).min(overall_deadline);

    // Acquire full leaf-lifetime in-process lock BEFORE arming pre-admission
    // cleanup so we never disturb another live supervisor owning this leaf.
    let _leaf_lock = if let Some(leaf) = leaf_opt {
        let leaf_dir_id = leaf.dir_id()?;
        Some(LeafSpawnLock::try_acquire(leaf_dir_id, join_deadline)?)
    } else {
        None
    };

    // Pre-admission cleanup guard: covers EVERY fallible setup step below
    // until admission commits (byte `1` sent, setting `admitted = true`).
    let admitted_flag = AtomicBool::new(false);
    let _pre_admit_guard = PreAdmitLeafGuard {
        leaf: leaf_opt,
        admitted: &admitted_flag,
        remove_unadmitted: matches!(
            cleanup_policy,
            TargetCleanupPolicy::Leaf(LeafPostCleanup::Direct)
        ),
    };

    if observed_ppid != initial_ppid {
        return Err(io::Error::from_raw_os_error(libc::EINTR));
    }
    let boot_epoch = crate::epoch::current()?;
    // Supervisor parent-death protection (CONTRACTS.md §4.5, M0 K2 #6):
    // install SIGTERM handler if SIG_DFL, set PR_SET_PDEATHSIG(SIGTERM) with
    // RAII restore (dropped BEFORE `_sig_guard`), and re-verify getppid().
    let _sig_guard = TempInterruptGuard::install();
    let _pdeath_guard = PdeathsigGuard::install_sigterm(initial_ppid)?;
    if current_ppid() != initial_ppid {
        return Err(io::Error::from_raw_os_error(libc::EINTR));
    }

    if leaf_opt.is_none() {
        let _ = become_subreaper();
    }

    let landlock_disabled = crate::seam_disabled_checked("landlock")?;
    let enforce_cgroup_block = leaf_opt.is_some() && confine && !landlock_disabled;
    if stdio == StdioMode::Inherit
        && enforce_cgroup_block
        && let Err(err) = check_no_cgroup2_stdio()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to inherit cgroup2 or unverifiable descriptor on stdio in confined mode: {err}"
            ),
        ));
    }

    let cgroup_block = if enforce_cgroup_block {
        Some(
            crate::landlock::CgroupWriteBlock::prepare()
                .map_err(|e| io::Error::other(e.to_string()))?,
        )
    } else {
        None
    };

    let leaf_for_child = leaf_opt.map(|l| l.try_clone()).transpose()?;

    let (parent, child_gate) = UnixStream::pair()?;
    let parent = above_stdio(parent)?;
    let child_gate = above_stdio(child_gate)?;
    let parent_fd = parent.as_raw_fd();
    let (keeper_confirmation, worker_confirmation) =
        if matches!(cleanup_policy, TargetCleanupPolicy::GroupVerified(_)) {
            let (keeper, worker) = UnixStream::pair()?;
            (Some(above_stdio(keeper)?), Some(above_stdio(worker)?))
        } else {
            (None, None)
        };
    let keeper_confirmation_fd = keeper_confirmation.as_ref().map(AsRawFd::as_raw_fd);
    let mut sweep = FdSweep::new()?;
    let parent_pid = libc::pid_t::try_from(std::process::id()).unwrap_or(0);
    let make_session = leaf_opt.is_some() && stdio == StdioMode::Pipe;
    let make_pgrp = leaf_opt.is_none();
    let check_stdio_cgroup2 = stdio == StdioMode::Inherit && enforce_cgroup_block;
    let self_pgid = u32::try_from(rustix::process::getpgrp().as_raw_nonzero().get()).unwrap_or(0);

    match stdio {
        StdioMode::Inherit => {
            command
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit());
        }
        StdioMode::Pipe => {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        }
    }

    // SAFETY: Every operation inside `pre_exec` is async-signal-safe with zero
    // heap allocation on the success path: prctl(PR_SET_PDEATHSIG, SIGKILL),
    // getppid()/_exit(127), optional setsid() (`Pipe` only), optional stdio
    // fstatfs check, 4-byte getpid() write on `child_gate`, leaf.join_self()
    // ("0" -> cgroup.procs), mountinfo TOCTOU check + Landlock + seccomp
    // clone3 filter, single-byte admission read, caller-verified
    // `confine_extra`, and pre-allocated fd sweep.
    unsafe {
        command.pre_exec(move || {
            if let Some(fd) = keeper_confirmation_fd {
                libc::close(fd);
            }
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent_pid {
                libc::_exit(127);
            }
            if make_pgrp && libc::setpgid(0, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if make_session && libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if check_stdio_cgroup2 {
                check_no_cgroup2_stdio()?;
            }
            send_child_bytes(child_gate.as_raw_fd(), &libc::getpid().to_le_bytes())?;
            if let Some(ref leaf) = leaf_for_child {
                leaf.join_self()?;
            }
            if let Some(block) = &cgroup_block {
                block.apply_in_child()?;
            }
            if confine_before_admission {
                confine_extra()?;
                send_child_bytes(child_gate.as_raw_fd(), &[1])?;
            }
            child_wait_admit(child_gate.as_raw_fd(), parent_fd)?;
            if let Some(confirmation) = &worker_confirmation
                && libc::send(
                    confirmation.as_raw_fd(),
                    [1_u8].as_ptr().cast(),
                    1,
                    libc::MSG_NOSIGNAL,
                ) != 1
            {
                return Err(io::Error::last_os_error());
            }
            if make_pgrp
                && libc::prctl(
                    libc::PR_SET_PDEATHSIG,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if !confine_before_admission {
                confine_extra()?;
            }
            sweep.inherit_only_standard_streams()?;
            if let Some(exec_fd) = verified_exec_fd {
                let flags = libc::fcntl(exec_fd, libc::F_GETFD);
                if flags < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::fcntl(exec_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }

    let group_keeper = std::sync::Mutex::new(None);
    let post_cleanup = PostCleanupRunner::new(leaf_opt, self_pgid, cleanup_policy);
    // Unified post-admission cleanup guard: covers post-admit unwinds inside
    // `spawn_admitted_in_leaf` as well as `set_nonblocking()` errors, strictly
    // honoring `opts.post_cleanup` (`Direct` or `Verified`) without blind kill.
    let mut post_guard = LeafPostCleanupGuard {
        runner: &post_cleanup,
        admitted: &admitted_flag,
        raw_pid: None,
        armed: true,
    };

    let (mut child, identity, watch, tty_guard) = match spawn_admitted_in_leaf(
        command,
        parent,
        LeafSpawnParams {
            leaf: leaf_opt,
            keeper_slot: &group_keeper,
            keeper_confirmation,
            self_pgid,
            initial_ppid,
            inherit_stdio: stdio == StdioMode::Inherit,
            confine_before_admission,
            join_deadline,
            overall_deadline,
            boot_epoch,
        },
        &admitted_flag,
        &post_cleanup,
        after_admit_byte,
        admit,
    ) {
        Ok(quad) => quad,
        Err(SpawnFailure::Admission(error)) => {
            post_guard.armed = false;
            return Err(error);
        }
        Err(SpawnFailure::Spawn(error)) => {
            post_guard.armed = false;
            let Some(errno) = error.raw_os_error() else {
                return Err(error);
            };
            return Ok(Outcome {
                spawn_errno: Some(errno),
                ..Outcome::default()
            });
        }
    };

    let pid = identity.pid;
    let raw_pid = libc::pid_t::try_from(pid).unwrap_or(libc::pid_t::MAX);
    post_guard.raw_pid = Some(raw_pid);

    let mut out = Stream::new(child.stdout.take().map(OwnedFd::from));
    let mut err = Stream::new(child.stderr.take().map(OwnedFd::from));
    for stream in [&out, &err] {
        if let Some(fd) = &stream.fd {
            set_nonblocking(fd.as_raw_fd())?;
        }
    }

    let mut child_status: Option<libc::c_int> = None;
    let mut timed_out = false;
    let mut was_interrupted = false;

    let cleanup_reason = match watch {
        PostAdmitWatch::Aborted {
            timed_out: to,
            interrupted: intr,
            reason,
        } => {
            timed_out = to;
            was_interrupted = intr;
            reason
        }
        PostAdmitWatch::Normal {
            mut inherit_grace_deadline,
        } => loop {
            let (_, out_more) = out.drain_bounded(limits.output_limit, MAX_DRAIN_PER_TICK);
            let (_, err_more) = err.drain_bounded(limits.output_limit, MAX_DRAIN_PER_TICK);
            if let Some(hook) = before_reap.as_mut() {
                use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
                let exited = Pid::from_raw(raw_pid).is_some_and(|pid| {
                    waitid(
                        WaitId::Pid(pid),
                        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
                    )
                    .is_ok_and(|status| status.is_some())
                });
                if exited {
                    hook(identity);
                    before_reap = None;
                }
            }
            if before_reap.is_none() {
                reap_direct_child(raw_pid, &mut child_status);
            }
            let now = Instant::now();
            // Parent death -> immediate Grade A teardown (no 2s grace).
            if current_ppid() != initial_ppid {
                was_interrupted = true;
                break PostCleanupReason::ParentDied;
            }
            // Check `interrupted()` BEFORE `child_status.is_some()` so an overlapping
            // child exit + SIGTERM ALWAYS uses the bounded Interrupted teardown (#165 M7).
            if interrupted() {
                was_interrupted = true;
                if stdio == StdioMode::Inherit {
                    if child_status.is_some() {
                        break PostCleanupReason::Interrupted;
                    }
                    // CONTRACTS.md §4.5: single 2s grace deadline shared across
                    // Phase 2 and the supervision loop.
                    let dl = *inherit_grace_deadline.get_or_insert(now + INHERIT_INTERRUPT_GRACE);
                    if now >= dl {
                        break PostCleanupReason::Interrupted;
                    }
                } else {
                    break PostCleanupReason::Interrupted;
                }
            } else if child_status.is_some() {
                break PostCleanupReason::ChildExited;
            } else if now >= overall_deadline {
                timed_out = true;
                break PostCleanupReason::TimedOut;
            }
            if !out_more && !err_more {
                wait_readable(&[&out, &err], POLL_INTERVAL_MS);
            }
        },
    };

    // Grade A post-admission cleanup (CONTRACTS.md §4.3, §4.5): run strictly
    // through `post_cleanup` (`Direct` or §4.5 `Verified` hook) and disarm
    // `post_guard` ONLY AFTER cleanup completes.
    let cleanup_status = post_cleanup.run_once(cleanup_reason, Some(raw_pid), &mut child_status)?;
    post_guard.armed = false;

    drain_final_bounded(
        &mut out,
        &mut err,
        limits.output_limit,
        FINAL_DRAIN_TIME,
        FINAL_DRAIN_BYTES_EACH,
    );
    drop(child);
    drop(tty_guard);

    let (exit_code, signal) = match child_status {
        Some(status) if libc::WIFEXITED(status) => (Some(libc::WEXITSTATUS(status)), None),
        Some(status) if libc::WIFSIGNALED(status) => (None, Some(libc::WTERMSIG(status))),
        _ => (None, None),
    };
    Ok(Outcome {
        pid: Some(pid),
        pgid: if leaf_opt.is_some() && stdio == StdioMode::Inherit {
            None
        } else {
            Some(identity.pgid)
        },
        start_time: Some(identity.start_time),
        exit_code,
        signal,
        timed_out,
        output_truncated: out.truncated || err.truncated,
        spawn_errno: None,
        unreaped: !cleanup_status.emptied,
        escaped: false,
        interrupted: was_interrupted,
        leftover_output_pipes: false,
        quiescent: cleanup_status.emptied && cleanup_status.removed && child_status.is_some(),
        stdout: out.kept,
        stderr: err.kept,
    })
}

fn run_inner<F, G>(
    mut command: Command,
    limits: Limits,
    mut confine: F,
    on_start: &mut dyn FnMut(u32, Option<u64>),
    admit: Option<Admission<'_, G>>,
    use_subreaper: bool,
    controller: Option<rustix::process::Pid>,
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
    if use_subreaper {
        become_subreaper()?;
    }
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
            confine()?;
            if let Some(gate) = &child_gate {
                child_admission(gate.as_raw_fd(), parent_fd.expect("admission endpoint"))?;
            }
            sweep.inherit_only_standard_streams()
        })
    };

    let parent_exited = || controller.is_some_and(|pid| rustix::process::getppid() != Some(pid));
    if parent_exited() {
        return Ok(Outcome {
            interrupted: true,
            ..Outcome::default()
        });
    }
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
        if let Some(fd) = &stream.fd
            && let Err(error) = set_nonblocking(fd.as_raw_fd())
        {
            if controller.is_some() {
                kill_pgrp(pid);
                let _ = kill_remaining_children(KILL_REAP_LIMIT);
            }
            return Err(error);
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
    let mut leftover_output_pipes = false;
    let mut leader_stop_at = None;
    let mut phase = Phase::Running;
    loop {
        drain_output_batch(&mut out, &mut err, limits.output_limit, MAX_DRAIN_PER_TICK);
        let now = Instant::now();
        if controller.is_some() && matches!(phase, Phase::Running) {
            let exited = match group.exited_unreaped() {
                Ok(exited) => exited,
                Err(error) => {
                    if error.raw_os_error() != Some(libc::ECHILD) {
                        kill_pgrp(pid);
                    }
                    let _ = kill_remaining_children(KILL_REAP_LIMIT);
                    return Err(error);
                }
            };
            if !exited && leader_stop_at.is_none() {
                was_interrupted = parent_exited();
                timed_out = now.duration_since(started) >= limits.timeout;
                if was_interrupted || timed_out {
                    // SAFETY: this is the owned child PID, kept unreaped for group cleanup.
                    unsafe { libc::kill(group.pid, libc::SIGKILL) };
                    leader_stop_at = Some(now);
                    continue;
                }
            }
            if !exited
                && leader_stop_at.is_none_or(|at| now.duration_since(at) < LEADER_EXIT_PROBE_LIMIT)
            {
                wait_readable(&[&out, &err], POLL_INTERVAL_MS);
                continue;
            }
            leftover_output_pipes = !out.writer_closed() || !err.writer_closed();
            signal_group(group.pgid, libc::SIGKILL);
            phase = Phase::Terminating {
                term_at: now,
                kill_at: Some(now),
            };
        }
        group.reap();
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
    #[cfg(target_os = "linux")]
    let (gone, escaped) = if use_subreaper {
        kill_remaining_children(KILL_REAP_LIMIT)
    } else {
        (group.status.is_some() && group.empty(), false)
    };
    #[cfg(not(target_os = "linux"))]
    let (gone, escaped) = (group.status.is_some() && group.empty(), false);
    if !gone {
        unreaped = true;
    }
    drain_final_bounded(
        &mut out,
        &mut err,
        limits.output_limit,
        FINAL_DRAIN_TIME,
        FINAL_DRAIN_BYTES_EACH,
    );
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
        leftover_output_pipes,
        quiescent: gone && group.status.is_some() && (!use_subreaper || no_children()),
        stdout: out.kept,
        stderr: err.kept,
    })
}

#[cfg(target_os = "macos")]
struct TtyForegroundGuard {
    tty: std::fs::File,
    supervisor_pgid: libc::pid_t,
    child_pgid: libc::pid_t,
    old_ttou: Option<libc::sigaction>,
}

#[cfg(target_os = "macos")]
impl TtyForegroundGuard {
    fn transfer(
        tty: std::fs::File,
        supervisor_pgid: libc::pid_t,
        child_pgid: libc::pid_t,
    ) -> io::Result<Self> {
        // SAFETY: tty owns an open descriptor for the controlling terminal.
        if unsafe { libc::tcgetpgrp(tty.as_raw_fd()) } != supervisor_pgid {
            return Err(io::Error::other(
                "supervisor no longer owns the terminal foreground",
            ));
        }
        // SAFETY: Zero is valid for the Darwin sigaction fields and represents an empty signal mask.
        let mut ignore: libc::sigaction = unsafe { std::mem::zeroed() };
        ignore.sa_sigaction = libc::SIG_IGN;
        let mut old_ttou = std::mem::MaybeUninit::uninit();
        // SAFETY: ignore is initialized and old_ttou points to writable sigaction storage.
        if unsafe { libc::sigaction(libc::SIGTTOU, &ignore, old_ttou.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let guard = Self {
            tty,
            supervisor_pgid,
            child_pgid,
            // SAFETY: Successful sigaction above initialized old_ttou.
            old_ttou: Some(unsafe { old_ttou.assume_init() }),
        };
        guard.set_foreground(child_pgid)?;
        Ok(guard)
    }

    fn set_foreground(&self, pgid: libc::pid_t) -> io::Result<()> {
        let fd = self.tty.as_raw_fd();
        loop {
            // SAFETY: self.tty keeps fd open and pgid is the saved supervisor or worker group.
            if unsafe { libc::tcsetpgrp(fd, pgid) } == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        // SAFETY: self.tty still owns the open terminal descriptor.
        if unsafe { libc::tcgetpgrp(fd) } != pgid {
            return Err(io::Error::other(
                "terminal foreground change did not persist",
            ));
        }
        Ok(())
    }

    fn confirm_worker_foreground(&self) -> io::Result<()> {
        // SAFETY: self.tty owns the terminal descriptor throughout the query.
        if unsafe { libc::tcgetpgrp(self.tty.as_raw_fd()) } != self.child_pgid {
            return Err(io::Error::other(
                "worker no longer owns the terminal foreground",
            ));
        }
        Ok(())
    }

    fn restore(&mut self) -> io::Result<()> {
        let Some(old_ttou) = self.old_ttou.take() else {
            return Ok(());
        };
        // SAFETY: self.tty owns the terminal descriptor throughout the query.
        let foreground = unsafe { libc::tcgetpgrp(self.tty.as_raw_fd()) };
        let restored = match foreground {
            pgid if pgid == self.supervisor_pgid => Ok(()),
            pgid if pgid == self.child_pgid || pgid == 0 || pgid == libc::pid_t::MAX => {
                self.set_foreground(self.supervisor_pgid)
            }
            -1 => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other(
                "another group owns the terminal foreground",
            )),
        };
        // SAFETY: old_ttou is an initialized saved action and no output action is needed.
        let rc = unsafe { libc::sigaction(libc::SIGTTOU, &old_ttou, std::ptr::null_mut()) };
        restored?;
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Drop for TtyForegroundGuard {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

#[cfg(target_os = "macos")]
fn read_exact_child_pid_macos(
    channel_fd: RawFd,
    initial_ppid: libc::pid_t,
    spawn_done: &AtomicBool,
    deadline: Instant,
) -> io::Result<u32> {
    let mut buf = [0_u8; 4];
    let mut off = 0usize;
    while off < buf.len() {
        if interrupted() || current_ppid() != initial_ppid {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for child pid on admission channel",
            ));
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .clamp(1, 5) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: channel_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd points to a single initialized pollfd descriptor.
        let prc = unsafe { libc::poll(&mut pfd, 1, rem_ms) };
        if prc < 0 {
            if errno() == libc::EINTR {
                continue;
            }
            return Err(io::Error::last_os_error());
        }
        if prc == 0 {
            if spawn_done.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "child exited before reporting pid on admission channel",
                ));
            }
            continue;
        }
        if (pfd.revents & libc::POLLIN) != 0 {
            // SAFETY: channel_fd is open and buf[off..] has buf.len() - off writable bytes.
            let n =
                unsafe { libc::read(channel_fd, buf[off..].as_mut_ptr().cast(), buf.len() - off) };
            if n > 0 {
                off += n as usize;
                continue;
            }
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "admission channel closed before 4-byte child pid completed",
                ));
            }
            if errno() == libc::EINTR {
                continue;
            }
            return Err(io::Error::last_os_error());
        }
        if (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "child exited before reporting pid on admission channel",
            ));
        }
    }
    let pid = u32::from_ne_bytes(buf);
    if pid == 0 {
        return Err(io::Error::other("invalid child pid 0 on admission channel"));
    }
    Ok(pid)
}

#[cfg(target_os = "macos")]
fn run_leaf_macos<F>(
    mut command: Command,
    limits: Limits,
    opts: LeafAdmission<'_>,
    mut confine_extra: F,
    admit: Admission<'_>,
) -> io::Result<Outcome>
where
    F: FnMut() -> io::Result<()> + Send + Sync + 'static,
{
    const MAX_DRAIN_PER_TICK: usize = 64 * 1024;
    const FINAL_DRAIN_TIME: Duration = Duration::from_millis(200);
    const FINAL_DRAIN_BYTES_EACH: usize = 256 * 1024;

    let observed_ppid = current_ppid();
    let initial_ppid = opts
        .expected_ppid
        .map(|p| p as libc::pid_t)
        .unwrap_or(observed_ppid);
    if observed_ppid != initial_ppid {
        return Err(io::Error::from_raw_os_error(libc::EINTR));
    }
    let boot_epoch = crate::epoch::current()?;
    let started = Instant::now();
    let overall_deadline = started + limits.timeout;
    let join_deadline = (started + opts.join_timeout).min(overall_deadline);

    let inherit_stdio = opts.stdio == StdioMode::Inherit;
    if inherit_stdio {
        command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
    } else {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    }

    let (parent, child_gate) = UnixStream::pair()?;
    let parent = above_stdio(parent)?;
    let child_gate = above_stdio(child_gate)?;
    let parent_fd = parent.as_raw_fd();
    let mut sweep = FdSweep::new()?;

    command.env("AF_SCOPE_LEAF", opts.leaf.name());
    let dedicated_pgrp = !crate::seam_disabled_checked("worker_dedicated_pgrp")?;
    let parent_pid = libc::pid_t::try_from(std::process::id()).unwrap_or(0);

    // SAFETY: 자식 승인과 사전 할당된 FD 정리는 async-signal-safe이고, 호출자가 confine_extra에도 이를 보장한다.
    unsafe {
        command.pre_exec(move || {
            if libc::getppid() != parent_pid {
                libc::_exit(127);
            }
            if dedicated_pgrp && libc::setpgid(0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            child_admission(child_gate.as_raw_fd(), parent_fd)?;
            confine_extra()?;
            sweep.inherit_only_standard_streams()
        });
    };

    // SAFETY: getpgrp has no preconditions and returns the caller's process group id.
    let supervisor_pgid = unsafe { libc::getpgrp() };
    let tty = if inherit_stdio && dedicated_pgrp {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
        {
            // SAFETY: tty owns the just-opened controlling terminal descriptor.
            Ok(tty) => match unsafe { libc::tcgetpgrp(tty.as_raw_fd()) } {
                -1 => return Err(io::Error::last_os_error()),
                fg if fg == supervisor_pgid => Some(tty),
                _ => None,
            },
            Err(err) if err.raw_os_error() == Some(libc::ENXIO) => None,
            Err(err) => return Err(err),
        }
    } else {
        None
    };

    let mut after_admit_byte = opts.after_admit_byte;
    let post_cleanup = PostCleanupRunner::new(
        Some(opts.leaf),
        supervisor_pgid as u32,
        TargetCleanupPolicy::Leaf(opts.post_cleanup),
    );
    let spawn_done = AtomicBool::new(false);
    let spawn_done_ref = &spawn_done;

    struct AdmittedChild {
        pid: u32,
        start_time: u64,
        unique_id: Option<u64>,
        tty_guard: Option<TtyForegroundGuard>,
    }

    let (mut child, admitted) = {
        use std::io::Write;
        let res: Result<(std::process::Child, AdmittedChild), SpawnFailure> =
            std::thread::scope(|scope| {
                let admit_thread = scope.spawn(move || -> (bool, io::Result<AdmittedChild>) {
                    let mut channel = parent;
                    let mut callback_ran = false;
                    let mut local_tty_guard: Option<TtyForegroundGuard> = None;
                    let res = (|| -> io::Result<AdmittedChild> {
                        let pid = read_exact_child_pid_macos(
                            channel.as_raw_fd(),
                            initial_ppid,
                            spawn_done_ref,
                            join_deadline,
                        )?;
                        let start_time = start_time_of(pid)
                            .ok_or_else(|| io::Error::other("child identity unavailable"))?;
                        let raw_pid = libc::pid_t::try_from(pid)
                            .map_err(|_| io::Error::other("child identity invalid"))?;
                        if dedicated_pgrp {
                            // SAFETY: raw_pid is a checked child PID from the admission channel.
                            if pid == 0 || unsafe { libc::getpgid(raw_pid) } != raw_pid {
                                return Err(io::Error::other("child process group unavailable"));
                            }
                        }
                        if interrupted() || current_ppid() != initial_ppid {
                            return Err(io::Error::from_raw_os_error(libc::EINTR));
                        }
                        if Instant::now() >= overall_deadline {
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "overall execution timeout elapsed before admission callback",
                            ));
                        }
                        let unique_id = crate::groups::child_unique_id(raw_pid, start_time);
                        callback_ran = true;
                        if let Some(tty) = tty {
                            local_tty_guard =
                                Some(TtyForegroundGuard::transfer(tty, supervisor_pgid, raw_pid)?);
                        }
                        admit(ProcessIdentity {
                            boot_epoch,
                            pid,
                            start_time,
                            pgid: if dedicated_pgrp {
                                pid
                            } else {
                                supervisor_pgid as u32
                            },
                            group_keeper: None,
                        })?;
                        if interrupted() || current_ppid() != initial_ppid {
                            return Err(io::Error::from_raw_os_error(libc::EINTR));
                        }
                        if Instant::now() >= overall_deadline {
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "overall execution timeout elapsed during admission callback",
                            ));
                        }
                        if let Some(tty_guard) = &local_tty_guard {
                            tty_guard.confirm_worker_foreground()?;
                        }
                        channel.write_all(&[1])?;
                        drop(channel);
                        if let Some(cb) = after_admit_byte.as_mut() {
                            cb();
                        }
                        Ok(AdmittedChild {
                            pid,
                            start_time,
                            unique_id,
                            tty_guard: local_tty_guard.take(),
                        })
                    })();
                    drop(local_tty_guard);
                    (callback_ran, res)
                });

                let spawned = {
                    let _done_guard = SpawnDoneGuard(spawn_done_ref);
                    let r = command.spawn();
                    drop(command);
                    r
                };

                let (callback_ran, accepted) = match admit_thread.join() {
                    Ok(pair) => pair,
                    Err(payload) => {
                        if let Ok(mut child) = spawned {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                        std::panic::resume_unwind(payload);
                    }
                };

                if let Err(error) = accepted {
                    match spawned {
                        Ok(mut child) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(SpawnFailure::Admission(error));
                        }
                        Err(child_err) => {
                            if callback_ran || child_err.raw_os_error() == Some(libc::ECANCELED) {
                                return Err(SpawnFailure::Admission(error));
                            }
                            return Err(SpawnFailure::Spawn(child_err));
                        }
                    }
                }
                let admitted = accepted.map_err(SpawnFailure::Admission)?;
                let child = spawned.map_err(SpawnFailure::Spawn)?;
                Ok((child, admitted))
            });
        match res {
            Ok(tuple) => tuple,
            Err(SpawnFailure::Admission(e)) => return Err(e),
            Err(SpawnFailure::Spawn(e)) => {
                if let Some(errno) = e.raw_os_error() {
                    return Ok(Outcome {
                        spawn_errno: Some(errno),
                        ..Outcome::default()
                    });
                }
                return Err(e);
            }
        }
    };

    let AdmittedChild {
        pid: exact_pid,
        start_time,
        unique_id,
        tty_guard,
    } = admitted;
    let mut out = Stream::new(child.stdout.take().map(OwnedFd::from));
    let mut err = Stream::new(child.stderr.take().map(OwnedFd::from));
    for stream in [&out, &err] {
        if let Some(fd) = &stream.fd {
            set_nonblocking(fd.as_raw_fd())?;
        }
    }

    let raw_pid = libc::pid_t::try_from(exact_pid).unwrap_or(libc::pid_t::MAX);
    let pgid = if dedicated_pgrp {
        exact_pid
    } else {
        supervisor_pgid as u32
    };
    let mut child_status: Option<libc::c_int> = None;
    let mut timed_out = false;
    let mut was_interrupted = false;
    let mut inherit_grace_deadline: Option<Instant> = None;

    let cleanup_reason = loop {
        let (_, out_more) = out.drain_bounded(limits.output_limit, MAX_DRAIN_PER_TICK);
        let (_, err_more) = err.drain_bounded(limits.output_limit, MAX_DRAIN_PER_TICK);
        reap_direct_child(raw_pid, &mut child_status);
        let now = Instant::now();
        if current_ppid() != initial_ppid {
            was_interrupted = true;
            break PostCleanupReason::ParentDied;
        }
        if interrupted() {
            was_interrupted = true;
            if opts.stdio == StdioMode::Inherit {
                if child_status.is_some() {
                    break PostCleanupReason::Interrupted;
                }
                let dl = *inherit_grace_deadline.get_or_insert(now + INHERIT_INTERRUPT_GRACE);
                if now >= dl {
                    break PostCleanupReason::Interrupted;
                }
            } else {
                break PostCleanupReason::Interrupted;
            }
        } else if child_status.is_some() {
            break PostCleanupReason::ChildExited;
        } else if now >= overall_deadline {
            timed_out = true;
            break PostCleanupReason::TimedOut;
        }
        if !out_more && !err_more {
            wait_readable(&[&out, &err], POLL_INTERVAL_MS);
        }
    };

    let tty_restored = tty_guard.map_or(Ok(()), |mut guard| guard.restore());

    let cleanup_status = post_cleanup.run_once(cleanup_reason, Some(raw_pid), &mut child_status)?;
    let was_direct = post_cleanup.was_direct.load(Ordering::Acquire);
    let direct_emptied = if was_direct {
        if dedicated_pgrp {
            let group = crate::groups::WorkerGroup {
                pgid: raw_pid,
                child: raw_pid,
                child_start: start_time,
                group_start: Some(start_time),
                child_unique_id: unique_id,
                worktree: None,
            };
            let emptied = group.kill(Instant::now() + KILL_REAP_LIMIT)?;
            reap_direct_child(raw_pid, &mut child_status);
            emptied
        } else {
            if still_running(exact_pid, start_time) {
                // SAFETY: raw_pid was verified running at start_time as our direct child.
                unsafe {
                    libc::kill(raw_pid, libc::SIGKILL);
                }
            }
            let reap_dl = Instant::now() + Duration::from_secs(2);
            while child_status.is_none() && Instant::now() < reap_dl {
                reap_direct_child(raw_pid, &mut child_status);
                if child_status.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            !still_running(exact_pid, start_time)
        }
    } else {
        cleanup_status.emptied
    };

    tty_restored?;

    drain_final_bounded(
        &mut out,
        &mut err,
        limits.output_limit,
        FINAL_DRAIN_TIME,
        FINAL_DRAIN_BYTES_EACH,
    );
    drop(child);

    let (exit_code, signal) = match child_status {
        Some(status) if libc::WIFEXITED(status) => (Some(libc::WEXITSTATUS(status)), None),
        Some(status) if libc::WIFSIGNALED(status) => (None, Some(libc::WTERMSIG(status))),
        _ => (None, None),
    };

    Ok(Outcome {
        pid: Some(exact_pid),
        pgid: Some(pgid),
        start_time: Some(start_time),
        exit_code,
        signal,
        timed_out,
        output_truncated: out.truncated || err.truncated,
        spawn_errno: None,
        unreaped: !direct_emptied,
        escaped: false,
        interrupted: was_interrupted,
        leftover_output_pipes: false,
        quiescent: direct_emptied
            && (was_direct || cleanup_status.removed)
            && child_status.is_some(),
        stdout: out.kept,
        stderr: err.kept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_byte_is_sent_before_the_guard_is_dropped() {
        use std::io::Read;

        struct Guard(UnixStream);

        impl Drop for Guard {
            fn drop(&mut self) {
                let mut byte = [0];
                self.0
                    .read_exact(&mut byte)
                    .expect("approval before unlock");
                assert_eq!(byte, [1]);
            }
        }

        let (mut parent, child) = UnixStream::pair().unwrap();
        child.set_nonblocking(true).unwrap();
        send_admission(&mut parent, Guard(child)).unwrap();
    }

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
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "read _ || true"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let start = start_time_of(pid).expect("child info");
        drop(child.stdin.take());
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
        assert!(parse_proc_stat(4242, running.as_bytes()).unwrap().live());
        for ended in ["Z", "X", "x"] {
            let line = running.replacen(") S ", &format!(") {ended} "), 1);
            assert!(
                !parse_proc_stat(4242, line.as_bytes()).unwrap().live(),
                "{ended}"
            );
        }
        assert!(parse_proc_stat(4242, b"no parenthesis").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proc_stat_reads_byte_comm_and_requires_a_valid_identity_tail() {
        let line = b"4242 (af ) Caf\xe9\n) S 1 4242 4220 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        let stat = parse_proc_stat(4242, line).unwrap();
        assert_eq!(
            (stat.ppid, stat.pgrp, stat.sid, stat.start_time),
            (1, 4242, 4220, 987654)
        );
        assert!(parse_proc_stat(4243, line).is_none());
        let mut malformed = line.to_vec();
        let flag = malformed.iter().position(|&byte| byte == b'9').unwrap();
        malformed[flag] = b'x';
        assert!(parse_proc_stat(4242, &malformed).is_none());
    }

    #[test]
    fn supervision_batch_caps_each_stream_and_preserves_eof() {
        use std::io::Write as _;
        use std::net::Shutdown;
        use std::os::unix::net::UnixStream;
        let (stdout, mut stdout_writer) = UnixStream::pair().expect("stdout socketpair");
        let (stderr, mut stderr_writer) = UnixStream::pair().expect("stderr socketpair");
        set_nonblocking(stdout.as_raw_fd()).expect("nonblocking stdout");
        set_nonblocking(stderr.as_raw_fd()).expect("nonblocking stderr");
        stdout_writer.write_all(b"stdout-a-stdout-b").unwrap();
        stderr_writer.write_all(b"stderr-a-stderr-b").unwrap();
        let mut out = Stream::new(Some(OwnedFd::from(stdout)));
        let mut err = Stream::new(Some(OwnedFd::from(stderr)));
        drain_output_batch(&mut out, &mut err, 12, 8);
        assert_eq!(out.kept, b"stdout-a");
        assert_eq!(err.kept, b"stderr-a");
        assert!(!out.writer_closed());
        assert!(!err.writer_closed());
        stdout_writer.shutdown(Shutdown::Both).unwrap();
        stderr_writer.shutdown(Shutdown::Both).unwrap();
        drop(stdout_writer);
        drop(stderr_writer);
        assert!(out.writer_closed() && out.fd.is_some());
        assert!(err.writer_closed() && err.fd.is_some());
        drain_output_batch(&mut out, &mut err, 12, 16);
        assert_eq!(out.kept, b"stdout-a-std");
        assert_eq!(err.kept, b"stderr-a-std");
        assert!(out.truncated && out.fd.is_none());
        assert!(err.truncated && err.fd.is_none());

        let (reader, mut writer) = UnixStream::pair().expect("socketpair");
        writer.write_all(b"short").expect("write");
        writer.shutdown(Shutdown::Both).unwrap();
        drop(writer);
        let mut quiet = Stream::new(Some(OwnedFd::from(reader)));
        quiet.drain_bounded(7, 8);
        assert_eq!(quiet.kept, b"short");
        assert!(!quiet.truncated);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_admitted_leaf_runs_in_dedicated_pgrp_and_captures_stdout() {
        let dir = std::env::temp_dir().join(format!("af-leaf-macos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = crate::cgroup::Root::init(&dir, None).unwrap();
        let scope = root.scope("01960000-0000-7000-8000-000000000001").unwrap();
        let leaf = scope.leaf("worker-1").unwrap();
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo ok"]);
        let limits = Limits {
            timeout: Duration::from_secs(10),
            grace: Duration::from_secs(1),
            output_limit: 4096,
        };
        let opts = LeafAdmission::new(&leaf, StdioMode::Pipe, false, Duration::from_secs(5));
        let mut admitted_id = None;
        let outcome = run_admitted_in_leaf(cmd, limits, opts, &mut |id| {
            admitted_id = Some(id);
            Ok(())
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(outcome.exit_code, Some(0), "{outcome:?}");
        assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "ok");
        let id = admitted_id.expect("admitted identity");
        assert_eq!(outcome.pid, Some(id.pid));
        assert_eq!(outcome.pgid, Some(id.pid));
        let self_pgrp = unsafe { libc::getpgrp() } as u32;
        assert_ne!(id.pgid, self_pgrp);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn flock_exclusive_slice_restores_signal_disposition_on_concurrent_contend() {
        let dir = std::env::temp_dir().join(format!("af-flock-sig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lock");
        let holder = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .unwrap();
        holder.lock().unwrap();

        let threads: Vec<_> = (0..3)
            .map(|_| {
                let p = path.clone();
                std::thread::spawn(move || {
                    let f = std::fs::File::open(&p).unwrap();
                    assert!(
                        !flock_exclusive_slice(&f, std::time::Duration::from_millis(60)).unwrap()
                    );
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let min = libc::SIGRTMIN();
        let cand = if min > 0 && min + 4 <= libc::SIGRTMAX() {
            min + 4
        } else {
            libc::SIGURG
        };
        unsafe {
            let mut cur: libc::sigaction = std::mem::zeroed();
            assert_eq!(libc::sigaction(cand, std::ptr::null(), &mut cur), 0);
            assert_eq!(cur.sa_sigaction, libc::SIG_DFL);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_detached_with_input_returns_without_blocking_when_child_ignores_stdin() {
        let dir = std::env::temp_dir().join(format!("af-detached-nb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let big_payload = vec![b'a'; 256 * 1024];
        let mut sleep_cmd = Command::new("sh");
        sleep_cmd.args(["-c", "sleep 2"]);
        let start = Instant::now();
        spawn_detached_with_input(&mut sleep_cmd, &big_payload).expect("non-blocking handoff");
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(800),
            "detached handoff blocked for {elapsed:?}"
        );

        let marker = dir.join("received.bin");
        let mut cat_cmd = Command::new("sh");
        cat_cmd.args([
            "-c",
            &format!(
                "cat > '{}'",
                marker.to_string_lossy().replace('\'', "'\\''")
            ),
        ]);
        let small = br#"{"hello":"world"}"#;
        spawn_detached_with_input(&mut cat_cmd, small).expect("small detached handoff");
        let dl = Instant::now() + Duration::from_secs(3);
        while Instant::now() < dl {
            if std::fs::read(&marker).is_ok_and(|b| b == small) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read(&marker).unwrap_or_default(), small);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
