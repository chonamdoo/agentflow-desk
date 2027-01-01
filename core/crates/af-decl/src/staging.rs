//! The staging store shared by skills and stacks (design §3·§5 INV-8 shared
//! input, §6 `skill attach`/`stack confirm`; R14 §2.2·§5, R15 §4.1):
//! `<common>/agent-flow/<kind>-staging.json` =
//! `{schema: 1, entries: [{seq, op, …, expected_declaration_digest, by, ts}]}`.
//!
//! Reading is strict: an absent file is "no pending entry", but a damaged
//! file, an unknown key, an unsupported schema or a broken `seq` sequence is
//! an error, never an empty staging. Appending is a CAS on the declaration
//! digest the caller previewed: under `<kind>-staging.lock`, the current
//! digest (computed by the caller from team ∪ local ∪ the staging read under
//! the lock) must equal `expected`, or nothing is written. Writes use the
//! storage primitive (`O_NOFOLLOW` directory fd, `O_EXCL` 0600 temporary
//! file, file fsync, `renameat`, directory fsync). The write CLIs are
//! `af skill attach|detach|add` and `af stack confirm|set|remove`.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, Mode, OFlags, flock, fsync, mkdirat, openat, renameat, unlinkat};
use serde_json::{Map, Value as J, json};

use crate::error::DeclError;
use crate::schema::{Cx, R, hex, index, name, obj, one_of, schema_one, seq, text, uint};
use crate::skills::is_node_path;
use crate::stacks;
use crate::yaml::{self, Node, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skills,
    Stacks,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Skills => "skills",
            Kind::Stacks => "stacks",
        }
    }

    pub fn file_name(self) -> String {
        format!("{}-staging.json", self.name())
    }

    fn lock_name(self) -> String {
        format!("{}-staging.lock", self.name())
    }

    fn ops(self) -> &'static [&'static str] {
        match self {
            Kind::Skills => &["attach", "detach", "add"],
            Kind::Stacks => &["set", "remove"],
        }
    }
}

const COMMON_KEYS: &[&str] = &[
    "seq",
    "op",
    "scope",
    "expected_declaration_digest",
    "by",
    "ts",
];

/// A strictly read staging file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Staging {
    /// False when the file does not exist.
    pub present: bool,
    pub entries: Vec<J>,
}

fn skills_entry(cx: &Cx, o: &crate::schema::Obj<'_>, op: &str) -> R<()> {
    name(cx, o.req(cx, "name")?, &o.at("name"))?;
    let node = o.req(cx, "node")?;
    match &node.value {
        Value::Null if op != "add" => {
            return Err(cx.err(node, &o.at("node"), "required for attach and detach"));
        }
        Value::Null => {}
        _ => {
            let s = text(cx, node, &o.at("node"))?;
            if !is_node_path(s) {
                return Err(cx.err(
                    node,
                    &o.at("node"),
                    format_args!("'{s}' is not a node path"),
                ));
            }
        }
    }
    let content = o.req(cx, "content_digest")?;
    match (&content.value, op) {
        (Value::Null, "add") => {
            return Err(cx.err(content, &o.at("content_digest"), "required for add"));
        }
        (Value::Null, _) => {}
        _ => {
            hex(cx, content, &o.at("content_digest"), 64)?;
        }
    }
    if let Some(c) = o.get("composition") {
        let key = text(cx, c, &o.at("composition"))?;
        if !crate::skills::is_composition_key(key) {
            return Err(cx.err(
                c,
                &o.at("composition"),
                format_args!("'{key}' must be <composition>@<version>"),
            ));
        }
    }
    match (o.get("path"), op) {
        (Some(p), "add") => {
            text(cx, p, &o.at("path"))?;
        }
        (None, "add") => {
            return Err(cx.err(o.node, &o.path, "missing required key 'path'"));
        }
        (Some(p), _) => return Err(cx.err(p, &o.at("path"), "only allowed for add")),
        (None, _) => {}
    }
    Ok(())
}

