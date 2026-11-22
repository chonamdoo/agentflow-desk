use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, Mode, OFlags, fsync, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};

pub const PROJECT_JSON: &str = "project.json";
pub const GLOBAL_CONTROL_LEDGER: &str = "control.jsonl";
pub const GLOBAL_CONTROL_LOCK: &str = "control.lock";
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProjectJson {
    pub schema: u64,
    pub id: String,
    pub state_root: PathBuf,
}

#[derive(Clone, Debug)]
pub struct RegisteredProject {
    pub id: String,
    pub path: PathBuf,
}

pub fn project_id(common: &Path) -> io::Result<String> {
    let canonical = fs::canonicalize(common)?;
    let hash = af_core::ledger::sha256_hex(canonical.to_string_lossy().as_bytes());
    Ok(hash[..12].to_owned())
}

pub fn read_project_json(common: &Path) -> Option<ProjectJson> {
    let file = common.join("agent-flow").join(PROJECT_JSON);
    let bytes = fs::read(file).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn write_project_json(common: &Path, id: &str, state_root: &Path) -> io::Result<()> {
    let af_dir = common.join("agent-flow");
    fs::create_dir_all(&af_dir)?;
    let pj = ProjectJson {
        schema: 1,
        id: id.to_owned(),
        state_root: state_root.to_path_buf(),
    };
    let mut bytes = serde_json::to_vec_pretty(&pj).map_err(io::Error::other)?;
    bytes.push(b'\n');

    let pid = std::process::id();
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = af_dir.join(format!(".project.json.tmp-{pid}-{n}"));
    let mut f = File::create(&tmp_path)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp_path, af_dir.join(PROJECT_JSON))?;
    Ok(())
}

pub fn remove_project_json(common: &Path) -> io::Result<()> {
    let file = common.join("agent-flow").join(PROJECT_JSON);
    if file.exists() {
        fs::remove_file(file)?;
    }
    Ok(())
}

fn open_dir_fd(dir: &Path, create: bool) -> io::Result<OwnedFd> {
    if create {
        fs::create_dir_all(dir)?;
    }
    rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)
}

fn write_atomic(dir_fd: &OwnedFd, filename: &str, bytes: &[u8]) -> io::Result<()> {
    let pid = std::process::id();
    let (tmp_name, tmp_fd) = loop {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".{filename}.tmp-{pid}-{n}");
        match openat(
            dir_fd,
            &candidate,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => break (candidate, fd),
            Err(rustix::io::Errno::EXIST) => continue,
            Err(errno) => return Err(errno.into()),
        }
    };
    let write_res = (|| -> io::Result<()> {
        let mut f = File::from(tmp_fd);
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        renameat(dir_fd, &tmp_name, dir_fd, filename).map_err(io::Error::from)?;
        fsync(dir_fd).map_err(io::Error::from)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    }
    write_res
}

pub fn read_global_control(state_root: &Path) -> Result<Option<BTreeMap<String, RegisteredProject>>, (String, u8)> {
    let path = state_root.join(GLOBAL_CONTROL_LEDGER);
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| (format!("global control ledger: {e}"), 1))?;
    let mut projects: BTreeMap<String, RegisteredProject> = BTreeMap::new();
    for (idx, line) in bytes.split(|&b| b == b'\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let val: Value = serde_json::from_slice(line)
            .map_err(|e| (format!("global control ledger line {}: {e}", idx + 1), 1))?;
        let rec_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        let payload = val.get("payload");
        match rec_type {
            "project.added" => {
                if let Some(p) = payload {
                    let id = p.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
                    let path_str = p.get("path").and_then(Value::as_str).unwrap_or("");
                    if !id.is_empty() && !path_str.is_empty() {
                        projects.insert(
                            id.clone(),
                            RegisteredProject {
                                id,
                                path: PathBuf::from(path_str),
                            },
                        );
                    }
                }
            }
            "project.removed" => {
                if let Some(p) = payload {
                    let id = p.get("id").and_then(Value::as_str).unwrap_or("");
                    projects.remove(id);
                }
            }
            _ => {}
        }
    }
    Ok(Some(projects))
}

pub fn active_projects(state_root: &Path) -> Result<BTreeMap<String, RegisteredProject>, (String, u8)> {
    Ok(read_global_control(state_root)?.unwrap_or_default())
}

