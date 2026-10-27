//! `af install` — the install transaction (packaging r1 §5.1; the order of
//! the steps is the contract).
//!
//! 1 arguments → 2 target (§4.6) → lease + durable active-run judgement →
//! existing installation (v1 refused, damage stops, an unfinished journal
//! resumes the same generation) → plan (receipt dispositions; an executable
//! asset that differs from its record stops here) → writes (journal →
//! binary → links → profiles/skills/templates → host registration → entry
//! link → exclude → gitconfig → receipt → kit.json = commit → journal
//! `committed`) → self-verification → report.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::{FlockOperation, OFlags, flock};
use serde_json::{Map, Value, json};

use crate::kitjson::{Installed, Layout};
use crate::{active, claude, exclude, fsutil, kitjson, skills, state_root, target, toolchain};

pub const USAGE: &str = "\
usage: af install [--root <dir>] [--profile <id>]... [--hosts claude|none|auto] [--no-hooks] [--ci]
                  [--toolchain <name>=<abs path>]... [--replace-managed-binary]
       af run install [same options]        af <dir> [same options]

Installs agent-flow into the git checkout <dir> (default: the checkout of the
working directory). A linked worktree is never installed: the leader
installation is reused. Nothing is written while a run is active.
";

/// The stage-1b options: recognised, refused in this release.
const LATER_OPTIONS: [&str; 4] = [
    "--force-managed",
    "--migrate-root-context",
    "--remove-v1-registrations",
    "--registration",
];

/// The controller-owned `GIT_CONFIG_GLOBAL` (design §7.2; #470).
pub const GITCONFIG: &str = "\
# agent-flow controller git configuration (managed by `af install`).
# Used as GIT_CONFIG_GLOBAL for the controller's own git calls.
[core]
\tfsmonitor = false
\thooksPath = /dev/null
[advice]
\tdetachedHead = false
";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub root: Option<String>,
    pub profiles: Vec<String>,
    pub claude: bool,
    pub hooks: bool,
    pub ci: bool,
    pub toolchain: BTreeMap<String, PathBuf>,
    pub replace_binary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    Help,
    Run(Options),
}

fn value_of(
    flag: &str,
    inline: Option<&str>,
    rest: &mut std::slice::Iter<'_, String>,
) -> Result<String, String> {
    let value = match inline {
        Some(v) => Some(v.to_owned()),
        None => rest.next().cloned(),
    };
    match value {
        Some(v) if !v.is_empty() && !v.starts_with('-') => Ok(v),
        _ => Err(format!("{flag} requires a value")),
    }
}

/// Parse `install` arguments. `--help`/`-h` anywhere is a question, never
/// an install, and wins over every other error (#187).
pub fn parse(args: &[String]) -> Result<Parsed, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(Parsed::Help);
    }
    let mut opts = Options {
        claude: true,
        hooks: true,
        ..Options::default()
    };
    let mut hosts_given = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v)),
            _ => (arg.as_str(), None),
        };
        match flag {
            "--root" => {
                if opts.root.is_some() {
                    return Err("--root given twice".to_owned());
                }
                opts.root = Some(value_of(flag, inline, &mut iter)?);
            }
            "--profile" => opts.profiles.push(value_of(flag, inline, &mut iter)?),
            "--hosts" => {
                hosts_given = true;
                opts.claude = match value_of(flag, inline, &mut iter)?.as_str() {
                    "claude" | "auto" => true,
                    "none" => false,
                    other => {
                        return Err(format!(
                            "--hosts {other}: stage 1a supports `claude` and `none`"
                        ));
                    }
                };
            }
            "--toolchain" => {
                let value = value_of(flag, inline, &mut iter)?;
                let (name, path) = value
                    .split_once('=')
                    .ok_or_else(|| format!("--toolchain {value}: expected <name>=<abs path>"))?;
                let known = toolchain::TOOLCHAIN
                    .iter()
                    .chain(toolchain::PROVIDERS.iter())
                    .any(|(n, _)| *n == name);
                if !known {
                    return Err(format!("--toolchain {name}: unknown tool"));
                }
                if !Path::new(path).is_absolute() {
                    return Err(format!(
                        "--toolchain {name}={path}: the path must be absolute"
                    ));
                }
                opts.toolchain.insert(name.to_owned(), PathBuf::from(path));
            }
            "--no-hooks" if inline.is_none() => opts.hooks = false,
            "--ci" if inline.is_none() => opts.ci = true,
            "--replace-managed-binary" if inline.is_none() => opts.replace_binary = true,
            f if LATER_OPTIONS.contains(&f) => {
                return Err(format!("{f} is not available in this release (stage 1b)"));
            }
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }
    if opts.ci && !hosts_given {
        opts.claude = false;
    }
    Ok(Parsed::Run(opts))
}

