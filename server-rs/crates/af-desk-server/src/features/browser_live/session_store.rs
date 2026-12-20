use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use af_vault::aead::{EncryptedVaultEnvelope, decrypt_envelope, encrypt_envelope};
use af_vault::keystore::{KeyStoreError, MasterKeyStore};
use af_vault::{VAULT_KEYCHAIN_SERVICE, VaultError, VaultMasterKey, Zeroizing};
use uuid::Uuid;

use super::egress::create_private_dir;
use super::is_safe_browser_id;

const WEB_SESSION_KEYCHAIN_ACCOUNT: &str = "personal-web-sessions-master-key-v1";
const ARCHIVE_MAGIC: &[u8; 10] = b"AFWEBPROF1";
const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARCHIVE_FILES: usize = 512;

const SKIPPED_DIRS: [&str; 12] = [
    "Cache",
    "Code Cache",
    "GPUCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "ShaderCache",
    "Crashpad",
    "BrowserMetrics",
    "Safe Browsing",
    "component_crx_cache",
    "OptimizationGuidePredictionModels",
    "Service Worker",
];

const SKIPPED_FILES: [&str; 6] = [
    "DevToolsActivePort",
    "SingletonLock",
    "SingletonCookie",
    "SingletonSocket",
    "LOCK",
    "RunningChromeVersion",
];

pub(crate) struct ProtectedWebSessionStore {
    sessions_root: PathBuf,
    keystore: Arc<dyn MasterKeyStore>,
}

fn map_keystore_err(err: KeyStoreError) -> VaultError {
    VaultError::ProtectedStorageUnavailable(err.to_string())
}

impl ProtectedWebSessionStore {
    pub(crate) fn new(data_dir: &Path, keystore: Arc<dyn MasterKeyStore>) -> Self {
        Self {
            sessions_root: data_dir.join("personal-web-sessions"),
            keystore,
        }
    }

    pub(crate) fn build_aad(
        owner: &str,
        owner_binding: &str,
        bot_id: &str,
        origin: &str,
        account_id: &str,
        session_id: &str,
    ) -> String {
        format!(
            "desk.personal-web-session.v1|{owner}|{owner_binding}|{bot_id}|{origin}|{account_id}|{session_id}"
        )
    }

    pub(crate) fn probe_protection_available(&self) -> Result<(), VaultError> {
        let _ = self.load_or_create_master_key()?;
        Ok(())
    }

    fn load_existing_master_key(&self) -> Result<VaultMasterKey, VaultError> {
        self.keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, WEB_SESSION_KEYCHAIN_ACCOUNT)
            .map_err(map_keystore_err)?
            .ok_or_else(|| {
                VaultError::ProtectedStorageUnavailable(
                    "Personal web session master key is missing from protected OS keystore"
                        .to_string(),
                )
            })
    }

    fn load_or_create_master_key(&self) -> Result<VaultMasterKey, VaultError> {
        if let Some(existing) = self
            .keystore
            .load_master_key(VAULT_KEYCHAIN_SERVICE, WEB_SESSION_KEYCHAIN_ACCOUNT)
            .map_err(map_keystore_err)?
        {
            return Ok(existing);
        }
        let generated = VaultMasterKey::generate()?;
        self.keystore
            .store_master_key(
                VAULT_KEYCHAIN_SERVICE,
                WEB_SESSION_KEYCHAIN_ACCOUNT,
                &generated,
            )
            .map_err(map_keystore_err)?;
        Ok(generated)
    }

    fn blob_path(&self, session_id: &str) -> Result<PathBuf, VaultError> {
        if !is_safe_browser_id(session_id) {
            return Err(VaultError::InvalidSecretKey);
        }
        Ok(self.sessions_root.join(format!("{session_id}.vault")))
    }

    pub(crate) fn pack_and_encrypt_profile(
        &self,
        profile_dir: &Path,
        aad: &str,
        session_id: &str,
    ) -> Result<(), VaultError> {
        let blob_path = self.blob_path(session_id)?;
        let master_key = self.load_or_create_master_key()?;
        create_private_dir(&self.sessions_root)
            .map_err(|e| VaultError::IoFailure(e.to_string()))?;
        let archive = Zeroizing::new(pack_profile_dir(profile_dir)?);
        let envelope = encrypt_envelope(&master_key, aad, &archive)?;
        let encoded =
            serde_json::to_vec(&envelope).map_err(|e| VaultError::IoFailure(e.to_string()))?;
        write_atomic_0600(&blob_path, &encoded)
    }

    pub(crate) fn decrypt_and_unpack_profile(
        &self,
        aad: &str,
        session_id: &str,
        dest_dir: &Path,
    ) -> Result<(), VaultError> {
        let blob_path = self.blob_path(session_id)?;
        let master_key = self.load_existing_master_key()?;
        refuse_symlink(&blob_path)?;
        let raw = fs::read(&blob_path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                VaultError::ProtectedStorageUnavailable(
                    "Encrypted web session state not found".to_string(),
                )
            } else {
                VaultError::IoFailure(e.to_string())
            }
        })?;
        let envelope: EncryptedVaultEnvelope = serde_json::from_slice(&raw)
            .map_err(|_| VaultError::InvalidEnvelope("corrupt web session envelope"))?;
        let archive = decrypt_envelope(&master_key, aad, &envelope)?;
        unpack_profile_dir(&archive, dest_dir)
    }

    pub(crate) fn delete_session_blob(&self, session_id: &str) -> Result<(), VaultError> {
        let blob_path = self.blob_path(session_id)?;
        refuse_symlink(&blob_path)?;
        match fs::remove_file(&blob_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(VaultError::IoFailure(err.to_string())),
        }
    }
}

