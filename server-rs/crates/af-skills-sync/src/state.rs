use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::SyncError;
use crate::paths::CachePaths;

pub const STATE_SCHEMA: u32 = 3;
const SCHEMA_PER_SERVER: u32 = 1;
const SCHEMA_PER_SIGNER: u32 = 2;
const REMOVAL_HISTORY: usize = 50;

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
    #[serde(default)]
    pub conflicted: bool,
    pub accepted_at_ms: u64,
}

impl AcceptedChannel {
    fn merge(&mut self, other: Self) {
        let mut union: Vec<String> = self
            .revoked_ever
            .iter()
            .chain(other.revoked_ever.iter())
            .cloned()
            .collect();
        union.sort();
        union.dedup();
        let tied = other.revision == self.revision;
        let diverged = tied && other.state_digest != self.state_digest;
        let conflicted = tied && (self.conflicted || other.conflicted || diverged);
        if other.revision > self.revision {
            *self = other;
        }
        self.revoked_ever = union;
        if tied {
            self.conflicted = conflicted;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RemovalRecord {
    pub release: String,
    pub reason: String,
    pub at_ms: u64,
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
    #[serde(default)]
    pub removals: Vec<RemovalRecord>,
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
            removals: Vec::new(),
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
            SCHEMA_PER_SERVER | SCHEMA_PER_SIGNER => Ok(state.migrated()),
            other => Err(SyncError::State(format!(
                "{} has schema {other}, this build reads schema {STATE_SCHEMA}",
                file.display()
            ))),
        }
    }

    fn migrated(mut self) -> Self {
        let from_server = self.schema == SCHEMA_PER_SERVER;
        let legacy = std::mem::take(&mut self.channels);
        for (old_key, mut entry) in legacy {
            let channel = if from_server {
                entry.revoked_ever = entry.revoked.clone();
                old_key.rsplit('|').next()
            } else {
                old_key.split('|').next()
            }
            .unwrap_or_default()
            .to_string();
            match self.channels.get_mut(&channel) {
                Some(kept) => kept.merge(entry),
                None => {
                    self.channels.insert(channel, entry);
                }
            }
        }
        self.schema = STATE_SCHEMA;
        self
    }

    pub fn record_removal(&mut self, release: &str, reason: &str, at_ms: u64) {
        self.removals.push(RemovalRecord {
            release: release.to_string(),
            reason: reason.to_string(),
            at_ms,
        });
        if self.removals.len() > REMOVAL_HISTORY {
            self.removals.remove(0);
        }
    }

    pub fn accepted_for_channel(&self, channel: &str) -> Option<&AcceptedChannel> {
        self.channels.get(channel)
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
