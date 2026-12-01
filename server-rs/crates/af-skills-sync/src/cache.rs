use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use af_skill_bundle::store::ReleaseFileEntry;
use af_skill_bundle::store::signing::ReleaseEnvelope;
use af_skill_bundle::tree::sha256_lower_hex;

use crate::error::SyncError;
use crate::paths::CachePaths;
use crate::state::write_atomic;

pub fn store_blob(paths: &CachePaths, sha256: &str, bytes: &[u8]) -> Result<(), SyncError> {
    let target = paths.cas_file(sha256);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomic(&target, bytes)?;
    Ok(())
}

fn read_blob(paths: &CachePaths, file: &ReleaseFileEntry) -> Result<Vec<u8>, SyncError> {
    let bytes = fs::read(paths.cas_file(&file.sha256))?;
    if bytes.len() as u64 != file.size || sha256_lower_hex(&bytes) != file.sha256 {
        return Err(SyncError::State(format!(
            "cached blob for {} is corrupt",
            file.path
        )));
    }
    Ok(bytes)
}

fn collect_files(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, PathBuf>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect_files(root, &path, out)?;
        } else if kind.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel, path);
        } else {
            return Err(std::io::Error::other(
                "a link or special file is not allowed",
            ));
        }
    }
    Ok(())
}

pub fn release_dir_is_intact(dir: &Path, files: &[ReleaseFileEntry]) -> bool {
    let mut found = BTreeMap::new();
    if collect_files(dir, dir, &mut found).is_err() || found.len() != files.len() {
        return false;
    }
    files.iter().all(|file| {
        found
            .get(&file.path)
            .and_then(|path| fs::read(path).ok())
            .is_some_and(|bytes| {
                bytes.len() as u64 == file.size && sha256_lower_hex(&bytes) == file.sha256
            })
    })
}

pub fn materialize(
    paths: &CachePaths,
    name: &str,
    version: &str,
    files: &[ReleaseFileEntry],
    envelope_bytes: &[u8],
) -> Result<PathBuf, SyncError> {
    let target = paths.release_dir(name, version);
    let staging_root = paths.staging_dir();
    fs::create_dir_all(&staging_root)?;
    let staging = staging_root.join(format!("{name}-{version}-{}", std::process::id()));
    remove_tree(&staging)?;
    for file in files {
        let bytes = read_blob(paths, file)?;
        let destination = staging.join(&file.path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(destination, bytes)?;
    }
    remove_tree(&target)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&staging, &target)?;
    write_atomic(&paths.release_envelope(name, version), envelope_bytes)?;
    Ok(target)
}

pub fn remove_release(paths: &CachePaths, name: &str, version: &str) -> Result<(), SyncError> {
    remove_tree(&paths.release_dir(name, version))?;
    match fs::remove_file(paths.release_envelope(name, version)) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn remove_tree(path: &Path) -> Result<(), SyncError> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub fn read_cached_envelope(paths: &CachePaths, name: &str, version: &str) -> Option<Vec<u8>> {
    fs::read(paths.release_envelope(name, version)).ok()
}

pub fn cached_releases(paths: &CachePaths) -> Result<Vec<(String, String)>, SyncError> {
    let releases = paths.root().join("releases");
    let mut found = BTreeSet::new();
    let names = match fs::read_dir(&releases) {
        Ok(names) => names,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    for name in names {
        let name = name?;
        let skill = name.file_name().to_string_lossy().into_owned();
        for entry in fs::read_dir(name.path())? {
            let entry = entry?;
            let leaf = entry.file_name().to_string_lossy().into_owned();
            let version = leaf.strip_suffix(".json").unwrap_or(&leaf).to_string();
            found.insert((skill.clone(), version));
        }
    }
    Ok(found.into_iter().collect())
}

fn referenced_blobs(paths: &CachePaths) -> Result<BTreeSet<String>, SyncError> {
    let mut referenced = BTreeSet::new();
    for (name, version) in cached_releases(paths)? {
        let Some(bytes) = read_cached_envelope(paths, &name, &version) else {
            continue;
        };
        if let Ok(envelope) = ReleaseEnvelope::parse(&bytes) {
            referenced.extend(envelope.manifest.files.into_iter().map(|file| file.sha256));
        }
    }
    Ok(referenced)
}

pub fn prune_blobs(paths: &CachePaths) -> Result<usize, SyncError> {
    let referenced = referenced_blobs(paths)?;
    let directory = paths.cas_file("");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err.into()),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        if !referenced.contains(entry.file_name().to_string_lossy().as_ref()) {
            fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}