fn append_global_record(state_root: &Path, kind: &str, payload: Value) -> Result<(), (String, u8)> {
    let dir_fd = open_dir_fd(state_root, true).map_err(|e| (format!("state root dir: {e}"), 1))?;
    let path = state_root.join(GLOBAL_CONTROL_LEDGER);
    let mut out = Vec::new();
    let (next_seq, prev_hash) = if path.exists() {
        let existing = fs::read(&path).map_err(|e| (format!("global control ledger: {e}"), 1))?;
        out.extend_from_slice(&existing);
        if !out.is_empty() && !out.ends_with(b"\n") {
            out.push(b'\n');
        }
        let lines: Vec<&[u8]> = existing.split(|&b| b == b'\n').filter(|l| !l.is_empty()).collect();
        let last_val: Value = lines
            .last()
            .and_then(|l| serde_json::from_slice(l).ok())
            .unwrap_or(Value::Null);
        let seq = last_val.get("seq").and_then(Value::as_u64).unwrap_or(0) + 1;
        let h = last_val
            .get("hash")
            .and_then(Value::as_str)
            .unwrap_or("0000000000000000000000000000000000000000000000000000000000000000")
            .to_owned();
        (seq, h)
    } else {
        let ts = crate::now_rfc3339();
        let mut obj = serde_json::Map::new();
        obj.insert("seq".into(), json!(1));
        obj.insert("ts".into(), json!(ts));
        obj.insert("type".into(), json!("control.created"));
        obj.insert("prev_hash".into(), json!("0000000000000000000000000000000000000000000000000000000000000000"));
        obj.insert("payload".into(), json!({"schema": 1, "scope": "global"}));
        let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(obj.clone())));
        obj.insert("hash".into(), json!(hash));
        let mut genesis_line = af_core::ledger::canonical(&Value::Object(obj));
        genesis_line.push(b'\n');
        out.extend_from_slice(&genesis_line);
        (2, hash)
    };

    let ts = crate::now_rfc3339();
    let mut obj = serde_json::Map::new();
    obj.insert("seq".into(), json!(next_seq));
    obj.insert("ts".into(), json!(ts));
    obj.insert("type".into(), json!(kind));
    obj.insert("prev_hash".into(), json!(prev_hash));
    obj.insert("payload".into(), payload);
    let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(obj.clone())));
    obj.insert("hash".into(), json!(hash));
    let mut rec_line = af_core::ledger::canonical(&Value::Object(obj));
    rec_line.push(b'\n');
    out.extend_from_slice(&rec_line);

    write_atomic(&dir_fd, GLOBAL_CONTROL_LEDGER, &out)
        .map_err(|e| (format!("global control ledger write: {e}"), 1))?;
    Ok(())
}

fn acquire_global_lock(state_root: &Path) -> Result<TimedLock, (String, u8)> {
    let lock_path = state_root.join(GLOBAL_CONTROL_LOCK);
    TimedLock::acquire(
        &lock_path,
        "registry",
        std::time::Duration::from_secs(60),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("cannot acquire global control.lock: {e}"), 3))
}

pub fn project_add(path_arg: Option<&str>, rebind: bool) -> Outcome {
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let repo_dir = path_arg.map(PathBuf::from).unwrap_or(cwd);
    let common = af_git::common_dir(&repo_dir).map_err(|e| (format!("{e}"), 2))?;
    let id = project_id(&common).map_err(|e| (format!("project id: {e}"), 1))?;
    let abs_repo = fs::canonicalize(&repo_dir).unwrap_or(repo_dir);

    let env = af_install::state_root::Env::from_process();
    let sr = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("state root: {e}"), 78))?;

    let lock = acquire_global_lock(&sr)?;
    let projects = active_projects(&sr)?;

    if let Some(existing) = projects.get(&id) {
        if existing.path == abs_repo {
            drop(lock);
            let _ = write_project_json(&common, &id, &sr);
            let resp = json!({
                "project": {
                    "id": id,
                    "path": abs_repo.display().to_string(),
                },
                "added": false,
                "kit": {
                    "action": "current",
                    "version": crate::VERSION,
                    "capabilities": ["afdesk/1"],
                }
            });
            return Ok((crate::line(&resp), 0));
        } else if !rebind {
            drop(lock);
            return Err((
                format!(
                    "project_moved: project {} was registered at {} — run `af project add --rebind` to update",
                    id,
                    existing.path.display()
                ),
                2,
            ));
        }
    }

    append_global_record(
        &sr,
        "project.added",
        json!({
            "id": id,
            "path": abs_repo.display().to_string(),
            "by": "human",
        }),
    )?;
    drop(lock);

    write_project_json(&common, &id, &sr).map_err(|e| (format!("write project.json: {e}"), 1))?;

    let resp = json!({
        "project": {
            "id": id,
            "path": abs_repo.display().to_string(),
        },
        "added": true,
        "kit": {
            "action": "current",
            "version": crate::VERSION,
            "capabilities": ["afdesk/1"],
        }
    });
    Ok((crate::line(&resp), 0))
}

pub fn auto_register(common: &Path) -> io::Result<()> {
    if crate::seams::disabled("auto_register") {
        return Ok(());
    }
    let env = af_install::state_root::Env::from_process();
    let Ok(sr) = af_install::state_root::state_root(&env) else {
        return Ok(());
    };
    let Ok(id) = project_id(common) else {
        return Ok(());
    };
    let repo_root = af_install::target::leader_of(common).unwrap_or_else(|| common.to_path_buf());
    let abs_repo = fs::canonicalize(&repo_root).unwrap_or(repo_root);

    let Ok(lock) = acquire_global_lock(&sr) else {
        return Ok(());
    };
    let Ok(projects) = active_projects(&sr) else {
        return Ok(());
    };

    if !projects.contains_key(&id) {
        let _ = append_global_record(
            &sr,
            "project.added",
            json!({
                "id": id,
                "path": abs_repo.display().to_string(),
                "by": "human",
                "auto": true,
            }),
        );
    }
    drop(lock);

    let _ = write_project_json(common, &id, &sr);
    Ok(())
}

