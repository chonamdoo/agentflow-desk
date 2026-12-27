use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use af_desk_db::DeskDb;
use af_desk_db::migrate::DbError;
use af_desk_db::write_bots::{is_sensitive_watch_path, validate_watch_target};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;

const MAX_WATCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WATCH_GIT_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_WATCH_DIR_ENTRIES: usize = 256;

struct PendingWatchPoll {
    watch_id: String,
    prev_digest: Option<String>,
    target: Value,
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
    let resolved =
        fs::canonicalize(&joined).map_err(|err| format!("canonicalize failed: {err}"))?;
    if !resolved.starts_with(repo_root) {
        return Err("watch path escapes project root".to_string());
    }
    let target_meta = if meta.file_type().is_symlink() {
        fs::metadata(&resolved).map_err(|err| format!("target stat failed: {err}"))?
    } else {
        meta
    };
    if target_meta.is_dir() {
        return hash_directory_metadata(&resolved, rel_path, hasher);
    }
    if !target_meta.is_file() {
        return Err("watch path is not a regular file".to_string());
    }
    let len = target_meta.len();
    if len > MAX_WATCH_FILE_BYTES {
        hasher.update(b"LARGE\0");
        hasher.update(rel_path.as_bytes());
        hasher.update(len.to_le_bytes());
        let mtime_ms = target_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_millis());
        hasher.update(mtime_ms.to_le_bytes());
        return Ok(());
    }
    let mut file = fs::File::open(&resolved).map_err(|err| format!("open failed: {err}"))?;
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

fn hash_directory_metadata(dir: &Path, prefix: &str, hasher: &mut Sha256) -> Result<(), String> {
    let mut entries = Vec::new();
    let rd = fs::read_dir(dir).map_err(|err| format!("read_dir failed: {err}"))?;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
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

fn run_git_read_only(repo_root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = crate::git_env::git_std_command()
        .current_dir(repo_root)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .map_err(|err| format!("git command failed: {err}"))?;
    let mut data = Vec::with_capacity(out.stdout.len().min(MAX_WATCH_GIT_OUTPUT_BYTES) + 16);
    data.extend_from_slice(&out.status.code().unwrap_or(-1).to_le_bytes());
    let take = out.stdout.len().min(MAX_WATCH_GIT_OUTPUT_BYTES);
    data.extend_from_slice(&out.stdout[..take]);
    Ok(data)
}

fn compute_watch_digest(repo_root: &Path, target: &Value) -> Result<String, String> {
    let canon_root =
        fs::canonicalize(repo_root).map_err(|err| format!("project path unavailable: {err}"))?;
    let mut hasher = Sha256::new();
    let kind = target.get("kind").and_then(Value::as_str).unwrap_or("repo");
    if kind == "file" {
        let rel = target
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing file path".to_string())?;
        hash_contained_file(&canon_root, rel, &mut hasher)?;
        return Ok(hex_sha256(hasher));
    }
    if let Some(paths) = target.get("paths").and_then(Value::as_array)
        && !paths.is_empty()
    {
        let mut sorted: Vec<&str> = paths.iter().filter_map(Value::as_str).collect();
        sorted.sort_unstable();
        for rel in sorted {
            hash_contained_file(&canon_root, rel, &mut hasher)?;
        }
        return Ok(hex_sha256(hasher));
    }
    if canon_root.join(".git").exists() {
        let head = run_git_read_only(&canon_root, &["rev-parse", "HEAD"])?;
        let status = run_git_read_only(
            &canon_root,
            &["status", "--porcelain=v1", "--untracked-files=normal"],
        )?;
        hasher.update(b"GIT\0");
        hasher.update(&head);
        hasher.update(b"\0");
        hasher.update(&status);
        return Ok(hex_sha256(hasher));
    }
    hash_directory_metadata(&canon_root, "", &mut hasher)?;
    Ok(hex_sha256(hasher))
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
    let pending = run_db(&db_list, move |d| {
        if is_estop_active(d) {
            return Ok(Vec::new());
        }
        let cursors = d.list_bot_watch_cursors(None)?;
        let mut out = Vec::new();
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
            let prev_digest = cur
                .get("lastDigestSha256")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            out.push(PendingWatchPoll {
                watch_id: watch_id.to_string(),
                prev_digest,
                target: raw_target.clone(),
            });
        }
        Ok(out)
    })
    .await?;

    if pending.is_empty() {
        return Ok(0);
    }

    let db_apply = Arc::clone(db);
    let changed = run_db(&db_apply, move |d| {
        let mut changed_count = 0usize;
        for item in pending {
            if is_estop_active(d) {
                break;
            }
            let Ok(target) = validate_watch_target(&item.target) else {
                let _ = d.record_bot_watch_poll_error(&item.watch_id, now_ms);
                continue;
            };
            let Some(pid) = target.get("projectId").and_then(Value::as_str) else {
                let _ = d.record_bot_watch_poll_error(&item.watch_id, now_ms);
                continue;
            };
            let Ok(project) = d.get_project(pid) else {
                let _ = d.record_bot_watch_poll_error(&item.watch_id, now_ms);
                continue;
            };
            if project.archived_at.is_some() {
                continue;
            }
            match compute_watch_digest(Path::new(&project.path), &target) {
                Ok(digest) => match d.record_bot_watch_poll_success(
                    &item.watch_id,
                    item.prev_digest.as_deref(),
                    &digest,
                    now_ms,
                ) {
                    Ok(true) => changed_count += 1,
                    Ok(false) => {}
                    Err(_) => {
                        let _ = d.record_bot_watch_poll_error(&item.watch_id, now_ms);
                    }
                },
                Err(_) => {
                    let _ = d.record_bot_watch_poll_error(&item.watch_id, now_ms);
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
