use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use sha2::{Digest, Sha256};

const PRIMARY_ENV: &str = "AFDESK_SERVER_BIN";
const ALIAS_ENV: &str = "AF_DESK_SERVER_BIN";
const META_SUFFIX: &str = ".meta.json";
const META_SCHEMA_VERSION: u64 = 1;
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(1);

fn non_empty(value: Option<&OsStr>) -> Option<&OsStr> {
    let raw = value?;
    match raw.to_str() {
        Some(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| OsStr::new(trimmed))
        }
        None => (!raw.is_empty()).then_some(raw),
    }
}

fn same_path(a: &OsStr, b: &OsStr) -> bool {
    if a == b {
        return true;
    }
    fs::canonicalize(a)
        .ok()
        .zip(fs::canonicalize(b).ok())
        .is_some_and(|(ca, cb)| ca == cb)
}

fn env_server_bin() -> Option<PathBuf> {
    let primary = std::env::var_os(PRIMARY_ENV);
    let alias = std::env::var_os(ALIAS_ENV);
    match (non_empty(primary.as_deref()), non_empty(alias.as_deref())) {
        (Some(a), Some(b)) => {
            if same_path(a, b) {
                Some(PathBuf::from(a))
            } else {
                panic!(
                    "{PRIMARY_ENV} ({}) and {ALIAS_ENV} ({}) mismatch",
                    Path::new(a).display(),
                    Path::new(b).display()
                );
            }
        }
        (Some(a), None) => Some(PathBuf::from(a)),
        (None, Some(b)) => Some(PathBuf::from(b)),
        (None, None) => None,
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn meta_path_for(bin: &Path) -> PathBuf {
    let mut name = bin.as_os_str().to_os_string();
    name.push(META_SUFFIX);
    PathBuf::from(name)
}

fn find_meta_path(bin: &Path) -> Option<PathBuf> {
    let direct = meta_path_for(bin);
    if direct.is_file() {
        return Some(direct);
    }
    let real = fs::canonicalize(bin).ok()?;
    let real_meta = meta_path_for(&real);
    real_meta.is_file().then_some(real_meta)
}

fn normalize_features(values: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = values
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    normalized.sort();
    normalized.dedup();
    normalized
}

fn expected_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

fn expected_features() -> Vec<String> {
    let mut features = Vec::new();
    if cfg!(feature = "test-support") {
        features.push("test-support".to_string());
    }
    if cfg!(feature = "synthetic-provider") {
        features.push("synthetic-provider".to_string());
    }
    if cfg!(feature = "skills-sync") {
        features.push("skills-sync".to_string());
    }
    features.sort();
    features
}

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create() -> Result<Self, String> {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "af-server-bin-tree-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir(&path).map_err(|e| format!("create temp dir: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git_command(repo_root: &Path) -> Command {
    let mut cmd = af_desk_server::git_env::git_std_command();
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(|n| n.starts_with("GIT_")) {
            cmd.env_remove(name);
        }
    }
    cmd.arg("-C").arg(repo_root).args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.splitIndex=false",
    ]);
    cmd
}

