//! Repository control ledger (`<common>/agent-flow/control.jsonl`), timed locks
//! with owner records & `/proc/locks` holder termination (CONTRACTS.md §2.2,
//! §3.4, §3.5, §4.6, §6.5, §6.6), and minimal `af status --board` projection
//! for K7 request/run visibility.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_core::ledger::{GENESIS, canonical, sha256_hex};
use af_core::record::Payload;
use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const CONTROL_LEDGER: &str = "control.jsonl";
pub const CONTROL_LOCK: &str = "control.lock";
pub const DEFAULT_LOCK_SECS: u64 = 60;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Validate `origin` format: `^[a-z]+:[A-Za-z0-9_-]{1,64}$` (CONTRACTS.md §1).
pub fn valid_origin(s: &str) -> bool {
    let Some((prefix, rest)) = s.split_once(':') else {
        return false;
    };
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    if rest.is_empty() || rest.len() > 64 {
        return false;
    }
    rest.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Validate canonical 36-char hyphenated UUID (8-4-4-4-12 hex digits).
pub fn valid_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Validate `--provider` value (`claude` or `codex`).
pub fn valid_provider(s: &str) -> bool {
    matches!(s, "claude" | "codex")
}

// --- Control ledger schema & hash chain -----------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ControlCreated {
    pub schema: u64,
    pub scope: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StartRequested {
    pub request_id: String,
    pub origin: String,
    pub run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_root: Option<String>,
    pub by: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StartCancelled {
    pub request_id: String,
    pub cause: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PrOpened {
    pub run: String,
    pub sha: String,
    pub url: String,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlPayload {
    ControlCreated(ControlCreated),
    StartRequested(StartRequested),
    StartCancelled(StartCancelled),
    PrOpened(PrOpened),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlRecord {
    pub seq: u64,
    pub ts: String,
    pub kind: String,
    pub prev_hash: String,
    pub hash: String,
    pub payload: ControlPayload,
}

#[derive(Clone, Debug, Default)]
pub struct ControlState {
    pub records: Vec<ControlRecord>,
    pub raw_bytes: Vec<u8>,
    pub requests_by_id: BTreeMap<String, StartRequested>,
    pub request_order: Vec<String>,
    pub cancelled_by_id: BTreeMap<String, StartCancelled>,
    pub prs_by_run: BTreeMap<String, PrOpened>,
}

impl ControlState {
    pub fn tail_hash(&self) -> &str {
        self.records.last().map_or(GENESIS, |r| r.hash.as_str())
    }

    pub fn next_seq(&self) -> u64 {
        self.records.last().map_or(1, |r| r.seq + 1)
    }

    pub fn request(&self, request_id: &str) -> Option<&StartRequested> {
        self.requests_by_id.get(request_id)
    }

    pub fn cancellation(&self, request_id: &str) -> Option<&StartCancelled> {
        self.cancelled_by_id.get(request_id)
    }

    /// Most recent `start.requested` matching `origin`.
    pub fn latest_request_for_origin(&self, origin: &str) -> Option<&StartRequested> {
        self.request_order
            .iter()
            .rev()
            .filter_map(|id| self.requests_by_id.get(id))
            .find(|r| r.origin == origin)
    }
}

#[derive(Debug)]
pub enum ControlError {
    Corrupt(String),
    Io(io::Error),
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ControlError::Corrupt(msg) => write!(f, "control ledger corrupt: {msg}"),
            ControlError::Io(e) => write!(f, "control ledger io: {e}"),
        }
    }
}

fn runtime_dir_path(common: &Path) -> PathBuf {
    common.join("agent-flow")
}

#[cfg(test)]
pub fn control_path(common: &Path) -> PathBuf {
    runtime_dir_path(common).join(CONTROL_LEDGER)
}

pub fn control_lock_path(common: &Path) -> PathBuf {
    runtime_dir_path(common).join(CONTROL_LOCK)
}

fn open_runtime_dir_fd(common: &Path, create: bool) -> io::Result<OwnedFd> {
    let dir = runtime_dir_path(common);
    if create {
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let fd = rustix::fs::open(
        &dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    Ok(fd)
}

fn parse_control_bytes(bytes: &[u8]) -> Result<ControlState, ControlError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| ControlError::Corrupt(format!("non-UTF-8 control ledger: {e}")))?;
    let mut state = ControlState {
        raw_bytes: bytes.to_vec(),
        ..ControlState::default()
    };
    let mut expected_prev = GENESIS.to_owned();

    for (idx, raw_line) in text.lines().enumerate() {
        let lineno = idx + 1;
        let expected_seq = lineno as u64;
        if raw_line.is_empty() {
            return Err(ControlError::Corrupt(format!("line {lineno}: empty line")));
        }
        let value: Value = serde_json::from_str(raw_line)
            .map_err(|e| ControlError::Corrupt(format!("line {lineno}: invalid JSON: {e}")))?;
        let obj = value
            .as_object()
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: expected JSON object")))?;
        let seq = obj
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: missing seq")))?;
        if seq != expected_seq {
            return Err(ControlError::Corrupt(format!(
                "line {lineno}: expected seq {expected_seq}, got {seq}"
            )));
        }
        let ts = obj
            .get("ts")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: missing ts")))?
            .to_owned();
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: missing type")))?
            .to_owned();
        let prev_hash = obj
            .get("prev_hash")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: missing prev_hash")))?
            .to_owned();
        if prev_hash != expected_prev {
            return Err(ControlError::Corrupt(format!(
                "line {lineno}: prev_hash mismatch (expected {expected_prev}, got {prev_hash})"
            )));
        }
        let hash = obj
            .get("hash")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: missing hash")))?
            .to_owned();
        let mut unsealed = obj.clone();
        unsealed.remove("hash");
        let computed = sha256_hex(&canonical(&Value::Object(unsealed)));
        if hash != computed {
            return Err(ControlError::Corrupt(format!(
                "line {lineno}: hash mismatch (expected {computed}, got {hash})"
            )));
        }
        let payload_val = obj
            .get("payload")
            .ok_or_else(|| ControlError::Corrupt(format!("line {lineno}: missing payload")))?;

        let payload = match kind.as_str() {
            "control.created" => {
                let p: ControlCreated = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if p.schema != 1 {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: unsupported control schema {}",
                        p.schema
                    )));
                }
                ControlPayload::ControlCreated(p)
            }
            "start.requested" => {
                let p: StartRequested = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if !state.requests_by_id.contains_key(&p.request_id) {
                    state.request_order.push(p.request_id.clone());
                }
                state.requests_by_id.insert(p.request_id.clone(), p.clone());
                ControlPayload::StartRequested(p)
            }
            "start.cancelled" => {
                let p: StartCancelled = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                state
                    .cancelled_by_id
                    .entry(p.request_id.clone())
                    .or_insert_with(|| p.clone());
                ControlPayload::StartCancelled(p)
            }
            "pr.opened" => {
                let p: PrOpened = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                state.prs_by_run.insert(p.run.clone(), p.clone());
                ControlPayload::PrOpened(p)
            }
            other => {
                return Err(ControlError::Corrupt(format!(
                    "line {lineno}: unknown control record type {other:?}"
                )));
            }
        };

        if seq == 1 && !matches!(payload, ControlPayload::ControlCreated(_)) {
            return Err(ControlError::Corrupt(
                "line 1: first record must be control.created".to_owned(),
            ));
        }

        expected_prev = hash.clone();
        state.records.push(ControlRecord {
            seq,
            ts,
            kind,
            prev_hash,
            hash,
            payload,
        });
    }

    if state.records.is_empty() {
        return Err(ControlError::Corrupt("control ledger is empty".to_owned()));
    }
    Ok(state)
}

