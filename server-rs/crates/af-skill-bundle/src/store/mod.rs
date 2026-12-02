pub mod channel;
pub mod frontmatter;
mod fsio;
pub(crate) mod gate;
pub mod intake;
pub mod keys;
pub mod manifest_yaml;
pub mod paths;
pub mod reader;
pub mod release_sig;
mod safe_fs;
pub mod signing;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;

pub const STORE_SCHEMA: u32 = 1;
pub const CHANNEL_SCHEMA: u32 = 2;
pub const SKILL_MD: &str = "SKILL.md";
pub const MAX_FILES: usize = 512;
pub const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TEXT_FILE_BYTES: u64 = 100_000;
pub const MAX_TEXT_TOTAL_BYTES: u64 = 400_000;
pub const MAX_TEXT_COMPANIONS: usize = 64;
pub const MAX_INJECTED_BYTES: u64 = 32 * 1024;
pub const MANIFEST_YAML: &str = "manifest.yaml";
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
pub const MAX_FRONTMATTER_BYTES: usize = 16 * 1024;

/// One file of an immutable release as recorded in `release.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseFileEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// Contents of `releases/<name>/<version>/release.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    pub schema: u32,
    pub name: String,
    pub version: String,
    pub files: Vec<ReleaseFileEntry>,
    #[serde(default)]
    pub provenance: BTreeMap<String, String>,
}

impl ReleaseManifest {
    /// Returns the entry recorded for a relative path.
    pub fn file(&self, rel_path: &str) -> Option<&ReleaseFileEntry> {
        self.files.iter().find(|file| file.path == rel_path)
    }

    /// Returns true when both manifests describe the same file set with the same hashes and sizes.
    pub fn same_files_as(&self, other: &Self) -> bool {
        self.files == other.files
    }
}

/// Contents of `channels/<channel>.json`.
/// One version ever activated on a channel, with the digest of its `release.json` at that moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RetainedRelease {
    pub release: String,
    pub manifest_sha256: String,
}

/// One release withdrawn from a channel for good, with the reason code recorded at revocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokedRelease {
    pub release: String,
    pub reason: String,
}

/// Contents of `channels/<channel>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelState {
    pub schema: u32,
    pub revision: u64,
    pub active: BTreeMap<String, String>,
    pub retained: Vec<RetainedRelease>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked: Vec<RevokedRelease>,
}

impl ChannelState {
    /// Returns the state of a channel that has never been written.
    pub fn empty() -> Self {
        Self {
            schema: CHANNEL_SCHEMA,
            revision: 0,
            active: BTreeMap::new(),
            retained: Vec::new(),
            revoked: Vec::new(),
        }
    }

    /// Returns the retained entry for `name@version`, if it was ever activated on this channel.
    pub fn retained_entry(&self, name: &str, version: &str) -> Option<&RetainedRelease> {
        let key = retained_key(name, version);
        self.retained.iter().find(|entry| entry.release == key)
    }

    /// Returns true when `name@version` was ever activated on this channel.
    pub fn is_retained(&self, name: &str, version: &str) -> bool {
        self.retained_entry(name, version).is_some()
    }

    /// Returns the revocation recorded for `name@version`, if any.
    pub fn revoked_entry(&self, name: &str, version: &str) -> Option<&RevokedRelease> {
        let key = retained_key(name, version);
        self.revoked.iter().find(|entry| entry.release == key)
    }

    /// Returns true when `name@version` was revoked on this channel and must never be served.
    pub fn is_revoked(&self, name: &str, version: &str) -> bool {
        self.revoked_entry(name, version).is_some()
    }
}

/// Formats the `name@version` key used in the `retained` list.
pub fn retained_key(name: &str, version: &str) -> String {
    format!("{name}@{version}")
}

#[derive(Debug, Clone)]
pub(crate) struct CachedManifest {
    pub(crate) stamp: safe_fs::FileStamp,
    pub(crate) sha256: String,
    pub(crate) manifest: Arc<ReleaseManifest>,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedFile {
    pub(crate) stamp: safe_fs::FileStamp,
    pub(crate) sha256: String,
    pub(crate) binary: bool,
}

#[derive(Debug, Default)]
pub(crate) struct VerificationCache {
    pub(crate) manifests: BTreeMap<(String, String), CachedManifest>,
    pub(crate) files: BTreeMap<(String, String, String), CachedFile>,
}

pub(crate) type SharedCache = Arc<Mutex<VerificationCache>>;

#[derive(Clone)]
pub(crate) struct Clock(Arc<dyn Fn() -> SystemTime + Send + Sync>);

impl Clock {
    fn system() -> Self {
        Self(Arc::new(SystemTime::now))
    }

    pub(crate) fn now(&self) -> SystemTime {
        (self.0)()
    }
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clock")
    }
}

/// File-based immutable release store with channel pointers.
#[derive(Debug, Clone)]
pub struct SkillStore {
    root: PathBuf,
    cache: SharedCache,
    hashed_bytes: Arc<AtomicU64>,
    clock: Clock,
}

impl SkillStore {
    /// Opens an existing store directory.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, SkillBundleError> {
        let root = root.into();
        let meta = std::fs::metadata(&root).map_err(|err| {
            SkillBundleError::rejected(
                "store_unavailable",
                format!("Store directory {} is unusable: {err}", root.display()),
            )
        })?;
        if !meta.is_dir() {
            return Err(SkillBundleError::rejected(
                "store_unavailable",
                format!("Store path {} is not a directory", root.display()),
            ));
        }
        Ok(Self::at(root))
    }

    /// Returns a handle to a store directory without touching the disk; the first write creates it.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::at(root.into())
    }

    fn at(root: PathBuf) -> Self {
        Self {
            root,
            cache: SharedCache::default(),
            hashed_bytes: Arc::default(),
            clock: Clock::system(),
        }
    }

    /// Replaces the clock that decides when a file has been unchanged long enough to trust a cached verification.
    pub fn with_clock(mut self, now: impl Fn() -> SystemTime + Send + Sync + 'static) -> Self {
        self.clock = Clock(Arc::new(now));
        self
    }

    /// Returns the store root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the directory that holds one release (`files/` and `release.json`).
    pub fn release_path(&self, name: &str, version: &str) -> PathBuf {
        self.root.join("releases").join(name).join(version)
    }

    /// Returns how many bytes this handle (and its clones) have hashed, for diagnostics.
    pub fn hashed_bytes(&self) -> u64 {
        self.hashed_bytes.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn channels_dir(&self) -> PathBuf {
        self.root.join("channels")
    }
}
