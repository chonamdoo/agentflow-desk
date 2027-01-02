use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_core::ledger::sha256_hex;
use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, openat, renameat, unlinkat};
use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

pub const MAX_META_BYTES: usize = 4096;
pub const MAX_STREAMS_LRU: usize = 14;
pub const MAX_TIMEOUT_SPOOL_BYTES: usize = 4096;
pub const MAX_TIMEOUT_WRITE_LEN: usize = 256;
pub const TIMEOUT_SENTINEL_CUTOFF: usize = 3840;
pub const TIMEOUT_APPEND_LIMIT: usize = 4064;
pub const TIMEOUT_SENTINEL: &[u8] = b"{\"overflow\":true}\n";
pub const MAX_RUN_EVENTS: u64 = 5000;
pub const MAX_RUN_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_UNASSOCIATED_EVENTS: u64 = 2000;
pub const MAX_UNASSOCIATED_BYTES: u64 = 2 * 1024 * 1024;
pub const GLOBAL_MAX_EVENTS: u64 = 20_000;
pub const GLOBAL_MAX_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_STREAM_SCAN_BYTES: usize = (GLOBAL_MAX_BYTES as usize) + 16 * 1024 * 1024;
pub const TIMEOUT_RESERVED_BYTES: u64 = 16 * 1024;
pub const HEAD_KEEP: usize = 50;
pub const TAIL_KEEP: usize = 100;
pub const UNASSOCIATED_MIN_TAIL: usize = 100;
pub const LOCK_TIMEOUT: Duration = Duration::from_millis(25);
pub const TOTAL_BUDGET: Duration = Duration::from_millis(50);
pub const RETENTION_WINDOW_SECS: i64 = 14 * 86_400;

pub const UNASSOCIATED_STREAM: &str = "unassociated";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamMeta {
    pub next_seq: u64,
    pub evicted_min_seq: u64,
    pub evicted_max_seq: u64,
    pub evicted_count: u64,
    pub reentry_floor_seq: Option<u64>,
    pub prior_gap_unknown: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderedStreams(pub Vec<(String, StreamMeta)>);

impl OrderedStreams {
    pub fn get(&self, key: &str) -> Option<&StreamMeta> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut StreamMeta> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn touch_or_insert(
        &mut self,
        key: String,
        entry: StreamMeta,
    ) -> Option<(String, StreamMeta)> {
        if let Some(pos) = self.0.iter().position(|(k, _)| k == &key) {
            self.0.remove(pos);
            self.0.push((key, entry));
            return None;
        }
        let evicted = if self.0.len() >= MAX_STREAMS_LRU {
            Some(self.0.remove(0))
        } else {
            None
        };
        self.0.push((key, entry));
        evicted
    }

    pub fn remove(&mut self, key: &str) -> Option<StreamMeta> {
        self.0
            .iter()
            .position(|(k, _)| k == key)
            .map(|pos| self.0.remove(pos).1)
    }
}

impl Serialize for OrderedStreams {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for OrderedStreams {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StreamsVisitor;
        impl<'de> Visitor<'de> for StreamsVisitor {
            type Value = OrderedStreams;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("ordered stream map")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::with_capacity(access.size_hint().unwrap_or(0));
                while let Some((k, v)) = access.next_entry::<String, StreamMeta>()? {
                    entries.push((k, v));
                }
                Ok(OrderedStreams(entries))
            }
        }
        deserializer.deserialize_map(StreamsVisitor)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub global_seq_floor: u64,
    pub unsequenced_drops: u64,
    pub timeout_drops_unknown: bool,
    pub total_bytes_cached: u64,
    pub total_events_cached: u64,
    pub last_drain_id: Option<String>,
    pub streams: OrderedStreams,
    pub overflow_evicted_count: u64,
}

#[derive(Clone, Debug, Default)]
pub struct StreamScan {
    pub lines: Vec<Vec<u8>>,
    pub recovery_tail: u64,
    pub first_gap: Option<(u64, u64, u64)>,
    pub max_seq: u64,
    pub corrupt_lines: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct WriteOutcome {
    pub assigned_seqs: Vec<(String, u64)>,
    pub dropped_saturated: bool,
    pub dropped_lock_timeout: bool,
    pub dropped_io: bool,
}

pub struct WriteBatchCtx<'a> {
    pub diag_dir: &'a Path,
    pub stream: &'a str,
    pub run_alias: Option<&'a str>,
    pub hook_name_for_timeout: &'a str,
    pub corr_key_for_timeout: &'a str,
    pub ts_now: &'a str,
    pub is_hook_path: bool,
}

struct GapMarkerArgs<'a> {
    stream: &'a str,
    run: Option<&'a str>,
    start_seq: u64,
    end_seq: u64,
    lost_count: u64,
    reason_code: &'a str,
    prior_gap_unknown: bool,
    ts: &'a str,
}

struct RotateSpec<'a> {
    stream: &'a str,
    run: Option<&'a str>,
    head_keep: usize,
    tail_keep: usize,
    prior_gap_unknown: bool,
    ts: &'a str,
}

pub fn diag_disabled() -> bool {
    std::env::var_os("AF_DIAG_DISABLED").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

pub fn diag_root(common: &Path) -> PathBuf {
    common.join("agent-flow").join("diagnostics")
}

pub(crate) fn is_valid_run_id(run: &str) -> bool {
    if run.is_empty() || run.len() > 128 {
        return false;
    }
    if !run
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return false;
    }
    let mut comps = Path::new(run).components();
    matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
}

pub fn stream_name_for_run(run: Option<&str>) -> String {
    match run {
        Some(id) => format!("runs/{id}"),
        None => UNASSOCIATED_STREAM.to_owned(),
    }
}

pub fn stream_rel_path(stream: &str) -> io::Result<PathBuf> {
    if stream == UNASSOCIATED_STREAM {
        return Ok(PathBuf::from("unassociated.jsonl"));
    }
    if let Some(run) = stream.strip_prefix("runs/")
        && is_valid_run_id(run)
    {
        return Ok(PathBuf::from("runs").join(run).join("events.jsonl"));
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("invalid diagnostics stream: {stream}"),
    ))
}

#[cfg(test)]
std::thread_local! {
    static TEST_FAULT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static TEST_MAX_RUN_EVENTS: std::cell::RefCell<Option<u64>> = const { std::cell::RefCell::new(None) };
    static TEST_BUDGET_MS: std::cell::RefCell<Option<u64>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_test_fault(fault: Option<&str>) {
    TEST_FAULT.with(|c| *c.borrow_mut() = fault.map(str::to_owned));
}

#[cfg(test)]
pub(crate) fn set_test_max_run_events(limit: Option<u64>) {
    TEST_MAX_RUN_EVENTS.with(|c| *c.borrow_mut() = limit);
}

#[cfg(test)]
pub(crate) fn set_test_budget_ms(ms: Option<u64>) {
    TEST_BUDGET_MS.with(|c| *c.borrow_mut() = ms);
}

fn max_run_events() -> u64 {
    #[cfg(test)]
    if let Some(val) = TEST_MAX_RUN_EVENTS.with(|c| *c.borrow())
        && val >= 3
    {
        return val;
    }
    #[cfg(any(test, feature = "test-seams"))]
    if let Ok(raw) = std::env::var("AF_TEST_DIAG_MAX_RUN_EVENTS")
        && let Ok(val) = raw.parse::<u64>()
        && val >= 3
    {
        return val;
    }
    MAX_RUN_EVENTS
}

fn effective_lock_timeout() -> Duration {
    #[cfg(any(test, feature = "test-seams"))]
    if let Ok(raw) = std::env::var("AF_TEST_DIAG_LOCK_TIMEOUT_MS")
        && let Ok(ms) = raw.parse::<u64>()
    {
        return Duration::from_millis(ms);
    }
    LOCK_TIMEOUT
}

fn effective_total_budget() -> Duration {
    #[cfg(test)]
    if let Some(ms) = TEST_BUDGET_MS.with(|c| *c.borrow()) {
        return Duration::from_millis(ms);
    }
    #[cfg(any(test, feature = "test-seams"))]
    if let Ok(raw) = std::env::var("AF_TEST_DIAG_BUDGET_MS")
        && let Ok(ms) = raw.parse::<u64>()
    {
        return Duration::from_millis(ms);
    }
    TOTAL_BUDGET
}

#[cfg(any(test, feature = "test-seams"))]
fn test_fault_hit(point: &str) -> bool {
    #[cfg(test)]
    if let Some(spec) = TEST_FAULT.with(|c| c.borrow().clone()) {
        return spec
            .split(',')
            .map(str::trim)
            .any(|item| item == point || item.split(':').next() == Some(point));
    }
    let Ok(spec) = std::env::var("AF_TEST_DIAG_FAULT") else {
        return false;
    };
    spec.split(',')
        .map(str::trim)
        .any(|item| item == point || item.split(':').next() == Some(point))
}

#[cfg(not(any(test, feature = "test-seams")))]
fn test_fault_hit(_point: &str) -> bool {
    false
}

#[cfg(any(test, feature = "test-seams"))]
fn maybe_signal_and_delay_fsync() {
    let Ok(spec) = std::env::var("AF_TEST_DIAG_FAULT") else {
        return;
    };
    let Some(hold_target) = spec
        .split(',')
        .map(str::trim)
        .find_map(|item| item.strip_prefix("fsync.delay:hold="))
    else {
        return;
    };
    if let Ok(sig) = std::env::var("AF_TEST_DIAG_SIGNAL")
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(sig)
        && writeln!(f, "fsync.delay.entered")
            .and_then(|()| f.sync_all())
            .is_ok()
    {}
    let gate = Path::new(hold_target);
    let dl = Instant::now() + Duration::from_secs(5);
    while !gate.exists() && Instant::now() < dl {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(not(any(test, feature = "test-seams")))]
fn maybe_signal_and_delay_fsync() {}

fn check_budget(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "diag budget exhausted",
        ))
    } else {
        Ok(())
    }
}

