use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use af_desk_db::derived_sessions::CheckpointRecord;
use af_desk_db::models::SessionRecord;
use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::auth::try_decode_uri_component;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::af_cli::attach_inbox::is_af_inbox_id;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::studios_workbench_factory::{
    is_safe_repo_rel_path, run_with_workspace_write_lease,
};
use crate::routes_wave0::json_response_opts;
use crate::session_runner::is_everyday_session_record;

const CHECKPOINT_ROOT: &str = "refs/codeden/checkpoints";

enum RouteErr {
    Json(StatusCode, &'static str, String),
    Raw(Box<Response<Full<Bytes>>>),
}

impl RouteErr {
    fn json(status: StatusCode, code: &'static str, msg: impl Into<String>) -> Self {
        Self::Json(status, code, msg.into())
    }

    fn db(err: DbError, ctx: &Batch3Context<'_>) -> Self {
        let b1 = ctx.as_batch1();
        Self::Raw(Box::new(db_error_response(err, &b1)))
    }

    fn into_response(self, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
        match self {
            Self::Json(status, code, msg) => ctx.err(status, code, &msg),
            Self::Raw(resp) => *resp,
        }
    }
}

struct TempIndexDir(PathBuf);

impl TempIndexDir {
    fn create(tag: &str) -> Result<Self, String> {
        let short: String = ref_component(tag).chars().take(24).collect();
        let path = std::env::temp_dir().join(format!("codeden-idx-{short}-{}", new_uuid()));
        fs::create_dir_all(&path).map_err(|e| format!("Failed to create temp index dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
        }
        Ok(Self(path))
    }

    fn index_file(&self) -> PathBuf {
        self.0.join("index")
    }
}

impl Drop for TempIndexDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn ref_component(session_id: &str) -> String {
    let cleaned: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    }
}

pub fn checkpoint_ref(session_id: &str, index: i64) -> String {
    format!("{CHECKPOINT_ROOT}/{}/{index}", ref_component(session_id))
}

pub(crate) fn is_af_run_session(session: &SessionRecord) -> bool {
    session
        .af_run
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || session
            .af_run_compat
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || is_af_inbox_id(&session.id)
}

fn configure_isolated_git_cmd(cmd: &mut Command, workdir: &Path) {
    crate::publish_credential::strip_publish_credential_env(cmd);
    cmd.current_dir(workdir)
        .stdin(Stdio::null())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
}

pub(crate) async fn run_isolated_git(
    workdir: &Path,
    args: &[&str],
) -> Result<std::process::Output, String> {
    let mut cmd = Command::new("git");
    configure_isolated_git_cmd(&mut cmd, workdir);
    cmd.args(args)
        .output()
        .await
        .map_err(|e| format!("Failed to spawn git: {e}"))
}

async fn run_isolated_git_env(
    workdir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> Result<std::process::Output, String> {
    let mut cmd = Command::new("git");
    configure_isolated_git_cmd(&mut cmd, workdir);
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    if let Some(input) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(input)
            .await
            .map_err(|e| format!("Failed to write git stdin: {e}"))?;
        drop(stdin);
    }
    child
        .wait_with_output()
        .await
        .map_err(|e| format!("Failed to wait for git: {e}"))
}

pub(crate) async fn git_top_level(workdir: &Path) -> Result<PathBuf, String> {
    let out = run_isolated_git(workdir, &["rev-parse", "--show-toplevel"]).await?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        return Err("Not a git repository".to_string());
    }
    Ok(PathBuf::from(raw))
}

async fn git_resolve_commit(workdir: &Path, rev: &str) -> Option<String> {
    let target = format!("{rev}^{{commit}}");
    let out = run_isolated_git(workdir, &["rev-parse", "--verify", "--quiet", &target])
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!sha.is_empty()).then_some(sha)
}