/// Read and verify `<common>/agent-flow/control.jsonl`.
/// Returns `Ok(None)` if the file does not exist yet.
pub fn read(common: &Path) -> Result<Option<ControlState>, ControlError> {
    if crate::seams::fault_fail("ledger.corrupt_on_read") {
        return Err(ControlError::Corrupt(
            "injected fault: ledger.corrupt_on_read".to_owned(),
        ));
    }
    let dir_fd = match open_runtime_dir_fd(common, false) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ControlError::Io(e)),
    };
    let fd = match openat(
        &dir_fd,
        CONTROL_LEDGER,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => {
            return Err(ControlError::Corrupt(
                "control.jsonl is a symlink".to_owned(),
            ));
        }
        Err(errno) => return Err(ControlError::Io(errno.into())),
    };
    let st = fstat(&fd).map_err(|e| ControlError::Io(e.into()))?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(ControlError::Corrupt(
            "control.jsonl is not a regular file".to_owned(),
        ));
    }
    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(ControlError::Io)?;
    parse_control_bytes(&bytes).map(Some)
}

fn seal_control_line(seq: u64, prev_hash: &str, kind: &str, payload: Value) -> (Vec<u8>, String) {
    let ts = crate::seams::record_ts();
    let mut obj = Map::new();
    obj.insert("seq".into(), json!(seq));
    obj.insert("ts".into(), json!(ts));
    obj.insert("type".into(), json!(kind));
    obj.insert("prev_hash".into(), json!(prev_hash));
    obj.insert("payload".into(), payload);
    let hash = sha256_hex(&canonical(&Value::Object(obj.clone())));
    obj.insert("hash".into(), json!(hash));
    let mut line = canonical(&Value::Object(obj));
    line.push(b'\n');
    (line, hash)
}