fn ensure_real_dir(path: &Path) -> io::Result<()> {
    let comps: Vec<_> = path.components().collect();
    if comps
        .iter()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("parent traversal disallowed in {}", path.display()),
        ));
    }
    let Some(split_idx) = comps.iter().rposition(|c| c.as_os_str() == "agent-flow") else {
        return Err(io::Error::other(format!(
            "{} is outside agent-flow diagnostics",
            path.display()
        )));
    };
    if split_idx == 0 {
        return Err(io::Error::other(format!(
            "{} has no base directory before agent-flow",
            path.display()
        )));
    }
    let mut base = PathBuf::new();
    for comp in &comps[..split_idx] {
        base.push(comp.as_os_str());
    }
    let real_base = fs::canonicalize(&base)?;
    let _ = open_dir_nofollow(&real_base)?;
    let mut cur = real_base;
    for comp in &comps[split_idx..] {
        let std::path::Component::Normal(seg) = comp else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid component in {}", path.display()),
            ));
        };
        if seg.to_str().is_some_and(|s| s.contains('\0')) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("nul byte in {}", path.display()),
            ));
        }
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "{} is not a real directory",
                    cur.display()
                )));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(&cur) {
                Ok(()) => {}
                Err(ce) if ce.kind() == io::ErrorKind::AlreadyExists => {
                    let meta = fs::symlink_metadata(&cur)?;
                    if !meta.is_dir() || meta.file_type().is_symlink() {
                        return Err(io::Error::other(format!(
                            "{} is not a real directory",
                            cur.display()
                        )));
                    }
                }
                Err(ce) => return Err(ce),
            },
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn open_dir_nofollow(path: &Path) -> io::Result<OwnedFd> {
    openat(
        rustix::fs::CWD,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)
}

fn open_regular_rw_in(dir_fd: &OwnedFd, name: &str) -> io::Result<File> {
    let fd = openat(
        dir_fd,
        name,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other(format!("{name} is not a regular file")));
    }
    Ok(File::from(fd))
}

fn read_regular_in_limited(
    dir_fd: &OwnedFd,
    name: &str,
    cap: usize,
) -> io::Result<Option<Vec<u8>>> {
    let fd = match openat(
        dir_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => {
            return Err(io::Error::other(format!("{name} is not a regular file")));
        }
        Err(e) => return Err(e.into()),
    };
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other(format!("{name} is not a regular file")));
    }
    if u64::try_from(st.st_size).unwrap_or(u64::MAX) > cap as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} exceeds cap"),
        ));
    }
    let file = File::from(fd);
    let mut buf = Vec::new();
    io::Read::take(file, (cap as u64).saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} exceeds cap"),
        ));
    }
    Ok(Some(buf))
}

enum ReplaceOutcome {
    Replaced,
    ReplacedSyncFailed(io::Error),
    FailedBeforeRename(io::Error),
}

fn atomic_replace_in_outcome(
    dir_fd: &OwnedFd,
    name: &str,
    bytes: &[u8],
    deadline: Instant,
) -> ReplaceOutcome {
    if let Err(e) = check_budget(deadline) {
        return ReplaceOutcome::FailedBeforeRename(e);
    }
    let tmp = format!(".{name}.tmp.{}", std::process::id());
    let _ = unlinkat(dir_fd, &tmp, AtFlags::empty());
    let fd = match openat(
        dir_fd,
        &tmp,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    ) {
        Ok(fd) => fd,
        Err(e) => return ReplaceOutcome::FailedBeforeRename(io::Error::from(e)),
    };
    let mut file = File::from(fd);
    if let Err(e) = file.write_all(bytes) {
        let _ = unlinkat(dir_fd, &tmp, AtFlags::empty());
        return ReplaceOutcome::FailedBeforeRename(e);
    }
    if let Err(e) = check_budget(deadline) {
        let _ = unlinkat(dir_fd, &tmp, AtFlags::empty());
        return ReplaceOutcome::FailedBeforeRename(e);
    }
    maybe_signal_and_delay_fsync();
    if let Err(e) = fsync(&file).map_err(io::Error::from) {
        let _ = unlinkat(dir_fd, &tmp, AtFlags::empty());
        return ReplaceOutcome::FailedBeforeRename(e);
    }
    drop(file);
    if let Err(e) = check_budget(deadline) {
        let _ = unlinkat(dir_fd, &tmp, AtFlags::empty());
        return ReplaceOutcome::FailedBeforeRename(e);
    }
    if let Err(e) = renameat(dir_fd, &tmp, dir_fd, name).map_err(io::Error::from) {
        return ReplaceOutcome::FailedBeforeRename(e);
    }
    if check_budget(deadline).is_ok() {
        maybe_signal_and_delay_fsync();
        if let Err(e) = fsync(dir_fd).map_err(io::Error::from) {
            return ReplaceOutcome::ReplacedSyncFailed(e);
        }
    }
    ReplaceOutcome::Replaced
}

fn atomic_replace_in(
    dir_fd: &OwnedFd,
    name: &str,
    bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    match atomic_replace_in_outcome(dir_fd, name, bytes, deadline) {
        ReplaceOutcome::Replaced => Ok(()),
        ReplaceOutcome::ReplacedSyncFailed(e) | ReplaceOutcome::FailedBeforeRename(e) => Err(e),
    }
}

struct FlockGuard(File);

impl Drop for FlockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn try_lock_until(file: &File, lock_dl: Instant, budget_dl: Instant) -> io::Result<bool> {
    loop {
        if Instant::now() >= budget_dl {
            return Ok(false);
        }
        match file.try_lock() {
            Ok(()) => return Ok(true),
            Err(fs::TryLockError::WouldBlock) => {
                if Instant::now() >= lock_dl {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
    }
}

fn trim_partial_tail(file: &mut File, bytes: &[u8]) -> io::Result<usize> {
    let clean_len = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
    if clean_len < bytes.len() {
        file.set_len(clean_len as u64)?;
        file.seek(SeekFrom::End(0))?;
    }
    Ok(clean_len)
}

fn backwards_truncate_limit(bytes: &[u8], max_bytes: usize) -> usize {
    if bytes.len() <= max_bytes {
        return bytes.len();
    }
    let slice = &bytes[..max_bytes];
    slice.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1)
}

pub fn make_timeout_spool_line(
    ts: &str,
    run: Option<&str>,
    hook_name: &str,
    correlation_key: &str,
) -> Vec<u8> {
    let mut obj = json!({
        "ts": ts,
        "cat": "record_lost",
        "reason": "lock_timeout",
        "run": run,
        "hook": hook_name,
        "corr": correlation_key,
    });
    let mut line = serde_json::to_vec(&obj).expect("serialises");
    line.push(b'\n');
    if line.len() > MAX_TIMEOUT_WRITE_LEN {
        obj["hook"] = Value::Null;
        line = serde_json::to_vec(&obj).expect("serialises");
        line.push(b'\n');
    }
    line
}

pub fn record_timeout_spool(diag_dir: &Path, line: &[u8], deadline: Instant) -> io::Result<()> {
    if line.len() > MAX_TIMEOUT_WRITE_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "timeout spool line exceeds 256 B",
        ));
    }
    check_budget(deadline)?;
    ensure_real_dir(diag_dir)?;
    let dir_fd = open_dir_nofollow(diag_dir)?;
    let lock_file = open_regular_rw_in(&dir_fd, ".lock_timeout.lock")?;
    if !matches!(lock_file.try_lock(), Ok(())) {
        return Ok(());
    }
    let _lock_guard = FlockGuard(lock_file);
    check_budget(deadline)?;
    let mut spool = open_regular_rw_in(&dir_fd, ".lock_timeout.jsonl")?;
    let st = fstat(&spool).map_err(io::Error::from)?;
    let mut bytes = Vec::new();
    io::Read::take(
        &mut spool,
        (MAX_TIMEOUT_SPOOL_BYTES as u64).saturating_add(1),
    )
    .read_to_end(&mut bytes)?;
    check_budget(deadline)?;
    let oversized = u64::try_from(st.st_size).unwrap_or(u64::MAX) > MAX_TIMEOUT_SPOOL_BYTES as u64
        || bytes.len() > MAX_TIMEOUT_SPOOL_BYTES;
    let clean_len = if oversized {
        check_budget(deadline)?;
        let cap_len = bytes.len().min(MAX_TIMEOUT_SPOOL_BYTES);
        let len = backwards_truncate_limit(&bytes[..cap_len], MAX_TIMEOUT_SPOOL_BYTES);
        spool.set_len(len as u64)?;
        bytes.truncate(len);
        len
    } else {
        let len = trim_partial_tail(&mut spool, &bytes)?;
        bytes.truncate(len);
        len
    };
    let clean = &bytes[..clean_len];
    let has_sentinel = clean.split(|b| *b == b'\n').any(|l| {
        serde_json::from_slice::<Value>(l)
            .ok()
            .and_then(|v| v.get("overflow").and_then(Value::as_bool))
            == Some(true)
    });
    if has_sentinel {
        return Ok(());
    }
    let to_append: &[u8] =
        if clean_len >= TIMEOUT_SENTINEL_CUTOFF || clean_len + line.len() > TIMEOUT_APPEND_LIMIT {
            let needed = MAX_TIMEOUT_SPOOL_BYTES - TIMEOUT_SENTINEL.len();
            if clean_len > needed {
                check_budget(deadline)?;
                let trimmed = backwards_truncate_limit(clean, needed);
                spool.set_len(trimmed as u64)?;
            }
            TIMEOUT_SENTINEL
        } else {
            line
        };
    check_budget(deadline)?;
    spool.seek(SeekFrom::End(0))?;
    spool.write_all(to_append)?;
    check_budget(deadline)?;
    maybe_signal_and_delay_fsync();
    spool.sync_all()?;
    Ok(())
}

