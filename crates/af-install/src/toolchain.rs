//! Host toolchain and provider CLI pins (design §13 grades (ii)·(iv),
//! packaging r1 §4.5 G6, #200).
//!
//! Candidates come from the inherited PATH (or `--toolchain name=<abs>`).
//! A candidate whose realpath is inside the target checkout, a registered
//! worktree, the runtime root, the central workspace root or any
//! `node_modules/` is never a candidate and never runs. The surviving
//! candidate runs `--version` only, through the canonical path that was
//! checked (the checked path is the executed and recorded path); the pin is
//! path + version + digest and nothing blocks on it.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Toolchain entries and the executable names tried for each.
pub const TOOLCHAIN: [(&str, &[&str]); 4] = [
    ("git", &["git"]),
    ("uv", &["uv"]),
    ("python", &["python3", "python"]),
    ("node", &["node"]),
];

/// Directory toolchain entries (§32.x feat/1a-jvm-android-verify): pinned
/// only by an explicit `--toolchain <name>=<dir>`, never searched on PATH.
/// `java` is a JAVA_HOME (`bin/java` executable), `android-sdk` an SDK root.
pub const DIR_TOOLCHAIN: [&str; 2] = ["java", "android-sdk"];

/// Executable toolchain entries pinned only by an explicit `--toolchain
/// <name>=<abs path>`, never searched on PATH (§32.x
/// `feat/1b-skill-sources`): `curl` fetches an `https://` team skill
/// tarball — a network tool the user opts into, grade (ii) like git.
pub const EXPLICIT_TOOLCHAIN: [(&str, &[&str]); 1] = [("curl", &["curl"])];

/// Provider CLIs (1a records them; only Claude is a 1a host).
pub const PROVIDERS: [(&str, &[&str]); 3] = [
    ("claude", &["claude"]),
    ("codex", &["codex"]),
    ("omp", &["omp"]),
];

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Roots no candidate may live under.
pub struct Excluded {
    pub roots: Vec<PathBuf>,
}

impl Excluded {
    pub fn contains(&self, real: &Path) -> Option<PathBuf> {
        if real.components().any(|c| c.as_os_str() == "node_modules") {
            return Some(PathBuf::from("node_modules"));
        }
        self.roots.iter().find(|r| real.starts_with(r)).cloned()
    }
}

/// The checkouts registered in `<common>/worktrees/*/gitdir`.
pub fn registered_worktrees(common: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(common.join("worktrees")) {
        for entry in entries.flatten() {
            if let Ok(text) = fs::read_to_string(entry.path().join("gitdir"))
                && let Some(parent) = Path::new(text.trim_end()).parent()
            {
                out.push(fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf()));
            }
        }
    }
    out
}

fn executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn checked_path(name: &str, choice: &Path, excluded: &Excluded) -> Result<PathBuf, String> {
    let real = fs::canonicalize(choice)
        .map_err(|e| format!("--toolchain {name}={}: {e}", choice.display()))?;
    if let Some(root) = excluded.contains(&real) {
        return Err(format!(
            "--toolchain {name}={} is inside {} (target or managed root)",
            choice.display(),
            root.display()
        ));
    }
    let why = if DIR_TOOLCHAIN.contains(&name) {
        if !real.is_dir() {
            Some("is not a directory")
        } else if name == "java" && !executable(&real.join("bin/java")) {
            Some("is not a JAVA_HOME (no executable bin/java)")
        } else {
            None
        }
    } else {
        (!executable(&real)).then_some("is not executable")
    };
    match why {
        Some(why) => Err(format!("--toolchain {name}={} {why}", choice.display())),
        None => Ok(real),
    }
}

pub(crate) fn install_choices(
    explicit: &BTreeMap<String, PathBuf>,
    inherited: &BTreeMap<String, PathBuf>,
    excluded: &Excluded,
) -> BTreeMap<String, PathBuf> {
    let mut choices = explicit.clone();
    for (name, path) in inherited {
        if !choices.contains_key(name)
            && let Ok(real) = checked_path(name, path, excluded)
        {
            choices.insert(name.clone(), real);
        }
    }
    choices
}