fn write_control_atomic(dir_fd: &OwnedFd, bytes: &[u8]) -> io::Result<()> {
    let pid = std::process::id();
    let (tmp_name, tmp_fd) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".control.jsonl.tmp-{pid}-{n}");
        match openat(
            dir_fd,
            &candidate,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => break (candidate, fd),
            Err(rustix::io::Errno::EXIST) => continue,
            Err(errno) => return Err(errno.into()),
        }
    };
    let write_res = (|| -> io::Result<()> {
        let mut f = File::from(tmp_fd);
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        renameat(dir_fd, &tmp_name, dir_fd, CONTROL_LEDGER).map_err(io::Error::from)?;
        fsync(dir_fd).map_err(io::Error::from)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    }
    write_res
}

/// Append one record to `<common>/agent-flow/control.jsonl` atomically.
/// Caller MUST hold `control.lock`. Initializes `control.created` when absent.
pub fn append_under_lock(
    common: &Path,
    _lock: &TimedLock,
    kind: &str,
    payload: Value,
) -> Result<ControlState, ControlError> {
    let dir_fd = open_runtime_dir_fd(common, true).map_err(ControlError::Io)?;
    let existing = read(common)?;
    let mut out = Vec::new();
    let (mut next_seq, mut prev_hash) = match existing {
        Some(state) => {
            out.extend_from_slice(&state.raw_bytes);
            if !out.is_empty() && !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            (state.next_seq(), state.tail_hash().to_owned())
        }
        None => {
            let (genesis_line, genesis_hash) = seal_control_line(
                1,
                GENESIS,
                "control.created",
                json!({"schema": 1, "scope": "repo"}),
            );
            out.extend_from_slice(&genesis_line);
            (2, genesis_hash)
        }
    };

    let (rec_line, _) = seal_control_line(next_seq, &prev_hash, kind, payload);
    out.extend_from_slice(&rec_line);
    // Keep unused warnings away if extended later.
    let _ = (&mut next_seq, &mut prev_hash);

    // Validate full output before atomic rename.
    let parsed = parse_control_bytes(&out)?;
    write_control_atomic(&dir_fd, &out).map_err(ControlError::Io)?;
    Ok(parsed)
}

// --- Timed lock with owner record & /proc/locks holder termination (§6.5) -------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LockOwner {
    pub pid: u32,
    pub start_time: u64,
    pub verb: String,
    pub since_boottime_ns: u64,
    pub boot_id: String,
}

#[derive(Debug)]
pub enum LockError {
    Busy(String),
    Io(io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Busy(m) => f.write_str(m),
            LockError::Io(e) => write!(f, "{e}"),
        }
    }
}

pub struct TimedLock {
    _file: File,
    owner_path: PathBuf,
}

impl Drop for TimedLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.owner_path);
    }
}

pub fn owner_path_for(lock_path: &Path) -> PathBuf {
    let mut os = lock_path.as_os_str().to_os_string();
    os.push(".owner");
    PathBuf::from(os)
}

pub fn current_boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

pub fn boottime_ns() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let ts = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
        let nsec = u64::try_from(ts.tv_nsec).unwrap_or(0);
        secs.saturating_mul(1_000_000_000).saturating_add(nsec)
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
}

