//! `af export --run <id> --out <file> [--redact-free-text] [--support]` and
//! `af replay --export <file>` (design §16.1, §32.x `feat/1b-export`;
//! product-gaps G-P18 support manifest, G-P22 free-text redaction).
//!
//! An export is one uncompressed POSIX ustar file: `manifest.json` first,
//! then every other member in path byte order, with fixed headers (mode
//! 0644, uid/gid 0, mtime 0) — the same run state gives the same bytes.
//! Nothing is written to the run, the runtime root or the leader: the run
//! lock is not taken (its name repair would be a write); a snapshot is the
//! ledger read before and after the run files, equal. Nothing is followed:
//! every open is `O_NOFOLLOW` below the git common dir, and a replaced run
//! path is refused (`runtime_replaced`, G44). Every exported byte passes the
//! common secret check (`secret_shaped()`, §13(d)).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use af_core::ReadError;
use af_core::ledger::{canonical, sha256_hex};
use af_core::secret::{redact_free_strings, secret_field, secret_shaped};
use serde_json::{Map, Value, json};

use crate::store::{Found, RunDir};
use crate::{Outcome, VERSION, line};

/// The run-directory subdirectories an export reads (§32.x file set).
const SUBDIRS: [&str; 6] = ["bundle", "handoff", "plan", "render", "review", "verify"];
/// The subdirectories whose files are run free text (`--redact-free-text`
/// exports their digest only).
const FREE_TEXT_SUBDIRS: [&str; 5] = ["handoff", "plan", "render", "review", "verify"];
const MAX_DEPTH: usize = 3;
const MEMBER_MAX: u64 = 16 << 20;
const TOTAL_MAX: u64 = 128 << 20;
const LEDGER_MAX: usize = 64 << 20;
const ARCHIVE_READ_MAX: u64 = 256 << 20;
const ARCHIVE_MEMBERS_MAX: usize = 100_000;
const SNAPSHOT_TRIES: usize = 3;
const IDENTITY_MARKER: &str = "<redacted:identity>";
const FORMAT: &str = "af-export";
const MANIFEST: &str = "manifest.json";
const LEDGER: &str = "ledger.jsonl";
const REPLAY: &str = "replay.json";
const BLOCK: usize = 512;
const RECORD: usize = 10_240;

pub(crate) struct ExportOpts {
    run: String,
    out: String,
    redact: bool,
    support: bool,
}

/// `export` options: `--run <uuidv7>` and `--out <file>` (both required),
/// `--redact-free-text`, `--support`; any order, each at most once.
pub(crate) fn parse(rest: &[&str]) -> Option<ExportOpts> {
    let (mut run, mut out, mut redact, mut support) = (None, None, false, false);
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--run" if run.is_none() => {
                let id = rest.get(i + 1)?;
                if !crate::is_uuidv7(id) {
                    return None;
                }
                run = Some((*id).to_owned());
                i += 2;
            }
            "--out" if out.is_none() => {
                let path = rest.get(i + 1)?;
                if path.is_empty() {
                    return None;
                }
                out = Some((*path).to_owned());
                i += 2;
            }
            "--redact-free-text" if !redact => {
                redact = true;
                i += 1;
            }
            "--support" if !support => {
                support = true;
                i += 1;
            }
            _ => return None,
        }
    }
    Some(ExportOpts {
        run: run?,
        out: out?,
        redact,
        support,
    })
}

// --- the ledger copy --------------------------------------------------------------------

struct LedgerCopy {
    bytes: Vec<u8>,
    free_text: usize,
    identity: usize,
    dropped: Vec<usize>,
}

/// `actor.user.login` and `run.created.git_identity_observed` (§12 D-H17,
/// identity redaction always on).
fn redact_identity(record: &mut Value) -> usize {
    let created = record.get("type").and_then(Value::as_str) == Some("run.created");
    let mut count = 0;
    let mut mark = |slot: Option<&mut Value>| {
        if let Some(slot) = slot
            && slot.as_str().is_some_and(|s| s != IDENTITY_MARKER)
        {
            *slot = Value::String(IDENTITY_MARKER.to_owned());
            count += 1;
        }
    };
    mark(record.pointer_mut("/actor/user/login"));
    if created {
        mark(record.pointer_mut("/payload/git_identity_observed"));
    }
    count
}

