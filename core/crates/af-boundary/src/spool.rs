//! The command spool (design §6 "`record` 동사는 없다", §7.3, multi r1 K-M5,
//! product-gaps G-P7).
//!
//! One file per ws, `<ws>/.agent-flow-scratch/commands.jsonl`: one
//! `O_APPEND|O_CLOEXEC` `write()` of at most [`MAX_LINE`] bytes per record,
//! argv redacted by structure before the write (only `argv_sha256` of the
//! original survives), argv truncated to fit. The scratch directory has a
//! self-ignoring `*` `.gitignore`, is never created without the ws root and
//! never followed through a symlink. The records are untrusted routing data;
//! the controller's collect moves them into the ledger (PR 11).

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use serde_json::{Map, Value, json};

pub const SCRATCH: &str = ".agent-flow-scratch";
pub const FILE: &str = "commands.jsonl";
/// Render submissions of the bind hook (design §33.1, 2026-10-28).
pub const RENDERS: &str = "renders.jsonl";
/// §32.x `feat/1b-skill-index`: host-reported reads of pinned skill files.
pub const READS: &str = "reads.jsonl";
pub const MAX_LINE: usize = 4096;
const MAX_WORD: usize = 256;

fn real_dir(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(true),
        Ok(_) => Err(io::Error::other(format!(
            "{} is not a real directory",
            path.display()
        ))),
    }
}

/// The scratch dir of a ws, created with its self-ignoring `.gitignore`.
pub fn ensure_scratch(ws: &Path) -> io::Result<std::path::PathBuf> {
    if !real_dir(ws)? {
        return Err(io::Error::other("the ws root does not exist"));
    }
    let dir = ws.join(SCRATCH);
    if !real_dir(&dir)? {
        match fs::create_dir(&dir) {
            Ok(()) => {
                let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                real_dir(&dir)?;
            }
            Err(e) => return Err(e),
        }
    }
    let ignore = dir.join(".gitignore");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(&ignore)
    {
        Ok(mut f) => f.write_all(b"*\n")?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    Ok(dir)
}

fn canonical_json(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("JSON serialises")
}

/// Build the record line for `argv` (original words) and the rest of the
/// fields; argv is redacted, then truncated until the line fits.
pub fn record_line(argv: &[String], fields: Map<String, Value>) -> Vec<u8> {
    let sha = af_core::ledger::sha256_hex(&canonical_json(&json!(argv)));
    let (mut words, redacted) = af_core::secret::redact_argv(argv);
    let mut truncated = false;
    loop {
        let mut record = fields.clone();
        record.insert("argv".into(), json!(words));
        record.insert("argv_redacted".into(), json!(redacted));
        record.insert("argv_sha256".into(), json!(sha));
        record.insert("argv_truncated".into(), json!(truncated));
        let mut line = canonical_json(&Value::Object(record));
        line.push(b'\n');
        if line.len() <= MAX_LINE {
            return line;
        }
        truncated = true;
        // A cut word is MAX_WORD chars with its ellipsis, so it never
        // qualifies again: every pass strictly shrinks the line.
        if let Some(long) = words.iter().position(|w| w.chars().count() > MAX_WORD) {
            let cut: String = words[long].chars().take(MAX_WORD - 1).collect();
            words[long] = format!("{cut}…");
        } else if words.len() > 1 {
            words.pop();
        } else {
            words = vec!["…".into()];
            let mut record = fields;
            record.insert("argv".into(), json!(words));
            record.insert("argv_redacted".into(), json!(redacted));
            record.insert("argv_sha256".into(), json!(sha));
            record.insert("argv_truncated".into(), json!(true));
            record.insert("cwd".into(), Value::Null);
            let mut line = canonical_json(&Value::Object(record));
            line.truncate(MAX_LINE - 1);
            line.push(b'\n');
            return line;
        }
    }
}

/// Append one line with a single `write()`.
pub fn append(ws: &Path, line: &[u8]) -> io::Result<()> {
    append_named(ws, FILE, line)
}

/// Append one line to the scratch file `name` with a single `write()`.
pub fn append_named(ws: &Path, name: &str, line: &[u8]) -> io::Result<()> {
    let dir = ensure_scratch(ws)?;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC).bits() as i32)
        .open(dir.join(name))?;
    let written = file.write(line)?;
    if written != line.len() {
        return Err(io::Error::other("short spool write"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_argv_is_truncated_to_one_write_and_keeps_the_original_digest() {
        let argv: Vec<String> = vec![
            "echo".into(),
            "x".repeat(10_000),
            "--password".into(),
            "hunter2".into(),
        ];
        let line = record_line(&argv, Map::new());
        assert!(line.len() <= MAX_LINE);
        let value: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(value["argv_truncated"], json!(true));
        assert_eq!(value["argv_redacted"], json!(true));
        assert!(!String::from_utf8_lossy(&line).contains("hunter2"));
        let sha = af_core::ledger::sha256_hex(&serde_json::to_vec(&argv).unwrap());
        assert_eq!(value["argv_sha256"], json!(sha));
    }

    #[test]
    fn several_long_words_terminate() {
        let argv: Vec<String> = vec![
            "echo".into(),
            "a".repeat(5000),
            "b".repeat(5000),
            "c".repeat(5000),
        ];
        let line = record_line(&argv, Map::new());
        assert!(line.len() <= MAX_LINE);
        assert!(serde_json::from_slice::<Value>(&line).is_ok());
    }
}