async fn snapshot_tree(top: &Path, session_id: &str) -> Result<String, String> {
    let tmp = TempIndexDir::create(session_id)?;
    let idx = tmp.index_file();
    let idx_s = idx.to_string_lossy().into_owned();
    let tmp_s = tmp.0.to_string_lossy().into_owned();
    let envs = [
        ("GIT_INDEX_FILE", idx_s.as_str()),
        ("TMPDIR", tmp_s.as_str()),
    ];
    let add = run_isolated_git_env(top, &["add", "-A", "--", "."], &envs, None).await?;
    if !add.status.success() {
        return Err(format!(
            "git add failed: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        ));
    }
    let write = run_isolated_git_env(top, &["write-tree"], &envs, None).await?;
    if !write.status.success() {
        return Err(format!(
            "git write-tree failed: {}",
            String::from_utf8_lossy(&write.stderr).trim()
        ));
    }
    let tree = String::from_utf8_lossy(&write.stdout).trim().to_string();
    if tree.is_empty() {
        return Err("git write-tree returned empty tree sha".to_string());
    }
    Ok(tree)
}

pub(crate) async fn capture_git_checkpoint_for_turn(
    db: &Arc<DeskDb>,
    realtime: &Arc<crate::event_hub::Batch4State>,
    session: &SessionRecord,
    workdir: &Path,
    turn_id: Option<&str>,
) -> Option<CheckpointRecord> {
    if is_everyday_session_record(session)
        || is_af_run_session(session)
        || !session.role.eq_ignore_ascii_case("agent")
    {
        return None;
    }
    let top = git_top_level(workdir).await.ok()?;
    let sid = session.id.clone();
    let db_idx = Arc::clone(db);
    let index = tokio::task::spawn_blocking(move || db_idx.next_checkpoint_index(&sid))
        .await
        .ok()?
        .ok()?;
    let tree = snapshot_tree(&top, &session.id).await.ok()?;
    let parent = if index > 0 {
        git_resolve_commit(&top, &checkpoint_ref(&session.id, index - 1)).await
    } else {
        None
    }
    .or(git_resolve_commit(&top, "HEAD").await);

    let mut msg = format!("AgentFlow checkpoint {index}\n\nSession: {}\n", session.id);
    if let Some(tid) = turn_id {
        msg.push_str(&format!("Turn: {tid}\n"));
    }
    let mut args = vec!["commit-tree", tree.as_str()];
    if let Some(ref p) = parent {
        args.extend(["-p", p.as_str()]);
    }
    args.extend(["-F", "-"]);
    let envs = [
        ("GIT_AUTHOR_NAME", "AgentFlow"),
        ("GIT_AUTHOR_EMAIL", "codeden@localhost"),
        ("GIT_COMMITTER_NAME", "AgentFlow"),
        ("GIT_COMMITTER_EMAIL", "codeden@localhost"),
    ];
    let commit_out = run_isolated_git_env(&top, &args, &envs, Some(msg.as_bytes()))
        .await
        .ok()?;
    if !commit_out.status.success() {
        return None;
    }
    let commit_sha = String::from_utf8_lossy(&commit_out.stdout)
        .trim()
        .to_string();
    if commit_sha.is_empty() {
        return None;
    }
    let ref_name = checkpoint_ref(&session.id, index);
    let up = run_isolated_git(
        &top,
        &[
            "update-ref",
            "-m",
            "codeden checkpoint",
            &ref_name,
            &commit_sha,
        ],
    )
    .await
    .ok()?;
    if !up.status.success() {
        return None;
    }
    let created_at = now_iso();
    let sid_i = session.id.clone();
    let ref_i = ref_name.clone();
    let sha_i = commit_sha.clone();
    let tid_i = turn_id.map(ToString::to_string);
    let db_i = Arc::clone(db);
    let rec = tokio::task::spawn_blocking(move || {
        db_i.insert_session_checkpoint(&sid_i, index, &ref_i, &sha_i, tid_i.as_deref(), &created_at)
    })
    .await
    .ok()?
    .ok()?
    .0;
    sync_db_events_and_notify(db, realtime).await;
    Some(rec)
}

pub(crate) async fn ensure_baseline_git_checkpoint(
    db: &Arc<DeskDb>,
    realtime: &Arc<crate::event_hub::Batch4State>,
    session: &SessionRecord,
    workdir: &Path,
) {
    if is_everyday_session_record(session)
        || is_af_run_session(session)
        || !session.role.eq_ignore_ascii_case("agent")
    {
        return;
    }
    let sid = session.id.clone();
    let db_c = Arc::clone(db);
    let has_any = tokio::task::spawn_blocking(move || {
        db_c.list_session_checkpoints(&sid)
            .map(|list| !list.is_empty())
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(true);
    if !has_any {
        let _ = capture_git_checkpoint_for_turn(db, realtime, session, workdir, None).await;
    }
}

fn parse_z_name_status(stdout: &[u8]) -> (Vec<String>, Vec<String>) {
    let (mut restored, mut deleted) = (Vec::new(), Vec::new());
    let mut parts = stdout.split(|b| *b == 0);
    while let Some(status_raw) = parts.next() {
        if status_raw.is_empty() {
            continue;
        }
        let Some(path_raw) = parts.next() else {
            break;
        };
        let status = String::from_utf8_lossy(status_raw);
        let path = String::from_utf8_lossy(path_raw).into_owned();
        if path.is_empty() || !is_safe_repo_rel_path(&path) {
            continue;
        }
        if status.starts_with('D') {
            deleted.push(path);
        } else {
            restored.push(path);
        }
    }
    (restored, deleted)
}

pub(crate) async fn restore_commit_into_workdir(
    top: &Path,
    session_id: &str,
    commit: &str,
    paths: &[String],
) -> Result<(Vec<String>, Vec<String>), String> {
    let current = snapshot_tree(top, session_id).await?;
    let mut diff_args = vec![
        "-c",
        "core.quotepath=false",
        "diff",
        "--name-status",
        "-z",
        "--no-renames",
        current.as_str(),
        commit,
    ];
    if !paths.is_empty() {
        diff_args.push("--");
        diff_args.extend(paths.iter().map(String::as_str));
    }
    let diff_out =
        run_isolated_git_env(top, &diff_args, &[("GIT_LITERAL_PATHSPECS", "1")], None).await?;
    if !diff_out.status.success() {
        return Err(format!(
            "git diff failed: {}",
            String::from_utf8_lossy(&diff_out.stderr).trim()
        ));
    }
    let (restored, deleted) = parse_z_name_status(&diff_out.stdout);
    let canon_top = fs::canonicalize(top).map_err(|e| format!("Invalid repo root: {e}"))?;
    for rel in &deleted {
        let candidate = top.join(rel);
        if let Ok(meta) = fs::symlink_metadata(&candidate)
            && !meta.file_type().is_dir()
            && let Some(parent) = candidate.parent()
            && fs::canonicalize(parent).is_ok_and(|cp| cp.starts_with(&canon_top))
        {
            let _ = fs::remove_file(&candidate);
        }
    }
    if !restored.is_empty() {
        let tmp = TempIndexDir::create(session_id)?;
        let idx = tmp.index_file();
        let idx_s = idx.to_string_lossy().into_owned();
        let tmp_s = tmp.0.to_string_lossy().into_owned();
        let envs = [
            ("GIT_INDEX_FILE", idx_s.as_str()),
            ("TMPDIR", tmp_s.as_str()),
        ];
        let read_out = run_isolated_git_env(top, &["read-tree", commit], &envs, None).await?;
        if !read_out.status.success() {
            return Err(format!(
                "git read-tree failed: {}",
                String::from_utf8_lossy(&read_out.stderr).trim()
            ));
        }
        let mut stdin_buf = Vec::new();
        for p in &restored {
            stdin_buf.extend_from_slice(p.as_bytes());
            stdin_buf.push(0);
        }
        let co_out = run_isolated_git_env(
            top,
            &["checkout-index", "-f", "-z", "--stdin"],
            &envs,
            Some(&stdin_buf),
        )
        .await?;
        if !co_out.status.success() {
            return Err(format!(
                "git checkout-index failed: {}",
                String::from_utf8_lossy(&co_out.stderr).trim()
            ));
        }
    }
    Ok((restored, deleted))
}

fn session_workdir(session: &SessionRecord) -> PathBuf {
    session
        .worktree_path
        .as_deref()
        .filter(|s| !s.trim().is_empty() && session.worktree_removed_at.is_none())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&session.cwd))
}

fn parse_optional_str(
    body: &Value,
    key: &str,
    reject_empty: bool,
) -> Result<Option<String>, RouteErr> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                if reject_empty {
                    return Err(RouteErr::json(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        format!("{key} cannot be empty"),
                    ));
                }
                return Ok(None);
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(RouteErr::json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            format!("{key} must be a string"),
        )),
    }
}

