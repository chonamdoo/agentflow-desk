use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail, ensure};
use desk_protocol::{DeskError, SetupCompleteResponse};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

const MAX_RECORD_BYTES: u64 = 512;
const SCOPE_HEX_LEN: usize = 64;
const ATTEMPT_ID_BYTES: usize = 16;
const ATTEMPT_ID_HEX_LEN: usize = ATTEMPT_ID_BYTES * 2;
const MAX_LEGACY_SEQUENCE: u64 = (1u64 << 63) - 1;

pub const RECOVERED: &str = "이전 설정을 저장하지 못했습니다. 여기서 이어가세요.";
pub const BUSY: &str = "다른 창에서 설정 저장 기록을 변경하고 있습니다. 잠시 후 다시 시도하세요.";
pub const RECORD_ERROR: &str =
    "설정 저장 기록을 갱신하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.";
pub const REJECTED: &str = "설정을 저장하지 못했습니다. 설정 저장만 다시 시도하세요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    path: Option<PathBuf>,
    scope: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Start,
    Skip,
    Rejected,
    Cleared,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    scope: String,
    attempt: String,
    phase: Phase,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyRecord {
    scope: String,
    sequence: u64,
    phase: Phase,
}

enum ValidRecord {
    Current(Record),
    Legacy(LegacyRecord),
}

impl ValidRecord {
    fn phase(&self) -> Phase {
        match self {
            Self::Current(record) => record.phase,
            Self::Legacy(record) => record.phase,
        }
    }

    fn attempt_id(&self) -> Option<&str> {
        match self {
            Self::Current(record) => Some(record.attempt.as_str()),
            Self::Legacy(_) => None,
        }
    }

    fn requires_persist(&self) -> bool {
        match self.phase() {
            Phase::Start | Phase::Skip | Phase::Rejected => true,
            Phase::Cleared => false,
        }
    }
}

pub struct Attempt {
    store: Store,
    attempt: String,
}

pub struct Dispatch {
    scope: Option<String>,
    attempt: Option<Attempt>,
}

impl Dispatch {
    pub fn new(store: Option<&Store>, attempt: Option<Attempt>) -> Self {
        let scope = attempt
            .as_ref()
            .map(|attempt| attempt.store.scope().to_owned())
            .or_else(|| store.map(|store| store.scope().to_owned()));
        Self { scope, attempt }
    }

    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    pub fn finish_record(&self, error: Option<&DeskError>) {
        if let Some(attempt) = self.attempt.as_ref() {
            let _ = attempt.finish(error);
        }
    }

    fn matches(&self, current: Option<&Store>) -> bool {
        match self.attempt.as_ref() {
            Some(attempt) => attempt.matches(current),
            None => self.scope.as_deref() == current.map(Store::scope),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileOutcome {
    Rejected,
    NoRejection,
    LockContention,
    Error,
}

enum RawFile {
    Missing,
    Bytes(Vec<u8>),
    Oversized,
}

enum StoredRecord {
    Missing,
    Valid(ValidRecord),
    Malformed { existing_attempt: Option<String> },
}

fn is_valid_hex_id(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn is_valid_attempt_id(value: &str) -> bool {
    is_valid_hex_id(value, ATTEMPT_ID_HEX_LEN)
}

fn encode_hex(bytes: &[u8; ATTEMPT_ID_BYTES]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(ATTEMPT_ID_HEX_LEN);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn fallback_attempt_bytes(counter: &AtomicU64) -> [u8; ATTEMPT_ID_BYTES] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = counter.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let hi_time = (nanos >> 64) as u64;
    let lo_time = nanos as u64;
    let hi = hi_time ^ pid.rotate_left(16) ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let lo = lo_time ^ pid ^ seq.rotate_left(32).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let mut bytes = [0u8; ATTEMPT_ID_BYTES];
    bytes[..8].copy_from_slice(&hi.to_le_bytes());
    bytes[8..].copy_from_slice(&lo.to_le_bytes());
    bytes
}

fn fresh_attempt_id(avoid: Option<&str>) -> String {
    static FALLBACK_COUNTER: AtomicU64 = AtomicU64::new(1);
    let rng = SystemRandom::new();
    for _ in 0..8 {
        let mut bytes = [0u8; ATTEMPT_ID_BYTES];
        if rng.fill(&mut bytes).is_err() {
            bytes = fallback_attempt_bytes(&FALLBACK_COUNTER);
        }
        let id = encode_hex(&bytes);
        if avoid != Some(id.as_str()) {
            return id;
        }
    }
    loop {
        let id = encode_hex(&fallback_attempt_bytes(&FALLBACK_COUNTER));
        if avoid != Some(id.as_str()) {
            return id;
        }
    }
}

fn is_lock_contention(err: &anyhow::Error) -> bool {
    use std::fs::TryLockError;

    let lock_err = err.downcast_ref::<TryLockError>();
    matches!(lock_err, Some(TryLockError::WouldBlock))
}

fn is_owned_regular_file(meta: &fs::Metadata) -> bool {
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    true
}

fn ensure_owned_regular_or_missing(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(meta) => ensure!(is_owned_regular_file(&meta)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

fn private_file(path: &Path, new: bool) -> Result<File> {
    if !new {
        ensure_owned_regular_or_missing(path)?;
    }
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create(true)
        .create_new(new)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        #[cfg(target_os = "macos")]
        options.custom_flags(0x0100);
    }
    let file = options.open(path)?;
    ensure!(is_owned_regular_file(&file.metadata()?));
    Ok(file)
}

fn read_raw_file(path: &Path) -> Result<RawFile> {
    let lmeta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(RawFile::Missing),
        Err(err) => return Err(err.into()),
    };
    ensure!(is_owned_regular_file(&lmeta));
    if lmeta.len() > MAX_RECORD_BYTES {
        return Ok(RawFile::Oversized);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x0100);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(RawFile::Missing),
        Err(err) => return Err(err.into()),
    };
    let fmeta = file.metadata()?;
    ensure!(is_owned_regular_file(&fmeta));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(fmeta.dev() == lmeta.dev() && fmeta.ino() == lmeta.ino());
    }
    if fmeta.len() > MAX_RECORD_BYTES {
        return Ok(RawFile::Oversized);
    }
    let mut bytes = Vec::with_capacity(MAX_RECORD_BYTES as usize);
    file.take(MAX_RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Ok(RawFile::Oversized);
    }
    Ok(RawFile::Bytes(bytes))
}

struct Prepared<'a> {
    store: &'a Store,
    _lock: File,
    avoid_attempt: Option<String>,
    phase: Phase,
    require_persist: bool,
}

impl Prepared<'_> {
    fn commit_with(self, attempt: String) -> Result<Attempt> {
        self.store.write(&attempt, self.phase)?;
        Ok(Attempt {
            store: self.store.clone(),
            attempt,
        })
    }

    fn commit(self) -> Result<Attempt> {
        let attempt = fresh_attempt_id(self.avoid_attempt.as_deref());
        self.commit_with(attempt)
    }
}

pub struct PendingCommit<'a>(Option<Prepared<'a>>);

impl PendingCommit<'_> {
    pub fn commit(self) -> Result<Option<Attempt>, &'static str> {
        let Some(prepared) = self.0 else {
            return Ok(None);
        };
        let require_persist = prepared.require_persist;
        match prepared.commit() {
            Ok(attempt) => Ok(Some(attempt)),
            Err(_) if require_persist => Err(RECORD_ERROR),
            Err(_) => Ok(None),
        }
    }
}

pub fn lock_pause() {
    std::thread::sleep(std::time::Duration::from_millis(2));
}

fn wait_for_lock(file: &File, mut pause: impl FnMut()) -> Result<()> {
    for _ in 0..5 {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => pause(),
            Err(err) => return Err(err.into()),
        }
    }
    file.try_lock()?;
    Ok(())
}

impl Store {
    pub fn resolve(registry: Option<&Path>, scope: Option<&str>) -> Option<Self> {
        let scope = scope.filter(|s| is_valid_hex_id(s, SCOPE_HEX_LEN))?;
        let path = registry
            .and_then(Path::parent)
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(|dir| dir.join("setup-recovery").join(format!("{scope}.json")));
        Some(Self {
            path,
            scope: scope.to_owned(),
        })
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }

    fn lock(&self) -> Result<File> {
        self.lock_with(lock_pause)
    }

    fn lock_with(&self, pause: impl FnMut()) -> Result<File> {
        let Some(path) = self.path.as_deref() else {
            bail!("setup recovery path unavailable");
        };
        let dir = path.parent().expect("recovery directory");
        match dir.symlink_metadata() {
            Ok(meta) => ensure!(meta.is_dir()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let mut builder = fs::DirBuilder::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                builder.recursive(true).create(dir)?;
                ensure!(dir.symlink_metadata()?.is_dir());
            }
            Err(err) => return Err(err.into()),
        }
        let file = private_file(&path.with_extension("lock"), false)?;
        wait_for_lock(&file, pause)?;
        Ok(file)
    }

