use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::SkillBundleError;
use crate::lock::is_lower_hex;
use crate::store::fsio::atomic_write;
use crate::store::keys::{SigningKey, VerifyingKey};
use crate::store::paths::{
    is_revocation_reason, validate_channel_name, validate_revocation_reason, validate_skill_name,
    validate_version,
};
use crate::store::reader::LoadedManifest;
use crate::store::signing::{ChannelEnvelope, MAX_ENVELOPE_BYTES};
use crate::store::{
    CHANNEL_SCHEMA, ChannelState, RetainedRelease, RevokedRelease, SkillStore, retained_key,
};

const MAX_CHANNEL_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PAIR_READS: usize = 3;

/// A `name@version` pair naming one release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseRef {
    pub name: String,
    pub version: String,
}

impl ReleaseRef {
    /// Parses `name@version`.
    pub fn parse(text: &str) -> Result<Self, SkillBundleError> {
        let (name, version) = text.split_once('@').ok_or_else(|| {
            SkillBundleError::rejected(
                "invalid_release_ref",
                format!("'{text}' must be name@version"),
            )
        })?;
        validate_skill_name(name)?;
        validate_version(version)?;
        Ok(Self {
            name: name.to_string(),
            version: version.to_string(),
        })
    }
}

/// A request to withdraw one release from a channel for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revocation {
    pub release: ReleaseRef,
    pub reason: String,
    pub replace_with: Option<ReleaseRef>,
}

/// How a channel's stored signature relates to its stored state; the pairing is checked, the signature itself is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelSignature {
    Unsigned,
    Mismatch(String),
    Signed(Box<ChannelEnvelope>),
}

impl ChannelSignature {
    /// Returns `signed`, `unsigned` or `mismatch`.
    pub fn status(&self) -> &'static str {
        match self {
            Self::Unsigned => "unsigned",
            Self::Mismatch(_) => "mismatch",
            Self::Signed(_) => "signed",
        }
    }
}

/// A channel state read together with the signature that is paired with exactly that state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelView {
    pub state: ChannelState,
    pub signature: ChannelSignature,
}

fn invalid_channel(channel: &str, reason: impl std::fmt::Display) -> SkillBundleError {
    SkillBundleError::rejected(
        "invalid_channel",
        format!("Channel '{channel}' is invalid: {reason}"),
    )
}

fn split_key(channel: &str, key: &str) -> Result<(String, String), SkillBundleError> {
    let release = ReleaseRef::parse(key).map_err(|err| invalid_channel(channel, err))?;
    Ok((release.name, release.version))
}

fn validate_retained(channel: &str, state: &ChannelState) -> Result<(), SkillBundleError> {
    let mut seen = BTreeSet::new();
    for entry in &state.retained {
        split_key(channel, &entry.release)?;
        if !seen.insert(entry.release.as_str()) || !is_lower_hex(&entry.manifest_sha256, 64) {
            return Err(invalid_channel(
                channel,
                format!("duplicate or unanchored retained entry '{}'", entry.release),
            ));
        }
    }
    Ok(())
}

fn validate_revoked(channel: &str, state: &ChannelState) -> Result<(), SkillBundleError> {
    let mut seen = BTreeSet::new();
    for entry in &state.revoked {
        let (name, version) = split_key(channel, &entry.release)?;
        if !seen.insert(entry.release.as_str())
            || !is_revocation_reason(&entry.reason)
            || !state.is_retained(&name, &version)
        {
            return Err(invalid_channel(
                channel,
                format!("malformed or unretained revocation '{}'", entry.release),
            ));
        }
    }
    Ok(())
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
    validate_retained(channel, state)?;
    validate_revoked(channel, state)?;
    for (name, version) in &state.active {
        if !state.is_retained(name, version) {
            return Err(invalid_channel(
                channel,
                format!("active {name}@{version} is not retained"),
            ));
        }
        if state.is_revoked(name, version) {
            return Err(invalid_channel(
                channel,
                format!("active {name}@{version} is revoked"),
            ));
        }
    }
    Ok(())
}

