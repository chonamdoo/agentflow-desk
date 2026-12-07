use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::VaultError;

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) fn refuse_symlink(path: &Path) -> Result<(), VaultError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(VaultError::IoFailure(
                    "refusing to read or overwrite symlinked vault file".to_string(),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(VaultError::IoFailure(
                    "vault target path is not a regular file".to_string(),
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(VaultError::IoFailure(err.to_string())),
    }
}

pub(crate) fn write_file_atomic_0600(target: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    refuse_symlink(target)?;
    let parent = target
        .parent()
        .ok_or_else(|| VaultError::IoFailure("vault path has no parent directory".to_string()))?;
    fs::create_dir_all(parent).map_err(|e| VaultError::IoFailure(e.to_string()))?;

    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("vault.enc.json");
    let tmp_path = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let write_res = (|| -> std::io::Result<()> {
        let mut f = opts.open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        drop(f);
        fs::rename(&tmp_path, target)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(VaultError::IoFailure(err.to_string()));
    }
    Ok(())
}

pub(crate) fn read_file_no_symlink(target: &Path) -> Result<Option<Vec<u8>>, VaultError> {
    refuse_symlink(target)?;
    match fs::read(target) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(VaultError::IoFailure(err.to_string())),
    }
}
