//! Repository control ledger (`<common>/agent-flow/control.jsonl`), inode-pinned
//! timed locks with owner records & `/proc/locks` holder termination (CONTRACTS.md
//! §2.2, §3.4, §3.5, §4.6, §6.5, §6.6), and minimal K7 board query stub.

use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_core::ledger::{GENESIS, canonical, sha256_hex};
use af_core::record::Payload;
use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, linkat, openat, renameat, statat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const CONTROL_LEDGER: &str = "control.jsonl";
pub const CONTROL_LOCK: &str = "control.lock";
pub const DEFAULT_LOCK_SECS: u64 = 60;
const MAX_BUDGET_SECS: u64 = 86_400;
const GUARD_MAX_AGE_NS: u64 = 150 * 1_000_000_000;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Compute an overflow-safe absolute deadline from `secs` (clamped so `u64::MAX` never panics).
pub fn deadline_from_secs(secs: u64) -> Instant {
    let dur = Duration::from_secs(secs.min(MAX_BUDGET_SECS));
    Instant::now()
        .checked_add(dur)
        .unwrap_or_else(|| Instant::now() + Duration::from_secs(3600))
}

/// Whether the `start_scope_unique` test seam is disabled (reverting to legacy 12-char prefix
/// to reproduce collision failures in Design Change #62 tests). Always `false` in default builds.
pub fn use_legacy_start_scope_prefix() -> bool {
    crate::seams::disabled("start_scope_unique")
}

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

/// Validate canonical RFC 9562 36-char hyphenated UUID (`8-4-4-4-12` hex digits).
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
    if bytes.is_empty() {
        return Err(ControlError::Corrupt("control ledger is empty".to_owned()));
    }
    if !bytes.ends_with(b"\n") {
        return Err(ControlError::Corrupt(
            "control ledger is missing trailing newline".to_owned(),
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|e| ControlError::Corrupt(format!("non-UTF-8 control ledger: {e}")))?;
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut state = ControlState {
        raw_bytes: bytes.to_vec(),
        ..ControlState::default()
    };
    let mut expected_prev = GENESIS.to_owned();

    for (idx, raw_line) in body.split('\n').enumerate() {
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
                if seq != 1 {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: duplicate control.created"
                    )));
                }
                let p: ControlCreated = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if p.schema != 1 {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: unsupported control schema {}",
                        p.schema
                    )));
                }
                if p.scope != "repo" {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: unexpected control scope {:?}",
                        p.scope
                    )));
                }
                ControlPayload::ControlCreated(p)
            }
            "start.requested" => {
                let p: StartRequested = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if !valid_uuid(&p.request_id) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid request_id {:?}",
                        p.request_id
                    )));
                }
                if !crate::is_uuidv7(&p.run) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid run id {:?}",
                        p.run
                    )));
                }
                if !p.origin.is_empty() && !valid_origin(&p.origin) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid origin {:?}",
                        p.origin
                    )));
                }
                if let Some(ref prov) = p.provider
                    && !valid_provider(prov)
                {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid provider {:?}",
                        prov
                    )));
                }
                if state.requests_by_id.contains_key(&p.request_id) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: duplicate start.requested for {}",
                        p.request_id
                    )));
                }
                state.request_order.push(p.request_id.clone());
                state.requests_by_id.insert(p.request_id.clone(), p.clone());
                ControlPayload::StartRequested(p)
            }
            "start.cancelled" => {
                let p: StartCancelled = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if !valid_uuid(&p.request_id) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid cancelled request_id {:?}",
                        p.request_id
                    )));
                }
                if !matches!(p.cause.as_str(), "user" | "hold") {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid cancellation cause {:?}",
                        p.cause
                    )));
                }
                state
                    .cancelled_by_id
                    .entry(p.request_id.clone())
                    .or_insert_with(|| p.clone());
                ControlPayload::StartCancelled(p)
            }
            "pr.opened" => {
                let p: PrOpened = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if !crate::is_uuidv7(&p.run) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid pr.opened run {:?}",
                        p.run
                    )));
                }
                if p.sha.is_empty() {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: empty pr.opened sha"
                    )));
                }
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