fn read_bounded_file(path: &Path, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut raw = Vec::new();
    file.take(limit + 1).read_to_end(&mut raw)?;
    Ok(Some(raw))
}

fn pairing(channel: &str, state: &ChannelState, bytes: &[u8]) -> ChannelSignature {
    let envelope = match ChannelEnvelope::parse(bytes) {
        Ok(envelope) => envelope,
        Err(err) => {
            return ChannelSignature::Mismatch(format!("signature file is unusable: {err}"));
        }
    };
    if envelope.describes(channel, state) {
        return ChannelSignature::Signed(Box::new(envelope));
    }
    let reason = if envelope.channel.revision == state.revision {
        "signature covers a different channel state".to_string()
    } else {
        format!(
            "signature covers revision {}, channel is at revision {}",
            envelope.channel.revision, state.revision
        )
    };
    ChannelSignature::Mismatch(reason)
}

fn with_prune_hint(channel: &str, err: SkillBundleError) -> SkillBundleError {
    if err.code() != "envelope_too_large" {
        return err;
    }
    SkillBundleError::rejected(
        "envelope_too_large",
        format!(
            "The signed state of channel '{channel}' would exceed the 64 KiB envelope limit; nothing was written. Run `desk-skills channel prune --channel {channel} --keep-latest <K>` to drop old retained releases first ({err})"
        ),
    )
}

fn already_revoked(name: &str, version: &str, channel: &str) -> SkillBundleError {
    SkillBundleError::rejected(
        "already_revoked",
        format!("{name}@{version} is already revoked on channel '{channel}'"),
    )
}

fn release_revoked(name: &str, version: &str, channel: &str) -> SkillBundleError {
    SkillBundleError::rejected(
        "release_revoked",
        format!("{name}@{version} is revoked on channel '{channel}' and cannot be activated"),
    )
}

impl SkillStore {
    fn channel_file(&self, channel: &str) -> PathBuf {
        self.channels_dir().join(format!("{channel}.json"))
    }

    fn channel_signature_file(&self, channel: &str) -> PathBuf {
        self.channels_dir().join(format!("{channel}.sig.json"))
    }

    /// Reads a channel pointer file; a channel that was never written is empty at revision 0.
    pub fn read_channel(&self, channel: &str) -> Result<ChannelState, SkillBundleError> {
        validate_channel_name(channel)?;
        let Some(raw) = read_bounded_file(&self.channel_file(channel), MAX_CHANNEL_BYTES)? else {
            return Ok(ChannelState::empty());
        };
        if raw.len() as u64 > MAX_CHANNEL_BYTES {
            return Err(invalid_channel(channel, "channel file is too large"));
        }
        let state: ChannelState =
            serde_json::from_slice(&raw).map_err(|err| invalid_channel(channel, err))?;
        validate_state(channel, &state)?;
        Ok(state)
    }

    fn read_pair_once(&self, channel: &str) -> Result<ChannelView, SkillBundleError> {
        let state = self.read_channel(channel)?;
        let path = self.channel_signature_file(channel);
        let signature = match read_bounded_file(&path, MAX_ENVELOPE_BYTES as u64)? {
            None => ChannelSignature::Unsigned,
            Some(bytes) => pairing(channel, &state, &bytes),
        };
        Ok(ChannelView { state, signature })
    }

    /// Reads a channel and its signature; a signature whose signed state differs from the channel is `Mismatch`, never valid.
    pub fn read_channel_view(&self, channel: &str) -> Result<ChannelView, SkillBundleError> {
        let mut view = self.read_pair_once(channel)?;
        for _ in 1..MAX_PAIR_READS {
            if !matches!(view.signature, ChannelSignature::Mismatch(_)) {
                break;
            }
            view = self.read_pair_once(channel)?;
        }
        Ok(view)
    }

