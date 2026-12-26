use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

static CACHE_SEQ: AtomicU64 = AtomicU64::new(1);

fn current_uid(temp_base: &Path) -> u32 {
    static UID: OnceLock<u32> = OnceLock::new();
    *UID.get_or_init(|| {
        let seq = CACHE_SEQ.fetch_add(1, Ordering::Relaxed);
        let probe = temp_base.join(format!(".af-uid-probe-{}-{seq}", std::process::id()));
        let _ = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .expect("create uid probe");
        let uid = fs::symlink_metadata(&probe).expect("stat uid probe").uid();
        let _ = fs::remove_file(&probe);
        uid
    })
}

pub fn ensure_private_dir(dir: &Path, uid: u32) {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    if let Err(err) = builder.create(dir)
        && err.kind() != ErrorKind::AlreadyExists
    {
        panic!("create private cache dir {}: {err}", dir.display());
    }
    let meta = fs::symlink_metadata(dir).expect("stat private cache dir");
    assert!(
        meta.file_type().is_dir(),
        "cache path is not a directory: {}",
        dir.display()
    );
    assert_eq!(
        meta.uid(),
        uid,
        "cache directory owned by unexpected uid: {}",
        dir.display()
    );
    if meta.permissions().mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .expect("chmod private cache dir");
    }
}

pub fn shared_cache_subdir(name: &str) -> PathBuf {
    let temp_base = std::env::temp_dir();
    let uid = current_uid(&temp_base);
    let root = temp_base.join(format!("af-test-cache-v1-{uid}"));
    ensure_private_dir(&root, uid);
    let sub = root.join(name);
    ensure_private_dir(&sub, uid);
    sub
}

fn cached_script_path(body: &str) -> PathBuf {
    let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
    let scripts_dir = shared_cache_subdir("scripts");
    let cached = scripts_dir.join(&digest);
    if !cached.is_file() {
        let seq = CACHE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = scripts_dir.join(format!(".tmp.{digest}.{}.{seq}", std::process::id()));
        fs::write(&tmp, body).expect("write cached script");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o555)).expect("chmod cached script");
        if let Err(err) = fs::rename(&tmp, &cached) {
            let _ = fs::remove_file(&tmp);
            if !cached.is_file() {
                panic!("publish cached script {}: {err}", cached.display());
            }
        }
    }
    cached
}

pub fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    let cached = cached_script_path(body);
    let _ = fs::remove_file(path);
    if fs::hard_link(&cached, path).is_err() {
        fs::copy(&cached, path).expect("copy cached script");
        fs::set_permissions(path, fs::Permissions::from_mode(0o555)).expect("chmod copied script");
    }
}