/// Read and verify `<common>/agent-flow/control.jsonl` without following symlinks or blocking on FIFOs.
/// Returns `Ok(None)` if the file does not exist yet.
pub fn read(common: &Path) -> Result<Option<ControlState>, ControlError> {
    if crate::seams::fault("ledger.corrupt_on_read").is_err() {
        return Err(ControlError::Corrupt(
            "injected ledger.corrupt_on_read".to_owned(),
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
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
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

/// Explicitly fsync `control.jsonl` and its parent directory under `control.lock`
/// (ensures tombstone durability on retries after a prior dir-fsync failure, #83 #6).
pub fn sync_control_ledger(common: &Path, _lock: &TimedLock) -> io::Result<()> {
    let dir_fd = open_runtime_dir_fd(common, false)?;
    let fd = openat(
        &dir_fd,
        CONTROL_LEDGER,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other("control.jsonl is not a regular file"));
    }
    fsync(&fd).map_err(io::Error::from)?;
    fsync(&dir_fd).map_err(io::Error::from)?;
    Ok(())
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
    let (next_seq, prev_hash) = match existing {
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

    // Validate full output before atomic rename.
    let parsed = parse_control_bytes(&out)?;
    write_control_atomic(&dir_fd, &out).map_err(ControlError::Io)?;
    Ok(parsed)
}

// --- Inode-pinned timed lock with owner record & /proc/locks holder termination (§6.5) ------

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

/// Policy controlling when `TimedLock` may terminate a wedged lock holder (§6.5).
#[derive(Clone, Copy, Debug)]
pub enum HolderKillPolicy {
    /// Never kill the lock holder (2s sweep, in-scope callers).
    Never,
    /// Kill only when `.owner` age >= 60s (or `AF_TEST_LOCK_DEADLINE_S`) AND `/proc/locks`
    /// `FLOCK` holder matches `.owner` PID + `start_time` + `boot_id` (§6.5(c)).
    AfterOwnerAge,
    /// Kill after waiting `Duration` (shortened by `AF_TEST_LOCK_DEADLINE_S`) OR after
    /// verified `.owner` age >= 60s (out-of-scope abort, §6.5(a)&(c)).
    AfterWaitOrAge(Duration),
    /// Kill after waiting `Duration` ONLY if the `/proc/locks` holder is stopped (`T`/`t`),
    /// OR after verified `.owner` age >= 60s (no-scope abort, §3.5).
    IfStoppedOrAge(Duration),
}

pub struct TimedLock {
    _file: File,
    dir_fd: OwnedFd,
    owner_name: String,
}

impl Drop for TimedLock {
    fn drop(&mut self) {
        let _ = unlinkat(&self.dir_fd, &self.owner_name, AtFlags::empty());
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

fn write_owner_atomic_in_dir(
    dir_fd: &OwnedFd,
    owner_name: &str,
    owner: &LockOwner,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(owner).map_err(io::Error::other)?;
    let pid = std::process::id();
    let (tmp_name, tmp_fd) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".{owner_name}.tmp-{pid}-{n}");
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
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        renameat(dir_fd, &tmp_name, dir_fd, owner_name).map_err(io::Error::from)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    }
    write_res
}

fn lock_replaced(name: &str, why: &str) -> io::Error {
    io::Error::other(format!("{name} {why}"))
}

fn present_in_dir(dir_fd: &OwnedFd, name: &str) -> io::Result<Option<rustix::fs::Stat>> {
    match statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Ok(Some(st)),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(errno) => Err(errno.into()),
    }
}

fn relink_in_dir(
    dir_fd: &OwnedFd,
    from: &str,
    stat: &rustix::fs::Stat,
    to: &str,
) -> io::Result<()> {
    if !rustix::fs::FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(lock_replaced(from, "is not a regular file"));
    }
    match linkat(dir_fd, from, dir_fd, to, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => Ok(()),
        Err(errno) => Err(errno.into()),
    }
}

fn create_pinned_lock_names(
    dir_fd: &OwnedFd,
    lock_name: &str,
    anchor_name: &str,
) -> io::Result<()> {
    let pid = std::process::id();
    let (tmp_name, tmp_fd) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".{lock_name}.init-{pid}-{n}");
        match openat(
            dir_fd,
            &candidate,
            OFlags::CREATE | OFlags::EXCL | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => break (candidate, fd),
            Err(rustix::io::Errno::EXIST) => continue,
            Err(errno) => return Err(errno.into()),
        }
    };
    drop(tmp_fd);
    let res = (|| -> io::Result<()> {
        match linkat(dir_fd, &tmp_name, dir_fd, anchor_name, AtFlags::empty()) {
            Ok(()) => {}
            Err(rustix::io::Errno::EXIST) => return Ok(()),
            Err(errno) => return Err(errno.into()),
        }
        match linkat(dir_fd, &tmp_name, dir_fd, lock_name, AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(errno) => return Err(errno.into()),
        }
        fsync(dir_fd).map_err(io::Error::from)?;
        Ok(())
    })();
    let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    res
}

/// Ensure both `<lock>` and `<lock>.anchor` exist in `dir_fd` (matching `store.rs:425`, #124/#140).
fn ensure_pinned_lock_names(
    dir_fd: &OwnedFd,
    lock_name: &str,
    anchor_name: &str,
) -> io::Result<()> {
    for _ in 0..8 {
        match (
            present_in_dir(dir_fd, anchor_name)?,
            present_in_dir(dir_fd, lock_name)?,
        ) {
            (Some(_), Some(_)) => return Ok(()),
            (Some(anchor), None) => relink_in_dir(dir_fd, anchor_name, &anchor, lock_name)?,
            (None, Some(lock)) => relink_in_dir(dir_fd, lock_name, &lock, anchor_name)?,
            (None, None) => create_pinned_lock_names(dir_fd, lock_name, anchor_name)?,
        }
    }
    Err(io::Error::other(format!(
        "{lock_name} lock names keep changing"
    )))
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

/// Terminate the lock holder identified via `/proc/locks` using `pidfd_open` +
/// `/proc/locks` re-verification + `pidfd_send_signal(SIGKILL)` + bounded `pidfd` poll
/// (CONTRACTS.md §6.5).
///
/// If `expected_owner` is `Some`, verifies `/proc/locks` holder PID + `start_time` + `boot_id`
/// match `.owner` before killing (prevents stale `.owner` from killing a new holder, #83 #3).
/// If `require_stopped` is `true`, kills only when the holder is stopped (`T`/`t`).
#[cfg(target_os = "linux")]
fn kill_lock_holder(
    lock_file: &File,
    expected_owner: Option<&LockOwner>,
    require_stopped: bool,
    deadline: Instant,
) -> Result<bool, LockError> {
    if crate::seams::disabled("lock_evidence") {
        return Ok(false);
    }
    let Ok(st) = fstat(lock_file) else {
        return Ok(false);
    };
    let dev = st.st_dev;
    let major = rustix::fs::major(dev);
    let minor = rustix::fs::minor(dev);
    let ino = st.st_ino;
    let Some(pid_raw) = flock_holder_pid(major, minor, ino) else {
        return Ok(false);
    };
    if let Some(owner) = expected_owner {
        let boot = current_boot_id();
        if boot.is_empty() || owner.boot_id != boot || owner.pid != pid_raw {
            return Ok(false);
        }
        if af_sandbox::supervise::start_time_of(pid_raw) != Some(owner.start_time) {
            return Ok(false);
        }
    }
    if require_stopped && !pid_is_stopped(pid_raw) {
        return Ok(false);
    }
    let Some(pid) = rustix::process::Pid::from_raw(pid_raw as i32) else {
        return Ok(false);
    };
    let Ok(pidfd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()) else {
        return Ok(false);
    };
    // Fault point §6.5 step 3: `:fail` MUST abort the kill! (#83 #15)
    if let Err((msg, _)) = crate::seams::fault("holder.pidfd_opened") {
        return Err(LockError::Io(io::Error::other(msg)));
    }
    // Step 4: re-read `/proc/locks` to confirm the same pid still holds the lock.
    if flock_holder_pid(major, minor, ino) != Some(pid_raw) {
        return Ok(false);
    }
    if rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::KILL).is_err() {
        return Ok(false);
    }
    // Step 5: wait for pidfd readability bounded by min(2s, remaining budget) (§6.5, #83 #7).
    let wait_rem = deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(2));
    let wait_until = Instant::now() + wait_rem;
    while Instant::now() < wait_until {
        let slice = wait_until
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(50));
        let ts = rustix::event::Timespec {
            tv_sec: i64::try_from(slice.as_secs()).unwrap_or(0),
            tv_nsec: i64::from(slice.subsec_nanos()),
        };
        let mut fds = [rustix::event::PollFd::new(
            &pidfd,
            rustix::event::PollFlags::IN,
        )];
        match rustix::event::poll(&mut fds, Some(&ts)) {
            Ok(n) if n > 0 => return Ok(true),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => break,
        }
    }
    Ok(true)
}