fn read_meta(dir_fd: &OwnedFd) -> Meta {
    match read_regular_in_limited(dir_fd, ".meta.json", MAX_META_BYTES) {
        Ok(Some(bytes)) => serde_json::from_slice::<Meta>(&bytes).unwrap_or_default(),
        _ => Meta::default(),
    }
}

fn write_meta(dir_fd: &OwnedFd, meta: &Meta, deadline: Instant) -> io::Result<()> {
    let bytes = serde_json::to_vec(meta).map_err(|e| io::Error::other(e.to_string()))?;
    if bytes.len() > MAX_META_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "meta exceeds 4096 B ceiling",
        ));
    }
    atomic_replace_in(dir_fd, ".meta.json", &bytes, deadline)
}

fn count_timeout_batch(bytes: &[u8]) -> (u64, bool) {
    let mut drops = 0u64;
    let mut saw_overflow = false;
    let complete_len = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
    for line in bytes[..complete_len]
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
    {
        if let Ok(v) = serde_json::from_slice::<Value>(line) {
            if v.get("overflow").and_then(Value::as_bool) == Some(true) {
                saw_overflow = true;
            } else if v.get("reason").and_then(Value::as_str) == Some("lock_timeout") {
                drops += 1;
            }
        }
    }
    (drops, saw_overflow)
}

fn finish_drain_cleanup(dir_fd: &OwnedFd, meta: &mut Meta, deadline: Instant) -> io::Result<()> {
    check_budget(deadline)?;
    match unlinkat(dir_fd, ".lock_timeout.draining", AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    }
    if test_fault_hit("draining.after_unlink_before_clear") {
        return Err(io::Error::other(
            "injected crash draining.after_unlink_before_clear",
        ));
    }
    check_budget(deadline)?;
    maybe_signal_and_delay_fsync();
    fsync(dir_fd).map_err(io::Error::from)?;
    meta.last_drain_id = None;
    write_meta(dir_fd, meta, deadline)
}

fn persist_draining_and_dir(dir_fd: &OwnedFd, deadline: Instant) -> io::Result<Vec<u8>> {
    check_budget(deadline)?;
    maybe_signal_and_delay_fsync();
    fsync(dir_fd).map_err(io::Error::from)?;
    check_budget(deadline)?;
    let fd = openat(
        dir_fd,
        ".lock_timeout.draining",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other(
            ".lock_timeout.draining is not a regular file",
        ));
    }
    let file = File::from(fd);
    if test_fault_hit("draining.before_body_fsync") {
        return Err(io::Error::other(
            "injected crash draining.before_body_fsync",
        ));
    }
    maybe_signal_and_delay_fsync();
    fsync(&file).map_err(io::Error::from)?;
    check_budget(deadline)?;
    let mut buf = Vec::new();
    io::Read::take(file, (MAX_TIMEOUT_SPOOL_BYTES as u64).saturating_add(1))
        .read_to_end(&mut buf)?;
    Ok(buf)
}

fn finalize_uncounted_drain(
    dir_fd: &OwnedFd,
    meta: &mut Meta,
    deadline: Instant,
) -> io::Result<()> {
    let bytes = persist_draining_and_dir(dir_fd, deadline)?;
    let digest = format!("sha256:{}", sha256_hex(&bytes));
    let oversized = bytes.len() > MAX_TIMEOUT_SPOOL_BYTES;
    let count_slice = if oversized {
        let lim =
            backwards_truncate_limit(&bytes[..MAX_TIMEOUT_SPOOL_BYTES], MAX_TIMEOUT_SPOOL_BYTES);
        &bytes[..lim]
    } else {
        &bytes[..]
    };
    let (drops, overflow) = count_timeout_batch(count_slice);
    meta.unsequenced_drops = meta.unsequenced_drops.saturating_add(drops);
    if overflow || oversized {
        meta.timeout_drops_unknown = true;
    }
    meta.last_drain_id = Some(digest);
    write_meta(dir_fd, meta, deadline)?;
    if test_fault_hit("draining.before_unlink") {
        return Err(io::Error::other("injected crash draining.before_unlink"));
    }
    finish_drain_cleanup(dir_fd, meta, deadline)
}

fn drain_timeout_spool(dir_fd: &OwnedFd, meta: &mut Meta, deadline: Instant) -> io::Result<()> {
    let drain_fd_opt = match openat(
        dir_fd,
        ".lock_timeout.draining",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => Some(fd),
        Err(rustix::io::Errno::NOENT) => None,
        Err(rustix::io::Errno::LOOP) => {
            meta.timeout_drops_unknown = true;
            write_meta(dir_fd, meta, deadline)?;
            return finish_drain_cleanup(dir_fd, meta, deadline);
        }
        Err(e) => return Err(e.into()),
    };

    if let Some(drain_fd) = drain_fd_opt {
        let st = fstat(&drain_fd).map_err(io::Error::from)?;
        if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
            meta.timeout_drops_unknown = true;
            write_meta(dir_fd, meta, deadline)?;
            return finish_drain_cleanup(dir_fd, meta, deadline);
        }
        let oversized =
            u64::try_from(st.st_size).unwrap_or(u64::MAX) > MAX_TIMEOUT_SPOOL_BYTES as u64;
        if meta.last_drain_id.is_some() {
            if oversized {
                meta.timeout_drops_unknown = true;
                write_meta(dir_fd, meta, deadline)?;
                return finish_drain_cleanup(dir_fd, meta, deadline);
            }
            let bytes = persist_draining_and_dir(dir_fd, deadline)?;
            if bytes.len() > MAX_TIMEOUT_SPOOL_BYTES
                || Some(&format!("sha256:{}", sha256_hex(&bytes))) != meta.last_drain_id.as_ref()
            {
                meta.timeout_drops_unknown = true;
                write_meta(dir_fd, meta, deadline)?;
            }
            return finish_drain_cleanup(dir_fd, meta, deadline);
        }
        if oversized {
            check_budget(deadline)?;
            let mut f = open_regular_rw_in(dir_fd, ".lock_timeout.draining")?;
            let mut raw = Vec::new();
            io::Read::take(&mut f, MAX_TIMEOUT_SPOOL_BYTES as u64).read_to_end(&mut raw)?;
            let lim = backwards_truncate_limit(&raw, MAX_TIMEOUT_SPOOL_BYTES);
            f.set_len(lim as u64)?;
            meta.timeout_drops_unknown = true;
        }
        return finalize_uncounted_drain(dir_fd, meta, deadline);
    }

    if meta.last_drain_id.is_some() {
        check_budget(deadline)?;
        maybe_signal_and_delay_fsync();
        fsync(dir_fd).map_err(io::Error::from)?;
        meta.last_drain_id = None;
        write_meta(dir_fd, meta, deadline)?;
    }

    match openat(
        dir_fd,
        ".lock_timeout.jsonl",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => {
            let st = fstat(&fd).map_err(io::Error::from)?;
            if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
                return Ok(());
            }
        }
        Err(rustix::io::Errno::NOENT | rustix::io::Errno::LOOP) => return Ok(()),
        Err(e) => return Err(e.into()),
    }

    check_budget(deadline)?;
    let aux_lock = open_regular_rw_in(dir_fd, ".lock_timeout.lock")?;
    if !try_lock_until(&aux_lock, deadline, deadline)? {
        return Ok(());
    }
    let aux_lock = FlockGuard(aux_lock);
    check_budget(deadline)?;
    {
        let mut spool = open_regular_rw_in(dir_fd, ".lock_timeout.jsonl")?;
        let st = fstat(&spool).map_err(io::Error::from)?;
        if u64::try_from(st.st_size).unwrap_or(u64::MAX) > MAX_TIMEOUT_SPOOL_BYTES as u64 {
            let mut raw = Vec::new();
            io::Read::take(&mut spool, MAX_TIMEOUT_SPOOL_BYTES as u64).read_to_end(&mut raw)?;
            let lim = backwards_truncate_limit(&raw, MAX_TIMEOUT_SPOOL_BYTES);
            spool.set_len(lim as u64)?;
            meta.timeout_drops_unknown = true;
        }
    }
    check_budget(deadline)?;
    renameat(
        dir_fd,
        ".lock_timeout.jsonl",
        dir_fd,
        ".lock_timeout.draining",
    )
    .map_err(io::Error::from)?;
    drop(aux_lock);

    finalize_uncounted_drain(dir_fd, meta, deadline)
}

#[derive(Deserialize)]
struct LineMetrics {
    lost_count_unknown: Option<bool>,
}

#[derive(Deserialize)]
struct LineHeader {
    schema: Option<u64>,
    event_seq: Option<u64>,
    verdict_category: Option<String>,
    start_seq: Option<u64>,
    end_seq: Option<u64>,
    lost_count: Option<u64>,
    ts: Option<String>,
    metrics: Option<LineMetrics>,
}

fn header_is_gap(h: &LineHeader) -> Option<(u64, u64, u64)> {
    if h.verdict_category.as_deref() != Some("record_lost") {
        return None;
    }
    let start = h.start_seq?;
    let end = h.end_seq?;
    let lost = h
        .lost_count
        .unwrap_or_else(|| end.saturating_sub(start) + 1);
    Some((start, end, lost))
}

enum StreamFileRead {
    Missing,
    NonRegularOrError,
    Bytes(Vec<u8>),
}

