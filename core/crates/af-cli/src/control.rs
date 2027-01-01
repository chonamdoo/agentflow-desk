//! Repository control ledger (`<common>/agent-flow/control.jsonl`), inode-pinned
//! timed locks with FIFO-safe owner records & `/proc/locks` holder termination
//! (CONTRACTS.md §2.2, §3.4, §3.5, §4.6, §6.5, §6.6), single-instance detached
//! request guard, and minimal K7 board query stub.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_core::ledger::{GENESIS, canonical, find_line_end, sha256_hex};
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
#[cfg(any(target_os = "linux", target_os = "macos"))]
const GUARD_MAX_AGE_NS: u64 = 150 * 1_000_000_000;
const GUARD_LOOP_MAX_SECS: u64 = 120;
const MAX_OWNER_BYTES: u64 = 64 * 1024;
pub const MAX_PINNED_BINARY_BYTES: u64 = 512 * 1024 * 1024;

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

/// A recorded provider id. Whether the provider can start a run is decided
/// at `start`; a later switch of a provider never damages an existing ledger.
pub fn valid_provider_id(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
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
pub struct StartCheckout {
    pub path: PathBuf,
    pub registration: af_boundary::repo::Registration,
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
    #[serde(skip)]
    pub scope_delegated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_checkout: Option<Box<StartCheckout>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_args: Option<Vec<String>>,
    pub by: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartScopePin {
    schema: u32,
    request_id: String,
    run: String,
    scope_root: String,
    delegated: bool,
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
pub struct HostClaimed {
    pub origin: String,
    pub host: String,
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HoldSet {
    pub r#gen: u64,
    pub mode: String,
    pub by: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HoldCleared {
    pub r#gen: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlPayload {
    ControlCreated(ControlCreated),
    StartRequested(StartRequested),
    StartCancelled(StartCancelled),
    HostClaimed(HostClaimed),
    PrOpened(PrOpened),
    PrMerged(PrMerged),
    HoldSet(HoldSet),
    HoldCleared(HoldCleared),
    ProjectAdded { id: String, path: PathBuf },
    ProjectRemoved { id: String },
    GlobalRecord,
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
    latest_request_ids_by_origin: BTreeMap<String, String>,
    request_ids_by_run: BTreeMap<String, Vec<String>>,
    start_scope_roots: BTreeSet<String>,
    pub cancelled_by_id: BTreeMap<String, StartCancelled>,
    pub host_claims_by_origin: BTreeMap<String, String>,
    pub prs_by_run: BTreeMap<String, PrOpened>,
    pub pr_opened_ts_by_run: BTreeMap<String, String>,
    pub merged_prs_by_run: BTreeMap<String, PrMerged>,
    pub active_hold: Option<HoldSet>,
    pub latest_hold_gen: u64,
}

impl ControlState {
    pub fn is_held(&self) -> bool {
        self.active_hold.is_some()
    }

    pub fn active_hold(&self) -> Option<&HoldSet> {
        self.active_hold.as_ref()
    }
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
        let id = self.latest_request_ids_by_origin.get(origin)?;
        self.requests_by_id.get(id)
    }

    pub fn host_for_origin(&self, origin: &str) -> Option<&str> {
        self.host_claims_by_origin
            .get(origin)
            .map(String::as_str)
            .or_else(|| self.latest_request_for_origin(origin)?.host.as_deref())
    }

    /// Find the `start.requested` entry whose allocated `run` equals `run`.
    pub fn request_for_run(&self, run: &str) -> Option<&StartRequested> {
        let id = self.request_ids_by_run.get(run)?.last()?;
        self.requests_by_id.get(id)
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
    parse_scoped_control_bytes(bytes, "repo")
}

fn parse_scoped_control_bytes(bytes: &[u8], scope: &str) -> Result<ControlState, ControlError> {
    let mut state = parse_scoped_control_records(bytes, scope, None)?;
    state.raw_bytes = bytes.to_vec();
    Ok(state)
}

fn parse_control_records(
    bytes: &[u8],
    deadline: Option<Instant>,
) -> Result<ControlState, ControlError> {
    parse_scoped_control_records(bytes, "repo", deadline)
}

fn parse_scoped_control_records(
    bytes: &[u8],
    scope: &str,
    deadline: Option<Instant>,
) -> Result<ControlState, ControlError> {
    check_deadline(deadline).map_err(ControlError::Io)?;
    if bytes.is_empty() {
        return Err(ControlError::Corrupt("control ledger is empty".to_owned()));
    }
    if !bytes.ends_with(b"\n") {
        return Err(ControlError::Corrupt(
            "control ledger is missing trailing newline".to_owned(),
        ));
    }
    let mut state = ControlState::default();
    let mut expected_prev = GENESIS.to_owned();

    let mut lineno = 0;
    let mut rest = bytes;
    while !rest.is_empty() {
        let end = find_line_end(rest, || check_deadline(deadline))
            .map_err(ControlError::Io)?
            .ok_or_else(|| {
                ControlError::Corrupt("control ledger is missing trailing newline".to_owned())
            })?;
        let (raw_line, next) = rest.split_at(end);
        rest = &next[1..];
        lineno += 1;
        let expected_seq = lineno as u64;
        if raw_line.is_empty() {
            return Err(ControlError::Corrupt(format!("line {lineno}: empty line")));
        }
        let value: Value = serde_json::from_slice(raw_line)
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

        let invalid_project =
            || ControlError::Corrupt(format!("line {lineno}: invalid {kind} payload"));
        let project_id = || {
            payload_val["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .ok_or_else(invalid_project)
        };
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
                if p.scope != scope {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: unexpected control scope {:?}",
                        p.scope
                    )));
                }
                ControlPayload::ControlCreated(p)
            }
            "project.added" if scope == "global" => {
                let id = project_id()?;
                let path = payload_val["path"]
                    .as_str()
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .ok_or_else(invalid_project)?;
                ControlPayload::ProjectAdded { id, path }
            }
            "project.removed" if scope == "global" => {
                ControlPayload::ProjectRemoved { id: project_id()? }
            }
            "project.config" | "hold.set" | "hold.drained" | "hold.cleared"
                if scope == "global" && payload_val.is_object() =>
            {
                ControlPayload::GlobalRecord
            }
            _ if scope == "global" => {
                return Err(ControlError::Corrupt(format!(
                    "line {lineno}: unexpected global control record type {kind:?}"
                )));
            }
            "start.requested" => {
                let mut p: StartRequested = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if let Some(value) = obj.get("scope_delegated") {
                    p.scope_delegated = Some(
                        value
                            .as_bool()
                            .filter(|_| p.scope_root.is_some())
                            .ok_or_else(|| {
                                ControlError::Corrupt(format!(
                                    "line {lineno}: invalid scope_delegated"
                                ))
                            })?,
                    );
                }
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
                    && !valid_provider_id(prov)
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
                state
                    .request_ids_by_run
                    .entry(p.run.clone())
                    .or_default()
                    .push(p.request_id.clone());
                if let Some(root) = &p.scope_root {
                    state.start_scope_roots.insert(root.clone());
                }
                state.request_order.push(p.request_id.clone());
                state
                    .latest_request_ids_by_origin
                    .insert(p.origin.clone(), p.request_id.clone());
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
                if !matches!(p.cause.as_str(), "user" | "hold") && !p.cause.starts_with("refused:")
                {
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
            "host.claimed" => {
                let p: HostClaimed = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if !valid_origin(&p.origin) || p.host.is_empty() {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid host.claimed origin/host"
                    )));
                }
                state
                    .host_claims_by_origin
                    .insert(p.origin.clone(), p.host.clone());
                ControlPayload::HostClaimed(p)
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
                state
                    .pr_opened_ts_by_run
                    .insert(p.run.clone(), ts.to_owned());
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
            "hold.set" => {
                let p: HoldSet = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                let expected_gen = state.latest_hold_gen.checked_add(1);
                if expected_gen != Some(p.r#gen) {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: hold.set gen {} must equal {}",
                        p.r#gen,
                        expected_gen.unwrap_or(u64::MAX)
                    )));
                }
                if p.mode != "pause" && p.mode != "cancel" {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid hold.set mode {:?}",
                        p.mode
                    )));
                }
                if p.by.is_empty() {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: empty hold.set by"
                    )));
                }
                state.active_hold = Some(p.clone());
                state.latest_hold_gen = p.r#gen;
                ControlPayload::HoldSet(p)
            }
            "hold.cleared" => {
                let p: HoldCleared = serde_json::from_value(payload_val.clone())
                    .map_err(|e| ControlError::Corrupt(format!("line {lineno}: {e}")))?;
                if p.r#gen == 0 {
                    return Err(ControlError::Corrupt(format!(
                        "line {lineno}: invalid hold.cleared gen 0"
                    )));
                }
                if state.active_hold.as_ref().map(|h| h.r#gen) == Some(p.r#gen) {
                    state.active_hold = None;
                }
                ControlPayload::HoldCleared(p)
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
    check_deadline(deadline).map_err(ControlError::Io)?;
    Ok(state)
}

/// Read and verify `<common>/agent-flow/control.jsonl` without following symlinks or blocking on FIFOs.
/// Returns `Ok(None)` if the file does not exist yet.
pub fn read(common: &Path) -> Result<Option<ControlState>, ControlError> {
    let state = read_control_records(common)?;
    if state.is_some() && crate::seams::fault_quiet("ledger.corrupt_on_read").is_err() {
        return Err(ControlError::Corrupt(
            "injected ledger.corrupt_on_read".to_owned(),
        ));
    }
    Ok(state)
}

pub(crate) fn read_control_records(common: &Path) -> Result<Option<ControlState>, ControlError> {
    read_control(common, None)
}

pub(crate) fn read_until(
    common: &Path,
    deadline: Instant,
) -> Result<Option<ControlState>, ControlError> {
    let state = read_control(common, Some(deadline))?;
    if state.is_some() && crate::seams::fault_quiet("ledger.corrupt_on_read").is_err() {
        return Err(ControlError::Corrupt(
            "injected ledger.corrupt_on_read".to_owned(),
        ));
    }
    Ok(state)
}

fn read_control(
    common: &Path,
    deadline: Option<Instant>,
) -> Result<Option<ControlState>, ControlError> {
    check_deadline(deadline).map_err(ControlError::Io)?;
    let dir_fd = match open_runtime_dir_fd(common, false) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ControlError::Io(e)),
    };
    let Some(bytes) = read_control_file_until(&dir_fd, deadline)? else {
        return Ok(None);
    };
    let mut state = parse_control_records(&bytes, deadline)?;
    state.raw_bytes = bytes;
    Ok(Some(state))
}

fn read_control_file_until(
    dir_fd: &OwnedFd,
    deadline: Option<Instant>,
) -> Result<Option<Vec<u8>>, ControlError> {
    let fd = match openat(
        dir_fd,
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
    let bytes = read_ledger_bytes(File::from(fd), deadline).map_err(ControlError::Io)?;
    Ok(Some(bytes))
}

pub fn check_held(common: &Path) -> Result<Option<HoldSet>, ControlError> {
    let ctl = read(common)?;
    Ok(ctl.and_then(|c| c.active_hold))
}

fn check_deadline(deadline: Option<Instant>) -> io::Result<()> {
    if deadline.is_some_and(|dl| Instant::now() >= dl) {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "timeout"));
    }
    Ok(())
}