/// stdout, stderr and the exit code of one install.
#[derive(Debug, Default)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: u8,
}

impl Outcome {
    fn refuse(mut self, message: impl Into<String>) -> Outcome {
        self.stderr
            .push_str(&format!("af install: {}\n", message.into()));
        self.code = 2;
        self
    }
    fn fail(mut self, message: impl Into<String>) -> Outcome {
        self.stderr
            .push_str(&format!("af install: {}\n", message.into()));
        self.code = 1;
        self
    }
    fn say(&mut self, line: impl AsRef<str>) {
        self.stdout.push_str(line.as_ref());
        self.stdout.push('\n');
    }
    fn warn(&mut self, line: impl AsRef<str>) {
        self.stderr
            .push_str(&format!("af install: warning: {}\n", line.as_ref()));
    }
}

/// What runs the install: the origin binary.
pub struct Origin<'a> {
    pub path: &'a Path,
    pub bytes: &'a [u8],
    pub version: &'a str,
}

pub fn target_triple() -> String {
    let env = if cfg!(target_env = "musl") {
        "musl"
    } else {
        "gnu"
    };
    format!(
        "{}-unknown-{}-{env}",
        std::env::consts::ARCH,
        std::env::consts::OS
    )
}

/// The install lease: `<common>/agent-flow/install.lock`, created once and
/// never unlinked; the held fd must still be the file at that path (G8).
pub struct Lease {
    _file: File,
}