pub fn read_owner(lock_path: &Path) -> Option<LockOwner> {
    let bytes = fs::read(owner_path_for(lock_path)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn owner_is_alive(owner: &LockOwner) -> bool {
    let boot = current_boot_id();
    if !boot.is_empty() && !owner.boot_id.is_empty() && owner.boot_id != boot {
        return false;
    }
    af_sandbox::supervise::still_running(owner.pid, owner.start_time)
}

fn write_owner_atomic(owner_path: &Path, owner: &LockOwner) {
    let Some(parent) = owner_path.parent() else {
        return;
    };
    let Some(name) = owner_path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let pid = std::process::id();
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tmp-{pid}-{n}"));
    if let Ok(bytes) = serde_json::to_vec(owner)
        && fs::write(&tmp, &bytes).is_ok()
        && fs::rename(&tmp, owner_path).is_err()
    {
        let _ = fs::remove_file(&tmp);
    }
}

/// Find the PID holding an `FLOCK` on `(major, minor, ino)` from `/proc/locks`.
#[cfg(target_os = "linux")]
fn flock_holder_pid(major: u32, minor: u32, ino: u64) -> Option<u32> {
    let text = fs::read_to_string("/proc/locks").ok()?;
    let target = format!("{major:02x}:{minor:02x}:{ino}");
    let target_plain = format!("{major:x}:{minor:x}:{ino}");
    for line in text.lines() {
        // Format: `1: FLOCK  ADVISORY  WRITE 12345 fd:01:67890 0 EOF`
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        if cols[1] != "FLOCK" {
            continue;
        }
        if (cols[5] == target || cols[5] == target_plain)
            && let Ok(pid) = cols[4].parse::<u32>()
            && pid != std::process::id()
        {
            return Some(pid);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn flock_holder_pid(_major: u32, _minor: u32, _ino: u64) -> Option<u32> {
    None
}

/// Terminate the lock holder identified via `/proc/locks` using `pidfd_open` +
/// `/proc/locks` re-verification + `pidfd_send_signal(SIGKILL)` (CONTRACTS.md §6.5).
#[cfg(target_os = "linux")]
fn kill_lock_holder(lock_file: &File) -> bool {
    if crate::seams::disabled("lock_evidence") {
        return false;
    }
    let Ok(st) = fstat(lock_file) else {
        return false;
    };
    let dev = st.st_dev;
    let major = rustix::fs::major(dev);
    let minor = rustix::fs::minor(dev);
    let ino = st.st_ino;
    let Some(pid_raw) = flock_holder_pid(major, minor, ino) else {
        return false;
    };
    let Some(pid) = rustix::process::Pid::from_raw(pid_raw as i32) else {
        return false;
    };
    let Ok(pidfd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()) else {
        return false;
    };
    let _ = crate::seams::fault("holder.pidfd_opened");
    // Step 4: re-read `/proc/locks` to confirm the same pid still holds the lock.
    if flock_holder_pid(major, minor, ino) != Some(pid_raw) {
        return false;
    }
    if rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::KILL).is_err() {
        return false;
    }
    let wait_until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < wait_until {
        if flock_holder_pid(major, minor, ino) != Some(pid_raw) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    true
}

#[cfg(not(target_os = "linux"))]
fn kill_lock_holder(_lock_file: &File) -> bool {
    false
}

/// Check if a process is stopped (`T` or `t`) according to `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
pub fn pid_is_stopped(pid: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some(close) = stat.rfind(')') else {
        return false;
    };
    let state = stat[close + 1..].trim_start().as_bytes().first().copied();
    matches!(state, Some(b'T' | b't'))
}

#[cfg(not(target_os = "linux"))]
pub fn pid_is_stopped(_pid: u32) -> bool {
    false
}

impl TimedLock {
    /// Acquire an exclusive `flock` on `lock_path` up to `timeout` (shortened by
    /// `AF_TEST_LOCK_DEADLINE_S` in `test-seams` builds).
    ///
    /// If `kill_after` is `Some(wait)`, after `wait` elapses without acquiring the
    /// lock (or if the recorded owner exceeded the holder-age deadline), the holder
    /// is verified via `/proc/locks` and terminated per CONTRACTS.md §6.5.
    pub fn acquire(
        lock_path: &Path,
        verb: &str,
        timeout: Duration,
        kill_after: Option<Duration>,
    ) -> Result<Self, LockError> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent).map_err(LockError::Io)?;
        }
        let fd = rustix::fs::open(
            lock_path,
            OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .map_err(|e| LockError::Io(e.into()))?;
        let st = fstat(&fd).map_err(|e| LockError::Io(e.into()))?;
        if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
            return Err(LockError::Io(io::Error::other(format!(
                "lock path {} is not a regular file",
                lock_path.display()
            ))));
        }
        let file = File::from(fd);
        let eff_timeout = crate::seams::lock_deadline(timeout);
        let start = Instant::now();
        let deadline = start + eff_timeout;
        let age_limit_ns =
            crate::seams::lock_deadline_secs(DEFAULT_LOCK_SECS).saturating_mul(1_000_000_000);
        let mut killed_once = false;

        loop {
            match file.try_lock() {
                Ok(()) => {
                    let owner_path = owner_path_for(lock_path);
                    let pid = std::process::id();
                    let owner = LockOwner {
                        pid,
                        start_time: af_sandbox::supervise::start_time_of(pid).unwrap_or(0),
                        verb: verb.to_owned(),
                        since_boottime_ns: boottime_ns(),
                        boot_id: current_boot_id(),
                    };
                    write_owner_atomic(&owner_path, &owner);
                    return Ok(TimedLock {
                        _file: file,
                        owner_path,
                    });
                }
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(LockError::Io(e)),
            }

            if !killed_once && let Some(wait) = kill_after {
                let mut should_kill = false;
                let eff_wait = crate::seams::lock_deadline(wait).min(eff_timeout);
                if start.elapsed() >= eff_wait {
                    should_kill = true;
                }
                if !should_kill && let Some(owner) = read_owner(lock_path) {
                    let boot = current_boot_id();
                    let same_boot =
                        boot.is_empty() || owner.boot_id.is_empty() || owner.boot_id == boot;
                    if same_boot {
                        let now_ns = boottime_ns();
                        if now_ns.saturating_sub(owner.since_boottime_ns) > age_limit_ns {
                            should_kill = true;
                        }
                    }
                }
                if should_kill {
                    killed_once = true;
                    if kill_lock_holder(&file) {
                        continue;
                    }
                }
            }

            if Instant::now() >= deadline {
                return Err(LockError::Busy(format!(
                    "lock {} is held; try again",
                    lock_path.display()
                )));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

// --- Scope helpers, run desired state, tombstoned request sweep & board ---------------------

pub fn ledger_exists(common: &Path, run: &str) -> bool {
    let ledger = common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("ledger.jsonl");
    fs::symlink_metadata(ledger).is_ok()
}

/// Compute `desired(run)` per CONTRACTS.md §2.4 (M0: `aborted`, `done`, `live`, `unknown`).
pub fn run_desired(common: &Path, run: &str) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let has_aborted_marker = fs::symlink_metadata(run_dir.join("aborted.json")).is_ok();
    let has_intent = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
    let ledger_path = run_dir.join("ledger.jsonl");
    let bytes = match fs::read(&ledger_path) {
        Ok(b) => b,
        Err(_) => {
            return if has_aborted_marker || has_intent {
                "aborted"
            } else {
                "unknown"
            };
        }
    };
    let read = af_core::read(&bytes, run);
    let mut saw_aborted = false;
    let mut saw_done = false;
    for rec in &read.ledger.records {
        match rec.payload {
            Payload::RunAborted(_) => saw_aborted = true,
            Payload::RunDone(_) => saw_done = true,
            _ => {}
        }
    }
    if saw_aborted || has_aborted_marker {
        return "aborted";
    }
    if saw_done {
        return "done";
    }
    if has_intent {
        return "aborted";
    }
    if read.error.is_some() {
        return "unknown";
    }
    "live"
}

/// Read `(origin, request_id)` from `run.created` of an existing run ledger.
pub fn run_created_meta(common: &Path, run: &str) -> (Option<String>, Option<String>) {
    let ledger_path = common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("ledger.jsonl");
    let Ok(bytes) = fs::read(ledger_path) else {
        return (None, None);
    };
    let read = af_core::read(&bytes, run);
    for rec in &read.ledger.records {
        if let Payload::RunCreated(c) = &rec.payload {
            return (c.origin.clone(), c.request_id.clone());
        }
    }
    (None, None)
}

/// Check if any existing run in `<common>/agent-flow/runs/` has `run.created.origin == origin`
/// and is non-terminal (`desired` not `"aborted"` and not `"done"`).
pub fn has_live_run_for_origin(common: &Path, origin: &str, exclude_run: Option<&str>) -> bool {
    let runs_dir = common.join("agent-flow").join("runs");
    let Ok(entries) = fs::read_dir(runs_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let run = entry.file_name().to_string_lossy().into_owned();
        if exclude_run == Some(run.as_str()) {
            continue;
        }
        if !ledger_exists(common, &run) {
            continue;
        }
        let (run_origin, _) = run_created_meta(common, &run);
        if run_origin.as_deref() == Some(origin) {
            let d = run_desired(common, &run);
            if d != "aborted" && d != "done" {
                return true;
            }
        }
    }
    false
}

/// Open K1's validated `cgroup::Root` for `scope_root_hint` (falling back to `<state>/scope.json`).
pub fn open_root_for_scope(
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
) -> Option<af_sandbox::cgroup::Root> {
    if let Some(st) = state
        && let Ok(Some(root)) = af_sandbox::cgroup::Root::from_template(st)
    {
        match scope_root_hint {
            None => return Some(root),
            Some(hint) if root.path() == Path::new(hint) => return Some(root),
            Some(_) => {}
        }
    }
    let hint = scope_root_hint?;
    if !Path::new(hint).is_dir() {
        return None;
    }
    // Validate `hint` through K1's `Root::from_template` using a private ephemeral dir
    // so cross-state-root callers still use K1's exact mount & path verification.
    let pid = std::process::id();
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("afdesk-scope-open-{pid}-{n}"));
    if fs::create_dir(&tmp).is_err() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700));
    }
    let cfg = json!({"schema": 1, "root": hint, "grade": "A"});
    let res = if fs::write(tmp.join("scope.json"), cfg.to_string()).is_ok() {
        af_sandbox::cgroup::Root::from_template(&tmp).ok().flatten()
    } else {
        None
    };
    let _ = fs::remove_file(tmp.join("scope.json"));
    let _ = fs::remove_dir(&tmp);
    res
}

/// True when the current process is inside a `run-*`, `role-*`, or `start-*` cgroup
/// under `scope_root_hint` or `<state>/scope.json` (CONTRACTS.md §5.3(1)).
pub fn self_in_scope(state: Option<&Path>, scope_root_hint: Option<&str>) -> bool {
    let Some(root) = open_root_for_scope(state, scope_root_hint) else {
        return false;
    };
    let Ok(Some(rel)) = af_sandbox::cgroup::self_scope_rel(&root) else {
        return false;
    };
    rel.starts_with("run-") || rel.starts_with("role-") || rel.starts_with("start-")
}

/// Check if any member PID of `leaf` looks like a live `af start` starter process.
pub fn start_scope_has_live_starter(common: &Path, leaf: &af_sandbox::cgroup::Leaf) -> bool {
    let Ok(members) = leaf.members() else {
        return false;
    };
    if members.is_empty() {
        return false;
    }
    let self_pid = std::process::id();
    let owner = read_owner(&crate::journal::lock_path(common));
    for pid in members {
        if pid == self_pid {
            continue;
        }
        if let Some(ref o) = owner
            && o.pid == pid
            && owner_is_alive(o)
        {
            return true;
        }
        // Check `/proc/<pid>/cmdline` for `af` + `start` (live, non-zombie).
        let Some(st) = af_sandbox::supervise::start_time_of(pid) else {
            continue;
        };
        if !af_sandbox::supervise::still_running(pid, st) {
            continue;
        }
        if let Ok(cmdline) = fs::read(format!("/proc/{pid}/cmdline")) {
            let parts: Vec<&[u8]> = cmdline
                .split(|b| *b == 0)
                .filter(|s| !s.is_empty())
                .collect();
            if parts.len() >= 2 && parts[1] == b"start" {
                return true;
            }
        }
    }
    false
}

/// Clean up one tombstoned request's start scope and start journal within `deadline`.
/// Returns a list of remaining `pending` item names (`start_scope`, `start_journal`).
pub fn cleanup_tombstoned_request(
    leader: &Path,
    common: &Path,
    req: &StartRequested,
    deadline: Instant,
    allow_kill_lock_holder: bool,
) -> Vec<String> {
    let mut pending = Vec::new();
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();

    // 1. Kill start scope (if configured and exists) and wait for populated == 0.
    if let Some(root) = open_root_for_scope(state.as_deref(), req.scope_root.as_deref())
        && let Ok(Some(leaf)) = root.open_start_scope(&req.request_id)
    {
        let kill_deadline = deadline.min(Instant::now() + Duration::from_secs(5));
        let emptied = leaf.kill(kill_deadline).unwrap_or(false);
        if emptied {
            let _ = leaf.remove();
        } else if leaf.populated().unwrap_or(false) {
            pending.push("start_scope".to_owned());
        }
    }

    // 2. Acquire worktree-create.lock and roll back start journal if present.
    if crate::journal::exists(common, &req.run) && !ledger_exists(common, &req.run) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            pending.push("start_journal".to_owned());
            return pending;
        }
        let kill_after = if allow_kill_lock_holder {
            Some(Duration::from_secs(5).min(remaining / 2))
        } else {
            None
        };
        match TimedLock::acquire(
            &crate::journal::lock_path(common),
            "cleanup-request",
            remaining,
            kill_after,
        ) {
            Ok(_create_lock) => {
                if ledger_exists(common, &req.run) {
                    // Genesis appeared concurrently; leave run alone for run abort.
                    return pending;
                }
                if crate::journal::exists(common, &req.run) {
                    let layout = af_install::kitjson::Layout::new(leader, common);
                    let ctl = match af_install::kitjson::read(&layout) {
                        af_install::kitjson::Installed::Present(rec) => {
                            crate::gitctl::Ctl::from_record(&rec, common)
                        }
                        _ => None,
                    };
                    if let Some(ctl) = ctl {
                        match crate::journal::rollback_request(&ctl, leader, common, &req.run) {
                            Ok(done) if done.committed || done.left.is_empty() => {}
                            _ => pending.push("start_journal".to_owned()),
                        }
                    } else {
                        pending.push("start_journal".to_owned());
                    }
                }
            }
            Err(_) => {
                pending.push("start_journal".to_owned());
            }
        }
    }

    // Final best-effort rmdir of empty start scope after journal rollback.
    if let Some(root) = open_root_for_scope(state.as_deref(), req.scope_root.as_deref())
        && let Ok(Some(leaf)) = root.open_start_scope(&req.request_id)
        && !leaf.populated().unwrap_or(true)
    {
        let _ = leaf.remove();
    }

    pending
}

