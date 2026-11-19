//! Repository control ledger (`<common>/agent-flow/control.jsonl`), inode-pinned
//! timed locks with FIFO-safe owner records & `/proc/locks` holder termination
//! (CONTRACTS.md §2.2, §3.4, §3.5, §4.6, §6.5, §6.6), single-instance detached
//! request guard, and minimal K7 board query stub.

use std::collections::BTreeMap;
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
pub const REQUESTS_GUARD_LOCK: &str = "requests.guard.lock";
pub const REQUESTS_GUARD_PID: &str = "requests.guard.pid";
pub const DEFAULT_LOCK_SECS: u64 = 60;
const MAX_BUDGET_SECS: u64 = 86_400;
#[cfg(target_os = "linux")]
const GUARD_MAX_AGE_NS: u64 = 150 * 1_000_000_000;
const GUARD_LOOP_MAX_SECS: u64 = 120;
const MAX_OWNER_BYTES: u64 = 64 * 1024;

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

/// Validate and canonicalize an RFC 9562 36-char UUID to lowercase (#114 #9).
pub fn canonicalize_uuid(s: &str) -> Option<String> {
    valid_uuid(s).then(|| s.to_ascii_lowercase())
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
        let key = canonicalize_uuid(request_id)?;
        self.requests_by_id.get(&key)
    }

    pub fn cancellation(&self, request_id: &str) -> Option<&StartCancelled> {
        let key = canonicalize_uuid(request_id)?;
        self.cancelled_by_id.get(&key)
    }

    /// Most recent `start.requested` matching `origin`.
    pub fn latest_request_for_origin(&self, origin: &str) -> Option<&StartRequested> {
        self.request_order
            .iter()
            .rev()
            .filter_map(|id| self.requests_by_id.get(id))
            .find(|r| r.origin == origin)
    }

    /// Find the `start.requested` entry whose allocated `run` equals `run`.
    pub fn request_for_run(&self, run: &str) -> Option<&StartRequested> {
        self.request_order
            .iter()
            .rev()
            .filter_map(|id| self.requests_by_id.get(id))
            .find(|r| r.run == run)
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
                let mut p: StartRequested = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                let Some(canon_req) = canonicalize_uuid(&p.request_id) else {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid request_id {:?}",
                        p.request_id
                    )));
                };
                p.request_id = canon_req;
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
                let mut p: StartCancelled = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                let Some(canon_req) = canonicalize_uuid(&p.request_id) else {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid cancelled request_id {:?}",
                        p.request_id
                    )));
                };
                p.request_id = canon_req;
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

/// Look up a `request_id` for a pre-genesis `run` in `control.jsonl` (so `af abort --run`
/// cannot bypass §3.5 start-scope cleanup, #114 #1).
pub fn find_request_id_for_run(common: &Path, run: &str) -> Result<Option<String>, ControlError> {
    let Some(ctl) = read(common)? else {
        return Ok(None);
    };
    Ok(ctl.request_for_run(run).map(|r| r.request_id.clone()))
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

    let parsed = parse_control_bytes(&out)?;
    write_control_atomic(&dir_fd, &out).map_err(ControlError::Io)?;
    Ok(parsed)
}

// --- Inode-pinned timed lock with FIFO-safe owner records & /proc/locks holder kill (§6.5) --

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

