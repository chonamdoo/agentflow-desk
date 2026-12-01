use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::lock::is_lower_hex;
use crate::store::keys::{SigningKey, VerifyingKey, from_hex, to_hex};
use crate::store::paths::is_revocation_reason;
use crate::store::{ChannelState, ReleaseFileEntry, RetainedRelease, RevokedRelease};

pub const RELEASE_MESSAGE_PREFIX: &str = "af-skill-release/1\n";
pub const CHANNEL_MESSAGE_PREFIX: &str = "af-skill-channel/1\n";
pub const ENVELOPE_SCHEMA: u32 = 1;
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;
const KEY_ID_LEN: usize = 16;
const SIGNATURE_HEX_LEN: usize = 128;

fn reject(code: &'static str, message: impl Into<String>) -> SkillBundleError {
    SkillBundleError::rejected(code, message)
}

fn is_identifier(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_number_part(part: &str) -> bool {
    !part.is_empty()
        && part.bytes().all(|b| b.is_ascii_digit())
        && (part.len() == 1 || !part.starts_with('0'))
}

fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| is_number_part(part))
}

fn is_path(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

fn check_name_version(name: &str, version: &str) -> Result<(), SkillBundleError> {
    if !is_identifier(name) {
        return Err(reject(
            "invalid_signed_field",
            format!("name '{name}' must match [a-z0-9-]{{1,64}}"),
        ));
    }
    if !is_version(version) {
        return Err(reject(
            "invalid_signed_field",
            format!("version '{version}' must be MAJOR.MINOR.PATCH without leading zeros"),
        ));
    }
    Ok(())
}

fn split_release(release: &str) -> Result<(&str, &str), SkillBundleError> {
    let (name, version) = release.split_once('@').ok_or_else(|| {
        reject(
            "invalid_signed_field",
            format!("release '{release}' must be name@version"),
        )
    })?;
    check_name_version(name, version)?;
    Ok((name, version))
}

fn ensure_strictly_ascending<'a>(
    keys: impl Iterator<Item = &'a str>,
    what: &str,
) -> Result<(), SkillBundleError> {
    let mut previous: Option<&str> = None;
    for key in keys {
        if previous.is_some_and(|prev| prev.as_bytes() >= key.as_bytes()) {
            return Err(reject(
                "envelope_not_canonical",
                format!("{what} must be sorted bytewise ascending without duplicates"),
            ));
        }
        previous = Some(key);
    }
    Ok(())
}

/// The manifest part of a release signing envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvelopeManifest {
    pub name: String,
    pub version: String,
    pub files: Vec<ReleaseFileEntry>,
}

/// Returns the exact bytes a release signature covers: `af-skill-release/1\n` plus a compact JSON array.
pub fn release_message(
    name: &str,
    version: &str,
    files: &[ReleaseFileEntry],
) -> Result<Vec<u8>, SkillBundleError> {
    check_name_version(name, version)?;
    ensure_strictly_ascending(files.iter().map(|f| f.path.as_str()), "files")?;
    let mut entries = Vec::with_capacity(files.len());
    for file in files {
        if !is_path(&file.path) {
            return Err(reject(
                "invalid_signed_field",
                format!("path '{}' must match [A-Za-z0-9._/-]+", file.path),
            ));
        }
        if !is_lower_hex(&file.sha256, 64) {
            return Err(reject(
                "invalid_signed_field",
                format!(
                    "sha256 of {} must be 64 lowercase hex characters",
                    file.path
                ),
            ));
        }
        entries.push(format!(
            "[\"{}\",\"{}\",{}]",
            file.path, file.sha256, file.size
        ));
    }
    Ok(format!(
        "{RELEASE_MESSAGE_PREFIX}[\"{name}\",\"{version}\",[{}]]",
        entries.join(",")
    )
    .into_bytes())
}

/// Signed release manifest as stored in `release.sig.json` and served in a skill's `_meta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseEnvelope {
    pub schema: u32,
    pub manifest: EnvelopeManifest,
    pub signer: String,
    pub sig: String,
}

fn check_envelope_header(
    schema: u32,
    signer: &str,
    sig: &str,
) -> Result<[u8; 64], SkillBundleError> {
    if schema != ENVELOPE_SCHEMA {
        return Err(reject(
            "invalid_envelope",
            format!("schema {schema} is not supported"),
        ));
    }
    if !is_lower_hex(signer, KEY_ID_LEN) || !is_lower_hex(sig, SIGNATURE_HEX_LEN) {
        return Err(reject(
            "invalid_envelope",
            "signer must be 16 and sig 128 lowercase hex characters",
        ));
    }
    from_hex(sig)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| reject("invalid_envelope", "sig is not 64 bytes"))
}

fn find_signer<'a>(
    keys: &'a [VerifyingKey],
    signer: &str,
) -> Result<&'a VerifyingKey, SkillBundleError> {
    keys.iter().find(|key| key.id() == signer).ok_or_else(|| {
        reject(
            "unknown_signer",
            format!("signer {signer} is not among the trusted keys"),
        )
    })
}

