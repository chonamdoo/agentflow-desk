//! The leader snapshot and the tripwire comparison (design §7.2 three axes,
//! #165·#169·#97·#125·#146·#163·#167·#170).
//!
//! A snapshot has the three axes of the leader: HEAD (branch + oid, and the
//! length of the leader's `logs/HEAD` when it was taken), status (every
//! dirty path — tracked changes and untracked non-ignored files — with a
//! content digest) and the security digest (`refs/replace/`, alternates,
//! `shallow`, `config`, `hooks/`, `info/attributes`), plus the execution
//! surface (`.agent-flow/bin/*`, the Claude registration, the kit binary).
//!
//! The tripwire never writes the leader: git runs with
//! `GIT_OPTIONAL_LOCKS=0` (no index refresh) and the controller env of
//! §7.2; the only file it writes is its own stamp cache in the runtime
//! record path `.agent-flow/cache/`. A normal pull passes: HEAD may move
//! along a chain of fast-forward entries the leader recorded in its own
//! reflog after the snapshot (same branch, each hop an ancestor). `.DS_Store`
//! is the only path exception. An unreadable file has the stable sentinel
//! `unreadable`, distinct from an absent path, a directory or a symlink.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use af_core::taxonomy::HeadDriftKind;

use crate::repo::{self, Head};

pub const FORMAT: u64 = 1;
pub const CACHE_FORMAT: u64 = 1;
pub const CACHE_FILE: &str = "tripwire-stamps.json";
const GIT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HOPS: usize = 64;

/// Runtime record paths under the leader that v2 processes write (§7.2 (a)).
pub const RUNTIME_RECORD_PREFIXES: [&str; 5] = [
    ".agent-flow/bindings/",
    ".agent-flow/cache/",
    ".agent-flow/runs/",
    ".agent-flow/spool/",
    ".agent-flow-scratch/",
];

/// The only tripwire path exception (#163).
pub const EXEMPT_NAME: &str = ".DS_Store";

/// Execution-surface paths, relative to the leader.
pub const SURFACE: [&str; 3] = [
    ".agent-flow/bin/af",
    ".agent-flow/bin/agent-flow",
    ".claude/settings.local.json",
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub format: u64,
    pub head: Option<Head>,
    pub reflog_len: u64,
    /// `None` when git could not be asked (status axis unobserved).
    pub status: Option<BTreeMap<String, String>>,
    pub security: String,
    pub surface: BTreeMap<String, String>,
    /// Why the status axis is unobserved (never serialized: a binding
    /// stores the observation, not the failure).
    #[serde(skip)]
    pub failure: Option<GitFailure>,
    /// What `git status` listed before paths were made lossy strings and
    /// before the exempt filter (never serialized, never compared: the
    /// ledger, the binding and every digest are unchanged).
    #[serde(skip)]
    pub raw_status: RawStatus,
}

/// Raw facts of the status axis (proposal auto-assemble §3.7 B): the lossy
/// map `status` can fold two distinct raw paths (`spec\xff.md` and
/// `spec\u{fffd}.md`) into one key, so the count of entries that passed the
/// exempt filter and whether any of those paths was not UTF-8 are kept apart.
#[derive(Clone, Copy, Debug, Default)]
pub struct RawStatus {
    /// Porcelain entries that are not exempt (computed on the raw entries).
    pub entries: usize,
    /// Any such entry's path bytes (or a flagged tracked file's) are not UTF-8.
    pub non_utf8: bool,
}

/// A raw fact never makes two snapshots differ (it is not part of what a
/// binding or a drift compares).
impl PartialEq for RawStatus {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for RawStatus {}

/// A git call of the snapshot that did not answer (#111): a spawn failure,
/// a timeout or a non-zero exit, with whether it was lock contention (#112).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GitFailure {
    pub contended: bool,
    pub detail: String,
}

/// Whether git's stderr reports a lock held by someone else (the only
/// failure a snapshot retries, #112).
pub fn lock_contention(stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr);
    (text.contains(".lock") && (text.contains("File exists") || text.contains("Unable to create")))
        || text.contains("cannot lock ref")
}