fn read_stream_bytes_nofollow(path: &Path) -> StreamFileRead {
    let Some(parent) = path.parent() else {
        return StreamFileRead::NonRegularOrError;
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return StreamFileRead::NonRegularOrError;
    };
    let dir_fd = match open_dir_nofollow(parent) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return StreamFileRead::Missing,
        Err(_) => return StreamFileRead::NonRegularOrError,
    };
    let fd = match openat(
        &dir_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return StreamFileRead::Missing,
        Err(_) => return StreamFileRead::NonRegularOrError,
    };
    let Ok(st) = fstat(&fd) else {
        return StreamFileRead::NonRegularOrError;
    };
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return StreamFileRead::NonRegularOrError;
    }
    if u64::try_from(st.st_size).unwrap_or(u64::MAX) > MAX_STREAM_SCAN_BYTES as u64 {
        return StreamFileRead::NonRegularOrError;
    }
    let file = File::from(fd);
    let mut raw = Vec::new();
    if io::Read::take(file, (MAX_STREAM_SCAN_BYTES as u64).saturating_add(1))
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() > MAX_STREAM_SCAN_BYTES
    {
        return StreamFileRead::NonRegularOrError;
    }
    StreamFileRead::Bytes(raw)
}

struct WriteStreamState {
    exists: bool,
    bytes: u64,
    line_count: u64,
    recovery_tail: u64,
    valid_lines: Option<Vec<Vec<u8>>>,
}

fn scan_stream_for_write(path: &Path) -> WriteStreamState {
    let raw = match read_stream_bytes_nofollow(path) {
        StreamFileRead::Missing => {
            return WriteStreamState {
                exists: false,
                bytes: 0,
                line_count: 0,
                recovery_tail: 0,
                valid_lines: Some(Vec::new()),
            };
        }
        StreamFileRead::NonRegularOrError => {
            return WriteStreamState {
                exists: true,
                bytes: 0,
                line_count: 0,
                recovery_tail: 0,
                valid_lines: Some(Vec::new()),
            };
        }
        StreamFileRead::Bytes(raw) => raw,
    };
    let complete_end = raw.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
    let mut line_count = 0u64;
    let mut recovery_tail = 0u64;
    let slice = &raw[..complete_end];
    for _ in slice.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        line_count += 1;
    }
    for line in slice.split(|b| *b == b'\n').rev().filter(|l| !l.is_empty()) {
        if let Ok(h) = serde_json::from_slice::<LineHeader>(line)
            && h.schema == Some(1)
        {
            if let Some((_, end, _)) = header_is_gap(&h) {
                recovery_tail = end;
                break;
            }
            if let Some(seq) = h.event_seq {
                recovery_tail = seq;
                break;
            }
        }
    }
    WriteStreamState {
        exists: true,
        bytes: raw.len() as u64,
        line_count,
        recovery_tail,
        valid_lines: None,
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn scan_stream_file(path: &Path) -> StreamScan {
    scan_stream_file_checked(path).1
}

fn scan_stream_file_checked(path: &Path) -> (bool, StreamScan) {
    let raw = match read_stream_bytes_nofollow(path) {
        StreamFileRead::Missing => return (false, StreamScan::default()),
        StreamFileRead::NonRegularOrError => return (true, StreamScan::default()),
        StreamFileRead::Bytes(raw) => raw,
    };
    let complete_end = raw.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1);
    let mut scan = StreamScan {
        bytes: raw.len() as u64,
        ..StreamScan::default()
    };
    for line in raw[..complete_end]
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
    {
        let Ok(h) = serde_json::from_slice::<LineHeader>(line) else {
            scan.corrupt_lines += 1;
            continue;
        };
        if h.schema != Some(1) {
            scan.corrupt_lines += 1;
            continue;
        }
        let seq = h.event_seq.unwrap_or(0);
        if let Some((start, end, lost)) = header_is_gap(&h) {
            if scan.first_gap.is_none() {
                scan.first_gap = Some((start, end, lost));
            }
            scan.recovery_tail = scan.recovery_tail.max(end);
            scan.max_seq = scan.max_seq.max(end);
        } else {
            scan.recovery_tail = scan.recovery_tail.max(seq);
            scan.max_seq = scan.max_seq.max(seq);
        }
        scan.lines.push(line.to_vec());
    }
    (true, scan)
}

fn stream_dir_and_name(diag_dir: &Path, stream: &str) -> io::Result<(OwnedFd, String)> {
    let rel = stream_rel_path(stream)?;
    let full = diag_dir.join(&rel);
    let parent = full
        .parent()
        .ok_or_else(|| io::Error::other("missing stream parent"))?;
    ensure_real_dir(parent)?;
    let dir_fd = open_dir_nofollow(parent)?;
    let file_name = full
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| io::Error::other("invalid stream file name"))?
        .to_owned();
    Ok((dir_fd, file_name))
}

fn serialize_line(value: &Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(value).expect("serialises");
    b.push(b'\n');
    b
}

fn gap_marker_value(args: &GapMarkerArgs<'_>, corr_key: &str) -> Value {
    json!({
        "schema": 1,
        "event_seq": args.end_seq,
        "parent_seq": Value::Null,
        "parent_stream": args.stream,
        "correlation_key": corr_key,
        "hook_invocation_id": Value::Null,
        "ts": args.ts,
        "monotonic_ns": Value::Null,
        "run_alias": args.run,
        "task": Value::Null,
        "attempt": Value::Null,
        "invocation": Value::Null,
        "host_session_id": Value::Null,
        "session_generation": Value::Null,
        "hook_name": "none",
        "event_kind": "none",
        "fact_kind": Value::Null,
        "spool_line": Value::Null,
        "verdict_category": "record_lost",
        "reason_code": args.reason_code,
        "runtime": {
            "binary_path": Value::Null,
            "binary_version": env!("CARGO_PKG_VERSION"),
            "binary_sha256": Value::Null,
            "binary_digest_source": "unavailable",
            "host_kind": "generic",
            "host_version": Value::Null,
            "outcome": Value::Null,
            "exit_code": Value::Null
        },
        "ledger_read_state": "not_attempted",
        "ledger_read_error": Value::Null,
        "ledger_snapshot": Value::Null,
        "state_diagnosis": Value::Null,
        "start_seq": args.start_seq,
        "end_seq": args.end_seq,
        "lost_count": args.lost_count,
        "metrics": {
            "normal_denominator": 0,
            "lost_count": args.lost_count,
            "lost_count_unknown": args.prior_gap_unknown,
            "dropped_count": 0,
            "dropped_count_unknown": false,
            "error_count": 0,
            "gap_range": [args.start_seq, args.end_seq]
        }
    })
}

fn line_seq(line: &[u8]) -> u64 {
    serde_json::from_slice::<LineHeader>(line)
        .ok()
        .and_then(|h| h.event_seq)
        .unwrap_or(0)
}

fn build_rotated_stream(
    lines: &[Vec<u8>],
    spec: &RotateSpec<'_>,
    corr_fn: &dyn Fn() -> String,
) -> Option<(Vec<u8>, u64, u64, u64, usize)> {
    let mut head: Vec<Vec<u8>> = Vec::new();
    let mut existing_gap: Option<(u64, u64, u64)> = None;
    let mut body: Vec<Vec<u8>> = Vec::new();
    for raw in lines {
        let gap = if contains_bytes(raw, b"record_lost") {
            serde_json::from_slice::<LineHeader>(raw)
                .ok()
                .and_then(|h| header_is_gap(&h))
        } else {
            None
        };
        if let Some(g) = gap
            && existing_gap.is_none()
        {
            existing_gap = Some(g);
        } else if existing_gap.is_none() && head.len() < spec.head_keep {
            head.push(raw.clone());
        } else {
            body.push(raw.clone());
        }
    }
    if body.len() <= spec.tail_keep && existing_gap.is_none() {
        return None;
    }
    let split = body.len().saturating_sub(spec.tail_keep);
    let evicted_mid = &body[..split];
    let tail = &body[split..];
    if evicted_mid.is_empty() && existing_gap.is_none() {
        return None;
    }

    let mut min_seq = existing_gap.map(|g| g.0);
    let mut max_seq = existing_gap.map(|g| g.1);
    for l in evicted_mid {
        if let Ok(x) = serde_json::from_slice::<LineHeader>(l) {
            let s0 = x.start_seq.or(x.event_seq);
            let s1 = x.end_seq.or(x.event_seq);
            if let (Some(a), Some(b)) = (s0, s1) {
                min_seq = Some(min_seq.map_or(a, |m| m.min(a)));
                max_seq = Some(max_seq.map_or(b, |m| m.max(b)));
            }
        }
    }
    let (Some(start_seq), Some(end_seq)) = (min_seq, max_seq) else {
        return None;
    };
    let lost_count = end_seq.saturating_sub(start_seq) + 1;
    let gap_val = gap_marker_value(
        &GapMarkerArgs {
            stream: spec.stream,
            run: spec.run,
            start_seq,
            end_seq,
            lost_count,
            reason_code: "retention_evicted",
            prior_gap_unknown: spec.prior_gap_unknown,
            ts: spec.ts,
        },
        &corr_fn(),
    );
    let gap_bytes = serde_json::to_vec(&gap_val).expect("serialises");

    let mut out = Vec::new();
    for h in &head {
        out.extend_from_slice(h);
        out.push(b'\n');
    }
    out.extend_from_slice(&gap_bytes);
    out.push(b'\n');
    for t in tail {
        out.extend_from_slice(t);
        out.push(b'\n');
    }
    let total_lines = head.len() + 1 + tail.len();
    Some((out, start_seq, end_seq, lost_count, total_lines))
}