struct DistinctKeys;

impl<'de> Deserialize<'de> for DistinctKeys {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = DistinctKeys;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON without duplicate object keys")
            }

            fn visit_bool<E>(self, _: bool) -> Result<DistinctKeys, E> {
                Ok(DistinctKeys)
            }

            fn visit_u64<E>(self, _: u64) -> Result<DistinctKeys, E> {
                Ok(DistinctKeys)
            }

            fn visit_i64<E>(self, _: i64) -> Result<DistinctKeys, E> {
                Ok(DistinctKeys)
            }

            fn visit_f64<E>(self, _: f64) -> Result<DistinctKeys, E> {
                Ok(DistinctKeys)
            }

            fn visit_str<E>(self, _: &str) -> Result<DistinctKeys, E> {
                Ok(DistinctKeys)
            }

            fn visit_unit<E>(self) -> Result<DistinctKeys, E> {
                Ok(DistinctKeys)
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<DistinctKeys, A::Error> {
                while seq.next_element::<DistinctKeys>()?.is_some() {}
                Ok(DistinctKeys)
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<DistinctKeys, A::Error> {
                let mut seen = std::collections::BTreeSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key.clone()) {
                        return Err(serde::de::Error::custom(format!("duplicate key {key:?}")));
                    }
                    map.next_value::<DistinctKeys>()?;
                }
                Ok(DistinctKeys)
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

fn parse_envelope<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, SkillBundleError> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err(reject(
            "envelope_too_large",
            format!("envelope exceeds {MAX_ENVELOPE_BYTES} bytes"),
        ));
    }
    if bytes.iter().any(|b| *b == b'\\' || !b.is_ascii()) {
        return Err(reject(
            "invalid_envelope",
            "envelopes are ASCII without escape sequences",
        ));
    }
    serde_json::from_slice::<DistinctKeys>(bytes)
        .map_err(|err| reject("invalid_envelope", err.to_string()))?;
    serde_json::from_slice(bytes).map_err(|err| reject("invalid_envelope", err.to_string()))
}

impl ReleaseEnvelope {
    /// Signs a release manifest; Ed25519 signing is deterministic so the same input yields the same bytes.
    pub fn sign(
        key: &SigningKey,
        name: &str,
        version: &str,
        files: &[ReleaseFileEntry],
    ) -> Result<Self, SkillBundleError> {
        let message = release_message(name, version, files)?;
        let envelope = Self {
            schema: ENVELOPE_SCHEMA,
            manifest: EnvelopeManifest {
                name: name.to_string(),
                version: version.to_string(),
                files: files.to_vec(),
            },
            signer: key.verifying_key().id(),
            sig: to_hex(&key.sign(&message)),
        };
        envelope.to_bytes()?;
        Ok(envelope)
    }

    /// Returns the compact JSON bytes of the envelope, refusing one larger than 64 KiB.
    pub fn to_bytes(&self) -> Result<Vec<u8>, SkillBundleError> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_ENVELOPE_BYTES {
            return Err(reject(
                "envelope_too_large",
                format!(
                    "signed manifest is {} bytes; the limit is {MAX_ENVELOPE_BYTES}",
                    bytes.len()
                ),
            ));
        }
        Ok(bytes)
    }

    /// Parses envelope bytes: at most 64 KiB, exactly the envelope keys, no duplicates.
    pub fn parse(bytes: &[u8]) -> Result<Self, SkillBundleError> {
        let envelope: Self = parse_envelope(bytes)?;
        check_envelope_header(envelope.schema, &envelope.signer, &envelope.sig)?;
        Ok(envelope)
    }

    /// Verifies the signature against the trusted key whose id is `signer`.
    pub fn verify(&self, keys: &[VerifyingKey]) -> Result<(), SkillBundleError> {
        let signature = check_envelope_header(self.schema, &self.signer, &self.sig)?;
        let key = find_signer(keys, &self.signer)?;
        let message = release_message(
            &self.manifest.name,
            &self.manifest.version,
            &self.manifest.files,
        )?;
        if !key.verify(&message, &signature) {
            return Err(reject(
                "bad_signature",
                format!(
                    "signature of {}@{} does not verify",
                    self.manifest.name, self.manifest.version
                ),
            ));
        }
        Ok(())
    }

    /// Returns true when the envelope covers exactly this release's name, version and files.
    pub fn covers(&self, name: &str, version: &str, files: &[ReleaseFileEntry]) -> bool {
        self.manifest.name == name
            && self.manifest.version == version
            && self.manifest.files == files
    }
}

/// The channel state a channel signature covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedChannel {
    pub name: String,
    pub revision: u64,
    pub active: BTreeMap<String, String>,
    pub retained: Vec<RetainedRelease>,
    pub revoked: Vec<RevokedRelease>,
}