    /// Verifies the stored channel signature against trusted keys and returns the envelope.
    pub fn verify_channel_signature(
        &self,
        channel: &str,
        keys: &[VerifyingKey],
    ) -> Result<ChannelEnvelope, SkillBundleError> {
        match self.read_channel_view(channel)?.signature {
            ChannelSignature::Signed(envelope) => {
                envelope.verify(keys)?;
                Ok(*envelope)
            }
            ChannelSignature::Unsigned => Err(SkillBundleError::rejected(
                "unsigned_channel",
                format!("Channel '{channel}' has no signature"),
            )),
            ChannelSignature::Mismatch(reason) => Err(SkillBundleError::rejected(
                "signature_mismatch",
                format!("Channel '{channel}' signature does not match the channel: {reason}"),
            )),
        }
    }

    /// Activates `name@version` on a channel if the channel is still at `expect_revision`.
    pub fn set_channel(
        &self,
        channel: &str,
        name: &str,
        version: &str,
        expect_revision: u64,
    ) -> Result<ChannelState, SkillBundleError> {
        let release = ReleaseRef {
            name: name.to_string(),
            version: version.to_string(),
        };
        self.set_channel_releases(channel, &[release], expect_revision, None)
    }

    /// Activates several releases in one revision: all of them or none, optionally signing the new state.
    pub fn set_channel_releases(
        &self,
        channel: &str,
        releases: &[ReleaseRef],
        expect_revision: u64,
        signer: Option<&SigningKey>,
    ) -> Result<ChannelState, SkillBundleError> {
        validate_channel_name(channel)?;
        if releases.is_empty() {
            return Err(SkillBundleError::rejected(
                "no_releases",
                "Name at least one release to activate",
            ));
        }
        let mut names = BTreeSet::new();
        let mut loaded = Vec::with_capacity(releases.len());
        for release in releases {
            if !names.insert(release.name.as_str()) {
                return Err(SkillBundleError::rejected(
                    "duplicate_skill",
                    format!(
                        "Skill '{}' is named twice in one channel update",
                        release.name
                    ),
                ));
            }
            loaded.push((release, self.load_intact(release)?));
        }
        self.commit_channel(channel, expect_revision, signer, |next| {
            for (release, manifest) in &loaded {
                activate(channel, next, release, manifest)?;
            }
            Ok(())
        })
    }

    /// Revokes a retained release if the channel is still at `expect_revision`.
    ///
    /// Revoking the active release of a skill leaves that skill inactive unless `replace_with`
    /// names another release of the same skill, which is then activated in the same revision.
    pub fn revoke_release(
        &self,
        channel: &str,
        revocation: &Revocation,
        expect_revision: u64,
        signer: Option<&SigningKey>,
    ) -> Result<ChannelState, SkillBundleError> {
        validate_channel_name(channel)?;
        validate_revocation_reason(&revocation.reason)?;
        let ReleaseRef { name, version } = &revocation.release;
        let replacement = match &revocation.replace_with {
            None => None,
            Some(replace) => {
                if replace.name != *name || replace.version == *version {
                    return Err(SkillBundleError::rejected(
                        "invalid_replacement",
                        format!("--replace-with must be another version of '{name}'"),
                    ));
                }
                Some((replace, self.load_intact(replace)?))
            }
        };
        self.commit_channel(channel, expect_revision, signer, |next| {
            if !next.is_retained(name, version) {
                return Err(SkillBundleError::rejected(
                    "unknown_release",
                    format!("{name}@{version} was never activated on channel '{channel}'"),
                ));
            }
            if next.is_revoked(name, version) {
                return Err(already_revoked(name, version, channel));
            }
            next.revoked.push(RevokedRelease {
                release: retained_key(name, version),
                reason: revocation.reason.clone(),
            });
            let was_active = next.active.get(name).is_some_and(|v| v == version);
            match (was_active, &replacement) {
                (true, Some((replace, manifest))) => activate(channel, next, replace, manifest),
                (true, None) => {
                    next.active.remove(name);
                    Ok(())
                }
                (false, Some(_)) => Err(SkillBundleError::rejected(
                    "invalid_replacement",
                    format!("{name}@{version} is not active, so there is nothing to replace"),
                )),
                (false, None) => Ok(()),
            }
        })
    }

