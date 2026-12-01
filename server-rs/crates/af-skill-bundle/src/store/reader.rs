use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use crate::SkillBundleError;
use crate::lock::is_lower_hex;
use crate::store::intake::is_text_content;
use crate::store::paths::{validate_rel_path, validate_skill_name, validate_version};
use crate::store::{
    CachedManifest, MAX_FILES, MAX_TOTAL_BYTES, ReleaseManifest, SKILL_MD, STORE_SCHEMA, SkillStore,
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

fn read_exact_regular(path: &Path, size: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() != size {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
    fs::File::open(path)
        .ok()?
        .take(size + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == size).then_some(bytes)
}

impl SkillStore {
    pub(crate) fn read_manifest_uncached(
        &self,
        name: &str,
        version: &str,
    ) -> Result<ReleaseManifest, SkillBundleError> {
        validate_skill_name(name)?;
        validate_version(version)?;
        let path = self.release_path(name, version).join("release.json");
        let file = fs::File::open(&path).map_err(|err| {
            SkillBundleError::rejected(
                "unknown_release",
                format!("Release {name}@{version} has no readable release.json: {err}"),
            )
        })?;
        let mut raw = Vec::new();
        file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut raw)?;
        if raw.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(invalid_release(name, version, "release.json is too large"));
        }
        let manifest: ReleaseManifest =
            serde_json::from_slice(&raw).map_err(|err| invalid_release(name, version, err))?;
        validate_manifest(&manifest, name, version)?;
        Ok(manifest)
    }

    /// Loads the manifest of a release, reusing the cached copy while `release.json` is unchanged.
    pub fn manifest(
        &self,
        name: &str,
        version: &str,
    ) -> Result<Arc<ReleaseManifest>, SkillBundleError> {
        validate_skill_name(name)?;
        validate_version(version)?;
        let path = self.release_path(name, version).join("release.json");
        let stamp = fs::metadata(&path)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        let key = (name.to_string(), version.to_string());
        if let Some((len, modified)) = stamp
            && let Ok(cache) = self.manifests.lock()
            && let Some(hit) = cache.get(&key)
            && hit.len == len
            && hit.modified == modified
        {
            return Ok(Arc::clone(&hit.manifest));
        }
        let manifest = Arc::new(self.read_manifest_uncached(name, version)?);
        if let Some((len, modified)) = stamp
            && let Ok(mut cache) = self.manifests.lock()
        {
            cache.insert(
                key,
                CachedManifest {
                    len,
                    modified,
                    manifest: Arc::clone(&manifest),
                },
            );
        }
        Ok(manifest)
    }

    /// Reads one file of a release and returns its bytes only when they match `release.json`.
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
        let on_disk = self
            .release_path(&manifest.name, &manifest.version)
            .join("files")
            .join(&entry.path);
        let mismatch =
            |reason: &str| integrity(&manifest.name, &manifest.version, rel_path, reason);
        let bytes = read_exact_regular(&on_disk, entry.size)
            .ok_or_else(|| mismatch("missing, not a regular file, or size differs"))?;
        if sha256_lower_hex(&bytes) != entry.sha256 {
            return Err(mismatch("sha256 differs"));
        }
        Ok(bytes)
    }

    /// Verifies every file of a release against `release.json` and returns its `SKILL.md` bytes.
    pub fn verify_release(
        &self,
        name: &str,
        version: &str,
    ) -> Result<VerifiedRelease, SkillBundleError> {
        let manifest = self.manifest(name, version)?;
        let mut skill_md = Vec::new();
        let mut binary_paths = BTreeSet::new();
        for file in &manifest.files {
            let bytes = self.read_verified_file(&manifest, &file.path)?;
            if !is_text_content(&bytes) {
                binary_paths.insert(file.path.clone());
            }
            if file.path == SKILL_MD {
                skill_md = bytes;
            }
        }
        Ok(VerifiedRelease {
            manifest,
            skill_md,
            binary_paths,
        })
    }
}
