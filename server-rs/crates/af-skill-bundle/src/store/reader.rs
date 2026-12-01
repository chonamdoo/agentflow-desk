use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::SkillBundleError;
use crate::fs_no_follow::{open_regular_no_follow, read_bounded};
use crate::lock::is_lower_hex;
use crate::store::intake::is_text_content;
use crate::store::paths::{validate_rel_path, validate_skill_name, validate_version};
use crate::store::safe_fs::FileStamp;
use crate::store::{
    CachedFile, CachedManifest, MAX_FILES, MAX_TOTAL_BYTES, ReleaseFileEntry, ReleaseManifest,
    SKILL_MD, STORE_SCHEMA, SkillStore,
};
use crate::tree::sha256_lower_hex;

const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

/// A release whose every file matched `release.json` when it was read.
#[derive(Debug, Clone)]
pub struct VerifiedRelease {
    pub manifest: Arc<ReleaseManifest>,
    pub skill_md: Vec<u8>,
    pub binary_paths: BTreeSet<String>,
}

fn invalid_release(name: &str, version: &str, reason: impl std::fmt::Display) -> SkillBundleError {
    SkillBundleError::rejected(
        "invalid_release",
        format!("Release {name}@{version} is invalid: {reason}"),
    )
}

fn integrity(name: &str, version: &str, path: &str, reason: &str) -> SkillBundleError {
    SkillBundleError::rejected(
        "integrity_mismatch",
        format!("Release {name}@{version} file {path} failed verification: {reason}"),
    )
}

fn validate_manifest(
    manifest: &ReleaseManifest,
    name: &str,
    version: &str,
) -> Result<(), SkillBundleError> {
    if manifest.schema != STORE_SCHEMA {
        return Err(invalid_release(name, version, "unsupported schema"));
    }
    if manifest.name != name || manifest.version != version {
        return Err(invalid_release(
            name,
            version,
            "release.json names a different release",
        ));
    }
    if manifest.files.is_empty() || manifest.files.len() > MAX_FILES {
        return Err(invalid_release(name, version, "file count out of range"));
    }
    let mut total = 0u64;
    let mut previous: Option<&str> = None;
    for file in &manifest.files {
        validate_rel_path(&file.path).map_err(|err| invalid_release(name, version, err))?;
        if previous.is_some_and(|prev| prev >= file.path.as_str()) {
            return Err(invalid_release(
                name,
                version,
                "files are not sorted and unique",
            ));
        }
        previous = Some(&file.path);
        if !is_lower_hex(&file.sha256, 64) {
            return Err(invalid_release(name, version, "malformed sha256"));
        }
        total = total.saturating_add(file.size);
    }
    if total > MAX_TOTAL_BYTES || manifest.file(SKILL_MD).is_none() {
        return Err(invalid_release(
            name,
            version,
            "missing SKILL.md or oversized release",
        ));
    }
    Ok(())
}

/// A parsed `release.json` together with the SHA-256 of its exact bytes.
#[derive(Debug, Clone)]
pub struct LoadedManifest {
    pub manifest: Arc<ReleaseManifest>,
    pub sha256: String,
}

impl SkillStore {
    /// Loads and validates `release.json`, reusing the cached copy while its file stamp is unchanged and settled.
    pub fn load_manifest(
        &self,
        name: &str,
        version: &str,
    ) -> Result<LoadedManifest, SkillBundleError> {
        validate_skill_name(name)?;
        validate_version(version)?;
        let path = self.release_path(name, version).join("release.json");
        let (file, meta) = match open_regular_no_follow(&path) {
            Ok(opened) => opened,
            Err(SkillBundleError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(SkillBundleError::rejected(
                    "unknown_release",
                    format!("Release {name}@{version} has no release.json"),
                ));
            }
            Err(err) => return Err(err),
        };
        let stamp = FileStamp::of(&meta);
        let key = (name.to_string(), version.to_string());
        if stamp.is_settled(self.clock.now())
            && let Ok(cache) = self.cache.lock()
            && let Some(hit) = cache.manifests.get(&key)
            && hit.stamp == stamp
        {
            return Ok(LoadedManifest {
                manifest: Arc::clone(&hit.manifest),
                sha256: hit.sha256.clone(),
            });
        }
        let raw = read_bounded(file, MAX_MANIFEST_BYTES, &path)
            .map_err(|err| invalid_release(name, version, err))?;
        self.hashed_bytes
            .fetch_add(raw.len() as u64, Ordering::Relaxed);
        let sha256 = sha256_lower_hex(&raw);
        let manifest: ReleaseManifest =
            serde_json::from_slice(&raw).map_err(|err| invalid_release(name, version, err))?;
        validate_manifest(&manifest, name, version)?;
        let manifest = Arc::new(manifest);
        if stamp.is_settled(self.clock.now())
            && let Ok(mut cache) = self.cache.lock()
        {
            cache.manifests.insert(
                key,
                CachedManifest {
                    stamp,
                    sha256: sha256.clone(),
                    manifest: Arc::clone(&manifest),
                },
            );
        }
        Ok(LoadedManifest { manifest, sha256 })
    }

    /// Loads a release manifest without checking it against a channel digest.
    pub fn manifest(
        &self,
        name: &str,
        version: &str,
    ) -> Result<Arc<ReleaseManifest>, SkillBundleError> {
        Ok(self.load_manifest(name, version)?.manifest)
    }