#[cfg(not(target_os = "linux"))]
fn kill_lock_holder(
    _lock_file: &File,
    _expected_owner: Option<&LockOwner>,
    _require_stopped: bool,
    _deadline: Instant,
) -> Result<bool, LockError> {
    Ok(false)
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
    /// Acquire an inode-pinned exclusive `flock` on `lock_path` up to `timeout`
    /// (shortened by `AF_TEST_LOCK_DEADLINE_S` in `test-seams` builds).
    pub fn acquire(
        lock_path: &Path,
        verb: &str,
        timeout: Duration,
        policy: HolderKillPolicy,
    ) -> Result<Self, LockError> {
        let eff_timeout = crate::seams::lock_deadline(timeout);
        let deadline = Instant::now() + eff_timeout;
        Self::acquire_until(lock_path, verb, deadline, policy)
    }

    /// Acquire an inode-pinned exclusive `flock` on `lock_path` bounded by an absolute `deadline`.
    pub fn acquire_until(
        lock_path: &Path,
        verb: &str,
        deadline: Instant,
        policy: HolderKillPolicy,
    ) -> Result<Self, LockError> {
        let parent = lock_path.parent().ok_or_else(|| {
            LockError::Io(io::Error::other(format!(
                "lock path {} has no parent",
                lock_path.display()
            )))
        })?;
        let lock_name = lock_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| {
                LockError::Io(io::Error::other(format!(
                    "lock path {} has non-UTF-8 file name",
                    lock_path.display()
                )))
            })?;
        let anchor_name = format!("{lock_name}.anchor");
        let owner_name = format!("{lock_name}.owner");

        fs::create_dir_all(parent).map_err(LockError::Io)?;
        let dir_fd = rustix::fs::open(
            parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| LockError::Io(e.into()))?;
        ensure_pinned_lock_names(&dir_fd, lock_name, &anchor_name).map_err(LockError::Io)?;

        let fd = match openat(
            &dir_fd,
            lock_name,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => {
                return Err(LockError::Io(lock_replaced(lock_name, "disappeared")));
            }
            Err(rustix::io::Errno::LOOP) => {
                return Err(LockError::Io(lock_replaced(lock_name, "is a symlink")));
            }
            Err(errno) => return Err(LockError::Io(errno.into())),
        };
        let held = fstat(&fd).map_err(|e| LockError::Io(e.into()))?;
        if !rustix::fs::FileType::from_raw_mode(held.st_mode).is_file() {
            return Err(LockError::Io(lock_replaced(
                lock_name,
                "is not a regular file",
            )));
        }
        let same_inode = |name: &str| {
            statat(&dir_fd, name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|now| now.st_dev == held.st_dev && now.st_ino == held.st_ino)
        };
        if !same_inode(&anchor_name) {
            return Err(LockError::Io(lock_replaced(
                lock_name,
                "is not the inode its anchor pins",
            )));
        }

        let file = File::from(fd);
        let start = Instant::now();
        let age_limit_ns =
            crate::seams::lock_deadline_secs(DEFAULT_LOCK_SECS).saturating_mul(1_000_000_000);
        let mut killed_once = false;

        loop {
            match file.try_lock() {
                Ok(()) => {
                    if !(same_inode(lock_name) && same_inode(&anchor_name)) {
                        return Err(LockError::Io(lock_replaced(
                            lock_name,
                            "was replaced while waiting for it",
                        )));
                    }
                    let pid = std::process::id();
                    let owner = LockOwner {
                        pid,
                        start_time: af_sandbox::supervise::start_time_of(pid).unwrap_or(0),
                        verb: verb.to_owned(),
                        since_boottime_ns: boottime_ns(),
                        boot_id: current_boot_id(),
                    };
                    write_owner_atomic_in_dir(&dir_fd, &owner_name, &owner)
                        .map_err(LockError::Io)?;
                    return Ok(TimedLock {
                        _file: file,
                        dir_fd,
                        owner_name,
                    });
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    let now = Instant::now();
                    if !killed_once {
                        let owner = read_owner(lock_path);
                        let owner_aged = owner.as_ref().is_some_and(|o| {
                            let boot = current_boot_id();
                            let same_boot = boot.is_empty() || o.boot_id == boot;
                            let age = boottime_ns().saturating_sub(o.since_boottime_ns);
                            same_boot && o.since_boottime_ns > 0 && age >= age_limit_ns
                        });
                        match policy {
                            HolderKillPolicy::Never => {}
                            HolderKillPolicy::AfterOwnerAge => {
                                if owner_aged
                                    && let Some(ref o) = owner
                                    && kill_lock_holder(&file, Some(o), false, deadline)?
                                {
                                    killed_once = true;
                                    continue;
                                }
                            }
                            HolderKillPolicy::AfterWaitOrAge(wait) => {
                                let eff_wait = crate::seams::lock_deadline(wait);
                                if now.duration_since(start) >= eff_wait {
                                    if kill_lock_holder(&file, None, false, deadline)? {
                                        killed_once = true;
                                        continue;
                                    }
                                } else if owner_aged
                                    && let Some(ref o) = owner
                                    && kill_lock_holder(&file, Some(o), false, deadline)?
                                {
                                    killed_once = true;
                                    continue;
                                }
                            }
                            HolderKillPolicy::IfStoppedOrAge(wait) => {
                                let eff_wait = crate::seams::lock_deadline(wait);
                                if now.duration_since(start) >= eff_wait
                                    && kill_lock_holder(&file, None, true, deadline)?
                                {
                                    killed_once = true;
                                    continue;
                                } else if owner_aged
                                    && let Some(ref o) = owner
                                    && kill_lock_holder(&file, Some(o), false, deadline)?
                                {
                                    killed_once = true;
                                    continue;
                                }
                            }
                        }
                    }
                    if now >= deadline {
                        let detail = read_owner(lock_path).map_or_else(
                            || format!("lock {} is busy", lock_path.display()),
                            |o| {
                                format!(
                                    "lock {} is held by pid {} ({})",
                                    lock_path.display(),
                                    o.pid,
                                    o.verb
                                )
                            },
                        );
                        return Err(LockError::Busy(detail));
                    }
                    let nap = deadline
                        .saturating_duration_since(now)
                        .min(Duration::from_millis(20));
                    std::thread::sleep(nap);
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(LockError::Io(e)),
            }
        }
    }
}