fn failure_of(answer: &Option<(i32, Vec<u8>, Vec<u8>)>, what: &str) -> Option<GitFailure> {
    match answer {
        Some((0, _, _)) => None,
        Some((code, _, err)) => Some(GitFailure {
            contended: lock_contention(err),
            detail: format!(
                "git {what} exited {code}: {}",
                String::from_utf8_lossy(err)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
            ),
        }),
        None => Some(GitFailure {
            contended: false,
            detail: format!("git {what} could not run or timed out"),
        }),
    }
}

/// The digest of the status axis report (`leader.observed.report_digest`,
/// §7.2): the dirty paths with their porcelain codes and content digests.
/// `None` when the status axis is unobserved.
pub fn status_report_digest(snapshot: &Snapshot) -> Option<String> {
    let status = snapshot.status.as_ref()?;
    let value = serde_json::to_value(status).ok()?;
    Some(af_core::ledger::sha256_hex(&af_core::ledger::canonical(
        &value,
    )))
}

/// [`capture`] repeated while the only failure is lock contention, a whole
/// snapshot at a time (#112: bounded, never a mix of partial observations).
pub fn capture_retrying(
    leader: &Path,
    common: &Path,
    git: Option<&Git>,
    sweep: Sweep,
    kit: &[PathBuf],
) -> Snapshot {
    let mut snapshot = capture(leader, common, git, sweep, kit);
    for attempt in 1..=CONTENTION_RETRIES {
        if !snapshot.failure.as_ref().is_some_and(|f| f.contended) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20 * u64::from(attempt)));
        snapshot = capture(leader, common, git, sweep, kit);
    }
    snapshot
}

/// Snapshots retaken after lock contention (#112).
pub const CONTENTION_RETRIES: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// Tracked changes and untracked non-ignored files.
    Default,
    /// `leader_tripwire: tracked-only` (#170): ignored and untracked paths
    /// narrowed away, tracked leaks still seen.
    TrackedOnly,
}

/// The pinned git of the installation and the controller gitconfig.
#[derive(Clone, Debug)]
pub struct Git {
    pub path: PathBuf,
    pub gitconfig: PathBuf,
    /// Optional child spawner (e.g. `af_sandbox::spawn_with_pdeathsig`) so starter
    /// observation git children inherit parent-death protection (CONTRACTS.md §4.6).
    pub spawn_fn: Option<fn(&mut Command) -> std::io::Result<std::process::Child>>,
}

impl Git {
    /// Run git in `dir` with the controller env (§7.2); `None` on spawn
    /// failure or timeout.
    pub fn run(&self, dir: &Path, args: &[&str]) -> Option<(i32, Vec<u8>)> {
        self.run_full(dir, args).map(|(code, out, _)| (code, out))
    }