fn rotate_unassociated_bytes(
    lines: &[Vec<u8>],
    max_keep: usize,
    stream: &str,
    prior_gap_unknown: bool,
    ts: &str,
    corr_fn: &dyn Fn() -> String,
) -> Option<(Vec<u8>, u64, u64, u64, usize)> {
    let mut non_gap: Vec<&Vec<u8>> = Vec::new();
    let mut min_seq: Option<u64> = None;
    let mut max_seq: Option<u64> = None;
    for raw in lines {
        let gap = if contains_bytes(raw, b"record_lost") {
            serde_json::from_slice::<LineHeader>(raw)
                .ok()
                .and_then(|h| header_is_gap(&h))
        } else {
            None
        };
        if let Some((a, b, _)) = gap {
            min_seq = Some(min_seq.map_or(a, |m| m.min(a)));
            max_seq = Some(max_seq.map_or(b, |m| m.max(b)));
        } else {
            non_gap.push(raw);
        }
    }
    if non_gap.len() <= max_keep && min_seq.is_none() {
        return None;
    }
    let drop_n = non_gap.len().saturating_sub(max_keep);
    for l in &non_gap[..drop_n] {
        let s = line_seq(l);
        if s > 0 {
            min_seq = Some(min_seq.map_or(s, |m| m.min(s)));
            max_seq = Some(max_seq.map_or(s, |m| m.max(s)));
        }
    }
    let mut out = Vec::new();
    let mut lines_count = 0usize;
    let (mut g0, mut g1, mut gl) = (0, 0, 0);
    if let (Some(a), Some(b)) = (min_seq, max_seq) {
        let lost = b.saturating_sub(a) + 1;
        let marker = gap_marker_value(
            &GapMarkerArgs {
                stream,
                run: None,
                start_seq: a,
                end_seq: b,
                lost_count: lost,
                reason_code: "retention_evicted",
                prior_gap_unknown,
                ts,
            },
            &corr_fn(),
        );
        let gb = serde_json::to_vec(&marker).expect("serialises");
        out.extend_from_slice(&gb);
        out.push(b'\n');
        lines_count += 1;
        (g0, g1, gl) = (a, b, lost);
    }
    for l in &non_gap[drop_n..] {
        out.extend_from_slice(l);
        out.push(b'\n');
        lines_count += 1;
    }
    Some((out, g0, g1, gl, lines_count))
}

fn append_bytes_in(
    dir_fd: &OwnedFd,
    name: &str,
    bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    check_budget(deadline)?;
    let fd = openat(
        dir_fd,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::APPEND | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other(format!("{name} is not a regular file")));
    }
    let mut file = File::from(fd);
    file.write_all(bytes)?;
    check_budget(deadline)?;
    maybe_signal_and_delay_fsync();
    fsync(&file).map_err(io::Error::from)?;
    Ok(())
}

fn meta_byte_len(meta: &Meta) -> u64 {
    serde_json::to_vec(meta).map_or(MAX_META_BYTES as u64, |v| v.len() as u64)
}

struct BatchIo<'a> {
    dir_fd: &'a OwnedFd,
    stream_dir_fd: &'a OwnedFd,
    stream_file_name: &'a str,
    stream_path: &'a Path,
    deadline: Instant,
}

fn recover_entry_meta_and_gap(
    ctx: &WriteBatchCtx<'_>,
    io_ctx: &BatchIo<'_>,
    scan: &mut WriteStreamState,
    meta: &mut Meta,
    corr_fn: &dyn Fn() -> String,
    outcome: &mut WriteOutcome,
) -> Option<StreamMeta> {
    if let Some(hit) = meta.streams.get(ctx.stream).cloned() {
        let post_lo = hit
            .reentry_floor_seq
            .map_or(scan.recovery_tail + 1, |f| (scan.recovery_tail + 1).max(f));
        let hi = hit.next_seq.saturating_sub(1);
        if post_lo <= hi {
            if test_fault_hit("reentry.before_gap") {
                outcome.dropped_io = true;
                return None;
            }
            let lost = hi - post_lo + 1;
            let gap = gap_marker_value(
                &GapMarkerArgs {
                    stream: ctx.stream,
                    run: ctx.run_alias,
                    start_seq: post_lo,
                    end_seq: hi,
                    lost_count: lost,
                    reason_code: "io_write_failed",
                    prior_gap_unknown: hit.prior_gap_unknown,
                    ts: ctx.ts_now,
                },
                &corr_fn(),
            );
            let line = serialize_line(&gap);
            if meta.total_events_cached + 1 > GLOBAL_MAX_EVENTS
                || meta.total_bytes_cached + line.len() as u64 + TIMEOUT_RESERVED_BYTES
                    > GLOBAL_MAX_BYTES
            {
                outcome.dropped_saturated = true;
                return None;
            }
            if append_bytes_in(
                io_ctx.stream_dir_fd,
                io_ctx.stream_file_name,
                &line,
                io_ctx.deadline,
            )
            .is_err()
            {
                outcome.dropped_io = true;
                return None;
            }
            meta.total_events_cached += 1;
            meta.total_bytes_cached += line.len() as u64;
            scan.line_count += 1;
            if let Some(ref mut v) = scan.valid_lines {
                v.push(line[..line.len() - 1].to_vec());
            }
            scan.bytes += line.len() as u64;
            scan.recovery_tail = scan.recovery_tail.max(hi);
            if test_fault_hit("reentry.after_gap_before_meta") {
                outcome.dropped_io = true;
                return None;
            }
        }
        return Some(hit);
    }
    if scan.exists {
        let start_seq = (scan.recovery_tail + 1).max(meta.global_seq_floor + 1);
        let prior_gap_unknown = start_seq > scan.recovery_tail + 1;
        Some(StreamMeta {
            next_seq: start_seq,
            evicted_min_seq: 0,
            evicted_max_seq: 0,
            evicted_count: 0,
            reentry_floor_seq: Some(start_seq),
            prior_gap_unknown,
        })
    } else {
        Some(StreamMeta {
            next_seq: 1,
            evicted_min_seq: 0,
            evicted_max_seq: 0,
            evicted_count: 0,
            reentry_floor_seq: None,
            prior_gap_unknown: false,
        })
    }
}

struct RotateEvent<'a> {
    meta: &'a mut Meta,
    rollback_meta: Meta,
    entry: &'a mut StreamMeta,
    scan: &'a mut WriteStreamState,
    line: &'a [u8],
    assigned: u64,
    corr_fn: &'a dyn Fn() -> String,
    outcome: &'a mut WriteOutcome,
}

fn commit_rotated_event(
    ctx: &WriteBatchCtx<'_>,
    io_ctx: &BatchIo<'_>,
    ev: RotateEvent<'_>,
) -> bool {
    let existing_lines = match ev.scan.valid_lines.take() {
        Some(v) => v,
        None => scan_stream_file(io_ctx.stream_path).lines,
    };
    let old_lines = existing_lines.len() as u64;
    let mut candidate = existing_lines;
    candidate.push(ev.line[..ev.line.len() - 1].to_vec());
    let rotated = if ctx.stream == UNASSOCIATED_STREAM {
        rotate_unassociated_bytes(
            &candidate,
            UNASSOCIATED_MIN_TAIL,
            ctx.stream,
            ev.entry.prior_gap_unknown,
            ctx.ts_now,
            ev.corr_fn,
        )
    } else {
        build_rotated_stream(
            &candidate,
            &RotateSpec {
                stream: ctx.stream,
                run: ctx.run_alias,
                head_keep: HEAD_KEEP,
                tail_keep: TAIL_KEEP,
                prior_gap_unknown: ev.entry.prior_gap_unknown,
                ts: ctx.ts_now,
            },
            ev.corr_fn,
        )
    };
    let mut rollback_meta = ev.rollback_meta;
    let Some((new_bytes, g_min, g_max, g_lost, new_count)) = rotated else {
        rollback_meta.unsequenced_drops += 1;
        let _ = write_meta(io_ctx.dir_fd, &rollback_meta, io_ctx.deadline);
        ev.outcome.dropped_saturated = true;
        return false;
    };
    let old_bytes = ev.scan.bytes;
    let new_total_events = ev
        .meta
        .total_events_cached
        .saturating_sub(old_lines)
        .saturating_add(new_count as u64);
    let new_total_bytes = ev
        .meta
        .total_bytes_cached
        .saturating_sub(old_bytes)
        .saturating_add(new_bytes.len() as u64);
    let still_global_over = (new_total_events > GLOBAL_MAX_EVENTS)
        || (new_total_bytes + meta_byte_len(ev.meta) + TIMEOUT_RESERVED_BYTES > GLOBAL_MAX_BYTES);
    if still_global_over {
        rollback_meta.unsequenced_drops += 1;
        let _ = write_meta(io_ctx.dir_fd, &rollback_meta, io_ctx.deadline);
        ev.outcome.dropped_saturated = true;
        return false;
    }
    if write_meta(io_ctx.dir_fd, ev.meta, io_ctx.deadline).is_err() {
        ev.outcome.dropped_io = true;
        return false;
    }
    if atomic_replace_in(
        io_ctx.stream_dir_fd,
        io_ctx.stream_file_name,
        &new_bytes,
        io_ctx.deadline,
    )
    .is_err()
    {
        ev.outcome.dropped_io = true;
        return false;
    }
    ev.entry.evicted_min_seq = g_min;
    ev.entry.evicted_max_seq = g_max;
    ev.entry.evicted_count = g_lost;
    ev.meta
        .streams
        .touch_or_insert(ctx.stream.to_owned(), ev.entry.clone());
    ev.meta.total_events_cached = new_total_events;
    ev.meta.total_bytes_cached = new_total_bytes;
    let _ = write_meta(io_ctx.dir_fd, ev.meta, io_ctx.deadline);
    ev.scan.valid_lines = Some(
        new_bytes[..new_bytes.len().saturating_sub(1)]
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| l.to_vec())
            .collect(),
    );
    ev.scan.line_count = new_count as u64;
    ev.scan.bytes = new_bytes.len() as u64;
    ev.scan.recovery_tail = ev.scan.recovery_tail.max(ev.assigned);
    ev.outcome
        .assigned_seqs
        .push((ctx.stream.to_owned(), ev.assigned));
    true
}

