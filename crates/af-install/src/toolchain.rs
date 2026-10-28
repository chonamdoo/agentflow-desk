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
use std::os::unix::fs::PermissionsExt;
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

/// First line of `<path> --version` (stdout, else stderr), bounded in time.
fn probe_version(path: &Path) -> Option<String> {
    let mut child = Command::new(path)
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

fn pin(path: &Path) -> Value {
    let digest = fs::read(path).map(|b| crate::fsutil::sha256_hex(&b)).ok();
    json!({
        "path": path.to_string_lossy(),
        "version": probe_version(path),
        "sha256": digest,
    })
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
            out.insert((*name).to_owned(), pin(&real));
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
                found = pin(&real);
                break 'search;
            }
        }
        out.insert((*name).to_owned(), found);
    }
    Ok(Value::Object(out))
}
