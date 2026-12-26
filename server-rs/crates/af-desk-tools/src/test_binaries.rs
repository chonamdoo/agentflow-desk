#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const SERVER_BIN_ENV: &str = "AFDESK_SERVER_BIN";
pub const SERVER_BIN_ENV_ALIAS: &str = "AF_DESK_SERVER_BIN";
pub const SERVER_BIN_META_SUFFIX: &str = ".meta.json";
pub const SERVER_BIN_META_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerBinFeatures {
    Plain,
    TestSupport,
    Extra(Vec<String>),
}

impl ServerBinFeatures {
    pub fn from_list(features: &[String]) -> Self {
        let normalized = normalize_server_features(features);
        match normalized.as_slice() {
            [] => Self::Plain,
            [single] if single == "test-support" => Self::TestSupport,
            _ => Self::Extra(normalized),
        }
    }

    pub fn normalized(&self) -> Vec<String> {
        match self {
            Self::Plain => Vec::new(),
            Self::TestSupport => vec!["test-support".to_string()],
            Self::Extra(features) => normalize_server_features(features),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBinMeta {
    pub schema_version: u32,
    pub worktree_tree: String,
    pub cargo_lock_sha256: String,
    pub rustc_version: String,
    pub profile: String,
    pub features: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerBinCheck {
    Reuse(PathBuf),
    Missing,
    Fallback { path: PathBuf, reason: String },
}

pub fn normalize_server_features(features: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = features
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    normalized.sort();
    normalized.dedup();
    normalized
}

fn non_empty_env_path(value: Option<&OsStr>) -> Option<&OsStr> {
    let raw = value?;
    match raw.to_str() {
        Some(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| OsStr::new(trimmed))
        }
        None => (!raw.is_empty()).then_some(raw),
    }
}

fn same_binary_path(a: &OsStr, b: &OsStr) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

pub fn resolve_server_bin_env_values(
    primary: Option<&OsStr>,
    alias: Option<&OsStr>,
) -> Result<Option<PathBuf>, String> {
    match (non_empty_env_path(primary), non_empty_env_path(alias)) {
        (Some(a), Some(b)) => {
            if same_binary_path(a, b) {
                Ok(Some(PathBuf::from(a)))
            } else {
                Err(format!(
                    "{SERVER_BIN_ENV} ({}) and {SERVER_BIN_ENV_ALIAS} ({}) mismatch",
                    Path::new(a).display(),
                    Path::new(b).display()
                ))
            }
        }
        (Some(a), None) => Ok(Some(PathBuf::from(a))),
        (None, Some(b)) => Ok(Some(PathBuf::from(b))),
        (None, None) => Ok(None),
    }
}

pub fn resolve_server_bin_env() -> Result<Option<PathBuf>, String> {
    resolve_server_bin_env_values(
        std::env::var_os(SERVER_BIN_ENV).as_deref(),
        std::env::var_os(SERVER_BIN_ENV_ALIAS).as_deref(),
    )
}

pub fn server_bin_meta_path(bin: &Path) -> PathBuf {
    let mut name = bin.as_os_str().to_os_string();
    name.push(SERVER_BIN_META_SUFFIX);
    PathBuf::from(name)
}

fn find_server_bin_meta_path(bin: &Path) -> Option<PathBuf> {
    let direct = server_bin_meta_path(bin);
    if direct.is_file() {
        return Some(direct);
    }
    let real = fs::canonicalize(bin).ok()?;
    let real_meta = server_bin_meta_path(&real);
    real_meta.is_file().then_some(real_meta)
}

pub fn cargo_lock_sha256(repo_root: &Path) -> Result<String, String> {
    let lock_path = repo_root.join("server-rs/Cargo.lock");
    let bytes =
        fs::read(&lock_path).map_err(|e| format!("read `{}` failed: {e}", lock_path.display()))?;
    let digest = Sha256::digest(&bytes);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn rustc_version_string() -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc)
        .arg("--version")
        .output()
        .map_err(|e| format!("rustc --version failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "rustc --version exited {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if version.is_empty() {
        return Err("rustc --version returned empty output".to_string());
    }
    Ok(version)
}

pub fn current_server_bin_meta(
    repo_root: &Path,
    profile: &str,
    features: &ServerBinFeatures,
) -> Result<ServerBinMeta, String> {
    Ok(ServerBinMeta {
        schema_version: SERVER_BIN_META_SCHEMA_VERSION,
        worktree_tree: worktree_tree_hash(repo_root)?,
        cargo_lock_sha256: cargo_lock_sha256(repo_root)?,
        rustc_version: rustc_version_string()?,
        profile: profile.to_string(),
        features: features.normalized(),
    })
}

fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn validate_server_bin_meta(
    meta: &ServerBinMeta,
    expected: &ServerBinMeta,
) -> Result<(), String> {
    if meta.schema_version != SERVER_BIN_META_SCHEMA_VERSION {
        return Err(format!(
            "unsupported server binary metadata schemaVersion {} (expected {SERVER_BIN_META_SCHEMA_VERSION})",
            meta.schema_version
        ));
    }
    if !is_lower_hex(&meta.worktree_tree, 40) {
        return Err(format!(
            "invalid server binary worktreeTree `{}`",
            meta.worktree_tree
        ));
    }
    if meta.worktree_tree != expected.worktree_tree {
        return Err(format!(
            "server binary worktreeTree mismatch (built `{}`, current `{}`)",
            meta.worktree_tree, expected.worktree_tree
        ));
    }
    if !is_lower_hex(&meta.cargo_lock_sha256, 64) {
        return Err(format!(
            "invalid server binary cargoLockSha256 `{}`",
            meta.cargo_lock_sha256
        ));
    }
    if meta.cargo_lock_sha256 != expected.cargo_lock_sha256 {
        return Err(format!(
            "server binary cargoLockSha256 mismatch (built `{}`, current `{}`)",
            meta.cargo_lock_sha256, expected.cargo_lock_sha256
        ));
    }
    if meta.rustc_version.trim().is_empty()
        || meta.rustc_version.trim() != expected.rustc_version.trim()
    {
        return Err(format!(
            "server binary rustcVersion mismatch (built `{}`, current `{}`)",
            meta.rustc_version, expected.rustc_version
        ));
    }
    if meta.profile != expected.profile {
        return Err(format!(
            "server binary profile mismatch (built `{}`, expected `{}`)",
            meta.profile, expected.profile
        ));
    }
    let built_features = ServerBinFeatures::from_list(&meta.features);
    let expected_features = ServerBinFeatures::from_list(&expected.features);
    if built_features != expected_features {
        return Err(format!(
            "server binary features mismatch (built {:?}, expected {:?})",
            built_features.normalized(),
            expected_features.normalized()
        ));
    }
    Ok(())
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn check_server_bin_for_reuse_with_expected(
    primary: Option<&OsStr>,
    alias: Option<&OsStr>,
    expected: &ServerBinMeta,
) -> Result<ServerBinCheck, String> {
    let Some(path) = resolve_server_bin_env_values(primary, alias)? else {
        return Ok(ServerBinCheck::Missing);
    };
    if !is_executable_file(&path) {
        return Ok(ServerBinCheck::Fallback {
            reason: format!(
                "prebuilt server binary is missing or not executable: {}",
                path.display()
            ),
            path,
        });
    }
    let Some(meta_path) = find_server_bin_meta_path(&path) else {
        return Ok(ServerBinCheck::Reuse(path));
    };
    let raw = match fs::read_to_string(&meta_path) {
        Ok(raw) => raw,
        Err(err) => {
            return Ok(ServerBinCheck::Fallback {
                reason: format!(
                    "read server binary metadata `{}` failed: {err}",
                    meta_path.display()
                ),
                path,
            });
        }
    };
    let meta: ServerBinMeta = match serde_json::from_str(&raw) {
        Ok(meta) => meta,
        Err(err) => {
            return Ok(ServerBinCheck::Fallback {
                reason: format!(
                    "parse server binary metadata `{}` failed: {err}",
                    meta_path.display()
                ),
                path,
            });
        }
    };
    if let Err(reason) = validate_server_bin_meta(&meta, expected) {
        return Ok(ServerBinCheck::Fallback { path, reason });
    }
    Ok(ServerBinCheck::Reuse(path))
}

pub fn check_server_bin_for_reuse(
    primary: Option<&OsStr>,
    alias: Option<&OsStr>,
    repo_root: &Path,
    profile: &str,
    features: &ServerBinFeatures,
) -> Result<ServerBinCheck, String> {
    let Some(path) = resolve_server_bin_env_values(primary, alias)? else {
        return Ok(ServerBinCheck::Missing);
    };
    if !is_executable_file(&path) {
        return Ok(ServerBinCheck::Fallback {
            reason: format!(
                "prebuilt server binary is missing or not executable: {}",
                path.display()
            ),
            path,
        });
    }
    if find_server_bin_meta_path(&path).is_none() {
        return Ok(ServerBinCheck::Reuse(path));
    }
    let expected = match current_server_bin_meta(repo_root, profile, features) {
        Ok(expected) => expected,
        Err(reason) => return Ok(ServerBinCheck::Fallback { path, reason }),
    };
    check_server_bin_for_reuse_with_expected(
        Some(path.as_os_str()),
        Some(path.as_os_str()),
        &expected,
    )
}

#[cfg(target_os = "macos")]
const LIBRARY_PATH_VAR: &str = "DYLD_FALLBACK_LIBRARY_PATH";
#[cfg(not(target_os = "macos"))]
const LIBRARY_PATH_VAR: &str = "LD_LIBRARY_PATH";

#[derive(Debug, Clone)]
pub struct TestBinaries {
    binaries: Vec<TestBinary>,
}

#[derive(Debug, Clone)]
pub(crate) struct TestBinary {
    package: String,
    version: String,
    test_target: Option<String>,
    manifest_dir: PathBuf,
    path: PathBuf,
    out_dir: Option<PathBuf>,
    bin_exes: Vec<(String, PathBuf)>,
    library_dirs: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct BinaryList {
    rust_build_meta: BuildMeta,
    rust_binaries: BTreeMap<String, ListedBinary>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct BuildMeta {
    target_directory: PathBuf,
    base_output_directories: Vec<PathBuf>,
    linked_paths: Vec<PathBuf>,
    build_script_out_dirs: BTreeMap<String, PathBuf>,
    non_test_binaries: BTreeMap<String, Vec<NonTestBinary>>,
    platforms: Platforms,
}

#[derive(Deserialize)]
struct NonTestBinary {
    name: String,
    kind: String,
    path: PathBuf,
}

#[derive(Deserialize)]
struct Platforms {
    host: HostPlatform,
}

#[derive(Deserialize)]
struct HostPlatform {
    libdir: Libdir,
}

#[derive(Deserialize)]
struct Libdir {
    path: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ListedBinary {
    binary_id: String,
    binary_name: String,
    package_id: String,
    kind: String,
    binary_path: PathBuf,
}

impl TestBinaries {
    pub fn load(
        list_files: &OsStr,
        built_tree: Option<&OsStr>,
        repo_root: &Path,
    ) -> Result<Self, String> {
        require_built_from(built_tree, repo_root)?;
        let mut binaries: Vec<TestBinary> = Vec::new();
        for file in std::env::split_paths(list_files) {
            let shown = file.display();
            let raw = fs::read_to_string(&file)
                .map_err(|e| format!("read test binary list `{shown}` failed: {e}"))?;
            let listed =
                parse_binary_list(&raw).map_err(|e| format!("test binary list `{shown}`: {e}"))?;
            for binary in listed {
                if !binary.path.is_file() {
                    return Err(format!(
                        "test binary list `{shown}`: missing executable `{}`",
                        binary.path.display()
                    ));
                }
                if binaries.iter().any(|seen| {
                    seen.package == binary.package && seen.test_target == binary.test_target
                }) {
                    return Err(format!(
                        "test binary list `{shown}`: `{}` target `{}` is listed twice",
                        binary.package,
                        binary.test_target.as_deref().unwrap_or("lib")
                    ));
                }
                binaries.push(binary);
            }
        }
        Ok(Self { binaries })
    }

    pub(crate) fn find(&self, package: &str, test_target: Option<&str>) -> Option<&TestBinary> {
        self.binaries
            .iter()
            .find(|b| b.package == package && b.test_target.as_deref() == test_target)
    }
}

impl TestBinary {
    pub(crate) fn command(&self, crate_dir: &Path) -> Result<Command, String> {
        let same_tree = fs::canonicalize(&self.manifest_dir)
            .ok()
            .zip(fs::canonicalize(crate_dir).ok())
            .is_some_and(|(listed, wanted)| listed == wanted);
        if !same_tree {
            return Err(format!(
                "listed test binary of `{}` was built from `{}`, not `{}`",
                self.package,
                self.manifest_dir.display(),
                crate_dir.display()
            ));
        }
        let mut cmd = Command::new(&self.path);
        remove_cargo_package_env(&mut cmd);
        let mut version = self.version.split(['.', '-', '+']);
        let mut part = || version.next().unwrap_or_default();
        let (major, minor, patch) = (part(), part(), part());
        let pre = self
            .version
            .split('+')
            .next()
            .and_then(|v| v.split_once('-'))
            .map_or("", |(_, pre)| pre);
        cmd.current_dir(&self.manifest_dir)
            .env(
                "CARGO",
                std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
            )
            .env("CARGO_MANIFEST_DIR", &self.manifest_dir)
            .env("CARGO_MANIFEST_PATH", self.manifest_dir.join("Cargo.toml"))
            .env("CARGO_PKG_NAME", &self.package)
            .env("CARGO_PKG_VERSION", &self.version)
            .env("CARGO_PKG_VERSION_MAJOR", major)
            .env("CARGO_PKG_VERSION_MINOR", minor)
            .env("CARGO_PKG_VERSION_PATCH", patch)
            .env("CARGO_PKG_VERSION_PRE", pre);
        if let Some(out_dir) = &self.out_dir {
            cmd.env("OUT_DIR", out_dir);
        }
        for (name, path) in &self.bin_exes {
            cmd.env(format!("CARGO_BIN_EXE_{name}"), path);
        }
        let inherited = std::env::var_os(LIBRARY_PATH_VAR)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(default_library_path);
        let library_path = std::env::join_paths(
            self.library_dirs
                .iter()
                .cloned()
                .chain(std::env::split_paths(&inherited).filter(|p| !p.as_os_str().is_empty())),
        )
        .map_err(|e| format!("join {LIBRARY_PATH_VAR} failed: {e}"))?;
        cmd.env(LIBRARY_PATH_VAR, library_path);
        Ok(cmd)
    }
}

fn default_library_path() -> OsString {
    if !cfg!(target_os = "macos") {
        return OsString::new();
    }
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("lib"));
    let dirs = home
        .into_iter()
        .chain(["/usr/local/lib", "/usr/lib"].map(PathBuf::from));
    std::env::join_paths(dirs).unwrap_or_default()
}

pub fn worktree_tree_hash(repo_root: &Path) -> Result<String, String> {
    let index = git_path(repo_root, "index")?;
    let objects = git_path(repo_root, "objects")?;
    let scratch = tempfile::tempdir().map_err(|e| format!("create temporary index dir: {e}"))?;
    let scratch_index = scratch.path().join("index");
    let scratch_objects = scratch.path().join("objects");
    fs::create_dir(&scratch_objects).map_err(|e| format!("create temporary object dir: {e}"))?;
    if index.is_file() {
        copy_keeping_modified_time(&index, &scratch_index)
            .map_err(|e| format!("copy `{}`: {e}", index.display()))?;
    }
    let in_scratch = |args: &[&str]| {
        let mut cmd = git_command(repo_root);
        cmd.env("GIT_INDEX_FILE", &scratch_index)
            .env("GIT_OBJECT_DIRECTORY", &scratch_objects)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects);
        git_stdout(cmd, args)
    };
    in_scratch(&["add", "-A"])?;
    in_scratch(&["write-tree"])
}

fn copy_keeping_modified_time(from: &Path, to: &Path) -> std::io::Result<()> {
    let modified = fs::metadata(from)?.modified()?;
    fs::copy(from, to)?;
    fs::File::options()
        .write(true)
        .open(to)?
        .set_modified(modified)
}

fn git_command(repo_root: &Path) -> Command {
    let mut cmd = Command::new("git");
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
    let shown = args.join(" ");
    let out = cmd
        .args(args)
        .output()
        .map_err(|e| format!("git {shown} exec failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {shown} exited {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_path(repo_root: &Path, name: &str) -> Result<PathBuf, String> {
    git_stdout(
        git_command(repo_root),
        &["rev-parse", "--path-format=absolute", "--git-path", name],
    )
    .map(PathBuf::from)
}

fn require_built_from(built_tree: Option<&OsStr>, repo_root: &Path) -> Result<(), String> {
    let current = worktree_tree_hash(repo_root)?;
    let built = built_tree.map(|tree| tree.to_string_lossy());
    let problem = match built.as_deref() {
        None => "no source tree hash came with the listed test binaries",
        Some(tree)
            if tree.len() != 40
                || !tree.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            "the source tree hash of the listed test binaries is not 40 lowercase hex characters"
        }
        Some(tree) if tree != current => {
            "the listed test binaries were built from another source tree"
        }
        Some(_) => return Ok(()),
    };
    Err(format!(
        "{problem} (built from `{}`, this worktree `{current}`)",
        built.as_deref().unwrap_or("unset")
    ))
}

pub(crate) fn remove_cargo_package_env(cmd: &mut Command) {
    for (name, _) in std::env::vars_os() {
        if name
            .to_str()
            .is_some_and(|n| n.starts_with("CARGO_MANIFEST_") || n.starts_with("CARGO_PKG_"))
        {
            cmd.env_remove(name);
        }
    }
}

fn parse_binary_list(raw: &str) -> Result<Vec<TestBinary>, String> {
    let list: BinaryList = serde_json::from_str(raw).map_err(|e| format!("parse failed: {e}"))?;
    let meta = list.rust_build_meta;
    let library_dirs: Vec<PathBuf> = meta
        .linked_paths
        .iter()
        .cloned()
        .chain(
            meta.base_output_directories
                .iter()
                .flat_map(|base| [base.join("deps"), base.clone()]),
        )
        .map(|dir| meta.target_directory.join(dir))
        .chain(meta.platforms.host.libdir.path.clone())
        .collect();
    let mut binaries = Vec::new();
    for listed in list.rust_binaries.into_values() {
        let test_target = match listed.kind.as_str() {
            "lib" | "proc-macro" => None,
            "test" => Some(listed.binary_name),
            _ => continue,
        };
        let package = listed
            .binary_id
            .split("::")
            .next()
            .unwrap_or_default()
            .to_string();
        let (manifest_dir, version) = parse_path_package_id(&listed.package_id)
            .ok_or_else(|| format!("unsupported package id `{}`", listed.package_id))?;
        let bin_exes = match test_target {
            None => Vec::new(),
            Some(_) => meta
                .non_test_binaries
                .get(&listed.package_id)
                .into_iter()
                .flatten()
                .filter(|bin| bin.kind == "bin-exe")
                .map(|bin| (bin.name.clone(), meta.target_directory.join(&bin.path)))
                .collect(),
        };
        binaries.push(TestBinary {
            package,
            version,
            test_target,
            manifest_dir,
            path: listed.binary_path,
            out_dir: meta
                .build_script_out_dirs
                .get(&listed.package_id)
                .map(|dir| meta.target_directory.join(dir)),
            bin_exes,
            library_dirs: library_dirs.clone(),
        });
    }
    if binaries.is_empty() {
        return Err("no lib or integration test binary".to_string());
    }
    Ok(binaries)
}

fn parse_path_package_id(package_id: &str) -> Option<(PathBuf, String)> {
    let (source, spec) = package_id.strip_prefix("path+file://")?.rsplit_once('#')?;
    let version = spec.rsplit_once('@').map_or(spec, |(_, version)| version);
    let mut bytes = Vec::with_capacity(source.len());
    let mut rest = source.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let escaped = (byte == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(decoded) => {
                bytes.push(decoded);
                rest = &tail[2..];
            }
            None => {
                bytes.push(byte);
                rest = tail;
            }
        }
    }
    Some((
        PathBuf::from(String::from_utf8(bytes).ok()?),
        version.to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    const NEXTEST_0_9_154_LIST: &str = r#"{
      "rust-build-meta": {
        "target-directory": "/re po/server-rs/target",
        "build-directory": "/re po/server-rs/target",
        "base-output-directories": ["debug"],
        "non-test-binaries": {"path+file:///re%20po/server-rs/crates/af-desk-server#0.1.0": [
          {"name": "af-desk-server", "kind": "bin-exe", "path": "debug/af-desk-server", "build-platform": "target"}
        ]},
        "build-script-out-dirs": {},
        "build-script-info": {},
        "linked-paths": ["debug/build/ring-fc2ce107333b083d/out"],
        "platforms": {"host": {"platform": {"triple": "aarch64-apple-darwin", "target-features": "unknown"}, "libdir": {"status": "available", "path": "/rust/lib"}}, "targets": []},
        "target-platforms": [{"triple": "aarch64-apple-darwin", "target-features": "unknown"}],
        "target-platform": null
      },
      "rust-binaries": {
        "af-desk-server": {"binary-id": "af-desk-server", "binary-name": "af_desk_server", "package-id": "path+file:///re%20po/server-rs/crates/af-desk-server#0.1.0", "kind": "lib", "binary-path": "/re po/server-rs/target/debug/deps/af_desk_server-ce555377f2a6af5a", "build-platform": "target"},
        "af-desk-server::all": {"binary-id": "af-desk-server::all", "binary-name": "all", "package-id": "path+file:///re%20po/server-rs/crates/af-desk-server#0.1.0", "kind": "test", "binary-path": "/re po/server-rs/target/debug/deps/all-cee9af05585caa02", "build-platform": "target"},
        "af-desk-server::bin/af-desk-server": {"binary-id": "af-desk-server::bin/af-desk-server", "binary-name": "af-desk-server", "package-id": "path+file:///re%20po/server-rs/crates/af-desk-server#0.1.0", "kind": "bin", "binary-path": "/re po/server-rs/target/debug/deps/af_desk_server-19c1e0c5b4a0f0aa", "build-platform": "target"}
      }
    }"#;

    #[test]
    fn a_real_nextest_list_yields_lib_and_integration_test_binaries() {
        let listed = super::parse_binary_list(NEXTEST_0_9_154_LIST).expect("parse");
        let [lib, all] = listed.as_slice() else {
            panic!("expected lib and all, got {listed:?}");
        };
        assert_eq!(
            (lib.package.as_str(), &lib.test_target),
            ("af-desk-server", &None)
        );
        assert_eq!(all.test_target.as_deref(), Some("all"));
        assert_eq!(all.version, "0.1.0");
        assert_eq!(
            all.manifest_dir,
            Path::new("/re po/server-rs/crates/af-desk-server")
        );
        assert_eq!(
            all.bin_exes,
            [(
                "af-desk-server".to_string(),
                PathBuf::from("/re po/server-rs/target/debug/af-desk-server")
            )]
        );
        assert!(lib.bin_exes.is_empty());
        assert_eq!(
            all.library_dirs,
            [
                "/re po/server-rs/target/debug/build/ring-fc2ce107333b083d/out",
                "/re po/server-rs/target/debug/deps",
                "/re po/server-rs/target/debug",
                "/rust/lib",
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn package_ids_outside_a_local_path_are_refused() {
        assert_eq!(
            super::parse_path_package_id("path+file:///repo/dir#other-name@1.2.3"),
            Some((PathBuf::from("/repo/dir"), "1.2.3".to_string()))
        );
        assert_eq!(
            super::parse_path_package_id(
                "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.0"
            ),
            None
        );
    }

    fn sample_meta(features: &[&str]) -> super::ServerBinMeta {
        super::ServerBinMeta {
            schema_version: super::SERVER_BIN_META_SCHEMA_VERSION,
            worktree_tree: "a".repeat(40),
            cargo_lock_sha256: "b".repeat(64),
            rustc_version: "rustc 1.88.0 (test)".to_string(),
            profile: "debug".to_string(),
            features: features.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn make_fake_bin(path: &Path) {
        std::fs::write(path, "#!/bin/sh\nexit 0\n").expect("write fake bin");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
                .expect("chmod fake bin");
        }
    }

    #[test]
    fn server_bin_env_consistency_accepts_match_and_rejects_mismatch() {
        use std::ffi::OsStr;

        assert_eq!(
            super::resolve_server_bin_env_values(None, None).expect("both unset"),
            None
        );
        assert_eq!(
            super::resolve_server_bin_env_values(Some(OsStr::new("  ")), Some(OsStr::new("")))
                .expect("blank ignored"),
            None
        );
        assert_eq!(
            super::resolve_server_bin_env_values(Some(OsStr::new("  /a/srv  ")), None)
                .expect("trimmed primary"),
            Some(PathBuf::from("/a/srv"))
        );
        assert_eq!(
            super::resolve_server_bin_env_values(
                Some(OsStr::new(" /same/srv ")),
                Some(OsStr::new("/same/srv\n"))
            )
            .expect("trimmed exact match"),
            Some(PathBuf::from("/same/srv"))
        );
        assert_eq!(
            super::resolve_server_bin_env_values(Some(OsStr::new("/a/srv")), None)
                .expect("primary only"),
            Some(PathBuf::from("/a/srv"))
        );
        assert_eq!(
            super::resolve_server_bin_env_values(None, Some(OsStr::new("/b/srv")))
                .expect("alias only"),
            Some(PathBuf::from("/b/srv"))
        );
        assert_eq!(
            super::resolve_server_bin_env_values(
                Some(OsStr::new("/same/srv")),
                Some(OsStr::new("/same/srv"))
            )
            .expect("exact match"),
            Some(PathBuf::from("/same/srv"))
        );

        let err = super::resolve_server_bin_env_values(
            Some(OsStr::new("/a/srv")),
            Some(OsStr::new("/b/srv")),
        )
        .expect_err("mismatch must fail");
        assert!(err.contains("AFDESK_SERVER_BIN"), "{err}");
        assert!(err.contains("AF_DESK_SERVER_BIN"), "{err}");

        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let real = dir.path().join("af-desk-server");
            let link = dir.path().join("af-desk-server-link");
            make_fake_bin(&real);
            std::os::unix::fs::symlink(&real, &link).expect("symlink");
            let resolved = super::resolve_server_bin_env_values(
                Some(real.as_os_str()),
                Some(link.as_os_str()),
            )
            .expect("canonical symlink match");
            assert_eq!(resolved, Some(real));
        }
    }

    #[test]
    fn server_bin_meta_validation_checks_features_tree_lock_rustc_and_profile() {
        let plain = sample_meta(&[]);
        super::validate_server_bin_meta(&plain, &plain).expect("plain matches plain");

        let mut test_support = sample_meta(&["test-support"]);
        assert_eq!(
            super::ServerBinFeatures::from_list(&test_support.features),
            super::ServerBinFeatures::TestSupport
        );
        let err = super::validate_server_bin_meta(&test_support, &plain).expect_err("feature diff");
        assert!(err.contains("features mismatch"), "{err}");

        let synthetic = sample_meta(&["synthetic-provider"]);
        assert!(matches!(
            super::ServerBinFeatures::from_list(&synthetic.features),
            super::ServerBinFeatures::Extra(_)
        ));
        let err = super::validate_server_bin_meta(&synthetic, &test_support)
            .expect_err("synthetic vs test-support");
        assert!(err.contains("features mismatch"), "{err}");

        test_support.features = vec!["test-support".to_string(), "test-support".to_string()];
        let expected_ts = sample_meta(&["test-support"]);
        super::validate_server_bin_meta(&test_support, &expected_ts)
            .expect("normalized duplicate feature matches");

        let mut stale_tree = sample_meta(&[]);
        stale_tree.worktree_tree = "c".repeat(40);
        assert!(
            super::validate_server_bin_meta(&stale_tree, &plain)
                .expect_err("tree diff")
                .contains("worktreeTree mismatch")
        );

        let mut stale_lock = sample_meta(&[]);
        stale_lock.cargo_lock_sha256 = "d".repeat(64);
        assert!(
            super::validate_server_bin_meta(&stale_lock, &plain)
                .expect_err("lock diff")
                .contains("cargoLockSha256 mismatch")
        );

        let mut diff_rustc = sample_meta(&[]);
        diff_rustc.rustc_version = "rustc 1.87.0 (other)".to_string();
        assert!(
            super::validate_server_bin_meta(&diff_rustc, &plain)
                .expect_err("rustc diff")
                .contains("rustcVersion mismatch")
        );

        let mut diff_profile = sample_meta(&[]);
        diff_profile.profile = "release".to_string();
        assert!(
            super::validate_server_bin_meta(&diff_profile, &plain)
                .expect_err("profile diff")
                .contains("profile mismatch")
        );

        let mut bad_schema = sample_meta(&[]);
        bad_schema.schema_version = 99;
        assert!(
            super::validate_server_bin_meta(&bad_schema, &plain)
                .expect_err("schema diff")
                .contains("schemaVersion")
        );
    }

    #[test]
    fn check_server_bin_for_reuse_falls_back_on_stale_or_missing_and_rejects_mismatch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bin = dir.path().join("af-desk-server");
        let other = dir.path().join("other-server");
        make_fake_bin(&bin);
        make_fake_bin(&other);
        let expected = sample_meta(&[]);

        assert_eq!(
            super::check_server_bin_for_reuse_with_expected(None, None, &expected)
                .expect("missing"),
            super::ServerBinCheck::Missing
        );
        assert!(
            super::check_server_bin_for_reuse_with_expected(
                Some(bin.as_os_str()),
                Some(other.as_os_str()),
                &expected
            )
            .is_err()
        );
        assert_eq!(
            super::check_server_bin_for_reuse_with_expected(Some(bin.as_os_str()), None, &expected)
                .expect("no sidecar"),
            super::ServerBinCheck::Reuse(bin.clone())
        );

        let missing = dir.path().join("does-not-exist");
        assert!(matches!(
            super::check_server_bin_for_reuse_with_expected(
                Some(missing.as_os_str()),
                None,
                &expected
            )
            .expect("missing executable falls back"),
            super::ServerBinCheck::Fallback { .. }
        ));

        let meta_path = super::server_bin_meta_path(&bin);
        std::fs::write(
            &meta_path,
            serde_json::to_string(&expected).expect("serialize meta"),
        )
        .expect("write meta");
        assert_eq!(
            super::check_server_bin_for_reuse_with_expected(
                Some(bin.as_os_str()),
                Some(bin.as_os_str()),
                &expected
            )
            .expect("valid sidecar"),
            super::ServerBinCheck::Reuse(bin.clone())
        );

        let wrong_features = sample_meta(&["synthetic-provider"]);
        std::fs::write(
            &meta_path,
            serde_json::to_string(&wrong_features).expect("serialize wrong meta"),
        )
        .expect("write wrong meta");
        match super::check_server_bin_for_reuse_with_expected(
            Some(bin.as_os_str()),
            None,
            &expected,
        )
        .expect("mismatched sidecar falls back")
        {
            super::ServerBinCheck::Fallback { reason, .. } => {
                assert!(reason.contains("features mismatch"), "{reason}");
            }
            other => panic!("expected fallback, got {other:?}"),
        }

        std::fs::write(&meta_path, "{broken-json").expect("write broken meta");
        assert!(matches!(
            super::check_server_bin_for_reuse_with_expected(Some(bin.as_os_str()), None, &expected)
                .expect("corrupt sidecar falls back"),
            super::ServerBinCheck::Fallback { .. }
        ));

        #[cfg(unix)]
        {
            let link = dir.path().join("af-desk-server-symlink");
            std::os::unix::fs::symlink(&bin, &link).expect("symlink");
            std::fs::write(
                &meta_path,
                serde_json::to_string(&wrong_features).expect("serialize wrong meta"),
            )
            .expect("write wrong meta");
            match super::check_server_bin_for_reuse_with_expected(
                Some(link.as_os_str()),
                None,
                &expected,
            )
            .expect("symlink resolves real target sidecar")
            {
                super::ServerBinCheck::Fallback { reason, .. } => {
                    assert!(reason.contains("features mismatch"), "{reason}");
                }
                other => panic!("expected fallback for symlink target sidecar, got {other:?}"),
            }
        }
    }
}