/// The path of the first secret-shaped string of `value` (keys included).
fn secret_string(value: &Value, at: &str) -> Option<String> {
    let join = |key: &str| {
        if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        }
    };
    match value {
        Value::String(text) => secret_shaped(text).map(|_| at.to_owned()),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(i, item)| secret_string(item, &format!("{at}[{i}]"))),
        Value::Object(map) => map.iter().find_map(|(key, item)| {
            if secret_shaped(key).is_some() {
                Some(join("<key>"))
            } else {
                secret_string(item, &join(key))
            }
        }),
        _ => None,
    }
}

/// The writer check (enumerated free strings, argv rules) and then every
/// string of the record.
fn record_secret(value: &Value) -> Option<String> {
    value
        .as_object()
        .and_then(secret_field)
        .or_else(|| secret_string(value, ""))
}

fn lines(bytes: &[u8]) -> (Vec<&[u8]>, bool) {
    if bytes.is_empty() {
        return (Vec::new(), true);
    }
    let mut out: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    let trailing = bytes.ends_with(b"\n");
    if trailing {
        out.pop();
    }
    (out, trailing)
}

fn copy_ledger(bytes: &[u8], redact: bool) -> Result<LedgerCopy, (String, u8)> {
    let refuse = |n: usize, path: &str| {
        let hint = if redact {
            "the field is outside the free-text registry"
        } else {
            "`af export --redact-free-text` replaces the registered free strings"
        };
        Err((
            format!(
                "ledger line {n} field {path}: secret_shaped text — an export never carries a \
                 secret (design §13(d)); nothing written ({hint})"
            ),
            2,
        ))
    };
    let (pieces, trailing) = lines(bytes);
    let mut out = Vec::with_capacity(bytes.len());
    let mut copy = LedgerCopy {
        bytes: Vec::new(),
        free_text: 0,
        identity: 0,
        dropped: Vec::new(),
    };
    let last = pieces.len();
    for (i, piece) in pieces.iter().enumerate() {
        let n = i + 1;
        let newline = n < last || trailing;
        match serde_json::from_slice::<Value>(piece) {
            Ok(mut value) if value.is_object() => {
                let mut changed = redact_identity(&mut value);
                copy.identity += changed;
                if redact {
                    let free = redact_free_strings(&mut value);
                    copy.free_text += free;
                    changed += free;
                }
                if let Some(path) = record_secret(&value) {
                    return refuse(n, &path);
                }
                if changed > 0 {
                    out.extend(canonical(&value));
                } else {
                    out.extend_from_slice(piece);
                }
            }
            _ if redact => {
                copy.dropped.push(n);
                continue;
            }
            _ => {
                if secret_shaped(&String::from_utf8_lossy(piece)).is_some() {
                    return refuse(n, "<line>");
                }
                out.extend_from_slice(piece);
            }
        }
        if newline {
            out.push(b'\n');
        }
    }
    copy.bytes = out;
    Ok(copy)
}

// --- run files ----------------------------------------------------------------------------

