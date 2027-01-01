//! Declaration apply transactions (design §32.x `feat/1b-skill-apply`;
//! skill-sources r1 §3.1·§5): `af skill apply|remove` now, `af stack apply`
//! later — the same path ("경로 공유", §20 R15 1b).
//!
//! A caller plans every file it will change as `(path, the bytes it read,
//! the new bytes or removal, backup?)` — all relative to one [`Root`], read
//! under its own locks — and [`commit`] publishes the plan:
//!
//! 1. one `intent` line is appended to the journal (an append-only JSON
//!    lines file, published by atomic replace so a line is never torn):
//!    `{txn, state: intent, ts, op, by, steps[{path, before_digest,
//!    after_digest}], …caller fields}`;
//! 2. each change in plan order: a byte-exact backup first when asked
//!    (`<backups>/<txn>/<path>`), then the write or removal through
//!    directory fds that never follow a symlink, re-checked against the
//!    digest the plan read right before the rename (`write_checked` — an
//!    edit made meanwhile is never replaced);
//! 3. a `committed` line.
//!
//! A failure in step 2 undoes the changes already made (each restore is
//! itself checked against the digest just written) and appends
//! `rolled_back`: the files are the previous generation. A process that dies
//! instead leaves the intent without an end; the caller's next run sees it
//! ([`journal`]`.open`) and plans again from the files as they are — the
//! callers' plans are idempotent (already-applied changes plan to nothing),
//! so the run converges to the same files, and the open intent's digests
//! tell which files it may treat as its own ([`Journal::accepted`]). A
//! journal that does not read is kept aside (`<journal>.corrupt-<k>`) and a
//! new one starts; nobody edits the runtime root by hand (INV-9).

use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::fsutil::{self, Root};

/// One planned change.
#[derive(Clone, Debug)]
pub struct Change {
    /// Relative to the root.
    pub path: String,
    /// The bytes the plan read (`None` = absent).
    pub before: Option<Vec<u8>>,
    /// The new bytes (`None` = remove).
    pub after: Option<Vec<u8>>,
    pub mode: u32,
    /// Keep a byte-exact copy of `before` first.
    pub backup: bool,
}

impl Change {
    pub fn before_digest(&self) -> Option<String> {
        self.before.as_deref().map(fsutil::sha256_hex)
    }
    pub fn after_digest(&self) -> Option<String> {
        self.after.as_deref().map(fsutil::sha256_hex)
    }
}

/// The journal as read: its lines and what they say.
#[derive(Clone, Debug, Default)]
pub struct Journal {
    pub bytes: Option<Vec<u8>>,
    pub lines: Vec<Value>,
    /// The highest transaction number seen.
    pub last: u64,
    /// The last transaction when it has no end line (a process died in it).
    pub open: Option<u64>,
    /// Set when the file did not read and was planned aside.
    pub corrupt: Option<String>,
}