    /// Drops the oldest retained releases of every skill beyond the newest `keep_latest`, if the channel is still at `expect_revision`.
    ///
    /// "Newest" is activation order (the order entries were added to `retained`), not version order.
    /// A dropped release stops resolving by URI, which breaks clients or bots that cached or pinned it.
    /// The active release of a skill is always kept, and so is every revoked release, which does not count
    /// toward `keep_latest`. A dropped release stops being served by URI until `channel set` activates it again.
    pub fn prune_channel(
        &self,
        channel: &str,
        keep_latest: usize,
        expect_revision: u64,
        signer: Option<&SigningKey>,
    ) -> Result<ChannelState, SkillBundleError> {
        validate_channel_name(channel)?;
        if keep_latest == 0 {
            return Err(SkillBundleError::rejected(
                "invalid_keep",
                "--keep-latest must be at least 1",
            ));
        }
        self.commit_channel(channel, expect_revision, signer, |next| {
            let before = next.retained.len();
            let doomed = prunable(next, keep_latest);
            next.retained
                .retain(|entry| !doomed.contains(entry.release.as_str()));
            if next.retained.len() == before {
                return Err(SkillBundleError::rejected(
                    "nothing_to_prune",
                    format!(
                        "Channel '{channel}' has nothing to prune with --keep-latest {keep_latest}"
                    ),
                ));
            }
            Ok(())
        })
    }

    fn load_intact(&self, release: &ReleaseRef) -> Result<LoadedManifest, SkillBundleError> {
        validate_skill_name(&release.name)?;
        validate_version(&release.version)?;
        let loaded = self.load_manifest(&release.name, &release.version)?;
        self.verify_files(Arc::clone(&loaded.manifest), false)?;
        Ok(loaded)
    }

    fn commit_channel(
        &self,
        channel: &str,
        expect_revision: u64,
        signer: Option<&SigningKey>,
        change: impl FnOnce(&mut ChannelState) -> Result<(), SkillBundleError>,
    ) -> Result<ChannelState, SkillBundleError> {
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
        change(&mut next)?;
        next.revision = next.revision.checked_add(1).ok_or_else(|| {
            SkillBundleError::rejected("revision_overflow", "Channel revision cannot grow further")
        })?;
        validate_state(channel, &next)?;
        let signature = signer
            .map(|key| {
                ChannelEnvelope::sign(key, channel, &next)
                    .and_then(|envelope| envelope.to_bytes())
                    .map_err(|err| with_prune_hint(channel, err))
            })
            .transpose()?;
        if let Some(bytes) = signature {
            atomic_write(&self.channel_signature_file(channel), &bytes)?;
        }
        let encoded = serde_json::to_vec_pretty(&next)?;
        atomic_write(&self.channel_file(channel), &encoded)?;
        Ok(next)
    }
}

fn prunable(state: &ChannelState, keep_latest: usize) -> BTreeSet<String> {
    let mut by_skill: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in &state.retained {
        let Some((name, version)) = entry.release.split_once('@') else {
            continue;
        };
        if state.is_revoked(name, version) {
            continue;
        }
        by_skill.entry(name).or_default().push(&entry.release);
    }
    let mut doomed = BTreeSet::new();
    for (name, releases) in by_skill {
        let active = state
            .active
            .get(name)
            .map(|version| retained_key(name, version));
        let excess = releases.len().saturating_sub(keep_latest);
        for release in releases.into_iter().take(excess) {
            if active.as_deref() != Some(release) {
                doomed.insert(release.to_string());
            }
        }
    }
    doomed
}

fn activate(
    channel: &str,
    next: &mut ChannelState,
    release: &ReleaseRef,
    loaded: &LoadedManifest,
) -> Result<(), SkillBundleError> {
    let ReleaseRef { name, version } = release;
    if next.is_revoked(name, version) {
        return Err(release_revoked(name, version, channel));
    }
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
    next.active.insert(name.clone(), version.clone());
    Ok(())
}