impl SignedChannel {
    /// Captures a channel state with its lists in canonical (bytewise ascending) order.
    pub fn from_state(name: &str, state: &ChannelState) -> Self {
        let mut retained = state.retained.clone();
        retained.sort_by(|a, b| a.release.as_bytes().cmp(b.release.as_bytes()));
        let mut revoked = state.revoked.clone();
        revoked.sort_by(|a, b| a.release.as_bytes().cmp(b.release.as_bytes()));
        Self {
            name: name.to_string(),
            revision: state.revision,
            active: state.active.clone(),
            retained,
            revoked,
        }
    }

    /// Returns the exact bytes a channel signature covers: `af-skill-channel/1\n` plus a compact JSON array.
    pub fn message(&self) -> Result<Vec<u8>, SkillBundleError> {
        if !is_identifier(&self.name) {
            return Err(reject(
                "invalid_signed_field",
                format!("channel '{}' must match [a-z0-9-]{{1,64}}", self.name),
            ));
        }
        ensure_strictly_ascending(self.retained.iter().map(|r| r.release.as_str()), "retained")?;
        ensure_strictly_ascending(self.revoked.iter().map(|r| r.release.as_str()), "revoked")?;
        let mut active = Vec::with_capacity(self.active.len());
        for (name, version) in &self.active {
            check_name_version(name, version)?;
            active.push(format!("[\"{name}\",\"{version}\"]"));
        }
        let mut retained = Vec::with_capacity(self.retained.len());
        for entry in &self.retained {
            split_release(&entry.release)?;
            if !is_lower_hex(&entry.manifest_sha256, 64) {
                return Err(reject(
                    "invalid_signed_field",
                    format!(
                        "manifestSha256 of {} must be 64 lowercase hex",
                        entry.release
                    ),
                ));
            }
            retained.push(format!(
                "[\"{}\",\"{}\"]",
                entry.release, entry.manifest_sha256
            ));
        }
        let mut revoked = Vec::with_capacity(self.revoked.len());
        for entry in &self.revoked {
            split_release(&entry.release)?;
            if !is_revocation_reason(&entry.reason) {
                return Err(reject(
                    "invalid_signed_field",
                    format!("reason '{}' must match [a-z0-9_-]{{1,64}}", entry.reason),
                ));
            }
            revoked.push(format!("[\"{}\",\"{}\"]", entry.release, entry.reason));
        }
        Ok(format!(
            "{CHANNEL_MESSAGE_PREFIX}[\"{}\",{},[{}],[{}],[{}]]",
            self.name,
            self.revision,
            active.join(","),
            retained.join(","),
            revoked.join(",")
        )
        .into_bytes())
    }
}

/// Signed channel state as stored in `channels/<channel>.sig.json` and served in `_meta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelEnvelope {
    pub schema: u32,
    pub channel: SignedChannel,
    pub signer: String,
    pub sig: String,
}

impl ChannelEnvelope {
    /// Signs a channel state.
    pub fn sign(
        key: &SigningKey,
        channel: &str,
        state: &ChannelState,
    ) -> Result<Self, SkillBundleError> {
        let signed = SignedChannel::from_state(channel, state);
        let message = signed.message()?;
        let envelope = Self {
            schema: ENVELOPE_SCHEMA,
            channel: signed,
            signer: key.verifying_key().id(),
            sig: to_hex(&key.sign(&message)),
        };
        envelope.to_bytes()?;
        Ok(envelope)
    }

    /// Returns the compact JSON bytes of the envelope, refusing one larger than 64 KiB.
    pub fn to_bytes(&self) -> Result<Vec<u8>, SkillBundleError> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_ENVELOPE_BYTES {
            return Err(reject(
                "envelope_too_large",
                format!(
                    "signed channel is {} bytes; the limit is {MAX_ENVELOPE_BYTES}",
                    bytes.len()
                ),
            ));
        }
        Ok(bytes)
    }

    /// Parses envelope bytes: at most 64 KiB, exactly the envelope keys, no duplicates.
    pub fn parse(bytes: &[u8]) -> Result<Self, SkillBundleError> {
        let envelope: Self = parse_envelope(bytes)?;
        check_envelope_header(envelope.schema, &envelope.signer, &envelope.sig)?;
        Ok(envelope)
    }

    /// Verifies the signature against the trusted key whose id is `signer`.
    pub fn verify(&self, keys: &[VerifyingKey]) -> Result<(), SkillBundleError> {
        let signature = check_envelope_header(self.schema, &self.signer, &self.sig)?;
        let key = find_signer(keys, &self.signer)?;
        if !key.verify(&self.channel.message()?, &signature) {
            return Err(reject(
                "bad_signature",
                format!(
                    "signature of channel '{}' revision {} does not verify",
                    self.channel.name, self.channel.revision
                ),
            ));
        }
        Ok(())
    }

    /// Returns true when the envelope describes exactly this channel state, whatever order the state stores its lists in.
    pub fn describes(&self, channel: &str, state: &ChannelState) -> bool {
        self.channel == SignedChannel::from_state(channel, state)
    }
}