pub fn write_hook_or_cli_batch(
    ctx: &WriteBatchCtx<'_>,
    events: &mut [Value],
    corr_fn: &dyn Fn() -> String,
) -> WriteOutcome {
    let mut outcome = WriteOutcome::default();
    if diag_disabled() || events.is_empty() {
        return outcome;
    }
    let Ok(rel) = stream_rel_path(ctx.stream) else {
        outcome.dropped_io = true;
        return outcome;
    };
    let start = Instant::now();
    let deadline = start + effective_total_budget();
    let lock_dl = deadline.min(start + effective_lock_timeout());

    if ensure_real_dir(ctx.diag_dir).is_err() {
        outcome.dropped_io = true;
        return outcome;
    }
    let Ok(dir_fd) = open_dir_nofollow(ctx.diag_dir) else {
        outcome.dropped_io = true;
        return outcome;
    };
    let Ok(lock_file) = open_regular_rw_in(&dir_fd, ".lock") else {
        outcome.dropped_io = true;
        return outcome;
    };
    match try_lock_until(&lock_file, lock_dl, deadline) {
        Ok(true) => {}
        Ok(false) => {
            outcome.dropped_lock_timeout = true;
            let line = make_timeout_spool_line(
                ctx.ts_now,
                ctx.run_alias,
                ctx.hook_name_for_timeout,
                ctx.corr_key_for_timeout,
            );
            let _ = record_timeout_spool(ctx.diag_dir, &line, deadline);
            return outcome;
        }
        Err(_) => {
            outcome.dropped_io = true;
            return outcome;
        }
    }
    let _lock_guard = FlockGuard(lock_file);

    let mut meta = read_meta(&dir_fd);
    if drain_timeout_spool(&dir_fd, &mut meta, deadline).is_err() || check_budget(deadline).is_err()
    {
        outcome.dropped_io = true;
        return outcome;
    }

    let stream_path = ctx.diag_dir.join(rel);
    let Ok((stream_dir_fd, stream_file_name)) = stream_dir_and_name(ctx.diag_dir, ctx.stream)
    else {
        outcome.dropped_io = true;
        return outcome;
    };
    let io_ctx = BatchIo {
        dir_fd: &dir_fd,
        stream_dir_fd: &stream_dir_fd,
        stream_file_name: &stream_file_name,
        stream_path: &stream_path,
        deadline,
    };
    let mut scan = scan_stream_for_write(&stream_path);
    let is_unassoc = ctx.stream == UNASSOCIATED_STREAM;
    let stream_max_events = if is_unassoc {
        MAX_UNASSOCIATED_EVENTS
    } else {
        max_run_events()
    };
    let stream_max_bytes = if is_unassoc {
        MAX_UNASSOCIATED_BYTES
    } else {
        MAX_RUN_BYTES
    };

    let Some(mut entry) =
        recover_entry_meta_and_gap(ctx, &io_ctx, &mut scan, &mut meta, corr_fn, &mut outcome)
    else {
        return outcome;
    };

    let mut prev_seq_in_batch: Option<u64> = None;
    for event in events.iter_mut() {
        let rollback_meta = meta.clone();
        let assigned = entry.next_seq;
        entry.next_seq = assigned + 1;
        event["event_seq"] = json!(assigned);
        if ctx.is_hook_path
            && let Some(p) = prev_seq_in_batch
            && event.get("parent_seq").is_none_or(Value::is_null)
        {
            event["parent_seq"] = json!(p);
            if event.get("parent_stream").is_none_or(Value::is_null) {
                event["parent_stream"] = json!(ctx.stream);
            }
        }
        prev_seq_in_batch = if ctx.is_hook_path {
            Some(assigned)
        } else {
            None
        };

        if let Some((evicted_name, evicted_meta)) = meta
            .streams
            .touch_or_insert(ctx.stream.to_owned(), entry.clone())
        {
            let floor_bump = evicted_meta.next_seq.saturating_sub(1);
            meta.global_seq_floor = meta.global_seq_floor.max(floor_bump);
            meta.overflow_evicted_count = meta
                .overflow_evicted_count
                .saturating_add(evicted_meta.evicted_count);
            if evicted_name == ctx.stream {
                outcome.dropped_io = true;
                return outcome;
            }
        }
        let line = serialize_line(event);

        let local_over_est = (scan.line_count + 1 > stream_max_events)
            || (scan.bytes + line.len() as u64 > stream_max_bytes);
        let global_over = (meta.total_events_cached + 1 > GLOBAL_MAX_EVENTS)
            || (meta.total_bytes_cached + line.len() as u64 + TIMEOUT_RESERVED_BYTES
                > GLOBAL_MAX_BYTES);

        if local_over_est && scan.valid_lines.is_none() {
            let full = scan_stream_file(&stream_path);
            scan.line_count = full.lines.len() as u64;
            scan.bytes = full.bytes;
            scan.recovery_tail = scan.recovery_tail.max(full.recovery_tail);
            scan.valid_lines = Some(full.lines);
        }
        let local_over = (scan.line_count + 1 > stream_max_events)
            || (scan.bytes + line.len() as u64 > stream_max_bytes);

        if local_over || global_over {
            if !commit_rotated_event(
                ctx,
                &io_ctx,
                RotateEvent {
                    meta: &mut meta,
                    rollback_meta,
                    entry: &mut entry,
                    scan: &mut scan,
                    line: &line,
                    assigned,
                    corr_fn,
                    outcome: &mut outcome,
                },
            ) {
                return outcome;
            }
            continue;
        }

        if write_meta(&dir_fd, &meta, deadline).is_err() {
            outcome.dropped_io = true;
            return outcome;
        }
        if test_fault_hit("reentry.after_meta_before_event")
            || test_fault_hit("write.after_meta_before_event")
            || (assigned == 102 && test_fault_hit("reentry.after_meta_before_event_102"))
        {
            outcome.dropped_io = true;
            return outcome;
        }
        if test_fault_hit("write.tail_truncate") {
            let half = &line[..line.len() / 2];
            let _ = append_bytes_in(&stream_dir_fd, &stream_file_name, half, deadline);
            outcome.dropped_io = true;
            return outcome;
        }
        if append_bytes_in(&stream_dir_fd, &stream_file_name, &line, deadline).is_err() {
            outcome.dropped_io = true;
            return outcome;
        }
        meta.total_events_cached += 1;
        meta.total_bytes_cached += line.len() as u64;
        let _ = write_meta(&dir_fd, &meta, deadline);
        scan.line_count += 1;
        if let Some(ref mut v) = scan.valid_lines {
            v.push(line[..line.len() - 1].to_vec());
        }
        scan.bytes += line.len() as u64;
        scan.recovery_tail = scan.recovery_tail.max(assigned);
        outcome
            .assigned_seqs
            .push((ctx.stream.to_owned(), assigned));
    }

    outcome
}

fn is_run_ended(common: &Path, run: &str) -> bool {
    if !is_valid_run_id(run) {
        return false;
    }
    let dir = common.join("agent-flow").join("runs").join(run);
    let Ok(dir_fd) = open_dir_nofollow(&dir) else {
        return false;
    };
    if openat(
        &dir_fd,
        "aborted.json",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .is_ok()
    {
        return true;
    }
    let Ok(Some(bytes)) = read_regular_in_limited(&dir_fd, "ledger.jsonl", MAX_STREAM_SCAN_BYTES)
    else {
        return false;
    };
    let read = af_core::read(&bytes, run);
    crate::runsel::ended(&read.ledger.records)
}

fn stream_last_ts_secs(scan: &StreamScan, path: &Path) -> i64 {
    if let Some(last) = scan.lines.last()
        && let Ok(h) = serde_json::from_slice::<LineHeader>(last)
        && let Some(ts) = h.ts.as_deref()
        && let Some(secs) = crate::project::epoch_seconds(ts)
    {
        return secs;
    }
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).map_or(0, |m| m.mtime())
}

fn collect_all_streams(diag_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let unassoc = diag_dir.join("unassociated.jsonl");
    if fs::symlink_metadata(&unassoc).is_ok_and(|m| m.is_file()) {
        out.push((UNASSOCIATED_STREAM.to_owned(), unassoc));
    }
    let runs_dir = diag_dir.join("runs");
    if let Ok(rd) = fs::read_dir(&runs_dir) {
        for entry in rd.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_valid_run_id(&name) {
                continue;
            }
            let ev = entry.path().join("events.jsonl");
            if fs::symlink_metadata(&ev).is_ok_and(|m| m.is_file()) {
                out.push((format!("runs/{name}"), ev));
            }
        }
    }
    af_core::sort::by(&mut out, &mut |a, b| a.0.cmp(&b.0));
    out
}

fn recompute_cached_totals(diag_dir: &Path, meta: &mut Meta) -> (u64, u64) {
    let mut total_events = 0u64;
    let mut total_bytes = 0u64;
    for (_, path) in collect_all_streams(diag_dir) {
        let scan = scan_stream_file(&path);
        total_events += scan.lines.len() as u64;
        total_bytes += scan.bytes;
    }
    meta.total_events_cached = total_events;
    meta.total_bytes_cached = total_bytes;
    (total_events, total_bytes)
}