fn stacks_entry(cx: &Cx, o: &crate::schema::Obj<'_>, op: &str) -> R<()> {
    let id_node = o.req(cx, "id")?;
    let id = name(cx, id_node, &o.at("id"))?;
    let stack = o.req(cx, "stack")?;
    match (op, &stack.value) {
        ("remove", Value::Null) => Ok(()),
        ("remove", _) => Err(cx.err(stack, &o.at("stack"), "must be null for remove")),
        (_, _) => {
            let s = stacks::stack(cx, stack, &o.at("stack"))?;
            if s.id != id {
                let (n, p) = s.field("id");
                return Err(cx.err(n, &p, format_args!("must equal the entry id '{id}'")));
            }
            Ok(())
        }
    }
}

fn entry(cx: &Cx, kind: Kind, node: &Node, path: &str, want_seq: u64) -> R<()> {
    let extra: &[&str] = match kind {
        Kind::Skills => &["name", "node", "content_digest", "path", "composition"],
        Kind::Stacks => &["id", "stack"],
    };
    let keys: Vec<&str> = COMMON_KEYS.iter().chain(extra).copied().collect();
    let o = obj(cx, node, path, &keys)?;
    let seq_node = o.req(cx, "seq")?;
    if uint(cx, seq_node, &o.at("seq"))? != want_seq {
        return Err(cx.err(seq_node, &o.at("seq"), format_args!("expected {want_seq}")));
    }
    let op = one_of(cx, o.req(cx, "op")?, &o.at("op"), kind.ops())?;
    one_of(cx, o.req(cx, "scope")?, &o.at("scope"), &["team", "local"])?;
    hex(
        cx,
        o.req(cx, "expected_declaration_digest")?,
        &o.at("expected_declaration_digest"),
        64,
    )?;
    text(cx, o.req(cx, "by")?, &o.at("by"))?;
    text(cx, o.req(cx, "ts")?, &o.at("ts"))?;
    match kind {
        Kind::Skills => skills_entry(cx, &o, op),
        Kind::Stacks => stacks_entry(cx, &o, op),
    }
}

/// Check a staging document already loaded as `node`.
pub fn validate(cx: &Cx, kind: Kind, node: &Node) -> R<Vec<J>> {
    let o = obj(cx, node, "", &["schema", "entries"])?;
    schema_one(cx, &o)?;
    let items = seq(cx, o.req(cx, "entries")?, "entries")?;
    for (i, item) in items.iter().enumerate() {
        entry(cx, kind, item, &index("entries", i), i as u64 + 1)?;
    }
    Ok(items.iter().map(Node::to_json).collect())
}

/// Parse staging bytes (`label` names the file in errors).
pub fn parse(kind: Kind, bytes: &[u8], label: &str) -> R<Staging> {
    let mut cx = Cx::new();
    let src = cx.add(label);
    let node = yaml::load_json(bytes, label, src)?;
    Ok(Staging {
        present: true,
        entries: validate(&cx, kind, &node)?,
    })
}

/// The staging file of `kind` under the runtime root of `common`.
pub fn path(common: &Path, kind: Kind) -> PathBuf {
    common.join("agent-flow").join(kind.file_name())
}

fn io_err(label: &str, e: impl std::fmt::Display) -> DeclError {
    DeclError::file(label, format_args!("cannot read: {e}"))
}

