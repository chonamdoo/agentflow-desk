//! Team skill sources: the materialization safe set, the tree digest and
//! the archive reader (design §32.x `feat/1b-skill-sources`; skill-sources
//! r1 §7.1 A#9).
//!
//! Every tree a team source hands over — a git commit's subtree (read with
//! `ls-tree`/`cat-file`, never checked out), a tarball member set, a path
//! source directory, a host-root skill being copy-promoted, and the
//! materialized copy `start` reads back — goes through one [`safe_tree`]:
//!
//! * regular files only: a symlink, a submodule (gitlink), a hard link, a
//!   device or FIFO entry refuses the whole skill;
//! * paths are normalized relative UTF-8 paths (no empty, `.` or `..`
//!   segment, no absolute path, no NUL or backslash, ≤ 1024 bytes, each
//!   segment ≤ 255), unique, inside the allowed tree (`SKILL.md`,
//!   `manifest.yaml`, `agents/openai.yaml`, `references/**`, `scripts/**`,
//!   `assets/**`), with `SKILL.md` present;
//! * caps: a file ≤ 1 MiB, a skill ≤ 8 MiB, ≤ 2,000 files `[추정]` — over a
//!   cap is a refusal, never a truncation;
//! * executable bits are never carried: the copy is written 0644 and the
//!   digest does not include a mode.
//!
//! The tree digest is `sha256("af-skill-tree/1\n" + compact JSON of
//! [[path, sha256(bytes)], …] sorted by path bytes)` — the `team.yaml`
//! `skills[].digest` pin, computed the same way from the source and from the
//! materialized copy (a copy is self-verifying; no record is trusted for it).

use std::collections::BTreeMap;
use std::path::Path;

use crate::fsutil::{self, Root};

pub const MAX_FILE: usize = 1024 * 1024;
pub const MAX_SKILL: usize = 8 * 1024 * 1024;
pub const MAX_FILES: usize = 2000;
/// An archive (compressed bytes, and its decompressed tar stream).
pub const MAX_ARCHIVE: usize = 64 * 1024 * 1024;
pub const MAX_TAR: usize = 128 * 1024 * 1024;
pub const MAX_TAR_ENTRIES: usize = 20_000;

/// Where `af skill sync|update|add` materializes team skills (leader,
/// untracked below `/.agent-flow/*`).
pub const MATERIAL_DIR: &str = ".agent-flow/team-skills";
/// The materialization record (runtime root, leader-relative).
pub const RECORD: &str = ".git/agent-flow/team-skills.json";

/// A checked tree: path → bytes, in path order.
pub type Tree = BTreeMap<String, Vec<u8>>;

/// One entry of a source listing before the safe-set check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Submodule,
    HardLink,
    Other(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub kind: Kind,
    pub bytes: Vec<u8>,
}

/// A path relative to a skill directory, or why not.
pub fn check_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 1024 {
        return Err(format!("{path:?}: empty or longer than 1024 bytes"));
    }
    if path.contains('\0') || path.contains('\\') {
        return Err(format!("{path:?}: NUL or backslash in the path"));
    }
    if path.starts_with('/') {
        return Err(format!("{path:?}: absolute path"));
    }
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.len() > 255 {
            return Err(format!(
                "{path:?}: not a normalized relative path (`..`, `.` or an empty segment)"
            ));
        }
    }
    Ok(())
}

/// Whether `path` is inside the allowed tree (r1 §7.1).
pub fn allowed(path: &str) -> bool {
    matches!(path, "SKILL.md" | "manifest.yaml" | "agents/openai.yaml")
        || ["references/", "scripts/", "assets/"]
            .iter()
            .any(|p| path.len() > p.len() && path.starts_with(p))
}

