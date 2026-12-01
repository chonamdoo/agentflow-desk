use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use af_skill_bundle::store::signing::ReleaseEnvelope;
use serde::Serialize;

use crate::anchors::TrustAnchors;
use crate::applier::{AfApplier, AfOutcome};
use crate::cache;
use crate::clock::{iso, now_ms};
use crate::config::{self, ConfigLoad, SyncConfig};
use crate::engine::{CycleReport, SyncEngine};
use crate::error::SyncError;
use crate::paths::CachePaths;
use crate::state::{RejectedRelease, SyncState};
use crate::transport::{self, McpTransport};

pub const MIN_PERIOD: Duration = Duration::from_secs(60);
pub const MAX_PERIOD: Duration = Duration::from_secs(6 * 60 * 60);

pub fn clamp_period(ttl_ms: u64) -> Duration {
    Duration::from_millis(ttl_ms).clamp(MIN_PERIOD, MAX_PERIOD)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunRefusal {
    Disabled(String),
    Busy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustKeyError {
    Disabled(String),
    UnknownKey,
    Failed(String),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedView {
    pub name: String,
    pub release: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedView {
    pub release: String,
    pub reason: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorView {
    pub code: String,
    pub message: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    pub enabled: bool,
    pub server: Option<String>,
    pub channel: Option<String>,
    pub last_accepted_revision: Option<u64>,
    pub last_signer: Option<String>,
    pub last_sync_at: Option<String>,
    pub state: &'static str,
    pub reason: Option<String>,
    pub last_error: Option<ErrorView>,
    pub ttl_ms: Option<u64>,
    pub trusted_keys: Vec<String>,
    pub applied: Vec<AppliedView>,
    pub removed: Vec<RemovedView>,
    pub rejected: Vec<RejectedRelease>,
}

#[derive(Debug, Clone)]
pub struct BotSkillPin {
    pub bot_id: String,
    pub bot_name: Option<String>,
    pub skill: String,
    pub pinned_version: Option<String>,
    pub pinned_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub bot_id: String,
    pub bot_name: Option<String>,
    pub skill: String,
    pub pinned_version: String,
    pub available_version: String,
    pub release: String,
}

pub struct SkillsSync {
    paths: CachePaths,
    anchors: TrustAnchors,
    engine: SyncEngine,
    applier: Arc<dyn AfApplier>,
    class_b_off: bool,
    run_lock: Mutex<()>,
}

impl SkillsSync {
    pub fn new(
        data_dir: &Path,
        anchors: TrustAnchors,
        applier: Arc<dyn AfApplier>,
        class_b_off: bool,
    ) -> Self {
        let paths = CachePaths::new(data_dir);
        Self {
            engine: SyncEngine::new(paths.clone(), anchors.clone(), Arc::clone(&applier)),
            paths,
            anchors,
            applier,
            class_b_off,
            run_lock: Mutex::new(()),
        }
    }

    pub fn is_switched_off(&self) -> bool {
        self.class_b_off
    }

    pub fn active_config(&self) -> Result<SyncConfig, String> {
        if self.class_b_off {
            return Err("the optional extensions are switched off (AFDESK_B_OFF=1)".to_string());
        }
        match config::load(&self.paths.config_file()) {
            ConfigLoad::Absent => Err("skills sync is not configured".to_string()),
            ConfigLoad::Invalid(reason) => Err(reason),
            ConfigLoad::Loaded(config) if !config.enabled => {
                Err("skills sync is turned off in skills-sync.json".to_string())
            }
            ConfigLoad::Loaded(config) => Ok(config),
        }
    }

    pub fn run_once(&self) -> Result<CycleReport, RunRefusal> {
        let config = self.active_config().map_err(RunRefusal::Disabled)?;
        let _running = self.acquire()?;
        Ok(match transport::open(&config) {
            Ok(mut opened) => self.engine.run_once(&config, &mut *opened),
            Err(err) => self.engine.record_failure(err),
        })
    }

    pub fn run_with_transport(
        &self,
        transport: &mut dyn McpTransport,
    ) -> Result<CycleReport, RunRefusal> {
        let config = self.active_config().map_err(RunRefusal::Disabled)?;
        let _running = self.acquire()?;
        Ok(self.engine.run_once(&config, transport))
    }

    fn acquire(&self) -> Result<std::sync::MutexGuard<'_, ()>, RunRefusal> {
        match self.run_lock.try_lock() {
            Ok(guard) => Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => Err(RunRefusal::Busy),
        }
    }

    pub fn next_delay(&self) -> Duration {
        SyncState::load(&self.paths)
            .ok()
            .and_then(|state| state.ttl_ms)
            .map_or(MIN_PERIOD, clamp_period)
    }

    pub fn status(&self) -> StatusView {
        let loaded = config::load(&self.paths.config_file());
        let state = SyncState::load(&self.paths);
        let mut view = StatusView {
            enabled: false,
            server: None,
            channel: None,
            last_accepted_revision: None,
            last_signer: None,
            last_sync_at: None,
            state: "disabled",
            reason: None,
            last_error: None,
            ttl_ms: None,
            trusted_keys: self.anchors.key_ids(),
            applied: Vec::new(),
            removed: Vec::new(),
            rejected: Vec::new(),
        };
        if let Ok(state) = &state {
            fill_from_state(&mut view, state);
        }
        match (&loaded, self.active_config()) {
            (ConfigLoad::Invalid(reason), _) if !self.class_b_off => {
                view.state = "error";
                view.reason = Some(reason.clone());
            }
            (_, Err(reason)) => view.reason = Some(reason),
            (ConfigLoad::Loaded(config), Ok(_)) => {
                self.fill_active(&mut view, config, &state);
            }
            _ => {}
        }
        view
    }

    fn fill_active(
        &self,
        view: &mut StatusView,
        config: &SyncConfig,
        state: &Result<SyncState, SyncError>,
    ) {
        view.enabled = true;
        view.server = Some(config.server_id());
        view.channel = Some(config.channel.clone());
        view.state = "stale";
        let state = match state {
            Ok(state) => state,
            Err(err) => {
                view.state = "error";
                view.reason = Some(err.to_string());
                return;
            }
        };
        let accepted = state.accepted_for_channel(&config.channel);
        view.last_accepted_revision = accepted.map(|accepted| accepted.revision);
        view.last_signer = accepted.map(|accepted| accepted.signer.clone());
        if let Some(refusal) = self.anchors.refusal() {
            view.state = "error";
            view.reason = Some(refusal);
        } else if state.last_error.is_some() {
            view.state = "error";
        } else if let Some(last_ok) = state.last_ok_at_ms {
            let period = clamp_period(state.ttl_ms.unwrap_or(0)).as_millis() as u64;
            let age = now_ms().saturating_sub(last_ok);
            view.state = if age > period.saturating_mul(2) {
                "stale"
            } else {
                "ok"
            };
        }
    }

    pub fn verified_releases(&self) -> Vec<(String, String)> {
        let ConfigLoad::Loaded(config) = config::load(&self.paths.config_file()) else {
            return Vec::new();
        };
        let Ok(state) = SyncState::load(&self.paths) else {
            return Vec::new();
        };
        let Some(accepted) = state.accepted_for_channel(&config.channel) else {
            return Vec::new();
        };
        accepted
            .active
            .iter()
            .filter(|(name, version)| {
                let release = format!("{name}@{version}");
                !accepted.revoked_ever.contains(&release) && self.cached_and_signed(name, version)
            })
            .map(|(name, version)| (name.clone(), version.clone()))
            .collect()
    }

    fn cached_and_signed(&self, name: &str, version: &str) -> bool {
        cache::read_cached_envelope(&self.paths, name, version)
            .and_then(|bytes| ReleaseEnvelope::parse(&bytes).ok())
            .is_some_and(|envelope| {
                envelope.verify(self.anchors.keys()).is_ok()
                    && cache::release_dir_is_intact(
                        &self.paths.release_dir(name, version),
                        &envelope.manifest.files,
                    )
            })
    }

    pub fn proposals(&self, pins: &[BotSkillPin]) -> Vec<Proposal> {
        let available = self.verified_releases();
        pins.iter()
            .filter(|pin| pin.pinned_by == "owner")
            .filter_map(|pin| {
                let pinned = pin.pinned_version.as_deref()?;
                let (_, version) = available.iter().find(|(name, _)| *name == pin.skill)?;
                is_newer(version, pinned).then(|| Proposal {
                    bot_id: pin.bot_id.clone(),
                    bot_name: pin.bot_name.clone(),
                    skill: pin.skill.clone(),
                    pinned_version: pinned.to_string(),
                    available_version: version.clone(),
                    release: format!("{}@{version}", pin.skill),
                })
            })
            .collect()
    }

    pub fn trust_key_add(&self, key_id: &str) -> Result<AfOutcome, TrustKeyError> {
        if self.class_b_off {
            return Err(TrustKeyError::Disabled(
                "the optional extensions are switched off (AFDESK_B_OFF=1)".to_string(),
            ));
        }
        let key = self.anchors.find(key_id).ok_or(TrustKeyError::UnknownKey)?;
        let directory = self.paths.root().join("tmp");
        fs::create_dir_all(&directory).map_err(|err| TrustKeyError::Failed(err.to_string()))?;
        let file = directory.join(format!("trust-{key_id}.pub"));
        fs::write(&file, key.file_contents())
            .map_err(|err| TrustKeyError::Failed(err.to_string()))?;
        let outcome = self.applier.trust_key_add(&file);
        let _ = fs::remove_file(&file);
        outcome.map_err(TrustKeyError::Failed)
    }
}

fn fill_from_state(view: &mut StatusView, state: &SyncState) {
    view.last_sync_at = state.last_sync_at_ms.map(iso);
    view.ttl_ms = state.ttl_ms;
    view.last_error = state.last_error.as_ref().map(|error| ErrorView {
        code: error.code.clone(),
        message: error.message.clone(),
        at: iso(error.at_ms),
    });
    view.applied = state
        .applied
        .iter()
        .map(|(name, applied)| AppliedView {
            name: name.clone(),
            release: applied.release.clone(),
            at: iso(applied.at_ms),
        })
        .collect();
    view.removed = state
        .removals
        .iter()
        .map(|removal| RemovedView {
            release: removal.release.clone(),
            reason: removal.reason.clone(),
            at: iso(removal.at_ms),
        })
        .collect();
    view.rejected = state.rejected.clone();
}

fn version_parts(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let parsed = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(parsed)
}

fn is_newer(candidate: &str, pinned: &str) -> bool {
    match (version_parts(candidate), version_parts(pinned)) {
        (Some(candidate), Some(pinned)) => candidate > pinned,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_period_is_the_server_ttl_clamped_to_a_minute_and_a_day() {
        assert_eq!(clamp_period(1), MIN_PERIOD);
        assert_eq!(clamp_period(0), MIN_PERIOD);
        assert_eq!(clamp_period(300_000), Duration::from_secs(300));
        assert_eq!(clamp_period(u64::MAX / 4), MAX_PERIOD);
        assert_eq!(
            clamp_period(7 * 60 * 60 * 1000),
            Duration::from_secs(6 * 60 * 60)
        );
        assert_eq!(
            clamp_period(5 * 60 * 60 * 1000),
            Duration::from_secs(5 * 60 * 60)
        );
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
        assert!(!is_newer("1.0.0", "not-a-version"));
        assert!(!is_newer("1.0.0.1", "1.0.0"));
    }
}