fn unlink_stream_file_nofollow(diag_dir: &Path, stream: &str) -> bool {
    let Ok(rel) = stream_rel_path(stream) else {
        return false;
    };
    let full = diag_dir.join(rel);
    let Some(parent) = full.parent() else {
        return false;
    };
    let Some(file_name) = full.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let unlinked = match open_dir_nofollow(parent) {
        Ok(dir_fd) => matches!(
            unlinkat(&dir_fd, file_name, AtFlags::empty()),
            Ok(()) | Err(rustix::io::Errno::NOENT)
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(_) => false,
    };
    if unlinked
        && let Some(run) = stream.strip_prefix("runs/")
        && let Ok(runs_fd) = open_dir_nofollow(&diag_dir.join("runs"))
    {
        let _ = unlinkat(&runs_fd, run, AtFlags::REMOVEDIR);
    }
    unlinked
}

fn remove_stream_file(diag_dir: &Path, stream: &str, meta: &mut Meta) -> bool {
    if stream_rel_path(stream).is_err() {
        return false;
    }
    meta.streams.remove(stream);
    unlink_stream_file_nofollow(diag_dir, stream)
}

fn delete_unfinished_stream(
    diag_dir: &Path,
    stream: &str,
    scan: &StreamScan,
    meta: &mut Meta,
) -> bool {
    if stream_rel_path(stream).is_err() {
        return false;
    }
    let unlinked = unlink_stream_file_nofollow(diag_dir, stream);
    if let Some(mut entry) = meta.streams.get(stream).cloned() {
        if scan.max_seq > 0 {
            entry.evicted_min_seq = if entry.evicted_min_seq == 0 {
                1
            } else {
                entry.evicted_min_seq.min(1)
            };
            entry.evicted_max_seq = entry.evicted_max_seq.max(scan.max_seq);
            entry.evicted_count = entry
                .evicted_max_seq
                .saturating_sub(entry.evicted_min_seq)
                .saturating_add(1);
            entry.reentry_floor_seq = Some(
                entry
                    .reentry_floor_seq
                    .map_or(scan.max_seq + 1, |f| f.max(scan.max_seq + 1)),
            );
        }
        meta.streams.touch_or_insert(stream.to_owned(), entry);
    } else if scan.max_seq > 0 {
        let mut entry = StreamMeta {
            next_seq: scan.max_seq + 1,
            evicted_min_seq: 1,
            evicted_max_seq: scan.max_seq,
            evicted_count: scan.max_seq,
            reentry_floor_seq: Some(scan.max_seq + 1),
            prior_gap_unknown: false,
        };
        if let Some((_, dropped)) = meta
            .streams
            .touch_or_insert(stream.to_owned(), entry.clone())
        {
            meta.global_seq_floor = meta
                .global_seq_floor
                .max(dropped.next_seq.saturating_sub(1));
            meta.overflow_evicted_count = meta
                .overflow_evicted_count
                .saturating_add(dropped.evicted_count);
            entry.prior_gap_unknown = true;
            meta.streams.touch_or_insert(stream.to_owned(), entry);
        }
    }
    unlinked
}

fn global_over_budget(diag_dir: &Path, meta: &Meta) -> (bool, u64, u64) {
    let mut events = 0u64;
    let mut bytes = 0u64;
    for (_, path) in collect_all_streams(diag_dir) {
        let s = scan_stream_file(&path);
        events += s.lines.len() as u64;
        bytes += s.bytes;
    }
    let meta_b = meta_byte_len(meta);
    let total_b = bytes + meta_b + TIMEOUT_RESERVED_BYTES;
    let over = events > GLOBAL_MAX_EVENTS || total_b > GLOBAL_MAX_BYTES;
    (over, events, total_b)
}

struct EvictStreamState {
    name: String,
    scan: StreamScan,
    last_ts: i64,
    ended: bool,
}

fn load_evict_states(diag_dir: &Path, common: &Path) -> Vec<EvictStreamState> {
    collect_all_streams(diag_dir)
        .into_iter()
        .map(|(name, path)| {
            let scan = scan_stream_file(&path);
            let last_ts = stream_last_ts_secs(&scan, &path);
            let ended = name
                .strip_prefix("runs/")
                .is_some_and(|r| is_run_ended(common, r));
            EvictStreamState {
                name,
                scan,
                last_ts,
                ended,
            }
        })
        .collect()
}

enum UnassocUpdate {
    Unchanged,
    Rewritten,
    Removed,
}

fn evict_expired_unassociated(
    diag_dir: &Path,
    st: &EvictStreamState,
    meta: &mut Meta,
    now_secs: i64,
    ts_now: &str,
    corr_fn: &dyn Fn() -> String,
    deadline: Instant,
) -> UnassocUpdate {
    let mut kept = Vec::new();
    let mut dropped_min: Option<u64> = None;
    let mut dropped_max: Option<u64> = None;
    let mut dropped_any = false;
    let mut prior_gap_unknown = meta
        .streams
        .get(UNASSOCIATED_STREAM)
        .is_some_and(|e| e.prior_gap_unknown);
    for line in &st.scan.lines {
        let Ok(h) = serde_json::from_slice::<LineHeader>(line) else {
            kept.push(line.clone());
            continue;
        };
        let expired =
            h.ts.as_deref()
                .and_then(crate::project::epoch_seconds)
                .is_some_and(|s| now_secs - s > RETENTION_WINDOW_SECS);
        if !expired {
            kept.push(line.clone());
            continue;
        }
        dropped_any = true;
        if let Some((start, end, _)) = header_is_gap(&h) {
            dropped_min = Some(dropped_min.map_or(start, |m| m.min(start)));
            dropped_max = Some(dropped_max.map_or(end, |m| m.max(end)));
            if h.metrics.as_ref().and_then(|m| m.lost_count_unknown) == Some(true) {
                prior_gap_unknown = true;
            }
        } else if let Some(s) = h.event_seq.filter(|&s| s > 0) {
            dropped_min = Some(dropped_min.map_or(s, |m| m.min(s)));
            dropped_max = Some(dropped_max.map_or(s, |m| m.max(s)));
        }
    }
    if !dropped_any {
        return UnassocUpdate::Unchanged;
    }
    if let (Ok((sfd, sname)), Some(a), Some(b)) = (
        stream_dir_and_name(diag_dir, UNASSOCIATED_STREAM),
        dropped_min,
        dropped_max,
    ) {
        let lost = b.saturating_sub(a) + 1;
        let mut out = serialize_line(&gap_marker_value(
            &GapMarkerArgs {
                stream: UNASSOCIATED_STREAM,
                run: None,
                start_seq: a,
                end_seq: b,
                lost_count: lost,
                reason_code: "retention_evicted",
                prior_gap_unknown,
                ts: ts_now,
            },
            &corr_fn(),
        ));
        for l in kept {
            out.extend_from_slice(&l);
            out.push(b'\n');
        }
        match atomic_replace_in_outcome(&sfd, &sname, &out, deadline) {
            ReplaceOutcome::Replaced | ReplaceOutcome::ReplacedSyncFailed(_) => {
                if let Some(entry) = meta.streams.get_mut(UNASSOCIATED_STREAM) {
                    entry.evicted_min_seq = a;
                    entry.evicted_max_seq = b;
                    entry.evicted_count = lost;
                    entry.prior_gap_unknown |= prior_gap_unknown;
                }
                UnassocUpdate::Rewritten
            }
            ReplaceOutcome::FailedBeforeRename(_) => UnassocUpdate::Unchanged,
        }
    } else if remove_stream_file(diag_dir, UNASSOCIATED_STREAM, meta) {
        UnassocUpdate::Removed
    } else {
        UnassocUpdate::Unchanged
    }
}

fn evict_stage1_retention(
    diag_dir: &Path,
    states: Vec<EvictStreamState>,
    meta: &mut Meta,
    now_secs: i64,
    ts_now: &str,
    corr_fn: &dyn Fn() -> String,
    deadline: Instant,
) -> Option<Vec<EvictStreamState>> {
    let mut kept = Vec::with_capacity(states.len());
    let mut stopped = false;
    for mut st in states {
        if stopped || check_budget(deadline).is_err() {
            stopped = true;
            kept.push(st);
            continue;
        }
        if st.name == UNASSOCIATED_STREAM {
            match evict_expired_unassociated(
                diag_dir, &st, meta, now_secs, ts_now, corr_fn, deadline,
            ) {
                UnassocUpdate::Unchanged => kept.push(st),
                UnassocUpdate::Rewritten => {
                    if check_budget(deadline).is_err() {
                        return None;
                    }
                    st.scan = scan_stream_file(&diag_dir.join("unassociated.jsonl"));
                    kept.push(st);
                }
                UnassocUpdate::Removed => {}
            }
        } else if now_secs - st.last_ts > RETENTION_WINDOW_SECS {
            let removed = if st.ended {
                remove_stream_file(diag_dir, &st.name, meta)
            } else {
                delete_unfinished_stream(diag_dir, &st.name, &st.scan, meta)
            };
            if !removed {
                kept.push(st);
            }
        } else {
            kept.push(st);
        }
    }
    Some(kept)
}

fn evict_stage2_ended_runs(
    diag_dir: &Path,
    states: Vec<EvictStreamState>,
    meta: &mut Meta,
    deadline: Instant,
) -> (bool, u64, u64) {
    let mut events = 0u64;
    let mut bytes = 0u64;
    let mut ended = Vec::new();
    for st in states {
        events += st.scan.lines.len() as u64;
        bytes += st.scan.bytes;
        if st.ended {
            ended.push(st);
        }
    }
    let over = |ev: u64, b: u64, m: &Meta| {
        ev > GLOBAL_MAX_EVENTS || b + meta_byte_len(m) + TIMEOUT_RESERVED_BYTES > GLOBAL_MAX_BYTES
    };
    if !over(events, bytes, meta) {
        return (false, events, bytes);
    }
    af_core::sort::by_key(&mut ended, |s| s.last_ts);
    for st in ended {
        if check_budget(deadline).is_err() || !over(events, bytes, meta) {
            break;
        }
        let st_events = st.scan.lines.len() as u64;
        let st_bytes = st.scan.bytes;
        if remove_stream_file(diag_dir, &st.name, meta) {
            events = events.saturating_sub(st_events);
            bytes = bytes.saturating_sub(st_bytes);
        }
    }
    (over(events, bytes, meta), events, bytes)
}

fn evict_stage3_unassociated(
    diag_dir: &Path,
    meta: &mut Meta,
    ts_now: &str,
    corr_fn: &dyn Fn() -> String,
    deadline: Instant,
) {
    let u_path = diag_dir.join("unassociated.jsonl");
    let u_scan = scan_stream_file(&u_path);
    let prior_unknown = meta
        .streams
        .get(UNASSOCIATED_STREAM)
        .is_some_and(|e| e.prior_gap_unknown);
    if u_scan.lines.len() > UNASSOCIATED_MIN_TAIL
        && let Some((new_bytes, g_min, g_max, g_lost, _)) = rotate_unassociated_bytes(
            &u_scan.lines,
            UNASSOCIATED_MIN_TAIL,
            UNASSOCIATED_STREAM,
            prior_unknown,
            ts_now,
            corr_fn,
        )
        && let Ok((sfd, sname)) = stream_dir_and_name(diag_dir, UNASSOCIATED_STREAM)
        && atomic_replace_in(&sfd, &sname, &new_bytes, deadline).is_ok()
        && let Some(entry) = meta.streams.get_mut(UNASSOCIATED_STREAM)
    {
        entry.evicted_min_seq = g_min;
        entry.evicted_max_seq = g_max;
        entry.evicted_count = g_lost;
    }
}

struct ShrinkRunOpts<'a> {
    diag_dir: &'a Path,
    st: &'a EvictStreamState,
    q: u64,
    b_run: u64,
    ts_now: &'a str,
    corr_fn: &'a dyn Fn() -> String,
    deadline: Instant,
}