/// The safe set (module documentation): the entries of one skill directory
/// (paths relative to it) as a [`Tree`], or the first reason to refuse.
pub fn safe_tree(entries: Vec<Entry>) -> Result<Tree, String> {
    let mut tree = Tree::new();
    let mut total = 0usize;
    for e in entries {
        check_path(&e.path)?;
        match &e.kind {
            Kind::Dir => continue,
            Kind::File => {}
            Kind::Symlink => return Err(format!("{}: a symlink (regular files only)", e.path)),
            Kind::Submodule => {
                return Err(format!(
                    "{}: a submodule (gitlink; regular files only)",
                    e.path
                ));
            }
            Kind::HardLink => return Err(format!("{}: a hard link (regular files only)", e.path)),
            Kind::Other(what) => return Err(format!("{}: {what} (regular files only)", e.path)),
        }
        if !allowed(&e.path) {
            return Err(format!(
                "{}: outside the allowed tree (SKILL.md, manifest.yaml, agents/openai.yaml, references/**, scripts/**, assets/**)",
                e.path
            ));
        }
        if e.bytes.len() > MAX_FILE {
            return Err(format!(
                "{}: {} bytes is over the {MAX_FILE}-byte file cap",
                e.path,
                e.bytes.len()
            ));
        }
        total += e.bytes.len();
        if total > MAX_SKILL {
            return Err(format!("the skill is over the {MAX_SKILL}-byte cap"));
        }
        if tree.contains_key(&e.path) {
            return Err(format!("{}: listed twice", e.path));
        }
        // A file below a path that is itself a file (`a` and `a/b`).
        if tree
            .keys()
            .any(|k| e.path.starts_with(&format!("{k}/")) || k.starts_with(&format!("{}/", e.path)))
        {
            return Err(format!("{}: a file and a directory at once", e.path));
        }
        tree.insert(e.path, e.bytes);
        if tree.len() > MAX_FILES {
            return Err(format!("the skill has more than {MAX_FILES} files"));
        }
    }
    if !tree.contains_key("SKILL.md") {
        return Err("no SKILL.md at the skill directory's top".into());
    }
    Ok(tree)
}

/// The tree digest of `tree` (module documentation).
pub fn tree_digest(tree: &Tree) -> String {
    let rows: Vec<serde_json::Value> = tree
        .iter()
        .map(|(p, b)| serde_json::json!([p, fsutil::sha256_hex(b)]))
        .collect();
    let mut bytes = b"af-skill-tree/1\n".to_vec();
    bytes.extend_from_slice(serde_json::to_string(&rows).expect("serialises").as_bytes());
    fsutil::sha256_hex(&bytes)
}

/// `[[path, sha256], …]` of a tree (the record's `files`).
pub fn file_rows(tree: &Tree) -> serde_json::Value {
    serde_json::Value::Array(
        tree.iter()
            .map(|(p, b)| serde_json::json!([p, fsutil::sha256_hex(b)]))
            .collect(),
    )
}

/// The entries of `entries` below the directory `prefix` (relative to it).
/// `prefix` empty = all of them.
pub fn below(entries: &[Entry], prefix: &str) -> Vec<Entry> {
    let prefix = prefix.trim_end_matches('/');
    entries
        .iter()
        .filter_map(|e| {
            let rest = if prefix.is_empty() {
                Some(e.path.as_str())
            } else {
                e.path
                    .strip_prefix(prefix)
                    .and_then(|r| r.strip_prefix('/'))
            }?;
            (!rest.is_empty()).then(|| Entry {
                path: rest.to_owned(),
                ..e.clone()
            })
        })
        .collect()
}

/// The skill directories of a listing: every directory holding a SKILL.md
/// (`""` for the top), sorted.
pub fn skill_dirs(entries: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = entries
        .iter()
        .filter(|e| e.kind == Kind::File)
        .filter_map(|e| {
            if e.path == "SKILL.md" {
                Some(String::new())
            } else {
                e.path.strip_suffix("/SKILL.md").map(str::to_owned)
            }
        })
        .collect();
    af_core::sort::ord(&mut out);
    out.dedup();
    out
}

// --- tar ------------------------------------------------------------------------------------------