#[cfg(test)]
fn owner_path_for(lock_path: &Path) -> PathBuf {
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

/// FIFO-safe, non-blocking, symlink-refusing read of a JSON `LockOwner` inside `dir_fd` (#114 #7).
fn read_owner_in_dir(dir_fd: &OwnedFd, owner_name: &str) -> Option<LockOwner> {
    let fd = openat(
        dir_fd,
        owner_name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let st = fstat(&fd).ok()?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take(MAX_OWNER_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn read_owner(lock_path: &Path) -> Option<LockOwner> {
    let parent = lock_path.parent()?;
    let name = lock_path.file_name()?.to_str()?;
    let dir_fd = rustix::fs::open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    read_owner_in_dir(&dir_fd, &format!("{name}.owner"))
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
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 || cols[1] != "FLOCK" {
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
/// - If `expected_owner` is `Some(o)` AND `require_owner_match` is `true` (age-based kill),
///   verifies `/proc/locks` holder PID + `start_time` + `boot_id` match `.owner` before killing.
/// - If `min_owner_age_ns` is `Some(min_ns)` and a valid `.owner` matches the current holder
///   with age `< min_ns`, skips killing a brand-new holder (#114 #7).
/// - Re-checks `Instant::now() < deadline` before sending `SIGKILL` (#114 #7).
#[cfg(target_os = "linux")]
fn kill_lock_holder(
    lock_file: &File,
    owner: Option<&LockOwner>,
    require_owner_match: bool,
    min_owner_age_ns: Option<u64>,
    require_stopped: bool,
    deadline: Instant,
) -> Result<bool, LockError> {
    if crate::seams::disabled("lock_evidence") {
        return Ok(false);
    }
    if Instant::now() >= deadline {
        return Ok(false);
    }
    let Ok(st) = fstat(lock_file) else {
        return Ok(false);
    };
    let major = rustix::fs::major(st.st_dev);
    let minor = rustix::fs::minor(st.st_dev);
    let ino = st.st_ino;
    let Some(pid_raw) = flock_holder_pid(major, minor, ino) else {
        return Ok(false);
    };
    let boot = current_boot_id();
    let owner_matches = owner.is_some_and(|o| {
        !boot.is_empty()
            && o.boot_id == boot
            && o.pid == pid_raw
            && af_sandbox::supervise::start_time_of(pid_raw) == Some(o.start_time)
    });
    if require_owner_match && !owner_matches {
        return Ok(false);
    }
    if let (Some(min_ns), Some(o)) = (min_owner_age_ns, owner)
        && owner_matches
        && o.since_boottime_ns > 0
        && boottime_ns().saturating_sub(o.since_boottime_ns) < min_ns
    {
        // A newer holder acquired the lock more recently than our wait threshold.
        return Ok(false);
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
    if let Err((msg, _)) = crate::seams::fault("holder.pidfd_opened") {
        return Err(LockError::Io(io::Error::other(msg)));
    }
    // Re-check deadline & `/proc/locks` before sending SIGKILL (#114 #7).
    if Instant::now() >= deadline || flock_holder_pid(major, minor, ino) != Some(pid_raw) {
        return Ok(false);
    }
    if rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::KILL).is_err() {
        return Ok(false);
    }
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
    _owner: Option<&LockOwner>,
    _require_owner_match: bool,
    _min_owner_age_ns: Option<u64>,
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

/// Check if another process (`pid`) is inside a `run-*`, `role-*`, or `start-*` cgroup.
#[cfg(target_os = "linux")]
fn pid_is_in_scope(pid: u32) -> bool {
    let Ok(text) = fs::read_to_string(format!("/proc/{pid}/cgroup")) else {
        return true;
    };
    for line in text.lines() {
        if let Some(cg) = line.strip_prefix("0::") {
            return cgroup_path_has_scope_segment(cg.trim());
        }
    }
    true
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
                    if !killed_once && !matches!(policy, HolderKillPolicy::Never) {
                        let owner = read_owner_in_dir(&dir_fd, &owner_name);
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
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        true,
                                        Some(age_limit_ns),
                                        false,
                                        deadline,
                                    )?
                                {
                                    killed_once = true;
                                    continue;
                                }
                            }
                            HolderKillPolicy::AfterWaitOrAge(wait) => {
                                let eff_wait = crate::seams::lock_deadline(wait);
                                let eff_wait_ns =
                                    u64::try_from(eff_wait.as_nanos()).unwrap_or(u64::MAX);
                                if now.duration_since(start) >= eff_wait {
                                    if kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        false,
                                        Some(eff_wait_ns),
                                        false,
                                        deadline,
                                    )? {
                                        killed_once = true;
                                        continue;
                                    }
                                } else if owner_aged
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        true,
                                        Some(age_limit_ns),
                                        false,
                                        deadline,
                                    )?
                                {
                                    killed_once = true;
                                    continue;
                                }
                            }
                            HolderKillPolicy::IfStoppedOrAge(wait) => {
                                let eff_wait = crate::seams::lock_deadline(wait);
                                let killed_stopped = now.duration_since(start) >= eff_wait
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        false,
                                        None,
                                        true,
                                        deadline,
                                    )?;
                                let killed_aged = !killed_stopped
                                    && owner_aged
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        true,
                                        Some(age_limit_ns),
                                        false,
                                        deadline,
                                    )?;
                                if killed_stopped || killed_aged {
                                    killed_once = true;
                                    continue;
                                }
                            }
                        }
                    }
                    if now >= deadline {
                        let detail = read_owner_in_dir(&dir_fd, &owner_name).map_or_else(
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

// --- FIFO-safe run ledger helpers (#114 #10, #113 #4) ---------------------------------------

/// Read `<common>/agent-flow/runs/<run>/ledger.jsonl` safely (`O_NOFOLLOW | O_NONBLOCK` + regular file).
/// Returns `Ok(None)` if run dir or ledger is absent; `Err` on symlink, FIFO, non-regular, or I/O error.
pub fn read_run_ledger_checked(common: &Path, run: &str) -> Result<Option<Vec<u8>>, String> {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let dir_fd = match rustix::fs::open(
        &run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(errno) => return Err(format!("open run dir {run}: {}", io::Error::from(errno))),
    };
    let fd = match openat(
        &dir_fd,
        "ledger.jsonl",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => return Err(format!("run {run} ledger.jsonl is a symlink")),
        Err(errno) => return Err(format!("open ledger {run}: {}", io::Error::from(errno))),
    };
    let st = fstat(&fd).map_err(|e| format!("fstat ledger {run}: {}", io::Error::from(e)))?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(format!("run {run} ledger.jsonl is not a regular file"));
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("read ledger {run}: {e}"))?;
    Ok(Some(bytes))
}

/// Verified state of `<common>/agent-flow/runs/<run>/ledger.jsonl` (#114 #10).
pub enum LedgerState {
    Absent,
    Valid(Vec<u8>, af_core::Read),
    Corrupt(String),
}

pub fn run_ledger_state(common: &Path, run: &str) -> LedgerState {
    match read_run_ledger_checked(common, run) {
        Ok(None) => LedgerState::Absent,
        Ok(Some(bytes)) => {
            let read = af_core::read(&bytes, run);
            if let Some(ref err) = read.error {
                LedgerState::Corrupt(format!("run {run} ledger error: {err:?}"))
            } else {
                LedgerState::Valid(bytes, read)
            }
        }
        Err(why) => LedgerState::Corrupt(why),
    }
}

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
/// Uses FIFO-safe `read_run_ledger_checked` and fails closed on read/parse errors (#83 #13, #114 #10).
pub fn run_desired(common: &Path, run: &str) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    if fs::symlink_metadata(run_dir.join("aborted.json")).is_ok() {
        return "aborted";
    }
    let intent = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
    let Ok(Some(bytes)) = read_run_ledger_checked(common, run) else {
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

/// Extract `(origin, request_id)` from `run.created` in `<run>/ledger.jsonl` (FIFO-safe).
pub fn run_created_meta(common: &Path, run: &str) -> (Option<String>, Option<String>) {
    let Ok(Some(bytes)) = read_run_ledger_checked(common, run) else {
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

/// Fast origin liveness check under `control.lock` (#113 #4, #114 #10):
/// 1. Check `ctl_state` requests for `origin` (avoiding scanning unrelated run ledgers).
/// 2. Only if `ctl_state` has no matching request for `origin` (an `--origin`-only run started
///    without `--request-id`), scan `runs/` using FIFO-safe `read_run_ledger_checked`.
pub fn has_live_run_for_origin(
    common: &Path,
    ctl_state: &ControlState,
    origin: &str,
    exclude_run: Option<&str>,
) -> bool {
    let mut saw_ctl_origin = false;
    for req_id in ctl_state.request_order.iter().rev() {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if req.origin != origin {
            continue;
        }
        saw_ctl_origin = true;
        if exclude_run == Some(req.run.as_str()) {
            continue;
        }
        if ledger_exists(common, &req.run) {
            let d = run_desired(common, &req.run);
            if d != "aborted" && d != "done" {
                return true;
            }
            // Only the latest committed run for this origin matters under §3.4(4)(b).
            break;
        }
    }
    if saw_ctl_origin {
        return false;
    }
    // Fallback for legacy `--origin`-only runs (not recorded in `control.jsonl`).
    let runs_dir = common.join("agent-flow").join("runs");
    let Ok(entries) = fs::read_dir(runs_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let run = entry.file_name().to_string_lossy().into_owned();
        if exclude_run == Some(run.as_str()) || !ledger_exists(common, &run) {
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

// --- Scope helpers (non-poisoning §5.3(1), #113 #1/#5, #114 #5) -----------------------------

/// Open K1's validated `cgroup::Root` for `scope_root_hint` (falling back to `<state>/scope.json`).
/// Returns `Err` on open/validation failure so callers can fail closed (#83 #1).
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

#[cfg(target_os = "linux")]
fn cgroup_path_has_scope_segment(cg: &str) -> bool {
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
    false
}

/// Compare `/proc/self/cgroup` path directly against a cgroup root path (e.g. `/sys/fs/cgroup/...`)
/// without creating temporary files or failing closed on deleted historical roots (#113 #1/#5).
#[cfg(target_os = "linux")]
fn self_cg_under_root(self_cg: &str, root_path: &Path) -> bool {
    if !root_path.is_dir() {
        // A non-existent directory cannot contain the live calling process (#113 #1).
        return false;
    }
    let Ok(rel_to_mount) = root_path.strip_prefix("/sys/fs/cgroup") else {
        return false;
    };
    let root_rel = format!("/{}", rel_to_mount.to_string_lossy().trim_matches('/'));
    let self_norm = self_cg.trim_end_matches('/');
    let rest = if root_rel == "/" {
        self_norm.strip_prefix('/')
    } else {
        self_norm
            .strip_prefix(&root_rel)
            .and_then(|s| s.strip_prefix('/'))
    };
    let Some(rel) = rest else {
        return false;
    };
    rel.starts_with("run-") || rel.starts_with("role-") || rel.starts_with("start-")
}

/// True when the current process is inside a `worker-*` or `task-*` leaf under a `run-*` or
/// `role-*` scope (CONTRACTS.md §5.3(1): worker/task leaves are never `human`).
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
/// (CONTRACTS.md §5.3(1)).
///
/// Checks ONLY:
/// 1. `/proc/self/cgroup` directly (fails closed only if `/proc/self/cgroup` cannot be read/parsed).
/// 2. `target_run_dir/scope.json` if provided (fails closed on corrupt JSON; missing dir/root -> `false`).
/// 3. Template `<state>/scope.json` if provided (fails closed on corrupt JSON; missing file/root -> `false`).
/// 4. `scope_root_hint` if provided and currently exists on disk (deleted root -> `false`).
///
/// NEVER scans historical `control.jsonl` entries or unrelated run directories (#113 #1, #114 #5).
#[cfg(target_os = "linux")]
pub fn self_in_scope(
    target_run_dir: Option<&Path>,
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
) -> bool {
    let Ok(cg) = self_cgroup_v2_path() else {
        return true;
    };
    if cgroup_path_has_scope_segment(&cg) {
        return true;
    }
    if let Some(hint) = scope_root_hint
        && self_cg_under_root(&cg, Path::new(hint))
    {
        return true;
    }
    if let Some(rd) = target_run_dir {
        match af_sandbox::cgroup::read_scope_json(rd) {
            Ok(Some(cfg)) => {
                if self_cg_under_root(&cg, &cfg.root) {
                    return true;
                }
            }
            Ok(None) => {}
            Err(_) => return true, // fail closed on corrupt target run scope.json
        }
    }
    if let Some(st) = state {
        match af_sandbox::cgroup::read_scope_json(st) {
            Ok(Some(cfg)) => {
                if self_cg_under_root(&cg, &cfg.root) {
                    return true;
                }
            }
            Ok(None) => {}
            Err(_) => return true, // fail closed on corrupt template scope.json
        }
    }
    false
}

#[cfg(not(target_os = "linux"))]
pub fn self_in_scope(
    _target_run_dir: Option<&Path>,
    _state: Option<&Path>,
    _scope_root_hint: Option<&str>,
) -> bool {
    false
}

/// Check if any member PID of `leaf` looks like a live `af start` starter process.
pub fn start_scope_has_live_starter(common: &Path, leaf: &af_sandbox::cgroup::Leaf) -> bool {
    let Ok(members) = leaf.members() else {
        return true;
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

/// Check if any process OTHER than `self_pid` is currently a member of `start-<req_id>`.
/// Returns `Ok(false)` ONLY when proven no foreign members exist; `Err` on scope read failure (#114 #2).
pub fn start_scope_has_foreign_members(
    state: Option<&Path>,
    scope_root: Option<&str>,
    req_id: &str,
) -> Result<bool, String> {
    let Some(sr) = scope_root else {
        return Ok(false);
    };
    let root = open_root_for_scope_checked(state, Some(sr))?
        .ok_or_else(|| format!("start scope root {sr:?} unavailable"))?;
    let Some(leaf) = root
        .open_start_scope_with_prefix(req_id, use_legacy_start_scope_prefix())
        .map_err(|e| format!("open start scope: {e}"))?
    else {
        return Ok(false);
    };
    let members = leaf
        .members()
        .map_err(|e| format!("read start scope members: {e}"))?;
    let self_pid = std::process::id();
    Ok(members.into_iter().any(|pid| pid != self_pid))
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
    if !crate::seams::disabled("cgroup_kill") {
        let kill_deadline = deadline.min(Instant::now() + Duration::from_secs(5));
        let emptied = leaf
            .kill(kill_deadline)
            .map_err(|e| format!("start scope kill: {e}"))?;
        if !emptied {
            return Err("start scope kill did not converge before deadline".to_owned());
        }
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

    // Final best-effort rmdir of empty start scope (including pre-join empty dirs, #113 #11).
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

// --- Single-instance detached request guard (§6.6, #114 #3, #113 #6) ------------------------

/// Open inode-pinned `requests.guard.lock` inside `<common>/agent-flow`.
fn open_guard_lock_file(common: &Path) -> io::Result<(OwnedFd, File)> {
    let dir_fd = open_runtime_dir_fd(common, true)?;
    let anchor = format!("{REQUESTS_GUARD_LOCK}.anchor");
    ensure_pinned_lock_names(&dir_fd, REQUESTS_GUARD_LOCK, &anchor)?;
    let fd = openat(
        &dir_fd,
        REQUESTS_GUARD_LOCK,
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(lock_replaced(REQUESTS_GUARD_LOCK, "is not a regular file"));
    }
    Ok((dir_fd, File::from(fd)))
}

/// Check if the currently-holding guard on `requests.guard.lock` is valid per §6.6:
/// alive, NOT stopped (`T`/`t`), NOT in-scope, and `requests.guard.pid` age < 150s.
#[cfg(target_os = "linux")]
fn guard_holder_is_valid(dir_fd: &OwnedFd, lock_file: &File) -> bool {
    let Ok(st) = fstat(lock_file) else {
        return false;
    };
    let Some(pid) = flock_holder_pid(
        rustix::fs::major(st.st_dev),
        rustix::fs::minor(st.st_dev),
        st.st_ino,
    ) else {
        return false;
    };
    if crate::seams::disabled("guard_validity") {
        return true;
    }
    if pid_is_stopped(pid) || pid_is_in_scope(pid) {
        return false;
    }
    if let Some(meta) = read_owner_in_dir(dir_fd, REQUESTS_GUARD_PID) {
        let boot = current_boot_id();
        if !boot.is_empty() && meta.boot_id == boot && meta.pid == pid {
            let age = boottime_ns().saturating_sub(meta.since_boottime_ns);
            if meta.since_boottime_ns > 0 && age >= GUARD_MAX_AGE_NS {
                return false;
            }
        }
    }
    true
}

#[cfg(not(target_os = "linux"))]
fn guard_holder_is_valid(_dir_fd: &OwnedFd, _lock_file: &File) -> bool {
    true
}

/// True if a valid single-instance request guard currently holds `requests.guard.lock`.
pub fn request_guard_is_valid(common: &Path) -> bool {
    let Ok((dir_fd, lock_file)) = open_guard_lock_file(common) else {
        return false;
    };
    match lock_file.try_lock() {
        Ok(()) => false, // unlocked -> no guard running
        Err(std::fs::TryLockError::WouldBlock) => guard_holder_is_valid(&dir_fd, &lock_file),
        Err(_) => false,
    }
}

/// Ensure a valid single-instance detached request guard is running (CONTRACTS.md §6.6, #114 #3).
/// - Uses `requests.guard.lock` (`flock`) to guarantee single instance.
/// - Kills invalid guards (stopped / in-scope / >150s) via `/proc/locks` + `pidfd`.
/// - Spawns a double-forked grandchild (`af_sandbox::spawn_detached`, zero zombies).
pub fn ensure_request_guard(leader: &Path, common: &Path) -> bool {
    if crate::seams::disabled("guard") || crate::seams::disabled("sweep_handover") {
        return false;
    }
    let Ok((dir_fd, lock_file)) = open_guard_lock_file(common) else {
        return false;
    };
    match lock_file.try_lock() {
        Ok(()) => {
            // No guard running; release lock and spawn detached grandchild.
            drop(lock_file);
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            if guard_holder_is_valid(&dir_fd, &lock_file) {
                return true;
            }
            // Invalid guard (§6.6 step 3): terminate via `/proc/locks` + `pidfd`, then respawn.
            let kill_dl = Instant::now() + Duration::from_secs(2);
            let _ = kill_lock_holder(&lock_file, None, false, None, false, kill_dl);
            drop(lock_file);
        }
        Err(_) => return false,
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["abort", "--request-guard"]).current_dir(leader);
    af_sandbox::spawn_detached(&mut cmd).is_ok()
}

/// Detached single-instance request-guard loop (`af abort --request-guard`, CONTRACTS.md §6.6).
/// Holds `requests.guard.lock` for its entire lifetime, writes `requests.guard.pid`, and reconciles
/// all pending tombstoned requests every 2s (with 5s lock-holder kill) until all converge or 120s.
pub fn run_request_guard_cmd() -> Result<(String, u8), (String, u8)> {
    let w = crate::lifecycle::here()?;
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep") && self_in_scope(None, state.as_deref(), None) {
        return Ok((String::new(), 0));
    }
    let Ok((dir_fd, lock_file)) = open_guard_lock_file(&w.common) else {
        return Ok((String::new(), 0));
    };
    match lock_file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            // Another guard already holds `requests.guard.lock`: single-instance exit 0.
            return Ok((String::new(), 0));
        }
        Err(e) => return Err((format!("requests.guard.lock: {e}"), 1)),
    }
    let pid = std::process::id();
    let meta = LockOwner {
        pid,
        start_time: af_sandbox::supervise::start_time_of(pid).unwrap_or(0),
        verb: "request-guard".to_owned(),
        since_boottime_ns: boottime_ns(),
        boot_id: current_boot_id(),
    };
    if let Err(e) = write_owner_atomic_in_dir(&dir_fd, REQUESTS_GUARD_PID, &meta) {
        return Err((format!("requests.guard.pid: {e}"), 1));
    }

    let guard_deadline = Instant::now() + Duration::from_secs(GUARD_LOOP_MAX_SECS);
    while Instant::now() < guard_deadline {
        let snap_dl = guard_deadline.min(Instant::now() + Duration::from_secs(10));
        let ctl_state = match TimedLock::acquire_until(
            &control_lock_path(&w.common),
            "request-guard",
            snap_dl,
            HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5)),
        ) {
            Ok(ctl_lock) => {
                let st = read(&w.common).ok().flatten();
                drop(ctl_lock);
                st
            }
            Err(_) => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let Some(ctl_state) = ctl_state else {
            break;
        };
        let mut any_remaining = false;
        for req_id in &ctl_state.request_order {
            if Instant::now() >= guard_deadline {
                any_remaining = true;
                break;
            }
            if !ctl_state.cancelled_by_id.contains_key(req_id) {
                continue;
            }
            let Some(req) = ctl_state.requests_by_id.get(req_id) else {
                continue;
            };
            if ledger_exists(&w.common, &req.run) {
                continue;
            }
            let iter_dl = guard_deadline.min(Instant::now() + Duration::from_secs(10));
            let lock_policy = if req.scope_root.is_some() {
                HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5))
            } else {
                HolderKillPolicy::IfStoppedOrAge(Duration::from_secs(5))
            };
            let pending =
                cleanup_tombstoned_request(&w.leader, &w.common, req, iter_dl, lock_policy);
            if !pending.is_empty() {
                any_remaining = true;
            }
        }
        if !any_remaining {
            break;
        }
        let nap = guard_deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(2));
        if nap.is_zero() {
            break;
        }
        std::thread::sleep(nap);
    }

    let _ = unlinkat(&dir_fd, REQUESTS_GUARD_PID, AtFlags::empty());
    drop(lock_file);
    Ok((String::new(), 0))
}

// --- Out-of-scope tombstoned-request sweep (§6.6) -------------------------------------------

/// Best-effort out-of-scope tombstoned-request sweep for the current git repo (2s cap).
pub fn sweep_current_repo() {
    sweep_current_repo_capped(Duration::from_secs(2));
}

/// Best-effort out-of-scope tombstoned-request sweep capped at `max_budget`.
/// Starts the deadline timer immediately at entry before repo/scope checks (#114 #4).
pub fn sweep_current_repo_capped(max_budget: Duration) {
    let sweep_deadline = Instant::now() + max_budget.min(Duration::from_secs(2));
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let Ok(common) = af_git::common_dir(&cwd) else {
        return;
    };
    let Some(leader) = af_install::target::leader_of(&common) else {
        return;
    };
    sweep_tombstoned_requests_until(&leader, &common, sweep_deadline, None);
}

/// Out-of-scope tombstoned-request sweep called by lock-acquiring verbs (CONTRACTS.md §6.6).
pub fn sweep_tombstoned_requests(
    leader: &Path,
    common: &Path,
    max_budget: Duration,
    exclude_request: Option<&str>,
) {
    let sweep_deadline = Instant::now() + max_budget.min(Duration::from_secs(2));
    sweep_tombstoned_requests_until(leader, common, sweep_deadline, exclude_request);
}

fn sweep_tombstoned_requests_until(
    leader: &Path,
    common: &Path,
    sweep_deadline: Instant,
    exclude_request: Option<&str>,
) {
    if crate::seams::disabled("sweep") || crate::seams::disabled("sweep_requests") {
        return;
    }
    if Instant::now() >= sweep_deadline {
        return;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep") && self_in_scope(None, state.as_deref(), None) {
        return;
    }
    if fs::symlink_metadata(runtime_dir_path(common).join(CONTROL_LEDGER)).is_err() {
        return;
    }
    let snap_deadline = sweep_deadline.min(Instant::now() + Duration::from_millis(500));
    let ctl_lock = match TimedLock::acquire_until(
        &control_lock_path(common),
        "sweep",
        snap_deadline,
        HolderKillPolicy::Never,
    ) {
        Ok(l) => l,
        Err(LockError::Busy(_)) => {
            // Snapshot lock contended during 2s sweep -> hand off to detached guard (#114 #4).
            let _ = ensure_request_guard(leader, common);
            return;
        }
        Err(_) => return,
    };
    let Ok(Some(ctl_state)) = read(common) else {
        drop(ctl_lock);
        return;
    };
    drop(ctl_lock);

    let legacy = use_legacy_start_scope_prefix();
    let mut tombstoned_targets: Vec<&StartRequested> = Vec::new();
    for req_id in &ctl_state.request_order {
        if exclude_request == Some(req_id.as_str()) {
            continue;
        }
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if ledger_exists(common, &req.run) {
            // Post-genesis empty start scope cleanup (§4.6).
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
        if has_journal || has_scope_or_err {
            tombstoned_targets.push(req);
        }
    }

    let total = tombstoned_targets.len();
    let mut need_guard = false;
    for (idx, req) in tombstoned_targets.into_iter().enumerate() {
        let now = Instant::now();
        if now >= sweep_deadline {
            need_guard = true;
            break;
        }
        // Fair per-request time slice so 1 wedged request cannot starve later requests (#114 #4).
        let remaining_items = (total - idx).max(1) as u32;
        let slice = sweep_deadline
            .saturating_duration_since(now)
            .checked_div(remaining_items)
            .unwrap_or_default()
            .max(Duration::from_millis(200));
        let item_deadline = sweep_deadline.min(now + slice);
        let pending =
            cleanup_tombstoned_request(leader, common, req, item_deadline, HolderKillPolicy::Never);
        if !pending.is_empty() {
            need_guard = true;
        }
    }
    if need_guard {
        let _ = ensure_request_guard(leader, common);
    }
}

/// Pending cleanup entries for tombstoned requests (read-only, fail-closed on scope errors).
/// When `check_cgroup` is `false` (in-scope caller, #114 #5), reports `"start_scope"` conservatively
/// without opening cgroup files.
pub fn pending_for_request(
    common: &Path,
    req: &StartRequested,
    cancelled: bool,
    check_cgroup: bool,
) -> Vec<String> {
    let mut pending = Vec::new();
    if !cancelled || ledger_exists(common, &req.run) {
        return pending;
    }
    if let Some(ref sr) = req.scope_root {
        if !check_cgroup {
            pending.push("start_scope".to_owned());
        } else {
            let state =
                af_install::state_root::state_root(&af_install::state_root::Env::from_process())
                    .ok();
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
    }
    if crate::journal::exists(common, &req.run) {
        pending.push("start_journal".to_owned());
    }
    pending
}

/// Read-only list of pending request cleanups for `af doctor`.
/// Propagates `ControlError` so `af doctor` reports a corrupt control ledger (#83 #13, #113 #9).
pub fn pending_request_cleanups(common: &Path) -> Result<Vec<Value>, ControlError> {
    let Some(ctl_state) = read(common)? else {
        return Ok(Vec::new());
    };
    let guard_ok = request_guard_is_valid(common);
    let mut out = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = pending_for_request(common, req, cancelled, true);
        if !pending.is_empty() {
            let mut recovery = Vec::new();
            if guard_ok {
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

/// Minimal read-only `af status --board` stub required by K7's acceptance suite.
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

    let guard_ok = request_guard_is_valid(&common);
    let mut requests = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if ledger_exists(&common, &req.run) {
            continue;
        }
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = pending_for_request(&common, req, cancelled, true);
        let mut recovery = Vec::new();
        if !pending.is_empty() && guard_ok {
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
    fn origin_and_uuid_validation_and_canonicalization() {
        assert!(valid_origin("card:demo-1_a"));
        assert!(valid_origin("issue:150"));
        assert!(!valid_origin(""));
        assert!(!valid_origin("CARD:demo"));
        assert!(!valid_origin("card:"));
        assert!(!valid_origin("card:bad space"));
        assert!(!valid_origin("nocolon"));
        assert!(!valid_origin(&format!("card:{}", "a".repeat(65))));

        assert_eq!(
            canonicalize_uuid("0196F3A0-1111-7222-8333-444444444444").as_deref(),
            Some("0196f3a0-1111-7222-8333-444444444444")
        );
        assert!(canonicalize_uuid("0196f3a0-111").is_none());
        assert!(canonicalize_uuid("not-a-uuid").is_none());
        assert!(canonicalize_uuid("../escape").is_none());
    }

    #[test]
    fn deadline_from_secs_handles_u64_max_without_panic() {
        let d = deadline_from_secs(u64::MAX);
        assert!(d > Instant::now());
    }

    #[test]
    fn self_in_scope_ignores_deleted_historical_scope_root() {
        // Deleted/missing root path cannot contain the live calling process (#113 #1).
        assert!(!self_in_scope(
            None,
            None,
            Some("/sys/fs/cgroup/nonexistent-deleted-root-12345")
        ));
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
        // Case-insensitive lookup finds canonicalized request_id (#114 #9).
        assert!(
            st1.request("0196F3A0-1111-7222-8333-444444444444")
                .is_some()
        );

        // Duplicate request_id (even different case) must be rejected.
        assert!(matches!(
            append_under_lock(
                &common,
                &lock,
                "start.requested",
                json!({
                    "request_id": "0196F3A0-1111-7222-8333-444444444444",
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