    /// [`Git::run`] with stderr (bounded) for failure classification.
    pub fn run_full(&self, dir: &Path, args: &[&str]) -> Option<(i32, Vec<u8>, Vec<u8>)> {
        let mut command = Command::new(&self.path);
        command
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.commitGraph=false",
                "-c",
                "gc.auto=0",
                "-c",
                "gc.autoDetach=false",
                "-c",
                "maintenance.auto=false",
                "-c",
                "core.quotePath=false",
                "-C",
            ])
            .arg(dir)
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_GRAFT_FILE", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if self.gitconfig.is_file() {
            command.env("GIT_CONFIG_GLOBAL", &self.gitconfig);
        } else {
            command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        }
        if let Some(home) = std::env::var_os("HOME") {
            command.env("HOME", home);
        }
        let mut child = match self.spawn_fn {
            Some(spawner) => spawner(&mut command),
            None => command.spawn(),
        }
        .ok()?;
        let mut stdout = child.stdout.take()?;
        let stderr = child.stderr.take()?;
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = stdout.read_to_end(&mut out);
            out
        });
        let err_reader = std::thread::spawn(move || {
            let mut err = Vec::new();
            let _ = stderr.take(64 * 1024).read_to_end(&mut err);
            err
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < GIT_TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        let out = reader.join().ok()?;
        let err = err_reader.join().unwrap_or_default();
        Some((status.code().unwrap_or(-1), out, err))
    }

    pub fn is_ancestor(&self, dir: &Path, old: &str, new: &str) -> Option<bool> {
        match self.run(dir, &["merge-base", "--is-ancestor", old, new])?.0 {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime_ns: i128,
    ctime_ns: i128,
    sha256: String,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct CacheFile {
    format: u64,
    device: i128,
    entries: BTreeMap<String, Stamp>,
}

/// The stamp cache: a performance aid that never reduces detection (#167).
pub struct Cache {
    path: Option<PathBuf>,
    device: u64,
    old: BTreeMap<String, Stamp>,
    new: BTreeMap<String, Stamp>,
}

fn is_sha(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn ns(secs: i64, nsec: i64) -> i128 {
    i128::from(secs) * 1_000_000_000 + i128::from(nsec)
}

fn real_dir(path: &Path) -> Option<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(false),
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Some(true),
        _ => None,
    }
}

impl Cache {
    pub fn load(leader: &Path) -> Cache {
        let device = fs::metadata(leader).map_or(0, |m| m.dev());
        let dir = leader.join(".agent-flow").join("cache");
        let usable =
            real_dir(&leader.join(".agent-flow")) == Some(true) && real_dir(&dir).is_some();
        let path = usable.then(|| dir.join(CACHE_FILE));
        let mut old = BTreeMap::new();
        if let Some(path) = &path
            && let Ok(meta) = fs::symlink_metadata(path)
            && meta.is_file()
            && let Ok(bytes) = fs::read(path)
            && let Ok(file) = serde_json::from_slice::<CacheFile>(&bytes)
            && file.format == CACHE_FORMAT
            && file.device == i128::from(device)
        {
            old = file.entries;
        }
        Cache {
            path,
            device,
            old,
            new: BTreeMap::new(),
        }
    }

    /// The digest of one path (`key` = its cache key).
    pub fn digest(&mut self, key: &str, path: &Path) -> String {
        let meta = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return "absent".into(),
            Err(_) => return "unreadable".into(),
            Ok(meta) => meta,
        };
        let kind = meta.file_type();
        if kind.is_symlink() {
            return match fs::read_link(path) {
                Ok(target) => format!("symlink:{}", target.to_string_lossy()),
                Err(_) => "unreadable".into(),
            };
        }
        if kind.is_dir() {
            return "dir".into();
        }
        if !kind.is_file() {
            return "special".into();
        }
        let stamp = |sha256: String| Stamp {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.size(),
            mtime_ns: ns(meta.mtime(), meta.mtime_nsec()),
            ctime_ns: ns(meta.ctime(), meta.ctime_nsec()),
            sha256,
        };
        let probe = stamp(String::new());
        if let Some(entry) = self.old.get(key)
            && probe.ctime_ns != 0
            && entry.dev == probe.dev
            && entry.dev == self.device
            && entry.ino == probe.ino
            && entry.size == probe.size
            && entry.mtime_ns == probe.mtime_ns
            && entry.ctime_ns == probe.ctime_ns
            && is_sha(&entry.sha256)
        {
            let entry = entry.clone();
            let sha = entry.sha256.clone();
            self.new.insert(key.to_owned(), entry);
            return sha;
        }
        let digest = digest_file(path);
        if is_sha(&digest) && probe.ctime_ns != 0 {
            self.new.insert(key.to_owned(), stamp(digest.clone()));
        }
        digest
    }

    /// Persist (`O_EXCL` tmp + rename) when the entries changed.
    pub fn store(self) {
        let Some(path) = self.path else { return };
        if self.new == self.old {
            return;
        }
        let Some(dir) = path.parent() else { return };
        if real_dir(dir) == Some(false)
            && fs::create_dir(dir).is_err()
            && real_dir(dir) != Some(true)
        {
            return;
        }
        if real_dir(dir) != Some(true) {
            return;
        }
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        let file = CacheFile {
            format: CACHE_FORMAT,
            device: i128::from(self.device),
            entries: self.new,
        };
        let Ok(bytes) = serde_json::to_vec(&file) else {
            return;
        };
        let tmp = dir.join(format!(
            "{CACHE_FILE}.tmp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let written = (|| -> io::Result<()> {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
                .open(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// Content digest, or the stable sentinel `unreadable` (#125).
pub fn digest_content(read: impl FnOnce() -> io::Result<Vec<u8>>) -> String {
    match read() {
        Ok(bytes) => af_core::ledger::sha256_hex(&bytes),
        Err(_) => "unreadable".into(),
    }
}

/// The sha256 of a file's bytes, streamed through a bounded buffer: the same
/// lowercase hex as `sha256_hex` over its content, and the same `unreadable`
/// sentinel as [`digest_content`] when it cannot be read. No size limit — the
/// observation means what it meant before, with bounded memory.
pub fn digest_file(path: &Path) -> String {
    use io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return "unreadable".into();
    };
    let mut hasher = af_core::ledger::StreamHasher::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return hasher.finish_hex(),
            Ok(n) => hasher.update(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return "unreadable".into(),
        }
    }
}

fn exempt(rel: &str) -> bool {
    rel.rsplit('/').next() == Some(EXEMPT_NAME)
        || RUNTIME_RECORD_PREFIXES
            .iter()
            .any(|p| rel.starts_with(p) || format!("{rel}/") == *p)
}

/// The raw facts of `git status --porcelain=v1 -z` output: how many entries
/// are not exempt, and whether any of their paths is not valid UTF-8.
pub fn raw_status_of(bytes: &[u8]) -> RawStatus {
    let mut raw = RawStatus::default();
    for entry in bytes.split(|b| *b == 0) {
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let path = &entry[3..];
        if exempt(&String::from_utf8_lossy(path)) {
            continue;
        }
        raw.entries += 1;
        raw.non_utf8 |= std::str::from_utf8(path).is_err();
    }
    raw
}

/// Parse `git status --porcelain=v1 -z --no-renames` output.
pub fn parse_status(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in bytes.split(|b| *b == 0) {
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let xy = String::from_utf8_lossy(&entry[..2]).into_owned();
        let path = String::from_utf8_lossy(&entry[3..]).into_owned();
        out.push((xy, path));
    }
    out
}

fn walk(root: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 16 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => walk(&path, out, depth + 1),
            Ok(_) => out.push(path),
            Err(_) => {}
        }
    }
}

/// The files `include.path` / `includeIf.*.path` of a git config name,
/// nested up to 5 levels (§7.2 "`config`(+ `include`/`includeIf` 대상 파일)").
fn config_includes(config: &Path, depth: usize) -> Vec<PathBuf> {
    if depth > 5 {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(config) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut in_include = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            let header = line.trim_start_matches('[').to_ascii_lowercase();
            in_include = header.starts_with("include]") || header.starts_with("includeif ");
            continue;
        }
        if !in_include {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("path") {
            continue;
        }
        let value = value.trim().trim_matches('"');
        let path = if let Some(rest) = value.strip_prefix("~/") {
            match std::env::var_os("HOME") {
                Some(home) => PathBuf::from(home).join(rest),
                None => continue,
            }
        } else if Path::new(value).is_absolute() {
            PathBuf::from(value)
        } else {
            config
                .parent()
                .map_or_else(|| PathBuf::from(value), |d| d.join(value))
        };
        out.extend(config_includes(&path, depth + 1));
        out.push(path);
    }
    out
}

/// The security digest of `<common>` (design §7.2 보안 digest 축; also the
/// verify bracket, §9 (3)).
pub fn security_digest(common: &Path) -> String {
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in ["refs/replace", "hooks"] {
        walk(&common.join(dir), &mut files, 0);
    }
    for file in [
        "objects/info/alternates",
        "shallow",
        "config",
        "info/attributes",
    ] {
        files.push(common.join(file));
    }
    af_core::sort::ord(&mut files);
    let mut listing = String::new();
    for include in config_includes(&common.join("config"), 0) {
        listing.push_str(&format!(
            "include:{}\t{}\n",
            include.display(),
            digest_content(|| fs::read(&include))
        ));
    }
    for file in files {
        let rel = file
            .strip_prefix(common)
            .unwrap_or(&file)
            .to_string_lossy()
            .into_owned();
        let digest = match fs::symlink_metadata(&file) {
            Err(_) => "absent".to_owned(),
            Ok(m) if m.file_type().is_symlink() => {
                format!(
                    "symlink:{}",
                    fs::read_link(&file).unwrap_or_default().to_string_lossy()
                )
            }
            Ok(_) => digest_content(|| fs::read(&file)),
        };
        listing.push_str(&format!("{rel}\t{digest}\n"));
    }
    af_core::ledger::sha256_hex(listing.as_bytes())
}

/// Take a snapshot of the leader. `kit` lists execution-surface files
/// outside `.agent-flow/` (the kit binary, kit.json) by absolute path.
pub fn capture(
    leader: &Path,
    common: &Path,
    git: Option<&Git>,
    sweep: Sweep,
    kit: &[PathBuf],
) -> Snapshot {
    let mut cache = Cache::load(leader);
    let head = repo::head(common, common);
    let reflog_len = fs::metadata(common.join("logs").join("HEAD")).map_or(0, |m| m.len());
    let untracked = match sweep {
        Sweep::Default => "--untracked-files=all",
        Sweep::TrackedOnly => "--untracked-files=no",
    };
    let mut failure: Option<GitFailure>;
    let mut raw_status = RawStatus::default();
    let status = match git {
        None => {
            failure = Some(GitFailure {
                contended: false,
                detail: "git is not pinned".to_owned(),
            });
            None
        }
        Some(git) => {
            let answer = git.run_full(
                leader,
                &[
                    "status",
                    "--porcelain=v1",
                    "-z",
                    untracked,
                    "--ignored=no",
                    "--no-renames",
                ],
            );
            failure = failure_of(&answer, "status");
            match answer {
                Some((0, out, _)) => {
                    raw_status = raw_status_of(&out);
                    let mut map = BTreeMap::new();
                    for (xy, rel) in parse_status(&out) {
                        if exempt(&rel) {
                            continue;
                        }
                        let digest = cache.digest(&rel, &leader.join(&rel));
                        map.insert(rel, format!("{xy}:{digest}"));
                    }
                    Some(map)
                }
                _ => None,
            }
        }
    };
    // `assume-unchanged`/`skip-worktree` silence status and diff: watch the
    // flagged tracked files that exist on disk (#165; sparse-excluded absent
    // files are not watched).
    let status = match (status, git) {
        (Some(mut map), Some(git)) => {
            let answer = git.run_full(leader, &["ls-files", "-v", "-z"]);
            if failure.is_none() {
                failure = failure_of(&answer, "ls-files");
            }
            match answer {
                Some((0, out, _)) => {
                    for entry in out.split(|b| *b == 0) {
                        if entry.len() < 3 || entry[1] != b' ' {
                            continue;
                        }
                        let tag = entry[0];
                        if !(tag.is_ascii_lowercase() || tag == b'S') {
                            continue;
                        }
                        let rel = String::from_utf8_lossy(&entry[2..]).into_owned();
                        if std::str::from_utf8(&entry[2..]).is_err() && !exempt(&rel) {
                            raw_status.non_utf8 = true;
                        }
                        if exempt(&rel)
                            || map.contains_key(&rel)
                            || fs::symlink_metadata(leader.join(&rel)).is_err()
                        {
                            continue;
                        }
                        let digest = cache.digest(&rel, &leader.join(&rel));
                        map.insert(rel, format!("flag-{}:{digest}", tag as char));
                    }
                    Some(map)
                }
                _ => None,
            }
        }
        (status, _) => status,
    };
    let mut surface = BTreeMap::new();
    for rel in SURFACE {
        surface.insert(rel.to_owned(), cache.digest(rel, &leader.join(rel)));
    }
    for path in kit {
        let key = path.strip_prefix(leader).map_or_else(
            |_| path.to_string_lossy().into_owned(),
            |p| p.to_string_lossy().into_owned(),
        );
        surface.insert(key.clone(), cache.digest(&key, path));
    }
    cache.store();
    Snapshot {
        format: FORMAT,
        head,
        reflog_len,
        status,
        security: security_digest(common),
        surface,
        failure,
        raw_status,
    }
}

/// The reflog byte offset just after the last `logs/HEAD` line whose new
/// OID is `oid` (v2.10.10 §5·§7.2): where the hop chain of an accepted
/// observation recorded only in the ledger starts. When that line expired
/// (`gc.reflogExpire` drops the oldest lines first), the chain starts at the
/// first line whose *old* OID is `oid` (v2.10.11, X5). `u64::MAX` (neither,
/// or an unreadable reflog) makes every move `unrecorded`.
pub fn reflog_offset_after(common: &Path, oid: &str) -> u64 {
    let Ok(bytes) = fs::read(common.join("logs").join("HEAD")) else {
        return u64::MAX;
    };
    if oid.is_empty() {
        return u64::MAX;
    }
    let mut at = 0usize;
    let mut after_new = None;
    let mut first_old = None;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        let start = at;
        at += line.len();
        let mut parts = line.split(|b| *b == b' ');
        let old = parts.next();
        if parts.next() == Some(oid.as_bytes()) {
            after_new = Some(at);
        }
        if first_old.is_none() && old == Some(oid.as_bytes()) {
            first_old = Some(start);
        }
    }
    after_new.or(first_old).map_or(u64::MAX, |n| n as u64)
}

/// Every reflog hop of the leader since the snapshot, in time order, from
/// `old` to `new` (§7.2 (a)–(c), §32.9): hops are contiguous, a hop that
/// moves HEAD must be a fast-forward on the same branch, and a branch switch
/// (`checkout:`) anywhere in the chain is not a pull. `None` = verified,
/// `Some(why)` = not a recorded fast-forward.
fn verify_hops(
    common: &Path,
    leader: &Path,
    git: Option<&Git>,
    offset: u64,
    old: &str,
    new: &str,
) -> Option<(HeadDriftKind, String)> {
    let Ok(bytes) = fs::read(common.join("logs").join("HEAD")) else {
        return (old != new).then(|| (U, "the leader reflog is unreadable".to_owned()));
    };
    let Ok(offset) = usize::try_from(offset) else {
        return Some((U, "the reflog offset is invalid".to_owned()));
    };
    if bytes.len() < offset {
        return Some((U, "the leader reflog was rewritten".to_owned()));
    }
    const U: HeadDriftKind = HeadDriftKind::Unrecorded;
    let mut at = old.to_owned();
    let mut hops = 0;
    for line in bytes[offset..].split(|b| *b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(line);
        let message = text.split_once('\t').map_or("", |(_, m)| m);
        let mut parts = text.split(' ');
        let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
            return Some((U, "an unreadable reflog entry".to_owned()));
        };
        if a != at {
            return Some((
                U,
                format!(
                    "the reflog hop {} → {} does not continue from {}",
                    short_str(a),
                    short_str(b),
                    short_str(&at)
                ),
            ));
        }
        if message.starts_with("checkout:") {
            return Some((
                HeadDriftKind::Branch,
                format!("a branch switch in the leader ({message})"),
            ));
        }
        if a != b {
            hops += 1;
            if hops > MAX_HOPS {
                return Some((U, "too many reflog hops to verify".to_owned()));
            }
            let Some(git) = git else {
                return Some((U, "git is unavailable to verify the hop".to_owned()));
            };
            if git.is_ancestor(leader, a, b) != Some(true) {
                return Some((
                    HeadDriftKind::NonFf,
                    format!(
                        "{} → {} is not a fast-forward ({message})",
                        short_str(a),
                        short_str(b)
                    ),
                ));
            }
        }
        at = b.to_owned();
    }
    (at != new).then(|| {
        (
            U,
            "the move was not recorded in the leader reflog".to_owned(),
        )
    })
}

