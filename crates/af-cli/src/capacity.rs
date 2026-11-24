use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_install::state_root::{Env, state_root};
use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, open, openat, renameat, unlinkat};
use serde_json::{Map, Value, json};

use crate::Outcome;
use crate::control::{DEFAULT_LOCK_SECS, HolderKillPolicy, LockError, TimedLock};
use crate::principal::{self, ScopeClass};

pub const DEFAULT_MAX_LIVE_RUNS: u64 = 2;
const GLOBAL_CONTROL_LEDGER: &str = "control.jsonl";
const GLOBAL_CONTROL_LOCK: &str = "control.lock";
const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSetOpts {
    pub target: Option<String>,
    pub max_live_runs: u64,
}

pub fn valid_project_id(id: &str) -> bool {
    id.len() == 12
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn project_id_for_common(common: &Path) -> io::Result<String> {
    let canonical = fs::canonicalize(common)?;
    let hash = af_core::ledger::sha256_hex(canonical.to_string_lossy().as_bytes());
    Ok(hash[..12].to_owned())
}

pub fn resolve_effective_state_root(common: &Path) -> Result<PathBuf, (String, u8)> {
    let pin_path = common.join("agent-flow").join("project.json");
    if let Ok(bytes) = fs::read(&pin_path)
        && let Ok(val) = serde_json::from_slice::<Value>(&bytes)
        && let Some(raw) = val.get("state_root").and_then(Value::as_str)
        && !raw.is_empty()
    {
        let pinned = PathBuf::from(raw);
        if pinned.is_absolute() {
            return Ok(pinned);
        }
    }
    let env = Env::from_process();
    state_root(&env).map_err(|e| (format!("state_root: {e}"), 1))
}

pub fn parse_project(args: &[&str]) -> Option<ProjectSetOpts> {
    let ["set", rest @ ..] = args else {
        return None;
    };
    let mut target: Option<String> = None;
    let mut max_live_runs: Option<u64> = None;
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == "--max-live-runs" {
            let raw = rest.get(i + 1)?;
            if max_live_runs.is_some() {
                return None;
            }
            max_live_runs = Some(raw.parse::<u64>().ok()?);
            i += 2;
        } else if let Some(raw) = rest[i].strip_prefix("--max-live-runs=") {
            if max_live_runs.is_some() {
                return None;
            }
            max_live_runs = Some(raw.parse::<u64>().ok()?);
            i += 1;
        } else if rest[i].starts_with('-') || target.is_some() || rest[i].is_empty() {
            return None;
        } else {
            target = Some(rest[i].to_owned());
            i += 1;
        }
    }
    Some(ProjectSetOpts {
        target,
        max_live_runs: max_live_runs?,
    })
}

struct GlobalLedgerScan {
    raw: Vec<u8>,
    last_seq: u64,
    last_hash: String,
    max_live_runs: std::collections::BTreeMap<String, u64>,
}

fn read_global_control_bytes(state_root: &Path) -> Result<Option<Vec<u8>>, String> {
    let dir_fd = match open(
        state_root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(format!("global control dir {}: {e}", state_root.display())),
    };
    let fd = match openat(
        &dir_fd,
        GLOBAL_CONTROL_LEDGER,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => {
            return Err("global control.jsonl is a symlink".to_owned());
        }
        Err(e) => return Err(format!("global control.jsonl open: {e}")),
    };
    let st = fstat(&fd).map_err(|e| format!("global control.jsonl stat: {e}"))?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err("global control.jsonl is not a regular file".to_owned());
    }
    let mut buf = Vec::new();
    File::from(fd)
        .read_to_end(&mut buf)
        .map_err(|e| format!("global control.jsonl read: {e}"))?;
    Ok(Some(buf))
}