    fn inspect(&self) -> Result<StoredRecord> {
        let Some(path) = self.path.as_deref() else {
            return Ok(StoredRecord::Missing);
        };
        let bytes = match read_raw_file(path)? {
            RawFile::Missing => return Ok(StoredRecord::Missing),
            RawFile::Oversized => bail!("oversized setup recovery record"),
            RawFile::Bytes(bytes) => bytes,
        };
        if let Ok(record) = serde_json::from_slice::<Record>(&bytes)
            && record.scope == self.scope
            && is_valid_attempt_id(&record.attempt)
        {
            return Ok(StoredRecord::Valid(ValidRecord::Current(record)));
        }
        if let Ok(record) = serde_json::from_slice::<LegacyRecord>(&bytes)
            && record.scope == self.scope
            && record.sequence > 0
            && record.sequence <= MAX_LEGACY_SEQUENCE
        {
            return Ok(StoredRecord::Valid(ValidRecord::Legacy(record)));
        }
        let existing_attempt = match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) => {
                if value
                    .get("scope")
                    .is_some_and(|scope| scope.as_str() != Some(self.scope.as_str()))
                {
                    bail!("foreign setup recovery scope");
                }
                value
                    .get("attempt")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            }
            Err(_) => None,
        };
        Ok(StoredRecord::Malformed { existing_attempt })
    }

    fn has_valid_record(&self) -> bool {
        let Some(path) = self.path.as_deref() else {
            return false;
        };
        let Some(dir) = path.parent() else {
            return false;
        };
        let Ok(meta) = dir.symlink_metadata() else {
            return false;
        };
        if !meta.is_dir() {
            return false;
        }
        matches!(
            self.inspect(),
            Ok(StoredRecord::Valid(record)) if record.requires_persist()
        )
    }

    fn read(&self) -> Result<Option<ValidRecord>> {
        match self.inspect()? {
            StoredRecord::Missing => Ok(None),
            StoredRecord::Valid(record) => Ok(Some(record)),
            StoredRecord::Malformed { .. } => bail!("malformed setup recovery record"),
        }
    }

    fn write(&self, attempt: &str, phase: Phase) -> Result<()> {
        let Some(path) = self.path.as_deref() else {
            bail!("setup recovery path unavailable");
        };
        ensure!(is_valid_attempt_id(attempt));
        ensure_owned_regular_or_missing(path)?;
        let data = serde_json::to_vec(&Record {
            scope: self.scope.clone(),
            attempt: attempt.to_owned(),
            phase,
        })?;
        let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), attempt));
        let mut file = private_file(&tmp, true)?;
        let result = (|| {
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result.map_err(Into::into)
    }

    fn prepare_with(&self, start: bool, pause: impl FnMut()) -> Result<Prepared<'_>> {
        let lock = self.lock_with(pause)?;
        let (avoid_attempt, require_persist) = match self.inspect()? {
            StoredRecord::Missing => (None, false),
            StoredRecord::Valid(record) => (
                record.attempt_id().map(str::to_owned),
                record.requires_persist(),
            ),
            StoredRecord::Malformed { existing_attempt } => (existing_attempt, false),
        };
        Ok(Prepared {
            store: self,
            _lock: lock,
            avoid_attempt,
            phase: if start { Phase::Start } else { Phase::Skip },
            require_persist,
        })
    }

    #[cfg(test)]
    pub fn begin(&self, start: bool) -> Result<Attempt> {
        self.prepare_with(start, lock_pause)?.commit()
    }

    pub fn reconcile(&self, complete: bool) -> Result<bool> {
        let Some(path) = self.path.as_deref() else {
            return Ok(false);
        };
        match path.symlink_metadata() {
            Ok(meta) => ensure!(is_owned_regular_file(&meta)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err.into()),
        }
        let _lock = self.lock()?;
        let Some(record) = self.read()? else {
            return Ok(false);
        };
        if complete && record.phase() != Phase::Cleared {
            let cleared = fresh_attempt_id(record.attempt_id());
            self.write(&cleared, Phase::Cleared)?;
        }
        Ok(!complete && record.phase() == Phase::Rejected)
    }

    pub fn reconcile_outcome(&self, complete: bool) -> ReconcileOutcome {
        match self.reconcile(complete) {
            Ok(true) => ReconcileOutcome::Rejected,
            Ok(false) => ReconcileOutcome::NoRejection,
            Err(err) if is_lock_contention(&err) => ReconcileOutcome::LockContention,
            Err(_) => ReconcileOutcome::Error,
        }
    }
}

pub fn reserve_with<T, E>(
    store: Option<&Store>,
    start: bool,
    busy: E,
    record_error: E,
    pause: impl FnMut(),
    acquire: impl FnOnce(PendingCommit<'_>) -> Result<T, E>,
) -> Result<T, E> {
    let prepared = match store.filter(|store| store.path.is_some()) {
        Some(store) => match store.prepare_with(start, pause) {
            Ok(prepared) => Some(prepared),
            Err(err) if is_lock_contention(&err) => return Err(busy),
            Err(_) if store.has_valid_record() => return Err(record_error),
            Err(_) => None,
        },
        None => None,
    };
    acquire(PendingCommit(prepared))
}

#[cfg(test)]
pub fn reserve(store: Option<&Store>, start: bool) -> Result<Option<Attempt>, &'static str> {
    reserve_with(store, start, BUSY, RECORD_ERROR, lock_pause, |p| p.commit())
}

pub fn settle(
    dispatch: &Dispatch,
    current: Option<&Store>,
    result: Result<SetupCompleteResponse, DeskError>,
) -> Option<Result<SetupCompleteResponse, String>> {
    let confirmed_success = result
        .as_ref()
        .is_ok_and(SetupCompleteResponse::is_completed);
    let recorded = dispatch
        .attempt
        .as_ref()
        .map(|attempt| attempt.finish(result.as_ref().err()));
    let same_scope = dispatch.matches(current);
    if !same_scope && !(confirmed_success && dispatch.scope.is_some() && current.is_none()) {
        return None;
    }
    if !confirmed_success && let Some(recorded) = recorded {
        match recorded {
            Ok(true) => {}
            Ok(false) => return None,
            Err(_) => return Some(Err(RECORD_ERROR.to_owned())),
        }
    }
    Some(result.map_err(|err| {
        if dispatch
            .attempt
            .as_ref()
            .is_some_and(|attempt| attempt.is_refusal(&err))
        {
            REJECTED.to_owned()
        } else {
            err.to_string()
        }
    }))
}

pub fn is_banner_message(message: Option<&str>) -> bool {
    matches!(message, Some(RECOVERED | REJECTED))
}

pub fn refresh_banner(
    current_store: &mut Option<Store>,
    error_message: &mut Option<String>,
    store: Option<Store>,
    complete: bool,
) -> ReconcileOutcome {
    let same_scope = current_store.is_some() && *current_store == store;
    *current_store = store;
    let outcome = match current_store.as_ref() {
        Some(store) => store.reconcile_outcome(complete),
        None => ReconcileOutcome::NoRejection,
    };
    let previous = error_message.take();
    *error_message = match outcome {
        ReconcileOutcome::Rejected => {
            if same_scope && previous.as_deref() == Some(REJECTED) {
                previous
            } else {
                Some(RECOVERED.to_owned())
            }
        }
        ReconcileOutcome::LockContention => {
            if !complete && same_scope && is_banner_message(previous.as_deref()) {
                previous
            } else {
                None
            }
        }
        ReconcileOutcome::NoRejection | ReconcileOutcome::Error => None,
    };
    outcome
}

impl Attempt {
    pub fn matches(&self, current: Option<&Store>) -> bool {
        Some(&self.store) == current
    }

    pub fn is_refusal(&self, error: &DeskError) -> bool {
        matches!(error,
            DeskError::HttpStatus { status: 500, message }
                if serde_json::from_str::<serde_json::Value>(message).is_ok_and(|body|
                    body["error"]["code"] == "setup_save_failed"
                        && body["error"]["setupRecoveryScope"].as_str() == Some(self.store.scope()))
        )
    }

    pub fn finish(&self, error: Option<&DeskError>) -> Result<bool> {
        let _lock = self.store.lock()?;
        let Some(record) = self.store.read()? else {
            return Ok(false);
        };
        if record.attempt_id() != Some(self.attempt.as_str())
            || !matches!(record.phase(), Phase::Start | Phase::Skip)
        {
            return Ok(false);
        }
        let rejected =
            record.phase() == Phase::Start && error.is_some_and(|err| self.is_refusal(err));
        let phase = if rejected {
            Phase::Rejected
        } else {
            Phase::Cleared
        };
        self.store.write(&self.attempt, phase)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CenterMode, apply_setup_completed, begin_setup_refresh, open_setup_view,
        reconcile_setup_entry, setup_view::SetupViewState,
    };
    use desk_protocol::{ProviderRegistry, SetupStatusResponse};
    use serde_json::json;

    impl Store {
        fn path(&self) -> &Path {
            self.path.as_deref().expect("recovery path")
        }
    }

