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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PrMerged {
    pub run: String,
    pub sha: String,
    #[serde(default)]
    pub observed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlPayload {
    ControlCreated(ControlCreated),
    StartRequested(StartRequested),
    StartCancelled(StartCancelled),
    PrOpened(PrOpened),
    PrMerged(PrMerged),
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
    pub merged_prs_by_run: BTreeMap<String, PrMerged>,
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
                if p.number == 0
                    || (!p.url.starts_with("https://") && !p.url.starts_with("http://"))
                {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid pr.opened url/number"
                    )));
                }
                state.prs_by_run.insert(p.run.clone(), p.clone());
                ControlPayload::PrOpened(p)
            }
            "pr.merged" => {
                let p: PrMerged = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if !crate::is_uuidv7(&p.run) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid pr.merged run {:?}",
                        p.run
                    )));
                }
                if p.sha.is_empty() {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: empty pr.merged sha"
                    )));
                }
                state.merged_prs_by_run.insert(p.run.clone(), p.clone());
                ControlPayload::PrMerged(p)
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
    if crate::seams::fault_quiet("ledger.corrupt_on_read").is_err() {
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
    expected_holder: Option<(u32, Option<u64>)>,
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
    let live_start_time = af_sandbox::supervise::start_time_of(pid_raw);
    if let Some((exp_pid, exp_st)) = expected_holder {
        if pid_raw != exp_pid {
            return Ok(false);
        }
        if let Some(st_val) = exp_st
            && live_start_time != Some(st_val)
        {
            return Ok(false);
        }
    }
    let boot = current_boot_id();
    let owner_matches = owner.is_some_and(|o| {
        !boot.is_empty()
            && o.boot_id == boot
            && o.pid == pid_raw
            && live_start_time == Some(o.start_time)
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
    // Re-check deadline, `/proc/locks` holder PID, and start_time right before SIGKILL (#114 #7, #125 M3).
    if Instant::now() >= deadline
        || flock_holder_pid(major, minor, ino) != Some(pid_raw)
        || (live_start_time.is_some()
            && af_sandbox::supervise::start_time_of(pid_raw) != live_start_time)
    {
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
    _expected_holder: Option<(u32, Option<u64>)>,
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
        let age_limit_ns =
            crate::seams::lock_deadline_secs(DEFAULT_LOCK_SECS).saturating_mul(1_000_000_000);
        let mut killed_once = false;
        let mut observed_holder: Option<(u32, Option<u64>, Instant)> = None;
        #[cfg(target_os = "linux")]
        let lock_id = fstat(&file).ok().map(|st| {
            (
                rustix::fs::major(st.st_dev),
                rustix::fs::minor(st.st_dev),
                st.st_ino,
            )
        });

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
                        // Track the current `/proc/locks` holder identity continuously so lock handoff
                        // to a brand-new holder resets the wait timer (#125 M3).
                        #[cfg(target_os = "linux")]
                        let cur_holder: Option<(u32, Option<u64>)> = lock_id
                            .and_then(|(maj, min, ino)| flock_holder_pid(maj, min, ino))
                            .map(|pid| (pid, af_sandbox::supervise::start_time_of(pid)));
                        #[cfg(not(target_os = "linux"))]
                        let cur_holder: Option<(u32, Option<u64>)> = None;
                        match (observed_holder, cur_holder) {
                            (Some((op, ost, _)), Some((cp, cst))) if op == cp && ost == cst => {}
                            (_, Some((cp, cst))) => {
                                observed_holder = Some((cp, cst, now));
                            }
                            (_, None) => {
                                observed_holder = None;
                            }
                        }
                        let owner = read_owner_in_dir(&dir_fd, &owner_name);
                        let owner_aged = owner.as_ref().is_some_and(|o| {
                            let boot = current_boot_id();
                            let same_boot = !boot.is_empty() && o.boot_id == boot;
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
                                        cur_holder,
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
                                let continuous_wait_ok =
                                    observed_holder.is_some_and(|(_, _, since)| {
                                        now.duration_since(since) >= eff_wait
                                    });
                                let killed_wait = continuous_wait_ok
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        cur_holder,
                                        false,
                                        Some(eff_wait_ns),
                                        false,
                                        deadline,
                                    )?;
                                let killed_aged = !killed_wait
                                    && owner_aged
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        cur_holder,
                                        true,
                                        Some(age_limit_ns),
                                        false,
                                        deadline,
                                    )?;
                                if killed_wait || killed_aged {
                                    killed_once = true;
                                    continue;
                                }
                            }
                            HolderKillPolicy::IfStoppedOrAge(wait) => {
                                let eff_wait = crate::seams::lock_deadline(wait);
                                let continuous_wait_ok =
                                    observed_holder.is_some_and(|(_, _, since)| {
                                        now.duration_since(since) >= eff_wait
                                    });
                                let killed_stopped = continuous_wait_ok
                                    && kill_lock_holder(
                                        &file,
                                        owner.as_ref(),
                                        cur_holder,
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
                                        cur_holder,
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
    crate::board::run_desired_ro(common, run)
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
    let mut checked_runs = std::collections::HashSet::new();
    for req_id in ctl_state.request_order.iter().rev() {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if req.origin != origin {
            continue;
        }
        if exclude_run == Some(req.run.as_str()) {
            checked_runs.insert(req.run.clone());
            continue;
        }
        if ledger_exists(common, &req.run) {
            checked_runs.insert(req.run.clone());
            let d = run_desired(common, &req.run);
            if d != "aborted" && d != "done" {
                return true;
            }
        } else if !ctl_state.cancelled_by_id.contains_key(req_id) {
            return true;
        }
    }
    // ALWAYS also inspect untracked runs in `runs/` (legacy `af start --origin` without
    // `--request-id` does not write `control.jsonl`, #124 M1, #125 M5).
    let runs_dir = common.join("agent-flow").join("runs");
    let Ok(entries) = fs::read_dir(runs_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let run = entry.file_name().to_string_lossy().into_owned();
        if exclude_run == Some(run.as_str())
            || checked_runs.contains(&run)
            || !ledger_exists(common, &run)
        {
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
    match af_sandbox::cgroup::Root::open_existing_path(Path::new(hint)) {
        Ok(Some(root)) => Ok(Some(root)),
        Ok(None) => Err(format!("scope_root {hint:?} does not exist")),
        Err(e) => Err(format!("scope_root {hint:?} validation failed: {e}")),
    }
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

/// Compare caller cgroup against `root_path` using K1's mountinfo-aware `self_scope_rel`
/// (zero hardcoded `/sys/fs/cgroup`, zero temp dirs, non-poisoning on missing historical root,
/// explicit `Err` on invalid active root or mountinfo/cgroup error, #125 B2, #124 #2).
#[cfg(target_os = "linux")]
fn self_under_root_checked(root_path: &Path) -> Result<bool, String> {
    let Some(root) = af_sandbox::cgroup::Root::open_existing_path(root_path)
        .map_err(|e| format!("open cgroup root {}: {e}", root_path.display()))?
    else {
        // Non-existent historical root cannot contain the live calling process (#113 #1).
        return Ok(false);
    };
    let rel = af_sandbox::cgroup::self_scope_rel(&root)
        .map_err(|e| format!("self_scope_rel({}): {e}", root_path.display()))?;
    Ok(rel.is_some_and(|r| {
        r.starts_with("run-") || r.starts_with("role-") || r.starts_with("start-")
    }))
}

/// Checked caller scope classification (CONTRACTS.md §5.3(1), #125 B2, #124 #2):
/// - `Ok(true)`: confirmed inside a `run-*`, `role-*`, or `start-*` cgroup.
/// - `Ok(false)`: confirmed outside all active scopes.
/// - `Err(msg)`: `/proc/self/cgroup` unreadable, corrupt `scope.json`, or invalid active root.
#[cfg(target_os = "linux")]
pub fn self_in_scope_checked(
    target_run_dir: Option<&Path>,
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
) -> Result<bool, String> {
    let cg = self_cgroup_v2_path().map_err(|e| format!("/proc/self/cgroup: {e}"))?;
    if let Some(rd) = target_run_dir {
        match af_sandbox::cgroup::read_scope_json(rd) {
            Ok(Some(cfg)) => {
                if self_under_root_checked(&cfg.root)? {
                    return Ok(true);
                }
            }
            Ok(None) => {}
            Err(e) => return Err(format!("target run scope.json: {e}")),
        }
    }
    if let Some(st) = state {
        match af_sandbox::cgroup::read_scope_json(st) {
            Ok(Some(cfg)) => {
                if self_under_root_checked(&cfg.root)? {
                    return Ok(true);
                }
            }
            Ok(None) => {}
            Err(e) => return Err(format!("template scope.json: {e}")),
        }
    }
    if let Some(hint) = scope_root_hint
        && self_under_root_checked(Path::new(hint))?
    {
        return Ok(true);
    }
    Ok(cgroup_path_has_scope_segment(&cg))
}

#[cfg(not(target_os = "linux"))]
pub fn self_in_scope_checked(
    _target_run_dir: Option<&Path>,
    _state: Option<&Path>,
    _scope_root_hint: Option<&str>,
) -> Result<bool, String> {
    Ok(false)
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
    } else {
        // CONTRACTS.md §13 (`cgroup_kill` disabled): fall back to process-group signaling
        // on the recorded starter process group only (leaves setsid descendants alive).
        #[cfg(target_os = "linux")]
        if let Ok(members) = leaf.members() {
            let starter_raw = members.iter().copied().find(|&pid| {
                fs::read(format!("/proc/{pid}/cmdline"))
                    .ok()
                    .is_some_and(|raw| {
                        let cmd = String::from_utf8_lossy(&raw);
                        cmd.contains(&req.request_id)
                    })
            });
            let my_pgid = rustix::process::getpgrp();
            if let Some(spid) = starter_raw.and_then(|p| rustix::process::Pid::from_raw(p as i32)) {
                if let Ok(pgid) = rustix::process::getpgid(Some(spid))
                    && pgid != my_pgid
                {
                    let _ =
                        rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
                } else {
                    let _ = rustix::process::kill_process(spid, rustix::process::Signal::KILL);
                }
                let wait_until = deadline.min(Instant::now() + Duration::from_millis(250));
                while Instant::now() < wait_until {
                    if leaf.populated().ok() == Some(false) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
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

/// Open inode-pinned `requests.guard.lock` inside `<common>/agent-flow` (creating if missing).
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

/// Open `requests.guard.lock` strictly read-only without creating runtime dirs or lock files
/// (used by `status --board`, `doctor`, and handshake polling, #125 #8).
fn open_guard_lock_file_ro(common: &Path) -> io::Result<Option<(OwnedFd, File)>> {
    let dir_fd = match open_runtime_dir_fd(common, false) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let fd = match openat(
        &dir_fd,
        REQUESTS_GUARD_LOCK,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(io::Error::from(e)),
    };
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(lock_replaced(REQUESTS_GUARD_LOCK, "is not a regular file"));
    }
    Ok(Some((dir_fd, File::from(fd))))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardHolderState {
    Valid,
    #[cfg(target_os = "linux")]
    Invalid {
        pid: u32,
        start_time: Option<u64>,
    },
    #[cfg(target_os = "linux")]
    Unknown,
}

#[cfg(target_os = "linux")]
fn inspect_guard_holder(
    dir_fd: &OwnedFd,
    lock_file: &File,
    require_pid_file: bool,
) -> GuardHolderState {
    let Ok(st) = fstat(lock_file) else {
        return GuardHolderState::Unknown;
    };
    let Some(pid) = flock_holder_pid(
        rustix::fs::major(st.st_dev),
        rustix::fs::minor(st.st_dev),
        st.st_ino,
    ) else {
        return GuardHolderState::Unknown;
    };
    let start_time = af_sandbox::supervise::start_time_of(pid);
    if crate::seams::disabled("guard_validity") {
        return GuardHolderState::Valid;
    }
    if pid_is_stopped(pid) || pid_is_in_scope(pid) {
        return GuardHolderState::Invalid { pid, start_time };
    }
    let meta = read_owner_in_dir(dir_fd, REQUESTS_GUARD_PID);
    if require_pid_file {
        let boot = current_boot_id();
        let pid_matches = meta.as_ref().is_some_and(|m| {
            !boot.is_empty()
                && m.boot_id == boot
                && m.pid == pid
                && start_time == Some(m.start_time)
        });
        if !pid_matches {
            return GuardHolderState::Unknown;
        }
    }
    if let Some(m) = meta {
        let boot = current_boot_id();
        if !boot.is_empty() && m.boot_id == boot && m.pid == pid {
            let age = boottime_ns().saturating_sub(m.since_boottime_ns);
            if m.since_boottime_ns > 0 && age >= GUARD_MAX_AGE_NS {
                return GuardHolderState::Invalid { pid, start_time };
            }
        }
    }
    GuardHolderState::Valid
}

#[cfg(not(target_os = "linux"))]
fn inspect_guard_holder(
    _dir_fd: &OwnedFd,
    _lock_file: &File,
    _require_pid_file: bool,
) -> GuardHolderState {
    GuardHolderState::Valid
}

/// True if a valid single-instance request guard currently holds `requests.guard.lock` (strictly read-only).
pub fn request_guard_is_valid(common: &Path) -> bool {
    request_guard_is_valid_inner(common, true)
}

fn request_guard_is_valid_inner(common: &Path, require_pid_file: bool) -> bool {
    let Ok(Some((dir_fd, lock_file))) = open_guard_lock_file_ro(common) else {
        return false;
    };
    // Strictly read-only (CONTRACTS.md §3.7, §6.6): inspect `/proc/locks` FLOCK holders
    // without ever calling `flock()` / `try_lock()`.
    let Ok(holders) = lock_file_flock_holders_checked(&lock_file) else {
        return false;
    };
    if holders.is_empty() || !holders.iter().all(|&pid| pid_outside_scope(pid)) {
        return false;
    }
    inspect_guard_holder(&dir_fd, &lock_file, require_pid_file) == GuardHolderState::Valid
}

/// Ensure a valid single-instance detached request guard is running within `deadline`
/// (CONTRACTS.md §6.6, #114 #3, #125 M3/M6, #124 #5).
pub fn ensure_request_guard(leader: &Path, common: &Path, deadline: Instant) -> bool {
    if crate::seams::disabled("guard") || crate::seams::disabled("sweep_handover") {
        return false;
    }
    if Instant::now() >= deadline {
        return false;
    }
    let Ok((dir_fd, lock_file)) = open_guard_lock_file(common) else {
        return false;
    };
    match lock_file.try_lock() {
        Ok(()) => {
            drop(lock_file);
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            match inspect_guard_holder(&dir_fd, &lock_file, false) {
                GuardHolderState::Valid => return true,
                #[cfg(target_os = "linux")]
                GuardHolderState::Invalid { pid, start_time } => {
                    let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
                    let _ = kill_lock_holder(
                        &lock_file,
                        None,
                        Some((pid, start_time)),
                        false,
                        None,
                        false,
                        kill_dl,
                    );
                    drop(lock_file);
                }
                #[cfg(target_os = "linux")]
                GuardHolderState::Unknown => {
                    drop(lock_file);
                }
            }
        }
        Err(_) => return false,
    }
    if Instant::now() >= deadline {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["abort", "--request-guard"]).current_dir(leader);
    if af_sandbox::spawn_detached(&mut cmd).is_err() {
        return false;
    }
    let handshake_dl = deadline.min(Instant::now() + Duration::from_millis(500));
    while Instant::now() < handshake_dl {
        if request_guard_is_valid_inner(common, true) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    request_guard_is_valid_inner(common, true)
}

/// Detached single-instance request-guard loop (`af abort --request-guard`, CONTRACTS.md §6.6).
pub fn run_request_guard_cmd() -> Result<(String, u8), (String, u8)> {
    let w = crate::lifecycle::here()?;
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep")
        && !matches!(
            self_in_scope_checked(None, state.as_deref(), None),
            Ok(false)
        )
    {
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
    if !crate::seams::disabled("inleaf_no_sweep")
        && !matches!(
            self_in_scope_checked(None, state.as_deref(), None),
            Ok(false)
        )
    {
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
            let has_tombstones = match read(common) {
                Ok(Some(st)) => !st.cancelled_by_id.is_empty(),
                Ok(None) => false,
                Err(_) => true,
            };
            if has_tombstones {
                let _ = ensure_request_guard(leader, common, sweep_deadline);
            }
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
    let mut need_guard = false;
    for req_id in &ctl_state.request_order {
        if Instant::now() >= sweep_deadline {
            need_guard = !ctl_state.cancelled_by_id.is_empty();
            break;
        }
        if exclude_request == Some(req_id.as_str()) {
            continue;
        }
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if ledger_exists(common, &req.run) {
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
    for (idx, req) in tombstoned_targets.into_iter().enumerate() {
        let now = Instant::now();
        if now >= sweep_deadline {
            need_guard = true;
            break;
        }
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
        let _ = ensure_request_guard(leader, common, sweep_deadline);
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
                    Ok(Some(_leaf)) => {
                        pending.push("start_scope".to_owned());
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

/// Best-effort write of `<lock>.owner` in an already-opened directory fd (`store.rs::RunLock`, #158 M7).
pub fn write_owner_in_dir_best_effort(dir_fd: &OwnedFd, owner_name: &str, verb: &str) {
    let pid = std::process::id();
    let owner = LockOwner {
        pid,
        start_time: af_sandbox::supervise::start_time_of(pid).unwrap_or(0),
        verb: verb.to_owned(),
        since_boottime_ns: boottime_ns(),
        boot_id: current_boot_id(),
    };
    let _ = write_owner_atomic_in_dir(dir_fd, owner_name, &owner);
}

/// Strictly read-only, FIFO/symlink-safe bounded file reader (CONTRACTS.md §3.7, §6.6).
pub fn read_regular_file_limited(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if (st.st_mode & 0o170000) != 0o100000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut file = File::from(fd);
    let mut buf = Vec::new();
    Read::by_ref(&mut file)
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds maximum allowed size",
        ));
    }
    Ok(buf)
}

/// Strict numeric `/proc/locks` `FLOCK` holder PID parser (#158 M7):
/// - Skips `->` waiting lines.
/// - Parses `<major_hex>:<minor_hex>:<ino_dec>` numerically and compares against `(major, minor, ino)`.
/// - Requires end-offset token (`EOF` or digits) to be present.
/// - Returns ALL matching holder PIDs (`Err` if `/proc/locks` cannot be read -> fail-closed!).
#[cfg(target_os = "linux")]
pub fn flock_holder_pids_checked(major: u32, minor: u32, ino: u64) -> io::Result<Vec<u32>> {
    let content = fs::read_to_string("/proc/locks")?;
    let mut pids = Vec::new();
    for line in content.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // Format: `<n>: FLOCK ADVISORY WRITE <pid> <maj>:<min>:<ino> <start> <end>`
        if fields.len() < 8 {
            continue;
        }
        if fields[1] == "->" || fields[1] != "FLOCK" {
            continue;
        }
        let Ok(pid) = fields[4].parse::<u32>() else {
            continue;
        };
        let mut dev_parts = fields[5].split(':');
        let (Some(maj_s), Some(min_s), Some(ino_s), None) = (
            dev_parts.next(),
            dev_parts.next(),
            dev_parts.next(),
            dev_parts.next(),
        ) else {
            continue;
        };
        let (Ok(maj), Ok(min), Ok(line_ino)) = (
            u32::from_str_radix(maj_s, 16),
            u32::from_str_radix(min_s, 16),
            ino_s.parse::<u64>(),
        ) else {
            continue;
        };
        if maj != major || min != minor || line_ino != ino {
            continue;
        }
        let end_tok = fields[7];
        if end_tok != "EOF" && end_tok.parse::<u64>().is_err() {
            continue;
        }
        if pid > 0 && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    Ok(pids)
}

/// Strictly read-only `/proc/locks` `FLOCK` holder PIDs for an already-opened regular lock file.
/// Never calls `flock()` or `try_lock()`. Returns `Err` if `/proc/locks` is unreadable.
#[cfg(target_os = "linux")]
pub fn lock_file_flock_holders_checked(file: &File) -> io::Result<Vec<u32>> {
    let st = fstat(file).map_err(io::Error::from)?;
    if (st.st_mode & 0o170000) != 0o100000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "lock file is not regular",
        ));
    }
    let dev = st.st_dev;
    let major = rustix::fs::major(dev);
    let minor = rustix::fs::minor(dev);
    let ino = st.st_ino;
    flock_holder_pids_checked(major, minor, ino)
}

/// Non-Linux fallback for [`lock_file_flock_holders_checked`].
#[cfg(not(target_os = "linux"))]
pub fn lock_file_flock_holders_checked(_file: &File) -> io::Result<Vec<u32>> {
    Ok(Vec::new())
}

/// True when `pid`'s cgroup path is NOT inside a `run-*`, `role-*`, or `start-*` scope (#158 M7).
#[cfg(target_os = "linux")]
pub fn pid_outside_scope(pid: u32) -> bool {
    let Ok(cg) = fs::read_to_string(format!("/proc/{pid}/cgroup")) else {
        return false;
    };
    for line in cg.lines() {
        if let Some(path) = line.strip_prefix("0::") {
            for seg in path.split('/').filter(|s| !s.is_empty()) {
                if seg.starts_with("run-") || seg.starts_with("role-") || seg.starts_with("start-")
                {
                    return false;
                }
            }
            return true;
        }
    }
    true
}

/// Non-Linux fallback for [`pid_outside_scope`].
#[cfg(not(target_os = "linux"))]
pub fn pid_outside_scope(_pid: u32) -> bool {
    true
}

/// True when `pid` is alive and NOT stopped (`T`/`t`) or zombie/dead (`Z`/`X`/`x`),
/// matching optional `start_time` and `boot_id` (CONTRACTS.md §6.6).
#[cfg(target_os = "linux")]
pub fn pid_is_alive_not_stopped(pid: u32, start_time: Option<u64>, boot_id: Option<&str>) -> bool {
    if pid == 0 {
        return false;
    }
    if let Some(bid) = boot_id {
        if bid.is_empty() {
            return false;
        }
        let cur = current_boot_id();
        if cur.is_empty() || cur != bid {
            return false;
        }
    }
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some(close) = stat.rfind(')') else {
        return false;
    };
    let state = stat[close + 1..].trim_start().as_bytes().first().copied();
    if matches!(state, None | Some(b'T' | b't' | b'Z' | b'X' | b'x')) {
        return false;
    }
    if let Some(expected_st) = start_time
        && (expected_st == 0 || af_sandbox::supervise::start_time_of(pid) != Some(expected_st))
    {
        return false;
    }
    true
}

/// Non-Linux fallback for [`pid_is_alive_not_stopped`].
#[cfg(not(target_os = "linux"))]
pub fn pid_is_alive_not_stopped(
    _pid: u32,
    _start_time: Option<u64>,
    _boot_id: Option<&str>,
) -> bool {
    false
}

/// Strictly read-only inspection of a lock file (`ledger.lock`) and its `.owner` sidecar
/// for `af status --board` (CONTRACTS.md §3.7). Never calls `flock()` / `try_lock()`,
/// never follows symlinks (`O_NOFOLLOW` on parent and file), fails closed if `/proc/locks`
/// is unreadable, and requires strict `boot_id` + non-zero `start_time` match (#158 M7).
pub fn read_lock_status_ro(lock_path: &Path) -> Value {
    let Some(parent) = lock_path.parent() else {
        return json!({"held": false});
    };
    let Some(name) = lock_path.file_name().and_then(|n| n.to_str()) else {
        return json!({"held": false});
    };
    let Ok(dir_fd) = rustix::fs::open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return json!({"held": false});
    };
    let Ok(fd) = openat(
        &dir_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return json!({"held": false});
    };
    let file = File::from(fd);
    let holders = match lock_file_flock_holders_checked(&file) {
        Ok(h) => h,
        Err(_) => {
            return json!({"held": true, "unknown_holder": true});
        }
    };
    if holders.is_empty() {
        return json!({"held": false});
    }
    let owner_name = format!("{name}.owner");
    let owner = read_owner_in_dir(&dir_fd, &owner_name);
    let boot = current_boot_id();
    if let Some(o) = owner
        && holders.contains(&o.pid)
        && o.start_time > 0
        && !o.boot_id.is_empty()
        && !boot.is_empty()
        && o.boot_id == boot
        && af_sandbox::supervise::start_time_of(o.pid) == Some(o.start_time)
    {
        let age_s = if o.since_boottime_ns > 0 {
            boottime_ns().saturating_sub(o.since_boottime_ns) / 1_000_000_000
        } else {
            0
        };
        return json!({
            "held": true,
            "pid": o.pid,
            "verb": o.verb,
            "age_s": age_s,
        });
    }
    json!({
        "held": true,
        "pid": holders[0],
    })
}

#[derive(Deserialize)]
struct RunGuardPidMeta {
    pid: u32,
    #[serde(default)]
    start_time: u64,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    #[serde(default)]
    since_boottime_ns: u64,
    #[serde(default)]
    boot_id: String,
}

/// True if a valid run-level recovery guard currently holds `<run_dir>/guard.lock`
/// (CONTRACTS.md §6.6; strictly read-only, never calls `try_lock()`, FIFO/symlink-safe,
/// requires non-zero `start_time`, valid `boot_id`, and outside-scope holder).
pub fn run_guard_is_valid(run_dir: &Path) -> bool {
    let Ok(dir_fd) = rustix::fs::open(
        run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(fd) = openat(
        &dir_fd,
        "guard.lock",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let file = File::from(fd);
    let Ok(holders) = lock_file_flock_holders_checked(&file) else {
        return false;
    };
    if holders.is_empty() {
        return false;
    }
    let pid_path = run_dir.join("guard.pid");
    let Ok(bytes) = read_regular_file_limited(&pid_path, MAX_OWNER_BYTES) else {
        return false;
    };
    let Ok(meta) = serde_json::from_slice::<RunGuardPidMeta>(&bytes) else {
        return false;
    };
    if meta.start_time == 0
        || meta.boot_id.is_empty()
        || !holders.contains(&meta.pid)
        || !pid_outside_scope(meta.pid)
    {
        return false;
    }
    if !pid_is_alive_not_stopped(meta.pid, Some(meta.start_time), Some(&meta.boot_id)) {
        return false;
    }
    #[cfg(target_os = "linux")]
    if !crate::seams::disabled("guard_validity") {
        let now = boottime_ns();
        let age = now.saturating_sub(meta.since_boottime_ns);
        if meta.since_boottime_ns > 0 && age >= GUARD_MAX_AGE_NS {
            return false;
        }
    }
    true
}

/// Fixed system paths for `systemctl` — NEVER resolves from `PATH` (#158 M6).
#[cfg(target_os = "linux")]
fn fixed_systemctl_path() -> Option<&'static Path> {
    use std::os::unix::fs::PermissionsExt;
    for p in ["/usr/bin/systemctl", "/bin/systemctl"] {
        let path = Path::new(p);
        if let Ok(meta) = fs::metadata(path)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111 != 0)
        {
            return Some(path);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn run_systemctl_bounded(args: &[&str], timeout: Duration) -> Option<i32> {
    let bin = fixed_systemctl_path()?;
    if timeout.is_zero() {
        return None;
    }
    let mut child = std::process::Command::new(bin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let dl = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) => {
                if Instant::now() >= dl {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// True if `systemd --user` is reachable in either `running` or `degraded` state
/// (fixed system `systemctl`, bounded 1s timeout; CONTRACTS.md §3.10, §6.6, #158 M6, #168 m11).
pub fn systemd_user_timer_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        let Some(bin) = fixed_systemctl_path() else {
            return false;
        };
        let Ok(mut child) = std::process::Command::new(bin)
            .args(["--user", "is-system-running"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return false;
        };
        let dl = Instant::now() + Duration::from_secs(1);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    let mut buf = Vec::new();
                    if let Some(out) = child.stdout.take() {
                        let _ = out.take(128).read_to_end(&mut buf);
                    }
                    let state = String::from_utf8_lossy(&buf).trim().to_owned();
                    return matches!(state.as_str(), "running" | "degraded");
                }
                Ok(None) => {
                    if Instant::now() >= dl {
                        let _ = child.kill();
                        let _ = child.wait();
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// True if `<run_dir>/timer.unit` is a regular file and fixed system `systemctl --user is-active`
/// reports exit code `0` within `max_wait` (CONTRACTS.md §6.6; FIFO/symlink-safe, #157 m4, #158 M6).
pub fn timer_unit_is_active_bounded(run_dir: &Path, max_wait: Duration) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(bytes) = read_regular_file_limited(&run_dir.join("timer.unit"), 4096) else {
            return false;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return false;
        };
        let unit = text.trim();
        if unit.is_empty() || unit.starts_with('-') || unit.bytes().any(|b| b == 10 || b == 0) {
            return false;
        }
        run_systemctl_bounded(
            &["--user", "is-active", "--quiet", unit],
            max_wait.min(Duration::from_millis(500)),
        ) == Some(0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (run_dir, max_wait);
        false
    }
}

/// `self: {exe, sha256, version}` of the actual executing handler binary (CONTRACTS.md §3.7, §3.10, §14).
pub fn self_info_json() -> Value {
    let exe_resolved = af_install::self_exe_resolved()
        .or_else(|_| std::env::current_exe())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sha256 = af_install::self_exe()
        .ok()
        .and_then(|p| fs::read(p).ok())
        .map(|bytes| sha256_hex(&bytes))
        .unwrap_or_default();
    json!({
        "exe": exe_resolved,
        "sha256": sha256,
        "version": crate::VERSION,
    })
}

const REARM_CAP: u64 = 20;

fn bump_rearm_counter(common: &Path, target_run: Option<&str>, reset: bool) -> u64 {
    let dir = match target_run {
        Some(rid) => common.join("agent-flow").join("runs").join(rid),
        None => common.join("agent-flow"),
    };
    let path = dir.join("reconcile.rearm");
    if reset {
        let _ = fs::remove_file(&path);
        return 0;
    }
    let cur = read_regular_file_limited(&path, 64)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let next = cur.saturating_add(1);
    let tmp = dir.join(format!(".reconcile.rearm.{}.tmp", std::process::id()));
    if fs::write(&tmp, format!("{next}\n")).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
    next
}

fn push_pending_item(pending: &mut Vec<Value>, what: impl Into<String>, why: impl Into<String>) {
    let what = what.into();
    let why = why.into();
    if !pending.iter().any(|v| {
        v["what"].as_str() == Some(what.as_str()) && v["why"].as_str() == Some(why.as_str())
    }) {
        pending.push(json!({"what": what, "why": why}));
    }
}

/// Remove stale `index.lock` on a run's integration worktree if present (#167 B2/M6, #168 m4).
fn cleanup_run_index_lock(
    common: &Path,
    rid: &str,
    done_out: &mut Vec<String>,
) -> Result<(), String> {
    let recs = read_run_ledger_checked(common, rid)
        .ok()
        .flatten()
        .map(|b| af_core::ledger::read(&b, rid).ledger.records)
        .unwrap_or_default();
    let Some((_, ws_path, _, _)) = crate::runsel::integration_ws(&recs) else {
        return Ok(());
    };
    let Some(gd) = crate::board::resolve_wt_git_dir(&ws_path) else {
        return Ok(());
    };
    let idx = gd.join("index.lock");
    if fs::symlink_metadata(&idx).is_ok() {
        fs::remove_file(&idx).map_err(|e| format!("remove index.lock: {e}"))?;
        done_out.push("index_lock".to_owned());
    }
    Ok(())
}

/// Remove dead stale sidecar files (`*.owner`, `guard.pid`, inactive `timer.unit`, stale
/// `abort.intent.*.tmp`) under `<run_dir>` (#167 B2/M6, #168 m4).
fn cleanup_run_stale_sidecars(
    common: &Path,
    rid: &str,
    timer_cap: Duration,
    done_out: &mut Vec<String>,
) -> Result<(), String> {
    let run_dir = common.join("agent-flow").join("runs").join(rid);
    let mut removed_any = false;
    crate::scope::remove_stale_intent_tmps(common, rid);

    let lock_path = run_dir.join("ledger.lock");
    let owner_path = run_dir.join("ledger.lock.owner");
    if fs::symlink_metadata(&owner_path).is_ok() {
        let held = read_lock_status_ro(&lock_path)["held"].as_bool() == Some(true);
        let owner_alive = read_owner(&lock_path).is_some_and(|o| owner_is_alive(&o));
        if !held && !owner_alive {
            fs::remove_file(&owner_path).map_err(|e| format!("remove ledger.lock.owner: {e}"))?;
            removed_any = true;
        }
    }

    let guard_pid = run_dir.join("guard.pid");
    if fs::symlink_metadata(&guard_pid).is_ok() && !run_guard_is_valid(&run_dir) {
        fs::remove_file(&guard_pid).map_err(|e| format!("remove guard.pid: {e}"))?;
        removed_any = true;
    }

    let timer_unit = run_dir.join("timer.unit");
    if fs::symlink_metadata(&timer_unit).is_ok()
        && !timer_unit_is_active_bounded(&run_dir, timer_cap)
    {
        fs::remove_file(&timer_unit).map_err(|e| format!("remove timer.unit: {e}"))?;
        removed_any = true;
    }

    if removed_any {
        done_out.push("stale_files".to_owned());
    }
    Ok(())
}

/// Remove a single leaf under `run.lock`: kill -> confirm `populated == false` ->
/// `Leaf::remove() == Ok(true)` -> remove receipt. Never deletes a receipt while the leaf
/// is still populated or present (#158 B2, #157 M1).
fn kill_and_remove_leaf_locked(
    common: &Path,
    rid: &str,
    leaf: &af_sandbox::cgroup::Leaf,
    dl: Instant,
) -> Result<(), String> {
    let lname = leaf.name().to_owned();
    let populated = leaf.populated().unwrap_or(true);
    if populated {
        let emptied = crate::scope::kill_leaf(leaf, common, rid, dl)
            .map_err(|e| format!("kill_leaf({lname}): {e}"))?;
        if !emptied {
            return Err("leaf_still_populated".to_owned());
        }
    }
    match leaf.remove() {
        Ok(true) => {
            crate::scope::remove_receipt_checked(common, rid, &lname)
                .map_err(|e| format!("remove_receipt({lname}): {e}"))?;
            Ok(())
        }
        Ok(false) => Err("leaf_rmdir_busy".to_owned()),
        Err(e) => Err(format!("leaf_rmdir({lname}): {e}")),
    }
}

/// Reconcile one run (`aborted` / `done` / `live`) according to CONTRACTS.md §6.1–§6.3.
fn reconcile_one_run(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(rid);
    let desired = crate::board::run_desired_ro(common, rid);

    match desired {
        "aborted" => match crate::scope::reconcile_aborted_run_outcome(leader, common, rid, dl) {
            Ok(crate::scope::ReconcileOutcome::Converged) => {
                let timer_cap = dl
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(500));
                if let Err(e) = cleanup_run_index_lock(common, rid, done_out) {
                    push_pending_item(pending_out, "index_lock", e);
                }
                if let Err(e) = cleanup_run_stale_sidecars(common, rid, timer_cap, done_out) {
                    push_pending_item(pending_out, "stale_files", e);
                }
            }
            Ok(crate::scope::ReconcileOutcome::LockHolderPending) => {
                push_pending_item(pending_out, "lock_holder", "run_lock_busy");
            }
            Ok(crate::scope::ReconcileOutcome::Pending { items, .. }) => {
                for item in items {
                    push_pending_item(pending_out, item, "aborted_reconcile_pending");
                }
            }
            Err(e) => {
                push_pending_item(pending_out, "reconcile_error", e.to_string());
            }
        },
        "done" | "live" => {
            let dir = match crate::store::RunDir::open(common, rid) {
                Ok(d) => d,
                Err(e) => {
                    push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
                    return desired;
                }
            };
            let lock_wait = dl
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(5));
            let Ok(_lock) = dir.lock_timeout(lock_wait) else {
                push_pending_item(pending_out, "lock_holder", "run_lock_busy");
                return desired;
            };
            let recheck_desired = crate::board::run_desired_ro(common, rid);
            if recheck_desired != desired {
                return recheck_desired;
            }
            // Compute `force_done_cleanup` strictly UNDER `run.lock` (#167 B2).
            let has_intent_under_lock = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
            let force_done_cleanup =
                recheck_desired == "done" && (end_workers || has_intent_under_lock);

            let mut scope_emptied = false;
            let mut removed_dead_aux_in_live = false;
            let mut any_live_aux_remaining = false;
            match crate::scope::lookup_run_scope(common, rid) {
                crate::scope::RunScopeLookup::Active { scope, .. } => {
                    if scope.frozen().unwrap_or(false) {
                        if scope.thaw().is_ok() {
                            done_out.push("thaw".to_owned());
                        } else {
                            push_pending_item(pending_out, "thaw", "thaw_failed");
                        }
                    }
                    let leaves = scope.leaves().unwrap_or_default();
                    let mut all_leaves_gone = true;
                    for leaf in leaves {
                        let lname = leaf.name().to_owned();
                        let owner_alive =
                            crate::board::leaf_owner_alive_in_leaf_ro(common, rid, &leaf);
                        let is_aux = crate::board::is_aux_leaf(&lname);
                        let should_end = if recheck_desired == "done" {
                            force_done_cleanup || is_aux || !owner_alive
                        } else {
                            !owner_alive
                        };
                        if should_end {
                            match kill_and_remove_leaf_locked(common, rid, &leaf, dl) {
                                Ok(()) => {
                                    done_out.push(format!("leaf:{lname}"));
                                    if recheck_desired == "live" && is_aux {
                                        removed_dead_aux_in_live = true;
                                    }
                                }
                                Err(why) => {
                                    all_leaves_gone = false;
                                    if is_aux {
                                        any_live_aux_remaining = true;
                                    }
                                    push_pending_item(pending_out, format!("leaf:{lname}"), why);
                                }
                            }
                        } else {
                            all_leaves_gone = false;
                            if is_aux {
                                any_live_aux_remaining = true;
                            }
                        }
                    }
                    if force_done_cleanup && all_leaves_gone {
                        if !scope.populated().unwrap_or(true) {
                            match scope.remove() {
                                Ok(true) => {
                                    scope_emptied = true;
                                    done_out.push("rmdir".to_owned());
                                }
                                Ok(false) => {
                                    push_pending_item(pending_out, "rmdir", "scope_rmdir_busy");
                                }
                                Err(e) => {
                                    push_pending_item(pending_out, "rmdir", format!("{e}"));
                                }
                            }
                        } else {
                            push_pending_item(pending_out, "rmdir", "scope_still_populated");
                        }
                    }
                }
                crate::scope::RunScopeLookup::NoActiveScope { .. }
                | crate::scope::RunScopeLookup::Unscoped => {
                    scope_emptied = true;
                }
                crate::scope::RunScopeLookup::Error(why) => {
                    push_pending_item(pending_out, "scope_error", why);
                }
            }

            if recheck_desired == "live" && removed_dead_aux_in_live && !any_live_aux_remaining {
                let pinned_sr = af_sandbox::cgroup::read_scope_json(&run_dir)
                    .ok()
                    .flatten()
                    .and_then(|sj| sj.state_root);
                let recs = read_run_ledger_checked(common, rid)
                    .ok()
                    .flatten()
                    .map(|b| af_core::ledger::read(&b, rid).ledger.records)
                    .unwrap_or_default();
                if crate::scope::remove_run_verify_and_caches(
                    common,
                    rid,
                    pinned_sr.as_deref(),
                    &recs,
                )
                .is_ok()
                {
                    done_out.push("verify_dir".to_owned());
                }
            }

            if force_done_cleanup && scope_emptied {
                let mut cleanup_ok = true;
                if let Err(e) = crate::scope::remove_all_receipts_checked(common, rid) {
                    cleanup_ok = false;
                    push_pending_item(pending_out, "receipt", format!("{e}"));
                }
                let pinned_sr = af_sandbox::cgroup::read_scope_json(&run_dir)
                    .ok()
                    .flatten()
                    .and_then(|sj| sj.state_root);
                let recs = read_run_ledger_checked(common, rid)
                    .ok()
                    .flatten()
                    .map(|b| af_core::ledger::read(&b, rid).ledger.records)
                    .unwrap_or_default();
                if let Err(e) = crate::scope::remove_run_verify_and_caches(
                    common,
                    rid,
                    pinned_sr.as_deref(),
                    &recs,
                ) {
                    cleanup_ok = false;
                    push_pending_item(pending_out, "verify_dir", format!("{e}"));
                } else {
                    done_out.push("verify_dir".to_owned());
                }
                if let Err(e) = cleanup_run_index_lock(common, rid, done_out) {
                    cleanup_ok = false;
                    push_pending_item(pending_out, "index_lock", e);
                }
                if crate::journal::exists(common, rid) {
                    if crate::journal::close_committed(common, rid).is_ok() {
                        done_out.push("start_journal".to_owned());
                    } else {
                        cleanup_ok = false;
                        push_pending_item(pending_out, "start_journal", "close_committed_failed");
                    }
                }
                let timer_cap = dl
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(500));
                if let Err(e) = cleanup_run_stale_sidecars(common, rid, timer_cap, done_out) {
                    cleanup_ok = false;
                    push_pending_item(pending_out, "stale_files", e);
                }
                if cleanup_ok && has_intent_under_lock {
                    if let Err(e) = fs::remove_file(run_dir.join("abort.intent")) {
                        if e.kind() != io::ErrorKind::NotFound {
                            push_pending_item(pending_out, "abort_intent", format!("{e}"));
                        }
                    } else {
                        done_out.push("abort_intent".to_owned());
                    }
                }
            }
        }
        _ => {
            push_pending_item(pending_out, "ledger_unreadable", "cannot_read_run_ledger");
        }
    }
    desired
}

/// `af reconcile [--run <id> | --all] [--timeout <s>] [--end-workers] [--rearm]`
/// (never relays; works even with no kit or baseline kit per CONTRACTS.md §3.6, §6.1–§6.3, §14).
pub fn reconcile_cmd(args: &[String]) -> Result<(String, u8), (String, u8)> {
    let mut target_run: Option<String> = None;
    let mut all = false;
    let mut timeout_s: u64 = 30;
    let mut end_workers = false;
    let mut rearm = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--all" => all = true,
            "--end-workers" => end_workers = true,
            "--rearm" => rearm = true,
            "--run" => {
                i += 1;
                let Some(id) = args.get(i) else {
                    return Err(("invalid_args: --run requires a run id".to_owned(), 2));
                };
                let Some(canon) = canonicalize_uuid(id) else {
                    return Err((format!("invalid_args: invalid run id {id:?}"), 2));
                };
                target_run = Some(canon);
            }
            "--timeout" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err(("invalid_args: --timeout requires seconds".to_owned(), 2));
                };
                timeout_s = val
                    .parse::<u64>()
                    .map_err(|_| (format!("invalid_args: invalid --timeout {val:?}"), 2))?;
            }
            other => {
                return Err((format!("invalid_args: unknown reconcile flag {other:?}"), 2));
            }
        }
        i += 1;
    }
    if target_run.is_some() && all {
        return Err((
            "invalid_args: --run and --all cannot be combined".to_owned(),
            2,
        ));
    }

    let w = crate::lifecycle::here()?;

    if crate::principal::is_in_scope(Some(&w.common), target_run.as_deref()) {
        return Err((
            "in_scope: cannot run `af reconcile` from inside an execution scope".to_owned(),
            2,
        ));
    }

    let dl = deadline_from_secs(timeout_s);
    let ctl = read(&w.common).map_err(|e| (format!("reconcile: control ledger error: {e}"), 1))?;

    let runs_dir = w.common.join("agent-flow").join("runs");
    if let Some(ref rid) = target_run {
        let run_exists = fs::symlink_metadata(runs_dir.join(rid)).is_ok()
            || ctl
                .as_ref()
                .is_some_and(|c| c.request_for_run(rid).is_some());
        if !run_exists {
            return Err((format!("no such run: {rid}"), 2));
        }
    }

    let mut done_items: Vec<String> = Vec::new();
    let mut pending_items: Vec<Value> = Vec::new();

    if let Some(ref rid) = target_run {
        if let Some(ref c) = ctl
            && let Some(req) = c.request_for_run(rid)
            && c.cancelled_by_id.contains_key(&req.request_id)
            && !ledger_exists(&w.common, &req.run)
        {
            let rem = cleanup_tombstoned_request(
                &w.leader,
                &w.common,
                req,
                dl,
                HolderKillPolicy::AfterOwnerAge,
            );
            if rem.is_empty() {
                done_items.push("request_cleanup".to_owned());
            } else {
                for what in rem {
                    push_pending_item(&mut pending_items, what, "request_cleanup_pending");
                }
            }
        }
    } else {
        sweep_tombstoned_requests_until(&w.leader, &w.common, dl, None);
    }

    let mut run_ids = Vec::new();
    if let Some(ref rid) = target_run {
        if fs::symlink_metadata(runs_dir.join(rid)).is_ok() {
            run_ids.push(rid.clone());
        }
    } else if let Ok(entries) = fs::read_dir(&runs_dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| crate::runsel::is_uuidv7(n))
            .collect();
        names.sort();
        run_ids = names;
    }

    let mut last_desired = "all";
    for rid in &run_ids {
        if Instant::now() >= dl {
            push_pending_item(&mut pending_items, format!("run:{rid}"), "timeout");
            break;
        }
        last_desired = reconcile_one_run(
            &w.leader,
            &w.common,
            rid,
            end_workers,
            dl,
            &mut done_items,
            &mut pending_items,
        );
    }

    let timer_cap = dl
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(250));
    let board_pending = crate::board::pending_run_cleanups_ro_filtered(
        &w.leader,
        &w.common,
        target_run.as_deref(),
        timer_cap,
    );
    for entry in board_pending {
        let Some(rid) = entry["run"].as_str() else {
            continue;
        };
        if let Some(arr) = entry["pending"].as_array() {
            for p_what in arr.iter().filter_map(Value::as_str) {
                push_pending_item(
                    &mut pending_items,
                    p_what,
                    format!("remaining_on_run:{rid}"),
                );
            }
        }
    }
    let req_pending = pending_request_cleanups(&w.common)
        .map_err(|e| (format!("reconcile: control ledger error: {e}"), 1))?;
    for entry in req_pending {
        let req_id = entry["request_id"].as_str().unwrap_or("");
        if let Some(ref rid) = target_run {
            let matches_run = ctl
                .as_ref()
                .and_then(|c| c.request(req_id))
                .is_some_and(|r| r.run == *rid);
            if !matches_run {
                continue;
            }
        }
        if let Some(arr) = entry["pending"].as_array() {
            for p_what in arr.iter().filter_map(Value::as_str) {
                push_pending_item(
                    &mut pending_items,
                    p_what,
                    format!("remaining_on_request:{req_id}"),
                );
            }
        }
    }

    if rearm {
        if pending_items.is_empty() {
            bump_rearm_counter(&w.common, target_run.as_deref(), true);
        } else {
            let count = bump_rearm_counter(&w.common, target_run.as_deref(), false);
            if count > REARM_CAP {
                push_pending_item(
                    &mut pending_items,
                    "rearm_cap",
                    format!("reconcile --rearm exceeded {REARM_CAP} attempts"),
                );
            }
        }
    }

    let converged = pending_items.is_empty();
    let mut body = json!({
        "desired": if target_run.is_some() { last_desired } else { "all" },
        "done": done_items,
        "pending": pending_items,
        "converged": converged,
    });
    if let Some(ref rid) = target_run {
        body["run"] = json!(rid);
    }
    let code = if converged { 0 } else { 4 };
    Ok((crate::line(&body), code))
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
        assert_eq!(
            self_in_scope_checked(
                None,
                None,
                Some("/sys/fs/cgroup/nonexistent-deleted-root-12345")
            ),
            Ok(false)
        );
    }

    #[test]
    fn request_guard_ro_creates_nothing_and_flock_is_single_instance() {
        let dir = std::env::temp_dir().join(format!(
            "afdesk-guard-ut-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let common = dir.join(".git");
        fs::create_dir_all(&common).unwrap();

        // Read-only check on clean repo MUST NOT create `<common>/agent-flow` or `requests.guard.lock` (#125 #8).
        assert!(!request_guard_is_valid(&common));
        assert!(!common.join("agent-flow").exists());

        // Acquire single-instance `requests.guard.lock` + write `requests.guard.pid`.
        let (dir_fd, lock_file) = open_guard_lock_file(&common).unwrap();
        lock_file.try_lock().unwrap();
        let pid = std::process::id();
        let meta = LockOwner {
            pid,
            start_time: af_sandbox::supervise::start_time_of(pid).unwrap_or(0),
            verb: "request-guard".to_owned(),
            since_boottime_ns: boottime_ns(),
            boot_id: current_boot_id(),
        };
        write_owner_atomic_in_dir(&dir_fd, REQUESTS_GUARD_PID, &meta).unwrap();

        // A second open cannot acquire the flock (single instance enforced).
        let (_dir_fd2, lock_file2) = open_guard_lock_file(&common).unwrap();
        assert!(matches!(
            lock_file2.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));

        // Double-fork spawn_detached spawns cleanly and leaves zero zombie child in our process.
        let marker = dir.join("detached-ok");
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", &format!("touch {}", marker.display())]);
        af_sandbox::spawn_detached(&mut cmd).unwrap();
        let dl = Instant::now() + Duration::from_secs(5);
        while Instant::now() < dl && !marker.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(marker.exists(), "double-forked detached child did not run");

        drop(lock_file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn has_live_run_for_origin_catches_legacy_origin_after_completed_control_request() {
        let dir = std::env::temp_dir().join(format!(
            "afdesk-origin-ut-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let common = dir.join(".git");
        fs::create_dir_all(&common).unwrap();

        let lock = TimedLock::acquire(
            &control_lock_path(&common),
            "test",
            Duration::from_secs(5),
            HolderKillPolicy::Never,
        )
        .unwrap();
        append_under_lock(
            &common,
            &lock,
            "start.requested",
            json!({
                "request_id": "0196f3a0-1111-7222-8333-444444444441",
                "origin": "card:x",
                "run": "0196f3a0-1111-7222-8333-999999999991",
                "by": "human"
            }),
        )
        .unwrap();
        let ctl_state = append_under_lock(
            &common,
            &lock,
            "start.cancelled",
            json!({
                "request_id": "0196f3a0-1111-7222-8333-444444444441",
                "cause": "user",
                "by": "human"
            }),
        )
        .unwrap();
        drop(lock);

        assert!(!has_live_run_for_origin(
            &common, &ctl_state, "card:x", None
        ));

        // Legacy `--origin`-only live run in `runs/` (not in `control.jsonl`).
        let legacy_run = "0196f3a0-1111-7222-8333-888888888888";
        let run_dir = common.join("agent-flow").join("runs").join(legacy_run);
        fs::create_dir_all(&run_dir).unwrap();
        let unsealed = json!({
            "schema": 1,
            "run": legacy_run,
            "ts": "2026-01-01T00:00:00Z",
            "actor": {"kind": "human"},
            "type": "run.created",
            "payload": {
                "kit_version": "2.0.0-alpha.0",
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"},
                "origin": "card:x"
            }
        });
        let sealed =
            af_core::ledger::seal_genesis(legacy_run, unsealed.as_object().unwrap().clone())
                .unwrap();
        fs::write(run_dir.join("ledger.jsonl"), sealed).unwrap();

        assert!(
            has_live_run_for_origin(&common, &ctl_state, "card:x", None),
            "legacy --origin-only live run MUST be detected even when control.jsonl has history for card:x"
        );
        let _ = fs::remove_dir_all(&dir);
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
