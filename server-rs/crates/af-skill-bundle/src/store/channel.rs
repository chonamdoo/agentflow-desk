use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::sync::Arc;

use crate::SkillBundleError;
use crate::lock::is_lower_hex;
use crate::store::fsio::atomic_write;
use crate::store::paths::{validate_channel_name, validate_skill_name, validate_version};
use crate::store::{CHANNEL_SCHEMA, ChannelState, RetainedRelease, SkillStore, retained_key};

const MAX_CHANNEL_BYTES: u64 = 4 * 1024 * 1024;

fn invalid_channel(channel: &str, reason: impl std::fmt::Display) -> SkillBundleError {
    SkillBundleError::rejected(
        "invalid_channel",
        format!("Channel '{channel}' is invalid: {reason}"),
    )
}

fn validate_state(channel: &str, state: &ChannelState) -> Result<(), SkillBundleError> {
    if state.schema != CHANNEL_SCHEMA {
        return Err(invalid_channel(
            channel,
            format!(
                "schema {} is not supported; this store needs schema {CHANNEL_SCHEMA}",
                state.schema
            ),
        ));
    }
    let mut seen = BTreeSet::new();
    for entry in &state.retained {
        let Some((name, version)) = entry.release.split_once('@') else {
            return Err(invalid_channel(
                channel,
                format!("malformed retained entry '{}'", entry.release),
            ));
        };
        if !seen.insert(entry.release.as_str()) || !is_lower_hex(&entry.manifest_sha256, 64) {
            return Err(invalid_channel(
                channel,
                format!("duplicate or unanchored retained entry '{}'", entry.release),
            ));
        }
        validate_skill_name(name).map_err(|err| invalid_channel(channel, err))?;
        validate_version(version).map_err(|err| invalid_channel(channel, err))?;
    }
    for (name, version) in &state.active {
        if !state.is_retained(name, version) {
            return Err(invalid_channel(
                channel,
                format!("active {name}@{version} is not retained"),
            ));
        }
    }
    Ok(())
}

impl SkillStore {
    /// Reads a channel pointer file; a channel that was never written is empty at revision 0.
    pub fn read_channel(&self, channel: &str) -> Result<ChannelState, SkillBundleError> {
        validate_channel_name(channel)?;
        let path = self.channels_dir().join(format!("{channel}.json"));
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(ChannelState::empty()),
            Err(err) => return Err(err.into()),
        };
        let mut raw = Vec::new();
        file.take(MAX_CHANNEL_BYTES + 1).read_to_end(&mut raw)?;
        if raw.len() as u64 > MAX_CHANNEL_BYTES {
            return Err(invalid_channel(channel, "channel file is too large"));
        }
        let state: ChannelState =
            serde_json::from_slice(&raw).map_err(|err| invalid_channel(channel, err))?;
        validate_state(channel, &state)?;
        Ok(state)
    }

    /// Activates `name@version` on a channel if the channel is still at `expect_revision`.
    pub fn set_channel(
        &self,
        channel: &str,
        name: &str,
        version: &str,
        expect_revision: u64,
    ) -> Result<ChannelState, SkillBundleError> {
        validate_channel_name(channel)?;
        validate_skill_name(name)?;
        validate_version(version)?;
        let loaded = self.load_manifest(name, version)?;
        self.verify_files(Arc::clone(&loaded.manifest), false)?;

        let dir = self.channels_dir();
        fs::create_dir_all(&dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join(format!("{channel}.lock")))?;
        lock.lock()?;

        let current = self.read_channel(channel)?;
        if current.revision != expect_revision {
            return Err(SkillBundleError::rejected(
                "stale_revision",
                format!(
                    "Channel '{channel}' is at revision {}, not the expected {expect_revision}; nothing was written",
                    current.revision
                ),
            ));
        }
        let mut next = current;
        next.active.insert(name.to_string(), version.to_string());
        match next.retained_entry(name, version) {
            Some(entry) if entry.manifest_sha256 != loaded.sha256 => {
                return Err(SkillBundleError::rejected(
                    "integrity_mismatch",
                    format!(
                        "Release {name}@{version} release.json no longer matches the digest recorded on channel '{channel}'"
                    ),
                ));
            }
            Some(_) => {}
            None => next.retained.push(RetainedRelease {
                release: retained_key(name, version),
                manifest_sha256: loaded.sha256.clone(),
            }),
        }
        next.revision += 1;
        let encoded = serde_json::to_vec_pretty(&next)?;
        atomic_write(&dir.join(format!("{channel}.json")), &encoded)?;
        Ok(next)
    }
}
