use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::migrate::DbError;
use af_desk_db::write_bots::{is_sensitive_watch_path, validate_watch_target};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;

const MAX_WATCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WATCH_GIT_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_WATCH_DIR_ENTRIES: usize = 256;
const WATCH_GIT_TIMEOUT: Duration = Duration::from_secs(5);

struct PendingWatchPoll {
    watch_id: String,
    prev_digest: Option<String>,
    target: Value,
    project_path: String,
}

fn hex_sha256(hasher: Sha256) -> String {
    let bytes = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn rel_path_string(repo_root: &Path, full_path: &Path) -> Result<String, String> {
    let rel = full_path
        .strip_prefix(repo_root)
        .map_err(|_| "watch path escapes project root".to_string())?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    Ok(parts.join("/"))
}

fn open_no_follow(path: &Path) -> Result<fs::File, std::io::Error> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

fn hash_contained_file(
    repo_root: &Path,
    rel_path: &str,
    hasher: &mut Sha256,
) -> Result<(), String> {
    if is_sensitive_watch_path(rel_path) {
        return Err("sensitive path rejected".to_string());
    }
    let joined = repo_root.join(rel_path);
    let meta = match fs::symlink_metadata(&joined) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            hasher.update(b"MISSING\0");
            hasher.update(rel_path.as_bytes());
            hasher.update(b"\0");
            return Ok(());
        }
        Err(err) => return Err(format!("stat failed: {err}")),
    };
    if meta.file_type().is_symlink() {
        return Err("symlink watch target rejected".to_string());
    }
    let resolved =
        fs::canonicalize(&joined).map_err(|err| format!("canonicalize failed: {err}"))?;
    let resolved_rel = rel_path_string(repo_root, &resolved)?;
    if is_sensitive_watch_path(&resolved_rel) {
        return Err("sensitive resolved path rejected".to_string());
    }
    if meta.is_dir() {
        return hash_directory_metadata(repo_root, &resolved, rel_path, hasher);
    }
    if !meta.is_file() {
        return Err("watch path is not a regular file".to_string());
    }
    let mut file = open_no_follow(&resolved).map_err(|err| format!("open failed: {err}"))?;
    let opened_meta = file
        .metadata()
        .map_err(|err| format!("fstat failed: {err}"))?;
    if !opened_meta.is_file() {
        return Err("opened watch target is not a regular file".to_string());
    }
    let len = opened_meta.len();
    if len > MAX_WATCH_FILE_BYTES {
        hasher.update(b"LARGE\0");
        hasher.update(rel_path.as_bytes());
        hasher.update(len.to_le_bytes());
        let mtime_ms = opened_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_millis());
        hasher.update(mtime_ms.to_le_bytes());
        return Ok(());
    }
    let mut buf = [0u8; 8192];
    let mut read_total = 0u64;
    hasher.update(b"FILE\0");
    hasher.update(rel_path.as_bytes());
    hasher.update(b"\0");
    hasher.update(len.to_le_bytes());
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|err| format!("read failed: {err}"))?;
        if n == 0 {
            break;
        }
        read_total = read_total.saturating_add(n as u64);
        if read_total > MAX_WATCH_FILE_BYTES {
            return Err("file grew past watch limit".to_string());
        }
        hasher.update(&buf[..n]);
    }
    Ok(())
}

fn hash_directory_metadata(
    repo_root: &Path,
    dir: &Path,
    prefix: &str,
    hasher: &mut Sha256,
) -> Result<(), String> {
    let mut entries = Vec::new();
    let rd = fs::read_dir(dir).map_err(|err| format!("read_dir failed: {err}"))?;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let entry_path = entry.path();
        if let Ok(rel) = rel_path_string(repo_root, &entry_path)
            && is_sensitive_watch_path(&rel)
        {
            continue;
        }
        if is_sensitive_watch_path(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_millis());
        entries.push((name, meta.is_dir(), meta.len(), mtime_ms));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.truncate(MAX_WATCH_DIR_ENTRIES);
    hasher.update(b"DIR\0");
    hasher.update(prefix.as_bytes());
    hasher.update(b"\0");
    for (name, is_dir, len, mtime_ms) in entries {
        hasher.update(name.as_bytes());
        hasher.update([u8::from(is_dir)]);
        hasher.update(len.to_le_bytes());
        hasher.update(mtime_ms.to_le_bytes());
    }
    Ok(())
}