async fn run_get_checkpoints(
    ctx: &Batch3Context<'_>,
    sid: &str,
) -> Result<Response<Full<Bytes>>, RouteErr> {
    let sid_owned = sid.to_string();
    let checkpoints = run_db(ctx.db, move |db| db.list_session_checkpoints(&sid_owned))
        .await
        .map_err(|e| RouteErr::db(e, ctx))?;
    Ok(json_response_opts(
        StatusCode::OK,
        &json!({ "checkpoints": checkpoints }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

async fn run_restore(
    ctx: &Batch3Context<'_>,
    sid: &str,
) -> Result<Response<Full<Bytes>>, RouteErr> {
    let body = ctx.parse_json().map_err(RouteErr::Raw)?;
    let turn_id = parse_optional_str(&body, "turnId", true)?;
    let req_index = match body.get("index") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64() {
            Some(idx) if idx >= 0 => Some(idx),
            _ => {
                return Err(RouteErr::json(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "index must be a non-negative integer",
                ));
            }
        },
    };
    if turn_id.is_some() == req_index.is_some() {
        return Err(RouteErr::json(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Pass exactly one of turnId or index",
        ));
    }
    let paths = match body.get("paths") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for val in arr {
                let s = val
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        RouteErr::json(
                            StatusCode::BAD_REQUEST,
                            "invalid_path",
                            "paths entries must be non-empty strings",
                        )
                    })?;
                if !is_safe_repo_rel_path(s) {
                    return Err(RouteErr::json(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid repository path",
                    ));
                }
                out.push(s.to_string());
            }
            out
        }
        Some(_) => {
            return Err(RouteErr::json(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "paths must be an array of strings",
            ));
        }
    };

    let lock = ctx.state.session_lock(sid);
    let _session_guard = lock.lock().await;
    if ctx
        .state
        .active_turns
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains_key(sid))
    {
        return Err(RouteErr::json(
            StatusCode::CONFLICT,
            "turn_running",
            "Stop or wait for the active turn before restoring files",
        ));
    }

    let sid_owned = sid.to_string();
    let (session, checkpoints) = run_db(ctx.db, move |db| {
        Ok((
            db.get_session(&sid_owned)?,
            db.list_session_checkpoints(&sid_owned)?,
        ))
    })
    .await
    .map_err(|e| RouteErr::db(e, ctx))?;

    if is_everyday_session_record(&session) {
        return Err(RouteErr::json(
            StatusCode::CONFLICT,
            "everyday_session_no_git",
            "Everyday session cannot run git or worktree action (restore)",
        ));
    }
    if is_af_run_session(&session) {
        return Err(RouteErr::json(
            StatusCode::CONFLICT,
            "af_session_unsupported",
            "Session is managed by af run and cannot restore files directly",
        ));
    }

    let target_cp = if let Some(tid) = turn_id {
        let turn_cp = checkpoints
            .iter()
            .find(|c| c.turn_id.as_deref() == Some(tid.as_str()))
            .ok_or_else(|| {
                RouteErr::json(
                    StatusCode::NOT_FOUND,
                    "checkpoint_not_found",
                    "No checkpoint for that turn",
                )
            })?;
        checkpoints
            .iter()
            .rfind(|c| c.index < turn_cp.index)
            .cloned()
            .ok_or_else(|| {
                RouteErr::json(
                    StatusCode::BAD_REQUEST,
                    "no_baseline",
                    "No checkpoint before that turn",
                )
            })?
    } else {
        let idx = req_index.unwrap_or(0);
        checkpoints
            .into_iter()
            .find(|c| c.index == idx)
            .ok_or_else(|| {
                RouteErr::json(
                    StatusCode::NOT_FOUND,
                    "checkpoint_not_found",
                    format!("Checkpoint {idx} of {sid} not found"),
                )
            })?
    };

    let top = git_top_level(&session_workdir(&session))
        .await
        .map_err(|_| {
            RouteErr::json(
                StatusCode::BAD_REQUEST,
                "not_a_git_repo",
                "Session workspace is not a git repository",
            )
        })?;
    let commit_to_restore = match git_resolve_commit(&top, &target_cp.ref_name).await {
        Some(sha) => sha,
        None => git_resolve_commit(&top, &target_cp.commit)
            .await
            .ok_or_else(|| {
                RouteErr::json(
                    StatusCode::NOT_FOUND,
                    "checkpoint_not_found",
                    "Checkpoint commit no longer exists in repository",
                )
            })?,
    };

    let sid_restore = sid.to_string();
    let (restored, deleted) =
        run_with_workspace_write_lease(ctx, &top, "restore_failed", move |leased_top| async move {
            restore_commit_into_workdir(&leased_top, &sid_restore, &commit_to_restore, &paths)
                .await
                .map_err(|m| (StatusCode::CONFLICT, "restore_failed", m))
        })
        .await
        .map_err(|r| RouteErr::Raw(Box::new(r)))?
        .map_err(|(s, c, m)| RouteErr::json(s, c, m))?;

    Ok(json_response_opts(
        StatusCode::OK,
        &json!({ "index": target_cp.index, "restored": restored, "deleted": deleted }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

pub(crate) async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let trimmed = path.trim_end_matches('/');
    let rest = trimmed.strip_prefix("/sessions/")?;
    let (raw_sid, action) = rest.split_once('/')?;
    if raw_sid.is_empty() || action.contains('/') {
        return None;
    }
    let sid = try_decode_uri_component(raw_sid);
    if sid.trim().is_empty() {
        return Some(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid session id",
        ));
    }
    let res = match (method, action) {
        (&Method::GET, "checkpoints") => run_get_checkpoints(ctx, &sid).await,
        (&Method::POST, "restore") => run_restore(ctx, &sid).await,
        _ => return None,
    };
    Some(match res {
        Ok(resp) => resp,
        Err(err) => err.into_response(ctx),
    })
}