/// First line of `<path> --version` (stdout, else stderr), bounded in time.
fn probe_version(path: &Path) -> Option<String> {
    probe_version_command(&mut Command::new(path))
}

fn probe_version_command(cmd: &mut Command) -> Option<String> {
    let mut child = cmd
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    if text.trim().is_empty() {
        child.stderr.take()?.read_to_string(&mut text).ok()?;
    }
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

fn codex_version(path: &Path, excluded: &Excluded) -> Option<String> {
    let parent = fs::canonicalize(std::env::temp_dir()).ok()?;
    if excluded.contains(&parent).is_some() {
        return None;
    }
    let mut nonce = [0; 16];
    fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut nonce)
        .ok()?;
    let home = parent.join(format!(
        "af-codex-probe-{:032x}",
        u128::from_ne_bytes(nonce)
    ));
    fs::DirBuilder::new().mode(0o700).create(&home).ok()?;
    let version = probe_version_command(Command::new(path).env("CODEX_HOME", &home));
    fs::remove_dir_all(home).ok()?;
    version
}

fn pin(name: &str, path: &Path, excluded: &Excluded) -> Value {
    let digest = fs::read(path).map(|b| crate::fsutil::sha256_hex(&b)).ok();
    let version = if name == "codex" {
        codex_version(path, excluded)
    } else {
        probe_version(path)
    };
    json!({
        "path": path.to_string_lossy(),
        "version": version,
        "sha256": digest,
    })
}

#[cfg(target_os = "linux")]
pub const SYSTEMD_RUN_PATHS: [&str; 2] = ["/usr/bin/systemd-run", "/bin/systemd-run"];

/// 고정 시스템 경로의 OS 소유 ELF를 연다. 마지막 구성요소의 심볼릭 링크는 따라가지 않는다.
#[cfg(target_os = "linux")]
pub fn open_systemd_run(path: &Path) -> std::io::Result<fs::File> {
    use std::io::{Error, Seek};
    use std::os::unix::fs::MetadataExt;

    if !SYSTEMD_RUN_PATHS
        .iter()
        .any(|candidate| path == Path::new(candidate))
    {
        return Err(Error::other("invalid systemd-run pin path"));
    }
    let fd = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )?;
    let mut file = fs::File::from(fd);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o6022 != 0 || meta.mode() & 0o111 == 0 {
        return Err(Error::other("systemd-run is not an OS-owned executable"));
    }
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    if magic != *b"\x7fELF" {
        return Err(Error::other("systemd-run is not an ELF executable"));
    }
    file.rewind()?;
    Ok(file)
}

#[cfg(target_os = "linux")]
pub(crate) fn probe_systemd_run(excluded: &Excluded) -> Value {
    use std::os::fd::AsRawFd;

    for candidate in SYSTEMD_RUN_PATHS {
        let Ok(path) = fs::canonicalize(candidate) else {
            continue;
        };
        if excluded.contains(&path).is_some() {
            continue;
        }
        let Ok(mut file) = open_systemd_run(&path) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            continue;
        }
        let version = probe_version_command(
            Command::new(format!("/proc/self/fd/{}", file.as_raw_fd())).env_clear(),
        );
        return json!({"path": path, "version": version, "sha256": crate::fsutil::sha256_hex(&bytes)});
    }
    Value::Null
}

/// Pins for `entries`; `explicit` holds `--toolchain name=<abs>` choices
/// (checked against the same exclusions; an excluded explicit choice is an
/// error).
pub fn probe(
    entries: &[(&str, &[&str])],
    path_var: Option<&str>,
    explicit: &BTreeMap<String, PathBuf>,
    excluded: &Excluded,
) -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    for (name, executables) in entries {
        if let Some(choice) = explicit.get(*name) {
            let real = fs::canonicalize(choice)
                .map_err(|e| format!("--toolchain {name}={}: {e}", choice.display()))?;
            if let Some(root) = excluded.contains(&real) {
                return Err(format!(
                    "--toolchain {name}={} is inside {} (target or managed root)",
                    choice.display(),
                    root.display()
                ));
            }
            if !executable(&real) {
                return Err(format!(
                    "--toolchain {name}={} is not executable",
                    choice.display()
                ));
            }
            out.insert((*name).to_owned(), pin(name, &real, excluded));
            continue;
        }
        let mut found = Value::Null;
        'search: for dir in path_var
            .unwrap_or("")
            .split(':')
            .filter(|d| d.starts_with('/'))
        {
            for exe in *executables {
                let candidate = Path::new(dir).join(exe);
                if !executable(&candidate) {
                    continue;
                }
                let Ok(real) = fs::canonicalize(&candidate) else {
                    continue;
                };
                if excluded.contains(&real).is_some() {
                    continue;
                }
                found = pin(name, &real, excluded);
                break 'search;
            }
        }
        out.insert((*name).to_owned(), found);
    }
    Ok(Value::Object(out))
}

