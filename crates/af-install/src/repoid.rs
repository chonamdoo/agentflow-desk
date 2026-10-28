//! The repository id `<common>/agent-flow/repo-id` (design §3 v2.10.10·v2.10.11,
//! #140): a UUIDv7 created once (`O_EXCL` temporary + hard link: the first
//! writer wins, a crash leaves either nothing or the whole id), never derived
//! from a path or an inode. Every run records it as `run.created.repo_id`; a
//! malformed file is restored from those records when they agree (a recorded
//! value, not a new id). With no recording run, `start` refuses and `install`
//! makes a new one; disagreeing records are an error.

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

fn random_bytes(n: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

/// A new UUIDv7 (ms timestamp, version 7, variant 10).
pub fn uuidv7() -> io::Result<String> {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut b = random_bytes(16)?;
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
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

/// Every `run.created.repo_id` the readable ledgers record (the valid
/// prefix of a damaged ledger counts: its `run.created` is genesis).
pub fn recorded(common: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Ok(entries) = fs::read_dir(common.join("agent-flow").join("runs")) else {
        return ids;
    };
    for entry in entries.flatten() {
        let run = entry.file_name().to_string_lossy().into_owned();
        let Ok(Some(bytes)) = fsutil::read_regular(&entry.path().join("ledger.jsonl")) else {
            continue;
        };
        let read = af_core::read(&bytes, &run);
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

/// The restored id of a damaged repo-id: `Some` when the records agree
/// (written back atomically), `None` with no record, `Err` on disagreement.
fn restore(common: &Path) -> io::Result<Option<String>> {
    let ids = recorded(common);
    match ids.len() {
        0 => Ok(None),
        1 => {
            let id = ids.into_iter().next().expect("one");
            write(common, &id, true)?;
            Ok(Some(id))
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the runs record different repository ids ({}) — abort the runs of the other ids",
                ids.into_iter().collect::<Vec<_>>().join(", ")
            ),
        )),
    }
}

/// The id a controller verb uses (`start`, `abort`): created when absent,
/// restored from the records when damaged; `InvalidData` when damaged with
/// nothing to restore from (`af install` makes a new one).
pub fn resolve(common: &Path) -> io::Result<String> {
    match read(common) {
        Ok(id) => Ok(id),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            write(common, &uuidv7()?, false)?;
            read(common)
        }
        Err(e) if e.kind() == io::ErrorKind::InvalidData => match restore(common)? {
            Some(id) => Ok(id),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{e} and no run records one — run `af install` to create a new id"),
            )),
        },
        Err(e) => Err(e),
    }
}

/// The id after `install`: like [`resolve`], but a damaged id with nothing
/// to restore from is replaced by a new one (install runs with no active run).
pub fn ensure_for_install(common: &Path) -> io::Result<String> {
    match resolve(common) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData && recorded(common).is_empty() => {
            write(common, &uuidv7()?, true)?;
            read(common)
        }
        other => other,
    }
}