// --- Run state & scope helpers --------------------------------------------------------------

/// True if `<common>/agent-flow/runs/<run>/ledger.jsonl` exists on disk.
pub fn ledger_exists(common: &Path, run: &str) -> bool {
    let p = common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("ledger.jsonl");
    fs::symlink_metadata(p).is_ok()
}

/// Compute `desired` for a committed run (`"live"`, `"done"`, `"aborted"`, or `"corrupt"`).
/// Fails closed on ledger read errors after any valid prefix (#83 #13).
pub fn run_desired(common: &Path, run: &str) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    if fs::symlink_metadata(run_dir.join("aborted.json")).is_ok() {
        return "aborted";
    }
    let intent = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
    let Ok(bytes) = fs::read(run_dir.join("ledger.jsonl")) else {
        return if intent { "aborted" } else { "corrupt" };
    };
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return if intent { "aborted" } else { "corrupt" };
    }
    let mut done = false;
    let mut aborted = false;
    for rec in &read.ledger.records {
        match rec.payload {
            Payload::RunDone(_) => done = true,
            Payload::RunAborted(_) => aborted = true,
            _ => {}
        }
    }
    if done {
        "done"
    } else if aborted || intent {
        "aborted"
    } else {
        "live"
    }
}

/// Extract `(origin, request_id)` from `run.created` in `<run>/ledger.jsonl`.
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
/// Returns `Err` on open/validation failure so callers can fail closed (#83 #1, #83 #4).
pub fn open_root_for_scope_checked(
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
) -> Result<Option<af_sandbox::cgroup::Root>, String> {
    if let Some(st) = state {
        match af_sandbox::cgroup::Root::from_template(st) {
            Ok(Some(root)) => match scope_root_hint {
                None => return Ok(Some(root)),
                Some(hint) if root.path() == Path::new(hint) => return Ok(Some(root)),
                Some(_) => {}
            },
            Ok(None) => {
                if scope_root_hint.is_none() {
                    return Ok(None);
                }
            }
            Err(e) => {
                if scope_root_hint.is_none() {
                    return Err(format!("template scope.json error: {e}"));
                }
            }
        }
    }
    let Some(hint) = scope_root_hint else {
        return Ok(None);
    };
    if !Path::new(hint).is_dir() {
        return Err(format!("scope_root {hint:?} is not a directory"));
    }
    // Validate `hint` through K1's `Root::from_template` using a private ephemeral dir
    // so cross-state-root callers still use K1's exact mount & path verification.
    let pid = std::process::id();
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("afdesk-scope-open-{pid}-{n}"));
    fs::create_dir(&tmp).map_err(|e| format!("scope validation dir: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700));
    }
    let cfg = json!({"schema": 1, "root": hint, "grade": "A"});
    let res = match fs::write(tmp.join("scope.json"), cfg.to_string()) {
        Ok(()) => af_sandbox::cgroup::Root::from_template(&tmp)
            .map_err(|e| format!("scope_root {hint:?} validation failed: {e}")),
        Err(e) => Err(format!("scope validation write: {e}")),
    };
    let _ = fs::remove_file(tmp.join("scope.json"));
    let _ = fs::remove_dir(&tmp);
    res
}

