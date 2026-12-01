use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use crate::SkillBundleError;
use crate::fs_no_follow::{open_regular_no_follow, read_bounded};
use crate::store::fsio::{make_read_only, sync_dir, unique_suffix, write_new_synced};
use crate::store::keys::{SigningKey, VerifyingKey};
use crate::store::signing::{MAX_ENVELOPE_BYTES, ReleaseEnvelope};
use crate::store::{ReleaseManifest, SkillStore};

pub const RELEASE_SIG_FILE: &str = "release.sig.json";

/// Result of signing a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignOutcome {
    Created(ReleaseEnvelope),
    AlreadySigned(ReleaseEnvelope),
}

impl SignOutcome {
    /// Returns the envelope now stored for the release.
    pub fn envelope(&self) -> &ReleaseEnvelope {
        match self {
            Self::Created(envelope) | Self::AlreadySigned(envelope) => envelope,
        }
    }
}

fn signature_error(
    code: &'static str,
    name: &str,
    version: &str,
    reason: &str,
) -> SkillBundleError {
    SkillBundleError::rejected(
        code,
        format!("Release {name}@{version} signature: {reason}"),
    )
}

impl SkillStore {
    /// Returns the path of a release's `release.sig.json`.
    pub fn release_signature_path(&self, name: &str, version: &str) -> PathBuf {
        self.release_path(name, version).join(RELEASE_SIG_FILE)
    }

    fn read_signature_bytes(
        &self,
        name: &str,
        version: &str,
    ) -> Result<Option<Vec<u8>>, SkillBundleError> {
        let path = self.release_signature_path(name, version);
        let (file, _) = match open_regular_no_follow(&path) {
            Ok(opened) => opened,
            Err(SkillBundleError::Io(err)) if err.kind() == ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(err) => {
                return Err(signature_error(
                    "invalid_signature_file",
                    name,
                    version,
                    &err.to_string(),
                ));
            }
        };
        read_bounded(file, MAX_ENVELOPE_BYTES as u64, &path)
            .map(Some)
            .map_err(|err| {
                signature_error("invalid_signature_file", name, version, &err.to_string())
            })
    }

    /// Returns the signature envelope stored for a release, if any, after checking it covers exactly that release.
    pub fn read_release_signature(
        &self,
        manifest: &ReleaseManifest,
    ) -> Result<Option<ReleaseEnvelope>, SkillBundleError> {
        let (name, version) = (manifest.name.as_str(), manifest.version.as_str());
        let Some(bytes) = self.read_signature_bytes(name, version)? else {
            return Ok(None);
        };
        let envelope = ReleaseEnvelope::parse(&bytes).map_err(|err| {
            signature_error("invalid_signature_file", name, version, &err.to_string())
        })?;
        if !envelope.covers(name, version, &manifest.files) {
            return Err(signature_error(
                "signature_mismatch",
                name,
                version,
                "it covers different bytes than release.json",
            ));
        }
        Ok(Some(envelope))
    }

    /// Signs a release after verifying its bytes; an identical re-sign is a no-op and a different signature is refused.
    pub fn sign_release(
        &self,
        name: &str,
        version: &str,
        key: &SigningKey,
    ) -> Result<SignOutcome, SkillBundleError> {
        let verified = self.verify_release(name, version)?;
        let envelope = ReleaseEnvelope::sign(key, name, version, &verified.manifest.files)?;
        let bytes = envelope.to_bytes()?;
        let target = self.release_signature_path(name, version);
        let dir = self.release_path(name, version);
        let tmp = dir.join(format!(".{RELEASE_SIG_FILE}.tmp-{}", unique_suffix()));
        let linked = write_new_synced(&tmp, &bytes)
            .and_then(|()| make_read_only(&tmp))
            .and_then(|()| fs::hard_link(&tmp, &target));
        let _ = fs::remove_file(&tmp);
        match linked {
            Ok(()) => {
                sync_dir(&dir)?;
                Ok(SignOutcome::Created(envelope))
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                let existing = self.read_signature_bytes(name, version)?;
                if existing.as_deref() == Some(bytes.as_slice()) {
                    return Ok(SignOutcome::AlreadySigned(envelope));
                }
                Err(signature_error(
                    "signature_conflict",
                    name,
                    version,
                    "a different signature already exists and signatures are write-once",
                ))
            }
            Err(err) => Err(err.into()),
        }
    }

    /// Verifies a release's stored signature against trusted keys and returns the envelope.
    pub fn verify_release_signature(
        &self,
        name: &str,
        version: &str,
        keys: &[VerifyingKey],
    ) -> Result<ReleaseEnvelope, SkillBundleError> {
        let manifest = self.manifest(name, version)?;
        let envelope = self.read_release_signature(&manifest)?.ok_or_else(|| {
            signature_error(
                "unsigned_release",
                name,
                version,
                "release.sig.json is missing",
            )
        })?;
        envelope.verify(keys)?;
        Ok(envelope)
    }
}