/// A run file name an export carries: `[A-Za-z0-9][A-Za-z0-9._-]*`.
fn plain_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `Some(true)`: every component is a plain name; `Some(false)`: the last
/// one is a staging name (`.` + plain); `None`: not listed at all.
fn listed(path: &str) -> Option<bool> {
    if secret_shaped(path).is_some() {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let (last, dirs) = parts.split_last()?;
    if !dirs.iter().all(|d| plain_name(d)) {
        return None;
    }
    if plain_name(last) {
        Some(true)
    } else if last.strip_prefix('.').is_some_and(plain_name) {
        Some(false)
    } else {
        None
    }
}

/// Whether any line (and, for JSON, any string or key) is secret-shaped.
fn file_secret(path: &str, bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    if text.lines().any(|l| secret_shaped(l).is_some()) {
        return true;
    }
    if path.ends_with(".json") || path.ends_with(".jsonl") {
        let whole = serde_json::from_slice::<Value>(bytes)
            .map(|v| secret_string(&v, "").is_some())
            .unwrap_or(false);
        return whole
            || text.lines().any(|l| {
                serde_json::from_str::<Value>(l).is_ok_and(|v| secret_string(&v, "").is_some())
            });
    }
    false
}

fn omitted(path: &str, reason: &str, digest: Option<&[u8]>) -> Value {
    let mut entry = json!({"path": path, "reason": reason});
    if let Some(bytes) = digest {
        entry["sha256"] = json!(sha256_hex(bytes));
        entry["bytes"] = json!(bytes.len());
    }
    entry
}

// --- ustar --------------------------------------------------------------------------------

fn split_path(path: &str) -> Option<(&str, &str)> {
    if path.len() <= 100 {
        return Some(("", path));
    }
    path.match_indices('/')
        .map(|(i, _)| (&path[..i], &path[i + 1..]))
        .find(|(prefix, name)| prefix.len() <= 155 && !name.is_empty() && name.len() <= 100)
}

fn octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let text = format!("{value:0digits$o}");
    field[..digits].copy_from_slice(text.as_bytes());
    field[digits] = 0;
}

fn header(path: &str, size: usize) -> [u8; BLOCK] {
    let (prefix, name) = split_path(path).expect("checked before");
    let mut h = [0u8; BLOCK];
    h[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size as u64);
    octal(&mut h[136..148], 0);
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    octal(&mut h[329..337], 0);
    octal(&mut h[337..345], 0);
    h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    h[148..156].fill(b' ');
    let sum: u64 = h.iter().map(|b| u64::from(*b)).sum();
    let text = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(text.as_bytes());
    h
}

fn ustar(members: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, data) in members {
        out.extend_from_slice(&header(path, data.len()));
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    }
    out.resize(out.len() + 2 * BLOCK, 0);
    out.resize(out.len().div_ceil(RECORD) * RECORD, 0);
    out
}

fn cstr(field: &[u8]) -> Result<&str, String> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    std::str::from_utf8(&field[..end]).map_err(|_| "a member name is not UTF-8".to_owned())
}

fn parse_octal(field: &[u8]) -> Result<u64, String> {
    let text = cstr(field)?.trim_matches(' ');
    u64::from_str_radix(text, 8).map_err(|_| "a header number is not octal".to_owned())
}

