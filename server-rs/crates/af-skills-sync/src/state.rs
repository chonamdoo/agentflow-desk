use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::SyncError;
use crate::paths::CachePaths;

pub const STATE_SCHEMA: u32 = 2;
const LEGACY_SCHEMA: u32 = 1;

pub fn identity_key(channel: &str, signer: &str) -> String {
    format!("{channel}|{signer}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AcceptedChannel {
    pub revision: u64,
    pub state_digest: String,
    pub signer: String,
    pub active: BTreeMap<String, String>,
    pub revoked: Vec<String>,
    #[serde(default)]
    pub revoked_ever: Vec<String>,
    pub accepted_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AppliedRelease {
    pub release: String,
    pub server: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RejectedRelease {
    pub release: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ErrorRecord {
    pub code: String,
    pub message: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SyncState {
    pub schema: u32,
    pub channels: BTreeMap<String, AcceptedChannel>,
    pub applied: BTreeMap<String, AppliedRelease>,
    pub rejected: Vec<RejectedRelease>,
    #[serde(default)]
    pub revocations_done: Vec<String>,
    pub last_error: Option<ErrorRecord>,
    pub last_sync_at_ms: Option<u64>,
    pub last_ok_at_ms: Option<u64>,
    pub ttl_ms: Option<u64>,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            schema: STATE_SCHEMA,
            channels: BTreeMap::new(),
            applied: BTreeMap::new(),
            rejected: Vec::new(),
            revocations_done: Vec::new(),
            last_error: None,
            last_sync_at_ms: None,
            last_ok_at_ms: None,
            ttl_ms: None,
        }
    }
}

impl SyncState {
    pub fn load(paths: &CachePaths) -> Result<Self, SyncError> {
        let file = paths.state_file();
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(unreadable(&file, err)),
        };
        let state: Self = serde_json::from_slice(&bytes).map_err(|err| unreadable(&file, err))?;
        match state.schema {
            STATE_SCHEMA => Ok(state),
            LEGACY_SCHEMA => Ok(state.migrated_from_legacy()),
            other => Err(SyncError::State(format!(
                "{} has schema {other}, this build reads schema {STATE_SCHEMA}",
                file.display()
            ))),
        }
    }

    fn migrated_from_legacy(mut self) -> Self {
        let legacy = std::mem::take(&mut self.channels);
        for (old_key, mut entry) in legacy {
            let channel = old_key.rsplit('|').next().unwrap_or_default();
            entry.revoked_ever = entry.revoked.clone();
            let key = identity_key(channel, &entry.signer);
            match self.channels.get_mut(&key) {
                Some(kept) if kept.revision >= entry.revision => {
                    kept.revoked_ever.extend(entry.revoked_ever);
                    kept.revoked_ever.sort();
                    kept.revoked_ever.dedup();
                }
                Some(kept) => {
                    entry.revoked_ever.extend(kept.revoked_ever.clone());
                    entry.revoked_ever.sort();
                    entry.revoked_ever.dedup();
                    *kept = entry;
                }
                None => {
                    self.channels.insert(key, entry);
                }
            }
        }
        self.schema = STATE_SCHEMA;
        self
    }

    pub fn accepted_for_channel(&self, channel: &str) -> Option<&AcceptedChannel> {
        let prefix = format!("{channel}|");
        self.channels
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(_, accepted)| accepted)
            .max_by_key(|accepted| accepted.revision)
    }

    pub fn save(&self, paths: &CachePaths) -> Result<(), SyncError> {
        let file = paths.state_file();
        let parent = file
            .parent()
            .ok_or_else(|| SyncError::State("the state file has no directory".to_string()))?;
        fs::create_dir_all(parent)?;
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|err| SyncError::State(format!("cannot encode the state: {err}")))?;
        write_atomic(&file, &bytes)?;
        Ok(())
    }
}

fn unreadable(file: &Path, reason: impl std::fmt::Display) -> SyncError {
    SyncError::State(format!(
        "{} is unreadable ({reason}); it is never read as empty because it holds the anti-rollback record",
        file.display()
    ))
}

pub fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent directory"))?;
    let leaf = target
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let temp = parent.join(format!(".{leaf}.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temp, target)
}
