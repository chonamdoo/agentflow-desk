//! The repository id `<common>/agent-flow/repo-id` (design §3 v2.10.10·v2.10.11
//! incl. the third-review amendment, #140): a UUIDv7 created once (`O_EXCL`
//! temporary + hard link: the first writer wins, a crash leaves either nothing
//! or the whole id), never derived from a path or an inode. Every run records
//! it as `run.created.repo_id`. A missing or malformed file is restored from
//! the ids the **active** runs record when they agree; with no active run
//! recording one, `start`/`install` create a fresh id (ended runs do not
//! count); disagreeing active runs are an error resolved by aborting them.
//! A new id is never issued while an active run records one.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use af_core::record::Payload;

use crate::fsutil;

pub fn path(common: &Path) -> PathBuf {
    common.join("agent-flow").join("repo-id")
}

/// A lowercase UUIDv7.
pub fn is_uuidv7(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

#[cfg(feature = "test-seams")]
fn counter_path_for_seed(seed_path: &Path) -> PathBuf {
    if let Ok(state) = crate::state_root::state_root(&crate::state_root::Env::from_process()) {
        return state.join(".af-test-id-counter");
    }
    let name = seed_path
        .file_name()
        .map_or_else(|| "seed".to_owned(), |n| n.to_string_lossy().into_owned());
    seed_path.with_file_name(format!(".{name}.counter"))
}

#[cfg(feature = "test-seams")]
pub fn seeded_random_bytes(n: usize) -> io::Result<Option<Vec<u8>>> {
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    let Some(seed_var) = std::env::var_os("AF_TEST_ID_SEED").filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let seed_path = Path::new(&seed_var);
    let seed = fs::read(seed_path)?;
    let counter_path = counter_path_for_seed(seed_path);
    if let Some(parent) = counter_path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(&counter_path)?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive)
        .map_err(|e| io::Error::from_raw_os_error(e.raw_os_error()))?;

    let mut raw = String::new();
    file.read_to_string(&mut raw)?;
    let counter: u64 = if raw.trim().is_empty() {
        0
    } else {
        raw.trim().parse::<u64>().map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "invalid AF_TEST_ID_SEED counter {}: {e}",
                    counter_path.display()
                ),
            )
        })?
    };

    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(format!("{}\n", counter + 1).as_bytes())?;
    file.flush()?;

    let mut out = Vec::with_capacity(n);
    let mut block: u64 = 0;
    while out.len() < n {
        let mut input = Vec::with_capacity(seed.len() + 16);
        input.extend_from_slice(&seed);
        input.extend_from_slice(&counter.to_le_bytes());
        if block > 0 {
            input.extend_from_slice(&block.to_le_bytes());
        }
        let digest = af_core::ledger::sha256_bytes(&input);
        let take = (n - out.len()).min(digest.len());
        out.extend_from_slice(&digest[..take]);
        block += 1;
    }
    Ok(Some(out))
}

#[cfg(not(feature = "test-seams"))]
pub fn seeded_random_bytes(_n: usize) -> io::Result<Option<Vec<u8>>> {
    Ok(None)
}

/// Random bytes from `AF_TEST_ID_SEED` (under `test-seams`) or `/dev/urandom`.
pub fn random_bytes(n: usize) -> io::Result<Vec<u8>> {
    if let Some(seeded) = seeded_random_bytes(n)? {
        return Ok(seeded);
    }
    let mut buf = vec![0u8; n];
    fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

/// A new UUIDv7 (ms timestamp — or seeded prefix under `AF_TEST_ID_SEED` — version 7, variant 10).
pub fn uuidv7() -> io::Result<String> {
    let mut b = if let Some(seeded) = seeded_random_bytes(16)? {
        seeded
    } else {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut buf = vec![0u8; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
        buf[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
        buf
    };
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

/// The recorded id; `NotFound` when absent, `InvalidData` when malformed.
pub fn read(common: &Path) -> io::Result<String> {
    let file = path(common);
    let bytes = fsutil::read_regular(&file)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no repo-id"))?;
    let text = String::from_utf8(bytes).unwrap_or_default();
    let id = text.strip_suffix('\n').unwrap_or(&text);
    if is_uuidv7(id) {
        Ok(id.to_owned())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a UUIDv7 repository id", file.display()),
        ))
    }
}

/// Write `id` as the repo-id: `replace` renames over a damaged file,
/// otherwise the first writer wins (hard link, `EEXIST` keeps the other).
fn write(common: &Path, id: &str, replace: bool) -> io::Result<()> {
    let runtime = common.join("agent-flow");
    match fs::create_dir(&runtime) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let tmp = runtime.join(format!(".repo-id.tmp-{}-{}", std::process::id(), uuidv7()?));
    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&tmp)?;
        file.write_all(format!("{id}\n").as_bytes())?;
        file.sync_all()?;
        if replace {
            fs::rename(&tmp, path(common))?;
        } else {
            match fs::hard_link(&tmp, path(common)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        if let Ok(d) = fs::File::open(&runtime) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

/// Every `run.created.repo_id` an **active** run records (3차 리뷰): a run
/// that ended (`run.done`/`run.aborted`, or the damaged-ledger terminal
/// marker `aborted.json`) does not count. The valid prefix of a damaged
/// ledger counts while it is not aborted (its `run.created` is genesis).
pub fn recorded(common: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Ok(entries) = fs::read_dir(common.join("agent-flow").join("runs")) else {
        return ids;
    };
    for entry in entries.flatten() {
        let run = entry.file_name().to_string_lossy().into_owned();
        if fs::symlink_metadata(entry.path().join("aborted.json")).is_ok() {
            continue;
        }
        let Ok(Some(bytes)) = fsutil::read_regular(&entry.path().join("ledger.jsonl")) else {
            continue;
        };
        let read = af_core::read(&bytes, &run);
        let ended = read
            .ledger
            .records
            .last()
            .is_some_and(|r| matches!(r.payload, Payload::RunDone(_) | Payload::RunAborted(_)));
        if ended {
            continue;
        }
        for record in &read.ledger.records {
            if let Payload::RunCreated(created) = &record.payload
                && let Some(id) = &created.repo_id
                && is_uuidv7(id)
            {
                ids.insert(id.clone());
            }
        }
    }
    ids
}

/// The id a controller verb uses (`start`, `abort`, `install`): the file when
/// it reads; otherwise the agreeing record of the active runs (written back
/// atomically), or a fresh id when no active run records one;
/// `InvalidData` when the active runs disagree.
pub fn resolve(common: &Path) -> io::Result<String> {
    if let Ok(id) = read(common) {
        return Ok(id);
    }
    // Restore or replace only under the repository lock, re-reading after it
    // is held (최종 리뷰 개정, Codex 2): concurrent callers converge on one id.
    let runtime = common.join("agent-flow");
    match fs::create_dir(&runtime) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(runtime.join("worktree-create.lock"))?;
    lock.lock()?;
    let damaged = match read(common) {
        Ok(id) => return Ok(id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Some(e),
        Err(e) => return Err(e),
    };
    let ids = recorded(common);
    let id = match ids.len() {
        0 => uuidv7()?,
        1 => ids.into_iter().next().expect("one"),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}the active runs record different repository ids ({}) — abort the runs of the \
                     ids that are not this repository's (`af abort --run <id>`), then start again",
                    damaged.map_or_else(String::new, |e| format!("{e}; ")),
                    ids.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    };
    write(common, &id, damaged.is_some())?;
    read(common)
}

/// The id after `install` (§3): [`resolve`].
pub fn ensure_for_install(common: &Path) -> io::Result<String> {
    resolve(common)
}