fn parse_global_control(bytes: &[u8]) -> Result<GlobalLedgerScan, String> {
    if bytes.is_empty() {
        return Err("global control.jsonl is empty".to_owned());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|e| format!("global control.jsonl invalid utf-8: {e}"))?;
    let mut expected_seq = 1u64;
    let mut expected_prev = GENESIS_PREV.to_owned();
    let mut max_live_runs = std::collections::BTreeMap::new();

    for (idx, raw_line) in text.split('\n').enumerate() {
        if raw_line.is_empty() {
            if idx + 1 == text.split('\n').count() {
                break;
            }
            return Err(format!("global control.jsonl line {}: empty line", idx + 1));
        }
        let lineno = idx + 1;
        let val: Value = serde_json::from_str(raw_line)
            .map_err(|e| format!("global control.jsonl line {lineno}: invalid json: {e}"))?;
        let obj = val
            .as_object()
            .ok_or_else(|| format!("global control.jsonl line {lineno}: not an object"))?;
        let seq = obj
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing seq"))?;
        if seq != expected_seq {
            return Err(format!(
                "global control.jsonl line {lineno}: expected seq {expected_seq}, got {seq}"
            ));
        }
        let prev = obj
            .get("prev_hash")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing prev_hash"))?;
        if prev != expected_prev {
            return Err(format!(
                "global control.jsonl line {lineno}: prev_hash mismatch"
            ));
        }
        let hash = obj
            .get("hash")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing hash"))?;
        let mut unsealed = obj.clone();
        unsealed.remove("hash");
        let computed =
            af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(unsealed)));
        if hash != computed {
            return Err(format!("global control.jsonl line {lineno}: hash mismatch"));
        }
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing type"))?;
        let payload = obj
            .get("payload")
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing payload"))?;
        if lineno == 1 {
            if kind != "control.created" {
                return Err(
                    "global control.jsonl line 1: first record must be control.created".to_owned(),
                );
            }
            let schema = payload.get("schema").and_then(Value::as_u64).unwrap_or(0);
            let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("");
            if schema != 1 || scope != "global" {
                return Err(format!(
                    "global control.jsonl line 1: invalid control.created ({schema}, {scope:?})"
                ));
            }
        } else if kind == "project.config" {
            let id = payload
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| valid_project_id(s))
                .ok_or_else(|| {
                    format!("global control.jsonl line {lineno}: project.config invalid id")
                })?;
            if let Some(limit) = payload.get("max_live_runs").and_then(Value::as_u64) {
                max_live_runs.insert(id.to_owned(), limit);
            }
        }
        expected_seq += 1;
        expected_prev = hash.to_owned();
    }

    Ok(GlobalLedgerScan {
        raw: bytes.to_vec(),
        last_seq: expected_seq - 1,
        last_hash: expected_prev,
        max_live_runs,
    })
}

pub fn read_project_max_live_runs(state_root: &Path, project_id: &str) -> Result<u64, String> {
    let Some(bytes) = read_global_control_bytes(state_root)? else {
        return Ok(DEFAULT_MAX_LIVE_RUNS);
    };
    let scan = parse_global_control(&bytes)?;
    Ok(scan
        .max_live_runs
        .get(project_id)
        .copied()
        .unwrap_or(DEFAULT_MAX_LIVE_RUNS))
}

fn seal_global_line(seq: u64, prev_hash: &str, kind: &str, payload: Value) -> (Vec<u8>, String) {
    let mut obj = Map::new();
    obj.insert("seq".into(), json!(seq));
    obj.insert("ts".into(), json!(crate::seams::record_ts()));
    obj.insert("type".into(), json!(kind));
    obj.insert("prev_hash".into(), json!(prev_hash));
    obj.insert("payload".into(), payload);
    let hash =
        af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(obj.clone())));
    obj.insert("hash".into(), json!(hash));
    let mut line = af_core::ledger::canonical(&Value::Object(obj));
    line.push(b'\n');
    (line, hash)
}

fn open_dir_fd_create(path: &Path) -> io::Result<OwnedFd> {
    fs::create_dir_all(path)?;
    open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(Into::into)
}

fn write_atomic_in_dir(dir_fd: &OwnedFd, target: &str, data: &[u8]) -> io::Result<()> {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{target}.tmp.{}.{seq}", std::process::id());
    let fd = openat(
        dir_fd,
        &tmp_name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let mut file = File::from(fd);
    if let Err(err) = file
        .write_all(data)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            renameat(dir_fd, &tmp_name, dir_fd, target).map_err(io::Error::from)
        })
    {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
        return Err(err);
    }
    fsync(dir_fd)?;
    Ok(())
}

