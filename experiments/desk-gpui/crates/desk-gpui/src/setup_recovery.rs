use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use desk_protocol::{DeskError, SetupCompleteResponse};
use serde::{Deserialize, Serialize};

pub const RECOVERED: &str = "이전 설정을 저장하지 못했습니다. 여기서 이어가세요.";
pub const BUSY: &str = "다른 창에서 설정 저장 기록을 변경하고 있습니다. 잠시 후 다시 시도하세요.";
pub const RECORD_ERROR: &str =
    "설정 저장 기록을 갱신하지 못했습니다. 저장 공간과 폴더 권한을 확인하세요.";
pub const REJECTED: &str = "설정을 저장하지 못했습니다. 설정 저장만 다시 시도하세요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    path: PathBuf,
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
    sequence: u64,
    phase: Phase,
}

pub struct Attempt {
    store: Store,
    sequence: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileOutcome {
    Rejected,
    NoRejection,
    LockContention,
    Error,
}

fn is_lock_contention(err: &anyhow::Error) -> bool {
    use std::fs::TryLockError;

    let lock_err = err.downcast_ref::<TryLockError>();
    matches!(lock_err, Some(TryLockError::WouldBlock))
}

fn private_file(path: &Path, new: bool) -> Result<File> {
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
    }
    Ok(options.open(path)?)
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
        let scope = scope.filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })?;
        let path = registry?
            .parent()?
            .join("setup-recovery")
            .join(format!("{scope}.json"));
        Some(Self {
            path,
            scope: scope.to_owned(),
        })
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }

    fn lock(&self) -> Result<File> {
        let dir = self.path.parent().expect("recovery directory");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir)?;
        ensure!(dir.symlink_metadata()?.is_dir());
        let file = private_file(&self.path.with_extension("lock"), false)?;
        wait_for_lock(&file, || {
            std::thread::sleep(std::time::Duration::from_millis(2))
        })?;
        Ok(file)
    }

    fn read(&self) -> Result<Option<Record>> {
        let meta = match self.path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        ensure!(meta.is_file() && meta.len() <= 512);
        let record: Record = serde_json::from_slice(&fs::read(&self.path)?)?;
        ensure!(record.scope == self.scope && record.sequence > 0);
        Ok(Some(record))
    }

    fn write(&self, sequence: u64, phase: Phase) -> Result<()> {
        let data = serde_json::to_vec(&Record {
            scope: self.scope.clone(),
            sequence,
            phase,
        })?;
        let tmp = self
            .path
            .with_extension(format!("{}.{}.tmp", std::process::id(), sequence));
        let mut file = private_file(&tmp, true)?;
        let result = (|| {
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result.map_err(Into::into)
    }

    pub fn begin(&self, start: bool) -> Result<Attempt> {
        let _lock = self.lock()?;
        let last = self.read()?.map_or(0, |record| record.sequence);
        let sequence = last
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("setup sequence overflow"))?;
        self.write(sequence, if start { Phase::Start } else { Phase::Skip })?;
        Ok(Attempt {
            store: self.clone(),
            sequence,
        })
    }

    pub fn reconcile(&self, complete: bool) -> Result<bool> {
        if !self.path.try_exists()? {
            return Ok(false);
        }
        let _lock = self.lock()?;
        let Some(record) = self.read()? else {
            return Ok(false);
        };
        if complete && record.phase != Phase::Cleared {
            self.write(record.sequence, Phase::Cleared)?;
        }
        Ok(!complete && record.phase == Phase::Rejected)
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

pub fn reserve(store: Option<&Store>, start: bool) -> Result<Option<Attempt>, &'static str> {
    store
        .map(|store| store.begin(start))
        .transpose()
        .map_err(|err| {
            if is_lock_contention(&err) {
                BUSY
            } else {
                RECORD_ERROR
            }
        })
}

pub fn settle(
    attempt: Option<&Attempt>,
    current: Option<&Store>,
    result: Result<SetupCompleteResponse, DeskError>,
) -> Option<Result<SetupCompleteResponse, String>> {
    if let Some(attempt) = attempt {
        let recorded = attempt.finish(result.as_ref().err());
        if current.is_some() && !attempt.matches(current) {
            return None;
        }
        if !result
            .as_ref()
            .is_ok_and(SetupCompleteResponse::is_completed)
        {
            match recorded {
                Ok(true) if attempt.matches(current) => {}
                Ok(_) => return None,
                Err(_) => return Some(Err(RECORD_ERROR.to_owned())),
            }
        }
    }
    Some(result.map_err(|err| {
        if attempt.is_some_and(|attempt| attempt.is_refusal(&err)) {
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
        if record.sequence != self.sequence || !matches!(record.phase, Phase::Start | Phase::Skip) {
            return Ok(false);
        }
        let rejected =
            record.phase == Phase::Start && error.is_some_and(|err| self.is_refusal(err));
        self.store.write(
            self.sequence,
            if rejected {
                Phase::Rejected
            } else {
                Phase::Cleared
            },
        )?;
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
    use std::sync::atomic::{AtomicU64, Ordering};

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
        assert!(Store::resolve(Some(&a.path), Some("../no")).is_none());
        fs::write(&a.path, "{").unwrap();
        assert!(a.reconcile(false).is_err());
        assert!(!fixture.0.join("cloud-hosts.json").exists());
    }

    #[test]
    fn setup_recovery_storage_conflict_is_not_a_connection_failure_or_a_stale_result() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let attempt = store.begin(true).unwrap();
        let mut owner = Some(store.lock().unwrap());
        let file = private_file(&store.path.with_extension("lock"), false).unwrap();
        let mut retries = 0;
        wait_for_lock(&file, || {
            retries += 1;
            drop(owner.take());
        })
        .unwrap();
        assert_eq!(retries, 1);
        assert!(matches!(reserve(Some(&store), false), Err(BUSY)));
        let response = settle(Some(&attempt), Some(&store), Err(refused(store.scope())));
        assert_eq!(response, Some(Err(RECORD_ERROR.to_owned())));
        drop(file);
        assert!(!store.reconcile(false).unwrap());
        assert_eq!(
            settle(Some(&attempt), Some(&store), Err(refused(store.scope()))),
            Some(Err(REJECTED.to_owned()))
        );
        assert!(store.reconcile(false).unwrap());
        let conflict = store
            .path
            .with_extension(format!("{}.2.tmp", std::process::id()));
        fs::write(&conflict, "kept").unwrap();
        assert!(matches!(reserve(Some(&store), false), Err(RECORD_ERROR)));
        assert_eq!(fs::read_to_string(conflict).unwrap(), "kept");
        assert!(store.reconcile(false).unwrap());
        assert!(reserve(None, false).unwrap().is_none());
    }

    #[test]
    fn setup_recovery_scope_loss_does_not_erase_a_confirmed_rejection_or_apply_it_elsewhere() {
        let fixture = Fixture::new();
        let store = fixture.open("a");
        let other = fixture.open("b");
        for current in [None, Some(&other)] {
            let attempt = store.begin(true).unwrap();
            assert!(settle(Some(&attempt), current, Err(refused(store.scope()))).is_none());
            assert!(store.reconcile(false).unwrap());
            assert!(!other.reconcile(false).unwrap());
        }
        let stale = store.begin(true).unwrap();
        let fresh = store.begin(false).unwrap();
        assert!(settle(Some(&stale), Some(&store), Err(refused(store.scope()))).is_none());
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
            let first = store.begin(start).unwrap();
            let last = store.begin(true).unwrap();
            assert_eq!(
                settle(Some(&first), Some(&store), Ok(done.clone())),
                Some(Ok(done.clone()))
            );
            assert!(last.finish(Some(&refused(store.scope()))).unwrap());
            assert!(store.reconcile(false).unwrap());
            let attempt = store.begin(start).unwrap();
            assert!(!store.reconcile(true).unwrap());
            assert_eq!(
                settle(Some(&attempt), Some(&store), Ok(done.clone())),
                Some(Ok(done.clone()))
            );
            let next = store.begin(start).unwrap();
            assert_eq!(
                settle(Some(&next), None, Ok(done.clone())),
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
        let attempt = store.begin(true).unwrap();
        state.error_message = settle(Some(&attempt), Some(&store), Err(refused(store.scope())))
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

        let attempt = store.begin(true).unwrap();
        let err = settle(Some(&attempt), Some(&store), Err(rejected)).unwrap();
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
}