async fn run_git_read_only(repo_root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = tokio::process::Command::from(crate::git_env::git_std_command());
    cmd.current_dir(repo_root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("git spawn failed: {err}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "git stdout unavailable".to_string())?;
    let fut = async {
        let mut data = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let n = stdout
                .read(&mut buf)
                .await
                .map_err(|err| format!("git read failed: {err}"))?;
            if n == 0 {
                break;
            }
            if data.len().saturating_add(n) > MAX_WATCH_GIT_OUTPUT_BYTES {
                let _ = child.kill().await;
                return Err("git output exceeded watch limit".to_string());
            }
            data.extend_from_slice(&buf[..n]);
        }
        let status = child
            .wait()
            .await
            .map_err(|err| format!("git wait failed: {err}"))?;
        if !status.success() {
            return Err(format!("git exited with status {:?}", status.code()));
        }
        Ok(data)
    };
    tokio::time::timeout(WATCH_GIT_TIMEOUT, fut)
        .await
        .map_err(|_| "git command timed out".to_string())?
}

async fn compute_watch_digest(repo_root: &Path, target: &Value) -> Result<String, String> {
    let canon_root =
        fs::canonicalize(repo_root).map_err(|err| format!("project path unavailable: {err}"))?;
    let kind = target.get("kind").and_then(Value::as_str).unwrap_or("repo");
    if kind == "file" {
        let rel = target
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing file path".to_string())?
            .to_string();
        let root_c = canon_root.clone();
        return tokio::task::spawn_blocking(move || {
            let mut hasher = Sha256::new();
            hash_contained_file(&root_c, &rel, &mut hasher)?;
            Ok(hex_sha256(hasher))
        })
        .await
        .map_err(|err| format!("watch hash join failed: {err}"))?;
    }
    if let Some(paths) = target.get("paths").and_then(Value::as_array)
        && !paths.is_empty()
    {
        let mut sorted: Vec<String> = paths
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect();
        sorted.sort();
        let root_c = canon_root.clone();
        return tokio::task::spawn_blocking(move || {
            let mut hasher = Sha256::new();
            for rel in sorted {
                hash_contained_file(&root_c, &rel, &mut hasher)?;
            }
            Ok(hex_sha256(hasher))
        })
        .await
        .map_err(|err| format!("watch hash join failed: {err}"))?;
    }
    if canon_root.join(".git").exists() {
        let head = run_git_read_only(&canon_root, &["rev-parse", "HEAD"]).await?;
        let status = run_git_read_only(
            &canon_root,
            &["status", "--porcelain=v1", "--untracked-files=normal"],
        )
        .await?;
        let mut hasher = Sha256::new();
        hasher.update(b"GIT\0");
        hasher.update(&head);
        hasher.update(b"\0");
        hasher.update(&status);
        return Ok(hex_sha256(hasher));
    }
    let root_c = canon_root.clone();
    tokio::task::spawn_blocking(move || {
        let mut hasher = Sha256::new();
        hash_directory_metadata(&root_c, &root_c, "", &mut hasher)?;
        Ok(hex_sha256(hasher))
    })
    .await
    .map_err(|err| format!("watch dir hash join failed: {err}"))?
}

fn is_estop_active(db: &DeskDb) -> bool {
    db.with_conn(af_desk_db::write_bots::is_estop_on_conn)
        .unwrap_or(true)
}

pub async fn poll_bot_watch_targets(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    now_ms: i64,
) -> Result<usize, DbError> {
    let db_list = Arc::clone(db);
    let (pending, bad_ids) = run_db(&db_list, move |d| {
        if is_estop_active(d) {
            return Ok((Vec::new(), Vec::new()));
        }
        let cursors = d.list_bot_watch_cursors(None)?;
        let mut out = Vec::new();
        let mut bad = Vec::new();
        for cur in cursors {
            if cur.get("watchDisabled").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(watch_id) = cur.get("watchId").and_then(Value::as_str) else {
                continue;
            };
            let Some(raw_target) = cur
                .pointer("/watermark/watchTarget")
                .filter(|v| v.is_object())
            else {
                continue;
            };
            let Ok(target) = validate_watch_target(raw_target) else {
                bad.push(watch_id.to_string());
                continue;
            };
            let Some(pid) = target.get("projectId").and_then(Value::as_str) else {
                bad.push(watch_id.to_string());
                continue;
            };
            let Ok(project) = d.get_project(pid) else {
                bad.push(watch_id.to_string());
                continue;
            };
            if project.archived_at.is_some() {
                continue;
            }
            let prev_digest = cur
                .get("lastDigestSha256")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            out.push(PendingWatchPoll {
                watch_id: watch_id.to_string(),
                prev_digest,
                target,
                project_path: project.path,
            });
        }
        Ok((out, bad))
    })
    .await?;

    if !bad_ids.is_empty() {
        let db_err = Arc::clone(db);
        let _ = run_db(&db_err, move |d| {
            for wid in bad_ids {
                let _ = d.record_bot_watch_poll_error(&wid, now_ms);
            }
            Ok(())
        })
        .await;
    }

    if pending.is_empty() {
        return Ok(0);
    }

    let mut results = Vec::with_capacity(pending.len());
    for item in pending {
        let digest = compute_watch_digest(Path::new(&item.project_path), &item.target).await;
        results.push((item.watch_id, item.prev_digest, digest));
    }

    let db_apply = Arc::clone(db);
    let changed = run_db(&db_apply, move |d| {
        if is_estop_active(d) {
            return Ok(0usize);
        }
        let mut changed_count = 0usize;
        for (watch_id, prev_digest, digest_res) in results {
            match digest_res {
                Ok(digest) => match d.record_bot_watch_poll_success(
                    &watch_id,
                    prev_digest.as_deref(),
                    &digest,
                    now_ms,
                ) {
                    Ok(true) => changed_count += 1,
                    Ok(false) => {}
                    Err(_) => {
                        let _ = d.record_bot_watch_poll_error(&watch_id, now_ms);
                    }
                },
                Err(_) => {
                    let _ = d.record_bot_watch_poll_error(&watch_id, now_ms);
                }
            }
        }
        Ok(changed_count)
    })
    .await?;

    if changed > 0 {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(changed)
}