fn safe_member(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The regular members of a ustar archive, in archive order (strict: any
/// other member type, a bad checksum, an unsafe or duplicate path, a
/// truncated member is an error).
fn untar(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut at = 0;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        let Some(h) = bytes.get(at..at + BLOCK) else {
            return Err("the archive is truncated".to_owned());
        };
        if h.iter().all(|b| *b == 0) {
            return Ok(out);
        }
        let stored = parse_octal(&h[148..156])?;
        let computed: u64 = h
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
        if stored != computed {
            return Err("a member header checksum does not match".to_owned());
        }
        if !h[257..].starts_with(b"ustar") {
            return Err("not a ustar archive".to_owned());
        }
        if !matches!(h[156], b'0' | 0) {
            return Err("the archive holds a member that is no regular file".to_owned());
        }
        let name = cstr(&h[0..100])?;
        let prefix = cstr(&h[345..500])?;
        let path = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if !safe_member(&path) {
            return Err(format!("unsafe member path {path:?}"));
        }
        let size = usize::try_from(parse_octal(&h[124..136])?)
            .map_err(|_| "a member is too large".to_owned())?;
        at += BLOCK;
        let data = bytes
            .get(at..at.checked_add(size).ok_or("a member is too large")?)
            .ok_or_else(|| format!("member {path} is truncated"))?;
        at += size.div_ceil(BLOCK) * BLOCK;
        if !seen.insert(path.clone()) {
            return Err(format!("member {path} appears twice"));
        }
        out.push((path, data.to_vec()));
        if out.len() > ARCHIVE_MEMBERS_MAX {
            return Err("the archive holds too many members".to_owned());
        }
    }
}

// --- --out --------------------------------------------------------------------------------

/// The `--out` path to create: absent, in an existing directory outside the
/// git common dir, the state root and the leader's `.agent-flow/` — and,
/// while the run is active, outside the leader checkout (INV-3).
fn check_out(out: &str, common: &Path, ended: bool) -> Result<PathBuf, (String, u8)> {
    let refuse = |why: &str| Err((format!("--out {out}: {why}; nothing written"), 2));
    let cwd = crate::cwd()?;
    let path = cwd.join(out);
    if std::fs::symlink_metadata(&path).is_ok() {
        return refuse("exists — an export never overwrites");
    }
    let Some(name) = path.file_name() else {
        return refuse("names no file");
    };
    let parent = path.parent().unwrap_or(Path::new("/"));
    let parent = match std::fs::canonicalize(parent) {
        Ok(p) if p.is_dir() => p,
        _ => return refuse("its directory does not exist"),
    };
    let inside = |root: &Path| {
        std::fs::canonicalize(root)
            .ok()
            .is_some_and(|r| parent.starts_with(r))
    };
    if inside(common) {
        return refuse("is inside the git directory (the runtime root)");
    }
    if let Ok(state) =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process())
        && inside(&state)
    {
        return refuse("is inside the agentFlow state root");
    }
    if let Some(leader) = af_install::target::leader_of(common) {
        if inside(&leader.join(".agent-flow")) {
            return refuse("is inside the leader's .agent-flow/");
        }
        if !ended && inside(&leader) {
            return refuse(
                "is inside the leader checkout while the run is active (INV-3) — choose a \
                 directory outside the repository",
            );
        }
    }
    Ok(parent.join(name))
}

fn write_out(path: &Path, bytes: &[u8]) -> Result<(), (String, u8)> {
    use std::os::unix::fs::OpenOptionsExt;
    let shown = path.display();
    let parent = path.parent().unwrap_or(Path::new("/"));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = parent.join(format!(".{name}.af-export-{}.tmp", std::process::id()));
    let fail = |e: std::io::Error| (format!("cannot write {shown}: {e}"), 1);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(fail)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let linked = written.and_then(|()| std::fs::hard_link(&tmp, path));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err((
            format!("--out {shown}: exists — an export never overwrites; nothing written"),
            2,
        )),
        Err(e) => Err(fail(e)),
    }
}

// --- --support ------------------------------------------------------------------------------

/// The kit record without any path (§32.x `--support`).
fn strip_paths(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "path" | "links" | "leader" | "common_dir" | "root"
                    )
                })
                .map(|(k, v)| (k.clone(), strip_paths(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(strip_paths).collect()),
        Value::String(s) if s.starts_with('/') => Value::Null,
        other => other.clone(),
    }
}

fn kit_projection(record: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for key in [
        "schema",
        "generation",
        "kit",
        "asset_pins",
        "git_config_global_digest",
        "hooks",
        "host_registrations",
        "managed_hooks",
        "profile",
        "providers",
        "installed_at",
        "updated_at",
    ] {
        if let Some(v) = record.get(key) {
            out.insert(key.to_owned(), strip_paths(v));
        }
    }
    let pick = |v: Option<&Value>, keys: &[&str]| match v.and_then(Value::as_object) {
        Some(map) => Value::Object(
            keys.iter()
                .map(|k| {
                    (
                        (*k).to_owned(),
                        strip_paths(map.get(*k).unwrap_or(&Value::Null)),
                    )
                })
                .collect(),
        ),
        None => Value::Null,
    };
    if let Some(tools) = record.get("toolchain").and_then(Value::as_object) {
        let tools: Map<String, Value> = tools
            .iter()
            .map(|(tool, v)| (tool.clone(), pick(Some(v), &["version", "sha256"])))
            .collect();
        out.insert("toolchain".into(), Value::Object(tools));
    }
    out.insert(
        "binary".into(),
        pick(record.get("binary"), &["sha256", "size"]),
    );
    out.insert(
        "kit_origin".into(),
        pick(record.get("kit_origin"), &["kind", "sha256", "version"]),
    );
    Value::Object(out)
}