/// Best-effort out-of-scope tombstoned-request sweep for the current git repo.
pub fn sweep_current_repo() {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let Ok(common) = af_git::common_dir(&cwd) else {
        return;
    };
    let Some(leader) = af_install::target::leader_of(&common) else {
        return;
    };
    sweep_tombstoned_requests(&leader, &common);
}

/// Out-of-scope tombstoned-request sweep called by lock-acquiring verbs (CONTRACTS.md §6.6).
pub fn sweep_tombstoned_requests(leader: &Path, common: &Path) {
    if crate::seams::disabled("sweep") || crate::seams::disabled("sweep_requests") {
        return;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep") && self_in_scope(state.as_deref(), None) {
        return;
    }
    let Ok(Some(ctl_state)) = read(common) else {
        return;
    };
    let sweep_deadline = Instant::now() + Duration::from_secs(2);
    for req_id in &ctl_state.request_order {
        if Instant::now() >= sweep_deadline {
            break;
        }
        if !ctl_state.cancelled_by_id.contains_key(req_id) {
            continue;
        }
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if ledger_exists(common, &req.run) {
            continue;
        }
        let has_journal = crate::journal::exists(common, &req.run);
        let has_scope = open_root_for_scope(state.as_deref(), req.scope_root.as_deref())
            .and_then(|r| r.open_start_scope(req_id).ok().flatten())
            .is_some();
        if !has_journal && !has_scope {
            continue;
        }
        let _ = cleanup_tombstoned_request(leader, common, req, sweep_deadline, true);
    }
}