/// Read current process's unified cgroup v2 path from `/proc/self/cgroup`.
#[cfg(target_os = "linux")]
fn self_cgroup_v2_path() -> io::Result<String> {
    let text = fs::read_to_string("/proc/self/cgroup")?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("0::") {
            return Ok(rest.trim().to_owned());
        }
    }
    Err(io::Error::other("no v2 entry in /proc/self/cgroup"))
}

/// True when the current process is inside a `worker-*` or `task-*` leaf under a `run-*` or
/// `role-*` scope (CONTRACTS.md §5.3(1): worker/task leaves are never `human`).
/// Fails closed (`true`) if `/proc/self/cgroup` cannot be read on Linux.
#[cfg(target_os = "linux")]
pub fn self_in_worker_or_task_leaf() -> bool {
    let Ok(cg) = self_cgroup_v2_path() else {
        return true;
    };
    let segs: Vec<&str> = cg.split('/').filter(|s| !s.is_empty()).collect();
    for pair in segs.windows(2) {
        let (parent, child) = (pair[0], pair[1]);
        if (parent.starts_with("run-") || parent.starts_with("role-"))
            && (child.starts_with("worker-") || child.starts_with("task-"))
        {
            return true;
        }
    }
    false
}

#[cfg(not(target_os = "linux"))]
pub fn self_in_worker_or_task_leaf() -> bool {
    false
}