fn env_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn os_info() -> Value {
    #[cfg(target_os = "linux")]
    let read = |name: &str| {
        std::fs::read_to_string(format!("/proc/sys/kernel/{name}"))
            .ok()
            .map(|s| s.trim().to_owned())
    };
    // §32.x feat/1b-darwin-port: uname(2) where /proc/sys is absent.
    #[cfg(not(target_os = "linux"))]
    let read = |name: &str| {
        let u = rustix::system::uname();
        let field = if name == "ostype" {
            u.sysname()
        } else {
            u.release()
        };
        Some(field.to_string_lossy().into_owned())
    };
    match (read("ostype"), read("osrelease")) {
        (Some(sysname), Some(release)) => {
            json!({"sysname": sysname, "release": release, "machine": std::env::consts::ARCH})
        }
        _ => Value::Null,
    }
}

fn environment(
    records: &[af_core::ledger::Record],
    files: &[(String, Found)],
    kit: Option<&Value>,
) -> Value {
    let mut allow = BTreeSet::new();
    for (path, found) in files {
        if let (true, Found::File(bytes)) = (path.starts_with("verify/"), found)
            && let Ok(receipt) = serde_json::from_slice::<Value>(bytes)
            && let Some(keys) = receipt.get("env_keys").and_then(Value::as_array)
        {
            for key in keys.iter().filter_map(Value::as_str) {
                if env_name(key) && secret_shaped(key).is_none() {
                    allow.insert(key.to_owned());
                }
            }
        }
    }
    let errors: Vec<u64> = records
        .iter()
        .filter(|r| r.kind == "provider.error")
        .map(|r| r.seq)
        .collect();
    json!({
        "os": os_info(),
        "landlock_abi": af_sandbox::probe().abi(),
        "kit_version": VERSION,
        "env_allowlist": allow,
        "provider_errors": errors,
        "host_registrations": kit.and_then(|k| k.get("host_registrations")).cloned(),
    })
}

fn json_bytes(value: &Value) -> Vec<u8> {
    let mut bytes = canonical(value);
    bytes.push(b'\n');
    bytes
}

// --- af export ------------------------------------------------------------------------------

/// The ledger bytes and the run files of one consistent read.
type Snapshot = (Vec<u8>, Vec<(String, Found)>);

fn snapshot(dir: &RunDir, run: &str) -> Result<Snapshot, (String, u8)> {
    let io = |what: &str, e: std::io::Error| (format!("cannot read {what} of run {run}: {e}"), 1);
    for _ in 0..SNAPSHOT_TRIES {
        let before = dir.read_ledger().map_err(|e| io("the ledger", e))?;
        if before.len() > LEDGER_MAX {
            return Err((
                format!(
                    "the ledger of run {run} is {} bytes — above the export cap of {LEDGER_MAX}; \
                     nothing written",
                    before.len()
                ),
                2,
            ));
        }
        let mut files = Vec::new();
        for sub in SUBDIRS {
            files.extend(
                dir.collect(sub, MAX_DEPTH, MEMBER_MAX)
                    .map_err(|e| io(sub, e))?,
            );
        }
        if dir.read_ledger().map_err(|e| io("the ledger", e))? == before {
            return Ok((before, files));
        }
    }
    Err((
        format!(
            "run {run} kept changing while it was read; nothing written — run `af export` again"
        ),
        1,
    ))
}