fn short_str(oid: &str) -> String {
    oid.chars().take(12).collect()
}

fn short(oid: Option<&String>) -> String {
    oid.map_or_else(|| "none".to_owned(), |o| o.chars().take(12).collect())
}

fn listed(keys: &[String]) -> String {
    let shown: Vec<&str> = keys.iter().take(8).map(String::as_str).collect();
    let more = keys.len().saturating_sub(shown.len());
    if more == 0 {
        shown.join(", ")
    } else {
        format!("{} (+{more} more)", shown.join(", "))
    }
}

/// The HEAD axis of `now` against an accepted snapshot (§7.2 (a)–(c),
/// §32.9): `None` when HEAD is the accepted ref and OID or moved along a
/// recorded chain of same-branch fast-forwards; otherwise the drift kind
/// and why. Condition (d) (run commits) is the controller's, not this.
pub fn head_axis(
    accepted: &Snapshot,
    now: &Snapshot,
    leader: &Path,
    common: &Path,
    git: Option<&Git>,
) -> Option<(HeadDriftKind, String)> {
    match (&accepted.head, &now.head) {
        (Some(a), Some(b)) if a.branch != b.branch => Some((
            HeadDriftKind::Branch,
            format!(
                "branch {} → {}",
                a.branch.as_deref().unwrap_or("(detached)"),
                b.branch.as_deref().unwrap_or("(detached)")
            ),
        )),
        (Some(a), Some(b)) if a.oid != b.oid => match (&a.oid, &b.oid) {
            (Some(old), Some(new)) => {
                verify_hops(common, leader, git, accepted.reflog_len, old, new)
            }
            _ => Some((
                HeadDriftKind::Unrecorded,
                "an unborn or unreadable HEAD".to_owned(),
            )),
        },
        (a, b) if a != b => Some((HeadDriftKind::Unrecorded, "HEAD is unreadable".to_owned())),
        _ => None,
    }
}