/// Read the staging of `kind` (absent = no pending entry).
///
/// Opened exactly as [`append`] opens it: the runtime root `agent-flow`
/// through an `O_DIRECTORY|O_NOFOLLOW` fd (a symlink there, dangling or not,
/// is an error) and the file with `O_NOFOLLOW|O_NONBLOCK` + `fstat` (only a
/// regular file is staging). Only a genuinely absent directory or file is an
/// empty staging.
pub fn read(common: &Path, kind: Kind) -> R<Staging> {
    let runtime = common.join("agent-flow");
    let label = path(common, kind).display().to_string();
    let common_fd = rustix::fs::open(common, DIR_FLAGS, Mode::empty())
        .map_err(|e| io_err(&common.display().to_string(), e))?;
    let dir = match openat(&common_fd, "agent-flow", DIR_FLAGS, Mode::empty()) {
        Ok(dir) => dir,
        Err(rustix::io::Errno::NOENT) => return Ok(Staging::default()),
        Err(e) => return Err(dir_err(&runtime, e)),
    };
    match read_regular(&dir, &kind.file_name(), &label)? {
        Some(bytes) => parse(kind, &bytes, &label),
        None => Ok(Staging::default()),
    }
}

fn dir_err(runtime: &Path, e: rustix::io::Errno) -> DeclError {
    let why = match e {
        rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => {
            "not a directory (a symlink or another file); refusing to read staging".to_owned()
        }
        e => format!("cannot open: {e}"),
    };
    DeclError::file(&runtime.display().to_string(), why)
}

#[derive(Debug)]
pub enum AppendError {
    /// The declaration digest moved since the preview: nothing written.
    Conflict {
        current: String,
    },
    /// The staging file or the new entry does not pass the schema.
    Invalid(DeclError),
    Io(io::Error),
}

impl From<io::Error> for AppendError {
    fn from(e: io::Error) -> Self {
        AppendError::Io(e)
    }
}