    fn tracked(attempt: Attempt) -> Dispatch {
        Dispatch::new(None, Some(attempt))
    }

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
            let base = std::env::temp_dir();
            let pid = std::process::id();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            Self::create_in(&base, pid, nanos, &NEXT_FIXTURE_ID)
        }

        fn create_in(base: &Path, pid: u32, nanos: u128, next_id: &AtomicU64) -> Self {
            for _ in 0..1024 {
                let seq = next_id.fetch_add(1, Ordering::Relaxed);
                let root = base.join(format!("af-setup-recovery-{pid}-{nanos}-{seq}"));
                match fs::create_dir(&root) {
                    Ok(()) => return Self(root),
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(err) => panic!("failed to create {}: {err}", root.display()),
                }
            }
            panic!("failed to create fixture dir in {}", base.display());
        }

        fn open(&self, id: &str) -> Store {
            Store::resolve(Some(&self.0.join("cloud-hosts.json")), Some(&id.repeat(64))).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn refused(scope: &str) -> DeskError {
        DeskError::HttpStatus {
            status: 500,
            message: json!({"error":{"code":"setup_save_failed","setupRecoveryScope":scope}})
                .to_string(),
        }
    }

    #[test]
    fn setup_recovery_reopens_once_after_confirmed_failure_and_respects_navigation() {
        let fixture = Fixture::new();
        let first = fixture.open("a");
        let rejected = refused(first.scope());
        assert!(first.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let status = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let enter = |state: &mut SetupViewState, store, away| {
            reconcile_setup_entry(state, &status, &ProviderRegistry::default(), store, away)
        };
        let mut state = SetupViewState::default();
        assert!(!enter(&mut state, Some(fixture.open("b")), false));
        assert!(state.error_message.is_none());
        state.reset_for_new_connection();
        assert!(!enter(&mut state, None, false));
        state.reset_for_new_connection();
        assert!(!enter(&mut state, Some(fixture.open("a")), true));
        state.reset_for_new_connection();
        assert!(enter(&mut state, Some(fixture.open("a")), false));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        assert!(!enter(&mut state, Some(fixture.open("a")), false));
        let done = SetupStatusResponse {
            setup_completed: true,
            ..status
        };
        state.reset_for_new_connection();
        assert!(!reconcile_setup_entry(
            &mut state,
            &done,
            &ProviderRegistry::default(),
            Some(fixture.open("a")),
            false
        ));
        assert!(state.error_message.is_none());
        assert!(!first.reconcile(false).unwrap());
    }

    #[test]
    fn setup_recovery_two_windows_ignore_stale_results_and_skip_rejections() {
        let fixture = Fixture::new();
        let a = fixture.open("a");
        let b = fixture.open("a");
        let rejected = refused(a.scope());
        for first_start in [true, false] {
            for last_start in [true, false] {
                for reverse in [true, false] {
                    let first = a.begin(first_start).unwrap();
                    let last = b.begin(last_start).unwrap();
                    if reverse {
                        assert!(last.finish(Some(&rejected)).unwrap());
                        assert!(!first.finish(Some(&rejected)).unwrap());
                    } else {
                        assert!(!first.finish(Some(&rejected)).unwrap());
                        assert!(last.finish(Some(&rejected)).unwrap());
                    }
                    assert_eq!(a.reconcile(false).unwrap(), last_start);
                }
            }
        }
        let late = a.begin(true).unwrap();
        assert!(!b.reconcile(true).unwrap());
        assert!(!late.finish(Some(&rejected)).unwrap());
        assert!(!a.reconcile(false).unwrap());
    }

    #[test]
    fn setup_recovery_does_not_infer_failure_from_ambiguous_errors_or_corruption() {
        let fixture = Fixture::new();
        let a = fixture.open("a");
        for error in [
            None,
            Some(DeskError::Transport("offline".to_owned())),
            Some(DeskError::HttpStatus {
                status: 500,
                message: "unknown".to_owned(),
            }),
            Some(DeskError::HttpStatus {
                status: 409,
                message: "conflict".to_owned(),
            }),
            Some(refused(fixture.open("b").scope())),
        ] {
            let attempt = a.begin(true).unwrap();
            assert!(!attempt.matches(Some(&fixture.open("b"))));
            assert!(attempt.finish(error.as_ref()).unwrap());
            assert!(!a.reconcile(false).unwrap());
        }
        assert!(Store::resolve(Some(a.path()), Some("../no")).is_none());
        fs::write(a.path(), "{").unwrap();
        assert!(a.reconcile(false).is_err());
        assert!(!fixture.0.join("cloud-hosts.json").exists());
    }

    #[test]
    fn setup_recovery_storage_conflict_is_not_a_connection_failure_or_a_stale_result() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let dispatch = tracked(store.begin(true).unwrap());
        let mut owner = Some(store.lock().unwrap());
        let file = private_file(&store.path().with_extension("lock"), false).unwrap();
        let mut retries = 0;
        wait_for_lock(&file, || {
            retries += 1;
            drop(owner.take());
        })
        .unwrap();
        assert_eq!(retries, 1);
        assert!(matches!(reserve(Some(&store), false), Err(BUSY)));
        let response = settle(&dispatch, Some(&store), Err(refused(store.scope())));
        assert_eq!(response, Some(Err(RECORD_ERROR.to_owned())));
        drop(file);
        assert!(!store.reconcile(false).unwrap());
        assert_eq!(
            settle(&dispatch, Some(&store), Err(refused(store.scope()))),
            Some(Err(REJECTED.to_owned()))
        );
        assert!(store.reconcile(false).unwrap());
        let conflict_id = fresh_attempt_id(None);
        let conflict =
            store
                .path()
                .with_extension(format!("{}.{}.tmp", std::process::id(), conflict_id));
        fs::write(&conflict, "kept").unwrap();
        let prepared = store.prepare_with(false, lock_pause).unwrap();
        assert!(prepared.commit_with(conflict_id).is_err());
        assert_eq!(fs::read_to_string(&conflict).unwrap(), "kept");
        assert!(store.reconcile(false).unwrap());
        assert!(reserve(None, false).unwrap().is_none());
    }

    #[test]
    fn setup_recovery_scope_loss_does_not_erase_a_confirmed_rejection_or_apply_it_elsewhere() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let other = fixture.open("b");
        for current in [None, Some(&other)] {
            let dispatch = tracked(store.begin(true).unwrap());
            assert!(settle(&dispatch, current, Err(refused(store.scope()))).is_none());
            assert!(store.reconcile(false).unwrap());
            assert!(!other.reconcile(false).unwrap());
        }
        let stale = tracked(store.begin(true).unwrap());
        let fresh = store.begin(false).unwrap();
        assert!(settle(&stale, Some(&store), Err(refused(store.scope()))).is_none());
        assert!(fresh.finish(None).unwrap());
        assert!(!store.reconcile(false).unwrap());
    }

    #[test]
    fn setup_recovery_confirmed_success_survives_a_new_sequence_completion_or_missing_scope() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let done = SetupCompleteResponse {
            setup_completed: Some(true),
            ..Default::default()
        };
        for start in [true, false] {
            let first = tracked(store.begin(start).unwrap());
            let last = store.begin(true).unwrap();
            assert_eq!(
                settle(&first, Some(&store), Ok(done.clone())),
                Some(Ok(done.clone()))
            );
            assert!(last.finish(Some(&refused(store.scope()))).unwrap());
            assert!(store.reconcile(false).unwrap());
            let attempt = tracked(store.begin(start).unwrap());
            assert!(!store.reconcile(true).unwrap());
            assert_eq!(
                settle(&attempt, Some(&store), Ok(done.clone())),
                Some(Ok(done.clone()))
            );
            let next = tracked(store.begin(start).unwrap());
            assert_eq!(
                settle(&next, None, Ok(done.clone())),
                Some(Ok(done.clone()))
            );
        }
    }

    #[test]
    fn setup_recovery_refresh_does_not_turn_a_current_refusal_into_an_old_one() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let status = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let mut state = SetupViewState::default();
        let refresh = |state: &mut SetupViewState| {
            reconcile_setup_entry(
                state,
                &status,
                &ProviderRegistry::default(),
                Some(store.clone()),
                false,
            )
        };
        assert!(!refresh(&mut state));
        let dispatch = tracked(store.begin(true).unwrap());
        state.error_message = settle(&dispatch, Some(&store), Err(refused(store.scope())))
            .unwrap()
            .err();
        assert!(!refresh(&mut state));
        assert_eq!(state.error_message.as_deref(), Some(REJECTED));
        state.error_message = None;
        assert!(!refresh(&mut state));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        state.reset_for_new_connection();
        assert!(refresh(&mut state));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
    }

    #[test]
    fn setup_recovery_lock_contention_retries_next_refresh_and_preserves_same_scope() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let rejected = refused(store.scope());
        let status = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let enter = |state: &mut SetupViewState, resp: &SetupStatusResponse, target, away| {
            reconcile_setup_entry(state, resp, &ProviderRegistry::default(), target, away)
        };

        let before = store.reconcile_outcome(false);
        assert_eq!(before, ReconcileOutcome::NoRejection);
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let after = store.reconcile_outcome(false);
        assert_eq!(after, ReconcileOutcome::Rejected);

        let mut state = SetupViewState::default();
        let lock = store.lock().unwrap();
        let locked = store.reconcile_outcome(false);
        assert_eq!(locked, ReconcileOutcome::LockContention);
        assert!(!enter(&mut state, &status, Some(store.clone()), false));
        assert!(state.error_message.is_none());
        assert!(state.auto_entry_evaluated);

        drop(lock);
        assert!(!enter(&mut state, &status, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        assert!(state.auto_entry_evaluated);

        let lock = store.lock().unwrap();
        begin_setup_refresh(&mut state);
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        assert!(!enter(&mut state, &status, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        drop(lock);

        assert!(store.begin(false).unwrap().finish(None).unwrap());
        assert!(!enter(&mut state, &status, Some(store.clone()), false));
        assert!(state.error_message.is_none());

        let dispatch = tracked(store.begin(true).unwrap());
        let err = settle(&dispatch, Some(&store), Err(rejected)).unwrap();
        state.error_message = err.err();
        assert_eq!(state.error_message.as_deref(), Some(REJECTED));

        let lock = store.lock().unwrap();
        begin_setup_refresh(&mut state);
        assert_eq!(state.error_message.as_deref(), Some(REJECTED));
        assert!(!enter(&mut state, &status, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(REJECTED));
        drop(lock);

        assert!(!enter(&mut state, &status, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(REJECTED));

        let done = SetupStatusResponse {
            setup_completed: true,
            ..status
        };
        let lock = store.lock().unwrap();
        assert!(!enter(&mut state, &done, Some(store.clone()), false));
        assert!(state.error_message.is_none());
        drop(lock);
        assert!(!enter(&mut state, &done, Some(store.clone()), false));
        assert!(state.error_message.is_none());
        let cleared = store.reconcile_outcome(false);
        assert_eq!(cleared, ReconcileOutcome::NoRejection);
    }

    #[test]
    fn setup_recovery_lock_contention_never_shows_cross_scope_stale_or_post_reset_error() {
        let fixture = Fixture::new();
        let first = fixture.open("a");
        let second = fixture.open("b");
        let rejected = refused(first.scope());
        assert!(first.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        assert!(second.begin(false).unwrap().finish(None).unwrap());
        let status = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let enter = |state: &mut SetupViewState, target, away| {
            reconcile_setup_entry(state, &status, &ProviderRegistry::default(), target, away)
        };

        for banner in [REJECTED, RECOVERED] {
            let mut state = SetupViewState {
                recovery: Some(first.clone()),
                error_message: Some(banner.to_owned()),
                auto_entry_evaluated: true,
                ..Default::default()
            };
            let lock = second.lock().unwrap();
            assert!(!enter(&mut state, Some(second.clone()), false));
            assert!(state.error_message.is_none());
            drop(lock);
        }

        for stale in ["network timeout", BUSY, RECORD_ERROR] {
            let mut state = SetupViewState {
                recovery: Some(first.clone()),
                error_message: Some(stale.to_owned()),
                auto_entry_evaluated: true,
                ..Default::default()
            };
            let lock = first.lock().unwrap();
            assert!(!enter(&mut state, Some(first.clone()), false));
            assert!(state.error_message.is_none());
            drop(lock);
        }

        let mut completed_state = SetupViewState {
            recovery: Some(first.clone()),
            error_message: Some(REJECTED.to_owned()),
            auto_entry_evaluated: true,
            ..Default::default()
        };
        let mut center_mode = CenterMode::Setup;
        let mut last_mode = CenterMode::WorkspaceEmpty;
        let mut pending_focus = false;
        let ok_done = SetupCompleteResponse {
            setup_completed: Some(true),
            ..Default::default()
        };
        let switched = apply_setup_completed(
            &mut completed_state,
            &mut center_mode,
            &mut last_mode,
            &mut pending_focus,
            Ok(ok_done),
        );
        assert!(switched);
        let lock = first.lock().unwrap();
        assert!(!enter(&mut completed_state, Some(first.clone()), false));
        assert!(completed_state.error_message.is_none());
        drop(lock);

        let mut reset_state = SetupViewState {
            recovery: Some(first.clone()),
            error_message: Some(RECOVERED.to_owned()),
            auto_entry_evaluated: true,
            ..Default::default()
        };
        reset_state.reset_for_new_connection();
        let lock = first.lock().unwrap();
        assert!(!enter(&mut reset_state, Some(first.clone()), false));
        assert!(reset_state.error_message.is_none());
        assert!(reset_state.auto_entry_evaluated);
        drop(lock);
        assert!(first.begin(false).unwrap().finish(None).unwrap());
        assert!(!enter(&mut reset_state, Some(first.clone()), false));
        assert!(reset_state.error_message.is_none());
        assert!(reset_state.auto_entry_evaluated);
    }

    #[test]
    fn setup_recovery_shows_guidance_without_forced_navigation_after_away_or_delayed_scope() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let other = fixture.open("b");
        let rejected = refused(store.scope());
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let status = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let enter = |state: &mut SetupViewState, target, away| {
            reconcile_setup_entry(state, &status, &ProviderRegistry::default(), target, away)
        };

        let mut away_state = SetupViewState::default();
        assert!(!enter(&mut away_state, Some(store.clone()), true));
        assert!(away_state.auto_entry_evaluated);
        assert_eq!(away_state.error_message.as_deref(), Some(RECOVERED));
        assert!(!enter(&mut away_state, Some(store.clone()), false));
        assert_eq!(away_state.error_message.as_deref(), Some(RECOVERED));
        away_state.error_message = None;
        assert!(!enter(&mut away_state, Some(store.clone()), true));
        assert_eq!(away_state.error_message.as_deref(), Some(RECOVERED));

        let mut delayed_state = SetupViewState::default();
        assert!(!enter(&mut delayed_state, None, false));
        assert!(delayed_state.auto_entry_evaluated);
        assert!(delayed_state.error_message.is_none());
        assert!(!enter(&mut delayed_state, Some(store.clone()), false));
        assert_eq!(delayed_state.error_message.as_deref(), Some(RECOVERED));
        delayed_state.error_message = None;
        assert!(!enter(&mut delayed_state, Some(store.clone()), true));
        assert_eq!(delayed_state.error_message.as_deref(), Some(RECOVERED));

        let mut other_state = SetupViewState {
            recovery: Some(other),
            error_message: Some(REJECTED.to_owned()),
            auto_entry_evaluated: true,
            ..Default::default()
        };
        assert!(!enter(&mut other_state, Some(store), false));
        assert_eq!(other_state.error_message.as_deref(), Some(RECOVERED));
    }

    #[test]
    fn setup_recovery_fixture_creates_unique_dirs_and_skips_existing() {
        let parent = Fixture::new();
        let next_id = AtomicU64::new(0);
        let pid = std::process::id();
        let nanos = 42;
        let name = format!("af-setup-recovery-{pid}-{nanos}-0");
        let existing = parent.0.join(name);
        fs::create_dir(&existing).unwrap();
        let first = Fixture::create_in(&parent.0, pid, nanos, &next_id);
        let second = Fixture::create_in(&parent.0, pid, nanos, &next_id);
        assert_ne!(first.0, existing);
        assert_ne!(first.0, second.0);
        assert!(existing.is_dir());
        assert!(first.0.is_dir());
        assert!(second.0.is_dir());
    }

    #[test]
    fn setup_recovery_sequence_lock_and_navigated_away_then_back_home_and_refresh() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let rejected = refused(store.scope());
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let ready = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let unready = SetupStatusResponse::default();
        let enter = |state: &mut SetupViewState, resp: &SetupStatusResponse, target, away| {
            reconcile_setup_entry(state, resp, &ProviderRegistry::default(), target, away)
        };

        let mut state = SetupViewState::default();
        let lock = store.lock().unwrap();
        assert!(!enter(&mut state, &ready, Some(store.clone()), true));
        assert!(state.auto_entry_evaluated);
        assert!(state.error_message.is_none());
        drop(lock);

        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));

        let mut first_run = SetupViewState::default();
        let lock = store.lock().unwrap();
        assert!(!enter(&mut first_run, &unready, Some(store.clone()), true));
        assert!(first_run.auto_entry_evaluated);
        assert!(first_run.error_message.is_none());
        drop(lock);

        assert!(!enter(&mut first_run, &unready, Some(store), false));
        assert_eq!(first_run.error_message.as_deref(), Some(RECOVERED));
    }

    #[test]
    fn setup_recovery_sequence_lock_at_home_then_refresh_and_first_run_auto_entry() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let rejected = refused(store.scope());
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let ready = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let unready = SetupStatusResponse::default();
        let enter = |state: &mut SetupViewState, resp: &SetupStatusResponse, target, away| {
            reconcile_setup_entry(state, resp, &ProviderRegistry::default(), target, away)
        };

        let mut ready_state = SetupViewState::default();
        let lock = store.lock().unwrap();
        assert!(!enter(&mut ready_state, &ready, Some(store.clone()), false));
        assert!(ready_state.auto_entry_evaluated);
        assert!(ready_state.error_message.is_none());
        drop(lock);

        assert!(!enter(&mut ready_state, &ready, Some(store.clone()), false));
        assert_eq!(ready_state.error_message.as_deref(), Some(RECOVERED));

        let mut first_run = SetupViewState::default();
        let lock = store.lock().unwrap();
        assert!(enter(&mut first_run, &unready, Some(store.clone()), false));
        assert!(first_run.auto_entry_evaluated);
        assert!(first_run.error_message.is_none());
        drop(lock);

        begin_setup_refresh(&mut first_run);
        assert!(!enter(&mut first_run, &unready, Some(store), true));
        assert_eq!(first_run.error_message.as_deref(), Some(RECOVERED));
    }

    #[test]
    fn setup_recovery_sequence_scope_late_never_forces_navigation_and_preserves_first_run() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let rejected = refused(store.scope());
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let ready = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let unready = SetupStatusResponse::default();
        let enter = |state: &mut SetupViewState, resp: &SetupStatusResponse, target, away| {
            reconcile_setup_entry(state, resp, &ProviderRegistry::default(), target, away)
        };

        let mut state = SetupViewState::default();
        assert!(!enter(&mut state, &ready, None, false));
        assert!(state.auto_entry_evaluated);
        assert!(state.error_message.is_none());
        assert!(state.recovery.is_none());

        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert_eq!(state.recovery.as_ref(), Some(&store));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));

        let mut first_run = SetupViewState::default();
        assert!(enter(&mut first_run, &unready, None, false));
        assert!(first_run.auto_entry_evaluated);
        assert!(first_run.error_message.is_none());

        assert!(!enter(&mut first_run, &unready, Some(store.clone()), true));
        assert_eq!(first_run.recovery.as_ref(), Some(&store));
        assert_eq!(first_run.error_message.as_deref(), Some(RECOVERED));
    }

    #[test]
    fn setup_recovery_sequence_manual_opening_shows_guidance_and_respects_skip_and_completed() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let other = fixture.open("b");
        let rejected = refused(store.scope());
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let ready = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let done = SetupStatusResponse {
            setup_completed: true,
            ..ready.clone()
        };
        let enter = |state: &mut SetupViewState, resp: &SetupStatusResponse, target, away| {
            reconcile_setup_entry(state, resp, &ProviderRegistry::default(), target, away)
        };

        let mut state = SetupViewState::default();
        let mut center_mode = CenterMode::Home;
        let lock = store.lock().unwrap();
        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert!(state.auto_entry_evaluated);
        assert!(state.error_message.is_none());
        assert_eq!(center_mode, CenterMode::Home);
        drop(lock);

        open_setup_view(&mut state, &mut center_mode);
        assert_eq!(center_mode, CenterMode::Setup);
        assert!(state.loading);
        assert!(!enter(&mut state, &ready, Some(store.clone()), true));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));

        let lock = store.lock().unwrap();
        open_setup_view(&mut state, &mut center_mode);
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        assert!(!enter(&mut state, &ready, Some(store.clone()), true));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        drop(lock);

        open_setup_view(&mut state, &mut center_mode);
        assert!(!enter(&mut state, &ready, Some(other), true));
        assert!(state.error_message.is_none());

        assert!(store.begin(false).unwrap().finish(None).unwrap());
        open_setup_view(&mut state, &mut center_mode);
        assert!(!enter(&mut state, &ready, Some(store.clone()), true));
        assert!(state.error_message.is_none());

        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        open_setup_view(&mut state, &mut center_mode);
        assert!(!enter(&mut state, &done, Some(store.clone()), true));
        assert!(state.error_message.is_none());
        let cleared = store.reconcile_outcome(false);
        assert_eq!(cleared, ReconcileOutcome::NoRejection);
    }

    #[test]
    fn setup_recovery_sequence_reset_isolates_startup_eligibility_and_banner() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let rejected = refused(store.scope());
        assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
        let ready = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let done = SetupStatusResponse {
            setup_completed: true,
            ..ready.clone()
        };
        let enter = |state: &mut SetupViewState, resp: &SetupStatusResponse, target, away| {
            reconcile_setup_entry(state, resp, &ProviderRegistry::default(), target, away)
        };

        let mut state = SetupViewState::default();
        let lock = store.lock().unwrap();
        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert!(state.auto_entry_evaluated);
        assert!(state.error_message.is_none());
        drop(lock);
        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));

        state.reset_for_new_connection();
        assert!(!state.auto_entry_evaluated);
        assert!(state.recovery.is_none());
        assert!(state.error_message.is_none());
        let lock = store.lock().unwrap();
        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert!(state.auto_entry_evaluated);
        assert!(state.error_message.is_none());
        drop(lock);
        assert!(!enter(&mut state, &ready, Some(store.clone()), false));
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));

        state.reset_for_new_connection();
        assert!(enter(&mut state, &ready, Some(store.clone()), false));
        assert!(state.auto_entry_evaluated);
        assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
        assert!(!enter(&mut state, &ready, Some(store.clone()), false));

        assert!(!enter(&mut state, &done, Some(store.clone()), true));
        assert!(state.error_message.is_none());
        state.reset_for_new_connection();
        assert!(!enter(&mut state, &ready, Some(store), false));
        assert!(state.error_message.is_none());
    }

    fn padded_json(prefix: &str, suffix: &str, total: usize) -> String {
        let pad_len = total - prefix.len() - suffix.len();
        let out = format!("{prefix}{}{suffix}", "x".repeat(pad_len));
        assert_eq!(out.len(), total);
        out
    }

    #[test]
    fn setup_recovery_heals_damaged_and_unknown_records_with_fresh_attempt_ids() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let done = SetupCompleteResponse {
            setup_completed: Some(true),
            ..Default::default()
        };
        let future_fields = json!({
            "scope": store.scope(),
            "sequence": 7,
            "phase": "Future",
            "version": 2
        })
        .to_string();
        let padded_self_512 = padded_json(
            &format!(
                r#"{{"scope":"{}","sequence":7,"phase":"Future","pad":""#,
                store.scope()
            ),
            r#""}"#,
            MAX_RECORD_BYTES as usize,
        );
        let unknown_schema = json!({"version": 2, "state": "pending"}).to_string();

        for payload in [
            "{",
            r#"{"scope":"aaa"#,
            future_fields.as_str(),
            padded_self_512.as_str(),
            unknown_schema.as_str(),
        ] {
            let stale = tracked(store.begin(true).unwrap());
            let stale_attempt = stale.attempt.as_ref().unwrap();
            fs::write(store.path(), payload).unwrap();
            assert!(store.reconcile(false).is_err());
            assert_eq!(store.reconcile_outcome(false), ReconcileOutcome::Error);

            let fresh = tracked(reserve(Some(&store), true).unwrap().unwrap());
            let fresh_attempt = fresh.attempt.as_ref().unwrap();
            assert_ne!(fresh_attempt.attempt, stale_attempt.attempt);
            assert!(is_valid_attempt_id(&fresh_attempt.attempt));
            assert!(settle(&stale, Some(&store), Err(refused(store.scope()))).is_none());
            assert!(!stale_attempt.finish(Some(&refused(store.scope()))).unwrap());
            assert_eq!(
                settle(&fresh, Some(&store), Err(refused(store.scope()))),
                Some(Err(REJECTED.to_owned()))
            );
            assert!(store.reconcile(false).unwrap());

            fs::write(store.path(), payload).unwrap();
            let skip = tracked(reserve(Some(&store), false).unwrap().unwrap());
            let skip_attempt = skip.attempt.as_ref().unwrap();
            assert_ne!(skip_attempt.attempt, fresh_attempt.attempt);
            assert_eq!(
                settle(&skip, Some(&store), Err(refused(store.scope()))),
                Some(Err(REJECTED.to_owned()))
            );
            assert!(!store.reconcile(false).unwrap());

            fs::write(store.path(), payload).unwrap();
            let completed = tracked(reserve(Some(&store), true).unwrap().unwrap());
            let completed_attempt = completed.attempt.as_ref().unwrap();
            assert_ne!(completed_attempt.attempt, skip_attempt.attempt);
            assert_eq!(
                settle(&completed, Some(&store), Ok(done.clone())),
                Some(Ok(done.clone()))
            );
            assert!(!store.reconcile(false).unwrap());
        }

        let stale = store.begin(true).unwrap();
        let future_with_same_attempt = json!({
            "scope": store.scope(),
            "attempt": stale.attempt,
            "phase": "Future",
            "version": 2
        })
        .to_string();
        fs::write(store.path(), future_with_same_attempt).unwrap();
        let healed = reserve(Some(&store), true).unwrap().unwrap();
        assert_ne!(healed.attempt, stale.attempt);
        assert!(!stale.finish(None).unwrap());
        assert!(healed.finish(Some(&refused(store.scope()))).unwrap());
        assert!(store.reconcile(false).unwrap());
    }

    #[test]
    fn setup_recovery_refuses_links_foreign_data_and_unwritable_storage_without_banners() {
        let done = SetupCompleteResponse {
            setup_completed: Some(true),
            ..Default::default()
        };

        let foreign_scope_fixture = Fixture::new();
        let store = foreign_scope_fixture.open("a");
        let other = foreign_scope_fixture.open("b");
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        let foreign_json = json!({
            "scope": other.scope(),
            "sequence": 1,
            "phase": "Start"
        })
        .to_string();
        fs::write(store.path(), &foreign_json).unwrap();
        assert!(store.begin(true).is_err());
        assert!(reserve(Some(&store), true).unwrap().is_none());
        assert!(reserve(Some(&store), false).unwrap().is_none());
        assert_eq!(fs::read_to_string(store.path()).unwrap(), foreign_json);

        let dir_target_fixture = Fixture::new();
        let dir_store = dir_target_fixture.open("a");
        fs::create_dir_all(dir_store.path()).unwrap();
        let nested = dir_store.path().join("foreign.txt");
        fs::write(&nested, "keep").unwrap();
        assert!(dir_store.reconcile(false).is_err());
        assert!(reserve(Some(&dir_store), true).unwrap().is_none());
        assert_eq!(fs::read_to_string(&nested).unwrap(), "keep");

        let blocked_dir_fixture = Fixture::new();
        let blocked_store = blocked_dir_fixture.open("a");
        let recovery_dir = blocked_store.path().parent().unwrap();
        fs::write(recovery_dir, "foreign-dir-file").unwrap();
        assert!(reserve(Some(&blocked_store), true).unwrap().is_none());
        assert!(reserve(Some(&blocked_store), false).unwrap().is_none());
        assert_eq!(
            fs::read_to_string(recovery_dir).unwrap(),
            "foreign-dir-file"
        );

        let blocked_dispatch = Dispatch::new(Some(&blocked_store), None);
        assert_eq!(blocked_dispatch.scope(), Some(blocked_store.scope()));
        assert!(blocked_dispatch.attempt.is_none());
        let blocked_err = refused(blocked_store.scope());
        let settled_err =
            settle(&blocked_dispatch, Some(&blocked_store), Err(blocked_err)).unwrap();
        let err = settled_err.unwrap_err();
        assert!(!is_banner_message(Some(&err)));
        assert_eq!(
            settle(&blocked_dispatch, Some(&blocked_store), Ok(done.clone())),
            Some(Ok(done))
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};

            struct RestorePerms {
                path: PathBuf,
                mode: u32,
            }

            impl Drop for RestorePerms {
                fn drop(&mut self) {
                    let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
                }
            }

            let link_fixture = Fixture::new();
            let link_store = link_fixture.open("a");
            fs::create_dir_all(link_store.path().parent().unwrap()).unwrap();
            let outside = link_fixture.0.join("outside.txt");
            fs::write(&outside, "foreign-target").unwrap();
            symlink(&outside, link_store.path()).unwrap();
            assert!(link_store.reconcile(false).is_err());
            assert!(reserve(Some(&link_store), true).unwrap().is_none());
            let link_meta = link_store.path().symlink_metadata().unwrap();
            assert!(link_meta.file_type().is_symlink());
            assert_eq!(fs::read_to_string(&outside).unwrap(), "foreign-target");

            let lock_link_fixture = Fixture::new();
            let lock_link_store = lock_link_fixture.open("a");
            fs::create_dir_all(lock_link_store.path().parent().unwrap()).unwrap();
            let lock_target = lock_link_fixture.0.join("lock-outside.txt");
            fs::write(&lock_target, "foreign-lock").unwrap();
            symlink(&lock_target, lock_link_store.path().with_extension("lock")).unwrap();
            assert!(reserve(Some(&lock_link_store), false).unwrap().is_none());
            assert_eq!(fs::read_to_string(&lock_target).unwrap(), "foreign-lock");

            let dir_link_fixture = Fixture::new();
            let dir_link_store = dir_link_fixture.open("a");
            let outside_dir = dir_link_fixture.0.join("outside-dir");
            fs::create_dir(&outside_dir).unwrap();
            symlink(&outside_dir, dir_link_store.path().parent().unwrap()).unwrap();
            assert!(reserve(Some(&dir_link_store), true).unwrap().is_none());
            assert!(fs::read_dir(&outside_dir).unwrap().next().is_none());

            let hardlink_fixture = Fixture::new();
            let hardlink_store = hardlink_fixture.open("a");
            fs::create_dir_all(hardlink_store.path().parent().unwrap()).unwrap();
            let hard_outside = hardlink_fixture.0.join("hard-outside.txt");
            fs::write(&hard_outside, "foreign-hardlink").unwrap();
            fs::hard_link(&hard_outside, hardlink_store.path()).unwrap();
            assert!(hardlink_store.reconcile(false).is_err());
            assert!(reserve(Some(&hardlink_store), true).unwrap().is_none());
            assert_eq!(
                fs::read_to_string(&hard_outside).unwrap(),
                "foreign-hardlink"
            );

            let ro_fixture = Fixture::new();
            let ro_store = ro_fixture.open("a");
            let ro_dir = ro_store.path().parent().unwrap().to_path_buf();
            fs::create_dir_all(&ro_dir).unwrap();
            fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o500)).unwrap();
            let _restore = RestorePerms {
                path: ro_dir.clone(),
                mode: 0o700,
            };
            let probe_path = ro_dir.join("write-probe");
            if let Ok(probe_file) = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe_path)
            {
                drop(probe_file);
                let _ = fs::remove_file(&probe_path);
            } else {
                assert!(reserve(Some(&ro_store), true).unwrap().is_none());
                assert!(reserve(Some(&ro_store), false).unwrap().is_none());
            }
        }
    }

    use std::sync::Arc;
    use std::time::Duration;

    use desk_protocol::{DeskClient, DeskConfig};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};

    use crate::backend::{BackendController, BackendMsg};

    struct SendHarness {
        backend: BackendController,
        listener: TcpListener,
        rx: async_channel::Receiver<BackendMsg>,
        connection: u64,
    }

    impl SendHarness {
        async fn new(runtime: Arc<tokio::runtime::Runtime>) -> Self {
            let (tx, rx) = async_channel::unbounded();
            let backend = BackendController::new(runtime, tx);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let client =
                DeskClient::new(DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).unwrap())
                    .unwrap();
            *backend.client_slot.lock().unwrap() = Some(client);
            let connection = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
            Self {
                backend,
                listener,
                rx,
                connection,
            }
        }
    }

    async fn accept_post(listener: &TcpListener) -> (TcpStream, serde_json::Value) {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line.trim_end(), "POST /api/setup/complete HTTP/1.1");
        let mut len = 0usize;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                len = value.trim().parse().unwrap();
            }
        }
        let mut bytes = vec![0; len];
        reader.read_exact(&mut bytes).await.unwrap();
        let body = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (socket, body)
    }

    async fn write_json_reply(socket: &mut TcpStream, status: &str, body: &str) {
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    }

    async fn send_setup(
        h: &SendHarness,
        store: &Store,
        start: bool,
        status: &str,
        body: &str,
    ) -> (Dispatch, Result<SetupCompleteResponse, DeskError>) {
        h.backend
            .complete_setup(h.connection, Some(store), start)
            .unwrap();
        let (mut socket, req_body) = accept_post(&h.listener).await;
        assert_eq!(req_body, json!({"setupRecoveryScope": store.scope()}));
        write_json_reply(&mut socket, status, body).await;
        let msg = h.rx.recv().await.unwrap();
        assert!(!h.backend.superseded_quota_request(&msg));
        let BackendMsg::SetupCompleted(conn, _, dispatch, res) = msg else {
            panic!("expected SetupCompleted");
        };
        assert_eq!(conn, h.connection);
        (dispatch, res)
    }

    async fn assert_no_request(h: &SendHarness) {
        let wait = Duration::from_millis(40);
        let extra = tokio::time::timeout(wait, h.listener.accept()).await;
        assert!(extra.is_err());
    }

    fn run_send_harness<F, Fut>(f: F)
    where
        F: FnOnce(SendHarness) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let harness_runtime = Arc::clone(&runtime);
        runtime.block_on(async move {
            tokio::time::timeout(Duration::from_secs(5), async move {
                let h = SendHarness::new(harness_runtime).await;
                f(h).await;
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn setup_recovery_send_seam_handles_damaged_unknown_unwritable_409_busy_and_normal() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let harness_runtime = Arc::clone(&runtime);

        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let h = SendHarness::new(harness_runtime).await;
                let connection = h.connection;

                let ok = json!({"setupCompleted": true}).to_string();
                let conflict = json!({
                    "error": {
                        "code": "setup_scope_changed",
                        "message": "Setup scope changed. Refresh setup before retrying."
                    }
                })
                .to_string();

                let normal_fixture = Fixture::new();
                let normal = normal_fixture.open("a");
                let refusal = json!({
                    "error": {
                        "code": "setup_save_failed",
                        "message": "Setup settings could not be saved.",
                        "setupRecoveryScope": normal.scope()
                    }
                })
                .to_string();

                let (dispatch, res) =
                    send_setup(&h, &normal, true, "500 Internal Server Error", &refusal).await;
                assert!(dispatch.attempt.is_some());
                assert_eq!(
                    settle(&dispatch, Some(&normal), res),
                    Some(Err(REJECTED.to_owned()))
                );
                assert!(normal.reconcile(false).unwrap());

                let (dispatch, res) = send_setup(&h, &normal, true, "200 OK", &ok).await;
                let settled = settle(&dispatch, Some(&normal), res).unwrap();
                let mut ui_state = SetupViewState {
                    recovery: Some(normal.clone()),
                    completing: true,
                    ..Default::default()
                };
                let mut center_mode = CenterMode::Setup;
                let mut last_mode = CenterMode::WorkspaceEmpty;
                let mut pending_focus = false;
                assert!(apply_setup_completed(
                    &mut ui_state,
                    &mut center_mode,
                    &mut last_mode,
                    &mut pending_focus,
                    settled,
                ));
                assert_eq!(center_mode, CenterMode::WorkspaceEmpty);
                assert!(!normal.reconcile(false).unwrap());

                let lock = normal.lock().unwrap();
                assert_eq!(
                    h.backend.complete_setup(connection, Some(&normal), true),
                    Err(BUSY)
                );
                assert_eq!(
                    h.backend.complete_setup(connection, Some(&normal), false),
                    Err(BUSY)
                );
                assert_no_request(&h).await;
                assert!(h.rx.try_recv().is_err());
                drop(lock);

                let damaged_fixture = Fixture::new();
                let damaged = damaged_fixture.open("a");
                let stale = tracked(damaged.begin(true).unwrap());
                fs::write(damaged.path(), "{").unwrap();
                let (dispatch, res) =
                    send_setup(&h, &damaged, true, "500 Internal Server Error", &refusal).await;
                let healed = dispatch.attempt.as_ref().expect("healed attempt");
                assert_ne!(healed.attempt, stale.attempt.as_ref().unwrap().attempt);
                let stale_err = refused(damaged.scope());
                assert!(settle(&stale, Some(&damaged), Err(stale_err)).is_none());
                assert_eq!(
                    settle(&dispatch, Some(&damaged), res),
                    Some(Err(REJECTED.to_owned()))
                );
                assert!(damaged.reconcile(false).unwrap());

                fs::write(damaged.path(), "{").unwrap();
                let (dispatch, res) =
                    send_setup(&h, &damaged, false, "500 Internal Server Error", &refusal).await;
                assert_eq!(
                    settle(&dispatch, Some(&damaged), res),
                    Some(Err(REJECTED.to_owned()))
                );
                assert!(!damaged.reconcile(false).unwrap());

                let future_fixture = Fixture::new();
                let future = future_fixture.open("a");
                let foreign = future_fixture.open("b");
                fs::create_dir_all(future.path().parent().unwrap()).unwrap();
                let oversized_raw = "x".repeat(600);
                fs::write(future.path(), &oversized_raw).unwrap();
                let (dispatch, res) = send_setup(&h, &future, true, "200 OK", &ok).await;
                assert_eq!(dispatch.scope(), Some(future.scope()));
                assert!(dispatch.attempt.is_none());
                let settled = settle(&dispatch, Some(&future), res).unwrap();
                assert!(settled.is_ok());
                assert_eq!(fs::read_to_string(future.path()).unwrap(), oversized_raw);
                assert!(future.reconcile(false).is_err());

                let foreign_oversized = padded_json(
                    r#"{"pad":""#,
                    &format!(
                        r#"","scope":"{}","sequence":1,"phase":"Start"}}"#,
                        foreign.scope()
                    ),
                    (MAX_RECORD_BYTES + 1) as usize,
                );
                fs::write(future.path(), &foreign_oversized).unwrap();
                let (dispatch, res) = send_setup(&h, &future, true, "200 OK", &ok).await;
                assert_eq!(dispatch.scope(), Some(future.scope()));
                assert!(dispatch.attempt.is_none());
                let settled = settle(&dispatch, Some(&future), res).unwrap();
                assert!(settled.is_ok());
                assert_eq!(
                    fs::read_to_string(future.path()).unwrap(),
                    foreign_oversized
                );
                assert!(future.reconcile(false).is_err());

                let hostile_record = json!({
                    "scope": future.scope(),
                    "sequence": u64::MAX - 1,
                    "phase": "Future"
                })
                .to_string();
                fs::write(future.path(), &hostile_record).unwrap();
                let (dispatch, res) =
                    send_setup(&h, &future, true, "500 Internal Server Error", &refusal).await;
                assert!(dispatch.attempt.is_some());
                assert_eq!(
                    settle(&dispatch, Some(&future), res),
                    Some(Err(REJECTED.to_owned()))
                );
                assert!(future.reconcile(false).unwrap());

                let (dispatch, res) =
                    send_setup(&h, &normal, true, "500 Internal Server Error", &refusal).await;
                assert!(dispatch.attempt.is_some());
                assert_eq!(
                    settle(&dispatch, Some(&normal), res),
                    Some(Err(REJECTED.to_owned()))
                );
                assert!(normal.reconcile(false).unwrap());

                fs::write(
                    future.path(),
                    json!({
                        "scope": future.scope(),
                        "sequence": 9,
                        "phase": "Future",
                        "version": 2
                    })
                    .to_string(),
                )
                .unwrap();
                let (dispatch, res) = send_setup(&h, &future, false, "200 OK", &ok).await;
                assert!(dispatch.attempt.is_some());
                let settled = settle(&dispatch, Some(&future), res).unwrap();
                assert!(settled.is_ok());
                assert!(!future.reconcile(false).unwrap());

                let retry_fixture = Fixture::new();
                let retry_store = retry_fixture.open("a");
                fs::create_dir_all(retry_store.path().parent().unwrap()).unwrap();
                fs::write(
                    retry_store.path(),
                    json!({
                        "scope": retry_store.scope(),
                        "sequence": MAX_LEGACY_SEQUENCE - 1,
                        "phase": "Cleared"
                    })
                    .to_string(),
                )
                .unwrap();
                h.backend
                    .complete_setup(h.connection, Some(&retry_store), true)
                    .unwrap();
                let (mut socket1, body1) = accept_post(&h.listener).await;
                assert_eq!(body1, json!({"setupRecoveryScope": retry_store.scope()}));
                fs::remove_file(retry_store.path()).unwrap();
                h.backend
                    .complete_setup(h.connection, Some(&retry_store), true)
                    .unwrap();
                let (mut socket2, body2) = accept_post(&h.listener).await;
                assert_eq!(body2, json!({"setupRecoveryScope": retry_store.scope()}));

                let ok_reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ok}",
                    ok.len()
                );
                socket1.write_all(ok_reply.as_bytes()).await.unwrap();
                drop(socket1);
                let msg1 = h.rx.recv().await.unwrap();
                assert!(h.backend.superseded_quota_request(&msg1));
                let BackendMsg::SetupCompleted(_, _, dispatch1, res1) = msg1 else {
                    panic!("expected SetupCompleted");
                };
                let first_attempt = dispatch1.attempt.as_ref().expect("first attempt");
                assert_eq!(
                    settle(&dispatch1, Some(&retry_store), res1),
                    Some(Ok(SetupCompleteResponse {
                        setup_completed: Some(true),
                        ..Default::default()
                    }))
                );

                let refusal_reply = format!(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{refusal}",
                    refusal.len()
                );
                socket2.write_all(refusal_reply.as_bytes()).await.unwrap();
                drop(socket2);
                let msg2 = h.rx.recv().await.unwrap();
                assert!(!h.backend.superseded_quota_request(&msg2));
                let BackendMsg::SetupCompleted(_, _, dispatch2, res2) = msg2 else {
                    panic!("expected SetupCompleted");
                };
                let second_attempt = dispatch2
                    .attempt
                    .as_ref()
                    .expect("retry attempt after delete");
                assert_ne!(first_attempt.attempt, second_attempt.attempt);
                assert_eq!(
                    settle(&dispatch2, Some(&retry_store), res2),
                    Some(Err(REJECTED.to_owned()))
                );
                assert!(retry_store.reconcile(false).unwrap());
                assert!(!first_attempt.finish(None).unwrap());
                assert!(retry_store.reconcile(false).unwrap());

                let unwritable_fixture = Fixture::new();
                let unwritable = unwritable_fixture.open("a");
                fs::write(unwritable.path().parent().unwrap(), "blocked").unwrap();

                let (dispatch, res) =
                    send_setup(&h, &unwritable, true, "500 Internal Server Error", &refusal).await;
                assert_eq!(dispatch.scope(), Some(unwritable.scope()));
                assert!(dispatch.attempt.is_none());
                let settled = settle(&dispatch, Some(&unwritable), res).unwrap();
                let msg = settled.unwrap_err();
                assert!(!is_banner_message(Some(&msg)));

                let (dispatch, res) =
                    send_setup(&h, &unwritable, true, "409 Conflict", &conflict).await;
                assert_eq!(dispatch.scope(), Some(unwritable.scope()));
                assert!(dispatch.attempt.is_none());
                assert!(matches!(
                    res,
                    Err(DeskError::HttpStatus { status: 409, .. })
                ));
                assert_no_request(&h).await;
                let settled = settle(&dispatch, Some(&unwritable), res).unwrap();
                let msg = settled.unwrap_err();
                assert!(!is_banner_message(Some(&msg)));

                let (dispatch, res) = send_setup(&h, &unwritable, false, "200 OK", &ok).await;
                assert_eq!(dispatch.scope(), Some(unwritable.scope()));
                assert!(dispatch.attempt.is_none());
                let settled_skip = settle(&dispatch, Some(&unwritable), res).unwrap();
                let mut skip_state = SetupViewState {
                    recovery: Some(unwritable.clone()),
                    completing: true,
                    ..Default::default()
                };
                let mut skip_mode = CenterMode::Setup;
                let mut skip_last = CenterMode::WorkspaceEmpty;
                let mut skip_focus = false;
                assert!(apply_setup_completed(
                    &mut skip_state,
                    &mut skip_mode,
                    &mut skip_last,
                    &mut skip_focus,
                    settled_skip,
                ));
                assert_eq!(skip_mode, CenterMode::WorkspaceEmpty);
                assert_eq!(
                    fs::read_to_string(unwritable.path().parent().unwrap()).unwrap(),
                    "blocked"
                );
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn setup_recovery_preserves_oversized_and_foreign_boundary_records() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let other = fixture.open("b");
        fs::create_dir_all(store.path().parent().unwrap()).unwrap();

        let foreign_before_512 = padded_json(
            r#"{"pad":""#,
            &format!(
                r#"","scope":"{}","sequence":1,"phase":"Start"}}"#,
                other.scope()
            ),
            MAX_RECORD_BYTES as usize,
        );
        let foreign_after_512 = padded_json(
            &format!(
                r#"{{"scope":"{}","sequence":1,"phase":"Start","pad":""#,
                other.scope()
            ),
            r#""}"#,
            MAX_RECORD_BYTES as usize,
        );
        let foreign_before_513 = padded_json(
            r#"{"pad":""#,
            &format!(
                r#"","scope":"{}","sequence":1,"phase":"Start"}}"#,
                other.scope()
            ),
            (MAX_RECORD_BYTES + 1) as usize,
        );
        let foreign_after_513 = padded_json(
            &format!(
                r#"{{"scope":"{}","sequence":1,"phase":"Start","pad":""#,
                other.scope()
            ),
            r#""}"#,
            (MAX_RECORD_BYTES + 1) as usize,
        );
        let self_513 = padded_json(
            &format!(
                r#"{{"scope":"{}","sequence":1,"phase":"Start","pad":""#,
                store.scope()
            ),
            r#""}"#,
            (MAX_RECORD_BYTES + 1) as usize,
        );
        let oversized_raw = "x".repeat(600);

        for json_payload in [
            &foreign_before_512,
            &foreign_after_512,
            &foreign_before_513,
            &foreign_after_513,
            &self_513,
        ] {
            assert!(serde_json::from_str::<serde_json::Value>(json_payload).is_ok());
        }

        for payload in [
            foreign_before_512.as_str(),
            foreign_after_512.as_str(),
            foreign_before_513.as_str(),
            foreign_after_513.as_str(),
            self_513.as_str(),
            oversized_raw.as_str(),
        ] {
            fs::write(store.path(), payload).unwrap();
            assert!(store.reconcile(false).is_err());
            assert_eq!(store.reconcile_outcome(false), ReconcileOutcome::Error);
            assert!(store.begin(true).is_err());
            assert!(reserve(Some(&store), true).unwrap().is_none());
            assert!(reserve(Some(&store), false).unwrap().is_none());
            assert_eq!(fs::read_to_string(store.path()).unwrap(), payload);
        }
    }

    #[test]
    fn setup_recovery_counterexample_max_sequence_delete_retry_and_delayed_completions() {
        let fixture = Fixture::new();
        let a = fixture.open("a");
        let b = fixture.open("b");
        fs::create_dir_all(a.path().parent().unwrap()).unwrap();
        let done = SetupCompleteResponse {
            setup_completed: Some(true),
            ..Default::default()
        };

        let at_valid_limit = json!({
            "scope": a.scope(),
            "sequence": MAX_LEGACY_SEQUENCE - 1,
            "phase": "Cleared"
        })
        .to_string();
        fs::write(a.path(), at_valid_limit).unwrap();
        assert!(!a.reconcile(false).unwrap());

        let first = tracked(reserve(Some(&a), true).unwrap().unwrap());
        let first_attempt = first.attempt.as_ref().unwrap();
        assert!(is_valid_attempt_id(&first_attempt.attempt));

        fs::remove_file(a.path()).unwrap();
        let second = tracked(reserve(Some(&a), true).unwrap().unwrap());
        let second_attempt = second.attempt.as_ref().unwrap();
        assert!(is_valid_attempt_id(&second_attempt.attempt));
        assert_ne!(second_attempt.attempt, first_attempt.attempt);

        assert!(!first_attempt.finish(None).unwrap());
        assert_eq!(settle(&first, Some(&a), Ok(done.clone())), Some(Ok(done)));
        let delayed_err = DeskError::Transport("delayed".to_owned());
        assert!(settle(&first, Some(&a), Err(delayed_err)).is_none());
        assert!(settle(&first, Some(&a), Err(refused(a.scope()))).is_none());

        assert_eq!(
            settle(&second, Some(&a), Err(refused(a.scope()))),
            Some(Err(REJECTED.to_owned()))
        );
        assert!(a.reconcile(false).unwrap());
        assert!(!b.reconcile(false).unwrap());

        assert!(!first_attempt.finish(None).unwrap());
        assert!(
            !first_attempt
                .finish(Some(&DeskError::Transport("late".to_owned())))
                .unwrap()
        );
        assert!(!first_attempt.finish(Some(&refused(a.scope()))).unwrap());
        assert!(a.reconcile(false).unwrap());

        fs::remove_file(a.path()).unwrap();
        let third = reserve(Some(&a), true).unwrap().unwrap();
        assert_ne!(third.attempt, second_attempt.attempt);
        assert_ne!(third.attempt, first_attempt.attempt);
        assert!(!second_attempt.finish(None).unwrap());
        assert!(!second_attempt.finish(Some(&refused(a.scope()))).unwrap());
        assert!(third.finish(Some(&refused(a.scope()))).unwrap());
        assert!(a.reconcile(false).unwrap());
        assert!(!b.reconcile(false).unwrap());
        assert!(!a.reconcile(true).unwrap());
        assert!(!a.reconcile(false).unwrap());
    }

    #[test]
    fn setup_recovery_reads_legacy_and_heals_corrupt_records_per_scope() {
        let fixture = Fixture::new();
        let a = fixture.open("a");
        let b = fixture.open("b");
        let d = fixture.open("d");
        fs::create_dir_all(a.path().parent().unwrap()).unwrap();

        let status = SetupStatusResponse {
            ready: true,
            ..Default::default()
        };
        let enter = |state: &mut SetupViewState, store| {
            reconcile_setup_entry(state, &status, &ProviderRegistry::default(), store, false)
        };
        for seq in [1u64, MAX_LEGACY_SEQUENCE - 1, MAX_LEGACY_SEQUENCE] {
            let legacy_rejected = json!({
                "scope": a.scope(),
                "sequence": seq,
                "phase": "Rejected"
            })
            .to_string();
            fs::write(a.path(), legacy_rejected).unwrap();
            assert!(a.reconcile(false).unwrap());
            assert_eq!(a.reconcile_outcome(false), ReconcileOutcome::Rejected);
            let mut state = SetupViewState::default();
            assert!(enter(&mut state, Some(a.clone())));
            assert_eq!(state.error_message.as_deref(), Some(RECOVERED));
            assert!(!enter(&mut state, Some(a.clone())));
            assert!(!b.reconcile(false).unwrap());
            assert!(!a.reconcile(true).unwrap());
            assert!(!a.reconcile(false).unwrap());
        }

        let legacy_at_max = json!({
            "scope": a.scope(),
            "sequence": MAX_LEGACY_SEQUENCE,
            "phase": "Start"
        })
        .to_string();
        fs::write(a.path(), legacy_at_max).unwrap();
        assert!(!a.reconcile(false).unwrap());
        let migrated = reserve(Some(&a), true).unwrap().unwrap();
        assert!(migrated.finish(Some(&refused(a.scope()))).unwrap());
        assert!(a.reconcile(false).unwrap());

        let invalid_payloads = [
            json!({"scope": a.scope(), "sequence": 0, "phase": "Rejected"}).to_string(),
            json!({"scope": a.scope(), "sequence": u64::MAX - 1, "phase": "Future"}).to_string(),
            json!({"scope": a.scope(), "sequence": u64::MAX, "phase": "Future"}).to_string(),
            json!({"scope": a.scope(), "sequence": u64::MAX - 1, "phase": "Start"}).to_string(),
            json!({"scope": a.scope(), "sequence": u64::MAX, "phase": "Rejected"}).to_string(),
            json!({
                "scope": a.scope(),
                "sequence": MAX_LEGACY_SEQUENCE,
                "phase": "Future"
            })
            .to_string(),
            json!({"scope": a.scope(), "attempt": "bad", "phase": "Rejected"}).to_string(),
            json!({
                "scope": a.scope(),
                "attempt": "A".repeat(ATTEMPT_ID_HEX_LEN),
                "phase": "Rejected"
            })
            .to_string(),
            json!({
                "scope": a.scope(),
                "attempt": "a".repeat(ATTEMPT_ID_HEX_LEN),
                "sequence": 1,
                "phase": "Rejected"
            })
            .to_string(),
            format!(
                r#"{{"scope":"{}","sequence":18446744073709551616,"phase":"Future"}}"#,
                a.scope()
            ),
            format!(
                r#"{{"scope":"{}","sequence":-1,"phase":"Future"}}"#,
                a.scope()
            ),
        ];

        for payload in &invalid_payloads {
            fs::write(a.path(), payload).unwrap();
            assert!(a.reconcile(false).is_err());
            assert_eq!(a.reconcile_outcome(false), ReconcileOutcome::Error);
            let healed = reserve(Some(&a), true).unwrap().unwrap();
            assert!(is_valid_attempt_id(&healed.attempt));
            assert!(healed.finish(Some(&refused(a.scope()))).unwrap());
            assert!(a.reconcile(false).unwrap());
            assert!(!b.reconcile(false).unwrap());
            assert!(!a.reconcile(true).unwrap());
        }

        let stale = d.begin(true).unwrap();
        let stale_json = fs::read_to_string(d.path()).unwrap();
        fs::remove_file(d.path()).unwrap();
        let after_delete = d.begin(true).unwrap();
        assert_ne!(after_delete.attempt, stale.attempt);
        assert!(!stale.finish(Some(&refused(d.scope()))).unwrap());

        fs::write(d.path(), stale_json).unwrap();
        let after_revert = d.begin(true).unwrap();
        assert_ne!(after_revert.attempt, stale.attempt);
        assert_ne!(after_revert.attempt, after_delete.attempt);
        assert!(!stale.finish(Some(&refused(d.scope()))).unwrap());
        assert!(!after_delete.finish(Some(&refused(d.scope()))).unwrap());

        fs::write(d.path(), "{").unwrap();
        let healed_d = d.begin(true).unwrap();
        assert_ne!(healed_d.attempt, after_revert.attempt);
        assert!(!after_revert.finish(None).unwrap());
        assert!(healed_d.finish(Some(&refused(d.scope()))).unwrap());
        assert!(d.reconcile(false).unwrap());
    }

    #[test]
    fn setup_recovery_stale_connection_after_lock_wait_leaves_no_phantom_or_request() {
        use std::sync::Arc;
        use std::time::Duration;

        use desk_protocol::{DeskClient, DeskConfig};
        use tokio::net::TcpListener;

        use crate::backend::{BackendController, BackendMsg};

        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);

        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let client = DeskClient::new(
                    DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).unwrap(),
                )
                .unwrap();
                *backend.client_slot.lock().unwrap() = Some(client.clone());
                let conn = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;

                let fixture = Fixture::new();
                let store = fixture.open("a");
                let prev = store.begin(true).unwrap();

                let mut held = Some(store.lock().unwrap());
                let probe = BackendMsg::SetupCompleted(
                    conn,
                    0,
                    Dispatch::new(None, None),
                    Ok(SetupCompleteResponse::default()),
                );
                let pause1 = || {
                    let _slot = backend.client_slot.lock().unwrap();
                    backend.realtime_gen.fetch_add(1, Ordering::AcqRel);
                    drop(held.take());
                };
                let r1 = backend.complete_setup_with_pause(conn, Some(&store), false, pause1);
                assert_eq!(r1, Err("연결을 확인한 뒤 다시 시도하세요."));
                assert!(!backend.superseded_quota_request(&probe));
                assert!(rx.try_recv().is_err());
                assert!(
                    tokio::time::timeout(Duration::from_millis(40), listener.accept())
                        .await
                        .is_err()
                );
                assert!(prev.finish(Some(&refused(store.scope()))).unwrap());
                assert!(store.reconcile(false).unwrap());

                let conn2 = backend.realtime_gen.load(Ordering::Acquire);
                let mut held2 = Some(store.lock().unwrap());
                let pause2 = || {
                    let mut slot = backend.client_slot.lock().unwrap();
                    *slot = Some(client.clone());
                    backend.realtime_gen.fetch_add(1, Ordering::AcqRel);
                    drop(held2.take());
                };
                let r2 = backend.complete_setup_with_pause(conn2, Some(&store), true, pause2);
                assert_eq!(r2, Err("연결을 확인한 뒤 다시 시도하세요."));
                assert!(!backend.superseded_quota_request(&probe));
                assert!(rx.try_recv().is_err());
                assert!(
                    tokio::time::timeout(Duration::from_millis(40), listener.accept())
                        .await
                        .is_err()
                );
                assert!(store.reconcile(false).unwrap());

                let conn3 = backend.realtime_gen.load(Ordering::Acquire);
                let held3 = store.lock().unwrap();
                let mut bumped = false;
                let pause3 = || {
                    if !bumped {
                        bumped = true;
                        let _slot = backend.client_slot.lock().unwrap();
                        backend.realtime_gen.fetch_add(1, Ordering::AcqRel);
                    }
                };
                let r3 = backend.complete_setup_with_pause(conn3, Some(&store), false, pause3);
                drop(held3);
                assert_eq!(r3, Err("연결을 확인한 뒤 다시 시도하세요."));
                assert!(!backend.superseded_quota_request(&probe));
                assert!(rx.try_recv().is_err());
                assert!(
                    tokio::time::timeout(Duration::from_millis(40), listener.accept())
                        .await
                        .is_err()
                );
                assert!(store.reconcile(false).unwrap());
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn setup_recovery_delayed_untracked_save_success_does_not_settle_for_switched_scope() {
        run_send_harness(|h| async move {
            let fixture_a = Fixture::new();
            let store_a = fixture_a.open("a");
            fs::write(store_a.path().parent().unwrap(), "blocked").unwrap();
            let fixture_b = Fixture::new();
            let store_b = fixture_b.open("b");

            let status = SetupStatusResponse {
                ready: true,
                ..Default::default()
            };
            let mut state = SetupViewState::default();
            assert!(!reconcile_setup_entry(
                &mut state,
                &status,
                &ProviderRegistry::default(),
                Some(store_a.clone()),
                false,
            ));
            assert_eq!(state.recovery.as_ref(), Some(&store_a));

            h.backend
                .complete_setup(h.connection, state.recovery.as_ref(), true)
                .unwrap();
            let (mut socket_a, body_a) = accept_post(&h.listener).await;
            assert_eq!(body_a, json!({"setupRecoveryScope": store_a.scope()}));

            assert!(!reconcile_setup_entry(
                &mut state,
                &status,
                &ProviderRegistry::default(),
                Some(store_b.clone()),
                false,
            ));
            assert_eq!(state.recovery.as_ref(), Some(&store_b));

            let ok = json!({"setupCompleted": true}).to_string();
            write_json_reply(&mut socket_a, "200 OK", &ok).await;
            drop(socket_a);

            let msg = h.rx.recv().await.unwrap();
            assert!(!h.backend.superseded_quota_request(&msg));
            let BackendMsg::SetupCompleted(conn, _, dispatch, res) = msg else {
                panic!("expected SetupCompleted");
            };
            assert_eq!(conn, h.connection);
            assert_eq!(dispatch.scope(), Some(store_a.scope()));
            assert!(dispatch.attempt.is_none());
            assert!(settle(&dispatch, state.recovery.as_ref(), res).is_none());
        });
    }

    #[test]
    fn setup_recovery_delayed_untracked_save_error_does_not_settle_for_switched_scope() {
        run_send_harness(|h| async move {
            let fixture_a = Fixture::new();
            let store_a = fixture_a.open("a");
            fs::write(store_a.path().parent().unwrap(), "blocked").unwrap();
            let fixture_b = Fixture::new();
            let store_b = fixture_b.open("b");

            let status = SetupStatusResponse {
                ready: true,
                ..Default::default()
            };
            let mut state = SetupViewState::default();
            assert!(!reconcile_setup_entry(
                &mut state,
                &status,
                &ProviderRegistry::default(),
                Some(store_a.clone()),
                false,
            ));
            assert_eq!(state.recovery.as_ref(), Some(&store_a));

            h.backend
                .complete_setup(h.connection, state.recovery.as_ref(), true)
                .unwrap();
            let (mut socket_a, body_a) = accept_post(&h.listener).await;
            assert_eq!(body_a, json!({"setupRecoveryScope": store_a.scope()}));

            assert!(!reconcile_setup_entry(
                &mut state,
                &status,
                &ProviderRegistry::default(),
                Some(store_b.clone()),
                false,
            ));
            assert_eq!(state.recovery.as_ref(), Some(&store_b));

            let refusal = json!({
                "error": {
                    "code": "setup_save_failed",
                    "message": "Setup settings could not be saved.",
                    "setupRecoveryScope": store_a.scope()
                }
            })
            .to_string();
            write_json_reply(&mut socket_a, "500 Internal Server Error", &refusal).await;
            drop(socket_a);

            let msg = h.rx.recv().await.unwrap();
            assert!(!h.backend.superseded_quota_request(&msg));
            let BackendMsg::SetupCompleted(conn, _, dispatch, res) = msg else {
                panic!("expected SetupCompleted");
            };
            assert_eq!(conn, h.connection);
            assert_eq!(dispatch.scope(), Some(store_a.scope()));
            assert!(dispatch.attempt.is_none());
            assert!(settle(&dispatch, state.recovery.as_ref(), res).is_none());
        });
    }

    #[test]
    fn setup_recovery_resolve_without_registry_path_retains_scope_in_post() {
        run_send_harness(|h| async move {
            let scope = "a".repeat(SCOPE_HEX_LEN);
            let store = Store::resolve(None, Some(&scope));

            h.backend
                .complete_setup(h.connection, store.as_ref(), true)
                .unwrap();
            let (mut socket, req_body) = accept_post(&h.listener).await;
            let ok = json!({"setupCompleted": true}).to_string();
            write_json_reply(&mut socket, "200 OK", &ok).await;
            drop(socket);

            let msg = h.rx.recv().await.unwrap();
            assert!(!h.backend.superseded_quota_request(&msg));
            let BackendMsg::SetupCompleted(conn, _, dispatch, res) = msg else {
                panic!("expected SetupCompleted");
            };
            assert_eq!(conn, h.connection);
            assert_eq!(dispatch.scope(), Some(scope.as_str()));
            assert!(dispatch.attempt.is_none());
            assert_eq!(
                (store.as_ref().map(Store::scope), req_body),
                (Some(scope.as_str()), json!({"setupRecoveryScope": scope}))
            );
            assert_eq!(
                settle(&dispatch, store.as_ref(), res),
                Some(Ok(SetupCompleteResponse {
                    setup_completed: Some(true),
                    ..Default::default()
                }))
            );
        });
    }

    #[cfg(unix)]
    fn assert_rejected_record_blocks_post_when_replace_fails(start: bool) {
        use std::os::unix::fs::PermissionsExt;

        struct RestorePerms {
            path: PathBuf,
            mode: u32,
        }

        impl Drop for RestorePerms {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
            }
        }

        run_send_harness(|h| async move {
            let fixture = Fixture::new();
            let store = fixture.open("a");
            let rejected = refused(store.scope());
            assert!(store.begin(true).unwrap().finish(Some(&rejected)).unwrap());
            assert!(store.reconcile(false).unwrap());

            let dir = store.path().parent().unwrap().to_path_buf();
            let _restore = RestorePerms {
                path: dir.clone(),
                mode: 0o700,
            };
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();

            let probe_path = dir.join("write-probe");
            assert!(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&probe_path)
                    .is_err()
            );
            drop(store.lock().unwrap());

            let probe = BackendMsg::SetupCompleted(
                h.connection,
                0,
                Dispatch::new(None, None),
                Ok(SetupCompleteResponse::default()),
            );
            let result = h.backend.complete_setup(h.connection, Some(&store), start);
            assert!(result.is_err());
            assert!(!h.backend.superseded_quota_request(&probe));
            assert_no_request(&h).await;
            assert!(h.rx.try_recv().is_err());
            assert!(store.reconcile(false).unwrap());
        });
    }

    #[cfg(unix)]
    #[test]
    fn setup_recovery_rejected_record_blocks_skip_post_when_atomic_replace_fails() {
        assert_rejected_record_blocks_post_when_replace_fails(false);
    }

    #[cfg(unix)]
    #[test]
    fn setup_recovery_rejected_record_blocks_restart_post_when_atomic_replace_fails() {
        assert_rejected_record_blocks_post_when_replace_fails(true);
    }

    #[cfg(unix)]
    #[test]
    fn setup_recovery_cleared_record_falls_back_when_persist_fails_while_rejected_stays_protected()
    {
        use std::os::unix::fs::PermissionsExt;

        struct RestorePerms {
            path: PathBuf,
            mode: u32,
        }

        impl Drop for RestorePerms {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
            }
        }

        run_send_harness(|h| async move {
            let cleared_fixture = Fixture::new();
            let cleared_store = cleared_fixture.open("a");
            assert!(cleared_store.begin(true).unwrap().finish(None).unwrap());
            assert!(!cleared_store.reconcile(false).unwrap());

            let cleared_dir = cleared_store.path().parent().unwrap().to_path_buf();
            let _restore_cleared = RestorePerms {
                path: cleared_dir.clone(),
                mode: 0o700,
            };
            fs::set_permissions(&cleared_dir, fs::Permissions::from_mode(0o500)).unwrap();
            assert!(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(cleared_dir.join("write-probe"))
                    .is_err()
            );
            drop(cleared_store.lock().unwrap());

            assert!(reserve(Some(&cleared_store), true).unwrap().is_none());
            assert!(reserve(Some(&cleared_store), false).unwrap().is_none());

            let refusal = json!({
                "error": {
                    "code": "setup_save_failed",
                    "message": "Setup settings could not be saved.",
                    "setupRecoveryScope": cleared_store.scope()
                }
            })
            .to_string();
            let (dispatch, res) = send_setup(
                &h,
                &cleared_store,
                true,
                "500 Internal Server Error",
                &refusal,
            )
            .await;
            assert_eq!(dispatch.scope(), Some(cleared_store.scope()));
            assert!(dispatch.attempt.is_none());
            let msg = settle(&dispatch, Some(&cleared_store), res)
                .unwrap()
                .unwrap_err();
            assert!(!is_banner_message(Some(&msg)));
            assert!(!cleared_store.reconcile(false).unwrap());

            let ok = json!({"setupCompleted": true}).to_string();
            let (dispatch, res) = send_setup(&h, &cleared_store, false, "200 OK", &ok).await;
            assert_eq!(dispatch.scope(), Some(cleared_store.scope()));
            assert!(dispatch.attempt.is_none());
            assert_eq!(
                settle(&dispatch, Some(&cleared_store), res),
                Some(Ok(SetupCompleteResponse {
                    setup_completed: Some(true),
                    ..Default::default()
                }))
            );
            assert!(!cleared_store.reconcile(false).unwrap());

            let rejected_fixture = Fixture::new();
            let rejected_store = rejected_fixture.open("a");
            let rejected = refused(rejected_store.scope());
            assert!(
                rejected_store
                    .begin(true)
                    .unwrap()
                    .finish(Some(&rejected))
                    .unwrap()
            );
            assert!(rejected_store.reconcile(false).unwrap());

            let rejected_dir = rejected_store.path().parent().unwrap().to_path_buf();
            let _restore_rejected = RestorePerms {
                path: rejected_dir.clone(),
                mode: 0o700,
            };
            fs::set_permissions(&rejected_dir, fs::Permissions::from_mode(0o500)).unwrap();
            assert!(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(rejected_dir.join("write-probe"))
                    .is_err()
            );
            drop(rejected_store.lock().unwrap());

            assert!(matches!(
                reserve(Some(&rejected_store), true),
                Err(RECORD_ERROR)
            ));
            assert!(matches!(
                reserve(Some(&rejected_store), false),
                Err(RECORD_ERROR)
            ));
            assert_eq!(
                h.backend
                    .complete_setup(h.connection, Some(&rejected_store), true),
                Err(RECORD_ERROR)
            );
            assert_eq!(
                h.backend
                    .complete_setup(h.connection, Some(&rejected_store), false),
                Err(RECORD_ERROR)
            );
            assert_no_request(&h).await;
            assert!(h.rx.try_recv().is_err());
            assert!(rejected_store.reconcile(false).unwrap());
        });
    }
}