pub fn write_project_max_live_runs(
    state_root: &Path,
    project_id: &str,
    max_live_runs: u64,
) -> Result<(), (String, u8)> {
    if !valid_project_id(project_id) {
        return Err((format!("invalid project id: {project_id:?}"), 2));
    }
    fs::create_dir_all(state_root).map_err(|e| (format!("state_root dir: {e}"), 1))?;
    let _lock = TimedLock::acquire(
        &state_root.join(GLOBAL_CONTROL_LOCK),
        "project-set",
        Duration::from_secs(DEFAULT_LOCK_SECS),
        HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        LockError::Busy(msg) => (format!("busy: {msg}"), 3),
        LockError::Io(ioe) => (format!("global control.lock: {ioe}"), 1),
    })?;

    let existing = read_global_control_bytes(state_root).map_err(|e| (e, 1))?;
    let (mut out, next_seq, prev_hash) = match existing {
        Some(bytes) => {
            let scan = parse_global_control(&bytes).map_err(|e| (e, 1))?;
            (scan.raw, scan.last_seq + 1, scan.last_hash)
        }
        None => {
            let (genesis, hash) = seal_global_line(
                1,
                GENESIS_PREV,
                "control.created",
                json!({"schema": 1, "scope": "global"}),
            );
            (genesis, 2, hash)
        }
    };
    let (rec_line, _) = seal_global_line(
        next_seq,
        &prev_hash,
        "project.config",
        json!({
            "id": project_id,
            "max_live_runs": max_live_runs,
        }),
    );
    out.extend_from_slice(&rec_line);

    let dir_fd =
        open_dir_fd_create(state_root).map_err(|e| (format!("global control dir: {e}"), 1))?;
    write_atomic_in_dir(&dir_fd, GLOBAL_CONTROL_LEDGER, &out)
        .map_err(|e| (format!("global control.jsonl write: {e}"), 1))
}

fn enforce_project_set_caller(
    scope: ScopeClass,
    detail: Option<String>,
    principal: impl FnOnce() -> principal::Principal,
) -> Result<(), (String, u8)> {
    match scope {
        ScopeClass::Outside => {}
        ScopeClass::RoleScope => {
            return Err((
                "forbidden_role: project set is forbidden inside a role scope".to_owned(),
                2,
            ));
        }
        ScopeClass::WorkerLeaf | ScopeClass::ControlOrTaskLeaf | ScopeClass::StartScope => {
            return Err((
                "forbidden_in_leaf: project set is forbidden inside an execution scope".to_owned(),
                2,
            ));
        }
        ScopeClass::Error => {
            let reason = detail.unwrap_or_else(|| "failed to inspect cgroup scope".to_owned());
            return Err((format!("forbidden_in_leaf: {reason}"), 2));
        }
    }
    if principal() != principal::Principal::Human {
        return Err((
            "project set requires a human principal (terminal or AF_HUMAN_SURFACE=1)".to_owned(),
            2,
        ));
    }
    Ok(())
}

fn check_project_set_caller(common: Option<&Path>) -> Result<(), (String, u8)> {
    let (cls, detail) = principal::classify_scope_detail(common, None);
    enforce_project_set_caller(cls, detail, || principal::derive_scoped(common, None))
}