impl Journal {
    /// The digests the open intent wrote or found at `path` (an owned file
    /// a dead run left behind is still owned).
    pub fn accepted(&self, path: &str) -> Vec<String> {
        let Some(open) = self.open else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for line in &self.lines {
            if line["txn"].as_u64() == Some(open) && line["state"] == "intent" {
                for step in line["steps"].as_array().into_iter().flatten() {
                    if step["path"] == path {
                        for key in ["before_digest", "after_digest"] {
                            if let Some(d) = step[key].as_str() {
                                out.push(d.to_owned());
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

fn parse_journal(bytes: &[u8]) -> Result<Journal, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8".to_owned())?;
    let mut journal = Journal {
        bytes: Some(bytes.to_vec()),
        ..Journal::default()
    };
    let mut ended: Vec<u64> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let value: Value =
            serde_json::from_str(line).map_err(|e| format!("line {}: not JSON: {e}", i + 1))?;
        let txn = value["txn"]
            .as_u64()
            .filter(|t| *t >= 1)
            .ok_or_else(|| format!("line {}: no txn", i + 1))?;
        match value["state"].as_str() {
            Some("intent") => {
                if txn <= journal.last {
                    return Err(format!("line {}: txn {txn} out of order", i + 1));
                }
                journal.last = txn;
            }
            Some("committed" | "rolled_back") if txn == journal.last => ended.push(txn),
            _ => return Err(format!("line {}: unexpected state", i + 1)),
        }
        journal.lines.push(value);
    }
    if journal.last > 0 && !ended.contains(&journal.last) {
        journal.open = Some(journal.last);
    }
    Ok(journal)
}

/// Read the journal `rel` (absent = empty). One that does not read is
/// reported in `corrupt` and treated as empty; [`commit`] moves it aside.
pub fn journal(root: &Root, rel: &str) -> io::Result<Journal> {
    match root.read(Path::new(rel)) {
        Ok(None) => Ok(Journal::default()),
        Ok(Some(bytes)) => Ok(parse_journal(&bytes).unwrap_or_else(|why| Journal {
            bytes: Some(bytes),
            corrupt: Some(why),
            ..Journal::default()
        })),
        Err(e) => Err(io::Error::new(e.kind(), format!("{rel}: {e}"))),
    }
}

/// What a commit did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub txn: u64,
    /// The open transaction this one resumed (a process died in it).
    pub resumed: Option<u64>,
}

#[cfg(test)]
thread_local! {
    /// A test stands for a process that dies at the injected failure: no
    /// rollback runs.
    pub static NO_ROLLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn rollback_disabled() -> bool {
    #[cfg(test)]
    {
        NO_ROLLBACK.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn append(root: &Root, rel: &str, current: &mut Option<Vec<u8>>, line: &Value) -> io::Result<()> {
    let mut bytes = current.clone().unwrap_or_default();
    bytes.extend_from_slice(serde_json::to_string(line).expect("json").as_bytes());
    bytes.push(b'\n');
    let expect = current.as_deref().map(fsutil::sha256_hex);
    root.write_checked(Path::new(rel), &bytes, 0o600, Some(expect.as_deref()))
        .map_err(|e| io::Error::new(e.kind(), format!("{rel}: {e}")))?;
    *current = Some(bytes);
    Ok(())
}

fn apply_one(root: &Root, c: &Change) -> io::Result<()> {
    let path = Path::new(&c.path);
    match &c.after {
        Some(bytes) => root.write_checked(path, bytes, c.mode, Some(c.before_digest().as_deref())),
        None => match c.before_digest() {
            Some(d) => root.remove_checked(path, &d),
            None => Ok(()),
        },
    }
}

fn undo_one(root: &Root, c: &Change) -> io::Result<()> {
    let path = Path::new(&c.path);
    match (&c.before, c.after_digest()) {
        (Some(before), Some(_)) | (Some(before), None) => {
            root.write_checked(path, before, c.mode, Some(c.after_digest().as_deref()))
        }
        (None, Some(after)) => root.remove_checked(path, &after),
        (None, None) => Ok(()),
    }
}

/// Publish `changes` as transaction `journal.last + 1` (see the module
/// documentation). `fields` go into the intent line (`consumed`,
/// `warnings`, …); `backups` is the directory backups go under; `prune` are
/// directories removed afterwards when empty (best effort).
#[allow(clippy::too_many_arguments)]
pub fn commit(
    root: &Root,
    journal_rel: &str,
    journal: &Journal,
    backups: &str,
    op: &str,
    by: Value,
    fields: Map<String, Value>,
    changes: &[Change],
    prune: &[String],
) -> io::Result<Done> {
    let mut current = journal.bytes.clone();
    let mut txn = journal.last + 1;
    if journal.corrupt.is_some() {
        // Keep the unreadable journal aside, start a new one past every
        // backup slot already used.
        let mut k = 1;
        while root
            .read(Path::new(&format!("{journal_rel}.corrupt-{k}")))?
            .is_some()
        {
            k += 1;
        }
        root.rename(
            Path::new(journal_rel),
            Path::new(&format!("{journal_rel}.corrupt-{k}")),
        )?;
        current = None;
        let used = std::fs::read_dir(root.path().join(backups))
            .map(|d| {
                d.flatten()
                    .filter_map(|e| e.file_name().to_str()?.parse::<u64>().ok())
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        txn = used + 1;
    }
    let steps: Vec<Value> = changes
        .iter()
        .map(|c| json!({"path": c.path, "before_digest": c.before_digest(), "after_digest": c.after_digest()}))
        .collect();
    let mut intent = Map::new();
    intent.insert("txn".into(), json!(txn));
    intent.insert("state".into(), json!("intent"));
    intent.insert("ts".into(), json!(fsutil::now_rfc3339()));
    intent.insert("op".into(), json!(op));
    intent.insert("by".into(), by);
    intent.insert("steps".into(), Value::Array(steps));
    intent.insert("resumes".into(), json!(journal.open));
    for (k, v) in fields {
        intent.entry(k).or_insert(v);
    }
    append(root, journal_rel, &mut current, &Value::Object(intent))?;
    let mut applied: Vec<&Change> = Vec::new();
    let mut failure: Option<io::Error> = None;
    for c in changes {
        let step = (|| -> io::Result<()> {
            if c.backup
                && let Some(before) = &c.before
            {
                let slot = format!("{backups}/{txn}/{}", c.path);
                match root.read(Path::new(&slot))? {
                    Some(existing) if existing == *before => {}
                    Some(_) => {
                        return Err(io::Error::other(format!("{slot}: {}", fsutil::CHANGED)));
                    }
                    None => root.write_checked(Path::new(&slot), before, 0o600, Some(None))?,
                }
            }
            apply_one(root, c).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", c.path)))
        })();
        match step {
            Ok(()) => applied.push(c),
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if failure.is_none()
        && let Err(e) = append(
            root,
            journal_rel,
            &mut current,
            &json!({"txn": txn, "state": "committed", "ts": fsutil::now_rfc3339()}),
        )
    {
        failure = Some(e);
    }
    if let Some(error) = failure {
        if rollback_disabled() {
            return Err(error);
        }
        let mut undone = true;
        for c in applied.iter().rev() {
            if undo_one(root, c).is_err() {
                undone = false;
            }
        }
        if undone {
            let end = json!({"txn": txn, "state": "rolled_back", "ts": fsutil::now_rfc3339()});
            let _ = append(root, journal_rel, &mut current, &end);
            return Err(error);
        }
        return Err(io::Error::new(
            error.kind(),
            format!(
                "{error}; the rollback did not finish — run the same command again to finish it"
            ),
        ));
    }
    for dir in prune {
        let _ = root.remove_empty_dir(Path::new(dir));
    }
    Ok(Done {
        txn,
        resumed: journal.open,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::faults;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;

    const JOURNAL: &str = "rt/j.jsonl";
    const BACKUPS: &str = "rt/backups";

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("af-txn-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("rt")).unwrap();
        d
    }

    fn files(d: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for name in ["a", "b", "sub/c"] {
            if let Ok(bytes) = fs::read(d.join(name)) {
                out.insert(name.to_owned(), bytes);
            }
        }
        out
    }

    /// The target: a = "A2", b removed, sub/c = "C1" (created); a plan made
    /// from whatever is there now (idempotent: done changes plan to nothing).
    fn plan(root: &Root) -> Vec<Change> {
        let target: [(&str, Option<&[u8]>, bool); 3] = [
            ("a", Some(b"A2"), true),
            ("b", None, true),
            ("sub/c", Some(b"C1"), false),
        ];
        let mut out = Vec::new();
        for (path, after, backup) in target {
            let before = root.read(Path::new(path)).unwrap();
            if before.as_deref() != after {
                out.push(Change {
                    path: path.to_owned(),
                    before,
                    after: after.map(<[u8]>::to_vec),
                    mode: 0o644,
                    backup,
                });
            }
        }
        out
    }

    fn run(root: &Root) -> io::Result<Done> {
        let j = journal(root, JOURNAL).unwrap();
        let changes = plan(root);
        commit(
            root,
            JOURNAL,
            &j,
            BACKUPS,
            "apply",
            json!({}),
            Map::new(),
            &changes,
            &["sub".into()],
        )
    }

    fn target() -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([
            ("a".into(), b"A2".to_vec()),
            ("sub/c".into(), b"C1".to_vec()),
        ])
    }

    #[test]
    fn every_crash_point_resumes_to_the_same_files() {
        let _serial = faults::serial();
        let mut point = 1;
        loop {
            let d = dir(&format!("crash-{point}"));
            fs::write(d.join("a"), b"A1").unwrap();
            fs::write(d.join("b"), b"B1").unwrap();
            let root = Root::open(&d).unwrap();
            NO_ROLLBACK.with(|f| f.set(true));
            faults::arm(Some(point));
            let first = run(&root);
            faults::arm(None);
            NO_ROLLBACK.with(|f| f.set(false));
            if first.is_ok() {
                assert_eq!(files(&d), target());
                break;
            }
            // The next run resumes the open intent and converges.
            let j = journal(&root, JOURNAL).unwrap();
            let again = run(&root).unwrap();
            assert_eq!(files(&d), target(), "crash point {point}");
            if j.last > 0 {
                assert_eq!(again.resumed, j.open, "crash point {point}");
            }
            let end = journal(&root, JOURNAL).unwrap();
            assert_eq!(end.open, None);
            fs::remove_dir_all(&d).unwrap();
            point += 1;
            assert!(point < 64, "the transaction never finished");
        }
    }

    #[test]
    fn a_failure_rolls_back_to_the_previous_generation() {
        let _serial = faults::serial();
        let mut point = 2;
        loop {
            let d = dir(&format!("rollback-{point}"));
            fs::write(d.join("a"), b"A1").unwrap();
            fs::write(d.join("b"), b"B1").unwrap();
            let before = files(&d);
            let root = Root::open(&d).unwrap();
            faults::arm(Some(point));
            let first = run(&root);
            faults::arm(None);
            if first.is_ok() {
                break;
            }
            assert_eq!(files(&d), before, "failure point {point}");
            let j = journal(&root, JOURNAL).unwrap();
            assert_eq!(j.open, None, "failure point {point}: rolled back");
            // The backup of a replaced file is byte-exact.
            run(&root).unwrap();
            assert_eq!(files(&d), target());
            fs::remove_dir_all(&d).unwrap();
            point += 1;
            assert!(point < 64);
        }
    }

    #[test]
    fn backups_are_byte_exact_and_a_corrupt_journal_is_kept_aside() {
        let _serial = faults::serial();
        let d = dir("backup");
        fs::write(d.join("a"), b"A1").unwrap();
        fs::write(d.join("b"), b"B1").unwrap();
        fs::write(d.join(JOURNAL), b"not json\n").unwrap();
        let root = Root::open(&d).unwrap();
        let j = journal(&root, JOURNAL).unwrap();
        assert!(j.corrupt.is_some());
        let done = run(&root).unwrap();
        assert_eq!(done.txn, 1);
        assert_eq!(fs::read(d.join("rt/backups/1/a")).unwrap(), b"A1");
        assert_eq!(fs::read(d.join("rt/backups/1/b")).unwrap(), b"B1");
        assert_eq!(
            fs::read(d.join("rt/j.jsonl.corrupt-1")).unwrap(),
            b"not json\n"
        );
        let lines = journal(&root, JOURNAL).unwrap();
        assert_eq!(lines.lines.len(), 2);
        assert_eq!(lines.lines[0]["steps"][0]["path"], "a");
        assert!(!d.join("sub").exists() || d.join("sub/c").exists());
        fs::remove_dir_all(&d).unwrap();
    }
}