impl From<rustix::io::Errno> for AppendError {
    fn from(e: rustix::io::Errno) -> Self {
        AppendError::Io(e.into())
    }
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn open_dir(common: &Path) -> io::Result<OwnedFd> {
    let common_fd = rustix::fs::open(common, DIR_FLAGS, Mode::empty())?;
    match mkdirat(&common_fd, "agent-flow", Mode::from_raw_mode(0o700)) {
        Ok(()) => {}
        Err(rustix::io::Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    Ok(openat(&common_fd, "agent-flow", DIR_FLAGS, Mode::empty())?)
}

/// The bytes of `name` in `dir` when it is a regular file; `None` when it
/// does not exist; an error for a symlink, FIFO, directory or other entry
/// (`O_NONBLOCK` so a FIFO cannot block the open).
fn read_regular(dir: &OwnedFd, name: &str, label: &str) -> R<Option<Vec<u8>>> {
    let fd = match openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => {
            return Err(DeclError::file(
                label,
                "is a symlink; refusing to read staging",
            ));
        }
        Err(e) => return Err(io_err(label, e)),
    };
    let stat = rustix::fs::fstat(&fd).map_err(|e| io_err(label, e))?;
    if rustix::fs::FileType::from_raw_mode(stat.st_mode) != rustix::fs::FileType::RegularFile {
        return Err(DeclError::file(
            label,
            "not a regular file; refusing to read staging",
        ));
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .read_to_end(&mut bytes)
        .map_err(|e| io_err(label, e))?;
    Ok(Some(bytes))
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn write_at(dir: &OwnedFd, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let fd = openat(
        dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let mut file = File::from(fd);
    let written = file
        .write_all(bytes)
        .and_then(|()| fsync(&file).map_err(io::Error::from));
    if let Err(e) = written {
        let _ = unlinkat(dir, tmp.as_str(), rustix::fs::AtFlags::empty());
        return Err(e);
    }
    renameat(dir, tmp.as_str(), dir, name)?;
    fsync(dir)?;
    Ok(())
}

/// Append one entry (without `seq` and `expected_declaration_digest`, which
/// this sets) when `current_digest(staging under the lock) == expected`.
/// Returns the new entry's `seq`.
pub fn append(
    common: &Path,
    kind: Kind,
    entry: Map<String, J>,
    expected: &str,
    current_digest: impl FnOnce(&Staging) -> R<String>,
) -> Result<u64, AppendError> {
    let seqs = append_all(common, kind, vec![entry], expected, current_digest)?;
    Ok(seqs[0])
}

/// Append several entries in one CAS (one previewed change, e.g.
/// `af stack confirm` replacing the staged set): all or nothing. Returns
/// their `seq`s; an empty `entries` writes nothing and returns none.
const DEFAULT_STAGING_LOCK_TIMEOUT: Duration = Duration::from_secs(60);

fn flock_bounded(lock: &OwnedFd, label: &str, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        match flock(lock, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(()),
            Err(rustix::io::Errno::WOULDBLOCK) => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("{label} held past {}s", timeout.as_secs()),
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

pub fn append_all(
    common: &Path,
    kind: Kind,
    entries: Vec<Map<String, J>>,
    expected: &str,
    current_digest: impl FnOnce(&Staging) -> R<String>,
) -> Result<Vec<u64>, AppendError> {
    append_all_timeout(
        common,
        kind,
        entries,
        expected,
        current_digest,
        DEFAULT_STAGING_LOCK_TIMEOUT,
    )
}

/// Path to the staging lock file `<common>/agent-flow/<kind>-staging.lock`.
pub fn lock_path(common: &Path, kind: Kind) -> PathBuf {
    common.join("agent-flow").join(kind.lock_name())
}

fn append_all_inner(
    common: &Path,
    pinned_dir: Option<&OwnedFd>,
    kind: Kind,
    entries: Vec<Map<String, J>>,
    expected: &str,
    current_digest: impl FnOnce(&Staging) -> R<String>,
    take_lock_timeout: Option<Duration>,
) -> Result<Vec<u64>, AppendError> {
    let owned_dir;
    let dir: &OwnedFd = match pinned_dir {
        Some(d) => d,
        None => {
            owned_dir = open_dir(common)?;
            &owned_dir
        }
    };
    let lock = match take_lock_timeout {
        Some(timeout) => {
            let lock = openat(
                dir,
                kind.lock_name().as_str(),
                OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            )?;
            flock_bounded(&lock, &kind.lock_name(), timeout)?;
            Some(lock)
        }
        None => None,
    };
    let label = path(common, kind).display().to_string();
    let file_name = kind.file_name();
    let staging = match read_regular(dir, &file_name, &label).map_err(AppendError::Invalid)? {
        Some(bytes) => parse(kind, &bytes, &label).map_err(AppendError::Invalid)?,
        None => Staging::default(),
    };
    let current = current_digest(&staging).map_err(AppendError::Invalid)?;
    if current != expected {
        return Err(AppendError::Conflict { current });
    }
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let mut all = staging.entries;
    let mut seqs = Vec::new();
    for mut entry in entries {
        let seq = all.len() as u64 + 1;
        entry.insert("seq".into(), J::from(seq));
        entry.insert("expected_declaration_digest".into(), J::from(expected));
        all.push(J::Object(entry));
        seqs.push(seq);
    }
    let doc = json!({"schema": 1, "entries": all});
    let mut bytes = af_core::ledger::canonical(&doc);
    bytes.push(b'\n');
    parse(kind, &bytes, &label).map_err(AppendError::Invalid)?;
    write_at(dir, &file_name, &bytes)?;
    drop(lock);
    Ok(seqs)
}

pub fn append_all_timeout(
    common: &Path,
    kind: Kind,
    entries: Vec<Map<String, J>>,
    expected: &str,
    current_digest: impl FnOnce(&Staging) -> R<String>,
    timeout: Duration,
) -> Result<Vec<u64>, AppendError> {
    append_all_inner(
        common,
        None,
        kind,
        entries,
        expected,
        current_digest,
        Some(timeout),
    )
}

/// Append when the caller already holds `<kind>-staging.lock` (e.g. via `TimedLock` + `.owner`),
/// operating strictly inside `dir` (the exact directory fd where the lock was acquired).
pub fn append_all_prelocked_in(
    dir: &OwnedFd,
    common: &Path,
    kind: Kind,
    entries: Vec<Map<String, J>>,
    expected: &str,
    current_digest: impl FnOnce(&Staging) -> R<String>,
) -> Result<Vec<u64>, AppendError> {
    append_all_inner(
        common,
        Some(dir),
        kind,
        entries,
        expected,
        current_digest,
        None,
    )
}

/// Append when the caller already holds `<kind>-staging.lock` (e.g. via `TimedLock` + `.owner`).
pub fn append_all_prelocked(
    common: &Path,
    kind: Kind,
    entries: Vec<Map<String, J>>,
    expected: &str,
    current_digest: impl FnOnce(&Staging) -> R<String>,
) -> Result<Vec<u64>, AppendError> {
    append_all_inner(common, None, kind, entries, expected, current_digest, None)
}

/// The staging lock of `kind`, held by a caller that publishes the staging
/// file itself inside a larger transaction (`af skill apply`, design §32.x
/// `feat/1b-skill-apply`): while it is held no append can land between the
/// caller's read and its write (an append waits on the lock and then sees
/// the new declaration digest — its CAS refuses or previews again).
pub struct Locked {
    dir: OwnedFd,
    _lock: Option<OwnedFd>,
    kind: Kind,
    label: String,
}

impl Locked {
    /// The staging bytes (`None` = absent) and their strict reading.
    pub fn read(&self) -> R<(Option<Vec<u8>>, Staging)> {
        match read_regular(&self.dir, &self.kind.file_name(), &self.label)? {
            Some(bytes) => {
                let staging = parse(self.kind, &bytes, &self.label)?;
                Ok((Some(bytes), staging))
            }
            None => Ok((None, Staging::default())),
        }
    }
}

/// Open `Locked` view using a duplicate of the caller's locked directory fd (`#69` M7).
pub fn lock_prelocked_in(dir_fd: &OwnedFd, common: &Path, kind: Kind) -> io::Result<Locked> {
    let dir = rustix::io::dup(dir_fd)?;
    Ok(Locked {
        dir,
        _lock: None,
        kind,
        label: path(common, kind).display().to_string(),
    })
}

/// Open `Locked` view when `<kind>-staging.lock` is already held by the caller.
pub fn lock_prelocked(common: &Path, kind: Kind) -> io::Result<Locked> {
    let dir = open_dir(common)?;
    Ok(Locked {
        dir,
        _lock: None,
        kind,
        label: path(common, kind).display().to_string(),
    })
}

/// Take the staging lock of `kind` with default 60s bound.
pub fn lock(common: &Path, kind: Kind) -> io::Result<Locked> {
    lock_timeout(common, kind, DEFAULT_STAGING_LOCK_TIMEOUT)
}

/// Take the staging lock of `kind` bounded by `timeout` (CONTRACTS.md §6.5).
pub fn lock_timeout(common: &Path, kind: Kind, timeout: Duration) -> io::Result<Locked> {
    let dir = open_dir(common)?;
    let lock = openat(
        &dir,
        kind.lock_name().as_str(),
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    flock_bounded(&lock, &kind.lock_name(), timeout)?;
    Ok(Locked {
        dir,
        _lock: Some(lock),
        kind,
        label: path(common, kind).display().to_string(),
    })
}

/// The staging file bytes holding `entries` in this order: `seq` is
/// renumbered from 1 (schema 1 keeps it contiguous), every other field is
/// kept, and the result passes the strict reader.
pub fn render(kind: Kind, entries: &[J]) -> R<Vec<u8>> {
    let mut all = Vec::with_capacity(entries.len());
    for (i, entry) in entries.iter().enumerate() {
        let mut e = entry.clone();
        if let Some(map) = e.as_object_mut() {
            map.insert("seq".into(), J::from(i as u64 + 1));
        }
        all.push(e);
    }
    let doc = json!({"schema": 1, "entries": all});
    let mut bytes = af_core::ledger::canonical(&doc);
    bytes.push(b'\n');
    parse(kind, &bytes, &format!("{} (rendered)", kind.file_name()))?;
    Ok(bytes)
}