pub fn run_project_set(opts: &ProjectSetOpts) -> Outcome {
    let cwd_common = crate::cwd().ok().and_then(|c| af_git::common_dir(&c).ok());
    check_project_set_caller(cwd_common.as_deref())?;
    let (state, id) = match opts.target.as_deref() {
        Some(raw) if valid_project_id(raw) && !Path::new(raw).exists() => {
            let env = Env::from_process();
            let sr = state_root(&env).map_err(|e| (format!("state_root: {e}"), 1))?;
            (sr, raw.to_owned())
        }
        Some(raw) => {
            let path = PathBuf::from(raw);
            let common = af_git::common_dir(&path)
                .map_err(|_| (format!("project set: not a git repository: {raw}"), 2))?;
            check_project_set_caller(Some(&common))?;
            let sr = resolve_effective_state_root(&common)?;
            let id = project_id_for_common(&common)
                .map_err(|e| (format!("project set: project id: {e}"), 1))?;
            (sr, id)
        }
        None => {
            let cwd = crate::cwd()?;
            let common = af_git::common_dir(&cwd)
                .map_err(|_| ("project set: not inside a git repository".to_owned(), 2))?;
            check_project_set_caller(Some(&common))?;
            let sr = resolve_effective_state_root(&common)?;
            let id = project_id_for_common(&common)
                .map_err(|e| (format!("project set: project id: {e}"), 1))?;
            (sr, id)
        }
    };
    write_project_max_live_runs(&state, &id, opts.max_live_runs)?;
    let out = json!({
        "project": id,
        "max_live_runs": opts.max_live_runs,
    });
    Ok((crate::line(&out), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_project_set_accepts_optional_target_and_flag_forms() {
        assert_eq!(
            parse_project(&["set", "--max-live-runs", "0"]),
            Some(ProjectSetOpts {
                target: None,
                max_live_runs: 0,
            })
        );
        assert_eq!(
            parse_project(&["set", "deadbeef0123", "--max-live-runs=4"]),
            Some(ProjectSetOpts {
                target: Some("deadbeef0123".to_owned()),
                max_live_runs: 4,
            })
        );
        assert_eq!(
            parse_project(&["set", "--max-live-runs", "3", "/tmp/repo"]),
            Some(ProjectSetOpts {
                target: Some("/tmp/repo".to_owned()),
                max_live_runs: 3,
            })
        );
        assert_eq!(parse_project(&["set"]), None);
        assert_eq!(parse_project(&["set", "--max-live-runs", "-1"]), None);
        assert_eq!(parse_project(&["list"]), None);
    }

    #[test]
    fn global_project_config_defaults_to_two_roundtrips_and_rejects_corruption() {
        let tmp = std::env::temp_dir().join(format!(
            "af-k14-capacity-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let pid = "0123456789ab";
        assert_eq!(read_project_max_live_runs(&tmp, pid).unwrap(), 2);

        write_project_max_live_runs(&tmp, pid, 1).unwrap();
        assert_eq!(read_project_max_live_runs(&tmp, pid).unwrap(), 1);

        write_project_max_live_runs(&tmp, pid, 0).unwrap();
        assert_eq!(read_project_max_live_runs(&tmp, pid).unwrap(), 0);
        assert_eq!(read_project_max_live_runs(&tmp, "fedcba987654").unwrap(), 2);

        let ledger = tmp.join(GLOBAL_CONTROL_LEDGER);
        let tampered = fs::read_to_string(&ledger).unwrap().replace(":0}", ":9}");
        fs::write(&ledger, tampered).unwrap();
        assert!(read_project_max_live_runs(&tmp, pid).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn enforce_project_set_caller_enforces_scope_and_human_principal() {
        assert!(
            enforce_project_set_caller(ScopeClass::Outside, None, || principal::Principal::Human)
                .is_ok()
        );
        let (_, code) =
            enforce_project_set_caller(ScopeClass::Outside, None, || principal::Principal::Ci)
                .unwrap_err();
        assert_eq!(code, 2);
        let (msg, code) =
            enforce_project_set_caller(ScopeClass::RoleScope, None, || principal::Principal::Human)
                .unwrap_err();
        assert_eq!(code, 2);
        assert!(msg.starts_with("forbidden_role:"));
        let (msg, code) = enforce_project_set_caller(ScopeClass::WorkerLeaf, None, || {
            principal::Principal::Human
        })
        .unwrap_err();
        assert_eq!(code, 2);
        assert!(msg.starts_with("forbidden_in_leaf:"));
        let (msg, code) =
            enforce_project_set_caller(ScopeClass::Error, None, || principal::Principal::Human)
                .unwrap_err();
        assert_eq!(code, 2);
        assert!(msg.starts_with("forbidden_in_leaf:"));
    }
}
