use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use desk_protocol::DeskError;
use serde::{Deserialize, Serialize};

pub const RECOVERED: &str = "이전 설정을 저장하지 못했습니다. 여기서 이어가세요.";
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

impl Store {
    pub fn resolve(registry: Option<&Path>, scope: Option<&str>) -> Option<Self> {
        let scope = scope.filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))?;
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
        file.try_lock()?;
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
    use crate::{reconcile_setup_entry, setup_view::SetupViewState};
    use desk_protocol::{ProviderRegistry, SetupStatusResponse};
    use serde_json::json;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "af-setup-recovery-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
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
}