/// Whether `path` is a top-level `/etc/java-<x>` entry (the only place a
/// JDK's configuration symlinks may widen the verify read set to).
pub fn is_etc_java(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(parts.next(), Some(std::path::Component::RootDir))
        && parts.next().is_some_and(|c| c.as_os_str() == "etc")
        && parts.next().is_some_and(|c| {
            c.as_os_str()
                .to_str()
                .is_some_and(|n| n.len() > "java-".len() && n.starts_with("java-"))
        })
        && parts.next().is_none()
}

/// The `/etc/java-<x>` entries the symlinks under `home/conf` and
/// `home/lib` (depth ≤ 3, directory symlinks not followed) point into,
/// read lexically from the link targets; sorted, deduplicated, existence
/// not checked.
pub fn etc_java_targets(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(home.join("conf"), 0), (home.join("lib"), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth < 2 {
                stack.push((entry.path(), depth + 1));
            } else if kind.is_symlink()
                && let Ok(target) = fs::read_link(entry.path())
            {
                let absolute = if target.is_absolute() {
                    target
                } else {
                    dir.join(target)
                };
                let mut lexical = PathBuf::new();
                for c in absolute.components() {
                    match c {
                        std::path::Component::ParentDir => {
                            lexical.pop();
                        }
                        std::path::Component::CurDir => {}
                        other => lexical.push(other.as_os_str()),
                    }
                }
                let top: PathBuf = lexical.components().take(3).collect();
                if is_etc_java(&top) && !out.contains(&top) {
                    out.push(top);
                }
            }
        }
    }
    af_core::sort::ord(&mut out);
    out
}

/// The read directories of a directory pin: the pin itself, and for `java`
/// the existing `/etc/java-*` entries its symlinks point into (their
/// canonical path must still be such an entry).
pub fn read_dirs(name: &str, path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if name == "java" {
        for etc in etc_java_targets(path) {
            if let Ok(real) = fs::canonicalize(&etc)
                && real.is_dir()
                && is_etc_java(&real)
                && !out.contains(&real)
            {
                out.push(real);
            }
        }
    }
    out
}

/// Pins for the directory toolchain entries named in `explicit` (only
/// those; nothing is searched). Checked against the same exclusions as
/// executables; a refused choice is an error.
/// Pins of [`EXPLICIT_TOOLCHAIN`] entries given with `--toolchain` (the
/// same checks as an explicit PATH entry); absent ones are not recorded.
pub fn probe_explicit(
    explicit: &BTreeMap<String, PathBuf>,
    excluded: &Excluded,
) -> Result<Vec<(String, Value)>, String> {
    let given: Vec<(&str, &[&str])> = EXPLICIT_TOOLCHAIN
        .iter()
        .filter(|(n, _)| explicit.contains_key(*n))
        .copied()
        .collect();
    let pins = probe(&given, None, explicit, excluded)?;
    Ok(pins
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default())
}

