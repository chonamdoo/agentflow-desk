pub mod channel;
pub mod frontmatter;
mod fsio;
pub mod intake;
pub mod paths;
pub mod reader;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;

pub const STORE_SCHEMA: u32 = 1;
pub const SKILL_MD: &str = "SKILL.md";
pub const MAX_FILES: usize = 512;
pub const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TEXT_FILE_BYTES: u64 = 100_000;
pub const MAX_TEXT_TOTAL_BYTES: u64 = 400_000;
pub const MAX_DESCRIPTION_CHARS: usize = 1024;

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelState {
    pub schema: u32,
    pub revision: u64,
    pub active: BTreeMap<String, String>,
    pub retained: Vec<String>,
}

impl ChannelState {
    /// Returns the state of a channel that has never been written.
    pub fn empty() -> Self {
        Self {
            schema: STORE_SCHEMA,
            revision: 0,
            active: BTreeMap::new(),
            retained: Vec::new(),
        }
    }

    /// Returns true when `name@version` was ever activated on this channel.
    pub fn is_retained(&self, name: &str, version: &str) -> bool {
        let key = retained_key(name, version);
        self.retained.contains(&key)
    }
}

/// Formats the `name@version` key used in the `retained` list.
pub fn retained_key(name: &str, version: &str) -> String {
    format!("{name}@{version}")
}

#[derive(Debug, Clone)]
pub(crate) struct CachedManifest {
    pub(crate) len: u64,
    pub(crate) modified: Option<SystemTime>,
    pub(crate) manifest: Arc<ReleaseManifest>,
}

pub(crate) type ManifestCache = Arc<Mutex<BTreeMap<(String, String), CachedManifest>>>;

/// File-based immutable release store with channel pointers.
#[derive(Debug, Clone)]
pub struct SkillStore {
    root: PathBuf,
    manifests: ManifestCache,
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
            manifests: ManifestCache::default(),
        }
    }

    /// Returns the store root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the directory that holds one release (`files/` and `release.json`).
    pub fn release_path(&self, name: &str, version: &str) -> PathBuf {
        self.root.join("releases").join(name).join(version)
    }

    pub(crate) fn channels_dir(&self) -> PathBuf {
        self.root.join("channels")
    }
}