pub(crate) fn run(opts: &ExportOpts) -> Outcome {
    let run = opts.run.as_str();
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let runtime = common.join("agent-flow");
    if let Some(replaced) = af_install::active::replaced(&runtime, run) {
        return Err((format!("run {run}: {}", replaced.detail(run)), 2));
    }
    let dir = RunDir::open(&common, run).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            (format!("no such run: {run}"), 2)
        } else {
            (format!("cannot open run {run}: {e}"), 1)
        }
    })?;
    if af_install::status::lock_replaced(&runtime.join("runs").join(run)) {
        return Err((
            format!(
                "run {run}: its run lock was replaced; the run state behind it cannot be trusted \
                 (runtime_replaced) — end the run with `af abort --run {run}`"
            ),
            2,
        ));
    }
    let (ledger, files) = snapshot(&dir, run)?;
    let read = af_core::read(&ledger, run);
    let ended = crate::runsel::ended(&read.ledger.records);
    let out = check_out(&opts.out, &common, ended)?;
    let redact = opts.redact || opts.support;

    let copy = copy_ledger(&ledger, redact)?;
    let changed = copy.bytes != ledger;
    let state = match &read.error {
        _ if ledger.is_empty() => "missing",
        None => "valid",
        Some(ReadError::SchemaAhead { .. }) => "schema_ahead",
        Some(ReadError::Corrupt { .. }) => "corrupt",
    };
    let error_line = read.error.as_ref().map(|e| match e {
        ReadError::Corrupt { line, .. } | ReadError::SchemaAhead { line, .. } => *line,
    });
    let report = af_core::replay(&ledger, run, VERSION);
    let decisions = af_core::decisions_digest(&report);
    let replayable = !changed && state == "valid";

    // Members other than the manifest, and what was left out.
    let mut members: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut left: BTreeMap<String, Value> = BTreeMap::new();
    let mut missing: BTreeMap<&str, &str> = BTreeMap::new();
    missing.insert(
        "integration_diff",
        "not exported by this kit (design §32.x feat/1b-export: deferred)",
    );
    missing.insert(
        "transcripts",
        "host-owned; --include-transcripts is not in this kit",
    );
    members.insert(LEDGER.to_owned(), copy.bytes);
    let mut generated: Vec<(String, Vec<u8>)> = Vec::new();
    if !redact {
        let mut value = serde_json::to_value(&report).expect("a report serialises");
        value["decisions_sha256"] = json!(decisions);
        generated.push((REPLAY.to_owned(), json_bytes(&value)));
    }
    if opts.support {
        let layout = af_install::target::leader_of(&common)
            .map(|leader| af_install::kitjson::Layout::new(&leader, &common));
        let kit = match layout.as_ref().map(af_install::kitjson::read) {
            Some(af_install::kitjson::Installed::Present(record)) => {
                Some(kit_projection(&record.value))
            }
            _ => None,
        };
        let env = environment(&read.ledger.records, &files, kit.as_ref());
        generated.push(("support/environment.json".to_owned(), json_bytes(&env)));
        match &kit {
            Some(kit) => generated.push(("support/kit.json".to_owned(), json_bytes(kit))),
            None => {
                missing.insert("kit_record", "the installation record could not be read");
            }
        }
        missing.insert("doctor", "not in this kit");
        missing.insert("fsck", "not in this kit");
        missing.insert(
            "spool",
            "not exported: command argv is in the ledger (evidence.command, redacted at the hook)",
        );
    }
    for (path, bytes) in generated {
        if file_secret(&path, &bytes) {
            left.insert(path.clone(), omitted(&path, "secret_shaped", None));
        } else {
            members.insert(path, bytes);
        }
    }
    let mut total: u64 = members.values().map(|b| b.len() as u64).sum();
    for (path, found) in &files {
        let Some(plain) = listed(path) else {
            continue;
        };
        if !plain {
            left.insert(path.clone(), omitted(path, "staging", None));
            continue;
        }
        let bytes = match found {
            Found::File(bytes) => bytes,
            Found::Symlink => {
                left.insert(path.clone(), omitted(path, "symlink", None));
                continue;
            }
            Found::NotRegular => {
                left.insert(path.clone(), omitted(path, "not_regular", None));
                continue;
            }
            Found::TooDeep => {
                left.insert(path.clone(), omitted(path, "too_deep", None));
                continue;
            }
            Found::TooLarge(size) => {
                let mut entry = omitted(path, "size_cap", None);
                entry["bytes"] = json!(size);
                left.insert(path.clone(), entry);
                continue;
            }
            Found::BadName => continue,
        };
        let top = path.split('/').next().unwrap_or("");
        if file_secret(path, bytes) {
            left.insert(path.clone(), omitted(path, "secret_shaped", None));
        } else if redact && FREE_TEXT_SUBDIRS.contains(&top) {
            left.insert(path.clone(), omitted(path, "free_text", Some(bytes)));
        } else if split_path(path).is_none() {
            left.insert(path.clone(), omitted(path, "path_too_long", Some(bytes)));
        } else if total + bytes.len() as u64 > TOTAL_MAX {
            left.insert(path.clone(), omitted(path, "size_cap", Some(bytes)));
        } else {
            total += bytes.len() as u64;
            members.insert(path.clone(), bytes.clone());
        }
    }

    let items: Vec<Value> = members
        .iter()
        .map(|(path, bytes)| json!({"path": path, "sha256": sha256_hex(bytes), "bytes": bytes.len()}))
        .collect();
    let missing: Vec<Value> = missing
        .iter()
        .map(|(item, reason)| json!({"item": item, "reason": reason}))
        .collect();
    let manifest = json!({
        "format": FORMAT,
        "version": 1,
        "run": run,
        "kit_version": VERSION,
        "mode": {"redact_identity": true, "redact_free_text": redact, "support": opts.support},
        "ledger": {
            "state": state,
            "records": read.ledger.records.len(),
            "sha256": sha256_hex(&ledger),
            "bytes": ledger.len(),
            "ended": ended,
            "error_line": error_line,
            "dropped_lines": copy.dropped,
        },
        "chain_root": read.ledger.tail_hash(),
        "redacted": changed,
        "chain_verified": !changed && state == "valid",
        "replay": {
            "replayable": replayable,
            "verdict": report.verdict,
            "records": report.records,
            "decisions_sha256": decisions,
            "llm_reproducible": false,
        },
        "items": items,
        "omitted": left.values().collect::<Vec<_>>(),
        "missing": missing,
        "redactions": {"free_text": copy.free_text, "identity": copy.identity},
    });
    let mut ordered = vec![(MANIFEST.to_owned(), json_bytes(&manifest))];
    let count = members.len();
    ordered.extend(members);
    let archive = ustar(&ordered);
    write_out(&out, &archive)?;
    Ok((
        line(&json!({
            "run": run,
            "out": opts.out,
            "sha256": sha256_hex(&archive),
            "bytes": archive.len(),
            "items": count,
            "omitted": left.len(),
            "redacted": changed,
            "replayable": replayable,
        })),
        0,
    ))
}