fn refuse_symlink(path: &Path) -> Result<(), VaultError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(VaultError::IoFailure("refusing symlink path".to_string()))
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(VaultError::IoFailure(err.to_string())),
    }
}

fn write_atomic_0600(path: &Path, data: &[u8]) -> Result<(), VaultError> {
    refuse_symlink(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| VaultError::IoFailure("missing parent directory".to_string()))?;
    create_private_dir(parent).map_err(|e| VaultError::IoFailure(e.to_string()))?;
    let tmp_path = parent.join(format!(".tmp-{}", Uuid::new_v4().simple()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> io::Result<()> {
        let mut file = opts.open(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(VaultError::IoFailure(err.to_string()));
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(VaultError::IoFailure(err.to_string()));
    }
    Ok(())
}

fn pack_profile_dir(root: &Path) -> Result<Vec<u8>, VaultError> {
    let mut files: Vec<(String, Zeroizing<Vec<u8>>)> = Vec::new();
    let mut total_bytes = ARCHIVE_MAGIC.len() + 4;
    collect_profile_files(root, root, &mut files, &mut total_bytes)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::with_capacity(total_bytes);
    out.extend_from_slice(ARCHIVE_MAGIC);
    let count = u32::try_from(files.len())
        .map_err(|_| VaultError::IoFailure("too many profile entries".to_string()))?;
    out.extend_from_slice(&count.to_le_bytes());
    for (rel, bytes) in files {
        let name_bytes = rel.as_bytes();
        let name_len = u32::try_from(name_bytes.len())
            .map_err(|_| VaultError::IoFailure("profile path too long".to_string()))?;
        let data_len = u32::try_from(bytes.len())
            .map_err(|_| VaultError::IoFailure("profile file too large".to_string()))?;
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

fn collect_profile_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, Zeroizing<Vec<u8>>)>,
    total_bytes: &mut usize,
) -> Result<(), VaultError> {
    let entries = fs::read_dir(dir).map_err(|e| VaultError::IoFailure(e.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|e| VaultError::IoFailure(e.to_string()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| VaultError::IoFailure(e.to_string()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
            return Err(VaultError::IoFailure(
                "non-utf8 profile entry encountered".to_string(),
            ));
        };
        if meta.is_dir() {
            if SKIPPED_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_profile_files(root, &path, out, total_bytes)?;
            continue;
        }
        if !meta.is_file() || SKIPPED_FILES.contains(&name.as_str()) || name.ends_with(".tmp") {
            continue;
        }
        if out.len() >= MAX_ARCHIVE_FILES {
            return Err(VaultError::IoFailure(
                "profile file count exceeded archive limit".to_string(),
            ));
        }
        let rel_path = path
            .strip_prefix(root)
            .map_err(|_| VaultError::IoFailure("profile path outside root".to_string()))?;
        let mut parts = Vec::new();
        for comp in rel_path.components() {
            match comp {
                Component::Normal(seg) => {
                    let s = seg.to_str().ok_or_else(|| {
                        VaultError::IoFailure("invalid profile segment".to_string())
                    })?;
                    if s.is_empty() || s.contains('\\') || s.chars().any(char::is_control) {
                        return Err(VaultError::IoFailure("unsafe profile segment".to_string()));
                    }
                    parts.push(s);
                }
                _ => {
                    return Err(VaultError::IoFailure(
                        "unsafe profile component".to_string(),
                    ));
                }
            }
        }
        if parts.is_empty() {
            return Err(VaultError::IoFailure(
                "empty profile relative path".to_string(),
            ));
        }
        let rel = parts.join("/");
        let bytes =
            Zeroizing::new(fs::read(&path).map_err(|e| VaultError::IoFailure(e.to_string()))?);
        let entry_overhead = 8 + rel.len() + bytes.len();
        if total_bytes.saturating_add(entry_overhead) > MAX_ARCHIVE_BYTES {
            return Err(VaultError::IoFailure(
                "profile archive exceeded size limit".to_string(),
            ));
        }
        *total_bytes += entry_overhead;
        out.push((rel, bytes));
    }
    Ok(())
}

fn unpack_profile_dir(archive: &[u8], dest_dir: &Path) -> Result<(), VaultError> {
    if archive.len() < ARCHIVE_MAGIC.len() + 4 || &archive[..ARCHIVE_MAGIC.len()] != ARCHIVE_MAGIC {
        return Err(VaultError::InvalidEnvelope("invalid web profile archive"));
    }
    create_private_dir(dest_dir).map_err(|e| VaultError::IoFailure(e.to_string()))?;
    let mut offset = ARCHIVE_MAGIC.len();
    let count = u32::from_le_bytes(
        archive[offset..offset + 4]
            .try_into()
            .map_err(|_| VaultError::InvalidEnvelope("truncated archive header"))?,
    ) as usize;
    offset += 4;
    if count > MAX_ARCHIVE_FILES {
        return Err(VaultError::InvalidEnvelope("profile archive exceeds limit"));
    }
    for _ in 0..count {
        if offset + 4 > archive.len() {
            return Err(VaultError::InvalidEnvelope("truncated path length"));
        }
        let name_len = u32::from_le_bytes(
            archive[offset..offset + 4]
                .try_into()
                .map_err(|_| VaultError::InvalidEnvelope("bad path length"))?,
        ) as usize;
        offset += 4;
        if name_len == 0 || name_len > 512 || offset + name_len > archive.len() {
            return Err(VaultError::InvalidEnvelope("invalid archive path length"));
        }
        let rel = std::str::from_utf8(&archive[offset..offset + name_len])
            .map_err(|_| VaultError::InvalidEnvelope("non-utf8 archive path"))?;
        offset += name_len;
        if offset + 4 > archive.len() {
            return Err(VaultError::InvalidEnvelope("truncated data length"));
        }
        let data_len = u32::from_le_bytes(
            archive[offset..offset + 4]
                .try_into()
                .map_err(|_| VaultError::InvalidEnvelope("bad data length"))?,
        ) as usize;
        offset += 4;
        if offset + data_len > archive.len() {
            return Err(VaultError::InvalidEnvelope("truncated archive file data"));
        }
        let data = &archive[offset..offset + data_len];
        offset += data_len;

        let target = safe_join_relative(dest_dir, rel)?;
        if let Some(parent) = target.parent() {
            create_private_dir(parent).map_err(|e| VaultError::IoFailure(e.to_string()))?;
        }
        refuse_symlink(&target)?;
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&target)
            .map_err(|e| VaultError::IoFailure(e.to_string()))?;
        file.write_all(data)
            .map_err(|e| VaultError::IoFailure(e.to_string()))?;
    }
    if offset != archive.len() {
        return Err(VaultError::InvalidEnvelope(
            "trailing profile archive bytes",
        ));
    }
    Ok(())
}

fn safe_join_relative(root: &Path, rel: &str) -> Result<PathBuf, VaultError> {
    if rel.starts_with('/')
        || rel.contains('\\')
        || rel.contains("..")
        || rel.chars().any(char::is_control)
    {
        return Err(VaultError::InvalidEnvelope("unsafe profile archive path"));
    }
    let mut out = root.to_path_buf();
    let mut segments = 0usize;
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(VaultError::InvalidEnvelope("invalid archive path segment"));
        }
        out.push(part);
        segments += 1;
    }
    if segments == 0 {
        return Err(VaultError::InvalidEnvelope("empty archive path"));
    }
    Ok(out)
}
