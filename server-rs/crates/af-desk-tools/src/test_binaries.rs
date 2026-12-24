#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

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
}
