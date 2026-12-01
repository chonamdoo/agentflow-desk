use std::collections::{BTreeMap, BTreeSet};

use af_skill_bundle::store::signing::{ChannelEnvelope, ReleaseEnvelope};
use af_skill_bundle::store::{MAX_FILES, MAX_TOTAL_BYTES, ReleaseFileEntry};
use af_skill_bundle::tree::sha256_lower_hex;

use crate::anchors::TrustAnchors;
use crate::client::{ListSnapshot, SkillEntry};
use crate::error::SyncError;

#[derive(Debug, Clone)]
pub struct VerifiedChannel {
    pub revision: u64,
    pub state_digest: String,
    pub signer: String,
    pub active: BTreeMap<String, String>,
    pub revoked: BTreeSet<String>,
    pub retained: BTreeSet<String>,
}

pub fn verify_channel(
    snapshot: &ListSnapshot,
    anchors: &TrustAnchors,
    channel: &str,
) -> Result<VerifiedChannel, SyncError> {
    if snapshot.signature_status != "signed" {
        return Err(SyncError::rejected(
            "channel_unsigned",
            format!(
                "the channel signature status is \"{}\", not \"signed\"",
                snapshot.signature_status
            ),
        ));
    }
    let raw = snapshot
        .channel
        .as_ref()
        .ok_or_else(|| SyncError::rejected("channel_unsigned", "the signed channel is missing"))?;
    let bytes = serde_json::to_vec(raw)
        .map_err(|err| SyncError::rejected("channel_invalid", err.to_string()))?;
    let envelope = ChannelEnvelope::parse(&bytes)
        .map_err(|err| SyncError::rejected(err.code(), err.to_string()))?;
    envelope
        .verify(anchors.keys())
        .map_err(|err| SyncError::rejected(err.code(), err.to_string()))?;
    if envelope.channel.name != channel {
        return Err(SyncError::rejected(
            "channel_mismatch",
            format!(
                "the signed channel is \"{}\", not \"{channel}\"",
                envelope.channel.name
            ),
        ));
    }
    if envelope.channel.revision != snapshot.revision {
        return Err(SyncError::rejected(
            "channel_mismatch",
            format!(
                "the signed revision {} differs from the served revision {}",
                envelope.channel.revision, snapshot.revision
            ),
        ));
    }
    let message = envelope
        .channel
        .message()
        .map_err(|err| SyncError::rejected(err.code(), err.to_string()))?;
    Ok(VerifiedChannel {
        revision: envelope.channel.revision,
        state_digest: sha256_lower_hex(&message),
        signer: envelope.signer.clone(),
        active: envelope.channel.active.clone(),
        revoked: envelope
            .channel
            .revoked
            .iter()
            .map(|entry| entry.release.clone())
            .collect(),
        retained: envelope
            .channel
            .retained
            .iter()
            .map(|entry| entry.release.clone())
            .collect(),
    })
}

#[derive(Debug, Clone)]
pub struct VerifiedRelease {
    pub envelope: ReleaseEnvelope,
    pub envelope_bytes: Vec<u8>,
}

pub fn verify_release_envelope(
    entry: &SkillEntry,
    name: &str,
    version: &str,
    anchors: &TrustAnchors,
) -> Result<VerifiedRelease, SyncError> {
    let raw = entry.release.as_ref().ok_or_else(|| {
        SyncError::rejected("release_unsigned", "the release carries no signature")
    })?;
    let bytes = serde_json::to_vec(raw)
        .map_err(|err| SyncError::rejected("release_invalid", err.to_string()))?;
    let envelope = ReleaseEnvelope::parse(&bytes)
        .map_err(|err| SyncError::rejected(err.code(), err.to_string()))?;
    envelope
        .verify(anchors.keys())
        .map_err(|err| SyncError::rejected(err.code(), err.to_string()))?;
    if envelope.manifest.name != name || envelope.manifest.version != version {
        return Err(SyncError::rejected(
            "release_mismatch",
            format!(
                "the signature covers {}@{}, not {name}@{version}",
                envelope.manifest.name, envelope.manifest.version
            ),
        ));
    }
    let envelope_bytes = envelope
        .to_bytes()
        .map_err(|err| SyncError::rejected(err.code(), err.to_string()))?;
    Ok(VerifiedRelease {
        envelope,
        envelope_bytes,
    })
}

pub fn check_manifest_limits(files: &[ReleaseFileEntry]) -> Result<(), SyncError> {
    let total: u64 = files.iter().map(|file| file.size).sum();
    if files.is_empty() || files.len() > MAX_FILES || total > MAX_TOTAL_BYTES {
        return Err(SyncError::rejected(
            "release_budget",
            format!("the release has {} files and {total} bytes", files.len()),
        ));
    }
    Ok(())
}

pub fn check_files_match_manifest(
    entry: &SkillEntry,
    files: &[ReleaseFileEntry],
) -> Result<(), SyncError> {
    let mut served = BTreeMap::new();
    for resource in &entry.resources {
        let rel = entry.rel_path(resource)?;
        if served
            .insert(rel.to_string(), (resource.sha256.as_str(), resource.size))
            .is_some()
        {
            return Err(SyncError::rejected(
                "manifest_mismatch",
                format!("the server lists {rel} twice"),
            ));
        }
    }
    let signed: BTreeMap<&str, (&str, u64)> = files
        .iter()
        .map(|file| (file.path.as_str(), (file.sha256.as_str(), file.size)))
        .collect();
    let served_view: BTreeMap<&str, (&str, u64)> = served
        .iter()
        .map(|(rel, value)| (rel.as_str(), *value))
        .collect();
    if served_view != signed {
        return Err(SyncError::rejected(
            "manifest_mismatch",
            "the files the server lists differ from the signed manifest",
        ));
    }
    Ok(())
}

pub fn check_bytes(rel: &str, bytes: &[u8], file: &ReleaseFileEntry) -> Result<(), SyncError> {
    if bytes.len() as u64 != file.size {
        return Err(SyncError::rejected(
            "size_mismatch",
            format!(
                "{rel} is {} bytes, the signed size is {}",
                bytes.len(),
                file.size
            ),
        ));
    }
    if sha256_lower_hex(bytes) != file.sha256 {
        return Err(SyncError::rejected(
            "digest_mismatch",
            format!("{rel} does not match its signed sha256"),
        ));
    }
    Ok(())
}