fn octal(field: &[u8]) -> Result<u64, String> {
    let text: Vec<u8> = field
        .iter()
        .copied()
        .take_while(|b| *b != 0)
        .filter(|b| *b != b' ')
        .collect();
    if text.is_empty() {
        return Ok(0);
    }
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        return Err("tar: base-256 numeric field (over the archive caps)".into());
    }
    let s = std::str::from_utf8(&text).map_err(|_| "tar: bad numeric field")?;
    u64::from_str_radix(s, 8).map_err(|_| format!("tar: bad numeric field {s:?}"))
}

fn cstr(field: &[u8]) -> Result<String, String> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8(field[..end].to_vec()).map_err(|_| "tar: a path that is not UTF-8".into())
}

/// The `path` record of a pax extended header (other keys: a refusal when
/// they change what an entry is — `size`·`linkpath` — else ignored).
fn pax_path(data: &[u8]) -> Result<Option<String>, String> {
    let mut path = None;
    let mut rest = data;
    while !rest.is_empty() {
        let space = rest
            .iter()
            .position(|b| *b == b' ')
            .ok_or("tar: bad pax record")?;
        let len: usize = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|l| *l > space + 1 && *l <= rest.len())
            .ok_or("tar: bad pax record length")?;
        let record = &rest[space + 1..len - 1];
        let eq = record
            .iter()
            .position(|b| *b == b'=')
            .ok_or("tar: bad pax record")?;
        let key = &record[..eq];
        let value = &record[eq + 1..];
        match key {
            b"path" => {
                path = Some(
                    String::from_utf8(value.to_vec())
                        .map_err(|_| "tar: a path that is not UTF-8")?,
                );
            }
            b"size" | b"linkpath" | b"GNU.sparse.map" | b"GNU.sparse.size" => {
                return Err(format!(
                    "tar: pax key {} is not supported",
                    String::from_utf8_lossy(key)
                ));
            }
            _ => {}
        }
        rest = &rest[len..];
    }
    Ok(path)
}

/// The entries of a tar archive (gzip-compressed or plain), paths with any
/// leading `./` removed. Every entry type is reported; [`safe_tree`]
/// decides. Truncation, a bad header checksum or a cap is an error.
pub fn tar_entries(archive: &[u8]) -> Result<Vec<Entry>, String> {
    let owned;
    let data: &[u8] = if crate::inflate::is_gzip(archive) {
        owned = crate::inflate::gunzip(archive, MAX_TAR)?;
        &owned
    } else {
        archive
    };
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut long_name: Option<String> = None;
    let mut pax: Option<String> = None;
    loop {
        let header = data
            .get(at..at + 512)
            .ok_or("tar: truncated archive (no end marker)")?;
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let sum = octal(&header[148..156])?;
        let computed: u64 = header
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    u64::from(*b)
                }
            })
            .sum();
        if sum != computed {
            return Err("tar: header checksum mismatch".into());
        }
        let size = usize::try_from(octal(&header[124..136])?).map_err(|_| "tar: size")?;
        if size > MAX_TAR {
            return Err("tar: an entry over the archive cap".into());
        }
        let body_at = at + 512;
        let body = data
            .get(body_at..body_at + size)
            .ok_or("tar: truncated archive")?;
        at = body_at + size.div_ceil(512) * 512;
        let flag = header[156];
        match flag {
            b'L' => {
                long_name = Some(cstr(body)?);
                continue;
            }
            b'x' => {
                pax = pax_path(body)?;
                continue;
            }
            b'g' => {
                // A global header (`git archive` writes the commit id as a
                // comment): never a path for an entry.
                pax_path(body)?;
                continue;
            }
            _ => {}
        }
        let name = cstr(&header[0..100])?;
        let prefix = if &header[257..262] == b"ustar" {
            cstr(&header[345..500])?
        } else {
            String::new()
        };
        let mut path = match (pax.take(), long_name.take()) {
            (Some(p), _) | (None, Some(p)) => p,
            (None, None) if prefix.is_empty() => name,
            (None, None) => format!("{prefix}/{name}"),
        };
        while let Some(rest) = path.strip_prefix("./") {
            path = rest.to_owned();
        }
        let path = path.trim_end_matches('/').to_owned();
        if path.is_empty() || path == "." {
            continue;
        }
        let kind = match flag {
            b'0' | 0 | b'7' => Kind::File,
            b'5' => Kind::Dir,
            b'2' => Kind::Symlink,
            b'1' => Kind::HardLink,
            b'3' => Kind::Other("a character device".into()),
            b'4' => Kind::Other("a block device".into()),
            b'6' => Kind::Other("a FIFO".into()),
            other => Kind::Other(format!("tar entry type {:?}", other as char)),
        };
        out.push(Entry {
            path,
            bytes: if kind == Kind::File {
                body.to_vec()
            } else {
                Vec::new()
            },
            kind,
        });
        if out.len() > MAX_TAR_ENTRIES {
            return Err(format!("tar: more than {MAX_TAR_ENTRIES} entries"));
        }
    }
    Ok(out)
}

