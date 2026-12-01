//! The managed user tier below the state root (design §32.x
//! `feat/178-managed-user-skills`): the record, the trust file, the lock,
//! the staging directory and the verbs' state machines (`put`, `remove`,
//! `trust_add`, `trust_remove`) with their crash-convergent normalization.
//!
//! The record and the trust file are written only through the verbs here,
//! under the exclusive `skills.lock`, each write a temporary file + rename +
//! fsync. Nothing in this module reads the environment.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, RenameFlags};
use serde_json::{Value, json};

use crate::fsutil::{Root, json_bytes, sha256_hex};
use crate::skill_release::{self, Envelope, Manifest};
use crate::skill_source::{self, Tree};

pub const SKILLS_DIR: &str = "skills";
pub const RECORD_FILE: &str = "skills-managed.json";
pub const TRUST_FILE: &str = "skills-trust.json";
pub const LOCK_FILE: &str = "skills.lock";
pub const TMP_DIR: &str = "skills.tmp";
pub const WRITE_WAIT: Duration = Duration::from_secs(10);
pub const READ_WAIT: Duration = Duration::from_secs(5);
pub const STATE_PATHS: [&str; 5] = [SKILLS_DIR, RECORD_FILE, TRUST_FILE, LOCK_FILE, TMP_DIR];