pub fn probe_dirs(
    explicit: &BTreeMap<String, PathBuf>,
    excluded: &Excluded,
) -> Result<Vec<(String, Value)>, String> {
    let mut out = Vec::new();
    for name in DIR_TOOLCHAIN {
        let Some(choice) = explicit.get(name) else {
            continue;
        };
        let real = fs::canonicalize(choice)
            .map_err(|e| format!("--toolchain {name}={}: {e}", choice.display()))?;
        if let Some(root) = excluded.contains(&real) {
            return Err(format!(
                "--toolchain {name}={} is inside {} (target or managed root)",
                choice.display(),
                root.display()
            ));
        }
        if !real.is_dir() {
            return Err(format!(
                "--toolchain {name}={} is not a directory",
                choice.display()
            ));
        }
        let dirs: Vec<Value> = read_dirs(name, &real)
            .iter()
            .map(|d| json!(d.to_string_lossy()))
            .collect();
        let pin = if name == "java" {
            let java = real.join("bin").join("java");
            if !executable(&java) {
                return Err(format!(
                    "--toolchain java={} is not a JAVA_HOME (no executable bin/java)",
                    choice.display()
                ));
            }
            json!({
                "path": real.to_string_lossy(),
                "version": probe_version(&java),
                "sha256": fs::read(&java).map(|b| crate::fsutil::sha256_hex(&b)).ok(),
                "read_dirs": dirs,
            })
        } else {
            json!({"path": real.to_string_lossy(), "version": null, "sha256": null, "read_dirs": dirs})
        };
        out.push((name.to_owned(), pin));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_version_probe_uses_a_disposable_private_home_and_keeps_the_pin() {
        let bin = std::env::temp_dir().join(format!("af-test-probe-{}", std::process::id()));
        fs::create_dir(&bin).unwrap();
        let exe = bin.join("codex");
        let script = r#"#!/bin/sh
test "$#" = 1 && test "$1" = --version || exit 1
test -n "$CODEX_HOME" && test "$CODEX_HOME" != "$HOME" || exit 1
printf '%s' "$CODEX_HOME"
"#;
        fs::write(&exe, script).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        let explicit = BTreeMap::from([("codex".to_owned(), exe.clone())]);
        let excluded = Excluded { roots: vec![] };
        let name = [("codex", &["codex"][..])];
        let search = bin.to_str().unwrap();
        for choices in [&explicit, &BTreeMap::new()] {
            let pins = probe(&name, Some(search), choices, &excluded).unwrap();
            let pin = &pins["codex"];
            assert_eq!(pin["path"], json!(exe.canonicalize().unwrap()));
            assert_eq!(pin["sha256"], crate::fsutil::sha256_hex(script.as_bytes()));
            let home = Path::new(
                pin["version"]
                    .as_str()
                    .expect("probe must report its private directory"),
            );
            assert!(home.is_absolute());
            assert!(!home.exists());
        }
        fs::remove_dir_all(bin).unwrap();
    }

    #[test]
    fn only_etc_java_link_targets_widen_the_read_dirs() {
        let base = std::env::temp_dir().join(format!("af-etc-java-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let home = base.join("jdk");
        fs::create_dir_all(home.join("conf/security")).unwrap();
        fs::create_dir_all(home.join("lib/deep/er/still")).unwrap();
        let link = |at: &str, to: &str| std::os::unix::fs::symlink(to, home.join(at)).unwrap();
        link("conf/net.properties", "/etc/java-77-fixture/net.properties");
        link(
            "conf/security/java.security",
            "/etc/java-77-fixture/security/java.security",
        );
        // A relative link that climbs to `/` from `home/lib`.
        let up = "../".repeat(home.join("lib").components().count() - 1);
        link("lib/jvm.cfg", &format!("{up}etc/java-88-fixture/jvm.cfg"));
        link("conf/logging.properties", "/root/.ssh/id_rsa");
        link("conf/sound.properties", "/etc/javafoo/x");
        link("conf/swing.properties", "/etc/java-/x");
        link("lib/deep/er/still/x", "/etc/java-99-too-deep/x");
        let want = vec![
            PathBuf::from("/etc/java-77-fixture"),
            PathBuf::from("/etc/java-88-fixture"),
        ];
        assert_eq!(etc_java_targets(&home), want);
        // Missing entries never reach the read dirs.
        assert_eq!(read_dirs("java", &home), vec![home.clone()]);
        assert_eq!(read_dirs("android-sdk", &home), vec![home.clone()]);
        assert!(is_etc_java(Path::new("/etc/java-21-openjdk")));
        assert!(!is_etc_java(Path::new("/etc/java-21-openjdk/security")));
        assert!(!is_etc_java(Path::new("/etc/ssl")));
        let _ = fs::remove_dir_all(&base);
    }
}