    /// Loads a release manifest and refuses it unless its bytes hash to the digest the channel recorded.
    pub fn anchored_manifest(
        &self,
        name: &str,
        version: &str,
        anchor: &str,
    ) -> Result<Arc<ReleaseManifest>, SkillBundleError> {
        let loaded = self.load_manifest(name, version)?;
        if loaded.sha256 != anchor {
            return Err(integrity(
                name,
                version,
                "release.json",
                "digest differs from the one recorded when the release was published",
            ));
        }
        Ok(loaded.manifest)
    }

    fn file_path(
        &self,
        manifest: &ReleaseManifest,
        entry: &ReleaseFileEntry,
    ) -> std::path::PathBuf {
        self.release_path(&manifest.name, &manifest.version)
            .join("files")
            .join(&entry.path)
    }

    fn cache_key(manifest: &ReleaseManifest, entry: &ReleaseFileEntry) -> (String, String, String) {
        (
            manifest.name.clone(),
            manifest.version.clone(),
            entry.path.clone(),
        )
    }

    fn read_and_hash(
        &self,
        manifest: &ReleaseManifest,
        entry: &ReleaseFileEntry,
    ) -> Result<Vec<u8>, SkillBundleError> {
        let mismatch =
            |reason: &str| integrity(&manifest.name, &manifest.version, &entry.path, reason);
        let path = self.file_path(manifest, entry);
        let (file, meta) = open_regular_no_follow(&path)
            .map_err(|_| mismatch("missing, a symlink, or not a regular file"))?;
        let stamp = FileStamp::of(&meta);
        if stamp.len != entry.size {
            return Err(mismatch("size differs"));
        }
        let bytes = read_bounded(file, entry.size, &path).map_err(|_| mismatch("size differs"))?;
        if bytes.len() as u64 != entry.size {
            return Err(mismatch("size differs"));
        }
        self.hashed_bytes.fetch_add(entry.size, Ordering::Relaxed);
        if sha256_lower_hex(&bytes) != entry.sha256 {
            return Err(mismatch("sha256 differs"));
        }
        if stamp.is_settled(self.clock.now())
            && let Ok(mut cache) = self.cache.lock()
        {
            cache.files.insert(
                Self::cache_key(manifest, entry),
                CachedFile {
                    stamp,
                    sha256: entry.sha256.clone(),
                    binary: !is_text_content(&bytes),
                },
            );
        }
        Ok(bytes)
    }

    fn cached_binary_flag(
        &self,
        manifest: &ReleaseManifest,
        entry: &ReleaseFileEntry,
    ) -> Option<bool> {
        let (file, meta) = open_regular_no_follow(&self.file_path(manifest, entry)).ok()?;
        drop(file);
        let stamp = FileStamp::of(&meta);
        let cache = self.cache.lock().ok()?;
        let hit = cache.files.get(&Self::cache_key(manifest, entry))?;
        (hit.stamp == stamp && hit.sha256 == entry.sha256 && stamp.len == entry.size)
            .then_some(hit.binary)
    }

    /// Reads one file of a release and returns its bytes only when every byte read hashes to `release.json`.
    pub fn read_verified_file(
        &self,
        manifest: &ReleaseManifest,
        rel_path: &str,
    ) -> Result<Vec<u8>, SkillBundleError> {
        let entry = manifest.file(rel_path).ok_or_else(|| {
            SkillBundleError::rejected(
                "unknown_file",
                format!(
                    "Release {}@{} has no file {rel_path}",
                    manifest.name, manifest.version
                ),
            )
        })?;
        self.read_and_hash(manifest, entry)
    }

    pub(crate) fn verify_files(
        &self,
        manifest: Arc<ReleaseManifest>,
        trust_cache: bool,
    ) -> Result<VerifiedRelease, SkillBundleError> {
        let mut skill_md = Vec::new();
        let mut binary_paths = BTreeSet::new();
        for entry in &manifest.files {
            let cached = if trust_cache && entry.path != SKILL_MD {
                self.cached_binary_flag(&manifest, entry)
            } else {
                None
            };
            let binary = match cached {
                Some(binary) => binary,
                None => {
                    let bytes = self.read_and_hash(&manifest, entry)?;
                    let binary = !is_text_content(&bytes);
                    if entry.path == SKILL_MD {
                        skill_md = bytes;
                    }
                    binary
                }
            };
            if binary {
                binary_paths.insert(entry.path.clone());
            }
        }
        Ok(VerifiedRelease {
            manifest,
            skill_md,
            binary_paths,
        })
    }

    /// Hashes every file of a release against `release.json`, ignoring any cached verification.
    pub fn verify_release(
        &self,
        name: &str,
        version: &str,
    ) -> Result<VerifiedRelease, SkillBundleError> {
        self.verify_files(self.manifest(name, version)?, false)
    }

    /// Verifies a release against the channel-recorded manifest digest, trusting settled cached file stamps.
    ///
    /// `SKILL.md` is always read and hashed in full; other files are re-hashed only when their
    /// (dev, ino, len, mtime, ctime) stamp differs from the one recorded after a full hash.
    pub fn verify_release_anchored(
        &self,
        name: &str,
        version: &str,
        anchor: &str,
    ) -> Result<VerifiedRelease, SkillBundleError> {
        self.verify_files(self.anchored_manifest(name, version, anchor)?, true)
    }
}