// --- directories ------------------------------------------------------------------------------------

/// The entries of the directory `base/rel`, walked without following any
/// symlink (a symlinked component of `rel` itself is an error), files read
/// through directory fds (`O_NOFOLLOW`). `Ok(None)` = `rel` is absent.
pub fn dir_entries(base: &Path, rel: &str) -> Result<Option<Vec<Entry>>, String> {
    let root = Root::open(base).map_err(|e| format!("{}: {e}", base.display()))?;
    let top = base.join(rel);
    match std::fs::symlink_metadata(&top) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{rel}: {e}")),
        Ok(m) if m.file_type().is_symlink() => return Err(format!("{rel}: a symlink")),
        Ok(m) if !m.is_dir() => return Err(format!("{rel}: not a directory")),
        Ok(_) => {}
    }
    if !rel.is_empty()
        && let Some(bad) = fsutil::unsafe_component(base, Path::new(rel))
    {
        return Err(format!("{}: a symlink or not a directory", bad.display()));
    }
    let mut out = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(dir) = stack.pop() {
        let full = if dir.is_empty() {
            top.clone()
        } else {
            top.join(&dir)
        };
        let mut names: Vec<String> = Vec::new();
        for entry in std::fs::read_dir(&full).map_err(|e| format!("{rel}/{dir}: {e}"))? {
            let entry = entry.map_err(|e| format!("{rel}/{dir}: {e}"))?;
            names.push(
                entry
                    .file_name()
                    .into_string()
                    .map_err(|_| format!("{rel}/{dir}: a name that is not UTF-8"))?,
            );
        }
        af_core::sort::ord(&mut names);
        for name in names {
            let child = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            let meta = std::fs::symlink_metadata(top.join(&child))
                .map_err(|e| format!("{rel}/{child}: {e}"))?;
            let ft = meta.file_type();
            let kind = if ft.is_symlink() {
                Kind::Symlink
            } else if ft.is_dir() {
                stack.push(child.clone());
                Kind::Dir
            } else if ft.is_file() {
                Kind::File
            } else {
                Kind::Other("not a regular file".into())
            };
            let bytes = if kind == Kind::File {
                let at = if rel.is_empty() {
                    child.clone()
                } else {
                    format!("{rel}/{child}")
                };
                root.read(Path::new(&at))
                    .map_err(|e| format!("{at}: {e}"))?
                    .ok_or_else(|| format!("{at}: vanished while read"))?
            } else {
                Vec::new()
            };
            out.push(Entry {
                path: child,
                kind,
                bytes,
            });
        }
    }
    Ok(Some(out))
}

