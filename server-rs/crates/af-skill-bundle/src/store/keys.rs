use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use ed25519_compact::{KeyPair, PublicKey, Seed};

use crate::SkillBundleError;
use crate::tree::sha256_lower_hex;

pub const PUBLIC_KEY_PREFIX: &str = "af-skill-key/1 ed25519 ";
pub const PRIVATE_KEY_PREFIX: &str = "af-skill-signing-key/1 ed25519 ";
const KEY_FILE_MAX_BYTES: u64 = 1024;
const KEY_ID_HEX_LEN: usize = 16;

fn invalid_key(reason: impl std::fmt::Display) -> SkillBundleError {
    SkillBundleError::rejected("invalid_key", reason.to_string())
}

fn hex_decode_32(hex: &str) -> Option<[u8; 32]> {
    from_hex(hex)?.try_into().ok()
}

/// Encodes bytes as lowercase hexadecimal.
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Decodes lowercase hexadecimal of any even length, returning `None` for anything else.
pub fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    hex.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// Returns the key id of a public key: the first 16 lowercase hex characters of the SHA-256 of its 32 bytes.
pub fn key_id(public: &[u8; 32]) -> String {
    sha256_lower_hex(public)[..KEY_ID_HEX_LEN].to_string()
}

/// A public Ed25519 key that has passed canonical-encoding and small-order validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyingKey {
    bytes: [u8; 32],
}

impl VerifyingKey {
    /// Validates 32 raw bytes as a canonical, non-small-order Ed25519 public key.
    pub fn from_bytes(bytes: [u8; 32]) -> Result<Self, SkillBundleError> {
        PublicKey::new(bytes)
            .validate()
            .map_err(|err| invalid_key(format!("public key is not usable: {err}")))?;
        Ok(Self { bytes })
    }

    /// Parses `af-skill-key/1 ed25519 <64 lowercase hex>\n` exactly.
    pub fn parse(text: &str) -> Result<Self, SkillBundleError> {
        let hex = text
            .strip_prefix(PUBLIC_KEY_PREFIX)
            .and_then(|rest| rest.strip_suffix('\n'))
            .ok_or_else(|| {
                invalid_key("public key file must be 'af-skill-key/1 ed25519 <hex>\\n'")
            })?;
        let bytes = hex_decode_32(hex)
            .ok_or_else(|| invalid_key("public key must be 64 lowercase hex characters"))?;
        Self::from_bytes(bytes)
    }

    /// Reads and parses a public key file.
    pub fn read(path: &Path) -> Result<Self, SkillBundleError> {
        Self::parse(&read_key_text(fs::File::open(path)?)?)
    }

    /// Returns the raw public key bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }

    /// Returns the key id (first 16 lowercase hex of the SHA-256 of the public key).
    pub fn id(&self) -> String {
        key_id(&self.bytes)
    }

    /// Returns the exact public key file contents.
    pub fn file_contents(&self) -> String {
        format!("{PUBLIC_KEY_PREFIX}{}\n", to_hex(&self.bytes))
    }

    pub(crate) fn verify(&self, message: &[u8], signature: &[u8; 64]) -> bool {
        let signature = ed25519_compact::Signature::new(*signature);
        PublicKey::new(self.bytes)
            .verify(message, &signature)
            .is_ok()
    }
}

/// An Ed25519 signing key held as its 32-byte seed.
pub struct SigningKey {
    seed: [u8; 32],
    pair: KeyPair,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("key_id", &self.verifying_key().id())
            .finish_non_exhaustive()
    }
}

impl SigningKey {
    /// Derives a signing key from a seed; an all-zero seed is refused.
    pub fn from_seed(seed: [u8; 32]) -> Result<Self, SkillBundleError> {
        let pair = KeyPair::try_from_seed(Seed::new(seed))
            .map_err(|_| invalid_key("signing seed must not be all zero"))?;
        Ok(Self { seed, pair })
    }

