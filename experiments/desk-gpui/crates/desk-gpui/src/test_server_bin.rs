use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| {
            p.join("server-rs/Cargo.toml").is_file()
                && p.join("server-rs/crates/af-desk-db/migrations").is_dir()
        })
        .expect("locate repo root containing server-rs")
        .to_path_buf()
}

pub(crate) fn migrations_dir() -> PathBuf {
    repo_root().join("server-rs/crates/af-desk-db/migrations")
}

pub(crate) fn af_desk_server_bin() -> PathBuf {
    SERVER_BIN.get_or_init(resolve_or_build).clone()
}

fn non_empty(value: Result<String, std::env::VarError>) -> Option<String> {
    value
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn parse_override_bin_env(key: &str, value: Result<String, std::env::VarError>) -> Option<String> {
    match value {
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            panic!("{key} is set to a non-UTF-8 value");
        }
        Ok(raw) if raw.is_empty() => None,
        Ok(raw) => {
            let trimmed = raw.trim();
            assert!(
                !trimmed.is_empty(),
                "{key} is set to whitespace-only; unset it or provide a valid binary path"
            );
            Some(trimmed.to_string())
        }
    }
}

fn resolve_relative_env_path(raw: &str, cwd: Option<&Path>, root: &Path) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        return path;
    }
    if let Some(dir) = cwd {
        let under_cwd = dir.join(&path);
        if under_cwd.exists() {
            return under_cwd;
        }
        let under_root = root.join(&path);
        if under_root.exists() {
            return under_root;
        }
        return under_cwd;
    }
    root.join(path)
}

fn resolve_server_bin_override(
    overrides: [(&str, Result<String, std::env::VarError>); 2],
    cwd: Option<&Path>,
    root: &Path,
) -> Option<PathBuf> {
    let (key, raw) = overrides
        .into_iter()
        .find_map(|(key, value)| parse_override_bin_env(key, value).map(|raw| (key, raw)))?;
    let path = resolve_relative_env_path(&raw, cwd, root);
    assert!(
        path.is_file(),
        "{key} does not point to an existing file: {}",
        path.display()
    );
    Some(path)
}

fn resolve_target_dir(
    target_dir_env: Result<String, std::env::VarError>,
    cwd: Option<&Path>,
    root: &Path,
) -> PathBuf {
    non_empty(target_dir_env)
        .map(|raw| resolve_relative_env_path(&raw, cwd, root))
        .unwrap_or_else(|| root.join("server-rs/target"))
}

fn resolve_or_build() -> PathBuf {
    let root = repo_root();
    let cwd = std::env::current_dir().ok();
    let overrides = [
        ("AF_DESK_SERVER_BIN", std::env::var("AF_DESK_SERVER_BIN")),
        ("AFDESK_SERVER_BIN", std::env::var("AFDESK_SERVER_BIN")),
    ];
    if let Some(path) = resolve_server_bin_override(overrides, cwd.as_deref(), &root) {
        return path;
    }
    let target_dir = resolve_target_dir(std::env::var("CARGO_TARGET_DIR"), cwd.as_deref(), &root);
    let cargo = non_empty(std::env::var("CARGO")).unwrap_or_else(|| "cargo".to_string());
    let status = Command::new(cargo)
        .current_dir(&root)
        .args(["build", "--locked", "--quiet", "--manifest-path"])
        .arg(root.join("server-rs/Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    let bin = target_dir
        .join("debug")
        .join(format!("af-desk-server{}", std::env::consts::EXE_SUFFIX));
    assert!(
        bin.is_file(),
        "af-desk-server binary missing after build: {}",
        bin.display()
    );
    bin
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "af-test-server-bin-{label}-{}-{seq}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn relative_target_dir_and_server_bin_prefer_cwd_with_root_fallback() {
        let tmp = TempDirGuard::new("relative-paths");
        let cwd = tmp.0.join("cwd");
        let root = tmp.0.join("root");
        fs::create_dir_all(cwd.join("bin")).expect("mkdir cwd/bin");
        fs::create_dir_all(root.join("bin")).expect("mkdir root/bin");
        let cwd_bin = cwd.join("bin/af-desk-server");
        let root_bin = root.join("bin/af-desk-server");
        let root_only_bin = root.join("bin/root-only-server");
        fs::write(&cwd_bin, b"cwd").expect("write cwd bin");
        fs::write(&root_bin, b"root").expect("write root bin");
        fs::write(&root_only_bin, b"root-only").expect("write root only bin");

        let resolved_cwd = resolve_server_bin_override(
            [
                ("AF_DESK_SERVER_BIN", Ok("bin/af-desk-server".to_string())),
                ("AFDESK_SERVER_BIN", Err(std::env::VarError::NotPresent)),
            ],
            Some(&cwd),
            &root,
        );
        assert_eq!(resolved_cwd, Some(cwd_bin));

        let resolved_root_fallback = resolve_server_bin_override(
            [
                ("AF_DESK_SERVER_BIN", Ok("bin/root-only-server".to_string())),
                ("AFDESK_SERVER_BIN", Err(std::env::VarError::NotPresent)),
            ],
            Some(&cwd),
            &root,
        );
        assert_eq!(resolved_root_fallback, Some(root_only_bin));

        let resolved_no_cwd = resolve_server_bin_override(
            [
                ("AF_DESK_SERVER_BIN", Ok("bin/af-desk-server".to_string())),
                ("AFDESK_SERVER_BIN", Err(std::env::VarError::NotPresent)),
            ],
            None,
            &root,
        );
        assert_eq!(resolved_no_cwd, Some(root_bin));

        assert_eq!(
            resolve_target_dir(Ok("fresh-target".to_string()), Some(&cwd), &root),
            cwd.join("fresh-target")
        );
        assert_eq!(
            resolve_target_dir(Ok("fresh-target".to_string()), None, &root),
            root.join("fresh-target")
        );
        fs::create_dir_all(root.join("existing-root-target")).expect("mkdir root target");
        assert_eq!(
            resolve_target_dir(Ok("existing-root-target".to_string()), Some(&cwd), &root),
            root.join("existing-root-target")
        );
    }

    #[test]
    fn empty_override_is_treated_as_unset() {
        let tmp = TempDirGuard::new("empty-unset");
        let resolved = resolve_server_bin_override(
            [
                ("AF_DESK_SERVER_BIN", Ok(String::new())),
                ("AFDESK_SERVER_BIN", Ok(String::new())),
            ],
            Some(&tmp.0),
            &tmp.0,
        );
        assert_eq!(resolved, None);
    }

    #[test]
    #[should_panic(expected = "AF_DESK_SERVER_BIN is set to whitespace-only")]
    fn whitespace_only_af_desk_server_bin_panics_explicitly() {
        let tmp = TempDirGuard::new("ws-primary");
        let _ = resolve_server_bin_override(
            [
                ("AF_DESK_SERVER_BIN", Ok("   \t ".to_string())),
                ("AFDESK_SERVER_BIN", Err(std::env::VarError::NotPresent)),
            ],
            Some(&tmp.0),
            &tmp.0,
        );
    }

    #[test]
    #[should_panic(expected = "AFDESK_SERVER_BIN is set to whitespace-only")]
    fn whitespace_only_legacy_afdesk_server_bin_panics_explicitly() {
        let tmp = TempDirGuard::new("ws-legacy");
        let _ = resolve_server_bin_override(
            [
                ("AF_DESK_SERVER_BIN", Ok(String::new())),
                ("AFDESK_SERVER_BIN", Ok(" \n ".to_string())),
            ],
            Some(&tmp.0),
            &tmp.0,
        );
    }
}