pub type Hook<'a> = &'a dyn Fn(&'static str) -> io::Result<()>;

pub fn no_hook(_step: &'static str) -> io::Result<()> {
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub release: String,
    pub digest: String,
    pub signer: String,
    pub envelope: String,
}

impl Release {
    fn to_json(&self) -> Value {
        json!({
            "release": self.release,
            "digest": self.digest,
            "signer": self.signer,
            "envelope": self.envelope,
        })
    }

    fn from_json(value: &Value) -> Result<Release, String> {
        let map = exact(value, &["release", "digest", "signer", "envelope"])?;
        let text = |key: &str| {
            map[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{key}: not a string"))
        };
        Ok(Release {
            release: text("release")?,
            digest: text("digest")?,
            signer: text("signer")?,
            envelope: text("envelope")?,
        })
    }

    pub fn manifest(&self) -> Result<Envelope, String> {
        skill_release::parse_envelope(self.envelope.as_bytes())
    }

    fn matches(&self, tree: &Tree) -> bool {
        self.manifest().is_ok_and(|e| {
            e.manifest.release() == self.release && manifest_matches(&e.manifest, tree).is_ok()
        }) && skill_source::tree_digest(tree) == self.digest
    }
}

fn exact<'a>(
    value: &'a Value,
    keys: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| "not an object".to_owned())?;
    if map.len() == keys.len() && keys.iter().all(|k| map.contains_key(*k)) {
        Ok(map)
    } else {
        Err(format!("the keys must be exactly {keys:?}"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub current: Option<Release>,
    pub pending: Option<Release>,
    pub removing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub skills: BTreeMap<String, Entry>,
    pub lost: BTreeSet<String>,
}

impl Record {
    pub fn to_bytes(&self) -> Vec<u8> {
        let skills: serde_json::Map<String, Value> = self
            .skills
            .iter()
            .map(|(name, entry)| {
                (
                    name.clone(),
                    json!({
                        "current": entry.current.as_ref().map(Release::to_json),
                        "pending": entry.pending.as_ref().map(Release::to_json),
                        "removing": entry.removing,
                    }),
                )
            })
            .collect();
        json_bytes(&json!({"schema": 1, "skills": skills, "lost": self.lost}))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Record, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let map = exact(&value, &["schema", "skills", "lost"])?;
        if map["schema"] != json!(1) {
            return Err("unsupported schema".to_owned());
        }
        let mut record = Record::default();
        for (name, entry) in map["skills"].as_object().ok_or("skills: not an object")? {
            let fields = exact(entry, &["current", "pending", "removing"])?;
            let release = |key: &str| match &fields[key] {
                Value::Null => Ok(None),
                other => Release::from_json(other).map(Some),
            };
            record.skills.insert(
                name.clone(),
                Entry {
                    current: release("current")?,
                    pending: release("pending")?,
                    removing: fields["removing"].as_bool().ok_or("removing: not a bool")?,
                },
            );
        }
        for name in map["lost"].as_array().ok_or("lost: not an array")? {
            record
                .lost
                .insert(name.as_str().ok_or("lost: not a string")?.to_owned());
        }
        Ok(record)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustKey {
    pub id: String,
    pub ed25519: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trust {
    pub keys: Vec<TrustKey>,
}

impl Trust {
    pub fn to_bytes(&self) -> Vec<u8> {
        let keys: Vec<Value> = self
            .keys
            .iter()
            .map(|k| json!({"id": k.id, "ed25519": k.ed25519}))
            .collect();
        json_bytes(&json!({"schema": 1, "keys": keys}))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Trust, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let map = exact(&value, &["schema", "keys"])?;
        if map["schema"] != json!(1) {
            return Err("unsupported schema".to_owned());
        }
        let mut trust = Trust::default();
        for key in map["keys"].as_array().ok_or("keys: not an array")? {
            let fields = exact(key, &["id", "ed25519"])?;
            let text = |name: &str| {
                fields[name]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{name}: not a string"))
            };
            let (id, ed25519) = (text("id")?, text("ed25519")?);
            let public = skill_release::public_key(&ed25519)?;
            if skill_release::key_id(&public) != id {
                return Err(format!("key {id}: the id is not the key's id"));
            }
            if trust.keys.iter().any(|k| k.id == id) {
                return Err(format!("key {id} is listed twice"));
            }
            trust.keys.push(TrustKey { id, ed25519 });
        }
        Ok(trust)
    }

    pub fn find(&self, id: &str) -> Option<[u8; 32]> {
        self.keys
            .iter()
            .find(|k| k.id == id)
            .and_then(|k| skill_release::public_key(&k.ed25519).ok())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded<T> {
    Absent,
    Ok(T),
    Unreadable(String),
}

fn read_state_file(root: &Path, file: &str) -> Loaded<Vec<u8>> {
    let opened = match Root::open(root) {
        Ok(opened) => opened,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::Absent,
        Err(e) => return Loaded::Unreadable(e.to_string()),
    };
    match opened.read(Path::new(file)) {
        Ok(Some(bytes)) => Loaded::Ok(bytes),
        Ok(None) => Loaded::Absent,
        Err(e) => Loaded::Unreadable(e.to_string()),
    }
}

pub fn load_record(root: &Path) -> Loaded<Record> {
    match read_state_file(root, RECORD_FILE) {
        Loaded::Absent => Loaded::Absent,
        Loaded::Unreadable(why) => Loaded::Unreadable(why),
        Loaded::Ok(bytes) => match Record::from_bytes(&bytes) {
            Ok(record) => Loaded::Ok(record),
            Err(why) => Loaded::Unreadable(why),
        },
    }
}

pub fn load_trust(root: &Path) -> Loaded<Trust> {
    match read_state_file(root, TRUST_FILE) {
        Loaded::Absent => Loaded::Absent,
        Loaded::Unreadable(why) => Loaded::Unreadable(why),
        Loaded::Ok(bytes) => match Trust::from_bytes(&bytes) {
            Ok(trust) => Loaded::Ok(trust),
            Err(why) => Loaded::Unreadable(why),
        },
    }
}

pub fn read_tree(root: &Path, name: &str) -> Result<Option<Tree>, String> {
    match skill_source::dir_entries(root, &format!("{SKILLS_DIR}/{name}"))? {
        None => Ok(None),
        Some(entries) => skill_source::safe_tree(entries).map(Some),
    }
}

pub fn manifest_matches(manifest: &Manifest, tree: &Tree) -> Result<(), String> {
    if manifest.files.len() != tree.len() {
        return Err(format!(
            "the directory has {} files, the signed manifest lists {}",
            tree.len(),
            manifest.files.len()
        ));
    }
    for file in &manifest.files {
        let Some(bytes) = tree.get(&file.path) else {
            return Err(format!(
                "{}: listed in the signed manifest but missing",
                file.path
            ));
        };
        if bytes.len() as u64 != file.size || sha256_hex(bytes) != file.sha256 {
            return Err(format!("{}: differs from the signed manifest", file.path));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Managed {
    pub release: String,
    pub digest: String,
    pub signer: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Class {
    Placement,
    Managed(Managed),
    Unlisted(Managed),
    TreeMismatch,
    RecordUnreadable,
}

#[derive(Debug)]
pub struct View {
    root: PathBuf,
    pub record: Loaded<Record>,
    pub trust: Loaded<Trust>,
}

impl View {
    pub fn load(root: &Path) -> View {
        View {
            root: root.to_path_buf(),
            record: load_record(root),
            trust: load_trust(root),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn matching<'a>(entry: &'a Entry, tree: &Tree) -> Vec<&'a Release> {
        [entry.pending.as_ref(), entry.current.as_ref()]
            .into_iter()
            .flatten()
            .filter(|r| r.matches(tree))
            .collect()
    }

    pub fn pristine(&self, name: &str, tree: &Tree) -> Option<Release> {
        let Loaded::Ok(record) = &self.record else {
            return None;
        };
        Self::matching(record.skills.get(name)?, tree)
            .first()
            .map(|r| (*r).clone())
    }

    fn signed_by_trusted(&self, release: &Release) -> bool {
        let Loaded::Ok(trust) = &self.trust else {
            return false;
        };
        let (Some(public), Ok(envelope)) = (trust.find(&release.signer), release.manifest()) else {
            return false;
        };
        envelope.signer == release.signer && envelope.verify_with(&public).is_ok()
    }

    pub fn classify(&self, name: &str) -> Class {
        let record = match &self.record {
            Loaded::Unreadable(_) => return Class::RecordUnreadable,
            Loaded::Absent => return Class::Placement,
            Loaded::Ok(record) => record,
        };
        if record.lost.contains(name) {
            return Class::RecordUnreadable;
        }
        let Some(entry) = record.skills.get(name) else {
            return Class::Placement;
        };
        if entry.current.is_none() && entry.pending.is_none() {
            return Class::Placement;
        }
        let tree = match read_tree(&self.root, name) {
            Ok(Some(tree)) => tree,
            Ok(None) => return Class::Placement,
            Err(_) => return Class::TreeMismatch,
        };
        let matching = Self::matching(entry, &tree);
        let Some(first) = matching.first() else {
            return Class::TreeMismatch;
        };
        let describe = |r: &Release| Managed {
            release: r.release.clone(),
            digest: r.digest.clone(),
            signer: r.signer.clone(),
        };
        match matching.iter().find(|r| self.signed_by_trusted(r)) {
            Some(trusted) => Class::Managed(describe(trusted)),
            None => Class::Unlisted(describe(first)),
        }
    }

    pub fn removing(&self) -> Vec<String> {
        match &self.record {
            Loaded::Ok(record) => record
                .skills
                .iter()
                .filter(|(_, e)| e.removing)
                .map(|(n, _)| n.clone())
                .collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    Refused(String),
    Busy,
    Io(String),
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Failure {
        Failure::Io(e.to_string())
    }
}

impl From<rustix::io::Errno> for Failure {
    fn from(e: rustix::io::Errno) -> Failure {
        Failure::Io(e.to_string())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Refused(why) | Failure::Io(why) => f.write_str(why),
            Failure::Busy => f.write_str("user skills are busy — another af call holds the lock"),
        }
    }
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn open_dir(path: &Path) -> io::Result<OwnedFd> {
    rustix::fs::open(path, DIR_FLAGS, Mode::empty()).map_err(Into::into)
}

#[derive(Debug)]
pub struct Lock {
    _fd: OwnedFd,
}

fn acquire(fd: &OwnedFd, shared: bool, wait: Duration) -> Result<(), Failure> {
    let attempt = if shared {
        FlockOperation::NonBlockingLockShared
    } else {
        FlockOperation::NonBlockingLockExclusive
    };
    let deadline = Instant::now() + wait;
    loop {
        match rustix::fs::flock(fd, attempt) {
            Ok(()) => return Ok(()),
            Err(rustix::io::Errno::WOULDBLOCK) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(rustix::io::Errno::WOULDBLOCK) => return Err(Failure::Busy),
            Err(e) => return Err(e.into()),
        }
    }
}

pub fn lock_exclusive(root: &Path, wait: Duration) -> Result<Lock, Failure> {
    ensure_root(root)?;
    let dir = open_dir(root)?;
    let fd = rustix::fs::openat(
        &dir,
        LOCK_FILE,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    acquire(&fd, false, wait)?;
    Ok(Lock { _fd: fd })
}

pub fn lock_shared_if_present(root: &Path, wait: Duration) -> Result<Option<Lock>, Failure> {
    let dir = match open_dir(root) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let fd = match rustix::fs::openat(
        &dir,
        LOCK_FILE,
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    acquire(&fd, true, wait)?;
    Ok(Some(Lock { _fd: fd }))
}

fn ensure_root(root: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
}

fn fresh_nonce() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seed = format!(
        "{}.{}.{nanos}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    sha256_hex(seed.as_bytes())[..12].to_owned()
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn write_record(root: &Root, record: &Record) -> io::Result<()> {
    root.write(Path::new(RECORD_FILE), &record.to_bytes(), 0o600)
}

fn write_trust(root: &Root, trust: &Trust) -> io::Result<()> {
    root.write(Path::new(TRUST_FILE), &trust.to_bytes(), 0o600)
}

fn set_aside(state: &Path, file: &str, keep_in_place: bool) -> io::Result<()> {
    let root = Root::open(state)?;
    let mut k = 1u32;
    while root.entry_exists(Path::new(&format!("{file}.corrupt-{k}")))? {
        k += 1;
    }
    let target = format!("{file}.corrupt-{k}");
    if keep_in_place && let Ok(Some(bytes)) = root.read(Path::new(file)) {
        return root.write(Path::new(&target), &bytes, 0o600);
    }
    root.rename(Path::new(file), Path::new(&target))
}

fn entry_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    match fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                names.push(entry?.file_name().to_string_lossy().into_owned());
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    names.sort();
    Ok(names)
}

fn sweep_staging(state: &Path) -> io::Result<()> {
    let tmp = state.join(TMP_DIR);
    let root = Root::open(state)?;
    for name in entry_names(&tmp)? {
        let path = tmp.join(&name);
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() {
            root.remove(&Path::new(TMP_DIR).join(&name))?;
            continue;
        }
        let Ok(fd) = open_dir(&path) else {
            continue;
        };
        if rustix::fs::flock(&fd, FlockOperation::NonBlockingLockExclusive).is_ok() {
            root.remove_tree(&Path::new(TMP_DIR).join(&name))?;
        }
    }
    Ok(())
}

fn normalized(state: &Path, record: Loaded<Record>) -> io::Result<(Record, bool)> {
    let mut changed = false;
    let mut record = match record {
        Loaded::Ok(record) => record,
        Loaded::Absent => Record::default(),
        Loaded::Unreadable(_) => {
            set_aside(state, RECORD_FILE, true)?;
            changed = true;
            Record {
                lost: entry_names(&state.join(SKILLS_DIR))?.into_iter().collect(),
                ..Record::default()
            }
        }
    };
    for name in record.skills.keys().cloned().collect::<Vec<_>>() {
        let dir_absent = !exists(&state.join(SKILLS_DIR).join(&name))?;
        let Some(entry) = record.skills.get_mut(&name) else {
            continue;
        };
        if let Some(pending) = entry.pending.clone() {
            let applied = read_tree(state, &name)
                .ok()
                .flatten()
                .is_some_and(|t| pending.matches(&t));
            if applied {
                entry.current = Some(pending);
            }
            entry.pending = None;
            changed = true;
        }
        let empty = entry.current.is_none() && !entry.removing;
        if empty || (dir_absent && !entry.removing) {
            record.skills.remove(&name);
            changed = true;
        }
    }
    let gone: Vec<String> = record
        .lost
        .iter()
        .filter(|name| !exists(&state.join(SKILLS_DIR).join(name)).unwrap_or(true))
        .cloned()
        .collect();
    for name in gone {
        record.lost.remove(&name);
        changed = true;
    }
    Ok((record, changed))
}

#[derive(Debug)]
pub struct Session {
    state: PathBuf,
    _lock: Lock,
    pub record: Record,
    pub trust: Loaded<Trust>,
}

impl Session {
    pub fn open(
        state: &Path,
        wait: Duration,
        hook: Hook<'_>,
        points: [&'static str; 2],
    ) -> Result<Session, Failure> {
        let lock = lock_exclusive(state, wait)?;
        hook(points[0])?;
        let (record, changed) = normalized(state, load_record(state))?;
        let root = Root::open(state)?;
        if changed {
            write_record(&root, &record)?;
        }
        sweep_staging(state)?;
        hook(points[1])?;
        Ok(Session {
            state: state.to_path_buf(),
            _lock: lock,
            record,
            trust: load_trust(state),
        })
    }

    fn root(&self) -> io::Result<Root> {
        Root::open(&self.state)
    }

    fn view(&self) -> View {
        View {
            root: self.state.clone(),
            record: Loaded::Ok(self.record.clone()),
            trust: self.trust.clone(),
        }
    }

    fn save(&self) -> io::Result<()> {
        write_record(&self.root()?, &self.record)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Previous {
    pub release: Option<String>,
    pub digest: String,
    pub origin: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutOutcome {
    pub status: &'static str,
    pub release: String,
    pub digest: String,
    pub signer: String,
    pub previous: Option<Previous>,
}

pub struct PutRequest<'a> {
    pub name: &'a str,
    pub release: Release,
    pub tree: &'a Tree,
}

pub fn hand_placed_message(name: &str) -> String {
    format!(
        "skills/{name} is hand-placed — never overwritten (edit or remove it yourself, or put a release of the same bytes)"
    )
}

fn adoptable_in(
    view: &View,
    state: &Path,
    name: &str,
    incoming_digest: &str,
) -> Result<Option<Previous>, Failure> {
    if !exists(&state.join(SKILLS_DIR).join(name))? {
        return Ok(None);
    }
    let Ok(Some(tree)) = read_tree(state, name) else {
        return Err(Failure::Refused(hand_placed_message(name)));
    };
    if let Some(r) = view.pristine(name, &tree) {
        return Ok(Some(Previous {
            release: Some(r.release),
            digest: r.digest,
            origin: "managed",
        }));
    }
    if skill_source::tree_digest(&tree) == incoming_digest {
        return Ok(Some(Previous {
            release: None,
            digest: incoming_digest.to_owned(),
            origin: "placement",
        }));
    }
    Err(Failure::Refused(hand_placed_message(name)))
}

/// The lock-free ⑩ check of `put`: the target is absent, a pristine managed
/// copy, or already the incoming bytes.
pub fn precheck_target(
    view: &View,
    state: &Path,
    name: &str,
    incoming_digest: &str,
) -> Result<(), Failure> {
    adoptable_in(view, state, name, incoming_digest).map(drop)
}

fn adoptable(
    session: &Session,
    name: &str,
    incoming: &Release,
) -> Result<Option<Previous>, Failure> {
    adoptable_in(&session.view(), &session.state, name, &incoming.digest)
}

struct Stage {
    relative: PathBuf,
    _fd: OwnedFd,
}

fn stage(
    state: &Path,
    name: &str,
    tree: &Tree,
    hook: Hook<'_>,
    created: &'static str,
) -> Result<Stage, Failure> {
    ensure_root(state)?;
    let root = Root::open(state)?;
    root.ensure_dir(Path::new(TMP_DIR), 0o700)?;
    for _ in 0..8 {
        let relative = Path::new(TMP_DIR).join(format!("{name}.{}", fresh_nonce()));
        let path = state.join(&relative);
        crate::fsutil::mutation_point()?;
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        hook(created)?;
        let fd = match open_dir(&path) {
            Ok(fd) => fd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        hook("put.stage_opened")?;
        rustix::fs::flock(&fd, FlockOperation::LockExclusive)?;
        let held = rustix::fs::fstat(&fd)?;
        let same = rustix::fs::statat(
            &open_dir(&state.join(TMP_DIR))?,
            path.file_name().unwrap_or_default(),
            AtFlags::SYMLINK_NOFOLLOW,
        )
        .is_ok_and(|now| now.st_ino == held.st_ino && now.st_dev == held.st_dev);
        if !same {
            continue;
        }
        let tree_root = Root::open(&path)?;
        for (file, bytes) in tree {
            tree_root.write(Path::new(file), bytes, 0o644)?;
        }
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(0o755))?;
        rustix::fs::fsync(&fd)?;
        rustix::fs::fsync(&open_dir(&state.join(TMP_DIR))?)?;
        return Ok(Stage { relative, _fd: fd });
    }
    Err(Failure::Io(
        "the staging directory was removed under the put eight times".to_owned(),
    ))
}

fn exchange(
    from_dir: &OwnedFd,
    from: &std::ffi::OsStr,
    to_dir: &OwnedFd,
    to: &str,
) -> rustix::io::Result<()> {
    #[cfg(test)]
    if tests::FORCE_FALLBACK.with(std::cell::Cell::get) {
        return Err(rustix::io::Errno::INVAL);
    }
    rustix::fs::renameat_with(from_dir, from, to_dir, to, RenameFlags::EXCHANGE)
}

fn swap(
    state: &Path,
    staged: &Stage,
    name: &str,
    hook: Hook<'_>,
) -> Result<Option<PathBuf>, Failure> {
    let skills = state.join(SKILLS_DIR);
    let tmp = state.join(TMP_DIR);
    Root::open(state)?.ensure_dir(Path::new(SKILLS_DIR), 0o755)?;
    let skills_fd = open_dir(&skills)?;
    let tmp_fd = open_dir(&tmp)?;
    let staged_name = staged.relative.file_name().unwrap_or_default().to_owned();
    if !exists(&skills.join(name))? {
        crate::fsutil::mutation_point()?;
        match rustix::fs::renameat_with(
            &tmp_fd,
            &staged_name,
            &skills_fd,
            name,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => {}
            Err(
                rustix::io::Errno::NOSYS
                | rustix::io::Errno::INVAL
                | rustix::io::Errno::OPNOTSUPP
                | rustix::io::Errno::NOTSUP,
            ) => rustix::fs::renameat(&tmp_fd, &staged_name, &skills_fd, name)?,
            Err(e) => return Err(e.into()),
        }
        rustix::fs::fsync(&skills_fd)?;
        rustix::fs::fsync(&tmp_fd)?;
        return Ok(None);
    }
    crate::fsutil::mutation_point()?;
    match exchange(&tmp_fd, &staged_name, &skills_fd, name) {
        Ok(()) => {
            rustix::fs::fsync(&skills_fd)?;
            rustix::fs::fsync(&tmp_fd)?;
            Ok(None)
        }
        Err(
            rustix::io::Errno::NOSYS
            | rustix::io::Errno::INVAL
            | rustix::io::Errno::OPNOTSUPP
            | rustix::io::Errno::NOTSUP,
        ) => {
            let old_name = format!("{name}.old.{}", fresh_nonce());
            rustix::fs::renameat(&skills_fd, name, &tmp_fd, old_name.as_str())?;
            hook("put.old_moved")?;
            crate::fsutil::mutation_point()?;
            rustix::fs::renameat(&tmp_fd, &staged_name, &skills_fd, name)?;
            rustix::fs::fsync(&skills_fd)?;
            rustix::fs::fsync(&tmp_fd)?;
            Ok(Some(tmp.join(old_name)))
        }
        Err(e) => Err(e.into()),
    }
}

/// `put` after the lock-free checks: stage, then under the exclusive lock
/// normalize, re-check, record `pending`, swap, promote, clean (4 (i)–(vii)).
pub fn put(
    state: &Path,
    request: &PutRequest<'_>,
    wait: Duration,
    hook: Hook<'_>,
) -> Result<PutOutcome, Failure> {
    let staged = stage(state, request.name, request.tree, hook, "put.stage_created")?;
    hook("put.staged")?;
    let outcome = put_locked(state, request, &staged, wait, hook);
    if matches!(
        outcome,
        Err(Failure::Refused(_) | Failure::Busy) | Ok(PutOutcome { status: "same", .. })
    ) {
        Root::open(state)?.remove_tree(&staged.relative)?;
    }
    outcome
}

fn put_locked(
    state: &Path,
    request: &PutRequest<'_>,
    staged: &Stage,
    wait: Duration,
    hook: Hook<'_>,
) -> Result<PutOutcome, Failure> {
    let mut session = Session::open(state, wait, hook, ["put.locked", "put.normalized"])?;
    let previous = adoptable(&session, request.name, &request.release)?;
    let incoming = request.release.clone();
    let unchanged = session
        .record
        .skills
        .get(request.name)
        .is_some_and(|entry| {
            !entry.removing
                && entry.current.as_ref().is_some_and(|c| {
                    previous.as_ref().is_some_and(|p| p.origin == "managed")
                        && (c.release.as_str(), c.digest.as_str(), c.signer.as_str())
                            == (
                                incoming.release.as_str(),
                                incoming.digest.as_str(),
                                incoming.signer.as_str(),
                            )
                })
        });
    if unchanged {
        return Ok(PutOutcome {
            status: "same",
            release: incoming.release,
            digest: incoming.digest,
            signer: incoming.signer,
            previous,
        });
    }
    let entry = session
        .record
        .skills
        .entry(request.name.to_owned())
        .or_default();
    entry.pending = Some(incoming.clone());
    entry.removing = false;
    session.record.lost.remove(request.name);
    session.save()?;
    hook("put.pending_written")?;
    let old = swap(state, staged, request.name, hook)?;
    hook("put.swapped")?;
    if let Some(entry) = session.record.skills.get_mut(request.name) {
        entry.current = entry.pending.take();
    }
    session.save()?;
    hook("put.current_written")?;
    session.root()?.remove_tree(&staged.relative)?;
    if let Some(old) = old {
        session
            .root()?
            .remove_tree(old.strip_prefix(state).unwrap_or(&old))?;
    }
    Ok(PutOutcome {
        status: "put",
        release: incoming.release,
        digest: incoming.digest,
        signer: incoming.signer,
        previous,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveStatus {
    Removed { previous: Option<Previous> },
    Absent,
}

/// `remove` (5): `human` allows deleting a `lost` (provenance-unknown) name.
pub fn remove(
    state: &Path,
    name: &str,
    human: bool,
    wait: Duration,
    hook: Hook<'_>,
) -> Result<RemoveStatus, Failure> {
    let mut session = Session::open(state, wait, hook, ["remove.locked", "remove.normalized"])?;
    let dir = state.join(SKILLS_DIR).join(name);
    if !exists(&dir)? {
        return if session.record.skills.remove(name).is_some() {
            session.save()?;
            Ok(RemoveStatus::Removed { previous: None })
        } else {
            Ok(RemoveStatus::Absent)
        };
    }
    let lost = session.record.lost.contains(name);
    let tree = read_tree(state, name).ok().flatten();
    let pristine = tree.as_ref().and_then(|t| session.view().pristine(name, t));
    let previous = match (&pristine, lost) {
        (Some(r), _) => Previous {
            release: Some(r.release.clone()),
            digest: r.digest.clone(),
            origin: "managed",
        },
        (None, true) if human && fs::symlink_metadata(&dir)?.is_dir() => Previous {
            release: None,
            digest: tree
                .as_ref()
                .map_or_else(String::new, skill_source::tree_digest),
            origin: "placement",
        },
        (None, true) => {
            return Err(Failure::Refused(format!(
                "skills/{name} has an unknown origin (the record was unreadable) — only a person can remove it"
            )));
        }
        (None, false) => return Err(Failure::Refused(hand_placed_message(name))),
    };
    if pristine.is_some() {
        if let Some(entry) = session.record.skills.get_mut(name) {
            entry.removing = true;
        }
        session.save()?;
        hook("remove.marked")?;
    }
    let tmp_name = format!("{name}.rm.{}", fresh_nonce());
    let relative = Path::new(TMP_DIR).join(&tmp_name);
    session.root()?.ensure_dir(Path::new(TMP_DIR), 0o700)?;
    session
        .root()?
        .rename(&Path::new(SKILLS_DIR).join(name), &relative)?;
    hook("remove.moved")?;
    session.record.skills.remove(name);
    session.record.lost.remove(name);
    session.save()?;
    hook("remove.entry_dropped")?;
    session.root()?.remove_tree(&relative)?;
    Ok(RemoveStatus::Removed {
        previous: Some(previous),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affected {
    pub name: String,
    pub release: String,
}

fn open_trust(state: &Path, wait: Duration, hook: Hook<'_>) -> Result<(Session, Trust), Failure> {
    let mut session = Session::open(state, wait, hook, ["trust.locked", "trust.normalized"])?;
    let trust = match std::mem::replace(&mut session.trust, Loaded::Absent) {
        Loaded::Ok(trust) => trust,
        Loaded::Absent => Trust::default(),
        Loaded::Unreadable(_) => {
            set_aside(state, TRUST_FILE, false)?;
            Trust::default()
        }
    };
    Ok((session, trust))
}

/// `trust-key add`: `Ok(true)` = added, `Ok(false)` = already trusted.
pub fn trust_add(
    state: &Path,
    public: [u8; 32],
    wait: Duration,
) -> Result<(String, bool), Failure> {
    let (session, mut trust) = open_trust(state, wait, &no_hook)?;
    let id = skill_release::key_id(&public);
    if trust.find(&id).is_some() {
        return Ok((id, false));
    }
    trust.keys.push(TrustKey {
        id: id.clone(),
        ed25519: skill_release::hex_encode(&public),
    });
    write_trust(&session.root()?, &trust)?;
    Ok((id, true))
}

/// `trust-key remove <id>`: the managed entries it leaves excluded.
pub fn trust_remove(
    state: &Path,
    id: &str,
    wait: Duration,
) -> Result<Option<Vec<Affected>>, Failure> {
    let (session, mut trust) = open_trust(state, wait, &no_hook)?;
    let Some(at) = trust.keys.iter().position(|k| k.id == id) else {
        return Ok(None);
    };
    trust.keys.remove(at);
    write_trust(&session.root()?, &trust)?;
    let affected = session
        .record
        .skills
        .iter()
        .filter_map(|(name, entry)| {
            let r = entry.current.as_ref().or(entry.pending.as_ref())?;
            (r.signer == id).then(|| Affected {
                name: name.clone(),
                release: r.release.clone(),
            })
        })
        .collect();
    Ok(Some(affected))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::faults;
    use crate::skill_release::fixtures::{compact, manifest_of, public_of, signed_by};
    use std::cell::Cell;

    thread_local! {
        pub static FORCE_FALLBACK: Cell<bool> = const { Cell::new(false) };
    }

    const NAME: &str = "qa-summary";

    fn state(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("af-user-skills-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files(version: &str) -> Tree {
        Tree::from([
            (
                "SKILL.md".to_owned(),
                format!("# {NAME} {version}\n").into_bytes(),
            ),
            (
                "references/a.md".to_owned(),
                format!("a {version}\n").into_bytes(),
            ),
        ])
    }

    fn release_for(name: &str, version: &str, seed: u8, tree: &Tree) -> Release {
        let envelope = signed_by(seed, &manifest_of(name, version, tree));
        Release {
            release: format!("{name}@{version}"),
            digest: skill_source::tree_digest(tree),
            signer: envelope.signer.clone(),
            envelope: compact(&envelope),
        }
    }

    fn request<'a>(name: &'a str, release: &'a Release, tree: &'a Tree) -> PutRequest<'a> {
        PutRequest {
            name,
            release: release.clone(),
            tree,
        }
    }

    fn trusted(state: &Path, seed: u8) {
        trust_add(state, public_of(seed), WRITE_WAIT).unwrap();
    }

    fn crash_at(point: &'static str) -> impl Fn(&'static str) -> io::Result<()> {
        move |step| {
            if step == point {
                Err(io::Error::other(format!("crash at {step}")))
            } else {
                Ok(())
            }
        }
    }

    fn put_version(
        state: &Path,
        name: &str,
        version: &str,
        hook: Hook<'_>,
    ) -> Result<PutOutcome, Failure> {
        let tree = files(version);
        let release = release_for(name, version, 1, &tree);
        put(state, &request(name, &release, &tree), WRITE_WAIT, hook)
    }

    fn tree_digest_of(state: &Path, name: &str) -> Option<String> {
        read_tree(state, name)
            .unwrap()
            .map(|t| skill_source::tree_digest(&t))
    }

    fn recorded(state: &Path, name: &str) -> Option<Entry> {
        match load_record(state) {
            Loaded::Ok(record) => record.skills.get(name).cloned(),
            _ => None,
        }
    }

    fn assert_convergent(state: &Path, name: &str) {
        let Some(digest) = tree_digest_of(state, name) else {
            return;
        };
        let entry = recorded(state, name).expect("a directory without a record entry");
        let known: Vec<String> = [entry.current, entry.pending]
            .into_iter()
            .flatten()
            .map(|r| r.digest)
            .collect();
        assert!(
            known.contains(&digest),
            "the tree {digest} is neither current nor pending: {known:?}"
        );
        assert!(matches!(
            View::load(state).classify(name),
            Class::Managed(_) | Class::Unlisted(_)
        ));
    }

    fn assert_settled(state: &Path, name: &str, version: &str) {
        assert_eq!(
            tree_digest_of(state, name),
            Some(skill_source::tree_digest(&files(version)))
        );
        let entry = recorded(state, name).unwrap();
        assert_eq!(entry.pending, None);
        assert_eq!(entry.current.unwrap().release, format!("{name}@{version}"));
        assert!(!entry.removing);
        assert!(
            entry_names(&state.join(TMP_DIR)).unwrap().is_empty(),
            "leftovers in skills.tmp"
        );
    }

    const PUT_POINTS: [&str; 7] = [
        "put.stage_created",
        "put.staged",
        "put.locked",
        "put.normalized",
        "put.pending_written",
        "put.swapped",
        "put.current_written",
    ];

    #[test]
    fn put_killed_at_each_step_converges_on_rerun_for_new_and_replaced_names() {
        let _serial = faults::serial();
        for fallback in [false, true] {
            FORCE_FALLBACK.with(|f| f.set(fallback));
            for replaced in [false, true] {
                let points: Vec<&str> = PUT_POINTS
                    .iter()
                    .copied()
                    .chain(fallback.then_some("put.old_moved"))
                    .collect();
                for point in points {
                    let dir = state(&format!("kill-{fallback}-{replaced}-{point}"));
                    trusted(&dir, 1);
                    if replaced {
                        put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
                    }
                    let crashed = put_version(&dir, NAME, "2.0.0", &crash_at(point));
                    if point == "put.old_moved" && !replaced {
                        assert!(crashed.is_ok());
                        continue;
                    }
                    assert!(crashed.is_err(), "{point} must have stopped the put");
                    assert!(
                        matches!(
                            View::load(&dir).classify(NAME),
                            Class::Managed(_) | Class::Placement
                        ),
                        "{point}"
                    );
                    if tree_digest_of(&dir, NAME).is_some() && recorded(&dir, NAME).is_some() {
                        assert_convergent(&dir, NAME);
                    }
                    let again = put_version(&dir, NAME, "2.0.0", &no_hook).unwrap();
                    assert!(matches!(again.status, "put" | "same"), "{point}: {again:?}");
                    assert_settled(&dir, NAME, "2.0.0");
                    fs::remove_dir_all(&dir).unwrap();
                }
            }
        }
        FORCE_FALLBACK.with(|f| f.set(false));
    }

    #[test]
    fn a_crash_after_the_swap_reads_as_managed_and_the_next_verb_rolls_it_forward() {
        let _serial = faults::serial();
        let dir = state("rollforward");
        trusted(&dir, 1);
        put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
        assert!(put_version(&dir, NAME, "2.0.0", &crash_at("put.swapped")).is_err());
        assert!(
            matches!(View::load(&dir).classify(NAME), Class::Managed(m) if m.release == "qa-summary@2.0.0")
        );
        assert_convergent(&dir, NAME);
        let other = put_version(&dir, "other", "1.0.0", &no_hook).unwrap();
        assert_eq!(other.status, "put");
        let entry = recorded(&dir, NAME).unwrap();
        assert_eq!(entry.current.unwrap().release, "qa-summary@2.0.0");
        assert_eq!(entry.pending, None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn consecutive_crashes_keep_the_tree_equal_to_current_or_pending() {
        let _serial = faults::serial();
        let dir = state("sequence");
        trusted(&dir, 1);
        put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
        assert!(put_version(&dir, NAME, "2.0.0", &crash_at("put.swapped")).is_err());
        assert_convergent(&dir, NAME);
        assert!(put_version(&dir, NAME, "3.0.0", &crash_at("put.pending_written")).is_err());
        assert_convergent(&dir, NAME);
        assert!(
            matches!(View::load(&dir).classify(NAME), Class::Managed(m) if m.release == "qa-summary@2.0.0")
        );
        put_version(&dir, NAME, "3.0.0", &no_hook).unwrap();
        assert_settled(&dir, NAME, "3.0.0");

        assert!(put_version(&dir, NAME, "4.0.0", &crash_at("put.swapped")).is_err());
        let affected = trust_remove(&dir, &key_id_of(1), WRITE_WAIT)
            .unwrap()
            .unwrap();
        assert_eq!(
            affected,
            vec![Affected {
                name: NAME.into(),
                release: "qa-summary@4.0.0".into()
            }]
        );
        assert!(matches!(
            View::load(&dir).classify(NAME),
            Class::Unlisted(_)
        ));
        assert_eq!(
            recorded(&dir, NAME).unwrap().current.unwrap().release,
            "qa-summary@4.0.0"
        );
        assert!(matches!(
            remove(&dir, NAME, false, WRITE_WAIT, &no_hook).unwrap(),
            RemoveStatus::Removed { .. }
        ));
        assert_eq!(tree_digest_of(&dir, NAME), None);
        assert_eq!(recorded(&dir, NAME), None);

        trusted(&dir, 1);
        put_version(&dir, NAME, "2.0.0", &no_hook).unwrap();
        assert!(put_version(&dir, NAME, "5.0.0", &crash_at("put.pending_written")).is_err());
        assert_convergent(&dir, NAME);
        assert!(matches!(
            remove(&dir, NAME, false, WRITE_WAIT, &no_hook).unwrap(),
            RemoveStatus::Removed { .. }
        ));
        assert_eq!(tree_digest_of(&dir, NAME), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn key_id_of(seed: u8) -> String {
        skill_release::key_id(&public_of(seed))
    }

    #[test]
    fn remove_killed_at_each_step_converges_and_a_marked_entry_is_visible() {
        let _serial = faults::serial();
        for point in [
            "remove.locked",
            "remove.normalized",
            "remove.marked",
            "remove.moved",
            "remove.entry_dropped",
        ] {
            let dir = state(&format!("rm-{point}"));
            trusted(&dir, 1);
            put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
            assert!(remove(&dir, NAME, false, WRITE_WAIT, &crash_at(point)).is_err());
            let view = View::load(&dir);
            if matches!(point, "remove.marked" | "remove.moved") {
                assert_eq!(view.removing(), vec![NAME.to_owned()], "{point}");
            }
            if point == "remove.marked" {
                assert!(matches!(view.classify(NAME), Class::Managed(_)));
            }
            let done = remove(&dir, NAME, false, WRITE_WAIT, &no_hook).unwrap();
            assert!(
                matches!(done, RemoveStatus::Removed { .. } | RemoveStatus::Absent),
                "{point}"
            );
            assert_eq!(recorded(&dir, NAME), None, "{point}");
            assert_eq!(tree_digest_of(&dir, NAME), None, "{point}");
            assert!(
                entry_names(&dir.join(TMP_DIR)).unwrap().is_empty(),
                "{point}"
            );
            assert_eq!(
                remove(&dir, NAME, false, WRITE_WAIT, &no_hook).unwrap(),
                RemoveStatus::Absent
            );
            fs::remove_dir_all(&dir).unwrap();
        }
        for first in ["remove.marked", "remove.moved"] {
            let dir = state(&format!("rm-seq-{first}"));
            trusted(&dir, 1);
            put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
            assert!(remove(&dir, NAME, false, WRITE_WAIT, &crash_at(first)).is_err());
            put_version(&dir, NAME, "3.0.0", &no_hook).unwrap();
            assert_settled(&dir, NAME, "3.0.0");
            assert!(matches!(
                remove(&dir, NAME, false, WRITE_WAIT, &no_hook).unwrap(),
                RemoveStatus::Removed { .. }
            ));
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_cleanup_that_deletes_the_new_staging_directory_makes_put_retry_with_a_new_nonce() {
        let _serial = faults::serial();
        let dir = state("nonce");
        trusted(&dir, 1);
        let before_open = Cell::new(0usize);
        let after_open = Cell::new(0usize);
        let sweep = || {
            for name in entry_names(&dir.join(TMP_DIR)).unwrap() {
                fs::remove_dir_all(dir.join(TMP_DIR).join(name)).unwrap();
            }
        };
        let hook = |step: &'static str| {
            let (counter, limit) = match step {
                "put.stage_created" => (&before_open, 1),
                "put.stage_opened" => (&after_open, 2),
                _ => return Ok(()),
            };
            if counter.get() < limit {
                counter.set(counter.get() + 1);
                sweep();
            }
            Ok(())
        };
        put_version(&dir, NAME, "1.0.0", &hook).unwrap();
        assert_eq!((before_open.get(), after_open.get()), (1, 2));
        assert_settled(&dir, NAME, "1.0.0");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_put_over_a_hand_placed_directory_is_refused_unless_the_bytes_are_the_same() {
        let _serial = faults::serial();
        let dir = state("hand");
        trusted(&dir, 1);
        let skill = dir.join(SKILLS_DIR).join(NAME);
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "# mine\n").unwrap();
        let before = fs::read(skill.join("SKILL.md")).unwrap();
        let outcome = put_version(&dir, NAME, "1.0.0", &no_hook);
        assert!(matches!(outcome, Err(Failure::Refused(why)) if why.contains("hand-placed")));
        assert_eq!(fs::read(skill.join("SKILL.md")).unwrap(), before);
        assert!(entry_names(&dir.join(TMP_DIR)).unwrap().is_empty());
        assert_eq!(recorded(&dir, NAME), None);
        assert!(matches!(
            remove(&dir, NAME, true, WRITE_WAIT, &no_hook),
            Err(Failure::Refused(_))
        ));
        fs::remove_dir_all(&skill).unwrap();

        let tree = files("1.0.0");
        let incoming = Root::open(&dir).unwrap();
        for (path, bytes) in &tree {
            incoming
                .write(&Path::new(SKILLS_DIR).join(NAME).join(path), bytes, 0o644)
                .unwrap();
        }
        let adopted = put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
        assert_eq!(adopted.status, "put");
        assert_eq!(adopted.previous.unwrap().origin, "placement");
        assert_settled(&dir, NAME, "1.0.0");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_same_release_is_same_and_another_signer_of_the_same_bytes_is_put() {
        let _serial = faults::serial();
        let dir = state("same");
        trusted(&dir, 1);
        trusted(&dir, 2);
        let tree = files("1.0.0");
        let first = release_for(NAME, "1.0.0", 1, &tree);
        let other = release_for(NAME, "1.0.0", 2, &tree);
        assert_eq!(
            put(&dir, &request(NAME, &first, &tree), WRITE_WAIT, &no_hook)
                .unwrap()
                .status,
            "put"
        );
        assert_eq!(
            put(&dir, &request(NAME, &first, &tree), WRITE_WAIT, &no_hook)
                .unwrap()
                .status,
            "same"
        );
        let resigned = put(&dir, &request(NAME, &other, &tree), WRITE_WAIT, &no_hook).unwrap();
        assert_eq!(resigned.status, "put");
        let entry = recorded(&dir, NAME).unwrap();
        assert_eq!(entry.current.unwrap().signer, other.signer);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unreadable_record_is_set_aside_and_every_existing_name_becomes_lost() {
        let _serial = faults::serial();
        let dir = state("corrupt");
        trusted(&dir, 1);
        put_version(&dir, "first", "1.0.0", &no_hook).unwrap();
        fs::write(dir.join(RECORD_FILE), b"{not json").unwrap();
        assert_eq!(View::load(&dir).classify("first"), Class::RecordUnreadable);
        put_version(&dir, "second", "1.0.0", &no_hook).unwrap();
        assert!(dir.join(format!("{RECORD_FILE}.corrupt-1")).exists());
        let record = match load_record(&dir) {
            Loaded::Ok(record) => record,
            other => panic!("{other:?}"),
        };
        assert_eq!(record.lost, BTreeSet::from(["first".to_owned()]));
        assert_eq!(View::load(&dir).classify("first"), Class::RecordUnreadable);
        assert!(matches!(
            View::load(&dir).classify("second"),
            Class::Managed(_)
        ));
        assert!(matches!(
            remove(&dir, "first", false, WRITE_WAIT, &no_hook),
            Err(Failure::Refused(_))
        ));
        assert!(matches!(
            remove(&dir, "first", true, WRITE_WAIT, &no_hook).unwrap(),
            RemoveStatus::Removed { .. }
        ));
        let record = match load_record(&dir) {
            Loaded::Ok(record) => record,
            other => panic!("{other:?}"),
        };
        assert!(record.lost.is_empty());

        let first_tree = files("1.0.0");
        let first_release = release_for("third", "1.0.0", 1, &first_tree);
        fs::write(dir.join(RECORD_FILE), b"").unwrap();
        let hand = dir.join(SKILLS_DIR).join("third");
        fs::create_dir_all(&hand).unwrap();
        for (path, bytes) in &first_tree {
            let target = hand.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, bytes).unwrap();
        }
        put(
            &dir,
            &request("third", &first_release, &first_tree),
            WRITE_WAIT,
            &no_hook,
        )
        .unwrap();
        assert!(matches!(
            View::load(&dir).classify("third"),
            Class::Managed(_)
        ));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_durable_mutation_of_put_and_remove_can_fail_and_the_rerun_converges() {
        let _serial = faults::serial();
        for corrupted in [false, true] {
            for target in [None, Some("1.0.0"), Some("2.0.0")] {
                let mut crashed = 0;
                for n in 1..80 {
                    let label = target.unwrap_or("remove");
                    let dir = state(&format!("sweep-{corrupted}-{label}-{n}"));
                    trusted(&dir, 1);
                    put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
                    if corrupted {
                        fs::write(dir.join(RECORD_FILE), b"{broken").unwrap();
                    }
                    faults::arm(Some(n));
                    let attempt = match target {
                        None => remove(&dir, NAME, true, WRITE_WAIT, &no_hook).map(drop),
                        Some(version) => put_version(&dir, NAME, version, &no_hook).map(drop),
                    };
                    faults::arm(None);
                    if attempt.is_ok() {
                        fs::remove_dir_all(&dir).unwrap();
                        break;
                    }
                    crashed += 1;
                    assert!(dir.join(RECORD_FILE).exists(), "n={n}: the record vanished");
                    if !corrupted && dir.join(SKILLS_DIR).join(NAME).exists() {
                        assert_convergent(&dir, NAME);
                    }
                    match target {
                        None => {
                            let done = remove(&dir, NAME, true, WRITE_WAIT, &no_hook).unwrap();
                            assert!(matches!(
                                done,
                                RemoveStatus::Removed { .. } | RemoveStatus::Absent
                            ));
                            assert_eq!(tree_digest_of(&dir, NAME), None);
                        }
                        Some(version) => {
                            if corrupted && version != "1.0.0" {
                                assert!(matches!(
                                    put_version(&dir, NAME, version, &no_hook),
                                    Err(Failure::Refused(_))
                                ));
                            } else {
                                put_version(&dir, NAME, version, &no_hook).unwrap();
                                assert_settled(&dir, NAME, version);
                            }
                        }
                    }
                    fs::remove_dir_all(&dir).unwrap();
                }
                assert!(
                    crashed >= 3,
                    "{corrupted} {target:?}: {crashed} crash points"
                );
            }
        }
    }

    #[test]
    fn a_lost_name_whose_directory_is_gone_is_dropped() {
        let _serial = faults::serial();
        let dir = state("lost-gone");
        trusted(&dir, 1);
        fs::create_dir_all(dir.join(SKILLS_DIR).join("ghost")).unwrap();
        fs::write(dir.join(RECORD_FILE), b"nope").unwrap();
        put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
        fs::remove_dir_all(dir.join(SKILLS_DIR).join("ghost")).unwrap();
        put_version(&dir, "other", "1.0.0", &no_hook).unwrap();
        match load_record(&dir) {
            Loaded::Ok(record) => assert!(record.lost.is_empty()),
            other => panic!("{other:?}"),
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_locks_wait_and_then_refuse() {
        let _serial = faults::serial();
        let dir = state("lock");
        let held = lock_exclusive(&dir, WRITE_WAIT).unwrap();
        let waited = Instant::now();
        assert!(matches!(
            lock_shared_if_present(&dir, Duration::from_millis(150)),
            Err(Failure::Busy)
        ));
        assert!(matches!(
            lock_exclusive(&dir, Duration::from_millis(150)),
            Err(Failure::Busy)
        ));
        assert!(waited.elapsed() >= Duration::from_millis(300));
        drop(held);
        assert!(lock_shared_if_present(&dir, READ_WAIT).unwrap().is_some());
        let shared_a = lock_shared_if_present(&dir, READ_WAIT).unwrap();
        let shared_b = lock_shared_if_present(&dir, READ_WAIT).unwrap();
        assert!(shared_a.is_some() && shared_b.is_some());
        assert!(matches!(
            lock_exclusive(&dir, Duration::from_millis(100)),
            Err(Failure::Busy)
        ));
        let missing = state("lock-missing");
        fs::remove_dir_all(&missing).unwrap();
        assert!(
            lock_shared_if_present(&missing, READ_WAIT)
                .unwrap()
                .is_none()
        );
        assert!(!missing.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_hand_edited_managed_copy_is_a_tree_mismatch_and_an_untrusted_signer_is_unlisted() {
        let _serial = faults::serial();
        let dir = state("classify");
        trusted(&dir, 1);
        put_version(&dir, NAME, "1.0.0", &no_hook).unwrap();
        let view = View::load(&dir);
        assert!(matches!(view.classify(NAME), Class::Managed(_)));
        assert_eq!(view.classify("nothing"), Class::Placement);
        trust_remove(&dir, &key_id_of(1), WRITE_WAIT).unwrap();
        assert!(matches!(
            View::load(&dir).classify(NAME),
            Class::Unlisted(_)
        ));
        let tree = read_tree(&dir, NAME).unwrap().unwrap();
        assert!(View::load(&dir).pristine(NAME, &tree).is_some());
        fs::write(dir.join(SKILLS_DIR).join(NAME).join("SKILL.md"), "edited\n").unwrap();
        assert_eq!(View::load(&dir).classify(NAME), Class::TreeMismatch);
        assert!(matches!(
            remove(&dir, NAME, true, WRITE_WAIT, &no_hook),
            Err(Failure::Refused(_))
        ));
        assert!(dir.join(SKILLS_DIR).join(NAME).join("SKILL.md").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trust_keys_are_added_once_and_an_unreadable_trust_file_is_set_aside() {
        let _serial = faults::serial();
        let dir = state("trust");
        assert_eq!(
            trust_add(&dir, public_of(1), WRITE_WAIT).unwrap(),
            (key_id_of(1), true)
        );
        assert_eq!(
            trust_add(&dir, public_of(1), WRITE_WAIT).unwrap(),
            (key_id_of(1), false)
        );
        assert_eq!(
            trust_remove(&dir, "0000000000000000", WRITE_WAIT).unwrap(),
            None
        );
        fs::write(dir.join(TRUST_FILE), b"x").unwrap();
        assert!(matches!(View::load(&dir).trust, Loaded::Unreadable(_)));
        trust_add(&dir, public_of(2), WRITE_WAIT).unwrap();
        assert!(dir.join(format!("{TRUST_FILE}.corrupt-1")).exists());
        match load_trust(&dir) {
            Loaded::Ok(trust) => assert_eq!(trust.keys.len(), 1),
            other => panic!("{other:?}"),
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