    /// Parses `af-skill-signing-key/1 ed25519 <64 lowercase hex seed>\n` exactly.
    pub fn parse(text: &str) -> Result<Self, SkillBundleError> {
        let hex = text
            .strip_prefix(PRIVATE_KEY_PREFIX)
            .and_then(|rest| rest.strip_suffix('\n'))
            .ok_or_else(|| {
                invalid_key("signing key file must be 'af-skill-signing-key/1 ed25519 <hex>\\n'")
            })?;
        let seed = hex_decode_32(hex)
            .ok_or_else(|| invalid_key("signing key must be 64 lowercase hex characters"))?;
        Self::from_seed(seed)
    }

    /// Reads a signing key file, refusing one that is not a regular file owned by the current user or that group or others can access.
    pub fn read(path: &Path) -> Result<Self, SkillBundleError> {
        let file = fs::File::open(path)?;
        refuse_shared_access(&file, path)?;
        Self::parse(&read_key_text(file)?)
    }

    /// Returns the matching public key.
    pub fn verifying_key(&self) -> VerifyingKey {
        VerifyingKey {
            bytes: *self.pair.pk,
        }
    }

    /// Returns the exact signing key file contents.
    pub fn file_contents(&self) -> String {
        format!("{PRIVATE_KEY_PREFIX}{}\n", to_hex(&self.seed))
    }

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        *self.pair.sk.sign(message, None)
    }
}

/// Judges the metadata of an opened signing key file: it must be a regular file owned by the effective user that neither group nor others can access.
pub fn check_key_meta(
    is_file: bool,
    owner: u32,
    effective_user: u32,
    mode: u32,
) -> Result<(), String> {
    if !is_file {
        return Err("is not a regular file".to_string());
    }
    if owner != effective_user {
        return Err("is not owned by the current user".to_string());
    }
    if mode & 0o077 != 0 {
        return Err(format!(
            "is accessible by group or others (mode {:o}); chmod 600 it",
            mode & 0o777
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn refuse_shared_access(file: &fs::File, path: &Path) -> Result<(), SkillBundleError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let meta = file.metadata()?;
    check_key_meta(
        meta.is_file(),
        meta.uid(),
        rustix::process::geteuid().as_raw(),
        meta.permissions().mode(),
    )
    .map_err(|reason| invalid_key(format!("signing key file {} {reason}", path.display())))
}

#[cfg(not(unix))]
fn refuse_shared_access(_file: &fs::File, _path: &Path) -> Result<(), SkillBundleError> {
    Ok(())
}

fn read_key_text(file: fs::File) -> Result<String, SkillBundleError> {
    let mut raw = Vec::new();
    file.take(KEY_FILE_MAX_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > KEY_FILE_MAX_BYTES {
        return Err(invalid_key("key file is too large"));
    }
    String::from_utf8(raw).map_err(|_| invalid_key("key file is not UTF-8"))
}

#[cfg(unix)]
fn create_new_file(path: &Path, private: bool) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mode = if private { 0o600 } else { 0o644 };
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

#[cfg(not(unix))]
fn create_new_file(path: &Path, _private: bool) -> std::io::Result<fs::File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

fn write_new_key_file(path: &Path, contents: &str, private: bool) -> Result<(), SkillBundleError> {
    let mut file = create_new_file(path, private).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            invalid_key(format!(
                "{} already exists; refusing to overwrite it",
                path.display()
            ))
        } else {
            SkillBundleError::Io(err)
        }
    })?;
    let written = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all());
    if let Err(err) = written {
        let _ = fs::remove_file(path);
        return Err(err.into());
    }
    Ok(())
}

/// Writes a new signing key file (mode 0600 on Unix) and its public key file; neither may already exist.
pub fn write_key_pair(
    key: &SigningKey,
    private_path: &Path,
    public_path: &Path,
) -> Result<(), SkillBundleError> {
    write_new_key_file(public_path, &key.verifying_key().file_contents(), false)?;
    if let Err(err) = write_new_key_file(private_path, &key.file_contents(), true) {
        let _ = fs::remove_file(public_path);
        return Err(err);
    }
    Ok(())
}