fn git_stdout(mut cmd: Command, args: &[&str]) -> Result<String, String> {
    let out = cmd
        .args(args)
        .output()
        .map_err(|e| format!("git {} failed: {e}", args.join(" ")))?;
    if !out.status.success() {
        return Err(format!("git {} exited {}", args.join(" "), out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn current_worktree_tree(repo_root: &Path) -> Result<String, String> {
    let index = PathBuf::from(git_stdout(
        git_command(repo_root),
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )?);
    let objects = PathBuf::from(git_stdout(
        git_command(repo_root),
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ],
    )?);
    let scratch = ScratchDir::create()?;
    let scratch_index = scratch.0.join("index");
    let scratch_objects = scratch.0.join("objects");
    fs::create_dir(&scratch_objects).map_err(|e| format!("create temp objects dir: {e}"))?;
    if index.is_file() {
        let modified = fs::metadata(&index).and_then(|m| m.modified()).ok();
        fs::copy(&index, &scratch_index).map_err(|e| format!("copy index: {e}"))?;
        if let Some(modified) = modified {
            let _ = fs::File::options()
                .write(true)
                .open(&scratch_index)
                .and_then(|f| f.set_modified(modified));
        }
    }
    let run = |args: &[&str]| {
        let mut cmd = git_command(repo_root);
        cmd.env("GIT_INDEX_FILE", &scratch_index)
            .env("GIT_OBJECT_DIRECTORY", &scratch_objects)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects);
        git_stdout(cmd, args)
    };
    run(&["add", "-A"])?;
    run(&["write-tree"])
}

fn current_lock_sha256(repo_root: &Path) -> Result<String, String> {
    let bytes = fs::read(repo_root.join("server-rs/Cargo.lock"))
        .map_err(|e| format!("read Cargo.lock: {e}"))?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn current_rustc_version() -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc)
        .arg("--version")
        .output()
        .map_err(|e| format!("rustc --version: {e}"))?;
    if !out.status.success() {
        return Err(format!("rustc --version exited {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

struct BuildFingerprint {
    worktree_tree: String,
    cargo_lock_sha256: String,
    rustc_version: String,
}

fn current_fingerprint(repo_root: &Path) -> Result<&'static BuildFingerprint, String> {
    static FINGERPRINT: OnceLock<Result<BuildFingerprint, String>> = OnceLock::new();
    match FINGERPRINT.get_or_init(|| {
        Ok(BuildFingerprint {
            worktree_tree: current_worktree_tree(repo_root)?,
            cargo_lock_sha256: current_lock_sha256(repo_root)?,
            rustc_version: current_rustc_version()?,
        })
    }) {
        Ok(fp) => Ok(fp),
        Err(err) => Err(err.clone()),
    }
}

fn validate_sidecar(bin: &Path, repo_root: &Path) -> Result<(), String> {
    let Some(meta_path) = find_meta_path(bin) else {
        return Ok(());
    };
    let raw =
        fs::read_to_string(&meta_path).map_err(|e| format!("read {}: {e}", meta_path.display()))?;
    let meta: Value =
        serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", meta_path.display()))?;
    if meta["schemaVersion"].as_u64() != Some(META_SCHEMA_VERSION) {
        return Err("unsupported server binary metadata schemaVersion".to_string());
    }
    let fp = current_fingerprint(repo_root)?;
    if meta["worktreeTree"].as_str() != Some(fp.worktree_tree.as_str()) {
        return Err("server binary worktreeTree mismatch".to_string());
    }
    if meta["cargoLockSha256"].as_str() != Some(fp.cargo_lock_sha256.as_str()) {
        return Err("server binary cargoLockSha256 mismatch".to_string());
    }
    if meta["rustcVersion"].as_str().map(str::trim) != Some(fp.rustc_version.as_str()) {
        return Err("server binary rustcVersion mismatch".to_string());
    }
    let want_profile = expected_profile();
    if meta["profile"].as_str() != Some(want_profile) {
        return Err(format!(
            "server binary profile mismatch (expected {want_profile})"
        ));
    }
    let raw_features = meta["features"]
        .as_array()
        .ok_or_else(|| "missing server binary features array".to_string())?
        .iter()
        .map(|v| {
            v.as_str()
                .map(ToOwned::to_owned)
                .ok_or_else(|| "non-string entry in server binary features array".to_string())
        })
        .collect::<Result<Vec<String>, String>>()?;
    let built_features = normalize_features(&raw_features);
    let want_features = expected_features();
    if built_features != want_features {
        return Err(format!(
            "server binary features mismatch (built {built_features:?}, expected {want_features:?})"
        ));
    }
    Ok(())
}

pub fn resolve_server_binary() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .ancestors()
        .nth(3)
        .expect("repo root")
        .to_path_buf();
    if let Some(bin) = env_server_bin() {
        if !is_executable_file(&bin) {
            eprintln!(
                "warning: prebuilt server binary is missing or not executable: {}; falling back",
                bin.display()
            );
        } else if let Err(reason) = validate_sidecar(&bin, &repo_root) {
            eprintln!(
                "warning: prebuilt server binary {} rejected ({reason}); falling back",
                bin.display()
            );
        } else {
            return bin;
        }
    }
    if let Some(bin) = option_env!("CARGO_BIN_EXE_af-desk-server").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        if is_executable_file(&path) {
            return path;
        }
    }
    let cargo_bin = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../target"));
    let mut cmd = Command::new(cargo_bin);
    cmd.args(["build", "--locked", "--manifest-path"])
        .arg(manifest_dir.join("../../Cargo.toml"))
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir);
    if !cfg!(debug_assertions) {
        cmd.arg("--release");
    }
    let features = expected_features();
    if !features.is_empty() {
        cmd.args(["--features", &features.join(",")]);
    }
    let status = cmd.status().expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    target_dir.join(expected_profile()).join("af-desk-server")
}
