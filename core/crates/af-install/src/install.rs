//! `af install` — the install transaction (packaging r1 §5.1; design §14.1
//! and §32.6, v2.10.4; the order of the steps is the contract).
//!
//! 1 arguments → 2 target (§4.6) → lease + durable active-run judgement →
//! existing installation (v1 refused; a damaged kit.json, journal or
//! receipt stops with rc 2 unless `--recover` moves the damaged records to
//! `kit/corrupt-<n>/` and reinstalls with every asset of unknown origin
//! backed up first; an unfinished journal resumes the same generation) →
//! plan (receipt dispositions, host registration merge, exclude rewrite —
//! all validated before any write; an executable asset that differs from
//! its record stops here; the toolchain probe runs last) → writes, each one
//! preceded by a fsynced journal intent `{path, old_digest, new_digest}` and
//! re-checked against the digest the plan read, through directory fds that
//! never follow a symlink (journal → binary → links → profiles/skills/
//! templates → host registration → entry link → exclude → gitconfig →
//! receipt → kit.json = commit → journal `committed`) → self-verification →
//! report.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::{FlockOperation, OFlags, flock};
use serde_json::{Map, Value, json};

use crate::fsutil::{CHANGED, Root};
use crate::kitjson::{Installed, KitRecord, Layout};
use crate::records::{Journal, Receipt, Step};
use crate::{
    active, agy, claude, exclude, extension, fsutil, kitjson, launcher, skills, state_root, target,
    toolchain, v1,
};

pub const USAGE: &str = "\
usage: af install [--root <dir>] [--profile <id>]... [--hosts <hosts>] [--no-hooks] [--ci]
                  [--registration local|shared]
                  [--toolchain <name>=<abs path>]... [--replace-managed-binary] [--recover]
                  [--force-managed] [--restore-backup <path>]... [--migrate-root-context]
                  [--remove-v1-registrations] [--prompt-context]
       af run install [same options]        af <dir> [same options]

Installs agent-flow into the git checkout <dir> (default: the checkout of the
working directory). A linked worktree is never installed: the leader
installation is reused. Nothing is written while a run is active.
--hosts is `none`, `auto` (= claude) or a comma list of claude, codex, omp,
pi and agy: each host's hooks go into its machine-local, untracked file
(.claude/settings.local.json, .codex/hooks.json, .omp/extensions/,
.pi/extensions/agent-flow-hooks.ts and the `agent-flow` group of
.agents/hooks.json); a Codex/OMP/Pi/agy file that cannot stay untracked
leaves that host unregistered (degraded).
--registration shared puts Claude's hooks into the tracked .claude/settings.json
in a portable form (\"$CLAUDE_PROJECT_DIR\"/.agent-flow/bin/af, no machine path)
for the team to commit; every clone still runs install. `local` (the default)
keeps them machine-local. A clone's Claude registration is one file.
--recover keeps damaged installation records under kit/corrupt-<n>/ and
reinstalls, backing up every managed file of unknown origin first.
Assets the kit no longer ships are removed only when they still hold the
recorded bytes, are not tracked by git and a byte-exact copy is under
.agent-flow/backups/<generation>/ first; user edits are kept.
--force-managed backs up user edits of recorded kit assets and restores
the kit bytes (never git-tracked or unrecorded files).
--restore-backup puts a backup of an editable kit asset back in place (as a
user edit). --migrate-root-context reports agent-flow blocks in the root
AGENTS.md / CLAUDE.md; this release never writes root files.
v1 hook registrations left in the host files refuse the install;
--remove-v1-registrations removes exactly the v1 entries of this checkout
(a byte-exact copy of each file is kept under .agent-flow/backups/).
--prompt-context also registers the unadopted Claude UserPromptSubmit hook
(the C-mid 1b measurement treatment; unmeasured, never a default) for this
install only.
";

/// The stage-1b options of later PRs: recognised, refused in this release.
const LATER_OPTIONS: [&str; 0] = [];

/// Where Claude's managed hooks live (design §32.x `feat/1b-multi` 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationForm {
    /// `.claude/settings.local.json`, machine-local and untracked (1a).
    Local,
    /// `.claude/settings.json`, the portable entries a team commits.
    Shared,
}

/// The editable asset trees the receipt records (packaging r1 §6.4).
pub(crate) const TREES: [&str; 3] = [
    ".agent-flow/profiles/",
    ".agent-flow/skills/",
    ".agent-flow/templates/",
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

/// Paths below the leader (the runtime root is `<leader>/.git/agent-flow`).
pub const BINARY: &str = ".git/agent-flow/kit/bin/af";
pub const KIT: &str = ".git/agent-flow/kit";
pub(crate) const KIT_JSON: &str = ".git/agent-flow/kit/kit.json";
pub(crate) const RECEIPT: &str = ".git/agent-flow/kit/kit-assets.json";
pub const JOURNAL: &str = ".git/agent-flow/kit/install.journal.json";
pub(crate) const GITCONFIG_PATH: &str = ".git/agent-flow/gitconfig";
pub(crate) const EXCLUDE: &str = ".git/info/exclude";
pub(crate) const ENTRY_TARGET: &str = "../../.agent-flow/skills/agent-flow";
/// The write-ahead marker of an `install --recover` in progress.
pub const RECOVER: &str = ".git/agent-flow/kit/recover.json";

/// `recover.json`: the recovery generation and its archive, durable before
/// the first record moves (§32.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovery {
    pub generation: u64,
    pub archive: String,
    pub started: String,
}

