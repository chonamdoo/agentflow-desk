use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use af_skill_bundle::store::ReleaseFileEntry;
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