/// Pending cleanup entries for tombstoned requests (read-only, for `af doctor` & `af status --board`).
pub fn pending_for_request(common: &Path, req: &StartRequested, cancelled: bool) -> Vec<String> {
    let mut pending = Vec::new();
    if !cancelled || ledger_exists(common, &req.run) {
        return pending;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if let Some(root) = open_root_for_scope(state.as_deref(), req.scope_root.as_deref())
        && let Ok(Some(leaf)) = root.open_start_scope(&req.request_id)
        && leaf.populated().unwrap_or(false)
    {
        pending.push("start_scope".to_owned());
    }
    if crate::journal::exists(common, &req.run) {
        pending.push("start_journal".to_owned());
    }
    pending
}

pub fn pending_request_cleanups(common: &Path) -> Vec<Value> {
    let Ok(Some(ctl_state)) = read(common) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = pending_for_request(common, req, cancelled);
        if !pending.is_empty() {
            out.push(json!({
                "request_id": req.request_id,
                "run": req.run,
                "pending": pending,
                "recovery": [],
            }));
        }
    }
    out
}

/// Minimal read-only `af status --board` (CONTRACTS.md §3.7) supporting K7 verification
/// (expanded with full card state, leaves, self/scope details in K20).
pub fn status_board_cmd(opts: &crate::lifecycle::StatusOpts) -> Result<(String, u8), (String, u8)> {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd)
        .map_err(|_| ("status --board: not inside a git repository".to_owned(), 2))?;
    let ctl_state = match read(&common) {
        Ok(s) => s.unwrap_or_default(),
        Err(e) => return Err((format!("status --board: {e}"), 1)),
    };

    let filter_run = opts.select.run.as_deref();
    let mut runs = Vec::new();
    let mut seen_runs = BTreeSet::new();
    let runs_dir = common.join("agent-flow").join("runs");
    if let Ok(entries) = fs::read_dir(&runs_dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for run in names {
            if let Some(want) = filter_run
                && run != want
            {
                continue;
            }
            if !ledger_exists(&common, &run) {
                continue;
            }
            seen_runs.insert(run.clone());
            let desired = run_desired(&common, &run);
            let run_dir = runs_dir.join(&run);
            let intent_pending = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok()
                && desired != "done"
                && fs::symlink_metadata(run_dir.join("aborted.json")).is_err()
                && !matches!(
                    fs::read(run_dir.join("ledger.jsonl"))
                        .ok()
                        .map(|b| af_core::read(&b, &run)
                            .ledger
                            .records
                            .iter()
                            .any(|r| matches!(r.payload, Payload::RunAborted(_)))),
                    Some(true)
                );
            let (origin, request_id) = run_created_meta(&common, &run);
            let card_state = match desired {
                "aborted" => "CANCELLED",
                "done" => "READY_TO_MERGE",
                _ => "IDLE",
            };
            runs.push(json!({
                "run": run,
                "desired": desired,
                "intent_pending": intent_pending,
                "origin": origin,
                "request_id": request_id,
                "cleanup": {"pending": [], "recovery": []},
                "card_state": card_state,
            }));
        }
    }

    let mut requests = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if ledger_exists(&common, &req.run) {
            continue;
        }
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = pending_for_request(&common, req, cancelled);
        requests.push(json!({
            "request_id": req.request_id,
            "origin": req.origin,
            "run": req.run,
            "title": req.title,
            "provider": req.provider,
            "state": if cancelled { "cancelled" } else { "queued" },
            "cleanup": {"pending": pending, "recovery": []},
        }));
    }

    // Build per-origin `cards[]` deduplicated by latest request/run per origin.
    let mut cards_by_origin: BTreeMap<String, Value> = BTreeMap::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if req.origin.is_empty() {
            continue;
        }
        let has_genesis = ledger_exists(&common, &req.run);
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let card_state = if cancelled && !has_genesis {
            "CANCELLED"
        } else if !has_genesis {
            "QUEUED"
        } else {
            match run_desired(&common, &req.run) {
                "aborted" => "CANCELLED",
                "done" => "READY_TO_MERGE",
                _ => "IDLE",
            }
        };
        cards_by_origin.insert(
            req.origin.clone(),
            json!({
                "origin": req.origin,
                "request_id": req.request_id,
                "run": if has_genesis { Some(&req.run) } else { None },
                "card_state": card_state,
            }),
        );
    }
    let cards: Vec<Value> = cards_by_origin.into_values().collect();
    let prs: Vec<Value> = ctl_state
        .prs_by_run
        .values()
        .map(|p| json!({"run": p.run, "sha": p.sha, "url": p.url, "number": p.number, "merged": false}))
        .collect();

    let state_dir =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    let scope_val = state_dir
        .as_deref()
        .and_then(|s| af_sandbox::cgroup::read_scope_json(s).ok().flatten())
        .map(|cfg| json!({"grade": cfg.grade, "root": cfg.root}))
        .unwrap_or_else(|| json!({"grade": "none", "root": null}));

    let body = json!({
        "schema": "af-board/1",
        "runs": runs,
        "requests": requests,
        "cards": cards,
        "prs": prs,
        "scope": scope_val,
    });
    Ok((crate::line(&body), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_and_uuid_validation() {
        assert!(valid_origin("card:demo-1_a"));
        assert!(valid_origin("issue:150"));
        assert!(!valid_origin("CARD:demo"));
        assert!(!valid_origin("card:"));
        assert!(!valid_origin("card:bad space"));
        assert!(!valid_origin("nocolon"));
        assert!(!valid_origin(&format!("card:{}", "a".repeat(65))));

        assert!(valid_uuid("0196f3a0-1111-7222-8333-444444444444"));
        assert!(!valid_uuid("not-a-uuid"));
        assert!(!valid_uuid("../escape"));
    }

    #[test]
    fn control_ledger_append_and_detects_tampering() {
        let dir = std::env::temp_dir().join(format!("af-ctl-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let common = dir.join(".git");
        fs::create_dir_all(&common).unwrap();

        let lock = TimedLock::acquire(
            &control_lock_path(&common),
            "test",
            Duration::from_secs(5),
            None,
        )
        .unwrap();
        let st1 = append_under_lock(
            &common,
            &lock,
            "start.requested",
            json!({
                "request_id": "0196f3a0-1111-7222-8333-444444444444",
                "origin": "card:u1",
                "run": "0196f3a0-2222-7333-8444-555555555555",
                "by": "human"
            }),
        )
        .unwrap();
        assert_eq!(st1.records.len(), 2);
        assert_eq!(st1.records[0].kind, "control.created");
        assert_eq!(st1.records[1].kind, "start.requested");
        assert_eq!(st1.records[1].prev_hash, st1.records[0].hash);

        let st2 = append_under_lock(
            &common,
            &lock,
            "start.cancelled",
            json!({
                "request_id": "0196f3a0-1111-7222-8333-444444444444",
                "cause": "user",
                "by": "human"
            }),
        )
        .unwrap();
        assert_eq!(st2.records.len(), 3);
        drop(lock);
        assert!(!owner_path_for(&control_lock_path(&common)).exists());

        // Tamper one byte in line 2 -> read() must report Corrupt.
        let p = control_path(&common);
        let tampered = fs::read_to_string(&p)
            .unwrap()
            .replace("card:u1", "card:u2");
        fs::write(&p, tampered).unwrap();
        assert!(matches!(read(&common), Err(ControlError::Corrupt(_))));

        let _ = fs::remove_dir_all(&dir);
    }
}