fn check_repo_busy(common: &Path) -> bool {
    let runs_dir = common.join("agent-flow").join("runs");
    if let Ok(entries) = fs::read_dir(&runs_dir) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                let run_id = entry.file_name().to_string_lossy().into_owned();
                let desired = control::run_desired(common, &run_id);
                if desired != "aborted" && desired != "done" {
                    return true;
                }
            }
        }
    }
    if let Ok(Some(ctl)) = control::read(common) {
        for req_id in &ctl.request_order {
            if let Some(req) = ctl.requests_by_id.get(req_id) {
                let has_genesis = control::ledger_exists(common, &req.run);
                let cancelled = ctl.cancelled_by_id.contains_key(req_id);
                if !has_genesis && !cancelled {
                    return true;
                }
            }
        }
    }
    false
}

pub fn project_remove(target: &str) -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let sr = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("state root: {e}"), 78))?;

    let lock = acquire_global_lock(&sr)?;
    let projects = active_projects(&sr)?;

    let found = projects.values().find(|p| {
        p.id == target
            || p.path == Path::new(target)
            || fs::canonicalize(&p.path).ok() == fs::canonicalize(target).ok()
    });

    let Some(proj) = found.cloned() else {
        drop(lock);
        return Err((format!("project_not_found: no project matching {target:?}"), 2));
    };

    let common = af_git::common_dir(&proj.path).map_err(|e| (format!("{e}"), 2))?;
    if check_repo_busy(&common) {
        drop(lock);
        return Err((
            format!("project_busy: project {} has unfinished runs or queued requests", proj.id),
            2,
        ));
    }

    append_global_record(
        &sr,
        "project.removed",
        json!({
            "id": proj.id,
            "path": proj.path.display().to_string(),
            "by": "human",
        }),
    )?;
    drop(lock);

    let _ = remove_project_json(&common);

    let resp = json!({
        "project": {
            "id": proj.id,
            "path": proj.path.display().to_string(),
        },
        "removed": true,
    });
    Ok((crate::line(&resp), 0))
}

pub fn project_list() -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let sr = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("state root: {e}"), 78))?;
    let projects = active_projects(&sr)?;

    let items: Vec<Value> = projects
        .values()
        .map(|p| {
            json!({
                "id": p.id,
                "path": p.path.display().to_string(),
                "kit": {
                    "version": crate::VERSION,
                    "capabilities": ["afdesk/1"],
                    "differs_from_machine": false,
                },
                "max_live_runs": 2,
            })
        })
        .collect();

    let resp = json!({ "projects": items });
    Ok((crate::line(&resp), 0))
}

pub fn check_state_root_pin(common: &Path, verb: &str) -> Result<Option<PathBuf>, (String, u8)> {
    if crate::seams::disabled("state_root_pin") {
        return Ok(None);
    }
    let Some(pj) = read_project_json(common) else {
        return Ok(None);
    };
    let env = af_install::state_root::Env::from_process();
    let Ok(active) = af_install::state_root::state_root(&env) else {
        return Ok(None);
    };

    let remembered_canon = fs::canonicalize(&pj.state_root).unwrap_or(pj.state_root.clone());
    let active_canon = fs::canonicalize(&active).unwrap_or(active.clone());

    if remembered_canon == active_canon {
        return Ok(None);
    }

    match verb {
        "abort" | "reconcile" | "pause" | "hold" | "cancel" | "status" | "doctor" => {
            Ok(Some(pj.state_root))
        }
        _ => Err((
            format!(
                "state_root_mismatch: registered state root ({}) differs from active state root ({}) — run `af project add --rebind` to update",
                pj.state_root.display(),
                active.display()
            ),
            78,
        )),
    }
}

pub fn resolve_project_target(target: &str) -> Result<PathBuf, (String, u8)> {
    let p = Path::new(target);
    if p.exists() {
        return fs::canonicalize(p).map_err(|e| (format!("project path {target}: {e}"), 2));
    }
    let env = af_install::state_root::Env::from_process();
    let Ok(sr) = af_install::state_root::state_root(&env) else {
        return Err((format!("cannot resolve state root to find project {target}"), 2));
    };
    let projects = active_projects(&sr)?;
    if let Some(proj) = projects.get(target) {
        return Ok(proj.path.clone());
    }
    for proj in projects.values() {
        if proj.path == p || proj.id.starts_with(target) {
            return Ok(proj.path.clone());
        }
    }
    Err((format!("project_not_found: no registered project matching {target:?}"), 2))
}