impl Recovery {
    pub fn parse(bytes: &[u8]) -> Result<Recovery, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        let map = value.as_object().ok_or("not a JSON object")?;
        let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
        af_core::sort::ord(&mut keys);
        if keys != ["archive", "generation", "started", "unknown_origin"] {
            return Err("unexpected keys".to_owned());
        }
        let generation = map["generation"]
            .as_u64()
            .filter(|g| *g >= 1)
            .ok_or("`generation` is not a positive integer")?;
        let archive = map["archive"]
            .as_str()
            .filter(|a| {
                a.strip_prefix("corrupt-")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .ok_or("`archive` is not corrupt-<n>")?
            .to_owned();
        if map["unknown_origin"] != Value::Bool(true) {
            return Err("`unknown_origin` must be true".to_owned());
        }
        let started = map["started"]
            .as_str()
            .ok_or("`started` is not a string")?
            .to_owned();
        Ok(Recovery {
            generation,
            archive,
            started,
        })
    }

    pub fn to_value(&self) -> Value {
        json!({"generation": self.generation, "archive": self.archive,
               "started": self.started, "unknown_origin": true})
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub root: Option<String>,
    pub profiles: Vec<String>,
    pub claude: bool,
    /// 1b PR 6 hosts (design §32.x `feat/1b-codex-omp-adapters`).
    pub codex: bool,
    pub omp: bool,
    pub pi: bool,
    pub agy: bool,
    pub hooks: bool,
    pub ci: bool,
    pub toolchain: BTreeMap<String, PathBuf>,
    pub inherited_toolchain: BTreeMap<String, PathBuf>,
    pub replace_binary: bool,
    pub recover: bool,
    /// §32.x 1b-install-maint: user edits of recorded assets are backed up
    /// and replaced by the kit bytes (retired ones removed).
    pub force_managed: bool,
    /// Report-only scan of the root AGENTS.md / CLAUDE.md.
    pub migrate_root_context: bool,
    /// Backups to put back in place (`.agent-flow/backups/<g>/…`).
    pub restore: Vec<String>,
    /// `--registration local|shared`; `None` = the recorded form (else local).
    pub registration: Option<RegistrationForm>,
    /// §32.x 1b-uninstall-v1: remove the exact v1 registrations (backed up).
    pub remove_v1: bool,
    /// §32.x 1b-prompt-context: register the unadopted `prompt-context`
    /// hook as the C-mid 1b measurement treatment (Claude only; this
    /// install's argument — never carried over to the next install).
    pub prompt_context: bool,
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

/// `kit.json.hooks`: `prompt_context: true` only with the opt-in — a default
/// install's record keeps its bytes (design §32.x `feat/1b-prompt-context`).
fn hooks_record(enabled: bool, hosts: &[&str], prompt_context: bool) -> Value {
    let mut record = json!({"enabled": enabled, "hosts": hosts});
    if prompt_context {
        record["prompt_context"] = json!(true);
    }
    record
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
                if hosts_given {
                    return Err("--hosts given twice".to_owned());
                }
                hosts_given = true;
                let value = value_of(flag, inline, &mut iter)?;
                opts.claude = false;
                match value.as_str() {
                    "none" => {}
                    "auto" => opts.claude = true,
                    list => {
                        for host in list.split(',') {
                            let slot = match host {
                                "claude" => &mut opts.claude,
                                "codex" => &mut opts.codex,
                                "omp" => &mut opts.omp,
                                "pi" => &mut opts.pi,
                                "agy" => &mut opts.agy,
                                other => {
                                    return Err(format!(
                                        "--hosts {value}: unknown host {other:?} (claude, codex, omp, pi, agy; or none / auto alone)"
                                    ));
                                }
                            };
                            if *slot {
                                return Err(format!("--hosts {value}: {host} given twice"));
                            }
                            *slot = true;
                        }
                    }
                }
            }
            "--toolchain" => {
                let value = value_of(flag, inline, &mut iter)?;
                let (name, path) = value
                    .split_once('=')
                    .ok_or_else(|| format!("--toolchain {value}: expected <name>=<abs path>"))?;
                let known = toolchain::TOOLCHAIN
                    .iter()
                    .chain(toolchain::PROVIDERS.iter())
                    .chain(toolchain::EXPLICIT_TOOLCHAIN.iter())
                    .any(|(n, _)| *n == name)
                    || toolchain::DIR_TOOLCHAIN.contains(&name);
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
            "--recover" if inline.is_none() => opts.recover = true,
            "--force-managed" if inline.is_none() => opts.force_managed = true,
            "--migrate-root-context" if inline.is_none() => opts.migrate_root_context = true,
            "--restore-backup" => opts.restore.push(value_of(flag, inline, &mut iter)?),
            "--registration" => {
                if opts.registration.is_some() {
                    return Err("--registration given twice".to_owned());
                }
                let value = value_of(flag, inline, &mut iter)?;
                opts.registration = Some(match value.as_str() {
                    "local" => RegistrationForm::Local,
                    "shared" => RegistrationForm::Shared,
                    other => {
                        return Err(format!(
                            "--registration {other}: expected `local` or `shared`"
                        ));
                    }
                });
            }
            "--remove-v1-registrations" if inline.is_none() => opts.remove_v1 = true,
            "--prompt-context" if inline.is_none() => opts.prompt_context = true,
            f if LATER_OPTIONS.contains(&f) => {
                return Err(format!("{f} is not available in this release (stage 1b)"));
            }
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }
    if opts.ci && !hosts_given {
        opts.claude = false;
    }
    if opts.prompt_context && (!opts.hooks || !opts.claude) {
        return Err(
            "--prompt-context registers a Claude hook: it needs Claude among the hosts and hooks enabled (no --no-hooks)"
                .to_owned(),
        );
    }
    if opts.prompt_context && opts.registration == Some(RegistrationForm::Shared) {
        return Err(
            "--prompt-context with --registration shared: the prompt-context opt-in is machine-local only (use --registration local)"
                .to_owned(),
        );
    }
    if opts.registration == Some(RegistrationForm::Shared) {
        if !opts.claude {
            return Err(
                "--registration shared needs a host with portable registration (claude); add it to --hosts"
                    .to_owned(),
            );
        }
        if !opts.hooks {
            return Err(
                "--no-hooks with --registration shared: leave out --registration".to_owned(),
            );
        }
    }
    if !opts.hooks && (opts.omp || opts.pi) {
        return Err(
            "--no-hooks with --hosts omp|pi: the generated extension is the registration; leave the host out instead"
                .to_owned(),
        );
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

/// A minimal static ELF of this target that only exits 0 (no interpreter,
/// no libc): the install probe (§15 v2.10.15 R1).
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const PROBE_ELF: &[u8] = &[
    0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x3e, 0x00, 0x01, 0x00, 0x00, 0x00, 0x78, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x38, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x81, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x81, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xb8, 0x3c, 0x00, 0x00, 0x00, 0x31, 0xff, 0x0f,
    0x05,
];
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const PROBE_ELF: &[u8] = &[
    0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0xb7, 0x00, 0x01, 0x00, 0x00, 0x00, 0x78, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x38, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xa8, 0x0b, 0x80, 0xd2, 0x00, 0x00, 0x80, 0xd2,
    0x01, 0x00, 0x00, 0xd4,
];

/// Whether files at the installed binary's location can be executed: a
/// tiny static ELF beside it is run once and removed either way (a noexec
/// mount refuses any execve there). Writing a copy of the binary itself
/// would put a multi-megabyte write before the journal; an interpreter
/// script would add a runtime dependency. Other targets probe with the
/// binary's own bytes. The binary that later runs is still verified before
/// every exec (§13 (i)).
fn probe_install_location(binary: &Path, origin: &Origin<'_>) -> Result<(), String> {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    let (bytes, args): (&[u8], &[&str]) = {
        let _ = origin;
        (PROBE_ELF, &[])
    };
    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    let (bytes, args): (&[u8], &[&str]) = (origin.bytes, &["--version"]);
    let dir = binary.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let probe = dir.join(format!(".probe-{}", std::process::id()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&probe)
            .map_err(|e| format!("write probe: {e}"))?;
        io::Write::write_all(&mut file, bytes).map_err(|e| format!("write probe: {e}"))?;
        drop(file);
        let status = Command::new(&probe)
            .args(args)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("exec: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("the probe exited {status}"))
        }
    })();
    let _ = std::fs::remove_file(&probe);
    result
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

/// Build provenance embedded at build time (`build.rs`); absent = `null`.
pub fn build_provenance() -> Value {
    json!({
        "commit": option_env!("AF_BUILD_COMMIT"),
        "rustc": option_env!("AF_BUILD_RUSTC"),
    })
}

#[cfg(target_os = "linux")]
pub fn check_executable_not_executing(
    leader: &Path,
    replacement: &[u8],
) -> Result<(), (String, u8)> {
    let Ok(root) = Root::open(leader) else {
        return Ok(());
    };
    match root.fence_executable_replacement(Path::new(BINARY), Some(replacement)) {
        Ok(_) => Ok(()),
        Err(e) if e.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error()) => Err((
            "busy: installed kit is executing; retry after its command exits".to_owned(),
            3,
        )),
        Err(_) => Ok(()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn check_executable_not_executing(
    _leader: &Path,
    _replacement: &[u8],
) -> Result<(), (String, u8)> {
    Ok(())
}

/// The install lease: `<common>/agent-flow/install.lock`, created once and
/// never unlinked; the held fd must still be the file at that path (G8).
pub struct Lease {
    _file: File,
}

pub fn take_lease(root: &Root, layout: &Layout) -> Result<Lease, String> {
    root.ensure_dir(Path::new(".git/agent-flow"), 0o700)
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
    let now = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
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
    Upgrade {
        backup: bool,
    },
    Same,
    UserModified {
        notify: bool,
    },
    Skip(String),
    /// `--force-managed`: a user edit of a recorded asset, backed up and
    /// replaced by the kit bytes.
    Forced,
    /// `--force-managed` does not overwrite it (why).
    ForceKept(String),
    /// Written by `--restore-backup` instead.
    Restored,
}

/// What prune does with one receipt record the kit no longer ships
/// (§32.x 1b-install-maint).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Retire {
    /// Back up byte-exact, re-check, remove, forget the record.
    Remove { digest: String, forced: bool },
    /// Forget the record; the file is not touched (line to report).
    Drop(String),
    /// Keep the file and the record; judge again next install (why).
    Defer(String),
    /// A user edit: keep the file and the record, report once.
    Kept { digest: String, notify: bool },
    /// Restored by `--restore-backup`: the record goes, the file is the user's.
    Restored,
}

/// One `--restore-backup` (§32.x 1b-install-maint).
struct Restore {
    target: String,
    from: String,
    bytes: Vec<u8>,
    planned: Option<String>,
    /// The current bytes, kept first when they differ from the backup.
    keep_current: Option<Vec<u8>>,
}

/// Whether git tracks `rel`: `None` when git cannot answer (no pin, an
/// error, an exit other than 0 or 1) — never read as "untracked".
pub(crate) fn git_tracks(git: Option<&str>, leader: &Path, rel: &str) -> Option<bool> {
    let output = controller_git(git?, leader, &["ls-files", "--error-unmatch", "--", rel]).ok()?;
    match output.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

pub(crate) fn in_trees(rel: &str) -> bool {
    TREES.iter().any(|t| rel.starts_with(t))
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Judge one `--restore-backup <path>` (nothing is written here).
fn plan_restore(arg: &str, leader: &Path, root: &Root) -> Result<Restore, String> {
    let path = Path::new(arg);
    let parts: Vec<&str> = path
        .components()
        .map(|c| match c {
            std::path::Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<&str>>>()
        .ok_or_else(|| format!("--restore-backup {arg}: not a plain relative path"))?;
    let [".agent-flow", "backups", generation, tree, rest @ ..] = parts.as_slice() else {
        return Err(format!(
            "--restore-backup {arg}: not a file below .agent-flow/backups/<generation>/"
        ));
    };
    if generation.is_empty() || !generation.bytes().all(|b| b.is_ascii_digit()) || rest.is_empty() {
        return Err(format!(
            "--restore-backup {arg}: not a file below .agent-flow/backups/<generation>/"
        ));
    }
    match *tree {
        "profiles" | "skills" | "templates" => {}
        "kit" => {
            return Err(format!(
                "--restore-backup {arg}: an executable asset is never restored from a backup \
                 (--replace-managed-binary or --recover restore the trusted bytes)"
            ));
        }
        "host" => {
            return Err(format!(
                "--restore-backup {arg}: host registration is merged again by install; copy \
                 the custom entries you need from this backup yourself"
            ));
        }
        _ => {
            return Err(format!(
                "--restore-backup {arg}: only backups of profiles/, skills/ and templates/ are restored"
            ));
        }
    }
    if let Some(bad) = fsutil::unsafe_component(leader, path) {
        return Err(format!(
            "--restore-backup {arg}: {} is a symlink or not a directory",
            bad.display()
        ));
    }
    let bytes = match root.read(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(format!("--restore-backup {arg}: no such backup")),
        Err(e) => return Err(format!("--restore-backup {arg}: {e}")),
    };
    // `<name>.<k>` is a second copy of `<name>` only when `<name>` is there too.
    let mut inner: Vec<String> = rest.iter().map(|s| (*s).to_owned()).collect();
    if let Some(last) = inner.last().cloned()
        && let Some((base, k)) = last.rsplit_once('.')
        && !base.is_empty()
        && !k.is_empty()
        && k.bytes().all(|b| b.is_ascii_digit())
        && std::fs::symlink_metadata(leader.join(path.with_file_name(base))).is_ok()
    {
        *inner.last_mut().expect("non-empty") = base.to_owned();
    }
    let target = format!(".agent-flow/{tree}/{}", inner.join("/"));
    if let Some(bad) = fsutil::unsafe_component(leader, Path::new(&target)) {
        return Err(format!(
            "--restore-backup {arg}: {} is a symlink or not a directory",
            bad.display()
        ));
    }
    let current = root
        .read(Path::new(&target))
        .map_err(|e| format!("--restore-backup {arg}: {target}: {e}"))?;
    Ok(Restore {
        planned: current.as_deref().map(fsutil::sha256_hex),
        keep_current: current.filter(|c| *c != bytes),
        target,
        from: arg.to_owned(),
        bytes,
    })
}

const BLOCK_START: &str = "<!-- agent-flow:start -->";
const BLOCK_END: &str = "<!-- agent-flow:end -->";

/// `--migrate-root-context` (report only): the agent-flow blocks of the
/// leader's AGENTS.md and CLAUDE.md. Nothing is written and no link is
/// followed; a parent directory's rules are never read.
fn root_context_report(root: &Root, leader: &Path) -> Vec<String> {
    const KEPT: &str = "ownership unproven, kept (this release never writes root files; remove \
                        it yourself if unwanted)";
    let mut lines = Vec::new();
    for name in ["AGENTS.md", "CLAUDE.md"] {
        match std::fs::symlink_metadata(leader.join(name)) {
            Err(_) => continue,
            Ok(m) if m.file_type().is_symlink() => {
                lines.push(format!("root context: {name} is a symlink — not followed"));
                continue;
            }
            Ok(m) if !m.is_file() => {
                lines.push(format!(
                    "root context: {name} is not a regular file — not inspected"
                ));
                continue;
            }
            Ok(_) => {}
        }
        let Ok(Some(bytes)) = root.read(Path::new(name)) else {
            lines.push(format!(
                "root context: {name} cannot be read — not inspected"
            ));
            continue;
        };
        let mut open: Option<usize> = None;
        for (i, line) in bytes.split(|b| *b == b'\n').enumerate() {
            let text = String::from_utf8_lossy(line);
            match text.trim() {
                BLOCK_START if open.is_none() => open = Some(i + 1),
                BLOCK_END => {
                    if let Some(a) = open.take() {
                        lines.push(format!(
                            "root context: {name} lines {a}-{}: agent-flow block — {KEPT}",
                            i + 1
                        ));
                    }
                }
                _ => {}
            }
        }
        if let Some(a) = open {
            lines.push(format!(
                "root context: {name} line {a}: unterminated agent-flow block — {KEPT}"
            ));
        }
    }
    if lines.is_empty() {
        lines.push(
            "root context: no agent-flow block in AGENTS.md or CLAUDE.md — nothing to migrate"
                .to_owned(),
        );
    }
    lines
}

/// (digest the plan read, bytes to write, backup of unknown-origin bytes).
/// One Claude settings file this install writes (§32.x `feat/1b-multi` 1):
/// the registration file of the chosen form, or the other form's file
/// losing its managed entries (one file per clone).
struct ClaudeFile {
    rel: &'static str,
    planned: Option<String>,
    bytes: Vec<u8>,
    backup: Option<Vec<u8>>,
    /// The file kit.json records as the Claude registration.
    registration: bool,
    note: Option<String>,
}

/// One registration file `--remove-v1-registrations` rewrites (§32.x
/// feat/1b-uninstall-v1): its exact v1 entries go, a byte-exact copy first.
struct V1Rewrite {
    file: &'static str,
    planned: String,
    original: Vec<u8>,
    /// `None`: nothing but v1 entries was in it — the file goes.
    new: Option<Vec<u8>>,
    removed: Vec<(String, String)>,
}

/// Pretty JSON + LF, as install writes host files.
pub(crate) fn json_file(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(value).expect("JSON serialises");
    bytes.push(b'\n');
    bytes
}

struct Asset {
    rel: String,
    bytes: &'static [u8],
    /// The digest the plan read (`None` = absent).
    planned: Option<String>,
    disposition: Disposition,
}

/// `git` (the pinned binary) in the leader under the controller git
/// environment (§7.2): no inherited env, no system config, the kit
/// gitconfig as global, no optional locks, no fsmonitor. Callers add arguments, stdio and, for a linked checkout, its directory.
pub fn controller_git_command(git: impl AsRef<std::ffi::OsStr>, leader: &Path) -> Command {
    let gitconfig = leader.join(GITCONFIG_PATH);
    let global = if gitconfig.is_file() {
        gitconfig.into_os_string()
    } else {
        "/dev/null".into()
    };
    let mut command = Command::new(git);
    command
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "gc.auto=0",
            "-c",
            "gc.autoDetach=false",
            "-c",
            "maintenance.auto=false",
        ])
        .current_dir(leader)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", global)
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

/// `git <args>` in the leader under the controller git environment.
pub(crate) fn controller_git(
    git: &str,
    leader: &Path,
    args: &[&str],
) -> io::Result<std::process::Output> {
    controller_git_command(git, leader)
        .args(args)
        .stdin(Stdio::null())
        .output()
}

/// Backups live outside the mirrored trees (#157): `.agent-flow/backups/<generation>/…`.
pub(crate) fn backup_path(generation: u64, rel: &str) -> String {
    let inner = rel
        .strip_prefix(".agent-flow/")
        .or_else(|| rel.strip_prefix(".git/agent-flow/"))
        .unwrap_or(rel);
    format!(".agent-flow/backups/{generation}/{inner}")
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

pub(crate) fn kit_skill_names() -> Vec<String> {
    let mut names: Vec<String> = crate::asset_paths()
        .iter()
        .filter_map(|p| {
            let rest = p.strip_prefix("skills/")?.strip_suffix("/SKILL.md")?;
            (!rest.contains('/')).then(|| rest.to_owned())
        })
        .collect();
    af_core::sort::ord(&mut names);
    names.dedup();
    names
}

/// The install journal (`kit/install.journal.json`), strictly parsed.
pub fn read_journal(layout: &Layout) -> Result<Option<Journal>, String> {
    match fsutil::read_regular(&layout.journal()) {
        Ok(None) => Ok(None),
        Ok(Some(bytes)) => Journal::parse(&bytes)
            .map(Some)
            .map_err(|e| format!("install.journal.json: {e}")),
        Err(e) => Err(format!("install.journal.json: {e}")),
    }
}

/// The receipt (`kit/kit-assets.json`), strictly parsed.
pub fn read_receipt(layout: &Layout) -> Result<Option<Receipt>, String> {
    match fsutil::read_regular(&layout.receipt()) {
        Ok(None) => Ok(None),
        Ok(Some(bytes)) => Receipt::parse(&bytes)
            .map(Some)
            .map_err(|e| format!("kit-assets.json: {e}")),
        Err(e) => Err(format!("kit-assets.json: {e}")),
    }
}

/// Semver-ish ordering of `a.b.c[-pre]` (a pre-release sorts below its release).
pub fn version_key(version: &str) -> Option<(Vec<u64>, bool, String)> {
    let (core, pre) = match version.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (version, None),
    };
    let numbers: Option<Vec<u64>> = core.split('.').map(|n| n.parse().ok()).collect();
    let numbers = numbers.filter(|n| n.len() == 3)?;
    Some((numbers, pre.is_none(), pre.unwrap_or("").to_owned()))
}

/// Backup slots tried per path (`<rel>`, `<rel>.1`, …) before giving up.
const MAX_BACKUP_SLOTS: usize = 1000;

/// One planned Codex / OMP / Pi registration (written after Claude's).
struct HostPlan {
    host: &'static str,
    file: &'static str,
    /// Parent directories to create, outermost first.
    dirs: &'static [&'static str],
    pattern: &'static str,
    /// The digest of the bytes the plan read (`None` = no file).
    planned: Option<String>,
    bytes: Vec<u8>,
    backup: Option<Vec<u8>>,
    projection: Vec<Value>,
    asset_sha256: Option<String>,
    /// `--remove-v1-registrations` in this file (Codex): the exact v1
    /// entries stripped before the merge (§32.x feat/1b-uninstall-v1).
    v1_removed: Vec<(String, String)>,
}

/// Plan one 1b host registration (nothing is written here). `Err` is the
/// reason the file cannot stay machine-local and untracked (that host is
/// then left unregistered — degraded, never a refusal of the install).
#[allow(clippy::too_many_arguments)]
fn plan_host(
    host: &'static str,
    leader: &Path,
    root: &Root,
    git: Option<&str>,
    binary: &Path,
    hooks: bool,
    recorded_asset: Option<&str>,
    unknown_origin: bool,
    strip_v1: bool,
) -> Result<HostPlan, String> {
    let (file, dirs, pattern): (&'static str, &'static [&'static str], &'static str) = match host {
        "codex" => (claude::CODEX_FILE, &[".codex"], "/.codex/hooks.json"),
        "agy" => (agy::FILE, &[".agents"], "/.agents/hooks.json"),
        "omp" => (
            extension::OMP_FILE,
            &[".omp", ".omp/extensions"],
            "/.omp/extensions/agent-flow-hooks.ts",
        ),
        _ => (
            extension::PI_FILE,
            &[".pi", ".pi/extensions"],
            "/.pi/extensions/agent-flow-hooks.ts",
        ),
    };
    for dir in dirs {
        if std::fs::symlink_metadata(leader.join(dir)).is_ok_and(|m| !m.is_dir()) {
            return Err(format!(
                "{dir} is a symlink or not a directory (the registration must stay machine-local)"
            ));
        }
    }
    let existing = root
        .read(Path::new(file))
        .map_err(|e| format!("{file}: {e} (symlink or special file)"))?;
    match git_tracks(git, leader, file) {
        Some(false) => {}
        Some(true) => return Err(format!("{file} is tracked by git")),
        None => {
            return Err("git could not tell whether the registration file is tracked".to_owned());
        }
    }
    let planned = existing.as_deref().map(fsutil::sha256_hex);
    if host == "agy" {
        let parsed = match &existing {
            None => None,
            Some(bytes) => Some(
                serde_json::from_slice::<Value>(bytes)
                    .map_err(|e| format!("{file} is not JSON ({e})"))?,
            ),
        };
        let merged = agy::merge(parsed, binary, hooks)?;
        let mut bytes = serde_json::to_vec_pretty(&merged).expect("JSON serialises");
        bytes.push(b'\n');
        let backup = (unknown_origin && existing.as_deref().is_some_and(|b| b != bytes.as_slice()))
            .then(|| existing.clone().unwrap_or_default());
        let projection = agy::managed_projection(&merged, binary);
        return Ok(HostPlan {
            host,
            file,
            dirs,
            pattern,
            planned,
            bytes,
            backup,
            projection,
            asset_sha256: None,
            v1_removed: Vec::new(),
        });
    }
    if host == "codex" {
        let mut parsed = match &existing {
            None => None,
            Some(bytes) => Some(
                serde_json::from_slice::<Value>(bytes)
                    .map_err(|e| format!("{file} is not JSON ({e})"))?,
            ),
        };
        let mut v1_removed = Vec::new();
        if strip_v1 && let Some(value) = parsed.take() {
            let (value, removed) = v1::strip(value, leader).map_err(|e| format!("{file}: {e}"))?;
            parsed = Some(value);
            v1_removed = removed;
        }
        let merged = claude::merge_for(&claude::CODEX, parsed, binary, hooks)?;
        let mut bytes = serde_json::to_vec_pretty(&merged).expect("JSON serialises");
        bytes.push(b'\n');
        let backup = ((unknown_origin || !v1_removed.is_empty())
            && existing.as_deref().is_some_and(|b| b != bytes.as_slice()))
        .then(|| existing.clone().unwrap_or_default());
        let projection = claude::managed_projection_for(&claude::CODEX, &merged, binary);
        return Ok(HostPlan {
            host,
            file,
            dirs,
            pattern,
            planned,
            bytes,
            backup,
            projection,
            asset_sha256: None,
            v1_removed,
        });
    }
    let bytes = extension::source(binary, host).into_bytes();
    if let Some(current) = &existing
        && *current != bytes
        && recorded_asset != planned.as_deref()
    {
        return Err(format!(
            "{file} exists and is not the managed extension (move it away to register {host})"
        ));
    }
    let asset = fsutil::sha256_hex(&bytes);
    Ok(HostPlan {
        host,
        file,
        dirs,
        pattern,
        planned,
        projection: extension::projection(file, Some(&bytes)),
        bytes,
        backup: None,
        asset_sha256: Some(asset),
        v1_removed: Vec::new(),
    })
}

pub(crate) struct Writer<'a> {
    pub(crate) root: &'a Root,
    pub(crate) journal: Journal,
}

impl Writer<'_> {
    pub(crate) fn save_journal(&self) -> io::Result<()> {
        self.root.write(
            Path::new(JOURNAL),
            &fsutil::json_bytes(&self.journal.to_value()),
            0o600,
        )
    }

    /// Write-ahead: the intent is fsynced before the write; the write
    /// re-checks the bytes the plan read (`expect`).
    pub(crate) fn write(
        &mut self,
        rel: &str,
        bytes: &[u8],
        mode: u32,
        expect: Option<Option<&str>>,
    ) -> io::Result<()> {
        let old = match expect {
            Some(planned) => planned.map(str::to_owned),
            None => self
                .root
                .read(Path::new(rel))
                .ok()
                .flatten()
                .map(|b| fsutil::sha256_hex(&b)),
        };
        self.journal.steps.push(Step {
            path: rel.to_owned(),
            old_digest: old,
            new_digest: fsutil::sha256_hex(bytes),
        });
        self.save_journal()?;
        self.root.write_checked(Path::new(rel), bytes, mode, expect)
    }

    /// Keep `bytes` under `rel` without overwriting an earlier backup: the
    /// same bytes already there are reused, different bytes get `.<k>`.
    /// A slot that is a symlink or no regular file is never taken as a copy.
    pub(crate) fn backup(&mut self, rel: &str, bytes: &[u8], mode: u32) -> io::Result<String> {
        if let Some(bad) = fsutil::unsafe_component(
            self.root.path(),
            Path::new(rel).parent().unwrap_or(Path::new("")),
        ) {
            return Err(io::Error::other(format!(
                "backup location {} is a symlink or not a directory",
                bad.display()
            )));
        }
        let mut candidate = rel.to_owned();
        for k in 1..=MAX_BACKUP_SLOTS {
            match self.root.read(Path::new(&candidate)) {
                Ok(None) => {
                    self.write(&candidate, bytes, mode, Some(None))?;
                    return Ok(candidate);
                }
                Ok(Some(existing)) if existing == bytes => return Ok(candidate),
                Ok(Some(_)) | Err(_) => candidate = format!("{rel}.{k}"),
            }
        }
        Err(io::Error::other(format!("no free backup slot for {rel}")))
    }

    fn symlink(&mut self, target: &Path, rel: &str) -> io::Result<()> {
        self.journal.steps.push(Step {
            path: rel.to_owned(),
            old_digest: None,
            new_digest: fsutil::sha256_hex(target.as_os_str().as_encoded_bytes()),
        });
        self.save_journal()?;
        self.root.symlink(target, Path::new(rel))
    }
}

/// The roots no toolchain candidate may come from (G6, #200): the leader,
/// the runtime root, every registered worktree and the central ws root.
pub(crate) fn excluded_roots(layout: &Layout, env: &state_root::Env) -> toolchain::Excluded {
    let mut roots = vec![layout.leader.clone(), layout.runtime()];
    roots.extend(toolchain::registered_worktrees(&layout.common));
    if let Ok(state) = state_root::state_root(env) {
        let worktrees = state.join("worktrees");
        roots.push(std::fs::canonicalize(&worktrees).unwrap_or(worktrees));
    }
    toolchain::Excluded { roots }
}

/// The host git (explicit `--toolchain git=…` or the PATH candidate rule).
pub(crate) fn probe_git(
    explicit: &BTreeMap<String, PathBuf>,
    env: &state_root::Env,
    excluded: &toolchain::Excluded,
) -> Result<Option<String>, String> {
    let pin = toolchain::probe(
        &toolchain::TOOLCHAIN[..1],
        env.path.as_deref(),
        explicit,
        excluded,
    )?;
    Ok(pin
        .get("git")
        .and_then(|g| g.get("path"))
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// Run one install. `cwd` is the caller's working directory.
pub fn install(opts: &Options, cwd: &Path, env: &state_root::Env, origin: &Origin<'_>) -> Outcome {
    install_with_pin_check(opts, cwd, env, origin, |_| Ok(()))
}

pub fn install_with_pin_check(
    opts: &Options,
    cwd: &Path,
    env: &state_root::Env,
    origin: &Origin<'_>,
    check_state_root: impl FnOnce(&Path) -> Result<(), (String, u8)>,
) -> Outcome {
    let mut check = Some(check_state_root);
    install_inner(
        opts,
        cwd,
        env,
        origin,
        &mut |common| match check.take() {
            Some(f) => f(common),
            None => Ok(()),
        },
        false,
    )
}

pub fn install_under_create_lock(
    opts: &Options,
    cwd: &Path,
    env: &state_root::Env,
    origin: &Origin<'_>,
    check_state_root: impl FnOnce(&Path) -> Result<(), (String, u8)>,
) -> Outcome {
    let mut check = Some(check_state_root);
    install_inner(
        opts,
        cwd,
        env,
        origin,
        &mut |common| match check.take() {
            Some(f) => f(common),
            None => Ok(()),
        },
        true,
    )
}

type StateRootCheck<'a> = &'a mut dyn FnMut(&Path) -> Result<(), (String, u8)>;

fn install_inner(
    opts: &Options,
    cwd: &Path,
    env: &state_root::Env,
    origin: &Origin<'_>,
    check_state_root: StateRootCheck<'_>,
    create_lock_held: bool,
) -> Outcome {
    let mut out = Outcome::default();
    let home = state_root::home(env);
    let target = match target::resolve(opts.root.as_deref(), cwd, home.as_deref().ok()) {
        Ok(t) => t,
        Err(e) => return out.refuse(e),
    };
    let common = match &target {
        target::Target::Leader { common, .. } | target::Target::Linked { common, .. } => common,
    };
    if let Err((message, code)) = check_state_root(common) {
        out.stderr = format!("af: {message}\n");
        out.code = code;
        return out;
    }
    if let Err(e) = state_root::state_root(env) {
        out.warn(format!("{e} (needed by `af start`, not by install)"));
    }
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
    match std::fs::symlink_metadata(layout.agent_flow()) {
        Ok(m) if !m.is_dir() => {
            return out.refuse(".agent-flow is not a directory (symlink or file)");
        }
        _ => {}
    }
    if std::fs::symlink_metadata(layout.v1_kit_json()).is_ok() {
        return out.refuse(
            "a v1 installation (.agent-flow/kit.json) is present; this release installs only into \
             projects without a v1 kit — nothing was written",
        );
    }
    // v1 registration residue (§5.1 (6), §32.x 1b-uninstall-v1): read only,
    // judged before the lease; only exact v1 entries are ever removed.
    let v1_scan = v1::scan(&leader);
    let blocking: Vec<&v1::Entry> = v1_scan
        .entries
        .iter()
        .filter(|e| !opts.remove_v1 || !e.exact)
        .collect();
    if !blocking.is_empty() {
        let mut out = out;
        const INEXACT: &str = "not an exact v1 registration of this checkout";
        if opts.remove_v1 {
            for e in &blocking {
                out.stderr.push_str(&format!(
                    "af install: v1 registration not removed ({INEXACT}): {}\n",
                    e.line()
                ));
            }
            return out.refuse(
                "remove these entries yourself (only the v1 kit's exact registrations of this \
                 checkout are removed) — nothing was written",
            );
        }
        for e in &blocking {
            let note = if e.exact {
                String::new()
            } else {
                format!(" ({INEXACT} — remove it yourself)")
            };
            out.stderr.push_str(&format!(
                "af install: v1 registration: {}{note}\n",
                e.line()
            ));
        }
        return out.refuse(
            "v1 registrations are present — nothing was written; remove the v1 kit (.agent-flow/) \
             first, then `af install --remove-v1-registrations` removes exactly these entries (a \
             byte-exact copy is kept under .agent-flow/backups/)",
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
    let root = match Root::open(&leader) {
        Ok(r) => r,
        Err(e) => return out.refuse(format!("{}: {e}", leader.display())),
    };

    // Lease and durable active-run judgement (G8·G9).
    let _lease = match take_lease(&root, &layout) {
        Ok(l) => l,
        Err(e) => return out.refuse(e),
    };
    #[cfg(target_os = "linux")]
    let _replaced_executable =
        match root.fence_executable_replacement(Path::new(BINARY), Some(origin.bytes)) {
            Ok(fence) => fence,
            Err(e) if e.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error()) => {
                out = out.refuse("busy: installed kit is executing; retry after its command exits");
                out.code = 3;
                return out;
            }
            Err(e) => {
                return out.refuse(format!(
                    "cannot verify the installed executable for replacement: {e}"
                ));
            }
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

    // Staging files of a killed install, under the lease (§32.6 v2.10.4):
    // only `.<name>.af-staging.<pid>.<n>` below the directories install writes.
    let mut swept = Vec::new();
    for rel in [
        ".agent-flow",
        ".claude",
        ".codex",
        ".Codex",
        ".git/agent-flow/kit",
        ".git/info",
    ] {
        match root.sweep_staging(Path::new(rel)) {
            Ok(names) => swept.extend(names),
            Err(e) => return out.fail(format!("cannot clean staging leftovers under {rel}: {e}")),
        }
    }
    if let Ok(entries) = std::fs::read_dir(layout.runtime()) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if fsutil::is_staging_name(&name) && entry.file_type().is_ok_and(|t| !t.is_dir()) {
                let rel = Path::new(".git/agent-flow").join(&name);
                if let Err(e) = root.remove(&rel) {
                    return out.fail(format!("cannot clean {}: {e}", rel.display()));
                }
                swept.push(rel.to_string_lossy().into_owned());
            }
        }
    }

    // The existing installation records (strict; damage is never empty).
    let mut damaged: Vec<String> = Vec::new();
    let mut previous = match kitjson::read(&layout) {
        Installed::Missing => None,
        Installed::Present(record) => Some(record),
        Installed::Damaged(e) => {
            damaged.push(e);
            None
        }
    };
    let mut journal = read_journal(&layout).unwrap_or_else(|e| {
        damaged.push(e);
        None
    });
    let mut receipt = read_receipt(&layout).unwrap_or_else(|e| {
        damaged.push(e);
        None
    });
    // A recovery in progress (write-ahead marker, §32.6 v2.10.4).
    let recovery = match root.read(Path::new(RECOVER)) {
        Ok(None) => None,
        Ok(Some(bytes)) => match Recovery::parse(&bytes) {
            Ok(r) => Some(r),
            Err(e) => {
                damaged.push(format!("recover.json: {e}"));
                None
            }
        },
        Err(e) => {
            damaged.push(format!("recover.json: {e}"));
            None
        }
    };
    // A recovery whose generation already committed only lacks its cleanup.
    let recovery = match recovery {
        Some(r)
            if previous
                .as_ref()
                .is_some_and(|p| p.generation() == r.generation)
                && journal
                    .as_ref()
                    .is_some_and(|j| j.committed && j.generation == r.generation) =>
        {
            if let Err(e) = root.remove(Path::new(RECOVER)) {
                return out.fail(format!("cannot remove recover.json: {e}"));
            }
            None
        }
        pending => pending,
    };
    if !opts.recover && (recovery.is_some() || !damaged.is_empty()) {
        let why = match &recovery {
            Some(r) => format!("a recovery (generation {}) did not finish", r.generation),
            None => format!(
                "the installation records are damaged ({})",
                damaged.join("; ")
            ),
        };
        return out.refuse(format!(
            "{why} — nothing was written; run `af install --recover` to keep damaged records under \
             kit/corrupt-<n>/ and reinstall (abort active runs first)"
        ));
    }
    let mut recovered_generation = None;
    if opts.recover && (recovery.is_some() || !damaged.is_empty()) {
        let recovery = match recovery {
            Some(r) => r,
            None => {
                let mut n = 1;
                while std::fs::symlink_metadata(leader.join(format!("{KIT}/corrupt-{n}"))).is_ok() {
                    n += 1;
                }
                let known = [
                    previous.as_ref().map(KitRecord::generation),
                    journal.as_ref().map(|j| j.generation),
                    receipt.as_ref().map(|r| r.generation),
                ];
                let r = Recovery {
                    generation: known.iter().flatten().max().copied().unwrap_or(0) + 1,
                    archive: format!("corrupt-{n}"),
                    started: fsutil::now_rfc3339(),
                };
                // Write-ahead: the recovery context is durable before any move.
                if let Err(e) = root.ensure_dir(Path::new(KIT), 0o700).and_then(|()| {
                    root.write(
                        Path::new(RECOVER),
                        &fsutil::json_bytes(&r.to_value()),
                        0o600,
                    )
                }) {
                    return out.fail(format!("cannot record the recovery: {e}"));
                }
                r
            }
        };
        // Damaged records still in place join the same archive (resume-safe).
        let still_damaged = |rel: &str| match rel {
            KIT_JSON => matches!(kitjson::read(&layout), Installed::Damaged(_)),
            JOURNAL => read_journal(&layout).is_err(),
            _ => read_receipt(&layout).is_err(),
        };
        let archive = Path::new(KIT).join(&recovery.archive);
        for rel in [KIT_JSON, JOURNAL, RECEIPT] {
            if std::fs::symlink_metadata(leader.join(rel)).is_err() {
                continue;
            }
            // A record written by this recovery's own install is kept.
            let ours = match rel {
                KIT_JSON => false,
                JOURNAL => journal
                    .as_ref()
                    .is_some_and(|j| !j.committed && j.generation == recovery.generation),
                _ => receipt
                    .as_ref()
                    .is_some_and(|r| r.generation == recovery.generation),
            };
            if ours && !still_damaged(rel) {
                continue;
            }
            let name = Path::new(rel)
                .file_name()
                .expect("record names")
                .to_string_lossy();
            let mut to = archive.join(name.as_ref());
            let mut k = 1;
            while std::fs::symlink_metadata(leader.join(&to)).is_ok() {
                to = archive.join(format!("{name}.{k}"));
                k += 1;
            }
            if let Err(e) = root.rename(Path::new(rel), &to) {
                return out.fail(format!("cannot move {rel} aside: {e}"));
            }
            out.say(format!("recovered: {rel} -> {}", to.display()));
        }
        previous = None;
        if !journal
            .as_ref()
            .is_some_and(|j| !j.committed && j.generation == recovery.generation)
        {
            journal = None;
        }
        if !receipt
            .as_ref()
            .is_some_and(|r| r.generation == recovery.generation)
        {
            receipt = None;
        }
        recovered_generation = Some(recovery.generation);
    }
    let receipt = receipt.unwrap_or_default();
    // The generation this install must have; an unfinished journal is a
    // resumable intent only when it is that generation (§32.6: forged or
    // stale intents never prove ownership).
    let generation = match (recovered_generation, &previous) {
        (Some(g), _) => g,
        (None, Some(p)) => p.generation() + 1,
        (None, None) => 1,
    };
    let resumed = journal.filter(|j| !j.committed);
    if let Some(j) = &resumed
        && j.generation != generation
    {
        out.say(format!(
            "ignoring an unfinished journal of generation {} (this install is generation \
             {generation}); its intents prove nothing",
            j.generation
        ));
    }
    let resumed = resumed.filter(|j| j.generation == generation);
    // Only the kit-owned binary uses intents as ownership proof; editable
    // assets are judged by the receipt alone (an intent whose new bytes are
    // this origin's asset is already `Same`).
    let binary_intent = |digest: Option<&str>| {
        resumed
            .as_ref()
            .is_some_and(|j| j.accepted(BINARY).iter().any(|d| d.as_deref() == digest))
    };

    // Plan: the executable asset first (G10 — stop before any write).
    let origin_digest = fsutil::sha256_hex(origin.bytes);
    let unknown_origin = opts.recover && recovered_generation.is_some();
    let (binary_current, binary_unreadable) = match root.read(Path::new(BINARY)) {
        Ok(b) => (b, false),
        Err(_) => (None, true),
    };
    let binary_planned = binary_current.as_deref().map(fsutil::sha256_hex);
    // Owner and mode are part of the binary's integrity (verify_binary).
    let binary_meta = std::fs::symlink_metadata(layout.binary()).ok();
    let binary_bad_meta = binary_meta.as_ref().is_some_and(|m| {
        !m.is_file() || m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o022 != 0
    });
    let binary_missing_exec = binary_meta.is_some_and(|m| m.mode() & 0o100 == 0);
    let mut binary_backup: Option<Vec<u8>> = None;
    if binary_unreadable || binary_current.is_some() {
        let recorded = previous.as_ref().map(|p| p.binary_sha256().to_owned());
        let digest = binary_planned.as_deref();
        let trusted = !binary_unreadable
            && !binary_bad_meta
            && (recorded.as_deref() == digest
                || binary_intent(digest)
                || digest == Some(origin_digest.as_str()));
        if !trusted {
            if !(opts.replace_binary || opts.recover) {
                return out.refuse(format!(
                    "managed binary differs from the record: {} — nothing was written \
                     (pass --recover or --replace-managed-binary to back it up and restore the \
                     trusted bytes and mode)",
                    layout.binary().display()
                ));
            }
            if binary_unreadable {
                return out.refuse(format!(
                    "{} is not a regular file; nothing was written",
                    layout.binary().display()
                ));
            }
            if binary_current.as_deref() != Some(origin.bytes) {
                binary_backup = binary_current.clone();
            }
        }
    }

    // The controller git (host toolchain) for the tracked-file check.
    let excluded = excluded_roots(&layout, env);
    let path_var = env.path.clone();
    let choices = toolchain::install_choices(&opts.toolchain, &opts.inherited_toolchain, &excluded);
    let git = match probe_git(&choices, env, &excluded) {
        Ok(g) => g,
        Err(e) => return out.refuse(e),
    };

    // Profiles: generic always, the requested ones, and those installed before.
    let mut profiles: BTreeSet<String> = af_core::sort::btree_set(["generic".to_owned()]);
    profiles.extend(opts.profiles.iter().cloned());
    for rel in receipt.files.keys() {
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
        let mut planned = None;
        let disposition = if fsutil::unsafe_component(&leader, Path::new(&rel)).is_some() {
            Disposition::Skip("symlinked path".to_owned())
        } else {
            match root.read(Path::new(&rel)) {
                Err(_) => Disposition::Skip("not a regular file".to_owned()),
                Ok(None) => Disposition::Write,
                Ok(Some(current)) => {
                    let digest = fsutil::sha256_hex(&current);
                    planned = Some(digest.clone());
                    let recorded = receipt.files.get(&rel);
                    if current == bytes {
                        Disposition::Same
                    } else if recorded == Some(&digest) {
                        // Ours: the receipt names exactly these bytes.
                        Disposition::Upgrade { backup: false }
                    } else if recorded.is_some() {
                        Disposition::UserModified {
                            notify: receipt.notified.get(&rel) != Some(&digest),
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
            planned,
            disposition,
        });
    }

    // Maintenance plan (§32.x 1b-install-maint): restores, --force-managed,
    // prune — all judged here, before any write.
    let mut restores: Vec<Restore> = Vec::new();
    for arg in &opts.restore {
        match plan_restore(arg, &leader, &root) {
            Ok(r) if restores.iter().any(|o| o.target == r.target) => {
                return out.refuse(format!(
                    "--restore-backup names {} twice; nothing was written",
                    r.target
                ));
            }
            Ok(r) => restores.push(r),
            Err(e) => return out.refuse(format!("{e}; nothing was written")),
        }
    }
    let restored = |rel: &str| restores.iter().any(|r| r.target == rel);
    // A backup location below a symlink is never written through.
    let backup_unsafe =
        |rel: &str| fsutil::unsafe_component(&leader, Path::new(&backup_path(generation, rel)));
    for asset in &mut assets {
        if restored(&asset.rel) {
            asset.disposition = Disposition::Restored;
        } else if opts.force_managed
            && matches!(asset.disposition, Disposition::UserModified { .. })
        {
            asset.disposition = match git_tracks(git.as_deref(), &leader, &asset.rel) {
                Some(false) if backup_unsafe(&asset.rel).is_none() => Disposition::Forced,
                Some(false) => Disposition::ForceKept("the backup location is a symlink".into()),
                Some(true) => Disposition::ForceKept("tracked by git".into()),
                None => Disposition::ForceKept("git could not answer".into()),
            };
        }
    }
    let shipped: BTreeSet<&str> = af_core::sort::btree_set(assets.iter().map(|a| a.rel.as_str()));
    let mut retired: Vec<(String, Retire)> = Vec::new();
    for (rel, recorded) in &receipt.files {
        if shipped.contains(rel.as_str()) {
            continue;
        }
        let action = if restored(rel) {
            Retire::Restored
        } else if !in_trees(rel) {
            Retire::Drop(format!("dropped record: {rel} (outside the managed trees)"))
        } else if fsutil::unsafe_component(&leader, Path::new(rel)).is_some() {
            Retire::Defer("symlinked path".into())
        } else {
            match root.read(Path::new(rel)) {
                Err(_) => Retire::Defer("not a regular file".into()),
                Ok(None) => Retire::Drop(format!("pruned record: {rel} (file already gone)")),
                Ok(Some(current)) => {
                    let digest = fsutil::sha256_hex(&current);
                    let owned = &digest == recorded;
                    if !owned && !opts.force_managed {
                        Retire::Kept {
                            notify: receipt.notified.get(rel) != Some(&digest),
                            digest,
                        }
                    } else if backup_unsafe(rel).is_some() {
                        Retire::Defer("the backup location is a symlink".into())
                    } else {
                        match git_tracks(git.as_deref(), &leader, rel) {
                            Some(false) => Retire::Remove {
                                digest,
                                forced: !owned,
                            },
                            Some(true) => Retire::Defer("tracked by git".into()),
                            None => Retire::Defer("git could not answer".into()),
                        }
                    }
                }
            }
        };
        retired.push((rel.clone(), action));
    }

    // Host registration plan (U2: machine-local, untracked regular file).
    let binary_path = layout.binary();
    let mut claude_files: Vec<ClaudeFile> = Vec::new();
    let mut entry_plan: Option<bool> = None;
    let mut host_patterns: Vec<&str> = Vec::new();
    // The Claude registration's form (§32.x `feat/1b-multi` 1): the flag,
    // else the recorded form, else local.
    let recorded_shared = previous
        .as_ref()
        .is_some_and(|p| crate::status::is_shared(&p.value["host_registrations"]["claude"]));
    let form = opts.registration.unwrap_or(if recorded_shared {
        RegistrationForm::Shared
    } else {
        RegistrationForm::Local
    });
    if opts.prompt_context && form == RegistrationForm::Shared {
        return out.refuse(
            "--prompt-context is a machine-local measurement opt-in: it is not registered in the shared \
             form (this checkout's registration is --registration shared); run with --registration local, \
             or leave out --prompt-context — nothing was written"
                .to_owned(),
        );
    }
    let mut claude_spec: &'static claude::Spec = claude::claude_spec(opts.prompt_context);
    let mut settings_v1: Vec<(String, String)> = Vec::new();
    if opts.claude {
        if std::fs::symlink_metadata(leader.join(".claude")).is_ok_and(|m| !m.is_dir()) {
            return out.refuse(
                ".claude is a symlink or not a directory; host registration must stay machine-local",
            );
        }
        let existing_bytes = match root.read(Path::new(claude::SETTINGS)) {
            Ok(b) => b,
            Err(e) => {
                return out.refuse(format!(
                    "{}: {e} (symlink or special file); nothing was written",
                    claude::SETTINGS
                ));
            }
        };
        let mut existing = match &existing_bytes {
            None => None,
            Some(bytes) => match serde_json::from_slice::<Value>(bytes) {
                Ok(v) => Some(v),
                Err(e) => {
                    return out.refuse(format!(
                        "{}: not JSON ({e}); nothing was written",
                        claude::SETTINGS
                    ));
                }
            },
        };
        if opts.remove_v1
            && let Some(value) = existing.take()
        {
            match v1::strip(value, &leader) {
                Ok((value, removed)) => {
                    existing = Some(value);
                    settings_v1 = removed;
                }
                Err(e) => {
                    return out.refuse(format!("{}: {e}; nothing was written", claude::SETTINGS));
                }
            }
        }
        if existing_bytes.is_some() {
            let Some(git) = git.as_deref() else {
                return out.refuse("git was not found; cannot check that host files are untracked");
            };
            match controller_git(
                git,
                &leader,
                &["ls-files", "--error-unmatch", "--", claude::SETTINGS],
            ) {
                Ok(o) if o.status.success() => {
                    return out.refuse(format!(
                        "{} is tracked by git; host registration must stay machine-local",
                        claude::SETTINGS
                    ));
                }
                Ok(_) => {}
                Err(e) => return out.refuse(format!("git: {e}")),
            }
        }
        // The shared file: read for its portable entries in either form.
        let shared_bytes = match root.read(Path::new(claude::SHARED_SETTINGS)) {
            Ok(b) => b,
            Err(e) => {
                return out.refuse(format!(
                    "{}: {e} (symlink or special file); nothing was written",
                    claude::SHARED_SETTINGS
                ));
            }
        };
        let shared_value = match &shared_bytes {
            None => None,
            Some(bytes) => match serde_json::from_slice::<Value>(bytes) {
                Ok(v) => Some(v),
                Err(e) if form == RegistrationForm::Shared => {
                    return out.refuse(format!(
                        "{}: not JSON ({e}); nothing was written",
                        claude::SHARED_SETTINGS
                    ));
                }
                // Not ours to judge in the local form (no portable entry).
                Err(_) => None,
            },
        };
        let shared_has_portable = shared_value.as_ref().is_some_and(|v| {
            !claude::managed_projection_for(&claude::CLAUDE_SHARED, v, &binary_path).is_empty()
        });
        if form == RegistrationForm::Local && opts.registration.is_none() && shared_has_portable {
            return out.refuse(format!(
                "{} carries the shared agent-flow registration (committed by a teammate?) — run                  `af install --registration shared` to use it, or `af install --registration local`                  to remove it from that file; nothing was written",
                claude::SHARED_SETTINGS
            ));
        }
        let pretty = |value: &Value| {
            let mut bytes = serde_json::to_vec_pretty(value).expect("JSON serialises");
            bytes.push(b'\n');
            bytes
        };
        let backup_of = |existing: &Option<Vec<u8>>, bytes: &[u8]| {
            (unknown_origin && existing.as_deref().is_some_and(|b| b != bytes))
                .then(|| existing.clone().unwrap_or_default())
        };
        // §32.x 1b-uninstall-v1: a local file that loses v1 entries is backed up first.
        let local_backup = |bytes: &[u8]| {
            ((unknown_origin || !settings_v1.is_empty())
                && existing_bytes.as_deref().is_some_and(|b| b != bytes))
            .then(|| existing_bytes.clone().unwrap_or_default())
        };
        match form {
            RegistrationForm::Local => {
                let merged =
                    match claude::merge_for(claude_spec, existing, &binary_path, opts.hooks) {
                        Ok(v) => v,
                        Err(e) => return out.refuse(format!("{e}; nothing was written")),
                    };
                let bytes = pretty(&merged);
                let planned = existing_bytes.as_deref().map(fsutil::sha256_hex);
                let backup = local_backup(&bytes);
                claude_files.push(ClaudeFile {
                    rel: claude::SETTINGS,
                    planned,
                    bytes,
                    backup,
                    registration: true,
                    note: None,
                });
                if shared_has_portable {
                    let removed = match claude::merge_for(
                        &claude::CLAUDE_SHARED,
                        shared_value,
                        &binary_path,
                        false,
                    ) {
                        Ok(v) => v,
                        Err(e) => return out.refuse(format!("{e}; nothing was written")),
                    };
                    let bytes = pretty(&removed);
                    claude_files.push(ClaudeFile {
                        rel: claude::SHARED_SETTINGS,
                        planned: shared_bytes.as_deref().map(fsutil::sha256_hex),
                        backup: backup_of(&shared_bytes, &bytes),
                        bytes,
                        registration: false,
                        note: Some(format!(
                            "removed the shared registration from {} — commit the change to stop sharing",
                            claude::SHARED_SETTINGS
                        )),
                    });
                }
            }
            RegistrationForm::Shared => {
                claude_spec = &claude::CLAUDE_SHARED;
                // A planted link would turn the portable command into the
                // repository's own executable (§8 공격면).
                match git_tracks(git.as_deref(), &leader, claude::PORTABLE_LINK) {
                    Some(false) => {}
                    Some(true) => {
                        return out.refuse(format!(
                            "{} is tracked by git; the shared registration resolves through it — nothing was written",
                            claude::PORTABLE_LINK
                        ));
                    }
                    None => {
                        return out.refuse(format!(
                            "git could not tell whether {} is tracked; nothing was written",
                            claude::PORTABLE_LINK
                        ));
                    }
                }
                let expected =
                    claude::expected_projection_for(&claude::CLAUDE_SHARED, &binary_path, true);
                let current = shared_value.as_ref().map(|v| {
                    claude::managed_projection_for(&claude::CLAUDE_SHARED, v, &binary_path)
                });
                let planned = shared_bytes.as_deref().map(fsutil::sha256_hex);
                // Already registered: the committed bytes stay as they are.
                let bytes = if current.as_ref() == Some(&expected) {
                    shared_bytes.clone().unwrap_or_default()
                } else {
                    match claude::merge_for(
                        &claude::CLAUDE_SHARED,
                        shared_value,
                        &binary_path,
                        true,
                    ) {
                        Ok(v) => pretty(&v),
                        Err(e) => return out.refuse(format!("{e}; nothing was written")),
                    }
                };
                claude_files.push(ClaudeFile {
                    rel: claude::SHARED_SETTINGS,
                    planned,
                    backup: backup_of(&shared_bytes, &bytes),
                    bytes,
                    registration: true,
                    note: Some(format!(
                        "registered (shared): {} — commit it to share the hooks; each clone runs                          `af install --registration shared`",
                        claude::SHARED_SETTINGS
                    )),
                });
                // One file per clone: the local file loses its managed entries.
                if let Some(value) = existing
                    && (!claude::managed_projection(&value, &binary_path).is_empty()
                        || !settings_v1.is_empty())
                {
                    let removed = match claude::merge(Some(value), &binary_path, false) {
                        Ok(v) => v,
                        Err(e) => return out.refuse(format!("{e}; nothing was written")),
                    };
                    let bytes = pretty(&removed);
                    claude_files.push(ClaudeFile {
                        rel: claude::SETTINGS,
                        planned: existing_bytes.as_deref().map(fsutil::sha256_hex),
                        backup: local_backup(&bytes),
                        bytes,
                        registration: false,
                        note: None,
                    });
                }
            }
        }
        host_patterns.push("/.claude/settings.local.json");
        // §11 v2.10.15: a personal skill of the entry skill's name wins over
        // the project's in Claude Code (personal > project [doc]); it is
        // reported, never touched (host tier: observation only).
        if let Ok(h) = &home {
            let personal = h.join(".claude/skills").join(claude::ENTRY_NAME);
            if std::fs::symlink_metadata(&personal).is_ok() {
                out.warn(format!(
                    "a personal skill {} shadows this project's `/{}` entry skill (Claude Code runs the \
                     personal one); rename or remove it to use agentFlow here — install leaves it as it is",
                    personal.display(),
                    claude::ENTRY_NAME
                ));
            }
        }
        if fsutil::unsafe_component(&leader, Path::new(".claude/skills")).is_some() {
            entry_plan = None;
        } else {
            let entry = leader.join(claude::ENTRY_LINK);
            match std::fs::symlink_metadata(&entry) {
                Ok(m)
                    if m.file_type().is_symlink()
                        && std::fs::read_link(&entry).ok().as_deref()
                            == Some(Path::new(ENTRY_TARGET)) =>
                {
                    entry_plan = Some(false);
                    host_patterns.push("/.claude/skills/agent-flow");
                }
                Ok(_) => entry_plan = None,
                Err(_) => {
                    entry_plan = Some(true);
                    host_patterns.push("/.claude/skills/agent-flow");
                }
            }
        }
    }
    // `--remove-v1-registrations` in the other registration files.
    let mut v1_rewrites: Vec<V1Rewrite> = Vec::new();
    if opts.remove_v1 {
        let files: BTreeSet<&'static str> = af_core::sort::btree_set(
            v1_scan
                .entries
                .iter()
                .filter(|e| {
                    e.exact
                        && !(e.file == claude::SETTINGS && opts.claude)
                        && !(e.file == claude::CODEX_FILE && opts.codex)
                })
                .map(|e| e.file),
        );
        for file in files {
            if let Some(bad) = fsutil::unsafe_component(&leader, Path::new(file)) {
                return out.refuse(format!(
                    "{file}: {} is a symlink or not a directory; nothing was written",
                    bad.display()
                ));
            }
            let original = match root.read(Path::new(file)) {
                Ok(Some(b)) => b,
                Ok(None) => continue,
                Err(e) => return out.refuse(format!("{file}: {e}; nothing was written")),
            };
            match git_tracks(git.as_deref(), &leader, file) {
                Some(false) => {}
                Some(true) => {
                    return out.refuse(format!(
                        "{file} is tracked by git; v1 entries in it are not removed — remove them \
                         yourself (nothing was written)"
                    ));
                }
                None => {
                    return out.refuse(format!(
                        "git could not tell whether {file} is tracked; nothing was written"
                    ));
                }
            }
            let value = match serde_json::from_slice::<Value>(&original) {
                Ok(v) => v,
                Err(e) => {
                    return out.refuse(format!("{file}: not JSON ({e}); nothing was written"));
                }
            };
            let (value, removed) = match v1::strip(value, &leader) {
                Ok(r) => r,
                Err(e) => return out.refuse(format!("{file}: {e}; nothing was written")),
            };
            if removed.is_empty() {
                continue;
            }
            v1_rewrites.push(V1Rewrite {
                file,
                planned: fsutil::sha256_hex(&original),
                new: (!v1::is_empty(&value)).then(|| json_file(&value)),
                original,
                removed,
            });
        }
    }
    // Codex / OMP / Pi (design §32.x `feat/1b-codex-omp-adapters`): the same
    // machine-local, untracked rule; a file that cannot stay untracked
    // leaves that host unregistered (degraded — D-H16 default, §31).
    let mut host_plans: Vec<HostPlan> = Vec::new();
    let mut host_notes: Vec<String> = Vec::new();
    for (host, wanted) in [
        ("codex", opts.codex),
        ("omp", opts.omp),
        ("pi", opts.pi),
        ("agy", opts.agy),
    ] {
        if !wanted {
            continue;
        }
        let recorded = previous
            .as_ref()
            .and_then(|p| p.value["host_registrations"][host]["asset_sha256"].as_str())
            .filter(|_| !unknown_origin)
            .map(str::to_owned);
        match plan_host(
            host,
            &leader,
            &root,
            git.as_deref(),
            &binary_path,
            opts.hooks,
            recorded.as_deref(),
            unknown_origin,
            opts.remove_v1,
        ) {
            Ok(plan) => {
                host_patterns.push(plan.pattern);
                if host == "codex" {
                    host_notes.push(
                        "codex: review and trust the agent-flow hooks in Codex (/hooks) — until then Codex runs none of them (hook silent)"
                            .to_owned(),
                    );
                }
                if host == "agy" {
                    host_notes.push(
                        "agy: trust this folder in agy — until then agy loads none of the agent-flow hooks (agent-flow never reads or writes agy's trust)"
                            .to_owned(),
                    );
                    if opts.codex || leader.join(".agents/skills").is_dir() {
                        host_notes.push(
                            "warning: skill_export_visible_to: agy — Codex skill copies under .agents/skills are also loaded by agy (not blocked; agy has no switch to keep them from activating on their own)"
                                .to_owned(),
                        );
                    }
                }
                host_plans.push(plan);
            }
            Err(why)
                if host == "codex"
                    && opts.remove_v1
                    && v1_scan
                        .entries
                        .iter()
                        .any(|e| e.exact && e.file == claude::CODEX_FILE) =>
            {
                return out.refuse(format!(
                    "{}: {why}; its v1 entries are not removed — nothing was written",
                    claude::CODEX_FILE
                ));
            }
            Err(why) => host_notes.push(format!(
                "degraded: {host} — {why}; nothing registered for {host}"
            )),
        }
    }
    let exclude_existing = match root.read(Path::new(EXCLUDE)) {
        Ok(b) => b,
        Err(e) => return out.refuse(format!("{EXCLUDE}: {e}; nothing was written")),
    };
    let exclude_planned = exclude_existing.as_deref().map(fsutil::sha256_hex);
    let exclude_new = match exclude::rewrite(
        exclude_existing.as_deref().unwrap_or_default(),
        &host_patterns,
    ) {
        Ok(b) => b,
        Err(e) => return out.refuse(format!("{e}; nothing was written")),
    };

    // The rest of the toolchain and the providers (the last plan step).
    let mut tools = match toolchain::probe(
        &toolchain::TOOLCHAIN,
        path_var.as_deref(),
        &choices,
        &excluded,
    ) {
        Ok(v) => v,
        Err(e) => return out.refuse(e),
    };
    #[cfg(target_os = "linux")]
    if let Some(map) = tools.as_object_mut() {
        map.insert(
            "systemd-run".to_owned(),
            toolchain::probe_systemd_run(&excluded),
        );
    }
    // Explicit-only executables (`curl`, §32.x feat/1b-skill-sources).
    match toolchain::probe_explicit(&choices, &excluded) {
        Ok(pins) => {
            if let Some(map) = tools.as_object_mut() {
                map.extend(pins);
            }
        }
        Err(e) => return out.refuse(e),
    }
    // Directory pins (`java`, `android-sdk`): explicit only (§32.x).
    match toolchain::probe_dirs(&choices, &excluded) {
        Ok(pins) => {
            if let Some(map) = tools.as_object_mut() {
                map.extend(pins);
            }
        }
        Err(e) => return out.refuse(e),
    }
    let providers = match toolchain::probe(
        &toolchain::PROVIDERS,
        path_var.as_deref(),
        &choices,
        &excluded,
    ) {
        Ok(v) => v,
        Err(e) => return out.refuse(e),
    };

    // §15 v2.10.15 R1: the binary must run where it is installed — a
    // noexec mount or a quarantined `.git` is refused before any write.
    if let Err(why) = probe_install_location(&binary_path, origin) {
        return out.refuse(format!(
            "installed binary cannot run at {} ({why}; noexec mount or quarantine?) — nothing was written",
            binary_path.display()
        ));
    }

    // Writes (write-ahead journal; kit.json is the commit point).
    let mut lines: Vec<String> = swept
        .iter()
        .map(|p| format!("removed staging leftover: {p}"))
        .collect();
    if resumed.is_some() {
        lines.push(format!("resuming install generation {generation}"));
    }
    let now = fsutil::now_rfc3339();
    let mut writer = Writer {
        root: &root,
        journal: Journal {
            generation,
            committed: false,
            started: resumed
                .as_ref()
                .map_or_else(|| now.clone(), |j| j.started.clone()),
            steps: resumed
                .as_ref()
                .map(|j| j.steps.clone())
                .unwrap_or_default(),
            uninstall: false,
        },
    };
    let mut notified = BTreeMap::new();
    let mut links = Vec::new();
    let mut registrations = Map::new();
    let mut registered_hosts: Vec<&str> = Vec::new();
    if opts.claude {
        registered_hosts.push("claude");
    }
    registered_hosts.extend(host_plans.iter().map(|p| p.host));
    let result = (|| -> io::Result<()> {
        root.ensure_dir(Path::new(".git/agent-flow/kit/bin"), 0o700)?;
        writer.save_journal()?;

        if let Some(old) = &binary_backup {
            let rel = writer.backup(&backup_path(generation, BINARY), old, 0o644)?;
            lines.push(format!("backup: {rel}"));
        }
        // Same bytes but a wrong owner or mode is rewritten too (verify_binary).
        if binary_current.as_deref() != Some(origin.bytes) || binary_bad_meta || binary_missing_exec
        {
            writer.write(BINARY, origin.bytes, 0o755, Some(binary_planned.as_deref()))?;
        }
        // Sibling `afx -> af` inside kit/bin (CONTRACTS.md §14, M0 K20).
        let kit_afx = leader.join(".git/agent-flow/kit/bin/afx");
        if std::fs::read_link(&kit_afx).ok().as_deref() != Some(Path::new("af")) {
            writer.symlink(Path::new("af"), ".git/agent-flow/kit/bin/afx")?;
        }

        root.ensure_dir(Path::new(".agent-flow/bin"), 0o755)?;
        for name in ["af", "afx", "agent-flow"] {
            let rel = format!(".agent-flow/bin/{name}");
            let link = leader.join(&rel);
            match std::fs::symlink_metadata(&link) {
                Ok(m) if m.file_type().is_symlink() => {
                    if std::fs::read_link(&link).ok().as_deref() != Some(binary_path.as_path()) {
                        writer.symlink(&binary_path, &rel)?;
                    }
                }
                Ok(m) if m.is_file() => {
                    let old = root.read(Path::new(&rel))?.unwrap_or_default();
                    let backup = writer.backup(&backup_path(generation, &rel), &old, 0o644)?;
                    lines.push(format!("backup: {backup}"));
                    writer.symlink(&binary_path, &rel)?;
                }
                Ok(_) => {
                    lines.push(format!("skipped (not managed): {rel}"));
                    continue;
                }
                Err(_) => writer.symlink(&binary_path, &rel)?,
            }
            if name != "afx" {
                links.push(link.to_string_lossy().into_owned());
            }
        }

        for asset in &assets {
            match &asset.disposition {
                Disposition::Write | Disposition::Upgrade { .. } | Disposition::Forced => {
                    if matches!(
                        asset.disposition,
                        Disposition::Upgrade { backup: true } | Disposition::Forced
                    ) {
                        let old = root.read(Path::new(&asset.rel))?.unwrap_or_default();
                        if asset.planned.as_deref() != Some(fsutil::sha256_hex(&old).as_str()) {
                            return Err(io::Error::other(format!("{}: {CHANGED}", asset.rel)));
                        }
                        let backup =
                            writer.backup(&backup_path(generation, &asset.rel), &old, 0o644)?;
                        lines.push(format!("backup: {backup}"));
                    }
                    writer.write(
                        &asset.rel,
                        asset.bytes,
                        0o644,
                        Some(asset.planned.as_deref()),
                    )?;
                    lines.push(match asset.disposition {
                        Disposition::Write => format!("wrote: {}", asset.rel),
                        Disposition::Forced => format!("upgraded (--force-managed): {}", asset.rel),
                        _ => format!("upgraded: {}", asset.rel),
                    });
                }
                Disposition::Same => {}
                Disposition::UserModified { notify } => {
                    let digest = asset.planned.clone().unwrap_or_default();
                    if *notify {
                        lines.push(format!("skipped (user-modified): {}", asset.rel));
                    }
                    notified.insert(asset.rel.clone(), digest);
                }
                Disposition::Skip(why) => lines.push(format!("skipped ({why}): {}", asset.rel)),
                Disposition::ForceKept(why) => {
                    lines.push(format!(
                        "kept ({why}; --force-managed does not overwrite it): {}",
                        asset.rel
                    ));
                    notified.insert(asset.rel.clone(), asset.planned.clone().unwrap_or_default());
                }
                Disposition::Restored => {}
            }
        }
        // `--restore-backup`: the current bytes are kept first when they differ.
        for r in &restores {
            if let Some(current) = &r.keep_current {
                let rel = writer.backup(&backup_path(generation, &r.target), current, 0o644)?;
                lines.push(format!("backup: {rel}"));
            }
            if r.planned.as_deref() != Some(fsutil::sha256_hex(&r.bytes).as_str()) {
                writer.write(&r.target, &r.bytes, 0o644, Some(r.planned.as_deref()))?;
            }
            let edit = assets
                .iter()
                .any(|a| a.rel == r.target && a.bytes != r.bytes.as_slice());
            lines.push(if edit {
                format!(
                    "restored: {} (from {}; kept as a user edit)",
                    r.target, r.from
                )
            } else {
                format!("restored: {} (from {})", r.target, r.from)
            });
        }
        // Prune (§4.4·§5.3): a byte-exact backup reaches the disk first; the
        // removal re-checks the bytes through the same directory fd.
        for (rel, action) in &retired {
            match action {
                Retire::Remove { digest, forced } => {
                    let current = root.read(Path::new(rel))?.unwrap_or_default();
                    if fsutil::sha256_hex(&current) != *digest {
                        return Err(io::Error::other(format!("{rel}: {CHANGED}")));
                    }
                    let backup = writer.backup(&backup_path(generation, rel), &current, 0o644)?;
                    root.remove_checked(Path::new(rel), digest)?;
                    let tree = TREES
                        .iter()
                        .find(|t| rel.starts_with(*t))
                        .map(|t| t.trim_end_matches('/'))
                        .unwrap_or(".agent-flow");
                    let mut dir = Path::new(rel).parent();
                    while let Some(d) = dir.filter(|d| d.as_os_str() != tree && d.starts_with(tree))
                    {
                        root.remove_empty_dir(d)?;
                        dir = d.parent();
                    }
                    lines.push(if *forced {
                        format!("pruned (--force-managed): {rel} (backup: {backup})")
                    } else {
                        format!("pruned: {rel} (backup: {backup})")
                    });
                }
                Retire::Drop(line) => lines.push(line.clone()),
                Retire::Defer(why) => lines.push(format!("prune deferred ({why}): {rel}")),
                Retire::Kept { digest, notify } => {
                    if *notify {
                        lines.push(format!("kept (user-modified, no longer shipped): {rel}"));
                    }
                    notified.insert(rel.clone(), digest.clone());
                }
                Retire::Restored => {}
            }
        }
        if fsutil::unsafe_component(&leader, Path::new(skills::INDEX)).is_none()
            && std::fs::symlink_metadata(leader.join(".agent-flow/skills"))
                .is_ok_and(|m| m.is_dir())
        {
            let index = skills::build(&leader, &kit_skill_names());
            writer.write(skills::INDEX, &fsutil::json_bytes(&index), 0o644, None)?;
        }

        // Host registration and the entry link.
        for file in &claude_files {
            if let Some(old) = &file.backup {
                let rel = writer.backup(
                    &format!(".agent-flow/backups/{generation}/host/{}", file.rel),
                    old,
                    0o600,
                )?;
                lines.push(format!("backup: {rel}"));
            }
            if file.planned.as_deref() != Some(fsutil::sha256_hex(&file.bytes).as_str()) {
                root.ensure_dir(Path::new(".claude"), 0o755)?;
                writer.write(file.rel, &file.bytes, 0o644, Some(file.planned.as_deref()))?;
            }
            if let Some(note) = &file.note {
                lines.push(note.clone());
            }
            if file.rel == claude::SETTINGS {
                for (event, command) in &settings_v1 {
                    lines.push(format!(
                        "removed v1 registration: {} {event}: {command}",
                        claude::SETTINGS
                    ));
                }
            }
            if file.registration {
                let merged: Value = serde_json::from_slice(&file.bytes).expect("planned JSON");
                let projection = claude::managed_projection_for(claude_spec, &merged, &binary_path);
                let mut reg =
                    json!({"file": file.rel, "digest": claude::projection_digest(&projection)});
                if claude_spec.portable {
                    reg["registration"] = json!("shared");
                }
                registrations.insert("claude".to_owned(), reg);
            }
        }
        if opts.claude {
            match entry_plan {
                Some(true) => writer.symlink(Path::new(ENTRY_TARGET), claude::ENTRY_LINK)?,
                Some(false) => {}
                None if fsutil::unsafe_component(&leader, Path::new(".claude/skills"))
                    .is_some() =>
                {
                    lines.push(format!("skipped (symlinked path): {}", claude::ENTRY_LINK));
                }
                None => lines.push(format!("skipped (not managed): {}", claude::ENTRY_LINK)),
            }
        }

        for plan in &host_plans {
            if let Some(old) = &plan.backup {
                let rel = writer.backup(
                    &format!(".agent-flow/backups/{generation}/host/{}", plan.file),
                    old,
                    0o600,
                )?;
                lines.push(format!("backup: {rel}"));
            }
            if plan.planned.as_deref() != Some(fsutil::sha256_hex(&plan.bytes).as_str()) {
                for dir in plan.dirs {
                    root.ensure_dir(Path::new(dir), 0o755)?;
                }
                writer.write(plan.file, &plan.bytes, 0o644, Some(plan.planned.as_deref()))?;
            }
            let mut reg =
                json!({"file": plan.file, "digest": claude::projection_digest(&plan.projection)});
            if let Some(asset) = &plan.asset_sha256 {
                reg["asset_sha256"] = json!(asset);
            }
            registrations.insert(plan.host.to_owned(), reg);
            for (event, command) in &plan.v1_removed {
                lines.push(format!(
                    "removed v1 registration: {} {event}: {command}",
                    plan.file
                ));
            }
        }

        // `--remove-v1-registrations` in the other host files: copy first.
        for rw in &v1_rewrites {
            let rel = writer.backup(
                &format!(".agent-flow/backups/{generation}/host/{}", rw.file),
                &rw.original,
                0o600,
            )?;
            lines.push(format!("backup: {rel}"));
            match &rw.new {
                Some(bytes) => writer.write(rw.file, bytes, 0o644, Some(Some(&rw.planned)))?,
                None => root.remove_checked(Path::new(rw.file), &rw.planned)?,
            }
            for (event, command) in &rw.removed {
                lines.push(format!(
                    "removed v1 registration: {} {event}: {command}",
                    rw.file
                ));
            }
            if rw.new.is_none() {
                lines.push(format!("removed: {} (only v1 entries)", rw.file));
            }
        }

        // Exclude block and the controller gitconfig.
        if exclude_existing.as_deref() != Some(exclude_new.as_slice()) {
            root.ensure_dir(Path::new(".git/info"), 0o755)?;
            writer.write(
                EXCLUDE,
                &exclude_new,
                0o644,
                Some(exclude_planned.as_deref()),
            )?;
        }
        writer.write(GITCONFIG_PATH, GITCONFIG.as_bytes(), 0o600, None)?;

        // Receipt (gen N), then kit.json (gen N) = commit.
        let mut files = receipt.files.clone();
        for asset in &assets {
            match asset.disposition {
                Disposition::Write
                | Disposition::Upgrade { .. }
                | Disposition::Same
                | Disposition::Forced
                | Disposition::Restored => {
                    files.insert(asset.rel.clone(), fsutil::sha256_hex(asset.bytes));
                }
                Disposition::UserModified { .. }
                | Disposition::Skip(_)
                | Disposition::ForceKept(_) => {}
            }
        }
        // A restored shipped asset stays recorded with the kit bytes (never
        // laundered); its bytes count as the user edit already reported.
        for r in &restores {
            if shipped.contains(r.target.as_str()) {
                let digest = fsutil::sha256_hex(&r.bytes);
                if files.get(&r.target) != Some(&digest) {
                    notified.insert(r.target.clone(), digest);
                }
            }
        }
        for (rel, action) in &retired {
            if matches!(
                action,
                Retire::Remove { .. } | Retire::Drop(_) | Retire::Restored
            ) {
                files.remove(rel);
            }
        }
        let next_receipt = Receipt {
            generation,
            files,
            notified: notified.clone(),
        };
        writer.write(
            RECEIPT,
            &fsutil::json_bytes(&next_receipt.to_value()),
            0o600,
            None,
        )?;

        let installed_at = previous
            .as_ref()
            .and_then(|p| {
                p.value
                    .get("installed_at")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| now.clone());
        let installed: Vec<String> = profiles
            .iter()
            .filter(|id| {
                leader
                    .join(format!(".agent-flow/profiles/{id}.yaml"))
                    .is_file()
            })
            .cloned()
            .collect();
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
                "capabilities": kitjson::CURRENT_CAPABILITIES,
                "start_checks_hold": true,
                "build": build_provenance(),
            },
            "kit_origin": {
                "kind": kitjson::origin_kind(origin.path),
                "path": origin.path.to_string_lossy(),
                "version": origin.version,
                "sha256": origin_digest,
            },
            "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
            "installed_at": installed_at,
            "updated_at": now,
            "profile": {"selected": selected, "selected_by": selected_by, "installed": installed},
            "hooks": hooks_record(opts.hooks && !registered_hosts.is_empty(), &registered_hosts,
                                  opts.prompt_context),
            "managed_hooks": claude::managed_hooks_with(
                if opts.hooks { &registered_hosts } else { &[] },
                opts.prompt_context,
            ),
            "host_registrations": Value::Object(registrations.clone()),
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
        // The commit only records a binary that passes the same check every
        // later relay and hook call makes (owner, mode, digest).
        let parsed = KitRecord::parse(&fsutil::json_bytes(&record))
            .map_err(|e| io::Error::other(format!("kit.json: {e}")))?;
        launcher::verify_binary(&parsed)
            .map_err(|e| io::Error::other(format!("the installed binary does not verify: {e}")))?;
        writer.write(KIT_JSON, &fsutil::json_bytes(&record), 0o600, None)?;
        writer.journal.committed = true;
        writer.save_journal()
    })();
    if let Err(e) = result {
        let message = e.to_string();
        if message.contains(CHANGED) {
            return out.refuse(format!(
                "{message}: a file this install planned to write was edited meanwhile; it was \
                 not written and nothing after it was — run `af install` again to re-plan \
                 (generation {generation} resumes)"
            ));
        }
        return out.fail(format!(
            "install generation {generation} stopped before its commit: {message} \
             (the previous record stays readable; run `af install` again to resume)"
        ));
    }
    if recovered_generation.is_some()
        && let Err(e) = root.remove(Path::new(RECOVER))
    {
        return out.fail(format!("cannot remove recover.json: {e}"));
    }

    // Self-verification (§5.1 (8)): violations are reported, not rolled back.
    let mut violations = Vec::new();
    // The repository id (§3 v2.10.11): created, or a damaged one restored.
    let repo_id_res = if create_lock_held {
        crate::repoid::resolve_under_lock(&layout.common)
    } else {
        crate::repoid::ensure_for_install(&layout.common)
    };
    if let Err(e) = repo_id_res {
        violations.push(format!("repo-id: {e}"));
    }
    match root.read(Path::new(BINARY)) {
        Ok(Some(bytes)) if bytes == origin.bytes => {}
        _ => violations.push(format!(
            "{} does not hold the installed bytes",
            binary_path.display()
        )),
    }
    if opts.claude {
        match root
            .read(Path::new(claude_spec.file))
            .ok()
            .flatten()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        {
            Some(value) => violations.extend(claude::verify_for(
                claude_spec,
                &value,
                &binary_path,
                opts.hooks,
            )),
            None => violations.push(format!("{} cannot be read back", claude_spec.file)),
        }
        if claude_spec.portable {
            if let Some(problem) = crate::status::portable_link_problem(&leader, &binary_path) {
                violations.push(problem);
            }
            for host in &registered_hosts {
                if *host != "claude" {
                    out.say(format!(
                        "registration: {host} stays machine-local (no portable form for {host})"
                    ));
                }
            }
        }
    }

    for plan in &host_plans {
        match root.read(Path::new(plan.file)).ok().flatten() {
            Some(bytes) if bytes == plan.bytes => {
                if plan.host == "codex" {
                    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    violations.extend(claude::verify_for(
                        &claude::CODEX,
                        &value,
                        &binary_path,
                        opts.hooks,
                    ));
                }
                if plan.host == "agy" {
                    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    violations.extend(agy::verify(&value, &binary_path, opts.hooks));
                }
            }
            _ => violations.push(format!("{} cannot be read back", plan.file)),
        }
    }

    out.say(format!(
        "installed agent-flow {} into {} (generation {generation})",
        origin.version,
        leader.display()
    ));
    if opts.prompt_context {
        out.say(
            "prompt-context: registered (unmeasured — C-mid H2 undecided; not a default, dropped by an install without --prompt-context)"
                ,
        );
    }
    if let Some(prev) = &previous
        && let Some(old) = prev.str_at("kit", "artifact_digest")
        && old != origin_digest
    {
        out.say(format!(
            "stale installation replaced: agent-flow {} ({}) -> {} ({})",
            prev.version(),
            &old[..old.len().min(12)],
            origin.version,
            &origin_digest[..12]
        ));
    }
    for line in lines {
        out.say(line);
    }
    for line in host_notes {
        out.say(line);
    }
    for line in v1_scan.report() {
        out.say(line);
    }
    if opts.migrate_root_context {
        for line in root_context_report(&root, &leader) {
            out.say(line);
        }
    }
    for run in runs.iter().filter(|r| r.stale_claim()) {
        out.say(format!(
            "stale claim: .agent-flow/runs/{}/active (the run has ended; not counted as active)",
            run.run
        ));
    }
    // A user line that hides a team-tracked file is a diagnosis, not a block.
    if let Some(git) = git.as_deref() {
        let ignored = (|| -> io::Result<std::process::Output> {
            let mut child = controller_git_command(git, &leader)
                .args(["check-ignore", "--no-index", "-v", "-z", "--stdin"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let mut input = child.stdin.take().expect("piped stdin");
            let paths = format!("{}\0", exclude::TRACKABLE.join("\0"));
            let written = io::Write::write_all(&mut input, paths.as_bytes());
            drop(input);
            let output = child.wait_with_output()?;
            written?;
            Ok(output)
        })();
        if let Ok(o) = ignored {
            // -v includes negated matches; -z keeps pattern and path unambiguous.
            let fields: Vec<_> = o.stdout.split(|b| *b == 0).collect();
            for entry in fields.chunks_exact(4) {
                let [source, number, pattern, path] = entry else {
                    unreachable!()
                };
                if pattern.starts_with(b"!") {
                    continue;
                }
                let line = format!(
                    "{}:{}:{}\t{}",
                    String::from_utf8_lossy(source),
                    String::from_utf8_lossy(number),
                    String::from_utf8_lossy(pattern),
                    String::from_utf8_lossy(path),
                );
                out.say(format!(
                    "warning: exclude hides a team-tracked path — {line} (remove or narrow that \
                     line; the kit block keeps it trackable only when nothing else ignores its \
                     parent)"
                ));
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::faults;
    use std::fs;

    /// One `install()` at a time across test threads: a child that one
    /// install forks inherits the other thread's lease and probe fds until
    /// it execs (CLOEXEC acts only at exec), so a parallel install could see
    /// its own lease held (`EWOULDBLOCK`) or its probe busy.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        crate::fsutil::faults::serial()
    }

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-install-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".git/objects")).unwrap();
        fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::canonicalize(&dir).unwrap()
    }

    fn opts() -> Options {
        Options {
            claude: false,
            hooks: true,
            ci: true,
            ..Options::default()
        }
    }

    fn run(leader: &Path, bytes: &[u8]) -> Outcome {
        let origin = Origin {
            path: Path::new("/opt/af-origin"),
            bytes,
            version: "2.0.0-alpha.0",
        };
        let _serial = serial();
        install(&opts(), leader, &state_root::Env::default(), &origin)
    }

    fn snapshot(leader: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for rel in [
            BINARY,
            ".agent-flow/skills/agent-flow/SKILL.md",
            ".agent-flow/profiles/generic.yaml",
            EXCLUDE,
        ] {
            out.insert(
                rel.to_owned(),
                fs::read(leader.join(rel)).unwrap_or_default(),
            );
        }
        out
    }

    /// A crash before each durable mutation, first install and upgrade:
    /// the next install (by a different origin) resumes and converges.
    const ORIGIN_A: &[u8] = b"#!/bin/sh\n# origin-A\n";
    const ORIGIN_B: &[u8] = b"#!/bin/sh\n# origin-B\n";
    const ORIGIN_C: &[u8] = b"#!/bin/sh\n# origin-C\n";

    #[test]
    fn every_crash_point_resumes_on_the_next_install() {
        let reference = repo("reference");
        faults::arm(None);
        assert_eq!(run(&reference, ORIGIN_C).code, 0);
        let expected = snapshot(&reference);
        for upgrade in [false, true] {
            let leader = repo(if upgrade { "count-up" } else { "count-first" });
            if upgrade {
                assert_eq!(run(&leader, ORIGIN_A).code, 0);
            }
            faults::arm(None);
            assert_eq!(run(&leader, ORIGIN_B).code, 0);
            let total = faults::count();
            assert!(total > 10);
            for n in 1..=total {
                let leader = repo(&format!("crash-{upgrade}-{n}"));
                faults::arm(None);
                if upgrade {
                    assert_eq!(run(&leader, ORIGIN_A).code, 0);
                }
                faults::arm(Some(n));
                let crashed = run(&leader, ORIGIN_B);
                assert_ne!(crashed.code, 0, "crash point {n} did not interrupt");
                faults::arm(None);
                let resumed = run(&leader, ORIGIN_C);
                assert_eq!(
                    resumed.code, 0,
                    "upgrade={upgrade} crash point {n}: {}",
                    resumed.stderr
                );
                assert!(!resumed.stdout.contains("user-modified"), "crash point {n}");
                assert_eq!(
                    snapshot(&leader),
                    expected,
                    "upgrade={upgrade} crash point {n}"
                );
                let journal = Journal::parse(&fs::read(leader.join(JOURNAL)).unwrap()).unwrap();
                assert!(journal.committed);
                fs::remove_dir_all(&leader).unwrap();
            }
            fs::remove_dir_all(&leader).ok();
        }
        fs::remove_dir_all(&reference).unwrap();
    }

    fn recover(leader: &Path, bytes: &[u8]) -> Outcome {
        let origin = Origin {
            path: Path::new("/opt/af-origin"),
            bytes,
            version: "2.0.0-alpha.0",
        };
        let opts = Options {
            recover: true,
            ..opts()
        };
        let _serial = serial();
        install(&opts, leader, &state_root::Env::default(), &origin)
    }

    /// `install --recover` interrupted before each durable mutation (from
    /// the write-ahead marker to the commit) resumes the same recovery.
    #[test]
    fn every_recover_crash_point_resumes_the_same_recovery() {
        let reference = repo("rec-reference");
        faults::arm(None);
        assert_eq!(run(&reference, ORIGIN_C).code, 0);
        let expected = snapshot(&reference);
        let damaged = b"{damaged".to_vec();
        let setup = |name: &str| {
            let leader = repo(name);
            faults::arm(None);
            assert_eq!(run(&leader, ORIGIN_A).code, 0);
            fs::write(leader.join(KIT_JSON), &damaged).unwrap();
            leader
        };
        let counting = setup("rec-count");
        faults::arm(None);
        assert_eq!(recover(&counting, ORIGIN_B).code, 0, "clean recover");
        let total = faults::count();
        fs::remove_dir_all(&counting).unwrap();
        for n in 1..=total {
            let leader = setup(&format!("rec-crash-{n}"));
            faults::arm(Some(n));
            assert_ne!(recover(&leader, ORIGIN_B).code, 0, "crash point {n}");
            faults::arm(None);
            let plain = run(&leader, ORIGIN_C);
            let committed = !leader.join(RECOVER).exists()
                && Journal::parse(&fs::read(leader.join(JOURNAL)).unwrap_or_default())
                    .is_ok_and(|j| j.committed);
            assert!(
                committed || plain.code == 2,
                "crash point {n}: plain install must not skip the recovery"
            );
            let resumed = recover(&leader, ORIGIN_C);
            assert_eq!(resumed.code, 0, "crash point {n}: {}", resumed.stderr);
            assert_eq!(snapshot(&leader), expected, "crash point {n}");
            assert!(!leader.join(RECOVER).exists(), "crash point {n}");
            let kept = fs::read(leader.join(format!("{KIT}/corrupt-1/kit.json"))).unwrap();
            assert_eq!(kept, damaged, "crash point {n}");
            assert!(
                !leader.join(format!("{KIT}/corrupt-2")).exists(),
                "crash point {n}"
            );
            fs::remove_dir_all(&leader).unwrap();
        }
        fs::remove_dir_all(&reference).unwrap();
    }

    fn maint_opts() -> Options {
        Options {
            force_managed: true,
            restore: vec![".agent-flow/backups/1/profiles/generic.yaml".to_owned()],
            // The tracked-file judgement needs git (explicit pin, no PATH search).
            toolchain: [("git".to_owned(), PathBuf::from("/usr/bin/git"))].into(),
            ..opts()
        }
    }

    fn run_with(leader: &Path, bytes: &[u8], opts: &Options) -> Outcome {
        let origin = Origin {
            path: Path::new("/opt/af-origin"),
            bytes,
            version: "2.0.0-alpha.0",
        };
        let _serial = serial();
        install(opts, leader, &state_root::Env::default(), &origin)
    }

    const USER_SKILL: &[u8] = b"---\nname: agent-flow\n---\n# team rules\n";
    const RETIRED_OWNED: &str = ".agent-flow/skills/retired/SKILL.md";
    const RETIRED_EDITED: &str = ".agent-flow/templates/old.md";
    const RESTORE_ME: &[u8] = b"id: generic\n# restored\n";

    /// An installation with a user edit, two retired records (one edited)
    /// and a backup to restore.
    fn maint_setup(name: &str) -> PathBuf {
        let leader = repo(name);
        // A fork, so under the crate-wide test lock like every install():
        // the child inherits other threads' lease fds until it execs.
        let init = {
            let _serial = serial();
            Command::new("/usr/bin/git")
                .args(["init", "-q"])
                .current_dir(&leader)
                .env_clear()
                .status()
                .unwrap()
        };
        assert!(init.success());
        faults::arm(None);
        assert_eq!(run(&leader, ORIGIN_A).code, 0);
        fs::write(
            leader.join(".agent-flow/skills/agent-flow/SKILL.md"),
            USER_SKILL,
        )
        .unwrap();
        fs::create_dir_all(leader.join(".agent-flow/skills/retired")).unwrap();
        fs::write(leader.join(RETIRED_OWNED), b"retired kit skill\n").unwrap();
        fs::write(leader.join(RETIRED_EDITED), b"edited retired\n").unwrap();
        fs::create_dir_all(leader.join(".agent-flow/backups/1/profiles")).unwrap();
        fs::write(
            leader.join(".agent-flow/backups/1/profiles/generic.yaml"),
            RESTORE_ME,
        )
        .unwrap();
        let mut receipt = Receipt::parse(&fs::read(leader.join(RECEIPT)).unwrap()).unwrap();
        receipt.files.insert(
            RETIRED_OWNED.into(),
            fsutil::sha256_hex(b"retired kit skill\n"),
        );
        receipt.files.insert(
            RETIRED_EDITED.into(),
            fsutil::sha256_hex(b"what the kit wrote\n"),
        );
        fs::write(
            leader.join(RECEIPT),
            fsutil::json_bytes(&receipt.to_value()),
        )
        .unwrap();
        leader
    }

    /// Every file below `.agent-flow/` (bytes) and the receipt's records.
    fn maint_state(leader: &Path) -> (BTreeMap<String, Vec<u8>>, Receipt) {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    walk(&path, base, out);
                } else if meta.is_file() {
                    let rel = path
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(&leader.join(".agent-flow"), leader, &mut files);
        let mut receipt = Receipt::parse(&fs::read(leader.join(RECEIPT)).unwrap()).unwrap();
        receipt.generation = 0;
        (files, receipt)
    }

    /// Prune, `--force-managed` and `--restore-backup` interrupted before
    /// each durable mutation: the same install again converges to the
    /// uninterrupted result, and at every point each user byte is in place
    /// or under `.agent-flow/backups/` (§32.x 1b-install-maint).
    #[test]
    fn every_maintenance_crash_point_resumes_without_losing_bytes() {
        let reference = maint_setup("maint-reference");
        faults::arm(None);
        let clean = run_with(&reference, ORIGIN_C, &maint_opts());
        assert_eq!(clean.code, 0, "{}", clean.stderr);
        let expected = maint_state(&reference);
        assert!(!reference.join(RETIRED_OWNED).exists());
        assert!(!reference.join(RETIRED_EDITED).exists());
        assert_eq!(
            fs::read(reference.join(".agent-flow/profiles/generic.yaml")).unwrap(),
            RESTORE_ME
        );
        let counting = maint_setup("maint-count");
        faults::arm(None);
        assert_eq!(run_with(&counting, ORIGIN_B, &maint_opts()).code, 0);
        let total = faults::count();
        fs::remove_dir_all(&counting).unwrap();
        let kept = |leader: &Path, bytes: &[u8]| maint_state(leader).0.values().any(|v| v == bytes);
        for n in 1..=total {
            let leader = maint_setup(&format!("maint-crash-{n}"));
            faults::arm(Some(n));
            let crashed = run_with(&leader, ORIGIN_B, &maint_opts());
            assert_ne!(crashed.code, 0, "crash point {n} did not interrupt");
            faults::arm(None);
            for bytes in [
                USER_SKILL,
                b"retired kit skill\n".as_slice(),
                b"edited retired\n",
                RESTORE_ME,
            ] {
                assert!(kept(&leader, bytes), "crash point {n} lost {bytes:?}");
            }
            let resumed = run_with(&leader, ORIGIN_C, &maint_opts());
            assert_eq!(resumed.code, 0, "crash point {n}: {}", resumed.stderr);
            assert_eq!(maint_state(&leader), expected, "crash point {n}");
            fs::remove_dir_all(&leader).unwrap();
        }
        fs::remove_dir_all(&reference).unwrap();
    }

    const V1_CUSTOM: &str = "./custom-hook.sh";

    /// A checkout a v1 project left: exact v1 entries next to a custom hook
    /// in `.claude/settings.json`, only the old relative form in
    /// `.codex/hooks.json` (hand-written; v1 is never run).
    fn v1_setup(name: &str) -> (PathBuf, Vec<u8>, Vec<u8>) {
        let leader = repo(name);
        let init = {
            let _serial = serial();
            Command::new("/usr/bin/git")
                .args(["init", "-q"])
                .current_dir(&leader)
                .env_clear()
                .status()
                .unwrap()
        };
        assert!(init.success());
        let root = leader.to_string_lossy().into_owned();
        let v1 = |name: &str| {
            json!({"type": "command", "command": format!(
                "{} {}",
                claude::shell_quote(&format!("{root}/.agent-flow/bin/agent-flow-hook")),
                claude::shell_quote(&format!("{root}/.agent-flow/scripts/hooks/{name}"))
            )})
        };
        let settings = json_file(&json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [v1("guard-protected-branch.sh"),
                            {"type": "command", "command": V1_CUSTOM}]}],
            "Stop": [{"hooks": [v1("show-phase-status.sh")]}]}}));
        let codex = json_file(&json!({"hooks": {"PostToolUse": [{"hooks": [
            {"type": "command", "command": ".agent-flow/scripts/hooks/comment-checker.py"}]}]}}));
        fs::create_dir_all(leader.join(".claude")).unwrap();
        fs::write(leader.join(".claude/settings.json"), &settings).unwrap();
        fs::create_dir_all(leader.join(".codex")).unwrap();
        fs::write(leader.join(".codex/hooks.json"), &codex).unwrap();
        (leader, settings, codex)
    }

    fn v1_opts() -> Options {
        Options {
            claude: true,
            ci: false,
            remove_v1: true,
            toolchain: [("git".to_owned(), PathBuf::from("/usr/bin/git"))].into(),
            ..opts()
        }
    }

    /// Host files and backups, the leader path normalised.
    fn v1_state(leader: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let needle = leader.to_string_lossy().into_owned();
        for top in [".claude", ".codex", ".agent-flow/backups"] {
            let mut stack = vec![leader.join(top)];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    let meta = fs::symlink_metadata(&path).unwrap();
                    let rel = path
                        .strip_prefix(leader)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    if meta.is_dir() {
                        stack.push(path);
                    } else if meta.is_file() {
                        let text = String::from_utf8_lossy(&fs::read(&path).unwrap())
                            .replace(&needle, "<leader>");
                        out.insert(rel, text.into_bytes());
                    }
                }
            }
        }
        out
    }

    /// `install --remove-v1-registrations` interrupted before each durable
    /// mutation: the same install again converges, and at every point each
    /// v1 file's original bytes are in place or under `.agent-flow/backups/`
    /// (§32.x feat/1b-uninstall-v1).
    #[test]
    fn every_v1_removal_crash_point_resumes_without_losing_bytes() {
        let (reference, _, _) = v1_setup("v1-reference");
        faults::arm(None);
        let clean = run_with(&reference, ORIGIN_C, &v1_opts());
        assert_eq!(clean.code, 0, "{}", clean.stderr);
        let expected = v1_state(&reference);
        assert!(!reference.join(".codex/hooks.json").exists());
        let (counting, _, _) = v1_setup("v1-count");
        faults::arm(None);
        assert_eq!(run_with(&counting, ORIGIN_B, &v1_opts()).code, 0);
        let total = faults::count();
        fs::remove_dir_all(&counting).unwrap();
        for n in 1..=total {
            let (leader, settings, codex) = v1_setup(&format!("v1-crash-{n}"));
            faults::arm(Some(n));
            assert_ne!(
                run_with(&leader, ORIGIN_B, &v1_opts()).code,
                0,
                "crash point {n} did not interrupt"
            );
            faults::arm(None);
            let mut kept: Vec<Vec<u8>> = Vec::new();
            for rel in [".claude/settings.json", ".codex/hooks.json"] {
                kept.extend(fs::read(leader.join(rel)));
                for g in 1..=3 {
                    kept.extend(fs::read(
                        leader.join(format!(".agent-flow/backups/{g}/host/{rel}")),
                    ));
                }
            }
            assert!(
                kept.contains(&settings),
                "crash point {n} lost settings.json"
            );
            assert!(kept.contains(&codex), "crash point {n} lost hooks.json");
            let resumed = run_with(&leader, ORIGIN_C, &v1_opts());
            assert_eq!(resumed.code, 0, "crash point {n}: {}", resumed.stderr);
            assert_eq!(v1_state(&leader), expected, "crash point {n}");
            fs::remove_dir_all(&leader).unwrap();
        }
        fs::remove_dir_all(&reference).unwrap();
    }

    #[test]
    fn install_with_pin_check_refuses_before_writing() {
        let leader = repo("pin-check-refuse");
        let origin = Origin {
            path: Path::new("/opt/af-origin"),
            bytes: b"origin-A",
            version: "2.0.0-alpha.0",
        };
        let _serial = serial();
        let out = install_with_pin_check(
            &opts(),
            &leader,
            &state_root::Env::default(),
            &origin,
            |_| Err(("state_root_mismatch: pinned vs active".to_owned(), 78)),
        );
        assert_eq!(out.code, 78);
        assert!(out.stderr.contains("state_root_mismatch"), "{}", out.stderr);
        assert!(!leader.join(KIT_JSON).exists());
        fs::remove_dir_all(&leader).unwrap();
    }

    #[test]
    fn versions_order_pre_releases_below_releases() {
        assert!(version_key("2.0.0-alpha.0") < version_key("2.0.0"));
        assert!(version_key("1.9.9") < version_key("2.0.0-alpha.0"));
        assert!(version_key("x").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn install_and_recover_replace_readonly_0555_binary() {
        use std::os::unix::fs::PermissionsExt;

        faults::arm(None);
        for use_recover in [false, true] {
            let leader = repo(&format!("ro-0555-{use_recover}"));
            let first = run(&leader, b"origin-A");
            assert_eq!(first.code, 0, "first install stderr: {}", first.stderr);
            fs::set_permissions(leader.join(BINARY), fs::Permissions::from_mode(0o555)).unwrap();
            let outcome = if use_recover {
                recover(&leader, b"origin-B")
            } else {
                run(&leader, b"origin-B")
            };
            assert_eq!(outcome.code, 0, "recover={use_recover}: {}", outcome.stderr);
            assert_eq!(fs::read(leader.join(BINARY)).unwrap(), b"origin-B");
            fs::remove_dir_all(&leader).unwrap();
        }
    }
}