/// True when the current process is inside a `run-*`, `role-*`, or `start-*` cgroup
/// (CONTRACTS.md §5.3(1)). Checks `/proc/self/cgroup` segments AND every candidate root
/// (request `scope_root_hint`, template `<state>/scope.json`, all run `scope.json`s, and
/// `control.jsonl` `scope_root`s). Fails closed (`true`) on any lookup/parse error (#83 #4).
#[cfg(target_os = "linux")]
pub fn self_in_scope(
    common: Option<&Path>,
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
) -> bool {
    let Ok(cg) = self_cgroup_v2_path() else {
        return true;
    };
    let segs: Vec<&str> = cg.split('/').filter(|s| !s.is_empty()).collect();
    for seg in &segs {
        if let Some(id) = seg.strip_prefix("run-")
            && valid_uuid(id)
        {
            return true;
        }
        if let Some(id) = seg.strip_prefix("start-")
            && (valid_uuid(id)
                || (id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')))
        {
            return true;
        }
    }
    for pair in segs.windows(2) {
        if pair[0].starts_with("role-")
            && (pair[1].starts_with("worker-")
                || pair[1].starts_with("task-")
                || pair[1].starts_with("verify-")
                || pair[1].starts_with("provision-")
                || pair[1].starts_with("review-")
                || pair[1].starts_with("control-"))
        {
            return true;
        }
    }

    let mut candidate_roots: BTreeSet<String> = BTreeSet::new();
    if let Some(hint) = scope_root_hint {
        candidate_roots.insert(hint.to_owned());
    }
    if let Some(st) = state {
        match af_sandbox::cgroup::read_scope_json(st) {
            Ok(Some(cfg)) => {
                candidate_roots.insert(cfg.root.to_string_lossy().into_owned());
            }
            Ok(None) => {}
            Err(_) => return true, // fail closed on corrupt template scope.json
        }
    }
    if let Some(c) = common {
        let runs_dir = c.join("agent-flow").join("runs");
        if let Ok(entries) = fs::read_dir(&runs_dir) {
            for entry in entries.flatten() {
                let run_dir = entry.path();
                if fs::symlink_metadata(run_dir.join("scope.json")).is_ok() {
                    match af_sandbox::cgroup::read_scope_json(&run_dir) {
                        Ok(Some(cfg)) => {
                            candidate_roots.insert(cfg.root.to_string_lossy().into_owned());
                        }
                        Ok(None) => {}
                        Err(_) => return true, // fail closed on corrupt run scope.json
                    }
                }
            }
        }
        if let Ok(Some(ctl)) = read(c) {
            for req in ctl.requests_by_id.values() {
                if let Some(ref sr) = req.scope_root {
                    candidate_roots.insert(sr.clone());
                }
            }
        }
    }

    for hint in candidate_roots {
        let Ok(Some(root)) = open_root_for_scope_checked(state, Some(&hint)) else {
            return true; // fail closed if a configured root cannot be opened/verified
        };
        match af_sandbox::cgroup::self_scope_rel(&root) {
            Ok(Some(rel)) => {
                if rel.starts_with("run-") || rel.starts_with("role-") || rel.starts_with("start-")
                {
                    return true;
                }
            }
            Ok(None) => {}
            Err(_) => return true,
        }
    }
    false
}

#[cfg(not(target_os = "linux"))]
pub fn self_in_scope(
    _common: Option<&Path>,
    _state: Option<&Path>,
    _scope_root_hint: Option<&str>,
) -> bool {
    false
}

/// Check if any member PID of `leaf` looks like a live `af start` starter process.
pub fn start_scope_has_live_starter(common: &Path, leaf: &af_sandbox::cgroup::Leaf) -> bool {
    let Ok(members) = leaf.members() else {
        return true; // fail closed: cannot confirm absence of live starter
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

/// Prove that a request's start scope is empty (or absent), killing members first if present.
/// Returns `Ok(())` ONLY when proven absent or `populated == 0`; returns `Err` on any error
/// or remaining live process (fail-closed per CONTRACTS.md §3.5(1)-(3), §4.6, #83 #1, #85 #1).
fn prove_start_scope_empty(
    state: Option<&Path>,
    req: &StartRequested,
    deadline: Instant,
) -> Result<(), String> {
    let Some(ref sr) = req.scope_root else {
        return Ok(());
    };
    let root = open_root_for_scope_checked(state, Some(sr))?
        .ok_or_else(|| format!("start scope root {sr:?} unavailable"))?;
    let legacy = use_legacy_start_scope_prefix();
    let leaf = root
        .open_start_scope_with_prefix(&req.request_id, legacy)
        .map_err(|e| format!("open start scope: {e}"))?;
    let Some(leaf) = leaf else {
        return Ok(());
    };
    let kill_deadline = deadline.min(Instant::now() + Duration::from_secs(5));
    let emptied = leaf
        .kill(kill_deadline)
        .map_err(|e| format!("start scope kill: {e}"))?;
    if !emptied {
        return Err("start scope kill did not converge before deadline".to_owned());
    }
    match leaf.populated() {
        Ok(false) => {
            let _ = leaf.remove();
            Ok(())
        }
        Ok(true) => Err("start scope still populated after kill".to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("start scope populated check failed: {e}")),
    }
}

/// Clean up one tombstoned request's start scope and start journal within `deadline`.
/// Returns a list of remaining `pending` item names (`start_scope`, `start_journal`).
///
/// INVARIANT (CONTRACTS.md §3.5(1)-(3), S5, #83 #1, #85 #1):
/// `rollback_request()` is NEVER called unless `start_scope` is proven absent or `populated == 0`.
pub fn cleanup_tombstoned_request(
    leader: &Path,
    common: &Path,
    req: &StartRequested,
    deadline: Instant,
    lock_policy: HolderKillPolicy,
) -> Vec<String> {
    let mut pending = Vec::new();
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();

    // 1. Fail-closed start scope kill + populated == 0 proof BEFORE any worktree/journal rollback!
    if prove_start_scope_empty(state.as_deref(), req, deadline).is_err() {
        pending.push("start_scope".to_owned());
        if crate::journal::exists(common, &req.run) && !ledger_exists(common, &req.run) {
            pending.push("start_journal".to_owned());
        }
        return pending;
    }

    // 2. Acquire worktree-create.lock (respecting caller's deadline & kill policy) and roll back journal.
    if crate::journal::exists(common, &req.run) && !ledger_exists(common, &req.run) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            pending.push("start_journal".to_owned());
            return pending;
        }
        match TimedLock::acquire_until(
            &crate::journal::lock_path(common),
            "cleanup-request",
            deadline,
            lock_policy,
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
                        match crate::journal::rollback_request(
                            &ctl, leader, common, &req.run, deadline,
                        ) {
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
    if let Some(ref sr) = req.scope_root
        && let Ok(Some(root)) = open_root_for_scope_checked(state.as_deref(), Some(sr))
        && let Ok(Some(leaf)) =
            root.open_start_scope_with_prefix(&req.request_id, use_legacy_start_scope_prefix())
        && leaf.populated().ok() == Some(false)
    {
        let _ = leaf.remove();
    }

    pending
}

// --- Detached request-cleanup guard handoff (§6.6, #83 #5, #85 #7) --------------------------

fn request_guard_path(common: &Path, req_id: &str) -> PathBuf {
    common
        .join("agent-flow")
        .join("starts")
        .join(format!("{req_id}.guard.json"))
}

/// True if the current process is the recorded detached request-cleanup guard for `req_id`.
pub fn is_self_request_guard(common: &Path, req_id: &str) -> bool {
    let Ok(bytes) = fs::read(request_guard_path(common, req_id)) else {
        return false;
    };
    let Ok(owner) = serde_json::from_slice::<LockOwner>(&bytes) else {
        return false;
    };
    owner.pid == std::process::id()
}

/// Remove the guard record for `req_id` once cleanup has converged.
pub fn clear_request_guard(common: &Path, req_id: &str) {
    let _ = fs::remove_file(request_guard_path(common, req_id));
}

/// Whether a valid (alive, non-stopped, age < 150s) request cleanup guard is already running.
pub fn request_guard_is_valid(common: &Path, req_id: &str) -> bool {
    let Ok(bytes) = fs::read(request_guard_path(common, req_id)) else {
        return false;
    };
    let Ok(owner) = serde_json::from_slice::<LockOwner>(&bytes) else {
        return false;
    };
    if !owner_is_alive(&owner) {
        return false;
    }
    if !crate::seams::disabled("guard_validity") {
        if pid_is_stopped(owner.pid) {
            return false;
        }
        let age = boottime_ns().saturating_sub(owner.since_boottime_ns);
        if owner.since_boottime_ns > 0 && age >= GUARD_MAX_AGE_NS {
            return false;
        }
    }
    true
}

/// Detach a single background cleanup guard (`af abort --request <req_id> --budget 120`)
/// when a 2s sweep or budgeted abort leaves a tombstoned request unconverged (CONTRACTS.md §6.6).
pub fn detach_request_guard(leader: &Path, common: &Path, req_id: &str) -> bool {
    if crate::seams::disabled("guard") || crate::seams::disabled("sweep_handover") {
        return false;
    }
    if is_self_request_guard(common, req_id) || request_guard_is_valid(common, req_id) {
        return request_guard_is_valid(common, req_id);
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let starts_dir = common.join("agent-flow").join("starts");
    let _ = fs::create_dir_all(&starts_dir);
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["abort", "--request", req_id, "--budget", "120"])
        .current_dir(leader);
    let Ok(child) = af_sandbox::spawn_detached(&mut cmd) else {
        return false;
    };
    let pid = child.id();
    let owner = LockOwner {
        pid,
        start_time: af_sandbox::supervise::start_time_of(pid).unwrap_or(0),
        verb: "request-guard".to_owned(),
        since_boottime_ns: boottime_ns(),
        boot_id: current_boot_id(),
    };
    if let Ok(dir_fd) = rustix::fs::open(
        &starts_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        let _ = write_owner_atomic_in_dir(&dir_fd, &format!("{req_id}.guard.json"), &owner);
    }
    true
}

// --- Out-of-scope tombstoned-request sweep (§6.6) -------------------------------------------

/// Best-effort out-of-scope tombstoned-request sweep for the current git repo (2s cap).
pub fn sweep_current_repo() {
    sweep_current_repo_capped(Duration::from_secs(2));
}

/// Best-effort out-of-scope tombstoned-request sweep capped at `max_budget`.
pub fn sweep_current_repo_capped(max_budget: Duration) {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let Ok(common) = af_git::common_dir(&cwd) else {
        return;
    };
    let Some(leader) = af_install::target::leader_of(&common) else {
        return;
    };
    sweep_tombstoned_requests(&leader, &common, max_budget, None);
}

/// Out-of-scope tombstoned-request sweep called by lock-acquiring verbs (CONTRACTS.md §6.6).
///
/// - Holds a short `control.lock` snapshot (`HolderKillPolicy::Never`, #83 #5).
/// - NEVER kills lock holders (`HolderKillPolicy::Never`, #83 #3, #85 #2).
/// - Removes empty post-genesis `start-*` scopes (§4.6, #83 #5).
/// - Hands off any unconverged tombstoned request to a detached guard (§6.6, #83 #5).
pub fn sweep_tombstoned_requests(
    leader: &Path,
    common: &Path,
    max_budget: Duration,
    exclude_request: Option<&str>,
) {
    if crate::seams::disabled("sweep") || crate::seams::disabled("sweep_requests") {
        return;
    }
    if max_budget.is_zero() {
        return;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep")
        && self_in_scope(Some(common), state.as_deref(), None)
    {
        return;
    }
    let sweep_deadline = Instant::now() + max_budget.min(Duration::from_secs(2));
    // Short `control.lock` snapshot (#83 #5); skip if control.jsonl doesn't exist yet.
    if fs::symlink_metadata(runtime_dir_path(common).join(CONTROL_LEDGER)).is_err() {
        return;
    }
    let snap_deadline = sweep_deadline.min(Instant::now() + Duration::from_millis(500));
    let Ok(ctl_lock) = TimedLock::acquire_until(
        &control_lock_path(common),
        "sweep",
        snap_deadline,
        HolderKillPolicy::Never,
    ) else {
        return;
    };
    let Ok(Some(ctl_state)) = read(common) else {
        drop(ctl_lock);
        return;
    };
    drop(ctl_lock);

    let legacy = use_legacy_start_scope_prefix();
    for req_id in &ctl_state.request_order {
        if Instant::now() >= sweep_deadline {
            break;
        }
        if exclude_request == Some(req_id.as_str()) {
            continue;
        }
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if ledger_exists(common, &req.run) {
            // Post-genesis empty start scope cleanup (§4.6, #83 #5): remove only if empty.
            if let Some(ref sr) = req.scope_root
                && let Ok(Some(root)) = open_root_for_scope_checked(state.as_deref(), Some(sr))
                && let Ok(Some(leaf)) = root.open_start_scope_with_prefix(req_id, legacy)
                && leaf.populated().ok() == Some(false)
            {
                let _ = leaf.remove();
            }
            continue;
        }
        if !ctl_state.cancelled_by_id.contains_key(req_id) {
            continue;
        }
        let has_journal = crate::journal::exists(common, &req.run);
        let has_scope_or_err = if let Some(ref sr) = req.scope_root {
            match open_root_for_scope_checked(state.as_deref(), Some(sr)) {
                Ok(Some(r)) => match r.open_start_scope_with_prefix(req_id, legacy) {
                    Ok(Some(_)) | Err(_) => true,
                    Ok(None) => false,
                },
                Ok(None) => false,
                Err(_) => true,
            }
        } else {
            false
        };
        if !has_journal && !has_scope_or_err {
            continue;
        }
        let pending = cleanup_tombstoned_request(
            leader,
            common,
            req,
            sweep_deadline,
            HolderKillPolicy::Never,
        );
        if pending.is_empty() {
            clear_request_guard(common, req_id);
        } else {
            let _ = detach_request_guard(leader, common, req_id);
        }
    }
}

/// Pending cleanup entries for tombstoned requests (read-only, fail-closed on scope errors).
pub fn pending_for_request(common: &Path, req: &StartRequested, cancelled: bool) -> Vec<String> {
    let mut pending = Vec::new();
    if !cancelled || ledger_exists(common, &req.run) {
        return pending;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if let Some(ref sr) = req.scope_root {
        match open_root_for_scope_checked(state.as_deref(), Some(sr)) {
            Ok(Some(root)) => match root
                .open_start_scope_with_prefix(&req.request_id, use_legacy_start_scope_prefix())
            {
                Ok(Some(leaf)) => {
                    if !matches!(leaf.populated(), Ok(false)) {
                        pending.push("start_scope".to_owned());
                    }
                }
                Ok(None) => {}
                Err(_) => pending.push("start_scope".to_owned()),
            },
            Ok(None) => {}
            Err(_) => pending.push("start_scope".to_owned()),
        }
    }
    if crate::journal::exists(common, &req.run) {
        pending.push("start_journal".to_owned());
    }
    pending
}

/// Read-only list of pending request cleanups for `af doctor`.
/// Propagates `ControlError` so `af doctor` reports a corrupt control ledger (#83 #13).
pub fn pending_request_cleanups(common: &Path) -> Result<Vec<Value>, ControlError> {
    let Some(ctl_state) = read(common)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = pending_for_request(common, req, cancelled);
        if !pending.is_empty() {
            let mut recovery = Vec::new();
            if request_guard_is_valid(common, req_id) {
                recovery.push("guard");
            }
            out.push(json!({
                "request_id": req.request_id,
                "run": req.run,
                "pending": pending,
                "recovery": recovery,
            }));
        }
    }
    Ok(out)
}

/// Minimal read-only `af status --board` stub required by K7's acceptance suite
/// (`test_control_ledger_chain`, `test_cancel_kills_stopped_starter_and_descendants`,
/// `test_second_start_same_origin_while_run_live`, `test_old_ledger_still_reads`).
/// Full board/card/PR/scope projection belongs to K20 (`board.rs`).
pub fn status_board_cmd(opts: &crate::lifecycle::StatusOpts) -> Result<(String, u8), (String, u8)> {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd)
        .map_err(|_| ("status --board: not inside a git repository".to_owned(), 2))?;
    let ctl_state = match read(&common) {
        Ok(s) => s.unwrap_or_default(),
        Err(e) => return Err((format!("status --board: {e}"), 1)),
    };

    let mut runs = Vec::new();
    let runs_dir = common.join("agent-flow").join("runs");
    if let Ok(entries) = fs::read_dir(&runs_dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        for run in names {
            if let Some(ref only) = opts.select.run
                && only != &run
            {
                continue;
            }
            if !ledger_exists(&common, &run) {
                continue;
            }
            let desired = run_desired(&common, &run);
            let (origin, request_id) = run_created_meta(&common, &run);
            runs.push(json!({
                "run": run,
                "desired": desired,
                "origin": origin,
                "request_id": request_id,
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
        let mut recovery = Vec::new();
        if !pending.is_empty() && request_guard_is_valid(&common, req_id) {
            recovery.push("guard");
        }
        requests.push(json!({
            "request_id": req.request_id,
            "origin": req.origin,
            "run": req.run,
            "state": if cancelled { "cancelled" } else { "queued" },
            "cleanup": {"pending": pending, "recovery": recovery},
        }));
    }

    // Minimal per-origin deduplication for K7's single-card invariant.
    let mut cards_by_origin: BTreeMap<String, Value> = BTreeMap::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if req.origin.is_empty() {
            continue;
        }
        let has_genesis = ledger_exists(&common, &req.run);
        cards_by_origin.insert(
            req.origin.clone(),
            json!({
                "origin": req.origin,
                "request_id": req.request_id,
                "run": if has_genesis { Some(&req.run) } else { None },
            }),
        );
    }
    let cards: Vec<Value> = cards_by_origin.into_values().collect();

    let body = json!({
        "schema": "af-board/1",
        "runs": runs,
        "requests": requests,
        "cards": cards,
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
        assert!(!valid_origin(""));
        assert!(!valid_origin("CARD:demo"));
        assert!(!valid_origin("card:"));
        assert!(!valid_origin("card:bad space"));
        assert!(!valid_origin("nocolon"));
        assert!(!valid_origin(&format!("card:{}", "a".repeat(65))));

        assert!(valid_uuid("0196f3a0-1111-7222-8333-444444444444"));
        assert!(!valid_uuid("0196f3a0-111"));
        assert!(!valid_uuid("not-a-uuid"));
        assert!(!valid_uuid("../escape"));
    }

    #[test]
    fn deadline_from_secs_handles_u64_max_without_panic() {
        let d = deadline_from_secs(u64::MAX);
        assert!(d > Instant::now());
    }

    #[test]
    fn control_ledger_append_and_strict_validation() {
        let dir = std::env::temp_dir().join(format!("af-ctl-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let common = dir.join(".git");
        fs::create_dir_all(&common).unwrap();

        let lock = TimedLock::acquire(
            &control_lock_path(&common),
            "test",
            Duration::from_secs(5),
            HolderKillPolicy::Never,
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

        // Duplicate request_id must be rejected.
        assert!(matches!(
            append_under_lock(
                &common,
                &lock,
                "start.requested",
                json!({
                    "request_id": "0196f3a0-1111-7222-8333-444444444444",
                    "origin": "card:u1",
                    "run": "0196f3a0-3333-7333-8444-555555555555",
                    "by": "human"
                }),
            ),
            Err(ControlError::Corrupt(_))
        ));

        // Duplicate control.created must be rejected.
        assert!(matches!(
            append_under_lock(
                &common,
                &lock,
                "control.created",
                json!({"schema": 1, "scope": "repo"}),
            ),
            Err(ControlError::Corrupt(_))
        ));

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
        sync_control_ledger(&common, &lock).unwrap();
        drop(lock);
        assert!(!owner_path_for(&control_lock_path(&common)).exists());

        // Missing trailing newline must be rejected.
        let p = control_path(&common);
        let raw = fs::read_to_string(&p).unwrap();
        fs::write(&p, raw.trim_end_matches('\n')).unwrap();
        assert!(matches!(read(&common), Err(ControlError::Corrupt(_))));

        // Tamper one byte in line 2 -> read() must report Corrupt.
        let tampered = raw.replace("card:u1", "card:u2");
        fs::write(&p, tampered).unwrap();
        assert!(matches!(read(&common), Err(ControlError::Corrupt(_))));

        let _ = fs::remove_dir_all(&dir);
    }
}