fn read_ledger_bytes(mut file: File, deadline: Option<Instant>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if deadline.is_none() {
        file.read_to_end(&mut bytes)?;
        return Ok(bytes);
    }
    let mut chunk = [0; 8192];
    loop {
        check_deadline(deadline)?;
        match file.read(&mut chunk) {
            Ok(0) => return Ok(bytes),
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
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

pub(crate) fn sync_control_dir(common: &Path) -> io::Result<()> {
    let dir_fd = open_runtime_dir_fd(common, false)?;
    fsync(&dir_fd).map_err(io::Error::from)
}

pub(crate) fn seal_control_line(
    seq: u64,
    prev_hash: &str,
    kind: &str,
    payload: Value,
) -> (Vec<u8>, String) {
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

fn write_control_atomic(
    dir_fd: &OwnedFd,
    name: &str,
    bytes: &[u8],
    replace: bool,
    before_rename: impl FnOnce() -> io::Result<()>,
    after_rename: impl FnOnce(bool),
) -> io::Result<()> {
    let mut before = Some(before_rename);
    let mut after = Some(after_rename);
    write_control_atomic_inner(
        dir_fd,
        name,
        bytes,
        replace,
        &mut || match before.take() {
            Some(f) => f(),
            None => Ok(()),
        },
        &mut |committed| {
            if let Some(f) = after.take() {
                f(committed);
            }
        },
    )
}

fn write_control_atomic_inner(
    dir_fd: &OwnedFd,
    name: &str,
    bytes: &[u8],
    replace: bool,
    before_rename: &mut dyn FnMut() -> io::Result<()>,
    after_rename: &mut dyn FnMut(bool),
) -> io::Result<()> {
    let pid = std::process::id();
    let (tmp_name, tmp_fd) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".{name}.tmp-{pid}-{n}");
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
        before_rename()?;
        let committed = if replace {
            renameat(dir_fd, &tmp_name, dir_fd, name)
        } else {
            let res = linkat(dir_fd, &tmp_name, dir_fd, name, AtFlags::empty());
            if res.is_ok() {
                let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
            }
            res
        };
        after_rename(committed.is_ok());
        committed.map_err(io::Error::from)?;
        fsync(dir_fd).map_err(io::Error::from)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    }
    write_res
}

fn start_scope_pin_name(request_id: &str, run: &str) -> io::Result<String> {
    let id = canonicalize_uuid(request_id)
        .ok_or_else(|| io::Error::other("invalid start scope request id"))?;
    if !crate::is_uuidv7(run) {
        return Err(io::Error::other("invalid start scope run id"));
    }
    Ok(format!("start-{id}-{run}.scope.json"))
}

fn open_start_scope_dir(common: &Path) -> io::Result<OwnedFd> {
    let dir = open_runtime_dir_fd(common, false)?;
    let st = fstat(&dir)?;
    if st.st_uid != rustix::process::geteuid().as_raw() || st.st_mode & 0o022 != 0 {
        return Err(io::Error::other(
            "invalid start scope pin directory ownership",
        ));
    }
    Ok(dir)
}

pub(crate) fn pin_start_scope(
    common: &Path,
    _lock: &TimedLock,
    request_id: &str,
    run: &str,
    scope_root: &str,
    delegated: bool,
) -> io::Result<()> {
    let name = start_scope_pin_name(request_id, run)?;
    let pin = StartScopePin {
        schema: 1,
        request_id: request_id.to_owned(),
        run: run.to_owned(),
        scope_root: scope_root.to_owned(),
        delegated,
    };
    let mut bytes = serde_json::to_vec(&pin).map_err(io::Error::other)?;
    bytes.push(b'\n');
    write_control_atomic(
        &open_start_scope_dir(common)?,
        &name,
        &bytes,
        false,
        || Ok(()),
        |_| {},
    )
}

pub(crate) fn read_start_scope_pin(
    common: &Path,
    request: &StartRequested,
) -> io::Result<Option<bool>> {
    let dir = open_start_scope_dir(common)?;
    let fd = match openat(
        &dir,
        start_scope_pin_name(&request.request_id, &request.run)?,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let st = fstat(&fd)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file()
        || st.st_uid != rustix::process::geteuid().as_raw()
        || st.st_mode & 0o022 != 0
        || st.st_nlink != 1
        || st.st_size > 8192
    {
        return Err(io::Error::other("invalid start scope pin file"));
    }
    let mut bytes = Vec::new();
    File::from(fd).take(8193).read_to_end(&mut bytes)?;
    let pin: StartScopePin = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if bytes.len() > 8192
        || pin.schema != 1
        || pin.request_id != request.request_id
        || pin.run != request.run
        || Some(pin.scope_root.as_str()) != request.scope_root.as_deref()
    {
        return Err(io::Error::other(
            "start scope pin does not match the recorded request",
        ));
    }
    Ok(Some(pin.delegated))
}

/// Append one record to `<common>/agent-flow/control.jsonl` atomically.
/// Caller MUST hold `control.lock`. Initializes `control.created` when absent.
pub fn append_under_lock(
    common: &Path,
    lock: &TimedLock,
    kind: &str,
    payload: Value,
) -> Result<ControlState, ControlError> {
    append_under_lock_observing_rename(common, lock, kind, payload, || Ok(()), |_| {})
}

pub(crate) fn append_under_lock_observing_rename(
    common: &Path,
    lock: &TimedLock,
    kind: &str,
    payload: Value,
    before_rename: impl FnOnce() -> io::Result<()>,
    after_rename: impl FnOnce(bool),
) -> Result<ControlState, ControlError> {
    let mut before = Some(before_rename);
    let mut after = Some(after_rename);
    append_under_lock_observing_rename_inner(
        common,
        lock,
        kind,
        payload,
        &mut || match before.take() {
            Some(f) => f(),
            None => Ok(()),
        },
        &mut |committed| {
            if let Some(f) = after.take() {
                f(committed);
            }
        },
    )
}

fn append_under_lock_observing_rename_inner(
    common: &Path,
    _lock: &TimedLock,
    kind: &str,
    payload: Value,
    before_rename: &mut dyn FnMut() -> io::Result<()>,
    after_rename: &mut dyn FnMut(bool),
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
    write_control_atomic_inner(
        &dir_fd,
        CONTROL_LEDGER,
        &out,
        true,
        before_rename,
        after_rename,
    )
    .map_err(ControlError::Io)?;
    Ok(parsed)
}

#[cfg(feature = "test-seams")]
pub fn set_repo_hold_for_test(words: &[&str]) -> crate::Outcome {
    if !matches!(words, ["pause" | "cancel" | "clear"]) {
        return Err(("expected pause, cancel or clear".to_owned(), 2));
    }
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let lock = TimedLock::acquire(
        &control_lock_path(&common),
        "set-repo-hold-test",
        Duration::from_secs(DEFAULT_LOCK_SECS),
        HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("cannot acquire control.lock: {e}"), 3))?;
    let state = read(&common)
        .map_err(|e| (format!("read control ledger: {e}"), 1))?
        .unwrap_or_default();
    let (kind, payload) = if words == ["clear"] {
        let Some(hold) = state.active_hold else {
            return Ok((String::new(), 0));
        };
        ("hold.cleared", json!({"gen": hold.r#gen}))
    } else {
        let generation = state
            .latest_hold_gen
            .checked_add(1)
            .ok_or_else(|| ("hold generation overflow".to_owned(), 1))?;
        (
            "hold.set",
            json!({"gen": generation, "mode": words[0], "by": "human"}),
        )
    };
    append_under_lock(&common, &lock, kind, payload)
        .map_err(|e| (format!("append {kind}: {e}"), 1))?;
    Ok((String::new(), 0))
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

#[inline]
fn stat_dev_u64(st: &rustix::fs::Stat) -> u64 {
    #[cfg(target_os = "macos")]
    {
        u64::from(st.st_dev.cast_unsigned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        st.st_dev
    }
}

pub struct TimedLock {
    _file: File,
    dir_fd: OwnedFd,
    lock_name: String,
    anchor_name: String,
    owner_name: String,
    held_dev: u64,
    held_ino: u64,
}

impl TimedLock {
    /// Directory fd pinned at acquisition time (`#69` M7).
    pub fn dir_fd(&self) -> &OwnedFd {
        &self.dir_fd
    }

    /// Re-verify that both `<lock>` and `<lock>.anchor` still refer to the inode locked (`#69` M7).
    pub fn verify_lock_inode(&self) -> io::Result<()> {
        let same = |name: &str| {
            statat(&self.dir_fd, name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|now| stat_dev_u64(&now) == self.held_dev && now.st_ino == self.held_ino)
        };
        if same(&self.lock_name) && same(&self.anchor_name) {
            Ok(())
        } else {
            Err(lock_replaced(&self.lock_name, "was replaced while held"))
        }
    }
}

impl Drop for TimedLock {
    fn drop(&mut self) {
        let _ = unlinkat(&self.dir_fd, &self.owner_name, AtFlags::empty());
        let _ = self._file.unlock();
    }
}

#[cfg(test)]
fn owner_path_for(lock_path: &Path) -> PathBuf {
    let mut os = lock_path.as_os_str().to_os_string();
    os.push(".owner");
    PathBuf::from(os)
}

pub fn current_boot_id() -> String {
    if let Some(simulated) = crate::seams::test_boot_id() {
        return simulated;
    }
    #[cfg(target_os = "macos")]
    {
        af_sandbox::epoch::current()
            .map(|e| e.to_string())
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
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
    #[cfg(target_os = "macos")]
    {
        let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
        let nsec = u64::try_from(ts.tv_nsec).unwrap_or(0);
        secs.saturating_mul(1_000_000_000).saturating_add(nsec)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        0
    }
}

fn owner_start_time(pid: u32) -> u64 {
    let st = af_sandbox::supervise::start_time_of(pid).unwrap_or(0);
    #[cfg(feature = "test-seams")]
    if st > 0
        && let Ok(raw) = std::env::var("AF_TEST_STALE_OWNER_START_DELTA")
        && let Ok(delta) = raw.trim().parse::<u64>()
        && delta > 0
    {
        return st.wrapping_add(delta).max(1);
    }
    st
}

/// FIFO-safe, non-blocking, symlink-refusing read of a JSON `LockOwner` inside `dir_fd` (#114 #7).
pub(crate) fn read_owner_in_dir(dir_fd: &OwnedFd, owner_name: &str) -> Option<LockOwner> {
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
        let candidate = format!(".{owner_name}.tmp-{pid}-{}-{n}", owner.start_time);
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

/// Holder identity combining `/proc/locks` PID, `/proc/<pid>/stat` start_time, and verified
/// `.owner` acquisition timestamp (`since_boottime_ns`) so release+reacquire by the same PID
/// is detected cleanly (CONTRACTS.md §6.5, `#51` M2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HolderEvidence {
    pub(crate) pid: u32,
    pub(crate) start_time: Option<u64>,
    pub(crate) owner_since_ns: Option<u64>,
}

fn verified_owner_since_ns(
    owner: Option<&LockOwner>,
    pid: u32,
    start_time: Option<u64>,
) -> Option<u64> {
    let o = owner?;
    let st = start_time?;
    let boot = current_boot_id();
    if st > 0
        && !boot.is_empty()
        && o.boot_id == boot
        && o.pid == pid
        && o.start_time == st
        && o.since_boottime_ns > 0
    {
        Some(o.since_boottime_ns)
    } else {
        None
    }
}

/// Find the PID holding an `FLOCK` on `(major, minor, ino)` from `/proc/locks`
/// (reusing numeric `flock_holder_pids_checked` per CONTRACTS.md §6.5).
#[cfg(target_os = "linux")]
fn flock_holder_pid(major: u32, minor: u32, ino: u64) -> io::Result<Option<u32>> {
    let self_pid = std::process::id();
    Ok(flock_holder_pids_checked(major, minor, ino)?
        .into_iter()
        .find(|&pid| pid != self_pid))
}

#[cfg(target_os = "linux")]
fn recorded_grade_c_run_lock_holder(
    owner_ref: Option<OwnerRef<'_>>,
    owner: Option<&LockOwner>,
) -> Option<HolderEvidence> {
    let Some(OwnerRef::DirFd(dir, "ledger.lock.owner")) = owner_ref else {
        return None;
    };
    let owner = owner?;
    if owner.pid <= 1 || owner.pid == std::process::id() {
        return None;
    }
    let start_time = af_sandbox::supervise::start_time_of(owner.pid);
    let since = verified_owner_since_ns(Some(owner), owner.pid, start_time)?;
    let cfg = af_sandbox::cgroup::read_scope_json_in_dir(dir, true).ok()??;
    (cfg.grade == af_sandbox::cgroup::GRADE_C
        && af_sandbox::supervise::still_running(owner.pid, owner.start_time))
    .then_some(HolderEvidence {
        pid: owner.pid,
        start_time,
        owner_since_ns: Some(since),
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone, Copy)]
enum OwnerRef<'a> {
    DirFd(&'a OwnedFd, &'a str),
    Path(&'a Path),
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl OwnerRef<'_> {
    fn read(self) -> Option<LockOwner> {
        match self {
            OwnerRef::DirFd(dir_fd, owner_name) => read_owner_in_dir(dir_fd, owner_name),
            OwnerRef::Path(lock_path) => read_owner(lock_path),
        }
    }
}

/// Terminate the lock holder identified via `/proc/locks` using `pidfd_open` +
/// `/proc/locks` + `.owner` re-verification + `pidfd_send_signal(SIGKILL)` + bounded
/// `pidfd` poll (CONTRACTS.md §6.5).
///
/// - If `expected_holder` is `Some`, a holder change or `.owner` re-acquisition mismatch
///   before `SIGKILL` returns `Ok(false)` so the caller restarts its wait for the new holder.
/// - If `expected_holder` is `None` and the Step 4 `/proc/locks` re-check sees a different
///   live holder, loops back to Step 1 (`fstat`) cleanly within `deadline`.
/// - If `frozen_lock_path` is `Some`, requires `pid_in_frozen_scope` in both Step 2 & Step 4.
#[cfg(any(target_os = "linux", test))]
fn step4_owner_changed(expected_since_ns: Option<u64>, recheck_since: Option<u64>) -> bool {
    expected_since_ns.is_some_and(|exp_s| recheck_since != Some(exp_s))
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn kill_lock_holder(
    lock_file: &File,
    owner_ref: Option<OwnerRef<'_>>,
    expected_holder: Option<HolderEvidence>,
    require_owner_match: bool,
    min_owner_age_ns: Option<u64>,
    require_stopped: bool,
    frozen_lock_path: Option<&Path>,
    invalid_guard_run_dir: Option<&Path>,
    deadline: Instant,
) -> Result<bool, LockError> {
    kill_lock_holder_with_policy(
        lock_file,
        owner_ref,
        expected_holder,
        require_owner_match,
        min_owner_age_ns,
        require_stopped,
        frozen_lock_path,
        invalid_guard_run_dir,
        false,
        deadline,
    )
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn kill_lock_holder_with_policy(
    lock_file: &File,
    owner_ref: Option<OwnerRef<'_>>,
    expected_holder: Option<HolderEvidence>,
    require_owner_match: bool,
    min_owner_age_ns: Option<u64>,
    require_stopped: bool,
    frozen_lock_path: Option<&Path>,
    invalid_guard_run_dir: Option<&Path>,
    preserve_live_abort: bool,
    deadline: Instant,
) -> Result<bool, LockError> {
    if crate::seams::disabled("lock_evidence") {
        return Ok(false);
    }
    for _ in 0..8 {
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let Ok(st) = fstat(lock_file) else {
            return Ok(false);
        };
        let major = rustix::fs::major(st.st_dev);
        let minor = rustix::fs::minor(st.st_dev);
        let ino = st.st_ino;
        let owner = owner_ref.and_then(OwnerRef::read);
        let read_holder = || match invalid_guard_run_dir {
            Some(dir) => run_guard_flock_holders(dir, lock_file, GuardRecordFallback::Probe)
                .map(|holders| holders.into_iter().find(|&pid| pid != std::process::id())),
            None => flock_holder_pid(major, minor, ino),
        };
        let (pid, recorded_holder) = match read_holder() {
            Ok(pid) => (pid, None),
            Err(_) => {
                let holder = recorded_grade_c_run_lock_holder(owner_ref, owner.as_ref());
                (holder.map(|h| h.pid), holder)
            }
        };
        let Some(pid_raw) = pid else {
            return Ok(false);
        };
        let live_start_time = af_sandbox::supervise::start_time_of(pid_raw);
        let live_since_ns = verified_owner_since_ns(owner.as_ref(), pid_raw, live_start_time);
        let expected_since_ns = expected_holder
            .and_then(|exp| exp.owner_since_ns)
            .or(live_since_ns);
        if let Some(exp) = expected_holder {
            if pid_raw != exp.pid || live_start_time.is_none() {
                return Ok(false);
            }
            if let Some(st_val) = exp.start_time
                && live_start_time != Some(st_val)
            {
                return Ok(false);
            }
            if exp.owner_since_ns.is_some() && live_since_ns != exp.owner_since_ns {
                return Ok(false);
            }
        }
        let boot = current_boot_id();
        let owner_matches = owner.as_ref().is_some_and(|o| {
            !boot.is_empty()
                && o.boot_id == boot
                && o.pid == pid_raw
                && live_start_time == Some(o.start_time)
        });
        if require_owner_match && !owner_matches {
            return Ok(false);
        }
        if let Some(min_ns) = min_owner_age_ns {
            let Some(o) = owner.as_ref() else {
                return Ok(false);
            };
            if !owner_matches
                || o.since_boottime_ns == 0
                || boottime_ns().saturating_sub(o.since_boottime_ns) < min_ns
            {
                return Ok(false);
            }
        }
        if require_stopped
            && (expected_holder
                .and_then(|holder| holder.start_time)
                .is_none_or(|start| start == 0)
                || !pid_is_stopped(pid_raw))
        {
            return Ok(false);
        }
        if preserve_live_abort && is_live_abort_holder(pid_raw, live_start_time, owner.as_ref()) {
            return Ok(false);
        }
        if let Some(lp) = frozen_lock_path
            && !pid_in_frozen_scope(pid_raw, lp)
        {
            return Ok(false);
        }
        let Some(pid) = rustix::process::Pid::from_raw(pid_raw as i32) else {
            return Ok(false);
        };
        let Ok(pidfd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
        else {
            return Ok(false);
        };
        if let Err((msg, _)) = crate::seams::fault("holder.pidfd_opened") {
            return Err(LockError::Io(io::Error::other(msg)));
        }
        // Step 4: re-verify deadline, lock name/anchor inode, `/proc/locks` holder PID,
        // `start_time`, verified `.owner` acquisition stamp (`Some -> None` included!),
        // frozen scope, and guard invalidity right before SIGKILL (`#69` B4, `#70` M3).
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let lock_still_pinned = match owner_ref {
            Some(OwnerRef::DirFd(dir_fd, owner_name)) => {
                let Some(lock_name) = owner_name.strip_suffix(".owner") else {
                    return Ok(false);
                };
                let anchor_name = format!("{lock_name}.anchor");
                let same_fd_inode = |name: &str| {
                    statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW)
                        .is_ok_and(|now| now.st_dev == st.st_dev && now.st_ino == st.st_ino)
                };
                same_fd_inode(lock_name)
                    && (statat(dir_fd, anchor_name.as_str(), AtFlags::SYMLINK_NOFOLLOW).err()
                        == Some(rustix::io::Errno::NOENT)
                        || same_fd_inode(&anchor_name))
            }
            Some(OwnerRef::Path(lp)) => {
                let mut anchor = lp.as_os_str().to_os_string();
                anchor.push(".anchor");
                let anchor_p = PathBuf::from(anchor);
                let same_path_inode = |p: &Path| {
                    fs::symlink_metadata(p).is_ok_and(|m| {
                        use std::os::unix::fs::MetadataExt;
                        m.dev() == st.st_dev && m.ino() == st.st_ino
                    })
                };
                same_path_inode(lp)
                    && (!anchor_p.exists() && fs::symlink_metadata(&anchor_p).is_err()
                        || same_path_inode(&anchor_p))
            }
            None => invalid_guard_run_dir.is_none_or(|dir| {
                fs::symlink_metadata(dir.join("guard.lock")).is_ok_and(|meta| {
                    use std::os::unix::fs::MetadataExt;
                    (meta.dev(), meta.ino()) == (st.st_dev, st.st_ino)
                })
            }),
        };
        if !lock_still_pinned {
            return Ok(false);
        }
        if recorded_holder.is_some() {
            match lock_file.try_lock() {
                Ok(()) => {
                    lock_file.unlock().map_err(LockError::Io)?;
                    return Ok(false);
                }
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(LockError::Io(e)),
            }
        }
        let recheck_st = af_sandbox::supervise::start_time_of(pid_raw);
        let recheck_owner = owner_ref.and_then(OwnerRef::read);
        let recheck_pid = match read_holder() {
            Ok(pid) => pid,
            Err(_) => {
                let Some(old) = recorded_holder else {
                    return Ok(false);
                };
                let recheck = recorded_grade_c_run_lock_holder(owner_ref, recheck_owner.as_ref());
                if recheck != Some(old) {
                    return Ok(false);
                }
                recheck.map(|h| h.pid)
            }
        };
        let recheck_since = verified_owner_since_ns(recheck_owner.as_ref(), pid_raw, recheck_st);
        let changed = recheck_pid != Some(pid_raw)
            || (live_start_time.is_some() && recheck_st != live_start_time)
            || step4_owner_changed(expected_since_ns, recheck_since);
        if changed {
            if expected_holder.is_some()
                || recheck_pid.is_none()
                || (expected_since_ns.is_some() && recheck_since.is_none())
            {
                return Ok(false);
            }
            continue;
        }
        if require_stopped && !pid_is_stopped(pid_raw) {
            return Ok(false);
        }
        if preserve_live_abort && is_live_abort_holder(pid_raw, recheck_st, recheck_owner.as_ref())
        {
            return Ok(false);
        }
        if let Some(lp) = frozen_lock_path
            && !pid_in_frozen_scope(pid_raw, lp)
        {
            return Ok(false);
        }
        if let Some(gd) = invalid_guard_run_dir {
            let still_invalid = matches!(
                inspect_guard_lock_state(gd, GuardRecordFallback::Probe),
                GuardLockState::Invalid {
                    pid: p,
                    start_time: Some(s),
                } if p == pid_raw && live_start_time == Some(s)
            );
            if !still_invalid {
                return Ok(false);
            }
        }
        if preserve_live_abort
            && is_live_abort_holder(
                pid_raw,
                af_sandbox::supervise::start_time_of(pid_raw),
                owner_ref.and_then(|r| r.read()).as_ref(),
            )
        {
            return Ok(false);
        }
        if (require_stopped || require_owner_match)
            && (!process_has_exclusive_flock(pid_raw, major, minor, ino)
                || flock_holder_pid(major, minor, ino).ok().flatten() != Some(pid_raw)
                || af_sandbox::supervise::start_time_of(pid_raw) != live_start_time
                || (require_stopped && !pid_is_stopped(pid_raw)))
        {
            return Ok(false);
        }
        if Instant::now() >= deadline
            || rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::KILL).is_err()
        {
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
        return Ok(true);
    }
    Ok(false)
}

#[cfg(target_os = "macos")]
#[expect(clippy::too_many_arguments, reason = "matches Linux helper signature")]
fn kill_lock_holder_with_policy(
    lock_file: &File,
    owner_ref: Option<OwnerRef<'_>>,
    expected_holder: Option<HolderEvidence>,
    _require_owner_match: bool,
    min_owner_age_ns: Option<u64>,
    require_stopped: bool,
    frozen_lock_path: Option<&Path>,
    invalid_guard_run_dir: Option<&Path>,
    preserve_live_abort: bool,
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
    let target_pid: u32;
    let target_start_time: u64;
    if let Some(gd) = invalid_guard_run_dir {
        let Some(exp) = expected_holder else {
            return Ok(false);
        };
        let Some(exp_st) = exp.start_time.filter(|&s| s > 0) else {
            return Ok(false);
        };
        if exp.pid == 0 || exp.pid == std::process::id() {
            return Ok(false);
        }
        let still_invalid = matches!(
            inspect_guard_lock_state(gd, GuardRecordFallback::Probe),
            GuardLockState::Invalid {
                pid: p,
                start_time: Some(s),
            } if p == exp.pid && s == exp_st
        );
        if !still_invalid || !af_sandbox::supervise::still_running(exp.pid, exp_st) {
            return Ok(false);
        }
        target_pid = exp.pid;
        target_start_time = exp_st;
    } else {
        let Some(oref) = owner_ref else {
            return Ok(false);
        };
        let Some(owner) = oref.read() else {
            return Ok(false);
        };
        let boot = current_boot_id();
        if boot.is_empty()
            || owner.boot_id != boot
            || owner.pid == 0
            || owner.pid == std::process::id()
            || owner.start_time == 0
            || !af_sandbox::supervise::still_running(owner.pid, owner.start_time)
        {
            return Ok(false);
        }
        let owner_since = (owner.since_boottime_ns > 0).then_some(owner.since_boottime_ns);
        if let Some(exp) = expected_holder {
            if owner.pid != exp.pid {
                return Ok(false);
            }
            if let Some(st_val) = exp.start_time
                && owner.start_time != st_val
            {
                return Ok(false);
            }
            if exp.owner_since_ns.is_some() && owner_since != exp.owner_since_ns {
                return Ok(false);
            }
        }
        if let Some(min_ns) = min_owner_age_ns
            && (owner.since_boottime_ns == 0
                || boottime_ns().saturating_sub(owner.since_boottime_ns) < min_ns)
        {
            return Ok(false);
        }
        if require_stopped && !pid_is_stopped(owner.pid) {
            return Ok(false);
        }
        if preserve_live_abort
            && is_live_abort_holder(owner.pid, Some(owner.start_time), Some(&owner))
        {
            return Ok(false);
        }
        if let Some(lp) = frozen_lock_path
            && !pid_in_frozen_scope(owner.pid, lp)
        {
            return Ok(false);
        }
        target_pid = owner.pid;
        target_start_time = owner.start_time;
    }

    if let Err((msg, _)) = crate::seams::fault("holder.pidfd_opened") {
        return Err(LockError::Io(io::Error::other(msg)));
    }
    if Instant::now() >= deadline {
        return Ok(false);
    }
    let lock_still_pinned = match owner_ref {
        Some(OwnerRef::DirFd(dir_fd, owner_name)) => {
            let lock_name_opt = if owner_name == REQUESTS_GUARD_PID {
                Some(REQUESTS_GUARD_LOCK)
            } else {
                owner_name.strip_suffix(".owner")
            };
            let Some(lock_name) = lock_name_opt else {
                return Ok(false);
            };
            let anchor_name = format!("{lock_name}.anchor");
            let same_fd_inode = |name: &str| {
                statat(dir_fd, name, AtFlags::SYMLINK_NOFOLLOW)
                    .is_ok_and(|now| now.st_dev == st.st_dev && now.st_ino == st.st_ino)
            };
            same_fd_inode(lock_name)
                && (statat(dir_fd, anchor_name.as_str(), AtFlags::SYMLINK_NOFOLLOW).err()
                    == Some(rustix::io::Errno::NOENT)
                    || same_fd_inode(&anchor_name))
        }
        Some(OwnerRef::Path(lp)) => {
            let mut anchor = lp.as_os_str().to_os_string();
            anchor.push(".anchor");
            let anchor_p = PathBuf::from(anchor);
            let same_path_inode = |p: &Path| {
                fs::symlink_metadata(p).is_ok_and(|m| {
                    use std::os::unix::fs::MetadataExt;
                    m.dev() == stat_dev_u64(&st) && m.ino() == st.st_ino
                })
            };
            same_path_inode(lp)
                && (!anchor_p.exists() && fs::symlink_metadata(&anchor_p).is_err()
                    || same_path_inode(&anchor_p))
        }
        None => true,
    };
    if !lock_still_pinned {
        return Ok(false);
    }
    if let Some(gd) = invalid_guard_run_dir {
        let still_invalid = matches!(
            inspect_guard_lock_state(gd, GuardRecordFallback::Probe),
            GuardLockState::Invalid {
                pid: p,
                start_time: Some(s),
            } if p == target_pid && s == target_start_time
        );
        if !still_invalid || !af_sandbox::supervise::still_running(target_pid, target_start_time) {
            return Ok(false);
        }
    } else if let Some(oref) = owner_ref {
        let Some(recheck) = oref.read() else {
            return Ok(false);
        };
        let boot = current_boot_id();
        if boot.is_empty()
            || recheck.boot_id != boot
            || recheck.pid != target_pid
            || recheck.start_time != target_start_time
            || !af_sandbox::supervise::still_running(target_pid, target_start_time)
        {
            return Ok(false);
        }
        if preserve_live_abort
            && is_live_abort_holder(target_pid, Some(target_start_time), Some(&recheck))
        {
            return Ok(false);
        }
    } else {
        return Ok(false);
    }

    let Ok(raw_pid) = i32::try_from(target_pid) else {
        return Ok(false);
    };
    if af_sandbox::groups::signal_process_at_start(
        raw_pid,
        target_start_time,
        rustix::process::Signal::KILL,
    )
    .is_err()
    {
        return Ok(false);
    }
    let wait_until = Instant::now()
        + deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(2));
    while Instant::now() < wait_until {
        if !af_sandbox::supervise::still_running(target_pid, target_start_time) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(true)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[expect(clippy::too_many_arguments, reason = "fallback stub")]
fn kill_lock_holder_with_policy(
    _lock_file: &File,
    _owner_ref: Option<OwnerRef<'_>>,
    _expected_holder: Option<HolderEvidence>,
    _require_owner_match: bool,
    _min_owner_age_ns: Option<u64>,
    _require_stopped: bool,
    _frozen_lock_path: Option<&Path>,
    _invalid_guard_run_dir: Option<&Path>,
    _preserve_live_abort: bool,
    _deadline: Instant,
) -> Result<bool, LockError> {
    Ok(false)
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
fn kill_lock_holder(
    lock_file: &File,
    owner_ref: Option<OwnerRef<'_>>,
    expected_holder: Option<HolderEvidence>,
    require_owner_match: bool,
    min_owner_age_ns: Option<u64>,
    require_stopped: bool,
    frozen_lock_path: Option<&Path>,
    invalid_guard_run_dir: Option<&Path>,
    deadline: Instant,
) -> Result<bool, LockError> {
    kill_lock_holder_with_policy(
        lock_file,
        owner_ref,
        expected_holder,
        require_owner_match,
        min_owner_age_ns,
        require_stopped,
        frozen_lock_path,
        invalid_guard_run_dir,
        false,
        deadline,
    )
}

/// True if `pid` is currently inside the pinned `run-<run>` scope for `lock_path`'s run
/// AND `cgroup.events` contains `frozen 1` at `run-<run>` or a descendant inside it (CONTRACTS.md §6.5(d)).
#[cfg(target_os = "linux")]
pub(crate) fn pid_in_frozen_scope(pid: u32, lock_path: &Path) -> bool {
    let Some(run_dir) = lock_path.parent() else {
        return false;
    };
    let Some(run_id) = run_dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Ok(Some(root)) = af_sandbox::cgroup::Root::from_run(run_dir) else {
        return false;
    };
    af_sandbox::cgroup::pid_in_frozen_scope(&root, run_id, pid).unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub(crate) fn pid_in_frozen_scope(_pid: u32, _lock_path: &Path) -> bool {
    false
}

/// Read the current FLOCK holder evidence `(pid, start_time, verified owner_since_ns)`
/// on `lock_file` using `/proc/locks` and optional `(dir_fd, owner_name)`.
pub(crate) fn current_holder_evidence_in(
    lock_file: &File,
    dir_fd: Option<&OwnedFd>,
    owner_name: Option<&str>,
) -> Option<HolderEvidence> {
    #[cfg(target_os = "macos")]
    {
        let _ = lock_file;
        let (d, n) = dir_fd.zip(owner_name)?;
        let owner = read_owner_in_dir(d, n)?;
        let boot = current_boot_id();
        let self_pid = std::process::id();
        if boot.is_empty()
            || owner.boot_id != boot
            || owner.pid == 0
            || owner.pid == self_pid
            || owner.start_time == 0
            || !af_sandbox::supervise::still_running(owner.pid, owner.start_time)
        {
            return None;
        }
        Some(HolderEvidence {
            pid: owner.pid,
            start_time: Some(owner.start_time),
            owner_since_ns: verified_owner_since_ns(
                Some(&owner),
                owner.pid,
                Some(owner.start_time),
            ),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let owner_ref = dir_fd.zip(owner_name).map(|(d, n)| OwnerRef::DirFd(d, n));
        let owner = owner_ref.and_then(OwnerRef::read);
        let holders = match lock_file_flock_holders_checked(lock_file) {
            Ok(holders) => holders,
            #[cfg(target_os = "linux")]
            Err(_) => return recorded_grade_c_run_lock_holder(owner_ref, owner.as_ref()),
            #[cfg(not(target_os = "linux"))]
            Err(_) => return None,
        };
        let self_pid = std::process::id();
        let pid = holders.into_iter().find(|&p| p != self_pid)?;
        let start_time = af_sandbox::supervise::start_time_of(pid);
        let owner_since_ns = verified_owner_since_ns(owner.as_ref(), pid, start_time);
        Some(HolderEvidence {
            pid,
            start_time,
            owner_since_ns,
        })
    }
}

/// Kill the current verified FLOCK holder of `lock_file` per CONTRACTS.md §6.5(a)(b)
/// (`fstat` -> `/proc/locks` -> `pidfd_open` -> re-check `/proc/locks` -> `SIGKILL` + 2s wait),
/// optionally pinned to `expected_holder`.
#[cfg(target_os = "linux")]
fn proc_cmdline_is_abort(pid: u32, expected_start_time: Option<u64>) -> bool {
    let Some(st_before) = expected_start_time.or_else(|| af_sandbox::supervise::start_time_of(pid))
    else {
        return false;
    };
    if st_before == 0 {
        return false;
    }
    let Ok(bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let mut args = bytes.split(|&b| b == 0);
    let Some(arg0) = args.next() else {
        return false;
    };
    let is_abort = !arg0.is_empty() && args.next() == Some(b"abort");
    if !is_abort {
        return false;
    }
    af_sandbox::supervise::start_time_of(pid) == Some(st_before)
}

#[cfg(target_os = "macos")]
fn proc_cmdline_is_abort(pid: u32, expected_start_time: Option<u64>) -> bool {
    let Some(st_before) = expected_start_time.or_else(|| af_sandbox::supervise::start_time_of(pid))
    else {
        return false;
    };
    if st_before == 0 {
        return false;
    }
    let Ok(raw_pid) = i32::try_from(pid) else {
        return false;
    };
    let Some((args, _)) = af_sandbox::groups::proc_args_and_env(raw_pid) else {
        return false;
    };
    let is_abort =
        args.first().is_some_and(|a| !a.is_empty()) && args.get(1).is_some_and(|a| a == "abort");
    if !is_abort {
        return false;
    }
    af_sandbox::supervise::start_time_of(pid) == Some(st_before)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn proc_cmdline_is_abort(_pid: u32, _expected_start_time: Option<u64>) -> bool {
    false
}

/// True when `pid` is a non-stopped `af abort` holder (checked via `.owner` OR `/proc/<pid>/cmdline`
/// so concurrent `abort` cannot be evicted during its pre-`.owner` window, `#83` M2, `#85` m6).
pub(crate) fn is_live_abort_holder(
    pid: u32,
    start_time: Option<u64>,
    owner: Option<&LockOwner>,
) -> bool {
    if pid_is_stopped(pid) {
        return false;
    }
    let owner_matches = owner.is_some_and(|o| {
        o.pid == pid && o.verb == "abort" && o.start_time > 0 && start_time == Some(o.start_time)
    });
    owner_matches || proc_cmdline_is_abort(pid, start_time)
}

pub(crate) fn kill_lock_holder_on_file_checked_in(
    lock_file: &File,
    dir_fd: Option<&OwnedFd>,
    owner_name: Option<&str>,
    expected_holder: Option<HolderEvidence>,
    deadline: Instant,
) -> io::Result<bool> {
    kill_lock_holder_on_file_inner(
        lock_file,
        dir_fd,
        owner_name,
        expected_holder,
        false,
        deadline,
    )
}

pub(crate) fn kill_stalled_scope_lock_holder(
    file: &File,
    dir: &OwnedFd,
    owner_name: &str,
    lock_path: &Path,
    deadline: Instant,
) -> io::Result<bool> {
    let Some(holder) = current_holder_evidence_in(file, Some(dir), Some(owner_name)) else {
        return Ok(false);
    };
    let stopped = pid_is_stopped(holder.pid);
    match kill_lock_holder(
        file,
        Some(OwnerRef::DirFd(dir, owner_name)),
        Some(holder),
        false,
        None,
        stopped,
        (!stopped).then_some(lock_path),
        None,
        deadline,
    ) {
        Ok(killed) => Ok(killed),
        Err(LockError::Io(e)) => Err(e),
        Err(e) => Err(io::Error::other(e.to_string())),
    }
}

pub(crate) fn kill_commit_gate_holder_checked_in(
    lock_file: &File,
    dir_fd: Option<&OwnedFd>,
    owner_name: Option<&str>,
    expected_holder: Option<HolderEvidence>,
    deadline: Instant,
) -> io::Result<bool> {
    kill_lock_holder_on_file_inner(
        lock_file,
        dir_fd,
        owner_name,
        expected_holder,
        true,
        deadline,
    )
}

fn kill_lock_holder_on_file_inner(
    lock_file: &File,
    dir_fd: Option<&OwnedFd>,
    owner_name: Option<&str>,
    expected_holder: Option<HolderEvidence>,
    preserve_live_abort: bool,
    deadline: Instant,
) -> io::Result<bool> {
    let owner_ref = dir_fd.zip(owner_name).map(|(d, n)| OwnerRef::DirFd(d, n));
    match kill_lock_holder_with_policy(
        lock_file,
        owner_ref,
        expected_holder,
        false,
        None,
        false,
        None,
        None,
        preserve_live_abort,
        deadline,
    ) {
        Ok(v) => Ok(v),
        Err(LockError::Io(e)) => Err(e),
        Err(e) => Err(io::Error::other(format!("{e}"))),
    }
}

/// Read `<lock>.owner` stale TTL (60s in production, scaled by `AF_TEST_LOCK_DEADLINE_S` in test builds).
fn owner_stale_ttl_ns() -> u64 {
    #[cfg(feature = "test-seams")]
    {
        crate::seams::owner_ttl_secs(60).saturating_mul(1_000_000_000)
    }
    #[cfg(not(feature = "test-seams"))]
    {
        60_000_000_000
    }
}

/// Kill a FLOCK holder ONLY when permitted by CONTRACTS.md §6.5(d) (holder is inside a frozen
/// scope) OR §6.5(c) (verified `.owner` match with `boot_id` + `start_time` AND age >= 60s).
/// Both checks use the unified 5-step `kill_lock_holder` sequence (`#51` M2).
pub(crate) fn kill_lock_holder_if_expired_or_frozen_in(
    lock_file: &File,
    dir_fd: Option<&OwnedFd>,
    owner_name: Option<&str>,
    lock_path: &Path,
    expected_holder: Option<HolderEvidence>,
    deadline: Instant,
) -> io::Result<bool> {
    // Fail-closed: require verified initial holder `(pid, Some(start_time > 0))` (#184 B1).
    let Some(exp) = expected_holder else {
        return Ok(false);
    };
    if exp.start_time.is_none_or(|s| s == 0) {
        return Ok(false);
    }
    let owner_ref = Some(match dir_fd.zip(owner_name) {
        Some((d, n)) => OwnerRef::DirFd(d, n),
        None => OwnerRef::Path(lock_path),
    });
    // §6.5(d): holder is confirmed inside this run's pinned kernel-frozen scope.
    if pid_in_frozen_scope(exp.pid, lock_path) {
        match kill_lock_holder(
            lock_file,
            owner_ref,
            Some(exp),
            false,
            None,
            false,
            Some(lock_path),
            None,
            deadline,
        ) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(LockError::Io(e)) => return Err(e),
            Err(e) => return Err(io::Error::other(format!("{e}"))),
        }
    }
    // §6.5(c): `.owner` matches `(pid, boot_id, start_time)` AND `since_boottime_ns > 0` AND age >= ttl.
    match kill_lock_holder(
        lock_file,
        owner_ref,
        Some(exp),
        true,
        Some(owner_stale_ttl_ns()),
        false,
        None,
        None,
        deadline,
    ) {
        Ok(v) => Ok(v),
        Err(LockError::Io(e)) => Err(e),
        Err(e) => Err(io::Error::other(format!("{e}"))),
    }
}

/// Kill an invalid guard holder matching exact `(pid, start_time)`, re-verifying invalid
/// state right before `pidfd_send_signal(SIGKILL)` (#189 B4).
pub(crate) fn kill_invalid_guard_holder(
    run_dir: &Path,
    lock_file: &File,
    expected_pid: u32,
    expected_start_time: u64,
    deadline: Instant,
) -> io::Result<bool> {
    if expected_start_time == 0 {
        return Ok(false);
    }
    let exp = HolderEvidence {
        pid: expected_pid,
        start_time: Some(expected_start_time),
        owner_since_ns: None,
    };
    match kill_lock_holder(
        lock_file,
        None,
        Some(exp),
        false,
        None,
        false,
        None,
        Some(run_dir),
        deadline,
    ) {
        Ok(v) => Ok(v),
        Err(LockError::Io(e)) => Err(e),
        Err(e) => Err(io::Error::other(format!("{e}"))),
    }
}

/// Kill the current verified FLOCK holder of `lock_file` per CONTRACTS.md §6.5.
#[allow(dead_code)]
pub(crate) fn kill_lock_holder_on_file(lock_file: &File, deadline: Instant) -> io::Result<bool> {
    kill_lock_holder_on_file_checked_in(lock_file, None, None, None, deadline)
}

/// Check whether `pid` currently holds an `FLOCK` on `lock_file` via `/proc/locks` numeric `maj:min:ino`.
/// Returns `None` if `/proc/locks` cannot be read (fail-safe: caller does not unlink).
#[allow(dead_code)]
pub(crate) fn lock_file_has_flock_holder_pid(lock_file: &File, pid: u32) -> Option<bool> {
    lock_file_flock_holders_checked(lock_file)
        .ok()
        .map(|holders| holders.contains(&pid))
}

/// Check if a process is stopped (`T` or `t`) according to `/proc/<pid>/stat`.
/// Preserve ownership when `pid` is live (including stopped `T`/`t`) and fail-closed
/// `Err` on non-ENOENT `/proc/<pid>/stat` read errors (used for `reconcile_live`/`done`, #189 #8).
#[cfg(target_os = "linux")]
pub fn pid_alive_preserve_stopped(pid: u32) -> Result<bool, String> {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let Some(close) = stat.rfind(')') else {
                return Err(format!("malformed /proc/{pid}/stat"));
            };
            let state = stat[close + 1..].trim_start().as_bytes().first().copied();
            Ok(!matches!(state, Some(b'Z' | b'X' | b'x')))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("read /proc/{pid}/stat: {e}")),
    }
}

#[cfg(target_os = "macos")]
pub fn pid_alive_preserve_stopped(pid: u32) -> Result<bool, String> {
    let Ok(raw_pid) = i32::try_from(pid) else {
        return Ok(false);
    };
    Ok(af_sandbox::groups::proc_is_alive_preserve_stopped(raw_pid))
}

#[cfg(target_os = "macos")]
pub fn pid_is_stopped(pid: u32) -> bool {
    let Ok(raw_pid) = i32::try_from(pid) else {
        return false;
    };
    af_sandbox::groups::proc_is_stopped(raw_pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn pid_alive_preserve_stopped(_pid: u32) -> Result<bool, String> {
    Ok(false)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn pid_is_stopped(_pid: u32) -> bool {
    false
}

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
    parse_cgroup_v2_path(&text).is_none_or(cgroup_path_has_scope_segment)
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
        Self::acquire_inner(lock_path, verb, Some(deadline), policy)
    }

    pub(crate) fn try_acquire(lock_path: &Path, verb: &str) -> Result<Self, LockError> {
        Self::acquire_inner(lock_path, verb, None, HolderKillPolicy::Never)
    }

    fn acquire_inner(
        lock_path: &Path,
        verb: &str,
        deadline: Option<Instant>,
        policy: HolderKillPolicy,
    ) -> Result<Self, LockError> {
        let nonblocking = deadline.is_none();
        let deadline = deadline.unwrap_or_else(Instant::now);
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

        let busy_err = || {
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
            LockError::Busy(detail)
        };
        if !nonblocking && Instant::now() >= deadline {
            return Err(busy_err());
        }

        let file = File::from(fd);
        let age_limit_ns = owner_stale_ttl_ns();
        let mut observed_holder: Option<(HolderEvidence, Instant)> = None;
        let mut cooldown_until: Option<Instant> = None;

        loop {
            let now = Instant::now();
            if !nonblocking && now >= deadline {
                return Err(busy_err());
            }
            let mut next_wake = deadline;
            if let Some((_, since)) = observed_holder {
                let wake_at = match policy {
                    HolderKillPolicy::AfterWaitOrAge(wait)
                    | HolderKillPolicy::IfStoppedOrAge(wait) => {
                        Some(since + crate::seams::lock_deadline(wait))
                    }
                    HolderKillPolicy::Never | HolderKillPolicy::AfterOwnerAge => None,
                };
                if let Some(w) = wake_at {
                    // Never compute a 0ms wake target after `since + eff_wait` has elapsed (`#70` M1).
                    let guarded_wake = if w <= now {
                        cooldown_until
                            .filter(|&c| c > now)
                            .unwrap_or(now + Duration::from_millis(20))
                    } else {
                        w
                    };
                    next_wake = next_wake.min(guarded_wake);
                }
            }
            let slice = next_wake
                .saturating_duration_since(now)
                .min(Duration::from_millis(200));
            let acquired =
                af_sandbox::flock_exclusive_slice(&file, slice).map_err(LockError::Io)?;
            if acquired {
                if !(same_inode(lock_name) && same_inode(&anchor_name)) {
                    return Err(LockError::Io(lock_replaced(
                        lock_name,
                        "was replaced while waiting for it",
                    )));
                }
                let pid = std::process::id();
                let owner = LockOwner {
                    pid,
                    start_time: owner_start_time(pid),
                    verb: verb.to_owned(),
                    since_boottime_ns: boottime_ns(),
                    boot_id: current_boot_id(),
                };
                write_owner_atomic_in_dir(&dir_fd, &owner_name, &owner).map_err(LockError::Io)?;
                return Ok(TimedLock {
                    _file: file,
                    dir_fd,
                    lock_name: lock_name.to_owned(),
                    anchor_name,
                    owner_name,
                    held_dev: stat_dev_u64(&held),
                    held_ino: held.st_ino,
                });
            }

            let now = Instant::now();
            if nonblocking || now >= deadline {
                return Err(busy_err());
            }
            if !matches!(policy, HolderKillPolicy::Never) {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let cur_holder =
                    current_holder_evidence_in(&file, Some(&dir_fd), Some(&owner_name));
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                let cur_holder: Option<HolderEvidence> = None;
                match (observed_holder, cur_holder) {
                    (Some((obs, _)), Some(cur)) if obs == cur => {}
                    (_, Some(cur)) => {
                        observed_holder = Some((cur, now));
                        cooldown_until = None;
                    }
                    (_, None) => {
                        observed_holder = None;
                        cooldown_until = None;
                    }
                }
                let owner = read_owner_in_dir(&dir_fd, &owner_name);
                let owner_aged = owner.as_ref().is_some_and(|o| {
                    let boot = current_boot_id();
                    let same_boot = !boot.is_empty() && o.boot_id == boot;
                    let age = boottime_ns().saturating_sub(o.since_boottime_ns);
                    same_boot && o.since_boottime_ns > 0 && age >= age_limit_ns
                });
                let owner_ref = Some(OwnerRef::DirFd(&dir_fd, &owner_name));
                let killed = match policy {
                    HolderKillPolicy::Never => false,
                    HolderKillPolicy::AfterOwnerAge => {
                        owner_aged
                            && kill_lock_holder(
                                &file,
                                owner_ref,
                                cur_holder,
                                true,
                                Some(age_limit_ns),
                                false,
                                None,
                                None,
                                deadline,
                            )?
                    }
                    HolderKillPolicy::AfterWaitOrAge(wait) => {
                        let eff_wait = crate::seams::lock_deadline(wait);
                        let continuous_wait_ok = observed_holder
                            .is_some_and(|(_, since)| now.duration_since(since) >= eff_wait);
                        // §6.5(a)&(b): waited continuously >= eff_wait — do NOT require `.owner` (`#69` M6, `#70` m9).
                        let killed_wait = continuous_wait_ok
                            && kill_lock_holder(
                                &file, owner_ref, cur_holder, false, None, false, None, None,
                                deadline,
                            )?;
                        killed_wait
                            || (owner_aged
                                && kill_lock_holder(
                                    &file,
                                    owner_ref,
                                    cur_holder,
                                    true,
                                    Some(age_limit_ns),
                                    false,
                                    None,
                                    None,
                                    deadline,
                                )?)
                    }
                    HolderKillPolicy::IfStoppedOrAge(wait) => {
                        let eff_wait = crate::seams::lock_deadline(wait);
                        let continuous_wait_ok = observed_holder
                            .is_some_and(|(_, since)| now.duration_since(since) >= eff_wait);
                        let killed_stopped = continuous_wait_ok
                            && kill_lock_holder(
                                &file, owner_ref, cur_holder, false, None, true, None, None,
                                deadline,
                            )?;
                        killed_stopped
                            || (owner_aged
                                && kill_lock_holder(
                                    &file,
                                    owner_ref,
                                    cur_holder,
                                    true,
                                    Some(age_limit_ns),
                                    false,
                                    None,
                                    None,
                                    deadline,
                                )?)
                    }
                };
                if killed {
                    observed_holder = None;
                    cooldown_until = None;
                    if file.try_lock().is_ok() {
                        if !(same_inode(lock_name) && same_inode(&anchor_name)) {
                            return Err(LockError::Io(lock_replaced(
                                lock_name,
                                "was replaced while waiting for it",
                            )));
                        }
                        let pid = std::process::id();
                        let owner = LockOwner {
                            pid,
                            start_time: owner_start_time(pid),
                            verb: verb.to_owned(),
                            since_boottime_ns: boottime_ns(),
                            boot_id: current_boot_id(),
                        };
                        write_owner_atomic_in_dir(&dir_fd, &owner_name, &owner)
                            .map_err(LockError::Io)?;
                        return Ok(TimedLock {
                            _file: file,
                            dir_fd,
                            lock_name: lock_name.to_owned(),
                            anchor_name,
                            owner_name,
                            held_dev: stat_dev_u64(&held),
                            held_ino: held.st_ino,
                        });
                    }
                    continue;
                }
                if observed_holder.is_some_and(|(_, since)| {
                    matches!(
                        policy,
                        HolderKillPolicy::AfterWaitOrAge(w) | HolderKillPolicy::IfStoppedOrAge(w)
                    if Instant::now().duration_since(since) >= crate::seams::lock_deadline(w))
                }) {
                    cooldown_until = Some(Instant::now() + Duration::from_millis(25));
                }
            }
        }
    }
}

// --- FIFO-safe run ledger helpers (#114 #10, #113 #4) ---------------------------------------

/// Read `<common>/agent-flow/runs/<run>/ledger.jsonl` safely (`O_NOFOLLOW | O_NONBLOCK` + regular file).
/// Returns `Ok(None)` if run dir or ledger is absent; `Err` on symlink, FIFO, non-regular, or I/O error.
pub fn read_run_ledger_checked(common: &Path, run: &str) -> Result<Option<Vec<u8>>, String> {
    read_run_ledger(common, run, None)
}

fn read_run_ledger(
    common: &Path,
    run: &str,
    deadline: Option<Instant>,
) -> Result<Option<Vec<u8>>, String> {
    check_deadline(deadline).map_err(|e| e.to_string())?;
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
    if crate::seams::fault_fail_quiet("ledger.corrupt_on_read") {
        return Ok(Some(b"{corrupt\n".to_vec()));
    }
    read_ledger_bytes(File::from(fd), deadline)
        .map(Some)
        .map_err(|e| e.to_string())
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
    let mut checked_runs = std::collections::BTreeSet::new();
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
        if let Ok(Some(sj)) = af_sandbox::cgroup::read_scope_json(st)
            && sj.grade != af_sandbox::cgroup::GRADE_A
            && scope_root_hint.is_none()
        {
            return Ok(None);
        }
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
    af_sandbox::cgroup::Root::open_existing_path(Path::new(hint))
        .map_err(|e| format!("scope_root {hint:?} validation failed: {e}"))
}

/// Parse the unified cgroup v2 (`0::`) path from `/proc/<pid>/cgroup` text,
/// ignoring legacy v1 controller lines on hybrid hosts.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_cgroup_v2_path(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|line| line.strip_prefix("0::").map(str::trim))
}

/// Read current process's unified cgroup v2 path from `/proc/self/cgroup`.
#[cfg(target_os = "linux")]
pub(crate) fn self_cgroup_v2_path() -> io::Result<String> {
    let text = fs::read_to_string("/proc/self/cgroup")?;
    parse_cgroup_v2_path(&text)
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("no v2 entry in /proc/self/cgroup"))
}

#[cfg(target_os = "linux")]
pub(crate) fn self_cgroup_v2_path_opt() -> io::Result<Option<String>> {
    match self_cgroup_v2_path() {
        Ok(p) => Ok(Some(p)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == io::ErrorKind::Other && e.to_string().contains("no v2 entry") => {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn is_legacy_start_prefix(id: &str) -> bool {
    id.len() == 12
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

#[cfg(any(target_os = "linux", test))]
fn is_af_id_chars(s: &str) -> bool {
    !s.is_empty()
        && !s.contains('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(any(target_os = "linux", test))]
fn is_af_role_base(seg: &str) -> bool {
    let Some(rest) = seg.strip_prefix("role-") else {
        return false;
    };
    is_af_id_chars(rest)
        && (rest.strip_prefix("pm-").is_some_and(|id| !id.is_empty())
            || rest
                .strip_prefix("orchestrator-")
                .is_some_and(|id| !id.is_empty()))
}

#[cfg(any(target_os = "linux", test))]
fn is_af_leaf_seg(seg: &str) -> bool {
    const PREFIXES: [&str; 7] = [
        "worker-",
        "task-",
        "verify-",
        "provision-",
        "review-",
        "control-",
        "session-",
    ];
    PREFIXES
        .iter()
        .find_map(|p| seg.strip_prefix(p))
        .is_some_and(is_af_id_chars)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn cgroup_path_has_scope_segment(cg: &str) -> bool {
    let segs: Vec<&str> = cg.split('/').filter(|s| !s.is_empty()).collect();
    for (idx, seg) in segs.iter().enumerate() {
        let child = segs.get(idx + 1).copied();
        if let Some(id) = seg.strip_prefix("run-")
            && valid_uuid(id)
        {
            return true;
        }
        if let Some(id) = seg.strip_prefix("start-")
            && (valid_uuid(id) || is_legacy_start_prefix(id))
            && !child.is_some_and(|c| c.contains('.'))
        {
            return true;
        }
        if is_af_role_base(seg) && child.is_none_or(is_af_leaf_seg) {
            return true;
        }
    }
    false
}

/// Compare caller cgroup against `root_path` using K1's mountinfo-aware `self_scope_rel`
/// (zero hardcoded `/sys/fs/cgroup`, zero temp dirs, non-poisoning on missing historical root,
/// explicit `Err` on invalid active root or mountinfo/cgroup error, #125 B2, #124 #2).
#[cfg(target_os = "linux")]
pub(crate) fn self_under_root_checked(root_path: &Path) -> Result<bool, String> {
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
fn env_scope_leaf_set() -> bool {
    std::env::var_os("AF_SCOPE_LEAF").is_some_and(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
pub fn self_in_scope_checked(
    target_run_dir: Option<&Path>,
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
) -> Result<bool, String> {
    self_in_scope_checked_linux(target_run_dir, state, scope_root_hint, false)
}

#[cfg(target_os = "linux")]
pub(crate) fn self_in_scope_for_reconcile(state: Option<&Path>) -> Result<bool, String> {
    self_in_scope_checked_linux(None, state, None, true)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn self_in_scope_for_reconcile(state: Option<&Path>) -> Result<bool, String> {
    self_in_scope_checked(None, state, None)
}

#[cfg(target_os = "linux")]
fn self_in_scope_checked_linux(
    target_run_dir: Option<&Path>,
    state: Option<&Path>,
    scope_root_hint: Option<&str>,
    allow_missing_v2: bool,
) -> Result<bool, String> {
    let cg_opt = self_cgroup_v2_path_opt().map_err(|e| format!("/proc/self/cgroup: {e}"))?;
    if let Some(ref cg) = cg_opt
        && cgroup_path_has_scope_segment(cg)
    {
        return Ok(true);
    }
    let mut need_v2_entry = false;
    let mut non_cgroup_grade = false;
    if let Some(rd) = target_run_dir {
        match af_sandbox::cgroup::read_scope_json(rd) {
            Ok(Some(cfg)) => {
                if cfg.grade == af_sandbox::cgroup::GRADE_A {
                    need_v2_entry = true;
                    if self_under_root_checked(&cfg.root)? {
                        return Ok(true);
                    }
                } else {
                    non_cgroup_grade = true;
                }
            }
            Ok(None) => {}
            Err(e) => return Err(format!("target run scope.json: {e}")),
        }
    }
    if let Some(st) = state {
        match af_sandbox::cgroup::read_scope_json(st) {
            Ok(Some(cfg)) => {
                if cfg.grade == af_sandbox::cgroup::GRADE_A {
                    need_v2_entry = true;
                    if self_under_root_checked(&cfg.root)? {
                        return Ok(true);
                    }
                } else {
                    non_cgroup_grade = true;
                }
            }
            Ok(None) => {}
            Err(e) => return Err(format!("template scope.json: {e}")),
        }
    }
    if let Some(hint) = scope_root_hint {
        need_v2_entry = true;
        if self_under_root_checked(Path::new(hint))? {
            return Ok(true);
        }
    }
    if (non_cgroup_grade || (allow_missing_v2 && cg_opt.is_none())) && env_scope_leaf_set() {
        return Ok(true);
    }
    if cg_opt.is_none() && (need_v2_entry || !(non_cgroup_grade || allow_missing_v2)) {
        return Err("/proc/self/cgroup: no v2 entry in /proc/self/cgroup".to_owned());
    }
    Ok(false)
}

#[cfg(target_os = "macos")]
pub fn self_in_scope_checked(
    _target_run_dir: Option<&Path>,
    _state: Option<&Path>,
    _scope_root_hint: Option<&str>,
) -> Result<bool, String> {
    match crate::principal::inspect_grade_d_caller(None, None) {
        None => Ok(false),
        Some((crate::principal::ScopeClass::Error, _, detail)) => {
            Err(detail.unwrap_or_else(|| "invalid Grade D caller scope".to_owned()))
        }
        Some(_) => Ok(true),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn self_in_scope_checked(
    target_run_dir: Option<&Path>,
    state: Option<&Path>,
    _scope_root_hint: Option<&str>,
) -> Result<bool, String> {
    let mut non_cgroup_grade = false;
    if let Some(rd) = target_run_dir {
        match af_sandbox::cgroup::read_scope_json(rd) {
            Ok(Some(cfg)) if cfg.grade != af_sandbox::cgroup::GRADE_A => {
                non_cgroup_grade = true;
            }
            Ok(_) => {}
            Err(e) => return Err(format!("target run scope.json: {e}")),
        }
    }
    if let Some(st) = state {
        match af_sandbox::cgroup::read_scope_json(st) {
            Ok(Some(cfg)) if cfg.grade != af_sandbox::cgroup::GRADE_A => {
                non_cgroup_grade = true;
            }
            Ok(_) => {}
            Err(e) => return Err(format!("template scope.json: {e}")),
        }
    }
    if non_cgroup_grade && env_scope_leaf_set() {
        return Ok(true);
    }
    Ok(false)
}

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
        match start_member_may_be_starter(common, pid) {
            Ok(false) => {}
            Ok(true) => return true,
            Err(_) if leaf.members().is_ok_and(|current| !current.contains(&pid)) => {}
            Err(_) => return true,
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn start_member_may_be_starter(common: &Path, pid: u32) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;

    let process = rustix::fs::open(
        format!("/proc/{pid}"),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut cmdline = Vec::new();
    File::from(openat(
        &process,
        "cmdline",
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
    .read_to_end(&mut cmdline)?;
    if !cmdline.is_empty() && cmdline.split(|b| *b == 0).nth(1) != Some(b"start") {
        return Ok(false);
    }
    let exe = statat(&process, "exe", AtFlags::empty())?;
    let matches_exe = |m: &fs::Metadata| (m.dev(), m.ino()) == (exe.st_dev, exe.st_ino);
    if matches_exe(&fs::metadata(af_install::self_exe()?)?) {
        return Ok(true);
    }
    let installed = af_install::kitjson::Layout::new(common, common).binary();
    let installed_meta = fs::symlink_metadata(&installed)?;
    if !installed_meta.is_file() || matches_exe(&installed_meta) {
        return Ok(true);
    }
    let path = rustix::fs::readlinkat(&process, "exe", Vec::new())?;
    let path = path.as_bytes();
    Ok(!path.starts_with(b"/")
        || path.ends_with(b" (deleted)")
        || path.rsplit(|b| *b == b'/').next().is_some_and(|name| {
            af_boundary::LAUNCHER_NAMES
                .iter()
                .any(|launcher| name == launcher.as_bytes())
        }))
}

#[cfg(not(target_os = "linux"))]
fn start_member_may_be_starter(_common: &Path, _pid: u32) -> io::Result<bool> {
    Ok(true)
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
    let Some(root) = open_root_for_scope_checked(state, Some(sr))? else {
        return Ok(false);
    };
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

pub(crate) fn open_recorded_start_leaf(
    req: &StartRequested,
) -> Result<Option<af_sandbox::cgroup::Leaf>, String> {
    let Some(scope_root) = req.scope_root.as_deref() else {
        return Ok(None);
    };
    let Some(root) = af_sandbox::cgroup::Root::open_recorded_path(Path::new(scope_root))
        .map_err(|e| format!("start scope root {scope_root:?}: {e}"))?
    else {
        return Ok(None);
    };
    root.open_start_scope_with_prefix(&req.request_id, use_legacy_start_scope_prefix())
        .map_err(|e| format!("open start scope: {e}"))
}

fn cleanup_queued_start_leaf(common: &Path, req: &StartRequested, deadline: Instant) {
    if !matches!(open_recorded_start_leaf(req), Ok(Some(_))) {
        return;
    }
    let lock_deadline = deadline.min(Instant::now() + Duration::from_millis(100));
    let Ok(create_lock) = TimedLock::acquire_until(
        &crate::journal::lock_path(common),
        "cleanup-queued-start",
        lock_deadline,
        HolderKillPolicy::Never,
    ) else {
        return;
    };
    let Ok(ctl_lock) = TimedLock::acquire_until(
        &control_lock_path(common),
        "cleanup-queued-start",
        lock_deadline,
        HolderKillPolicy::Never,
    ) else {
        return;
    };
    let Ok(Some(ctl)) = read(common) else {
        return;
    };
    if ctl.cancellation(&req.request_id).is_some()
        || crate::board::probe_genesis_ro(common, &req.run) != crate::board::GenesisProbe::Absent
    {
        return;
    }
    let Ok(Some(leaf)) = open_recorded_start_leaf(req) else {
        return;
    };
    if start_scope_has_live_starter(common, &leaf)
        || ctl_lock.verify_lock_inode().is_err()
        || create_lock.verify_lock_inode().is_err()
        || Instant::now() >= deadline
    {
        return;
    }
    match leaf.populated() {
        Ok(false) => {}
        Ok(true)
            if !crate::seams::disabled("cgroup_kill") && leaf.kill(deadline).ok() == Some(true) => {
        }
        _ => return,
    }
    let _ = leaf.remove();
}

fn prove_start_scope_empty(req: &StartRequested, deadline: Instant) -> Result<(), String> {
    let Some(leaf) = open_recorded_start_leaf(req)? else {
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

    let has_journal = !matches!(crate::journal::exists_checked(common, &req.run), Ok(false));
    // 1. Fail-closed start scope kill + populated == 0 proof BEFORE any worktree/journal rollback!
    if prove_start_scope_empty(req, deadline).is_err() {
        pending.push("start_scope".to_owned());
        if has_journal && !ledger_exists(common, &req.run) {
            pending.push("start_journal".to_owned());
        }
        return pending;
    }

    // 2. Acquire worktree-create.lock (respecting caller's deadline & kill policy) and roll back journal.
    if has_journal && !ledger_exists(common, &req.run) {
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
                match crate::journal::exists_checked(common, &req.run) {
                    Ok(false) => {}
                    Err(_) => pending.push("start_journal".to_owned()),
                    Ok(true) => {
                        let layout = af_install::kitjson::Layout::new(leader, common);
                        let ctl = match af_install::kitjson::read(&layout) {
                            af_install::kitjson::Installed::Present(rec) => {
                                crate::gitctl::Ctl::from_record(&rec, common)
                            }
                            _ => None,
                        };
                        let evict_run_lock = !matches!(lock_policy, HolderKillPolicy::Never);
                        if let Some(ctl) = ctl {
                            match crate::journal::rollback_request_with_policy(
                                &ctl,
                                leader,
                                common,
                                &req.run,
                                deadline,
                                evict_run_lock,
                            ) {
                                Ok(done) if done.committed || done.left.is_empty() => {}
                                _ => pending.push("start_journal".to_owned()),
                            }
                        } else {
                            pending.push("start_journal".to_owned());
                        }
                    }
                }
            }
            Err(_) => {
                pending.push("start_journal".to_owned());
            }
        }
    }

    // Final best-effort rmdir of empty start scope (including pre-join empty dirs, #113 #11).
    if req.scope_root.is_some() {
        match open_recorded_start_leaf(req) {
            Ok(None) => {}
            Ok(Some(leaf)) if matches!(leaf.remove(), Ok(true)) => {}
            _ => pending.push("start_scope".to_owned()),
        }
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
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    Invalid {
        pid: u32,
        start_time: Option<u64>,
    },
    #[cfg(any(target_os = "linux", target_os = "macos"))]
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
    let Ok(Some(pid)) = flock_holder_pid(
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

#[cfg(target_os = "macos")]
fn inspect_guard_holder(
    dir_fd: &OwnedFd,
    _lock_file: &File,
    _require_pid_file: bool,
) -> GuardHolderState {
    let Some(m) = read_owner_in_dir(dir_fd, REQUESTS_GUARD_PID) else {
        return GuardHolderState::Unknown;
    };
    let boot = current_boot_id();
    if boot.is_empty()
        || m.pid == 0
        || m.start_time == 0
        || m.boot_id != boot
        || !af_sandbox::supervise::still_running(m.pid, m.start_time)
    {
        return GuardHolderState::Unknown;
    }
    if !crate::seams::disabled("guard_validity") && m.since_boottime_ns > 0 {
        let age = boottime_ns().saturating_sub(m.since_boottime_ns);
        if age >= GUARD_MAX_AGE_NS {
            return GuardHolderState::Invalid {
                pid: m.pid,
                start_time: Some(m.start_time),
            };
        }
    }
    GuardHolderState::Valid
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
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
    #[cfg(target_os = "macos")]
    {
        inspect_guard_holder(&dir_fd, &lock_file, require_pid_file) == GuardHolderState::Valid
    }
    #[cfg(not(target_os = "macos"))]
    {
        let Ok(holders) = lock_file_flock_holders_checked(&lock_file) else {
            return false;
        };
        if holders.is_empty() || !holders.iter().all(|&pid| pid_outside_scope(pid)) {
            return false;
        }
        inspect_guard_holder(&dir_fd, &lock_file, require_pid_file) == GuardHolderState::Valid
    }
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
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                GuardHolderState::Invalid { pid, start_time } => {
                    let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
                    let owner_ref = if cfg!(target_os = "macos") {
                        Some(OwnerRef::DirFd(&dir_fd, REQUESTS_GUARD_PID))
                    } else {
                        None
                    };
                    let min_age = if cfg!(target_os = "macos") {
                        Some(GUARD_MAX_AGE_NS)
                    } else {
                        None
                    };
                    let _ = kill_lock_holder(
                        &lock_file,
                        owner_ref,
                        Some(HolderEvidence {
                            pid,
                            start_time,
                            owner_since_ns: None,
                        }),
                        false,
                        min_age,
                        false,
                        None,
                        None,
                        kill_dl,
                    );
                    drop(lock_file);
                }
                #[cfg(any(target_os = "linux", target_os = "macos"))]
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
                let st = read_until(&w.common, snap_dl);
                drop(ctl_lock);
                match st {
                    Ok(state) => state,
                    Err(_) => {
                        std::thread::sleep(
                            Duration::from_secs(2)
                                .min(guard_deadline.saturating_duration_since(Instant::now())),
                        );
                        continue;
                    }
                }
            }
            Err(_) => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let Some(ctl_state) = ctl_state else {
            break;
        };
        let discovery_dl = guard_deadline.min(Instant::now() + Duration::from_secs(2));
        let mut discovery_pending = Vec::new();
        let requests = discover_tombstoned_requests(
            &w.common,
            &ctl_state,
            discovery_dl,
            &mut discovery_pending,
        );
        let mut any_remaining = !discovery_pending.is_empty();
        for req in requests.into_values() {
            if Instant::now() >= guard_deadline {
                any_remaining = true;
                break;
            }
            if !ctl_state.cancelled_by_id.contains_key(&req.request_id)
                || ledger_exists(&w.common, &req.run)
            {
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
        let committed_dl = guard_deadline.min(Instant::now() + Duration::from_secs(10));
        let committed =
            cleanup_committed_start_scopes(&w.common, &ctl_state, None, None, committed_dl);
        any_remaining |= !committed.pending.is_empty();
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

/// Out-of-scope tombstoned-request sweep called by lock-acquiring verbs (CONTRACTS.md §6.6).
pub fn sweep_tombstoned_requests(
    leader: &Path,
    common: &Path,
    max_budget: Duration,
    exclude_request: Option<&str>,
) {
    let sweep_deadline = Instant::now() + max_budget.min(Duration::from_secs(2));
    let _ = sweep_repo_requests_until(leader, common, sweep_deadline, exclude_request);
}

pub(crate) fn sweep_repo_requests_until(
    leader: &Path,
    common: &Path,
    sweep_deadline: Instant,
    exclude_request: Option<&str>,
) -> Option<ControlState> {
    sweep_start_requests_until(leader, common, sweep_deadline, exclude_request)
}

pub(crate) fn sweep_tombstoned_requests_until(
    leader: &Path,
    common: &Path,
    sweep_deadline: Instant,
    exclude_request: Option<&str>,
) {
    let _ =
        sweep_request_cleanup_until(leader, common, sweep_deadline, exclude_request, None, false);
}

pub(crate) fn sweep_request_cleanup_until(
    leader: &Path,
    common: &Path,
    sweep_deadline: Instant,
    exclude_request: Option<&str>,
    only_run: Option<&str>,
    guard_before_work: bool,
) -> bool {
    if crate::seams::disabled("sweep") || crate::seams::disabled("sweep_requests") {
        return true;
    }
    let now = Instant::now();
    if now >= sweep_deadline {
        return false;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep") {
        match self_in_scope_checked(None, state.as_deref(), None) {
            Ok(false) => {}
            Ok(true) => return true,
            Err(_) => return false,
        }
    }
    if let Err(error) = fs::symlink_metadata(runtime_dir_path(common).join(CONTROL_LEDGER)) {
        return error.kind() == io::ErrorKind::NotFound;
    }
    let total_rem = sweep_deadline.saturating_duration_since(now);
    let handover_reserve = total_rem.min(Duration::from_millis(200));
    let work_deadline = sweep_deadline
        .checked_sub(handover_reserve)
        .unwrap_or(sweep_deadline);

    let snap_deadline = work_deadline.min(Instant::now() + Duration::from_millis(400));
    let ctl_lock = match TimedLock::acquire_until(
        &control_lock_path(common),
        "sweep",
        snap_deadline,
        HolderKillPolicy::Never,
    ) {
        Ok(l) => l,
        Err(LockError::Busy(_)) => {
            let has_tombstones = match read(common) {
                Ok(Some(st)) => match only_run {
                    Some(rid) => st
                        .cancelled_by_id
                        .keys()
                        .any(|id| st.requests_by_id.get(id).is_some_and(|r| r.run == rid)),
                    None => !st.cancelled_by_id.is_empty(),
                },
                Ok(None) => false,
                Err(_) => true,
            };
            return !has_tombstones || ensure_request_guard(leader, common, sweep_deadline);
        }
        Err(_) => return false,
    };
    let snapshot = read_until(common, snap_deadline);
    drop(ctl_lock);
    let ctl_state = match snapshot {
        Ok(Some(ctl_state)) => ctl_state,
        Ok(None) => return true,
        Err(_) => return false,
    };

    let mut tombstoned_targets: Vec<&StartRequested> = Vec::new();
    let mut queued_targets = Vec::new();
    let mut need_guard = false;
    let mut guard_started = false;
    for req_id in &ctl_state.request_order {
        if Instant::now() >= work_deadline {
            need_guard = match only_run {
                Some(rid) => ctl_state.cancelled_by_id.keys().any(|id| {
                    ctl_state
                        .requests_by_id
                        .get(id)
                        .is_some_and(|r| r.run == rid)
                }),
                None => !ctl_state.cancelled_by_id.is_empty(),
            };
            break;
        }
        if exclude_request == Some(req_id.as_str()) {
            continue;
        }
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if let Some(rid) = only_run
            && req.run != rid
        {
            continue;
        }
        if ledger_exists(common, &req.run) {
            if let Ok(Some(leaf)) = open_recorded_start_leaf(req)
                && leaf.populated().ok() == Some(false)
            {
                let _ = leaf.remove();
            }
            continue;
        }
        if !ctl_state.cancelled_by_id.contains_key(req_id) {
            if req.scope_root.is_some() {
                queued_targets.push(req);
            }
            continue;
        }
        let has_journal = !matches!(crate::journal::exists_checked(common, &req.run), Ok(false));
        let has_scope_or_err = if let Some(ref sr) = req.scope_root {
            match open_root_for_scope_checked(state.as_deref(), Some(sr)) {
                Ok(Some(r)) => {
                    match r.open_start_scope_with_prefix(req_id, use_legacy_start_scope_prefix()) {
                        Ok(Some(_)) | Err(_) => true,
                        Ok(None) => false,
                    }
                }
                Ok(None) => false,
                Err(_) => true,
            }
        } else {
            false
        };
        if has_journal || has_scope_or_err {
            if guard_before_work && tombstoned_targets.is_empty() {
                let guard_deadline = work_deadline.min(Instant::now() + Duration::from_millis(100));
                guard_started = ensure_request_guard(leader, common, guard_deadline);
            }
            tombstoned_targets.push(req);
        }
    }

    let total = tombstoned_targets.len();
    for (idx, req) in tombstoned_targets.into_iter().enumerate() {
        let now = Instant::now();
        if now >= work_deadline {
            need_guard = true;
            break;
        }
        let remaining_items = (total - idx).max(1) as u32;
        let slice = work_deadline
            .saturating_duration_since(now)
            .checked_div(remaining_items)
            .unwrap_or_default();
        let item_deadline = work_deadline.min(now + slice);
        let lock_policy = if only_run.is_some() {
            if req.scope_root.is_some() {
                HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5))
            } else {
                HolderKillPolicy::IfStoppedOrAge(Duration::from_secs(5))
            }
        } else {
            HolderKillPolicy::Never
        };
        let pending = cleanup_tombstoned_request(leader, common, req, item_deadline, lock_policy);
        if !pending.is_empty() {
            need_guard = true;
        }
    }
    if need_guard {
        return guard_started
            || (Instant::now() < sweep_deadline
                && ensure_request_guard(leader, common, sweep_deadline));
    }
    let queued_deadline = work_deadline.min(Instant::now() + Duration::from_secs(2));
    for req in queued_targets {
        if Instant::now() >= queued_deadline {
            break;
        }
        cleanup_queued_start_leaf(common, req, queued_deadline);
    }
    Instant::now() < sweep_deadline
}

#[derive(Debug, PartialEq, Eq)]
enum StartScopeRemoval {
    Removed,
    Noop,
    Pending(String),
}

#[derive(Debug, Default)]
pub(crate) struct StartScopeCleanup {
    pub(crate) removed: bool,
    pub(crate) pending: Vec<(Option<String>, String)>,
}

fn open_start_cleanup_root(sr: &str) -> Result<Option<af_sandbox::cgroup::Root>, String> {
    match self_in_scope_checked(None, None, Some(sr)) {
        Ok(false) => {}
        Ok(true) => return Err("caller_in_scope".to_owned()),
        Err(e) => return Err(format!("caller_scope:{e}")),
    }
    af_sandbox::cgroup::Root::open_existing_path(Path::new(sr))
        .map_err(|e| format!("open_root:{e}"))
}

fn find_empty_start_scope(
    root: &af_sandbox::cgroup::Root,
    req: &StartRequested,
    legacy: bool,
) -> Result<Option<af_sandbox::cgroup::Leaf>, String> {
    let Some(leaf) = root
        .open_start_scope_with_prefix(&req.request_id, legacy)
        .map_err(|e| format!("open_leaf:{e}"))?
    else {
        return Ok(None);
    };
    match leaf.populated() {
        Ok(false) => Ok(Some(leaf)),
        Ok(true) => Ok(None),
        Err(e) => Err(format!("populated:{e}")),
    }
}

fn probe_empty_start_scope<'a>(
    roots: &mut BTreeMap<&'a str, Result<Option<af_sandbox::cgroup::Root>, String>>,
    req: &'a StartRequested,
    legacy: bool,
) -> Result<Option<af_sandbox::cgroup::Leaf>, String> {
    let Some(sr) = req.scope_root.as_deref() else {
        return Ok(None);
    };
    match roots
        .entry(sr)
        .or_insert_with(|| open_start_cleanup_root(sr))
    {
        Ok(Some(root)) => find_empty_start_scope(root, req, legacy),
        Ok(None) => Ok(None),
        Err(why) => Err(why.clone()),
    }
}

fn requests_for_run<'a>(
    ctl: &'a ControlState,
    run: &str,
) -> impl Iterator<Item = &'a StartRequested> {
    ctl.request_ids_by_run
        .get(run)
        .into_iter()
        .flatten()
        .map(|id| &ctl.requests_by_id[id])
}

fn discover_start_scope_requests(
    ctl: &ControlState,
    dl: Instant,
) -> (Vec<&StartRequested>, Vec<String>) {
    let legacy = use_legacy_start_scope_prefix();
    let mut requests = Vec::new();
    let mut pending = Vec::new();
    'roots: for path in &ctl.start_scope_roots {
        if Instant::now() >= dl {
            pending.push("timeout".to_owned());
            break;
        }
        let root = match open_start_cleanup_root(path) {
            Ok(Some(root)) => root,
            Ok(None) => continue,
            Err(why) => {
                pending.push(why);
                continue;
            }
        };
        let now = Instant::now();
        let list_dl = now + dl.saturating_duration_since(now) / 2;
        let (names, complete) = match root.start_scopes_until(list_dl) {
            Ok(scan) => scan,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                pending.push(format!("list_start_scopes:{e}"));
                continue;
            }
        };
        if !complete {
            pending.push("timeout".to_owned());
        }
        for name in &names {
            if Instant::now() >= dl {
                pending.push("timeout".to_owned());
                break 'roots;
            }
            let Some(id) = name.strip_prefix("start-") else {
                continue;
            };
            if let Some(req) = ctl.requests_by_id.get(id)
                && req.scope_root.as_ref() == Some(path)
            {
                requests.push(req);
            } else if legacy && is_legacy_start_prefix(id) {
                requests.extend(
                    ctl.requests_by_id
                        .range(id.to_owned()..)
                        .take_while(|(req_id, _)| req_id.starts_with(id))
                        .map(|(_, req)| req)
                        .filter(|req| req.scope_root.as_ref() == Some(path)),
                );
            }
        }
    }
    (requests, pending)
}

fn remove_empty_start_leaf(
    populated: io::Result<bool>,
    remove: impl FnOnce() -> io::Result<bool>,
    dl: Instant,
) -> StartScopeRemoval {
    use StartScopeRemoval::{Noop, Pending, Removed};

    match populated {
        Ok(false) => {}
        Ok(true) => return Noop,
        Err(e) => return Pending(format!("populated:{e}")),
    }
    if Instant::now() >= dl {
        return Pending("timeout".to_owned());
    }
    match remove() {
        Ok(true) => Removed,
        Ok(false) => Pending("rmdir:scope_busy".to_owned()),
        Err(e) => Pending(format!("rmdir:{e}")),
    }
}

pub(crate) fn read_run_until(
    common: &Path,
    run: &str,
    dl: Instant,
) -> Result<Option<af_core::ledger::Read>, String> {
    let Some(bytes) = read_run_ledger(common, run, Some(dl))? else {
        return Ok(None);
    };
    af_core::ledger::read_interruptible(&bytes, run, || check_deadline(Some(dl)))
        .map(Some)
        .map_err(|e| e.to_string())
}

fn cleanup_committed_start_scope(
    common: &Path,
    req: &StartRequested,
    read_dl: Instant,
    remove_scope: impl FnOnce() -> StartScopeRemoval,
) -> StartScopeRemoval {
    use StartScopeRemoval::{Noop, Pending};

    let read = match read_run_until(common, &req.run, read_dl) {
        Ok(Some(read)) => read,
        Ok(None) => return Noop,
        Err(_) if Instant::now() >= read_dl => return Pending("timeout".to_owned()),
        Err(e) => return Pending(format!("run_ledger:{e}")),
    };
    if read.error.is_some()
        || !read.ledger.records.first().is_some_and(|record| {
            matches!(&record.payload, Payload::RunCreated(created)
                if created.request_id.as_deref() == Some(req.request_id.as_str()))
        })
    {
        return Noop;
    }
    remove_scope()
}

fn cleanup_committed_scopes_with<'a, T>(
    common: &Path,
    requests: impl IntoIterator<Item = &'a StartRequested>,
    only_run: Option<&str>,
    dl: Instant,
    mut probe: impl FnMut(&'a StartRequested) -> Result<Option<T>, String>,
    mut remove_scope: impl FnMut(&StartRequested, T, Instant) -> StartScopeRemoval,
) -> StartScopeCleanup {
    let mut cleanup = StartScopeCleanup::default();
    let mut candidates = Vec::new();
    let now = Instant::now();
    let probe_dl = now + dl.saturating_duration_since(now) / 2;
    for req in requests {
        if Instant::now() >= probe_dl {
            cleanup
                .pending
                .push((only_run.map(str::to_owned), "timeout".to_owned()));
            break;
        }
        if req.scope_root.is_none() {
            continue;
        }
        match probe(req) {
            Ok(Some(scope)) => candidates.push((req, scope)),
            Ok(None) => {}
            Err(why) => cleanup.pending.push((Some(req.run.clone()), why)),
        }
    }
    let count = candidates.len();
    for (idx, (req, scope)) in candidates.into_iter().enumerate() {
        let now = Instant::now();
        if now >= dl {
            cleanup
                .pending
                .push((only_run.map(str::to_owned), "timeout".to_owned()));
            break;
        }
        let read_dl = now + dl.saturating_duration_since(now) / (count - idx) as u32;
        match cleanup_committed_start_scope(common, req, read_dl, || remove_scope(req, scope, dl)) {
            StartScopeRemoval::Removed => cleanup.removed = true,
            StartScopeRemoval::Noop => {}
            StartScopeRemoval::Pending(why) => cleanup.pending.push((Some(req.run.clone()), why)),
        }
    }
    cleanup
}

#[cfg(test)]
fn cleanup_empty_committed_start_scopes_with<T>(
    common: &Path,
    only_run: Option<&str>,
    dl: Instant,
    probe: impl for<'req> FnMut(&'req StartRequested) -> Result<Option<T>, String>,
    remove_scope: impl FnMut(&StartRequested, T, Instant) -> StartScopeRemoval,
) -> StartScopeCleanup {
    let ctl_state = match read_until(common, dl) {
        Ok(Some(ctl_state)) => ctl_state,
        Ok(None) => return StartScopeCleanup::default(),
        Err(e) => {
            let why = if Instant::now() >= dl {
                "timeout".to_owned()
            } else {
                format!("control_ledger:{e}")
            };
            return StartScopeCleanup {
                removed: false,
                pending: vec![(only_run.map(str::to_owned), why)],
            };
        }
    };
    let requests = ctl_state
        .request_order
        .iter()
        .map(|id| &ctl_state.requests_by_id[id])
        .filter(|req| only_run.is_none_or(|run| req.run == run));
    cleanup_committed_scopes_with(common, requests, only_run, dl, probe, remove_scope)
}

pub(crate) fn cleanup_committed_start_scopes(
    common: &Path,
    ctl: &ControlState,
    only_run: Option<&str>,
    exclude_request: Option<&str>,
    dl: Instant,
) -> StartScopeCleanup {
    let legacy = use_legacy_start_scope_prefix();
    let mut roots = BTreeMap::new();
    let (requests, discovery_pending) = if let Some(run) = only_run {
        (requests_for_run(ctl, run).collect(), Vec::new())
    } else {
        let now = Instant::now();
        let discovery_dl = now + dl.saturating_duration_since(now) / 2;
        discover_start_scope_requests(ctl, discovery_dl)
    };
    let requests = requests.into_iter().filter(|req| {
        Some(req.request_id.as_str()) != exclude_request
            && !ctl.cancelled_by_id.contains_key(&req.request_id)
    });
    let mut cleanup = cleanup_committed_scopes_with(
        common,
        requests,
        only_run,
        dl,
        |req| probe_empty_start_scope(&mut roots, req, legacy),
        |_, leaf, dl| remove_empty_start_leaf(leaf.populated(), || leaf.remove(), dl),
    );
    cleanup
        .pending
        .extend(discovery_pending.into_iter().map(|why| (None, why)));
    cleanup
}

pub(crate) fn cleanup_empty_committed_start_scopes(
    common: &Path,
    only_run: Option<&str>,
    dl: Instant,
) -> StartScopeCleanup {
    match read_until(common, dl) {
        Ok(Some(ctl)) => cleanup_committed_start_scopes(common, &ctl, only_run, None, dl),
        Ok(None) => StartScopeCleanup::default(),
        Err(e) => StartScopeCleanup {
            removed: false,
            pending: vec![(
                only_run.map(str::to_owned),
                if Instant::now() >= dl {
                    "timeout".to_owned()
                } else {
                    format!("control_ledger:{e}")
                },
            )],
        },
    }
}

fn sweep_start_requests_until(
    leader: &Path,
    common: &Path,
    sweep_deadline: Instant,
    exclude_request: Option<&str>,
) -> Option<ControlState> {
    if crate::seams::disabled("sweep") || crate::seams::disabled("sweep_requests") {
        return None;
    }
    let now = Instant::now();
    if now >= sweep_deadline {
        return None;
    }
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    if !crate::seams::disabled("inleaf_no_sweep")
        && !matches!(
            self_in_scope_checked(None, state.as_deref(), None),
            Ok(false)
        )
    {
        return None;
    }
    if fs::symlink_metadata(runtime_dir_path(common).join(CONTROL_LEDGER)).is_err() {
        return None;
    }
    // Reserve tail budget inside `sweep_deadline` for single-call `ensure_request_guard` handover (#189 #14).
    let total_rem = sweep_deadline.saturating_duration_since(now);
    let handover_reserve = total_rem.min(Duration::from_millis(200));
    let work_deadline = sweep_deadline
        .checked_sub(handover_reserve)
        .unwrap_or(sweep_deadline);

    let ctl = match read_until(common, work_deadline) {
        Ok(Some(ctl)) => ctl,
        Ok(None) => return None,
        Err(_) => {
            let _ = ensure_request_guard(leader, common, sweep_deadline);
            return None;
        }
    };
    let now = Instant::now();
    let tombstone_dl = now + work_deadline.saturating_duration_since(now) / 2;
    let need_guard =
        !cleanup_tombstoned_requests(leader, common, &ctl, None, exclude_request, tombstone_dl)
            .pending
            .is_empty();
    let committed =
        cleanup_committed_start_scopes(common, &ctl, None, exclude_request, work_deadline);
    if need_guard || committed.pending.iter().any(|(run, _)| run.is_none()) {
        let now = Instant::now();
        let guard_dl = now + sweep_deadline.saturating_duration_since(now) / 2;
        let _ = ensure_request_guard(leader, common, guard_dl);
    }
    if !crate::seams::disabled("sweep_handover") {
        let runs: BTreeSet<_> = committed
            .pending
            .into_iter()
            .filter_map(|(run, _)| run)
            .collect();
        let count = runs.len();
        for (idx, run) in runs.into_iter().enumerate() {
            let now = Instant::now();
            if now >= sweep_deadline {
                break;
            }
            let dl = now + sweep_deadline.saturating_duration_since(now) / (count - idx) as u32;
            let _ = crate::reconcile::ensure_run_guard(leader, common, &run, dl, false);
        }
    }
    Some(ctl)
}

fn discover_tombstoned_requests<'a>(
    common: &Path,
    ctl: &'a ControlState,
    dl: Instant,
    pending: &mut Vec<(Option<String>, String, String)>,
) -> BTreeMap<&'a str, &'a StartRequested> {
    if ctl.cancelled_by_id.is_empty() {
        return BTreeMap::new();
    }
    let now = Instant::now();
    let scope_dl = now + dl.saturating_duration_since(now) / 2;
    let (scoped, errors) = discover_start_scope_requests(ctl, scope_dl);
    pending.extend(
        errors
            .into_iter()
            .map(|why| (None, "start_scope".to_owned(), why)),
    );
    let mut requests: BTreeMap<_, _> =
        af_core::sort::btree_map(scoped.into_iter().map(|req| (req.request_id.as_str(), req)));
    match fs::read_dir(crate::journal::dir(common)) {
        Ok(entries) => {
            for entry in entries {
                if Instant::now() >= dl {
                    pending.push((None, "start_journal".to_owned(), "timeout".to_owned()));
                    break;
                }
                let name = match entry {
                    Ok(entry) => entry.file_name(),
                    Err(e) => {
                        pending.push((
                            None,
                            "start_journal".to_owned(),
                            format!("list_start_journals:{e}"),
                        ));
                        continue;
                    }
                };
                let Some(run) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
                    continue;
                };
                for req in requests_for_run(ctl, run) {
                    requests.insert(req.request_id.as_str(), req);
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => pending.push((
            None,
            "start_journal".to_owned(),
            format!("list_start_journals:{e}"),
        )),
    }
    requests
}

#[derive(Default)]
pub(crate) struct TombstoneCleanup {
    pub(crate) removed: bool,
    pub(crate) pending: Vec<(Option<String>, String, String)>,
}

/// Clean ONLY tombstoned requests matching `target_run` (`af reconcile --run <rid>`, #189 #18).
pub fn cleanup_tombstoned_requests(
    leader: &Path,
    common: &Path,
    ctl: &ControlState,
    only_run: Option<&str>,
    exclude_request: Option<&str>,
    dl: Instant,
) -> TombstoneCleanup {
    let mut cleanup = TombstoneCleanup::default();
    let mut targets = Vec::new();
    let now = Instant::now();
    let discovery_dl = now + dl.saturating_duration_since(now) / 2;
    let requests: Vec<_> = if let Some(run) = only_run {
        requests_for_run(ctl, run).collect()
    } else {
        discover_tombstoned_requests(common, ctl, discovery_dl, &mut cleanup.pending)
            .into_values()
            .collect()
    };
    let now = Instant::now();
    let probe_dl = now + dl.saturating_duration_since(now) / 2;
    for req in requests {
        if Instant::now() >= probe_dl {
            cleanup.pending.push((
                only_run.map(str::to_owned),
                "start_scope".to_owned(),
                "timeout".to_owned(),
            ));
            break;
        }
        let id = &req.request_id;
        if Some(id.as_str()) == exclude_request || !ctl.cancelled_by_id.contains_key(id) {
            continue;
        }
        let pending = pending_for_request(common, req, true, true);
        if !pending.is_empty() {
            targets.push((req, pending));
        }
    }
    if targets.is_empty() {
        return cleanup;
    }
    let snap_deadline = dl.min(Instant::now() + Duration::from_millis(400));
    let can_clean = TimedLock::acquire_until(
        &control_lock_path(common),
        "sweep",
        snap_deadline,
        HolderKillPolicy::Never,
    )
    .is_ok();
    let count = targets.len();
    for (idx, (req, observed_pending)) in targets.into_iter().enumerate() {
        let now = Instant::now();
        let item_deadline = now + dl.saturating_duration_since(now) / (count - idx) as u32;
        let lock_policy = if only_run.is_none() {
            HolderKillPolicy::Never
        } else if req.scope_root.is_some() {
            HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5))
        } else {
            HolderKillPolicy::IfStoppedOrAge(Duration::from_secs(5))
        };
        let pending = if can_clean && now < item_deadline {
            cleanup_tombstoned_request(leader, common, req, item_deadline, lock_policy)
        } else {
            observed_pending
        };
        if pending.is_empty() {
            cleanup.removed = true;
        }
        for what in pending {
            cleanup.pending.push((
                Some(req.run.clone()),
                what,
                format!("request:{}", req.request_id),
            ));
        }
    }
    cleanup
}

/// Pending cleanup entries for requests without a run (read-only, fail-closed on scope errors).
/// When `check_cgroup` is `false` (in-scope caller, #114 #5), reports `"start_scope"` conservatively
/// without opening cgroup files.
pub fn pending_for_request(
    common: &Path,
    req: &StartRequested,
    cancelled: bool,
    check_cgroup: bool,
) -> Vec<String> {
    if !cancelled || ledger_exists(common, &req.run) {
        return Vec::new();
    }
    pending_start_cleanup(common, req, check_cgroup)
}

pub(crate) fn pending_start_cleanup(
    common: &Path,
    req: &StartRequested,
    check_cgroup: bool,
) -> Vec<String> {
    let mut pending = Vec::new();
    if req.scope_root.is_some()
        && (!check_cgroup || !matches!(open_recorded_start_leaf(req), Ok(None)))
    {
        pending.push("start_scope".to_owned());
    }
    if !matches!(crate::journal::exists_checked(common, &req.run), Ok(false)) {
        pending.push("start_journal".to_owned());
    }
    pending
}

/// Read-only list of pending request cleanups for `af doctor`.
/// Propagates `ControlError` so `af doctor` reports a corrupt control ledger (#83 #13, #113 #9).
pub fn pending_request_cleanups(common: &Path) -> Result<Vec<Value>, ControlError> {
    request_cleanups(common, None)
}

pub(crate) fn reconcile_request_cleanups(
    common: &Path,
    deadline: Instant,
) -> Result<Vec<Value>, ControlError> {
    request_cleanups(common, Some(deadline))
}

fn request_cleanups(
    common: &Path,
    reconcile_deadline: Option<Instant>,
) -> Result<Vec<Value>, ControlError> {
    let Some(ctl_state) = read(common)? else {
        return Ok(Vec::new());
    };
    let guard_ok = request_guard_is_valid(common);
    let mut out = Vec::new();
    for req_id in &ctl_state.request_order {
        if reconcile_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(ControlError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "start request scan deadline elapsed",
            )));
        }
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        let pending = if reconcile_deadline.is_none() {
            if crate::board::probe_genesis_ro(common, &req.run)
                == crate::board::GenesisProbe::Absent
            {
                pending_start_cleanup(common, req, true)
            } else {
                Vec::new()
            }
        } else if !ledger_exists(common, &req.run) {
            pending_start_cleanup(common, req, true)
        } else if !matches!(open_recorded_start_leaf(req), Ok(None)) {
            vec!["start_scope".to_owned()]
        } else {
            Vec::new()
        };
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
        start_time: owner_start_time(pid),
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

pub(crate) fn lock_evidence_readable() -> bool {
    File::open("/proc/locks")
        .and_then(|mut file| file.read(&mut [0]))
        .is_ok()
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
        if let Some((pid, _)) = flock_on_inode(line, major, minor, ino)
            && !pids.contains(&pid)
        {
            pids.push(pid);
        }
    }
    Ok(pids)
}

#[cfg(target_os = "linux")]
fn flock_on_inode(line: &str, major: u32, minor: u32, ino: u64) -> Option<(u32, bool)> {
    let mut fields = line.split_whitespace();
    let [_, "FLOCK", _, mode, pid, key, _, end] =
        std::array::from_fn(|_| fields.next().unwrap_or(""))
    else {
        return None;
    };
    let pid = pid.parse().ok()?;
    let mut dev = key.split(':');
    if u32::from_str_radix(dev.next()?, 16).ok()? != major
        || u32::from_str_radix(dev.next()?, 16).ok()? != minor
        || dev.next()?.parse::<u64>().ok()? != ino
        || dev.next().is_some()
        || (end != "EOF" && end.parse::<u64>().is_err())
        || pid == 0
    {
        return None;
    }
    Some((pid, mode == "WRITE"))
}

#[cfg(target_os = "linux")]
fn process_has_exclusive_flock(pid: u32, major: u32, minor: u32, ino: u64) -> bool {
    use std::os::unix::fs::MetadataExt;

    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    if !fs::metadata(&proc_dir).is_ok_and(|meta| meta.uid() == rustix::process::geteuid().as_raw())
    {
        return false;
    }
    let Ok(entries) = fs::read_dir(proc_dir.join("fdinfo")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        fs::read_to_string(entry.path()).is_ok_and(|info| {
            info.lines()
                .filter_map(|line| line.strip_prefix("lock:"))
                .any(|line| flock_on_inode(line, major, minor, ino) == Some((pid, true)))
        })
    })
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
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "FLOCK holder inspection requires Linux /proc/locks",
    ))
}

#[cfg(target_os = "linux")]
fn is_proc_gone(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(c)
            if c == rustix::io::Errno::NOENT.raw_os_error()
                || c == rustix::io::Errno::SRCH.raw_os_error()
    )
}

/// Checked version of `pid_outside_scope`: returns `Err` on `/proc/<pid>/cgroup` read failure
/// instead of silently treating transient I/O errors as inside-scope (#189 B4).
#[cfg(target_os = "linux")]
pub fn pid_outside_scope_checked(pid: u32) -> io::Result<bool> {
    let cg = fs::read_to_string(format!("/proc/{pid}/cgroup"))?;
    Ok(parse_cgroup_v2_path(&cg).is_none_or(|path| !cgroup_path_has_scope_segment(path)))
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PidLiveness {
    Alive { start_time: u64 },
    Stopped { start_time: u64 },
    Dead,
    Gone,
    Indeterminate,
}

#[cfg(target_os = "linux")]
fn inspect_pid_liveness(pid: u32) -> PidLiveness {
    if pid == 0 {
        return PidLiveness::Gone;
    }
    let stat = match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(s) => s,
        Err(e) if is_proc_gone(&e) => return PidLiveness::Gone,
        Err(_) => return PidLiveness::Indeterminate,
    };
    let Some(close) = stat.rfind(')') else {
        return PidLiveness::Indeterminate;
    };
    let after = stat[close + 1..].trim_start();
    let state = after.as_bytes().first().copied();
    if matches!(state, Some(b'Z' | b'X' | b'x')) {
        return PidLiveness::Dead;
    }
    // Field 22 in `/proc/<pid>/stat` is `starttime`; after `)` (field 2), index 19 (0-based) is field 22.
    let start_time = after
        .split_whitespace()
        .nth(19)
        .and_then(|t| t.parse::<u64>().ok())
        .filter(|&st| st > 0);
    let Some(st) = start_time else {
        return PidLiveness::Indeterminate;
    };
    if matches!(state, Some(b'T' | b't')) {
        PidLiveness::Stopped { start_time: st }
    } else if state.is_some() {
        PidLiveness::Alive { start_time: st }
    } else {
        PidLiveness::Indeterminate
    }
}

#[cfg(target_os = "linux")]
fn cmdline_is_internal_run_guard(pid: u32) -> io::Result<bool> {
    let bytes = fs::read(format!("/proc/{pid}/cmdline"))?;
    Ok(bytes
        .split(|&b| b == 0)
        .any(|arg| arg == b"--internal-run-guard"))
}

/// True when `pid`'s cgroup path is NOT inside a `run-*`, `role-*`, or `start-*` scope (#158 M7).
#[cfg(target_os = "linux")]
pub fn pid_outside_scope(pid: u32) -> bool {
    pid_outside_scope_checked(pid).unwrap_or(false)
}

/// Non-Linux fallback for [`pid_outside_scope`].
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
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
    match inspect_pid_liveness(pid) {
        PidLiveness::Alive { start_time: actual } => {
            start_time.is_none_or(|expected| expected > 0 && actual == expected)
        }
        _ => false,
    }
}

/// Non-Linux fallback for [`pid_is_alive_not_stopped`].
#[cfg(target_os = "macos")]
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
    let Ok(raw_pid) = i32::try_from(pid) else {
        return false;
    };
    af_sandbox::groups::proc_is_alive_not_stopped(raw_pid, start_time)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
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
    #[cfg(target_os = "macos")]
    {
        drop(file);
        let owner_name = format!("{name}.owner");
        let owner = read_owner_in_dir(&dir_fd, &owner_name);
        let boot = current_boot_id();
        if let Some(o) = owner
            && o.pid > 0
            && o.start_time > 0
            && !o.boot_id.is_empty()
            && !boot.is_empty()
            && o.boot_id == boot
            && af_sandbox::supervise::still_running(o.pid, o.start_time)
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
        json!({"held": false})
    }
    #[cfg(not(target_os = "macos"))]
    {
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RunGuardPidMeta {
    pub(crate) pid: u32,
    #[serde(default)]
    pub(crate) start_time: u64,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    #[serde(default)]
    pub(crate) since_boottime_ns: u64,
    #[serde(default)]
    pub(crate) boot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) spawner_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) spawner_start_time: Option<u64>,
}

#[cfg(target_os = "linux")]
fn read_run_guard_pid(dir_fd: &OwnedFd) -> Option<RunGuardPidMeta> {
    let fd = openat(
        dir_fd,
        "guard.pid",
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
        .take(MAX_OWNER_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_OWNER_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuardRecordFallback {
    #[cfg(target_os = "linux")]
    RequireKernel,
    Observe,
    Probe,
}

#[cfg(target_os = "linux")]
pub(crate) fn run_guard_flock_holders(
    run_dir: &Path,
    file: &File,
    fallback: GuardRecordFallback,
) -> io::Result<Vec<u32>> {
    let proc_error = match lock_file_flock_holders_checked(file) {
        Ok(holders) => return Ok(holders),
        Err(error) if guard_proc_unavailable(&error) => error,
        Err(error) => return Err(error),
    };
    let dir_fd = rustix::fs::open(
        run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if !af_sandbox::cgroup::read_scope_json_in_dir(&dir_fd, true)?
        .is_some_and(|cfg| cfg.grade == af_sandbox::cgroup::GRADE_C)
    {
        return Err(proc_error);
    }
    let Some(meta) = read_run_guard_pid(&dir_fd).filter(|meta| {
        meta.pid > 1
            && meta.pid != std::process::id()
            && meta.start_time > 0
            && meta.since_boottime_ns > 0
            && meta.since_boottime_ns <= boottime_ns()
            && !meta.boot_id.is_empty()
            && meta.boot_id == current_boot_id()
            && af_sandbox::still_running(meta.pid, meta.start_time)
    }) else {
        return Err(proc_error);
    };
    let Some(run) = run_dir.file_name() else {
        return Err(proc_error);
    };
    let cmdline = fs::read(format!("/proc/{}/cmdline", meta.pid))?;
    let mut args = cmdline.split(|&byte| byte == 0).skip(1);
    if args.next() != Some(b"reconcile")
        || args.next() != Some(b"--internal-run-guard")
        || args.next() != Some(b"--run")
        || args.next() != Some(run.as_encoded_bytes())
    {
        return Err(proc_error);
    }
    let st = fstat(file)?;
    match guard_fdinfo_holds(meta.pid, &st) {
        Ok(true) if af_sandbox::still_running(meta.pid, meta.start_time) => {
            return Ok(vec![meta.pid]);
        }
        Err(error)
            if fallback != GuardRecordFallback::RequireKernel && guard_proc_unavailable(&error) => {
        }
        _ => return Err(proc_error),
    }
    let pinned = || {
        statat(&dir_fd, "guard.lock", AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|now| (now.st_dev, now.st_ino) == (st.st_dev, st.st_ino))
    };
    if !pinned() {
        return Err(proc_error);
    }
    if fallback == GuardRecordFallback::Probe {
        match file.try_lock() {
            Ok(()) => {
                file.unlock()?;
                return Ok(Vec::new());
            }
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
    if !pinned()
        || read_run_guard_pid(&dir_fd).as_ref() != Some(&meta)
        || !af_sandbox::still_running(meta.pid, meta.start_time)
    {
        return Err(proc_error);
    }
    Ok(vec![meta.pid])
}

#[cfg(target_os = "linux")]
fn guard_proc_unavailable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound | io::ErrorKind::Unsupported
    )
}

#[cfg(target_os = "linux")]
fn guard_fdinfo_holds(pid: u32, st: &rustix::fs::Stat) -> io::Result<bool> {
    let major = rustix::fs::major(st.st_dev);
    let minor = rustix::fs::minor(st.st_dev);
    let mut unavailable = None;
    for entry in fs::read_dir(format!("/proc/{pid}/fdinfo"))? {
        let info = match entry.and_then(|entry| fs::read_to_string(entry.path())) {
            Ok(info) => info,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                unavailable = Some(error);
                continue;
            }
        };
        if info
            .lines()
            .filter_map(|line| line.strip_prefix("lock:"))
            .any(|line| {
                flock_on_inode(line, major, minor, st.st_ino)
                    .is_some_and(|(holder, _)| holder == pid)
            })
        {
            return Ok(true);
        }
    }
    unavailable.map_or(Ok(false), Err)
}

/// True if a valid run-level recovery guard currently holds `<run_dir>/guard.lock`
/// (CONTRACTS.md §6.6; strictly read-only, never calls `try_lock()`, FIFO/symlink-safe,
/// requires non-zero `start_time`, valid `boot_id`, not stopped, outside-scope, and <150s).
/// Atomically write `name` inside `dir_fd` via `O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC` temp
/// file + `fsync` + `renameat` (CONTRACTS.md §6.6, #179 B13). Never follows symlinks or FIFOs.
pub(crate) fn write_file_in_dirfd_atomic(
    dir_fd: &rustix::fd::OwnedFd,
    name: &str,
    bytes: &[u8],
) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, fsync, openat, renameat, unlinkat};
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NONCE: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let mut last_err = None;
    for attempt in 0..16u32 {
        let seq = NONCE.fetch_add(1, Ordering::Relaxed);
        let tmp = format!(".{name}.{pid}.{seq}.{attempt}.tmp");
        match openat(
            dir_fd,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => {
                let mut f = File::from(fd);
                if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
                    let _ = unlinkat(dir_fd, tmp.as_str(), rustix::fs::AtFlags::empty());
                    return Err(e);
                }
                drop(f);
                if let Err(e) = renameat(dir_fd, tmp.as_str(), dir_fd, name) {
                    let _ = unlinkat(dir_fd, tmp.as_str(), rustix::fs::AtFlags::empty());
                    return Err(e.into());
                }
                let _ = fsync(dir_fd);
                return Ok(());
            }
            Err(rustix::io::Errno::EXIST) => {
                last_err = Some(io::Error::from(io::ErrorKind::AlreadyExists));
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("temp file collision")))
}

/// Classified state of `<run_dir>/guard.lock` and its holder (CONTRACTS.md §6.6, #179 B12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GuardLockState {
    Vacant,
    Valid {
        pid: u32,
        start_time: u64,
    },
    /// Live, non-stopped, outside-scope process holds `guard.lock` and started <2s ago,
    /// still completing its initial `guard.pid` write (must NOT be evicted!).
    #[allow(dead_code)]
    Starting {
        pid: u32,
        start_time: Option<u64>,
    },
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Invalid {
        pid: u32,
        start_time: Option<u64>,
    },
    /// Could not inspect `/proc/locks` or open dirfd safely (fail-safe: do not kill blindly).
    Indeterminate,
}

/// Inspect `<run_dir>/guard.lock` + `guard.pid` via dirfd `O_NOFOLLOW`.
pub(crate) fn inspect_guard_lock_state(
    run_dir: &Path,
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            unused_variables,
            reason = "only Linux probes recorded guard owners here"
        )
    )]
    fallback: GuardRecordFallback,
) -> GuardLockState {
    use rustix::fs::{Mode, OFlags, open, openat};
    let Ok(dir_fd) = open(
        run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return GuardLockState::Indeterminate;
    };
    let fd = match openat(
        &dir_fd,
        "guard.lock",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return GuardLockState::Vacant,
        Err(_) => return GuardLockState::Indeterminate,
    };
    let file = File::from(fd);
    #[cfg(target_os = "macos")]
    {
        drop(file);
        let meta = openat(
            &dir_fd,
            "guard.pid",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()
        .and_then(|pfd| {
            let st = rustix::fs::fstat(&pfd).ok()?;
            if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
                return None;
            }
            let mut buf = Vec::new();
            use std::io::Read as _;
            File::from(pfd)
                .take(MAX_OWNER_BYTES + 1)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() as u64 > MAX_OWNER_BYTES {
                return None;
            }
            serde_json::from_slice::<RunGuardPidMeta>(&buf).ok()
        });
        let Some(m) = meta else {
            return GuardLockState::Vacant;
        };
        if m.pid == 0 || m.start_time == 0 || m.boot_id.is_empty() {
            return GuardLockState::Vacant;
        }
        let cur_boot = current_boot_id();
        if cur_boot.is_empty() {
            return GuardLockState::Indeterminate;
        }
        if m.boot_id != cur_boot || !af_sandbox::supervise::still_running(m.pid, m.start_time) {
            return GuardLockState::Vacant;
        }
        if !crate::seams::disabled("guard_validity") && m.since_boottime_ns > 0 {
            let age = boottime_ns().saturating_sub(m.since_boottime_ns);
            if age >= GUARD_MAX_AGE_NS {
                return GuardLockState::Invalid {
                    pid: m.pid,
                    start_time: Some(m.start_time),
                };
            }
        }
        GuardLockState::Valid {
            pid: m.pid,
            start_time: m.start_time,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(target_os = "linux")]
        let holders = run_guard_flock_holders(run_dir, &file, fallback);
        #[cfg(not(target_os = "linux"))]
        let holders = {
            let _ = fallback;
            lock_file_flock_holders_checked(&file)
        };
        let Ok(holders) = holders else {
            return GuardLockState::Indeterminate;
        };
        let Some(&holder_pid) = holders.first() else {
            return GuardLockState::Vacant;
        };
        #[cfg(not(target_os = "linux"))]
        {
            let holder_st = af_sandbox::supervise::start_time_of(holder_pid);
            GuardLockState::Valid {
                pid: holder_pid,
                start_time: holder_st.unwrap_or(0),
            }
        }
        #[cfg(target_os = "linux")]
        {
            inspect_guard_linux(&dir_fd, &file, holder_pid)
        }
    }
}

#[cfg(target_os = "linux")]
fn inspect_guard_linux(dir_fd: &OwnedFd, file: &File, holder_pid: u32) -> GuardLockState {
    {
        if crate::seams::disabled("guard_validity") {
            let holder_st = af_sandbox::supervise::start_time_of(holder_pid);
            return GuardLockState::Valid {
                pid: holder_pid,
                start_time: holder_st.unwrap_or(0),
            };
        }
        let liveness = inspect_pid_liveness(holder_pid);
        let (holder_stopped, holder_st) = match liveness {
            PidLiveness::Alive { start_time } => (false, start_time),
            PidLiveness::Stopped { start_time } => (true, start_time),
            PidLiveness::Dead | PidLiveness::Gone => {
                if lock_file_flock_holders_checked(file).is_ok_and(|h| h.is_empty()) {
                    return GuardLockState::Vacant;
                }
                return GuardLockState::Indeterminate;
            }
            PidLiveness::Indeterminate => return GuardLockState::Indeterminate,
        };
        let outside = match pid_outside_scope_checked(holder_pid) {
            Ok(v) => v,
            Err(e) if is_proc_gone(&e) => {
                if lock_file_flock_holders_checked(file).is_ok_and(|h| h.is_empty()) {
                    return GuardLockState::Vacant;
                }
                return GuardLockState::Indeterminate;
            }
            Err(_) => return GuardLockState::Indeterminate,
        };

        let meta = read_run_guard_pid(dir_fd);

        if holder_stopped || !outside {
            return GuardLockState::Invalid {
                pid: holder_pid,
                start_time: Some(holder_st),
            };
        }

        if let Some(m) = meta
            && m.pid == holder_pid
            && m.start_time > 0
            && !m.boot_id.is_empty()
        {
            let cur_boot = current_boot_id();
            if cur_boot.is_empty() {
                return GuardLockState::Indeterminate;
            }
            if m.boot_id != cur_boot || m.start_time != holder_st {
                return GuardLockState::Invalid {
                    pid: holder_pid,
                    start_time: Some(holder_st),
                };
            }
            let now = boottime_ns();
            let age = now.saturating_sub(m.since_boottime_ns);
            if m.since_boottime_ns > 0 && age >= GUARD_MAX_AGE_NS {
                return GuardLockState::Invalid {
                    pid: holder_pid,
                    start_time: Some(holder_st),
                };
            }
            return GuardLockState::Valid {
                pid: m.pid,
                start_time: m.start_time,
            };
        }

        // No valid matching `guard.pid`: avoid misclassifying brief non-guard `try_lock` holders
        // (e.g. `cleanup_stale_files_in_run_dir` or concurrent cleanup) as invalid guards (#190 m12).
        let is_guard_proc = match cmdline_is_internal_run_guard(holder_pid) {
            Ok(v) => v,
            Err(e) if is_proc_gone(&e) => {
                if lock_file_flock_holders_checked(file).is_ok_and(|h| h.is_empty()) {
                    return GuardLockState::Vacant;
                }
                return GuardLockState::Indeterminate;
            }
            Err(_) => return GuardLockState::Indeterminate,
        };
        let now_ticks = boottime_ns() / 10_000_000;
        let age_ticks = now_ticks.saturating_sub(holder_st);
        if !is_guard_proc {
            if age_ticks < 1000 {
                return GuardLockState::Starting {
                    pid: holder_pid,
                    start_time: Some(holder_st),
                };
            }
            return GuardLockState::Invalid {
                pid: holder_pid,
                start_time: Some(holder_st),
            };
        }
        if age_ticks < 200 {
            return GuardLockState::Starting {
                pid: holder_pid,
                start_time: Some(holder_st),
            };
        }
        GuardLockState::Invalid {
            pid: holder_pid,
            start_time: Some(holder_st),
        }
    }
}

pub fn run_guard_is_valid(run_dir: &Path) -> bool {
    matches!(
        inspect_guard_lock_state(run_dir, GuardRecordFallback::Observe),
        GuardLockState::Valid { .. }
    )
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
pub(crate) fn apply_xdg_runtime_fallback(cmd: &mut std::process::Command) {
    if std::env::var_os("XDG_RUNTIME_DIR").is_none_or(|v| v.is_empty()) {
        let uid = rustix::process::geteuid().as_raw();
        let fallback = format!("/run/user/{uid}");
        if Path::new(&fallback).join("systemd").exists()
            || Path::new(&fallback).join("bus").exists()
        {
            cmd.env("XDG_RUNTIME_DIR", fallback);
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn run_systemctl_bounded(args: &[&str], deadline: Instant) -> Option<i32> {
    let bin = fixed_systemctl_path()?;
    let mut cmd = std::process::Command::new(bin);
    apply_xdg_runtime_fallback(&mut cmd);
    if Instant::now() >= deadline {
        return None;
    }
    let mut child = cmd
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(20)));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Inspect whether `target_run` has any cancelled (tombstoned) start request in `control.jsonl`,
/// returning `Ok(None)` if not tombstoned, `Ok(Some(pending_items))` if tombstoned (empty if
/// already cleaned up), or `Err` on unreadable/corrupt `control.jsonl` (#189 #18).
pub(crate) fn run_tombstone_status(ctl: &ControlState, run: &str) -> bool {
    ctl.request_ids_by_run
        .get(run)
        .is_some_and(|ids| ids.iter().any(|id| ctl.cancelled_by_id.contains_key(id)))
}

/// True if `systemd --user` is reachable in either `running` or `degraded` state
/// (fixed system `systemctl`, bounded by `deadline.min(now + 1s)`; CONTRACTS.md §3.10, §6.6).
pub fn systemd_user_timer_available() -> bool {
    systemd_user_timer_available_until(Instant::now() + Duration::from_secs(1))
}

pub fn systemd_user_timer_available_until(deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let Some(bin) = fixed_systemctl_path() else {
            return false;
        };
        let mut cmd = std::process::Command::new(bin);
        apply_xdg_runtime_fallback(&mut cmd);
        let Ok(mut child) = cmd
            .args(["--user", "is-system-running"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return false;
        };
        let dl = deadline.min(Instant::now() + Duration::from_secs(1));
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
        let _ = deadline;
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum TimerUnitState {
    Absent,
    Active,
    Inactive,
    Indeterminate,
}

/// Inspect `timer.unit` inside an already-pinned `dir_fd` via fixed `systemctl --user is-active` (#189 #13).
#[cfg(target_os = "linux")]
pub(crate) fn timer_unit_state_bounded_in_dirfd(
    dir_fd: &OwnedFd,
    expected_run: Option<&str>,
    deadline: Instant,
) -> TimerUnitState {
    use rustix::fs::{Mode, OFlags, openat};
    let fd = match openat(
        dir_fd,
        "timer.unit",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return TimerUnitState::Absent,
        Err(_) => return TimerUnitState::Indeterminate,
    };
    let Ok(st) = rustix::fs::fstat(&fd) else {
        return TimerUnitState::Indeterminate;
    };
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return TimerUnitState::Indeterminate;
    }
    let mut bytes = Vec::new();
    use std::io::Read as _;
    if File::from(fd).take(4097).read_to_end(&mut bytes).is_err() || bytes.len() > 4096 {
        return TimerUnitState::Indeterminate;
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return TimerUnitState::Inactive;
    };
    let unit = text.trim();
    if unit.is_empty() || unit.starts_with('-') || unit.bytes().any(|b| b == 10 || b == 0) {
        return TimerUnitState::Inactive;
    }
    if let Some(exp) = expected_run {
        let base = unit.strip_suffix(".timer").unwrap_or(unit);
        if base != format!("afdesk-reconcile-{exp}") {
            return TimerUnitState::Inactive;
        }
    }
    let timer_name = if unit.ends_with(".timer") {
        unit.to_owned()
    } else {
        format!("{unit}.timer")
    };
    let cap = deadline.min(Instant::now() + Duration::from_millis(500));
    match run_systemctl_bounded(&["--user", "is-active", "--quiet", &timer_name], cap) {
        Some(0) => TimerUnitState::Active,
        Some(3) | Some(4) => TimerUnitState::Inactive,
        _ => TimerUnitState::Indeterminate,
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn timer_unit_state_bounded_in_dirfd(
    _dir_fd: &OwnedFd,
    _expected_run: Option<&str>,
    _deadline: Instant,
) -> TimerUnitState {
    TimerUnitState::Absent
}

#[cfg(target_os = "linux")]
fn timer_unit_state_bounded(run_dir: &Path, deadline: Instant) -> TimerUnitState {
    use rustix::fs::{Mode, OFlags, open};
    let Ok(dir_fd) = open(
        run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return TimerUnitState::Indeterminate;
    };
    let expected = run_dir.file_name().and_then(|n| n.to_str());
    timer_unit_state_bounded_in_dirfd(&dir_fd, expected, deadline)
}

#[cfg(not(target_os = "linux"))]
fn timer_unit_state_bounded(_run_dir: &Path, _deadline: Instant) -> TimerUnitState {
    TimerUnitState::Absent
}

pub fn timer_unit_is_active_until(run_dir: &Path, deadline: Instant) -> bool {
    timer_unit_state_bounded(run_dir, deadline) == TimerUnitState::Active
}

pub fn timer_unit_is_active_bounded(run_dir: &Path, cap: Duration) -> bool {
    timer_unit_is_active_until(run_dir, Instant::now() + cap)
}

pub fn self_sha256() -> String {
    af_install::self_exe()
        .ok()
        .and_then(|p| fs::read(p).ok())
        .map(|bytes| sha256_hex(&bytes))
        .unwrap_or_default()
}

/// `self: {exe, sha256, version}` of the actual executing handler binary (CONTRACTS.md §3.7, §3.10, §14).
pub fn self_info_json() -> Value {
    let exe_resolved = af_install::self_exe_resolved()
        .or_else(|_| std::env::current_exe())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let exe = if af_core::secret::secret_shaped(&exe_resolved).is_some() {
        "<withheld>".to_owned()
    } else {
        exe_resolved
    };
    json!({
        "exe": exe,
        "sha256": self_sha256(),
        "version": crate::VERSION,
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const REARM_CAP: u64 = 20;

/// Per-run serialized (flock) & dirfd-atomic re-arm counter (cap = 20, CONTRACTS.md §6.6).
/// Fail-closed: if `reconcile.rearm` exists and is corrupt/unreadable or atomic write fails,
/// returns `Err(...)` so callers do NOT re-arm indefinitely (#179 M15).
pub(crate) fn read_rearm_counter_in_dirfd(dir_fd: &OwnedFd) -> io::Result<u64> {
    use rustix::fs::{Mode, OFlags, openat};
    use std::io::Read as _;
    match openat(
        dir_fd,
        "reconcile.rearm",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => {
            let st = rustix::fs::fstat(&fd)?;
            if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
                return Err(io::Error::other("reconcile.rearm is not a regular file"));
            }
            let mut buf = Vec::new();
            File::from(fd).take(65).read_to_end(&mut buf)?;
            if buf.len() > 64 {
                return Err(io::Error::other("reconcile.rearm oversized"));
            }
            let text = std::str::from_utf8(&buf)
                .map_err(|_| io::Error::other("reconcile.rearm invalid utf-8"))?;
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Err(io::Error::other("reconcile.rearm empty"));
            }
            trimmed
                .parse::<u64>()
                .map_err(|_| io::Error::other("reconcile.rearm invalid integer"))
        }
        Err(rustix::io::Errno::NOENT) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

/// Increment (or reset) `reconcile.rearm` while caller ALREADY holds `reconcile.rearm.lock` on `dir_fd`.
pub(crate) fn bump_rearm_counter_under_lock_in_dirfd(
    dir_fd: &OwnedFd,
    reset: bool,
) -> io::Result<u64> {
    use rustix::fs::{AtFlags, unlinkat};
    if reset {
        match unlinkat(dir_fd, "reconcile.rearm", AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => return Ok(0),
            Err(e) => return Err(e.into()),
        }
    }
    let next = read_rearm_counter_in_dirfd(dir_fd)?.saturating_add(1);
    write_file_in_dirfd_atomic(dir_fd, "reconcile.rearm", format!("{next}\n").as_bytes())?;
    Ok(next)
}

#[cfg(test)]
pub(crate) fn bump_rearm_counter(common: &Path, target_run: &str, reset: bool) -> io::Result<u64> {
    bump_rearm_counter_until(
        common,
        target_run,
        reset,
        Instant::now() + Duration::from_secs(1),
    )
}

pub(crate) fn bump_rearm_counter_until(
    common: &Path,
    target_run: &str,
    reset: bool,
    deadline: Instant,
) -> io::Result<u64> {
    use rustix::fs::{AtFlags, Mode, OFlags, open, openat};
    let af_fd = open(
        common.join("agent-flow"),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let runs_fd = openat(
        &af_fd,
        "runs",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let dir_fd = openat(
        &runs_fd,
        target_run,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if reset
        && matches!(
            rustix::fs::statat(&dir_fd, "reconcile.rearm", AtFlags::SYMLINK_NOFOLLOW,),
            Err(rustix::io::Errno::NOENT)
        )
    {
        return Ok(0);
    }
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "reconcile.rearm.lock deadline expired",
        ));
    }
    let lock_fd = openat(
        &dir_fd,
        "reconcile.rearm.lock",
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let lock_file = File::from(lock_fd);
    let dl = deadline.min(Instant::now() + Duration::from_secs(1));
    loop {
        match lock_file.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if Instant::now() < dl => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "reconcile.rearm.lock busy",
                ));
            }
        }
    }
    let res = bump_rearm_counter_under_lock_in_dirfd(&dir_fd, reset);
    let _ = lock_file;
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorded_provider_id_is_read_whether_or_not_it_can_start_today() {
        let read = |provider: &str| {
            let (mut raw, hash) = seal_control_line(
                1,
                GENESIS,
                "control.created",
                json!({"schema": 1, "scope": "repo"}),
            );
            let request = json!({
                "request_id": "0194b8c0-1234-7000-8000-000000000001", "origin": "card:demo",
                "run": "0194b8c0-1234-7000-8000-000000000002", "provider": provider, "by": "human",
            });
            raw.extend(seal_control_line(2, &hash, "start.requested", request).0);
            parse_control_bytes(&raw)
        };
        for id in ["claude", "codex", "agy", "future_cli-2"] {
            assert!(read(id).is_ok(), "{id:?}");
        }
        for other in ["", "Claude", "claude ", "-x", "../x", "a/b"] {
            assert!(read(other).is_err(), "{other:?}");
        }
    }

    #[test]
    fn global_control_verifies_genesis_and_chain() {
        let (genesis, hash) = seal_control_line(
            1,
            GENESIS,
            "control.created",
            json!({"schema": 1, "scope": "global"}),
        );
        let (added, _) = seal_control_line(
            2,
            &hash,
            "project.added",
            json!({"id": "34", "path": "/repo", "by": "human"}),
        );
        let verified = parse_scoped_control_bytes(&[genesis.clone(), added].concat(), "global")
            .expect("valid global chain");
        assert!(
            matches!(&verified.records[1].payload, ControlPayload::ProjectAdded { id, path }
            if id == "34" && path == Path::new("/repo"))
        );

        for (payload, why) in [
            (
                json!({"schema": 2, "scope": "global"}),
                "unsupported control schema",
            ),
            (
                json!({"schema": 1, "scope": "repo"}),
                "unexpected control scope",
            ),
        ] {
            let (wrong, _) = seal_control_line(1, GENESIS, "control.created", payload);
            let error = parse_scoped_control_bytes(&wrong, "global").unwrap_err();
            assert!(error.to_string().contains(why));
        }

        let (disconnected, _) =
            seal_control_line(2, GENESIS, "project.removed", json!({"id": "34"}));
        let error = parse_scoped_control_bytes(&[genesis.clone(), disconnected].concat(), "global")
            .unwrap_err();
        assert!(error.to_string().contains("prev_hash mismatch"));

        let mut tampered: Value = serde_json::from_slice(&genesis).unwrap();
        tampered["payload"]["schema"] = json!(2);
        let error =
            parse_scoped_control_bytes(crate::line(&tampered).as_bytes(), "global").unwrap_err();
        assert!(error.to_string().contains("hash mismatch"));
    }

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
    fn hold_set_generation_must_advance_after_clear() {
        let dir = std::env::temp_dir().join(format!("af-hold-generation-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let lock = TimedLock::acquire(
            &control_lock_path(&dir),
            "hold-test",
            Duration::from_secs(1),
            HolderKillPolicy::Never,
        )
        .unwrap();
        for bad_initial in [0, 2] {
            let result = append_under_lock(
                &dir,
                &lock,
                "hold.set",
                json!({"gen": bad_initial, "mode": "cancel", "by": "human"}),
            );
            assert!(matches!(result, Err(ControlError::Corrupt(_))));
        }
        append_under_lock(
            &dir,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "cancel", "by": "human"}),
        )
        .unwrap();
        append_under_lock(&dir, &lock, "hold.cleared", json!({"gen": 1})).unwrap();
        for bad_next in [0, 1, 3] {
            let result = append_under_lock(
                &dir,
                &lock,
                "hold.set",
                json!({"gen": bad_next, "mode": "cancel", "by": "human"}),
            );
            assert!(matches!(result, Err(ControlError::Corrupt(_))));
        }
        append_under_lock(
            &dir,
            &lock,
            "hold.set",
            json!({"gen": 2, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        assert_eq!(check_held(&dir).unwrap().unwrap().r#gen, 2);
        drop(lock);
        fs::remove_dir_all(&dir).unwrap();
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
    fn start_scope_pins_distinguish_manual_and_delegated_requests_at_the_same_path() {
        let common = std::env::temp_dir().join(crate::start::nonce().unwrap());
        fs::create_dir(&common).unwrap();
        let lock = TimedLock::acquire(
            &control_lock_path(&common),
            "test",
            Duration::from_secs(5),
            HolderKillPolicy::Never,
        )
        .unwrap();
        let root = "/sys/fs/cgroup/user.slice/user-501.slice/user@501.service/app.slice/afdesk-root.service/afdesk";
        for (id, delegated) in [
            ("0196f3a0-1111-7222-8333-444444444443", false),
            ("0196f3a0-1111-7222-8333-444444444444", true),
        ] {
            let run = crate::start::uuidv7().unwrap();
            let payload = json!({"request_id": id, "origin": "", "run": run, "scope_root": root, "by": "human"});
            pin_start_scope(&common, &lock, id, &run, root, delegated).unwrap();
            assert_eq!(
                pin_start_scope(&common, &lock, id, &run, root, !delegated)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::AlreadyExists
            );
            let ctl =
                append_under_lock(&common, &lock, "start.requested", payload.clone()).unwrap();
            let request = ctl.request(id).unwrap();
            assert_eq!(
                read_start_scope_pin(&common, request).unwrap(),
                Some(delegated)
            );
            let raw: Value = serde_json::from_slice(
                ctl.raw_bytes
                    .split(|b| *b == b'\n')
                    .rfind(|line| !line.is_empty())
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(raw["payload"], payload);
            assert_eq!(raw.as_object().unwrap().len(), 6);

            let mut different_run = request.clone();
            different_run.run = crate::start::uuidv7().unwrap();
            assert_eq!(read_start_scope_pin(&common, &different_run).unwrap(), None);
            fs::copy(
                runtime_dir_path(&common).join(start_scope_pin_name(id, &run).unwrap()),
                runtime_dir_path(&common)
                    .join(start_scope_pin_name(id, &different_run.run).unwrap()),
            )
            .unwrap();
            assert!(read_start_scope_pin(&common, &different_run).is_err());
        }
        drop(lock);
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn reads_legacy_start_scope_mode_only_from_the_hashed_envelope() {
        let request_id = "0196f3a0-1111-7222-8333-444444444443";
        let (genesis, prev) = seal_control_line(
            1,
            GENESIS,
            "control.created",
            json!({"schema": 1, "scope": "repo"}),
        );
        let payload = json!({
            "request_id": request_id,
            "origin": "",
            "run": "0196f3a0-1111-7222-8333-999999999991",
            "scope_root": "/sys/fs/cgroup/afdesk",
            "by": "human"
        });
        let (line, _) = seal_control_line(2, &prev, "start.requested", payload.clone());
        let mut row: Value = serde_json::from_slice(&line).unwrap();
        row["scope_delegated"] = json!(true);
        let bytes = |row: &Value| [&genesis[..], &canonical(row), b"\n"].concat();
        assert!(parse_control_bytes(&bytes(&row)).is_err());
        let seal = |row: &mut Value| {
            row.as_object_mut().unwrap().remove("hash");
            row["hash"] = json!(sha256_hex(&canonical(row)));
        };
        seal(&mut row);
        let legacy = bytes(&row);
        let state = parse_control_bytes(&legacy).unwrap();
        let request = state.request(request_id).unwrap();
        assert_eq!(request.scope_delegated, Some(true));
        assert_eq!(serde_json::to_value(request).unwrap(), payload);
        assert_eq!(state.raw_bytes, legacy);
        row["scope_delegated"] = json!("true");
        seal(&mut row);
        assert!(parse_control_bytes(&bytes(&row)).is_err());
        row["scope_delegated"] = json!(true);
        row["payload"].as_object_mut().unwrap().remove("scope_root");
        seal(&mut row);
        assert!(parse_control_bytes(&bytes(&row)).is_err());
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
        let payload = json!({
            "request_id": "0196f3a0-1111-7222-8333-444444444444",
            "origin": "card:u1",
            "run": "0196f3a0-2222-7333-8444-555555555555",
            "scope_root": "/sys/fs/cgroup/manual",
            "by": "human"
        });
        let st1 = append_under_lock(&common, &lock, "start.requested", payload.clone()).unwrap();
        assert_eq!(st1.records.len(), 2);
        assert_eq!(st1.records[0].kind, "control.created");
        assert_eq!(st1.records[1].kind, "start.requested");
        assert_eq!(st1.records[1].prev_hash, st1.records[0].hash);
        let mut old_envelope = json!({
            "seq": 2,
            "type": "start.requested",
            "ts": st1.records[1].ts,
            "prev_hash": st1.records[0].hash,
            "payload": payload,
        });
        old_envelope["hash"] = json!(sha256_hex(&canonical(&old_envelope)));
        let mut old_bytes = canonical(&old_envelope);
        old_bytes.push(b'\n');
        let first_newline = st1.raw_bytes.iter().position(|b| *b == b'\n').unwrap();
        assert_eq!(&st1.raw_bytes[first_newline + 1..], old_bytes);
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

    #[test]
    fn step4_detects_some_to_none_owner_disappearance_before_kill() {
        assert!(step4_owner_changed(Some(12345), None));
        assert!(step4_owner_changed(Some(12345), Some(12346)));
        assert!(!step4_owner_changed(Some(12345), Some(12345)));
        assert!(!step4_owner_changed(None, None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn after_wait_or_age_evicts_holder_without_owner_sidecar() {
        let dir = std::env::temp_dir().join(format!("af-ctl-missing-owner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let lock_path = dir.join("work.lock");
        let ready = dir.join("ready");
        let mut child = std::process::Command::new("python3")
            .args([
                "-c",
                &format!(
                    "import fcntl, os, pathlib, time; fd = os.open({:?}, os.O_RDWR | os.O_CREAT, 0o600); fcntl.flock(fd, fcntl.LOCK_EX); pathlib.Path({:?}).write_text('1'); time.sleep(30)",
                    lock_path, ready
                ),
            ])
            .spawn()
            .unwrap();
        let wait_dl = Instant::now() + Duration::from_secs(5);
        while !ready.is_file() && Instant::now() < wait_dl {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.is_file(), "holder did not acquire flock");
        assert!(!owner_path_for(&lock_path).exists());

        let acq = TimedLock::acquire_until(
            &lock_path,
            "test-waiter",
            Instant::now() + Duration::from_secs(4),
            HolderKillPolicy::AfterWaitOrAge(Duration::from_millis(120)),
        );
        assert!(
            acq.is_ok(),
            "AfterWaitOrAge must evict ownerless holder: {:?}",
            acq.err()
        );
        let st = child.wait().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(
                st.signal(),
                Some(9),
                "expected SIGKILL on holder, got {st:?}"
            );
        }
        drop(acq);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scope_segment_matching_ignores_v1_lines_and_systemd_unit_suffixes() {
        let hybrid = "1:name=systemd:/afdesk-dev/run-0194b8c0-1234-7000-8000-000000000099/worker-1\n0::/user.slice/user-501.slice/session-4.scope\n";
        assert_eq!(
            parse_cgroup_v2_path(hybrid),
            Some("/user.slice/user-501.slice/session-4.scope")
        );
        assert!(!cgroup_path_has_scope_segment(
            parse_cgroup_v2_path(hybrid).unwrap()
        ));

        for non_af in [
            "/user.slice/role-custom/session-4.scope",
            "/user.slice/role-custom/session-4",
            "/afdesk-dev/role-pm-proj1/session-4.scope",
            "/system.slice/role-pm-proj1.service",
            "/user.slice/run-u123456.scope",
            "/system.slice/start-0194b8c0-1234-7000-8000-000000000099/unit.scope",
            "/afdesk-dev/start-019600000000",
        ] {
            assert!(
                !cgroup_path_has_scope_segment(non_af),
                "unexpected match for non-af path {non_af:?}"
            );
        }

        for af_path in [
            "/afdesk-dev/run-0194b8c0-1234-7000-8000-000000000099/worker-1",
            "/user.slice/run-0194b8c0-1234-7000-8000-000000000099/x.scope",
            "/user.slice/user-1000.slice/afdesk-dev/run-0194b8c0-1234-7000-8000-000000000099",
            "/afdesk-dev/role-pm-proj1/session-1",
            "/afdesk-dev/role-orchestrator-global",
            "/afdesk-dev/start-0194b8c0-1234-7000-8000-000000000099",
            "/afdesk-dev/start-01960000-000",
        ] {
            assert!(
                cgroup_path_has_scope_segment(af_path),
                "expected match for AF path {af_path:?}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_record_only_eviction_skips_stale_start_time_and_kills_matching_owner() {
        let dir =
            std::env::temp_dir().join(format!("af-ctl-macos-record-evict-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let lock_path = dir.join("work.lock");
        let ready = dir.join("ready");
        let mut child = std::process::Command::new("python3")
            .args([
                "-c",
                &format!(
                    "import fcntl, os, pathlib, time; fd = os.open({:?}, os.O_RDWR | os.O_CREAT, 0o600); fcntl.flock(fd, fcntl.LOCK_EX); pathlib.Path({:?}).write_text('1'); time.sleep(30)",
                    lock_path, ready
                ),
            ])
            .spawn()
            .unwrap();
        let wait_dl = Instant::now() + Duration::from_secs(5);
        while !ready.is_file() && Instant::now() < wait_dl {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.is_file(), "holder did not acquire flock");

        let acq_missing = TimedLock::acquire_until(
            &lock_path,
            "test-waiter",
            Instant::now() + Duration::from_millis(250),
            HolderKillPolicy::AfterWaitOrAge(Duration::from_millis(50)),
        );
        assert!(
            acq_missing.is_err(),
            "ownerless holder must NOT be killed on macOS"
        );
        assert!(child.try_wait().unwrap().is_none());

        let child_pid = child.id();
        let actual_st = af_sandbox::supervise::start_time_of(child_pid).unwrap();
        let dir_fd = rustix::fs::open(
            &dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .unwrap();
        let stale_owner = LockOwner {
            pid: child_pid,
            start_time: actual_st.saturating_add(1),
            verb: "stale".to_owned(),
            since_boottime_ns: boottime_ns(),
            boot_id: current_boot_id(),
        };
        write_owner_atomic_in_dir(&dir_fd, "work.lock.owner", &stale_owner).unwrap();
        let acq_stale = TimedLock::acquire_until(
            &lock_path,
            "test-waiter",
            Instant::now() + Duration::from_millis(250),
            HolderKillPolicy::AfterWaitOrAge(Duration::from_millis(50)),
        );
        assert!(
            acq_stale.is_err(),
            "stale start_time owner must NOT be killed on macOS"
        );
        assert!(child.try_wait().unwrap().is_none());

        let live_owner = LockOwner {
            pid: child_pid,
            start_time: actual_st,
            verb: "live".to_owned(),
            since_boottime_ns: boottime_ns(),
            boot_id: current_boot_id(),
        };
        write_owner_atomic_in_dir(&dir_fd, "work.lock.owner", &live_owner).unwrap();
        let acq_match = TimedLock::acquire_until(
            &lock_path,
            "test-waiter",
            Instant::now() + Duration::from_secs(4),
            HolderKillPolicy::AfterWaitOrAge(Duration::from_millis(50)),
        );
        assert!(
            acq_match.is_ok(),
            "matching live owner must be evicted: {:?}",
            acq_match.err()
        );
        let st = child.wait().unwrap();
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(st.signal(), Some(9));
        }
        drop(acq_match);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_requested_exec_args_roundtrips_and_tolerates_legacy_bytes() {
        let with_args = StartRequested {
            request_id: "0194b8c0-1234-7000-8000-000000000001".to_owned(),
            origin: "card:demo".to_owned(),
            run: "0194b8c0-1234-7000-8000-000000000002".to_owned(),
            title: None,
            provider: Some("claude".to_owned()),
            host: None,
            start_args: None,
            reuse_checkout: None,
            scope_root: None,
            scope_delegated: None,
            exec_args: Some(vec!["--model".to_owned(), "claude-opus-4-5".to_owned()]),
            by: "human".to_owned(),
        };
        let (g_line, g_hash) = seal_control_line(
            1,
            GENESIS,
            "control.created",
            json!({"schema":1,"scope":"repo"}),
        );
        let line1 = seal_control_line(
            2,
            &g_hash,
            "start.requested",
            serde_json::to_value(&with_args).unwrap(),
        )
        .0;
        let mut raw = g_line.clone();
        raw.extend_from_slice(&line1);
        let parsed = parse_control_bytes(&raw).unwrap();
        let got = parsed.request(&with_args.request_id).unwrap();
        assert_eq!(got.exec_args, with_args.exec_args);

        let without_args = StartRequested {
            exec_args: None,
            ..with_args.clone()
        };
        let encoded_without = serde_json::to_value(&without_args).unwrap();
        assert!(encoded_without.get("exec_args").is_none());

        let legacy = format!("ghp_{}", "a1b2c3d4e5".repeat(4));
        let mut legacy_val = serde_json::to_value(&with_args).unwrap();
        legacy_val["exec_args"] = json!(["--token", legacy]);
        let legacy_line = seal_control_line(2, &g_hash, "start.requested", legacy_val).0;
        let mut legacy_raw = g_line;
        legacy_raw.extend_from_slice(&legacy_line);
        let parsed_legacy = parse_control_bytes(&legacy_raw).unwrap();
        assert_eq!(
            parsed_legacy
                .request(&with_args.request_id)
                .unwrap()
                .exec_args
                .as_deref(),
            Some(&["--token".to_owned(), legacy][..])
        );
    }

    #[test]
    fn empty_start_scope_reports_populated_and_rmdir_outcomes() {
        use StartScopeRemoval::{Noop, Pending, Removed};

        let dl = Instant::now() + Duration::from_secs(10);
        let no_removal = || panic!("this scope must not be removed");
        assert_eq!(remove_empty_start_leaf(Ok(true), no_removal, dl), Noop);
        assert_eq!(
            remove_empty_start_leaf(Err(io::Error::other("read failed")), no_removal, dl),
            Pending("populated:read failed".to_owned())
        );
        assert_eq!(
            remove_empty_start_leaf(Ok(false), no_removal, Instant::now()),
            Pending("timeout".to_owned())
        );
        assert_eq!(
            remove_empty_start_leaf(Ok(false), || Ok(false), dl),
            Pending("rmdir:scope_busy".to_owned())
        );
        assert_eq!(
            remove_empty_start_leaf(Ok(false), || Err(io::Error::other("remove failed")), dl),
            Pending("rmdir:remove failed".to_owned())
        );
        assert_eq!(remove_empty_start_leaf(Ok(false), || Ok(true), dl), Removed);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tombstoned_request_only_treats_confirmed_root_absence_as_empty() {
        let common = std::env::temp_dir().join(format!(
            "afdesk-tombstone-root-ut-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&common).unwrap();
        let mut req = StartRequested {
            request_id: "0196f3a0-1111-7222-8333-000000000001".to_owned(),
            origin: "card:test".to_owned(),
            run: "0196f3a0-1111-7222-8333-100000000001".to_owned(),
            title: None,
            provider: None,
            host: None,
            start_args: None,
            reuse_checkout: None,
            scope_root: Some(
                Path::new("/sys/fs/cgroup")
                    .join(format!(
                        "afdesk-tombstone-missing-{}-{}",
                        std::process::id(),
                        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
                    ))
                    .to_str()
                    .unwrap()
                    .to_owned(),
            ),
            scope_delegated: None,
            exec_args: None,
            by: "human".to_owned(),
        };
        let dl = Instant::now() + Duration::from_secs(1);
        assert!(pending_for_request(&common, &req, true, true).is_empty());
        assert!(
            cleanup_tombstoned_request(&common, &common, &req, dl, HolderKillPolicy::Never)
                .is_empty()
        );
        req.scope_root = Some(common.to_str().unwrap().to_owned());
        assert_eq!(
            pending_for_request(&common, &req, true, true),
            ["start_scope"]
        );
        assert_eq!(
            cleanup_tombstoned_request(&common, &common, &req, dl, HolderKillPolicy::Never),
            ["start_scope"]
        );
        fs::remove_dir(common).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn empty_start_scope_checks_missing_and_invalid_cgroup_roots() {
        let dir = std::env::temp_dir().join(format!(
            "afdesk-start-root-ut-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let mut req = StartRequested {
            request_id: "0196f3a0-1111-7222-8333-000000000001".to_owned(),
            origin: "card:test".to_owned(),
            run: "0196f3a0-1111-7222-8333-100000000001".to_owned(),
            title: None,
            provider: None,
            host: None,
            start_args: None,
            reuse_checkout: None,
            scope_root: Some(dir.join("absent").to_str().unwrap().to_owned()),
            scope_delegated: None,
            exec_args: None,
            by: "human".to_owned(),
        };
        assert!(
            probe_empty_start_scope(&mut BTreeMap::new(), &req, false)
                .unwrap()
                .is_none()
        );
        req.scope_root = Some(dir.to_str().unwrap().to_owned());
        assert!(matches!(
            probe_empty_start_scope(&mut BTreeMap::new(), &req, false),
            Err(why) if why.starts_with("caller_scope:")
        ));
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn cleanup_empty_committed_start_scopes_filters_committed_runs_only() {
        let dir = std::env::temp_dir().join(format!(
            "afdesk-start-scope-ut-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let common = dir.join(".git");
        fs::create_dir_all(&common).unwrap();

        use StartScopeRemoval::{Noop, Pending, Removed};

        let dl = Instant::now() + Duration::from_secs(30);
        let cleanup = cleanup_empty_committed_start_scopes_with(
            &common,
            None,
            dl,
            |_| panic!("no request may be selected without a control ledger"),
            |_, (), _| panic!("no request may be selected without a control ledger"),
        );
        assert!(!cleanup.removed);
        assert!(cleanup.pending.is_empty());

        let req_pre = "0196f3a0-1111-7222-8333-000000000001";
        let run_pre = "0196f3a0-1111-7222-8333-100000000001";
        let req_cancelled = "0196f3a0-1111-7222-8333-000000000002";
        let run_cancelled = "0196f3a0-1111-7222-8333-100000000002";
        let req_a = "0196f3a0-1111-7222-8333-000000000003";
        let run_a = "0196f3a0-1111-7222-8333-100000000003";
        let req_b = "0196f3a0-1111-7222-8333-000000000004";
        let run_b = "0196f3a0-1111-7222-8333-100000000004";

        let lock = TimedLock::acquire(
            &control_lock_path(&common),
            "test",
            Duration::from_secs(5),
            HolderKillPolicy::Never,
        )
        .unwrap();
        for (req_id, run_id, origin) in [
            (req_pre, run_pre, "card:pre"),
            (req_cancelled, run_cancelled, "card:cancelled"),
            (req_a, run_a, "card:a"),
            (req_b, run_b, "card:b"),
        ] {
            append_under_lock(
                &common,
                &lock,
                "start.requested",
                json!({
                    "request_id": req_id,
                    "origin": origin,
                    "run": run_id,
                    "scope_root": "/sys/fs/cgroup/afdesk-ut",
                    "by": "human"
                }),
            )
            .unwrap();
        }
        append_under_lock(
            &common,
            &lock,
            "start.cancelled",
            json!({
                "request_id": req_cancelled,
                "cause": "user",
                "by": "human"
            }),
        )
        .unwrap();
        drop(lock);

        let write_genesis = |run, request_id, suffix: &[u8]| {
            let run_dir = common.join("agent-flow/runs").join(run);
            fs::create_dir_all(&run_dir).unwrap();
            let mut genesis = crate::start::record(
                "run.created",
                json!({
                    "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                    "prompt_protocol_digest": "q", "providers": [],
                    "host_compat": {"host": "generic", "registered": false, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "controller_spawned_only"},
                    "request_id": request_id,
                }),
                crate::start::controller_actor(),
                None,
                None,
            );
            genesis.insert("run".into(), json!(run));
            let mut bytes = af_core::ledger::seal_genesis(run, genesis).unwrap();
            bytes.extend_from_slice(suffix);
            fs::write(run_dir.join("ledger.jsonl"), bytes).unwrap();
        };
        write_genesis(run_a, req_a, b"");
        write_genesis(run_b, req_b, b"");
        let select = |only_run, removal: fn(&StartRequested) -> StartScopeRemoval| {
            let mut seen = Vec::new();
            let cleanup = cleanup_empty_committed_start_scopes_with(
                &common,
                only_run,
                dl,
                |_| Ok(Some(())),
                |req, _, _| {
                    seen.push(req.request_id.clone());
                    removal(req)
                },
            );
            (seen, cleanup)
        };

        let (seen, cleanup) = select(Some(run_a), |_| Removed);
        assert_eq!(seen, vec![req_a]);
        assert!(cleanup.removed);
        assert!(cleanup.pending.is_empty());

        write_genesis(run_a, req_b, b"");
        let (seen, cleanup) = select(Some(run_a), |_| Removed);
        assert!(seen.is_empty());
        assert!(!cleanup.removed);
        assert!(cleanup.pending.is_empty());
        write_genesis(run_a, req_a, b"");

        for skipped_run in [run_pre, run_cancelled] {
            let (seen, cleanup) = select(Some(skipped_run), |_| Removed);
            assert!(seen.is_empty());
            assert!(!cleanup.removed);
            assert!(cleanup.pending.is_empty());
        }

        let pre_dir = common.join("agent-flow/runs").join(run_pre);
        fs::create_dir_all(&pre_dir).unwrap();
        fs::write(pre_dir.join("ledger.jsonl"), b"{}\n").unwrap();
        write_genesis(run_cancelled, req_cancelled, b"corrupt\n");
        for corrupt_run in [run_pre, run_cancelled] {
            assert_eq!(
                crate::board::run_desired_ro(&common, corrupt_run),
                "unknown"
            );
            let (seen, cleanup) = select(Some(corrupt_run), |_| Removed);
            assert!(seen.is_empty());
            assert!(!cleanup.removed);
            assert!(cleanup.pending.is_empty());
        }

        let (seen, cleanup) = select(None, |_| Noop);
        assert_eq!(seen, vec![req_a, req_b]);
        assert!(!cleanup.removed);
        assert!(cleanup.pending.is_empty());

        let (seen, cleanup) = select(None, |req| {
            if req.request_id.ends_with("0004") {
                Removed
            } else {
                Pending("rmdir:scope_busy".to_owned())
            }
        });
        assert_eq!(seen, vec![req_a, req_b]);
        assert!(cleanup.removed);
        assert_eq!(
            cleanup.pending,
            vec![(Some(run_a.to_owned()), "rmdir:scope_busy".to_owned())]
        );

        let cleanup = cleanup_empty_committed_start_scopes_with(
            &common,
            Some(run_b),
            Instant::now(),
            |_| panic!("an expired pass must not touch a scope"),
            |_, (), _| panic!("an expired pass must not touch a scope"),
        );
        assert!(!cleanup.removed);
        assert_eq!(
            cleanup.pending,
            vec![(Some(run_b.to_owned()), "timeout".to_owned())]
        );

        let dl = Instant::now() + Duration::from_millis(250);
        let mut seen = Vec::new();
        let cleanup = cleanup_empty_committed_start_scopes_with(
            &common,
            None,
            dl,
            |_| Ok(Some(())),
            |req, _, dl| {
                seen.push(req.request_id.clone());
                std::thread::sleep(dl.saturating_duration_since(Instant::now()));
                Removed
            },
        );
        assert_eq!(seen, vec![req_a]);
        assert!(cleanup.removed);
        assert_eq!(cleanup.pending, vec![(None, "timeout".to_owned())]);

        fs::write(control_path(&common), b"corrupt\n").unwrap();
        let cleanup = cleanup_empty_committed_start_scopes_with(
            &common,
            None,
            dl + Duration::from_secs(30),
            |_| panic!("a corrupt control ledger must not authorize cleanup"),
            |_, (), _| panic!("a corrupt control ledger must not authorize cleanup"),
        );
        assert!(!cleanup.removed);
        assert!(matches!(
            cleanup.pending.as_slice(),
            [(None, why)] if why.starts_with("control_ledger:")
        ));

        let _ = fs::remove_dir_all(&dir);
    }
}