// --- af replay --export -----------------------------------------------------------------------

fn read_archive(path: &str) -> Result<Vec<u8>, (String, u8)> {
    let fail = |why: String| Err((format!("--export {path}: {why}"), 2));
    let file = match af_install::fsutil::open_nofollow(Path::new(path)) {
        Ok(file) => file,
        Err(e) => return fail(e.to_string()),
    };
    match file.metadata() {
        Ok(m) if m.is_file() && m.len() <= ARCHIVE_READ_MAX => {}
        Ok(m) if m.is_file() => return fail(format!("larger than {ARCHIVE_READ_MAX} bytes")),
        _ => return fail("not a regular file".to_owned()),
    }
    let mut bytes = Vec::new();
    if let Err(e) = file.take(ARCHIVE_READ_MAX + 1).read_to_end(&mut bytes) {
        return fail(e.to_string());
    }
    Ok(bytes)
}

/// `af replay --export <file>`: check the archive against its manifest and
/// replay its ledger (§32.x `af replay`와의 관계). Writes nothing.
pub(crate) fn replay_export(path: &str) -> Outcome {
    let bytes = read_archive(path)?;
    let bad = |why: String| (format!("--export {path}: {why}"), 2);
    let members: BTreeMap<String, Vec<u8>> = untar(&bytes).map_err(bad)?.into_iter().collect();
    let manifest: Value = members
        .get(MANIFEST)
        .and_then(|m| serde_json::from_slice(m).ok())
        .ok_or_else(|| bad("no readable manifest.json".to_owned()))?;
    if manifest["format"] != FORMAT || manifest["version"] != 1 {
        return Err(bad("not an af export (format/version)".to_owned()));
    }
    let items = manifest["items"]
        .as_array()
        .ok_or_else(|| bad("manifest.json has no items".to_owned()))?;
    let mut listed = BTreeSet::new();
    for item in items {
        let name = item["path"].as_str().unwrap_or("");
        let data = members
            .get(name)
            .ok_or_else(|| bad(format!("member {name} of the manifest is missing")))?;
        if item["sha256"].as_str() != Some(sha256_hex(data).as_str())
            || item["bytes"].as_u64() != Some(data.len() as u64)
        {
            return Err(bad(format!("member {name} does not match the manifest")));
        }
        listed.insert(name.to_owned());
    }
    if let Some(extra) = members
        .keys()
        .find(|k| k.as_str() != MANIFEST && !listed.contains(k.as_str()))
    {
        return Err(bad(format!("member {extra} is not in the manifest")));
    }
    let run = manifest["run"]
        .as_str()
        .filter(|r| crate::is_uuidv7(r))
        .ok_or_else(|| bad("manifest.json names no run".to_owned()))?;
    let expected = manifest["replay"]["decisions_sha256"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    if manifest["replay"]["replayable"] != true {
        let reason = if manifest["redacted"] == true {
            "redacted"
        } else {
            "ledger_not_replayable"
        };
        return Ok((
            line(
                &json!({"run": run, "verdict": "unverifiable", "reason": reason,
                         "decisions_sha256": expected}),
            ),
            2,
        ));
    }
    let ledger = members
        .get(LEDGER)
        .ok_or_else(|| bad(format!("no {LEDGER} member")))?;
    let report = af_core::replay(ledger, run, VERSION);
    let digest = af_core::decisions_digest(&report);
    let mut matches = digest == expected;
    if let Some(recorded) = members.get(REPLAY) {
        let recorded: Value =
            serde_json::from_slice(recorded).map_err(|_| bad(format!("{REPLAY} is not JSON")))?;
        matches &= recorded["decisions_sha256"].as_str() == Some(digest.as_str());
    }
    let code = match report.verdict {
        af_core::Verdict::Unverifiable => 2,
        af_core::Verdict::Reproduced if matches => 0,
        _ => 1,
    };
    let mut value = serde_json::to_value(&report).expect("a report serialises");
    value["decisions_sha256"] = json!(digest);
    value["export_match"] = json!(matches);
    Ok((line(&value), code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ustar_round_trips_and_long_paths_use_the_prefix() {
        let long = format!("render/{}/{}", "d".repeat(90), "f".repeat(90));
        let members = vec![
            ("manifest.json".to_owned(), b"{}\n".to_vec()),
            (long.clone(), vec![7u8; 1000]),
        ];
        let bytes = ustar(&members);
        assert_eq!(bytes.len() % RECORD, 0);
        assert_eq!(untar(&bytes).unwrap(), members);
        assert!(split_path(&format!("{}/{}", "p".repeat(200), "n")).is_none());
        let mut broken = bytes.clone();
        broken[10] ^= 1;
        assert!(untar(&broken).is_err());
    }

    #[test]
    fn listed_names_are_plain_and_never_secret_shaped() {
        assert_eq!(listed("render/i3-1.md"), Some(true));
        assert_eq!(listed("render/.i3-1.md.tmp-12"), Some(false));
        assert_eq!(listed("render/a b"), None);
        assert_eq!(
            listed("render/ghp_abcdefghijklmnopqrstuvwxyz0123456789"),
            None
        );
    }
}