/// The materialized copy of `name` as a checked tree (`Ok(None)` = absent).
pub fn materialized(leader: &Path, name: &str) -> Result<Option<Tree>, String> {
    match dir_entries(leader, &format!("{MATERIAL_DIR}/{name}"))? {
        None => Ok(None),
        Some(entries) => safe_tree(entries).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, bytes: &[u8]) -> Entry {
        Entry {
            path: path.into(),
            kind: Kind::File,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn the_safe_set_refuses_links_escapes_and_caps() {
        let ok = vec![file("SKILL.md", b"# s\n"), file("references/a.md", b"a")];
        assert!(safe_tree(ok.clone()).is_ok());
        for (bad, why) in [
            (
                Entry {
                    path: "references/l".into(),
                    kind: Kind::Symlink,
                    bytes: vec![],
                },
                "symlink",
            ),
            (
                Entry {
                    path: "references/m".into(),
                    kind: Kind::Submodule,
                    bytes: vec![],
                },
                "submodule",
            ),
            (
                Entry {
                    path: "references/h".into(),
                    kind: Kind::HardLink,
                    bytes: vec![],
                },
                "hard link",
            ),
            (file("../x", b""), "normalized"),
            (file("/etc/passwd", b""), "absolute"),
            (file("references/./a", b""), "normalized"),
            (file("README.md", b""), "allowed tree"),
            (file("references/big", &vec![0u8; MAX_FILE + 1]), "file cap"),
        ] {
            let mut entries = ok.clone();
            entries.push(bad);
            let err = safe_tree(entries).unwrap_err();
            assert!(err.contains(why), "{err}");
        }
        assert!(
            safe_tree(vec![file("references/a.md", b"a")])
                .unwrap_err()
                .contains("SKILL.md")
        );
        let many: Vec<Entry> = std::iter::once(file("SKILL.md", b""))
            .chain((0..9).map(|i| file(&format!("assets/{i}"), &vec![1u8; MAX_FILE])))
            .collect();
        assert!(safe_tree(many).unwrap_err().contains("byte cap"));
    }

    #[test]
    fn the_digest_is_order_free_and_content_bound() {
        let a = safe_tree(vec![file("SKILL.md", b"x"), file("scripts/r", b"y")]).unwrap();
        let b = safe_tree(vec![file("scripts/r", b"y"), file("SKILL.md", b"x")]).unwrap();
        assert_eq!(tree_digest(&a), tree_digest(&b));
        let c = safe_tree(vec![file("SKILL.md", b"x"), file("scripts/r", b"z")]).unwrap();
        assert_ne!(tree_digest(&a), tree_digest(&c));
    }

    fn header(name: &str, flag: u8, size: usize) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        h[156] = flag;
        h[257..263].copy_from_slice(b"ustar\0");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        h
    }

    fn tar(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, flag, body) in entries {
            out.extend(header(name, *flag, body.len()));
            out.extend_from_slice(body);
            out.resize(out.len().div_ceil(512) * 512, 0);
        }
        out.extend(vec![0u8; 1024]);
        out
    }

    #[test]
    fn tar_reports_every_entry_type_and_checks_integrity() {
        let t = tar(&[
            ("./top/", b'5', b""),
            ("./top/SKILL.md", b'0', b"# s\n"),
            ("top/link", b'2', b""),
        ]);
        let entries = tar_entries(&t).unwrap();
        let kinds: Vec<(&str, &Kind)> =
            entries.iter().map(|e| (e.path.as_str(), &e.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                ("top", &Kind::Dir),
                ("top/SKILL.md", &Kind::File),
                ("top/link", &Kind::Symlink)
            ]
        );
        assert_eq!(skill_dirs(&entries), vec!["top".to_owned()]);
        let mut corrupt = t.clone();
        corrupt[512 + 3] ^= 1;
        assert!(tar_entries(&corrupt).unwrap_err().contains("checksum"));
        assert!(tar_entries(&t[..600]).unwrap_err().contains("truncated"));
        let below_top = below(&entries, "top");
        assert!(safe_tree(below_top).unwrap_err().contains("symlink"));
    }
}