/// What changed between the bound snapshot and now (empty = nothing).
pub fn compare(
    bound: &Snapshot,
    now: &Snapshot,
    leader: &Path,
    common: &Path,
    git: Option<&Git>,
) -> Vec<String> {
    let mut findings = Vec::new();
    // HEAD axis (§32.9): the same ref and OID as the baseline is unchanged,
    // whatever happened in between; otherwise every reflog hop is verified.
    match (&bound.head, &now.head) {
        (Some(a), Some(b)) if a.branch != b.branch => findings.push(format!(
            "HEAD: branch {} → {}",
            a.branch.as_deref().unwrap_or("(detached)"),
            b.branch.as_deref().unwrap_or("(detached)")
        )),
        (Some(a), Some(b)) if a.oid != b.oid => {
            let why = match (&a.oid, &b.oid) {
                (Some(old), Some(new)) => {
                    verify_hops(common, leader, git, bound.reflog_len, old, new).map(|(_, why)| why)
                }
                _ => Some("an unborn or unreadable HEAD".to_owned()),
            };
            if let Some(why) = why {
                findings.push(format!(
                    "HEAD: {} moved {} → {} — {why}",
                    b.branch.as_deref().unwrap_or("(detached)"),
                    short(a.oid.as_ref()),
                    short(b.oid.as_ref())
                ));
            }
        }
        (a, b) if a != b => findings.push("HEAD: unreadable".to_owned()),
        _ => {}
    }
    if bound.status.is_none() || now.status.is_none() {
        findings.push(
            "status: unobserved (git is unavailable or timed out) — treated as a change".to_owned(),
        );
    }
    if let (Some(a), Some(b)) = (&bound.status, &now.status)
        && a != b
    {
        let keys: BTreeSet<&String> = af_core::sort::btree_set(a.keys().chain(b.keys()));
        let changed: Vec<String> = keys
            .into_iter()
            .filter(|k| a.get(*k) != b.get(*k))
            .cloned()
            .collect();
        findings.push(format!("status: {}", listed(&changed)));
    }
    if bound.security != now.security {
        findings.push(
            "security: repository metadata (refs/replace, alternates, shallow, config, hooks, info/attributes) changed"
                .to_owned(),
        );
    }
    if bound.surface != now.surface {
        let keys: BTreeSet<&String> =
            af_core::sort::btree_set(bound.surface.keys().chain(now.surface.keys()));
        let changed: Vec<String> = keys
            .into_iter()
            .filter(|k| bound.surface.get(*k) != now.surface.get(*k))
            .cloned()
            .collect();
        findings.push(format!("execution surface: {}", listed(&changed)));
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_files_get_a_stable_sentinel_distinct_from_other_states() {
        let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(digest_content(denied), "unreadable");
        assert_eq!(digest_content(denied), digest_content(denied));
        assert_ne!(digest_content(|| Ok(Vec::new())), "unreadable");
        assert_ne!(digest_content(|| Ok(Vec::new())), "absent");
    }

    #[test]
    fn only_ds_store_and_runtime_records_are_exempt() {
        for rel in [
            ".DS_Store",
            "a/b/.DS_Store",
            ".agent-flow/bindings/x.json",
            ".agent-flow/cache/s.json",
        ] {
            assert!(exempt(rel), "{rel}");
        }
        for rel in [
            "._DS_Store",
            ".DS_Store.bak",
            "DS_Store",
            ".agent-flow/profiles/x.yaml",
            "README.md",
            ".agent-flow/bin/af",
        ] {
            assert!(!exempt(rel), "{rel}");
        }
    }

    #[test]
    fn the_streaming_file_digest_is_the_sha256_of_the_bytes() {
        let dir = std::env::temp_dir().join(format!("af-digest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // Empty, shorter than a buffer, exactly a buffer, and several buffers plus a tail.
        for len in [0usize, 5, 64 * 1024, 3 * 64 * 1024 + 17] {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            let file = dir.join(format!("f{len}"));
            fs::write(&file, &bytes).unwrap();
            assert_eq!(
                digest_file(&file),
                af_core::ledger::sha256_hex(&bytes),
                "{len}"
            );
            assert_eq!(
                digest_file(&file),
                digest_content(|| fs::read(&file)),
                "{len}"
            );
        }
        assert_eq!(digest_file(&dir.join("absent")), "unreadable");
        assert_eq!(
            digest_file(&dir),
            "unreadable",
            "a directory cannot be read as a file"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn raw_status_counts_entries_before_paths_turn_lossy() {
        // Two distinct raw paths that one lossy string folds together.
        let out = b"?? docs/spec\xff.md\0?? docs/spec\xef\xbf\xbd.md\0";
        assert_eq!(parse_status(out).len(), 2);
        let keys: std::collections::BTreeSet<String> =
            parse_status(out).into_iter().map(|(_, p)| p).collect();
        assert_eq!(keys.len(), 1, "the lossy map folds them");
        let raw = raw_status_of(out);
        assert_eq!((raw.entries, raw.non_utf8), (2, true));
        // One clean path; exempt entries are not counted; short junk is skipped.
        let raw = raw_status_of(
            b"?? .agent-flow/spec.md\0?? sub/.DS_Store\0?? .agent-flow/runs/x/active\0x\0",
        );
        assert_eq!((raw.entries, raw.non_utf8), (1, false));
        // Two snapshots never differ by a raw fact.
        assert_eq!(RawStatus::default(), raw);
    }

    #[test]
    fn porcelain_parsing_keeps_status_and_path() {
        let out = b" M README.md\0?? new file.txt\0A  staged\0";
        assert_eq!(
            parse_status(out),
            vec![
                (" M".to_owned(), "README.md".to_owned()),
                ("??".to_owned(), "new file.txt".to_owned()),
                ("A ".to_owned(), "staged".to_owned()),
            ]
        );
    }

    /// The narrow sweep (#170) drops untracked paths and keeps tracked leaks.
    #[test]
    fn tracked_only_sweep_still_sees_tracked_changes() {
        let git = std::env::var_os("AF_TEST_GIT")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/usr/bin/git".into());
        if !git.is_file() {
            return;
        }
        let root = std::env::temp_dir().join(format!("af-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let g = Git {
            path: git,
            gitconfig: PathBuf::from("/dev/null"),
            spawn_fn: None,
        };
        assert_eq!(g.run(&root, &["init", "-q"]).unwrap().0, 0);
        fs::write(root.join("tracked.txt"), "a\n").unwrap();
        g.run(&root, &["add", "tracked.txt"]).unwrap();
        g.run(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@e",
                "commit",
                "-q",
                "-m",
                "c",
            ],
        )
        .unwrap();
        let common = root.join(".git");
        let base = capture(&root, &common, Some(&g), Sweep::TrackedOnly, &[]);
        fs::write(root.join("untracked.txt"), "x\n").unwrap();
        let after = capture(&root, &common, Some(&g), Sweep::TrackedOnly, &[]);
        assert!(compare(&base, &after, &root, &common, Some(&g)).is_empty());
        fs::write(root.join("tracked.txt"), "leak\n").unwrap();
        let leaked = capture(&root, &common, Some(&g), Sweep::TrackedOnly, &[]);
        let findings = compare(&base, &leaked, &root, &common, Some(&g));
        assert!(
            findings.iter().any(|f| f.contains("tracked.txt")),
            "{findings:?}"
        );
        let full = capture(&root, &common, Some(&g), Sweep::Default, &[]);
        assert!(full.status.as_ref().unwrap().contains_key("untracked.txt"));
        fs::remove_dir_all(root).unwrap();
    }
}