fn shrink_unfinished_run(opts: &ShrinkRunOpts<'_>, meta: &mut Meta) {
    if opts.q < 3 {
        delete_unfinished_stream(opts.diag_dir, &opts.st.name, &opts.st.scan, meta);
        return;
    }
    let run_id = opts.st.name.strip_prefix("runs/");
    let (max_h, max_t) = if opts.q >= (HEAD_KEEP + 1 + TAIL_KEEP) as u64 {
        (HEAD_KEEP, TAIL_KEEP)
    } else {
        let rem = (opts.q as usize).saturating_sub(1);
        let h = HEAD_KEEP.min(rem.saturating_sub(1)).max(1);
        let t = (rem - h).max(1);
        (h, t)
    };
    let mut placed = false;
    let mut t = max_t;
    let mut h = max_h;
    loop {
        if check_budget(opts.deadline).is_err() {
            break;
        }
        if let Some((new_bytes, g_min, g_max, g_lost, _)) = build_rotated_stream(
            &opts.st.scan.lines,
            &RotateSpec {
                stream: &opts.st.name,
                run: run_id,
                head_keep: h,
                tail_keep: t,
                prior_gap_unknown: meta
                    .streams
                    .get(&opts.st.name)
                    .is_some_and(|e| e.prior_gap_unknown),
                ts: opts.ts_now,
            },
            opts.corr_fn,
        ) {
            if new_bytes.len() as u64 <= opts.b_run {
                if let Ok((sfd, sname)) = stream_dir_and_name(opts.diag_dir, &opts.st.name)
                    && atomic_replace_in(&sfd, &sname, &new_bytes, opts.deadline).is_ok()
                {
                    if let Some(entry) = meta.streams.get_mut(&opts.st.name) {
                        entry.evicted_min_seq = g_min;
                        entry.evicted_max_seq = g_max;
                        entry.evicted_count = g_lost;
                    }
                    placed = true;
                }
                break;
            }
        } else if opts.st.scan.lines.len() as u64 <= opts.q && opts.st.scan.bytes <= opts.b_run {
            placed = true;
            break;
        }
        if t > 1 {
            t -= 1;
        } else if h > 1 {
            h -= 1;
        } else {
            break;
        }
    }
    if !placed {
        delete_unfinished_stream(opts.diag_dir, &opts.st.name, &opts.st.scan, meta);
    }
}

fn evict_stage4_unfinished_runs(
    diag_dir: &Path,
    common: &Path,
    meta: &mut Meta,
    ts_now: &str,
    corr_fn: &dyn Fn() -> String,
    deadline: Instant,
) {
    let mut states = load_evict_states(diag_dir, common);
    states.retain(|s| s.name != UNASSOCIATED_STREAM && !s.ended);
    af_core::sort::by_key(&mut states, |s| s.last_ts);
    let u_scan = scan_stream_file(&diag_dir.join("unassociated.jsonl"));
    let e_unassoc = u_scan.lines.len() as u64;
    let b_unassoc = u_scan.bytes;
    let n_unfinished = states.len() as u64;
    if let (Some(q), Some(b_run)) = (
        GLOBAL_MAX_EVENTS
            .saturating_sub(e_unassoc)
            .checked_div(n_unfinished),
        GLOBAL_MAX_BYTES
            .saturating_sub(
                b_unassoc
                    .saturating_add(meta_byte_len(meta))
                    .saturating_add(TIMEOUT_RESERVED_BYTES),
            )
            .checked_div(n_unfinished),
    ) {
        for st in &states {
            if check_budget(deadline).is_err() {
                break;
            }
            shrink_unfinished_run(
                &ShrinkRunOpts {
                    diag_dir,
                    st,
                    q,
                    b_run,
                    ts_now,
                    corr_fn,
                    deadline,
                },
                meta,
            );
        }
    }
    while global_over_budget(diag_dir, meta).0 {
        if check_budget(deadline).is_err() {
            break;
        }
        let mut rem = load_evict_states(diag_dir, common);
        if rem.is_empty() {
            break;
        }
        af_core::sort::by_key(&mut rem, |s| s.last_ts);
        let mut progressed = false;
        for candidate in &rem {
            let removed = if candidate.name == UNASSOCIATED_STREAM {
                remove_stream_file(diag_dir, UNASSOCIATED_STREAM, meta)
            } else {
                delete_unfinished_stream(diag_dir, &candidate.name, &candidate.scan, meta)
            };
            if removed {
                progressed = true;
                break;
            }
        }
        if !progressed {
            break;
        }
    }
}

pub fn evict_global_on_write_exit(
    common: &Path,
    now_secs: i64,
    ts_now: &str,
    corr_fn: &dyn Fn() -> String,
) {
    if diag_disabled() {
        return;
    }
    let diag_dir = diag_root(common);
    if fs::symlink_metadata(&diag_dir).is_err() {
        return;
    }
    let start = Instant::now();
    let deadline = start + Duration::from_secs(5);
    let Ok(dir_fd) = open_dir_nofollow(&diag_dir) else {
        return;
    };
    let Ok(lock_file) = open_regular_rw_in(&dir_fd, ".lock") else {
        return;
    };
    if !matches!(try_lock_until(&lock_file, deadline, deadline), Ok(true)) {
        return;
    }
    let _lock_guard = FlockGuard(lock_file);
    let mut meta = read_meta(&dir_fd);
    let _ = drain_timeout_spool(&dir_fd, &mut meta, deadline);

    let mut cached: Option<(u64, u64)> = None;
    let mut still_over = false;
    if check_budget(deadline).is_ok() {
        let states = load_evict_states(&diag_dir, common);
        if let Some(remaining) = evict_stage1_retention(
            &diag_dir, states, &mut meta, now_secs, ts_now, corr_fn, deadline,
        ) {
            let (over, events, bytes) =
                evict_stage2_ended_runs(&diag_dir, remaining, &mut meta, deadline);
            still_over = over;
            cached = Some((events, bytes));
        }
    }
    if check_budget(deadline).is_ok() && still_over {
        evict_stage3_unassociated(&diag_dir, &mut meta, ts_now, corr_fn, deadline);
        still_over = check_budget(deadline).is_ok() && global_over_budget(&diag_dir, &meta).0;
        cached = None;
    }
    if check_budget(deadline).is_ok() && still_over {
        evict_stage4_unfinished_runs(&diag_dir, common, &mut meta, ts_now, corr_fn, deadline);
        cached = None;
    }

    if let Some((events, bytes)) = cached {
        meta.total_events_cached = events;
        meta.total_bytes_cached = bytes;
    } else if check_budget(deadline).is_ok() {
        recompute_cached_totals(&diag_dir, &mut meta);
    }
    let _ = write_meta(&dir_fd, &meta, deadline);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamDiagnostics {
    pub events: Vec<Value>,
    pub lost_count: u64,
    pub lost_count_unknown: bool,
    pub dropped_count: u64,
    pub dropped_count_unknown: bool,
    pub error_count: u64,
    pub gap_range: Option<[u64; 2]>,
}

pub fn read_stream_diagnostics(common: &Path, stream: &str) -> StreamDiagnostics {
    let Ok(rel) = stream_rel_path(stream) else {
        return StreamDiagnostics::default();
    };
    let diag_dir = diag_root(common);
    let Ok(dir_fd) = open_dir_nofollow(&diag_dir) else {
        return StreamDiagnostics::default();
    };
    let meta = read_meta(&dir_fd);
    let stream_path = diag_dir.join(rel);
    let (stream_exists, scan) = scan_stream_file_checked(&stream_path);
    let mut out = StreamDiagnostics {
        events: scan
            .lines
            .iter()
            .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
            .collect(),
        dropped_count: meta.unsequenced_drops,
        dropped_count_unknown: meta.timeout_drops_unknown,
        error_count: scan.corrupt_lines,
        ..StreamDiagnostics::default()
    };

    if let Some(hit) = meta.streams.get(stream) {
        let mut lo_gap: Option<(u64, u64)> = scan.first_gap.map(|(a, b, _)| (a, b));
        let post_lo = hit
            .reentry_floor_seq
            .map_or(scan.recovery_tail + 1, |f| (scan.recovery_tail + 1).max(f));
        let hi = hit.next_seq.saturating_sub(1);
        if post_lo <= hi {
            lo_gap = Some(match lo_gap {
                Some((a, b)) => (a.min(post_lo), b.max(hi)),
                None => (post_lo, hi),
            });
        }
        out.lost_count_unknown = hit.prior_gap_unknown;
        if hit.prior_gap_unknown {
            out.gap_range = None;
            out.lost_count = 0;
        } else if let Some((a, b)) = lo_gap {
            out.gap_range = Some([a, b]);
            out.lost_count = b.saturating_sub(a) + 1;
        }
    } else if stream_exists || meta.overflow_evicted_count > 0 || meta.global_seq_floor > 0 {
        out.lost_count_unknown = true;
        out.gap_range = None;
    }
    out
}