fn take_lease(layout: &Layout) -> Result<Lease, String> {
    fsutil::ensure_dirs(&layout.common, Path::new("agent-flow"), 0o700)
        .map_err(|e| format!("runtime root: {e}"))?;
    let path = layout.lock();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let held = file.metadata().map_err(|e| e.to_string())?;
    if !held.is_file() || held.uid() != rustix::process::geteuid().as_raw() {
        return Err(format!(
            "{} is not a lock file owned by this user",
            path.display()
        ));
    }
    flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(|_| {
        "another install or run creation holds the install lease; retry when it finishes".to_owned()
    })?;
    let now = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if now.ino() != held.ino() || now.dev() != held.dev() {
        return Err(format!(
            "{} was replaced; refusing to install",
            path.display()
        ));
    }
    Ok(Lease { _file: file })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Disposition {
    Write,
    Upgrade { backup: bool },
    Same,
    UserModified,
    Skip(String),
}

struct Asset {
    rel: String,
    bytes: &'static [u8],
    disposition: Disposition,
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match fsutil::read_regular(path) {
        Ok(None) => Ok(None),
        Ok(Some(bytes)) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| format!("{}: not JSON: {e}", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `git ls-files --error-unmatch <rel>` under the controller git
/// environment: whether `rel` is tracked.
fn tracked(git: Option<&str>, leader: &Path, layout: &Layout, rel: &str) -> Result<bool, String> {
    let Some(git) = git else {
        return Err("git was not found; cannot check that host files are untracked".to_owned());
    };
    let gitconfig = layout.gitconfig();
    let global = if gitconfig.is_file() {
        gitconfig.to_string_lossy().into_owned()
    } else {
        "/dev/null".to_owned()
    };
    let status = Command::new(git)
        .args(["ls-files", "--error-unmatch", "--", rel])
        .current_dir(leader)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", global)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("git: {e}"))?;
    Ok(status.success())
}

/// Backups live outside the mirrored trees (#157): `.agent-flow/backups/<generation>/…`.
fn backup_path(generation: u64, rel: &str) -> String {
    let inner = rel.strip_prefix(".agent-flow/").unwrap_or(rel);
    format!(".agent-flow/backups/{generation}/{inner}")
}

fn write_backup(leader: &Path, rel: &str, bytes: &[u8]) -> io::Result<()> {
    let path = leader.join(rel);
    let parent = Path::new(rel).parent().expect("backup paths have parents");
    fsutil::ensure_dirs(leader, parent, 0o755)?;
    fsutil::write_atomic(&path, bytes, 0o644)
}

/// The kit assets this install extracts below `.agent-flow/`.
fn asset_set(profiles: &BTreeSet<String>) -> Vec<(String, &'static [u8])> {
    let mut out = Vec::new();
    for path in crate::asset_paths() {
        let include = if let Some(rest) = path.strip_prefix("profiles/") {
            rest.strip_suffix(".yaml")
                .is_some_and(|id| profiles.contains(id))
        } else {
            path.starts_with("skills/") || path.starts_with("templates/")
        };
        if include {
            let bytes = crate::asset_bytes(&path).expect("listed asset");
            out.push((format!(".agent-flow/{path}"), bytes));
        }
    }
    out
}

pub fn catalog_profiles() -> Vec<String> {
    crate::asset_paths()
        .iter()
        .filter_map(|p| {
            p.strip_prefix("profiles/")?
                .strip_suffix(".yaml")
                .map(str::to_owned)
        })
        .collect()
}

fn kit_skill_names() -> Vec<String> {
    let mut names: Vec<String> = crate::asset_paths()
        .iter()
        .filter_map(|p| {
            p.strip_prefix("skills/")?
                .split('/')
                .next()
                .map(str::to_owned)
        })
        .collect();
    names.dedup();
    names
}

struct Journal {
    generation: u64,
    started: String,
    steps: Vec<(String, String)>,
}

impl Journal {
    fn value(&self, state: &str) -> Value {
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|(p, d)| json!({"path": p, "sha256": d}))
            .collect();
        json!({"generation": self.generation, "state": state, "started": self.started, "steps": steps})
    }
}

/// The install journal (`kit/install.journal.json`); `state != committed` = recovery pending.
pub fn read_journal(layout: &Layout) -> Result<Option<Value>, String> {
    read_json(&layout.journal())
}

/// Run one install. `cwd` is the caller's working directory.
pub fn install(opts: &Options, cwd: &Path, env: &state_root::Env, origin: &Origin<'_>) -> Outcome {
    let mut out = Outcome::default();
    let home = state_root::home(env);
    if let Err(e) = state_root::state_root(env) {
        out.warn(format!("{e} (needed by `af start`, not by install)"));
    }
    let target = match target::resolve(opts.root.as_deref(), cwd, home.as_deref().ok()) {
        Ok(t) => t,
        Err(e) => return out.refuse(e),
    };
    let (leader, common) = match target {
        target::Target::Linked { leader, common, .. } => {
            return match kitjson::read(&Layout::new(&leader, &common)) {
                Installed::Present(_) => {
                    out.say(format!("worktree install skipped: {}", leader.display()));
                    out
                }
                _ => out.refuse(format!(
                    "install from the leader checkout: {}",
                    leader.display()
                )),
            };
        }
        target::Target::Leader { leader, common } => (leader, common),
    };
    let layout = Layout::new(&leader, &common);
    match fs::symlink_metadata(layout.agent_flow()) {
        Ok(m) if !m.is_dir() => {
            return out.refuse(".agent-flow is not a directory (symlink or file)");
        }
        _ => {}
    }
    if fs::symlink_metadata(layout.v1_kit_json()).is_ok() {
        return out.refuse(
            "a v1 installation (.agent-flow/kit.json) is present; this release installs only into \
             projects without a v1 kit — nothing was written",
        );
    }
    let catalog = catalog_profiles();
    for id in &opts.profiles {
        if !catalog.contains(id) {
            return out.refuse(format!(
                "unknown profile `{id}`; built-in profiles: {}",
                catalog.join(", ")
            ));
        }
    }

    // Lease and durable active-run judgement (G8·G9).
    let _lease = match take_lease(&layout) {
        Ok(l) => l,
        Err(e) => return out.refuse(e),
    };
    let runs = match active::runs(&leader, &layout.runtime()) {
        Ok(r) => r,
        Err(e) => return out.refuse(format!("cannot judge active runs: {e}")),
    };
    let busy: Vec<&active::RunState> = runs.iter().filter(|r| r.active()).collect();
    if !busy.is_empty() {
        let mut out = out;
        for run in &busy {
            out.stderr.push_str(&format!(
                "af install: active run {} ({}) — let it finish or `af abort --run {}` first \
                 (a lost claim is not an ended run)\n",
                run.run,
                run.why(),
                run.run
            ));
        }
        return out.refuse("nothing was written");
    }

    // The existing installation.
    let previous = match kitjson::read(&layout) {
        Installed::Missing => None,
        Installed::Present(record) => Some(record),
        Installed::Damaged(e) => {
            return out.refuse(format!(
                "{e}; the installation record is damaged — nothing was written"
            ));
        }
    };
    let journal_value = match read_journal(&layout) {
        Ok(v) => v,
        Err(e) => return out.refuse(format!("{e}; nothing was written")),
    };
    let unfinished = journal_value
        .as_ref()
        .filter(|j| j.get("state").and_then(Value::as_str) != Some("committed"));
    let resumed: BTreeMap<String, String> = unfinished
        .and_then(|j| j.get("steps")?.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            Some((
                s.get("path")?.as_str()?.to_owned(),
                s.get("sha256")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    let generation = match (unfinished, &previous) {
        (Some(j), _) => match j.get("generation").and_then(Value::as_u64) {
            Some(g) => g,
            None => return out.refuse("install.journal.json is damaged — nothing was written"),
        },
        (None, Some(p)) => p.generation() + 1,
        (None, None) => 1,
    };
    let receipt = match read_json(&layout.receipt()) {
        Ok(Some(v)) => match v.get("files").and_then(Value::as_object) {
            Some(files) => files
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect::<BTreeMap<String, String>>(),
            None => return out.refuse("kit-assets.json is damaged — nothing was written"),
        },
        Ok(None) => BTreeMap::new(),
        Err(e) => return out.refuse(format!("{e}; nothing was written")),
    };
    let ours = |rel: &str, digest: &str| {
        receipt.get(rel).is_some_and(|d| d == digest)
            || resumed.get(rel).is_some_and(|d| d == digest)
    };

    // Plan: the executable asset first (G10 — stop before any write).
    let origin_digest = fsutil::sha256_hex(origin.bytes);
    let binary_path = layout.binary();
    let mut binary_backup: Option<Vec<u8>> = None;
    match fs::symlink_metadata(&binary_path) {
        Err(_) => {}
        Ok(meta) => {
            let current = if meta.is_file() {
                fsutil::read_regular(&binary_path).ok().flatten()
            } else {
                None
            };
            let recorded = previous.as_ref().map(|p| p.binary_sha256().to_owned());
            let current_digest = current.as_deref().map(fsutil::sha256_hex);
            let trusted = current_digest.as_deref().is_some_and(|d| {
                recorded.as_deref() == Some(d) || resumed.get("kit/bin/af").is_some_and(|r| r == d)
            });
            if !trusted {
                if !opts.replace_binary {
                    return out.refuse(format!(
                        "managed binary differs from the record: {} — nothing was written \
                         (pass --replace-managed-binary to back it up and restore the trusted bytes)",
                        binary_path.display()
                    ));
                }
                binary_backup = Some(current.unwrap_or_default());
            }
        }
    }

    // Toolchain and provider pins (never inside target or managed roots).
    let mut roots = vec![leader.clone(), layout.runtime()];
    roots.extend(toolchain::registered_worktrees(&common));
    if let Ok(state) = state_root::state_root(env) {
        roots.push(state.join("worktrees"));
    }
    let excluded = toolchain::Excluded { roots };
    let path_var = std::env::var("PATH").ok();
    let tools = match toolchain::probe(
        &toolchain::TOOLCHAIN,
        path_var.as_deref(),
        &opts.toolchain,
        &excluded,
    ) {
        Ok(v) => v,
        Err(e) => return out.refuse(e),
    };
    let providers = match toolchain::probe(
        &toolchain::PROVIDERS,
        path_var.as_deref(),
        &opts.toolchain,
        &excluded,
    ) {
        Ok(v) => v,
        Err(e) => return out.refuse(e),
    };
    let git = tools
        .get("git")
        .and_then(|g| g.get("path"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    // Host registration checks (U2: machine-local, untracked regular file).
    let settings_path = leader.join(claude::SETTINGS);
    let mut settings_existing = None;
    if opts.claude {
        if fs::symlink_metadata(leader.join(".claude")).is_ok_and(|m| !m.is_dir()) {
            return out.refuse(".claude is a symlink or not a directory; host registration must stay machine-local");
        }
        match fs::symlink_metadata(&settings_path) {
            Ok(m) if !m.is_file() => {
                return out.refuse(format!(
                    "{} is not a regular file (symlink or special file)",
                    claude::SETTINGS
                ));
            }
            Ok(_) => {
                settings_existing = match read_json(&settings_path) {
                    Ok(v) => v,
                    Err(e) => return out.refuse(format!("{e} (.claude/settings.local.json)")),
                };
                match tracked(git.as_deref(), &leader, &layout, claude::SETTINGS) {
                    Ok(false) => {}
                    Ok(true) => {
                        return out.refuse(format!(
                            "{} is tracked by git; host registration must stay machine-local",
                            claude::SETTINGS
                        ));
                    }
                    Err(e) => return out.refuse(e),
                }
            }
            Err(_) => {}
        }
    }

    // Profiles: generic always, the requested ones, and those installed before.
    let mut profiles: BTreeSet<String> = ["generic".to_owned()].into();
    profiles.extend(opts.profiles.iter().cloned());
    for rel in receipt.keys() {
        if let Some(id) = rel
            .strip_prefix(".agent-flow/profiles/")
            .and_then(|r| r.strip_suffix(".yaml"))
            && catalog.iter().any(|c| c == id)
        {
            profiles.insert(id.to_owned());
        }
    }
    let (selected, selected_by) = match (opts.profiles.first(), &previous) {
        (Some(p), _) => (p.clone(), "explicit".to_owned()),
        (None, Some(prev)) => (
            prev.str_at("profile", "selected")
                .unwrap_or("generic")
                .to_owned(),
            prev.str_at("profile", "selected_by")
                .unwrap_or("fallback")
                .to_owned(),
        ),
        (None, None) => ("generic".to_owned(), "fallback".to_owned()),
    };

    let mut assets: Vec<Asset> = Vec::new();
    for (rel, bytes) in asset_set(&profiles) {
        let disposition = if fsutil::unsafe_component(&leader, Path::new(&rel)).is_some() {
            Disposition::Skip("symlinked path".to_owned())
        } else {
            match fsutil::read_regular(&leader.join(&rel)) {
                Err(_) => Disposition::Skip("not a regular file".to_owned()),
                Ok(None) => Disposition::Write,
                Ok(Some(current)) => {
                    let digest = fsutil::sha256_hex(&current);
                    if current == bytes {
                        Disposition::Same
                    } else if receipt.contains_key(&rel) || resumed.contains_key(&rel) {
                        if ours(&rel, &digest) {
                            Disposition::Upgrade { backup: false }
                        } else {
                            Disposition::UserModified
                        }
                    } else {
                        Disposition::Upgrade { backup: true }
                    }
                }
            }
        };
        assets.push(Asset {
            rel,
            bytes,
            disposition,
        });
    }

    // Writes (the journal makes them resumable; kit.json is the commit point).
    let mut lines: Vec<String> = Vec::new();
    if unfinished.is_some() {
        lines.push(format!("resuming install generation {generation}"));
    }
    let now = fsutil::now_rfc3339();
    let mut journal = Journal {
        generation,
        started: now.clone(),
        steps: resumed
            .iter()
            .map(|(p, d)| (p.clone(), d.clone()))
            .collect(),
    };
    let result = (|| -> Result<(), String> {
        let io = |e: io::Error| e.to_string();
        fsutil::ensure_dirs(&layout.runtime(), Path::new("kit/bin"), 0o700).map_err(io)?;
        let write_journal = |journal: &Journal, state: &str| {
            fsutil::write_atomic(
                &layout.journal(),
                &fsutil::json_bytes(&journal.value(state)),
                0o600,
            )
        };
        write_journal(&journal, "started").map_err(io)?;

        if let Some(old) = &binary_backup {
            let rel = backup_path(generation, ".agent-flow/kit/bin/af");
            write_backup(&leader, &rel, old).map_err(io)?;
            lines.push(format!("backup: {rel}"));
        }
        let current_binary = fsutil::read_regular(&binary_path).ok().flatten();
        if current_binary.as_deref() != Some(origin.bytes) {
            fsutil::write_atomic(&binary_path, origin.bytes, 0o755).map_err(io)?;
            journal
                .steps
                .push(("kit/bin/af".to_owned(), origin_digest.clone()));
            write_journal(&journal, "started").map_err(io)?;
        }

        fsutil::ensure_dirs(&leader, Path::new(".agent-flow/bin"), 0o755).map_err(io)?;
        let mut links = Vec::new();
        for name in ["af", "agent-flow"] {
            let rel = format!(".agent-flow/bin/{name}");
            let link = leader.join(&rel);
            match fs::symlink_metadata(&link) {
                Ok(m) if m.file_type().is_symlink() => {
                    if fs::read_link(&link).ok().as_deref() != Some(binary_path.as_path()) {
                        fsutil::symlink_atomic(&binary_path, &link).map_err(io)?;
                    }
                }
                Ok(m) if m.is_file() => {
                    let old = fs::read(&link).map_err(io)?;
                    let backup = backup_path(generation, &rel);
                    write_backup(&leader, &backup, &old).map_err(io)?;
                    lines.push(format!("backup: {backup}"));
                    fsutil::symlink_atomic(&binary_path, &link).map_err(io)?;
                }
                Ok(_) => {
                    lines.push(format!("skipped (not managed): {rel}"));
                    continue;
                }
                Err(_) => fsutil::symlink_atomic(&binary_path, &link).map_err(io)?,
            }
            links.push(link.to_string_lossy().into_owned());
        }

        for asset in &assets {
            let path = leader.join(&asset.rel);
            match &asset.disposition {
                Disposition::Write | Disposition::Upgrade { .. } => {
                    if let Disposition::Upgrade { backup: true } = asset.disposition {
                        let old = fs::read(&path).map_err(io)?;
                        let backup = backup_path(generation, &asset.rel);
                        write_backup(&leader, &backup, &old).map_err(io)?;
                        lines.push(format!("backup: {backup}"));
                    }
                    let parent = Path::new(&asset.rel)
                        .parent()
                        .expect("asset paths have parents");
                    fsutil::ensure_dirs(&leader, parent, 0o755).map_err(io)?;
                    fsutil::write_atomic(&path, asset.bytes, 0o644).map_err(io)?;
                    journal
                        .steps
                        .push((asset.rel.clone(), fsutil::sha256_hex(asset.bytes)));
                    write_journal(&journal, "started").map_err(io)?;
                    lines.push(match asset.disposition {
                        Disposition::Write => format!("wrote: {}", asset.rel),
                        _ => format!("upgraded: {}", asset.rel),
                    });
                }
                Disposition::Same => {}
                Disposition::UserModified => {
                    lines.push(format!("skipped (user-modified): {}", asset.rel));
                }
                Disposition::Skip(why) => lines.push(format!("skipped ({why}): {}", asset.rel)),
            }
        }
        if fsutil::unsafe_component(&leader, Path::new(skills::INDEX)).is_none()
            && fs::symlink_metadata(leader.join(".agent-flow/skills")).is_ok_and(|m| m.is_dir())
        {
            let index = skills::build(&leader, &kit_skill_names());
            fsutil::write_atomic(
                &leader.join(skills::INDEX),
                &fsutil::json_bytes(&index),
                0o644,
            )
            .map_err(io)?;
        }

        // Host registration and the entry link.
        let mut host_patterns: Vec<&str> = Vec::new();
        let mut registrations = Map::new();
        if opts.claude {
            fsutil::ensure_dirs(&leader, Path::new(".claude"), 0o755).map_err(io)?;
            let merged = claude::merge(settings_existing.clone(), &binary_path, opts.hooks)?;
            let mut bytes = serde_json::to_vec_pretty(&merged).expect("JSON serialises");
            bytes.push(b'\n');
            if fsutil::read_regular(&settings_path)
                .ok()
                .flatten()
                .as_deref()
                != Some(bytes.as_slice())
            {
                fsutil::write_atomic(&settings_path, &bytes, 0o644).map_err(io)?;
            }
            let projection = claude::managed_projection(&merged, &binary_path);
            registrations.insert(
                "claude".to_owned(),
                json!({"file": claude::SETTINGS, "digest": claude::projection_digest(&projection)}),
            );
            host_patterns.push("/.claude/settings.local.json");
            let entry = leader.join(claude::ENTRY_LINK);
            let target = Path::new("../../.agent-flow/skills/agent-flow");
            if fsutil::unsafe_component(&leader, Path::new(".claude/skills")).is_some() {
                lines.push(format!("skipped (symlinked path): {}", claude::ENTRY_LINK));
            } else {
                match fs::symlink_metadata(&entry) {
                    Ok(m)
                        if m.file_type().is_symlink()
                            && fs::read_link(&entry).ok().as_deref() == Some(target) =>
                    {
                        host_patterns.push("/.claude/skills/agent-flow");
                    }
                    Ok(_) => lines.push(format!("skipped (not managed): {}", claude::ENTRY_LINK)),
                    Err(_) => {
                        fsutil::ensure_dirs(&leader, Path::new(".claude/skills"), 0o755)
                            .map_err(io)?;
                        fsutil::symlink_atomic(target, &entry).map_err(io)?;
                        host_patterns.push("/.claude/skills/agent-flow");
                    }
                }
            }
        }

        // Exclude block and the controller gitconfig.
        fsutil::ensure_dirs(&common, Path::new("info"), 0o755).map_err(io)?;
        let exclude_path = common.join("info").join("exclude");
        let existing = fsutil::read_regular(&exclude_path)
            .map_err(io)?
            .unwrap_or_default();
        let rewritten = exclude::rewrite(&String::from_utf8_lossy(&existing), &host_patterns);
        if rewritten.as_bytes() != existing.as_slice() {
            fsutil::write_atomic(&exclude_path, rewritten.as_bytes(), 0o644).map_err(io)?;
        }
        fsutil::write_atomic(&layout.gitconfig(), GITCONFIG.as_bytes(), 0o600).map_err(io)?;

        // Receipt (gen N), then kit.json (gen N) = commit.
        let mut files = Map::new();
        for (rel, digest) in &receipt {
            files.insert(rel.clone(), Value::String(digest.clone()));
        }
        for asset in &assets {
            match asset.disposition {
                Disposition::Write | Disposition::Upgrade { .. } | Disposition::Same => {
                    files.insert(
                        asset.rel.clone(),
                        Value::String(fsutil::sha256_hex(asset.bytes)),
                    );
                }
                Disposition::UserModified | Disposition::Skip(_) => {}
            }
        }
        let receipt_value = json!({"version": 1, "generation": generation, "files": files});
        fsutil::write_atomic(
            &layout.receipt(),
            &fsutil::json_bytes(&receipt_value),
            0o600,
        )
        .map_err(io)?;

        let installed_at = previous
            .as_ref()
            .and_then(|p| {
                p.value
                    .get("installed_at")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| now.clone());
        let mut installed: Vec<String> = profiles
            .iter()
            .filter(|id| {
                let rel = format!(".agent-flow/profiles/{id}.yaml");
                leader.join(&rel).is_file()
            })
            .cloned()
            .collect();
        installed.sort();
        let mut pins = Map::new();
        for path in crate::asset_paths() {
            if path == "pricing.json" || path.starts_with("schemas/") {
                let bytes = crate::asset_bytes(&path).expect("listed asset");
                pins.insert(path.clone(), Value::String(fsutil::sha256_hex(bytes)));
            }
        }
        let record = json!({
            "schema": kitjson::SCHEMA,
            "generation": generation,
            "kit": {
                "name": "agent-flow",
                "version": origin.version,
                "target": target_triple(),
                "artifact_digest": origin_digest,
            },
            "kit_origin": {
                "kind": kitjson::origin_kind(origin.path),
                "path": origin.path.to_string_lossy(),
                "sha256": origin_digest,
            },
            "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
            "installed_at": installed_at,
            "updated_at": now,
            "profile": {"selected": selected, "selected_by": selected_by, "installed": installed},
            "hooks": {"enabled": opts.hooks && opts.claude, "hosts": if opts.claude { vec!["claude"] } else { vec![] }},
            "managed_hooks": claude::managed_hooks_record(opts.hooks && opts.claude),
            "host_registrations": Value::Object(registrations),
            "binary": {
                "path": binary_path.to_string_lossy(),
                "sha256": origin_digest,
                "size": origin.bytes.len(),
                "links": links,
            },
            "git_config_global_digest": fsutil::sha256_hex(GITCONFIG.as_bytes()),
            "toolchain": tools,
            "providers": providers,
            "asset_pins": pins,
            "root_context": "opt-in",
        });
        fsutil::write_atomic(&layout.kit_json(), &fsutil::json_bytes(&record), 0o600)
            .map_err(io)?;
        write_journal(&journal, "committed").map_err(io)?;
        Ok(())
    })();
    if let Err(e) = result {
        return out.fail(format!(
            "install generation {generation} stopped before its commit: {e} \
             (the previous record stays readable; run `af install` again to resume)"
        ));
    }

    // Self-verification (§5.1 (8)): violations are reported, not rolled back.
    let mut violations = Vec::new();
    match fsutil::read_regular(&binary_path) {
        Ok(Some(bytes)) if bytes == origin.bytes => {}
        _ => violations.push(format!(
            "{} does not hold the installed bytes",
            binary_path.display()
        )),
    }
    if opts.claude {
        match read_json(&settings_path) {
            Ok(Some(value)) => violations.extend(claude::verify(&value, &binary_path, opts.hooks)),
            _ => violations.push(format!("{} cannot be read back", claude::SETTINGS)),
        }
    }

    out.say(format!(
        "installed agent-flow {} into {} (generation {generation})",
        origin.version,
        leader.display()
    ));
    for line in lines {
        out.say(line);
    }
    for run in runs.iter().filter(|r| r.stale_claim()) {
        out.say(format!(
            "stale claim: .agent-flow/runs/{}/active (the run has ended; not counted as active)",
            run.run
        ));
    }
    if !violations.is_empty() {
        for v in violations {
            out.stderr
                .push_str(&format!("af install: verification: {v}\n"));
        }
        out.code = 1;
    }
    out
}
