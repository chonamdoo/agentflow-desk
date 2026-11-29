use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::validation::truncate_utf8_chars;
use af_desk_db::{DeskDb, SessionRecord};
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::agy_account::{resolve_agy_account_env, resolve_user_home_dir};
use crate::routes_batch1::run_db;
use crate::routes_batch2::providers_secrets::select_active_account_for_provider;
use crate::routes_batch3::{ActiveTurnHandle, Batch3State};
use crate::routes_batch4::{Batch4State, sync_db_events_and_notify};

const DEFAULT_TURN_TIMEOUT_SECS: u64 = 600;
const MAX_ERROR_MESSAGE_CHARS: usize = 2000;

/// Built CLI arguments and extra environment variables for a provider turn invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliInvocation {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Parsed assistant text and optional resume token extracted from provider CLI stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCliOutput {
    pub text: String,
    pub resume_token: Option<String>,
}

/// Parameters required to execute a session turn asynchronously via a provider CLI.
pub struct SpawnTurnParams {
    pub db: Arc<DeskDb>,
    pub state: Arc<Batch3State>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
    pub session: SessionRecord,
    pub thread_id: String,
    pub turn_id: String,
    pub prompt: String,
    pub is_queued_recovery: bool,
}

fn canonical_provider_bin_name(provider: &str) -> Option<&'static str> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "agy" | "antigravity" => Some("agy"),
        "opencode" => Some("opencode"),
        "cursor" => Some("cursor"),
        "gemini" => Some("gemini"),
        _ => None,
    }
}

fn parse_node_version_tuple(name: &str) -> (u64, u64, u64) {
    let trimmed = name.trim().strip_prefix('v').unwrap_or(name.trim());
    let mut parts = trimmed.split('.');
    let major = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().ok()
        })
        .unwrap_or(0);
    (major, minor, patch)
}

fn newest_nvm_node_bin(home_dir: &Path) -> Option<PathBuf> {
    let node_root = home_dir.join(".nvm").join("versions").join("node");
    let entries = fs::read_dir(&node_root).ok()?;
    let mut candidates: Vec<((u64, u64, u64), PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let bin_dir = path.join("bin");
        if !bin_dir.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let ver = parse_node_version_tuple(&name.to_string_lossy());
        candidates.push((ver, bin_dir));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, dir)| dir)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Builds an enriched `PATH` including standard Homebrew, local, nvm node, npm-global, and cargo bin directories.
pub fn build_enriched_path(home_dir: Option<&Path>, env_path: Option<&str>) -> String {
    build_enriched_path_with_system_dirs(
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Builds an enriched `PATH` using explicit system fallback directories for deterministic discovery tests.
pub fn build_enriched_path_with_system_dirs(
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> String {
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
            ordered.push(dir);
        }
    };

    if let Some(raw_path) = env_path {
        for dir in std::env::split_paths(raw_path) {
            push_unique(dir);
        }
    }
    if let Some(home) = home_dir {
        push_unique(home.join(".local").join("bin"));
    }
    for sys_dir in system_dirs {
        push_unique((*sys_dir).to_path_buf());
    }
    if let Some(home) = home_dir {
        if let Some(nvm_bin) = newest_nvm_node_bin(home) {
            push_unique(nvm_bin);
        }
        push_unique(home.join(".npm-global").join("bin"));
        push_unique(home.join(".cargo").join("bin"));
    }

    match std::env::join_paths(&ordered) {
        Ok(joined) => joined.to_string_lossy().into_owned(),
        Err(_) => ordered
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":"),
    }
}

/// Resolves a provider CLI binary using `AFDESK_TEST_PROVIDER_BIN` first, then the enriched `PATH` directories.
pub fn resolve_provider_binary(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    resolve_provider_binary_with_system_dirs(
        provider,
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Resolves a provider CLI binary using `AFDESK_TEST_PROVIDER_BIN` first, then `PATH` and explicit system directories.
pub fn resolve_provider_binary_with_system_dirs(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> Option<PathBuf> {
    if let Ok(override_bin) = std::env::var("AFDESK_TEST_PROVIDER_BIN") {
        let trimmed = override_bin.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let bin_name = canonical_provider_bin_name(provider)?;
    let enriched = build_enriched_path_with_system_dirs(home_dir, env_path, system_dirs);
    for dir in std::env::split_paths(&enriched) {
        let candidate = dir.join(bin_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Builds the CLI argument vector and environment overrides for a single provider turn.
pub fn build_cli_invocation(
    provider: &str,
    prompt: &str,
    resume_token: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    agy_env: Option<&BTreeMap<String, String>>,
) -> CliInvocation {
    let mut args = Vec::new();
    let mut env = BTreeMap::new();
    let clean_resume = resume_token.map(str::trim).filter(|s| !s.is_empty());
    let clean_model = model.map(str::trim).filter(|s| !s.is_empty());
    let clean_effort = effort.map(str::trim).filter(|s| !s.is_empty());

    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            args.push("-p".to_string());
            args.push(prompt.to_string());
            args.push("--output-format".to_string());
            args.push("json".to_string());
            if let Some(tok) = clean_resume {
                args.push("--resume".to_string());
                args.push(tok.to_string());
            }
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(e) = clean_effort {
                args.push("--effort".to_string());
                args.push(e.to_string());
            }
        }
        "codex" => {
            args.push("exec".to_string());
            if let Some(tok) = clean_resume {
                args.push("resume".to_string());
                args.push(tok.to_string());
            }
            args.push("--json".to_string());
            if let Some(m) = clean_model {
                args.push("-m".to_string());
                args.push(m.to_string());
            }
            args.push(prompt.to_string());
        }
        "agy" | "antigravity" => {
            args.push("-p".to_string());
            args.push(prompt.to_string());
            args.push("--output-format".to_string());
            args.push("json".to_string());
            if let Some(tok) = clean_resume {
                args.push("--resume".to_string());
                args.push(tok.to_string());
            }
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(e) = clean_effort {
                args.push("--effort".to_string());
                args.push(e.to_string());
            }
            if let Some(extra) = agy_env {
                for (k, v) in extra {
                    env.insert(k.clone(), v.clone());
                }
            }
        }
        _ => {
            args.push("-p".to_string());
            args.push(prompt.to_string());
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
        }
    }

    CliInvocation { args, env }
}

fn non_empty_trimmed(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn parse_single_json_payload(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && val.is_object()
    {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate)
            && val.is_object()
        {
            return Some(val);
        }
    }
    None
}

fn extract_codex_item_text(item: &Value) -> Option<String> {
    if let Some(text) = non_empty_trimmed(item.get("text")) {
        return Some(text);
    }
    let arr = item.get("content").and_then(Value::as_array)?;
    let mut parts = Vec::new();
    for entry in arr {
        if let Some(txt) = non_empty_trimmed(entry.get("text")) {
            parts.push(txt);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

/// Extracts assistant message text and optional resume token from provider stdout.
pub fn parse_cli_output(provider: &str, stdout: &str) -> ParsedCliOutput {
    let trimmed = stdout.trim();
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            if let Some(val) = parse_single_json_payload(stdout) {
                let resume_token = non_empty_trimmed(val.get("session_id"));
                let text = val
                    .get("result")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .or_else(|| non_empty_trimmed(val.get("response")))
                    .or_else(|| non_empty_trimmed(val.get("text")))
                    .unwrap_or_else(|| trimmed.to_string());
                return ParsedCliOutput { text, resume_token };
            }
            ParsedCliOutput {
                text: trimmed.to_string(),
                resume_token: None,
            }
        }
        "codex" => {
            let mut resume_token: Option<String> = None;
            let mut last_text: Option<String> = None;
            for line in stdout.lines() {
                let candidate = line.trim();
                if candidate.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(candidate) else {
                    continue;
                };
                if let Some(tid) = non_empty_trimmed(val.get("thread_id"))
                    .or_else(|| non_empty_trimmed(val.get("session_id")))
                {
                    resume_token = Some(tid);
                }
                if val.get("type").and_then(Value::as_str) == Some("item.completed")
                    && let Some(item) = val.get("item")
                    && matches!(
                        item.get("type").and_then(Value::as_str),
                        Some("agent_message" | "assistant_message")
                    )
                    && let Some(txt) = extract_codex_item_text(item)
                {
                    last_text = Some(txt);
                    continue;
                }
                if let Some(txt) = non_empty_trimmed(val.get("last_agent_message"))
                    .or_else(|| {
                        val.get("msg")
                            .and_then(|m| non_empty_trimmed(m.get("last_agent_message")))
                    })
                    .or_else(|| non_empty_trimmed(val.get("result")))
                {
                    last_text = Some(txt);
                }
            }
            ParsedCliOutput {
                text: last_text.unwrap_or_else(|| trimmed.to_string()),
                resume_token,
            }
        }
        "agy" | "antigravity" => {
            if let Some(val) = parse_single_json_payload(stdout) {
                let resume_token = non_empty_trimmed(val.get("conversation_id"))
                    .or_else(|| non_empty_trimmed(val.get("session_id")));
                let text = val
                    .get("result")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .or_else(|| non_empty_trimmed(val.get("response")))
                    .or_else(|| non_empty_trimmed(val.get("text")))
                    .unwrap_or_else(|| trimmed.to_string());
                return ParsedCliOutput { text, resume_token };
            }
            ParsedCliOutput {
                text: trimmed.to_string(),
                resume_token: None,
            }
        }
        _ => ParsedCliOutput {
            text: trimmed.to_string(),
            resume_token: None,
        },
    }
}

/// Cancels and removes any active turn handle registered for `session_id`.
pub fn cancel_active_turn(state: &Batch3State, session_id: &str) {
    if let Ok(mut guard) = state.active_turns.lock()
        && let Some(handle) = guard.remove(session_id)
    {
        let _ = handle.cancel_tx.send(());
    }
}

fn turn_timeout_duration() -> Duration {
    let secs = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_TURN_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

async fn read_pipe_to_string(pipe: Option<impl tokio::io::AsyncRead + Unpin>) -> String {
    let Some(mut reader) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = reader.read_to_end(&mut buf).await;
    String::from_utf8_lossy(&buf).into_owned()
}

fn finish_active_turn_handle(
    state: &Batch3State,
    session_id: &str,
    turn_id: &str,
    cancel_rx: &mut oneshot::Receiver<()>,
) -> bool {
    let Ok(mut guard) = state.active_turns.lock() else {
        return cancel_rx.try_recv().is_ok();
    };
    if cancel_rx.try_recv().is_ok() {
        return true;
    }
    if guard
        .get(session_id)
        .is_some_and(|entry| entry.turn_id == turn_id)
    {
        guard.remove(session_id);
    }
    false
}

fn resolve_test_or_system_binary(
    state: &Batch3State,
    provider: &str,
    home_dir: &Path,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    if let Ok(guard) = state.test_provider_bin.lock()
        && let Some(path) = guard.as_ref()
    {
        return Some(path.clone());
    }
    resolve_provider_binary(provider, Some(home_dir), env_path)
}

async fn resolve_agy_env_for_session(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    home_dir: &Path,
    account_id: Option<&str>,
) -> BTreeMap<String, String> {
    let accounts = run_db(db, |d| d.list_provider_accounts())
        .await
        .unwrap_or_default();
    let matched = select_active_account_for_provider(&accounts, "agy", account_id);
    let env_agy_home = std::env::var("AGY_HOME").ok();
    resolve_agy_account_env(data_dir, home_dir, env_agy_home.as_deref(), matched.as_ref()).env
}

async fn fail_turn_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    thread_id: &str,
    turn_id: &str,
    code: &str,
    message: &str,
) {
    let sid = session_id.to_string();
    let tid = thread_id.to_string();
    let trid = turn_id.to_string();
    let code_owned = code.to_string();
    let msg_owned = truncate_utf8_chars(message.trim(), MAX_ERROR_MESSAGE_CHARS).to_string();
    let _ = run_db(db, move |d| {
        d.fail_session_turn(&sid, &tid, &trid, &code_owned, &msg_owned)
    })
    .await;
    sync_db_events_and_notify(db, realtime).await;
}

/// Spawns a background provider CLI task for a session turn, racing completion against cancellation and timeout.
pub fn spawn_session_turn(params: SpawnTurnParams) {
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    if let Ok(mut guard) = params.state.active_turns.lock() {
        if let Some(prev) = guard.remove(&params.session.id) {
            let _ = prev.cancel_tx.send(());
        }
        guard.insert(
            params.session.id.clone(),
            ActiveTurnHandle {
                turn_id: params.turn_id.clone(),
                cancel_tx,
            },
        );
    }

    tokio::spawn(async move {
        let SpawnTurnParams {
            db,
            state,
            realtime,
            data_dir,
            session,
            thread_id,
            turn_id,
            prompt,
            is_queued_recovery,
        } = params;

        if is_queued_recovery {
            let sid = session.id.clone();
            let tid = thread_id.clone();
            let trid = turn_id.clone();
            let started = run_db(&db, move |d| d.start_queued_session_turn(&sid, &tid, &trid))
                .await
                .unwrap_or(false);
            if !started {
                finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx);
                return;
            }
            sync_db_events_and_notify(&db, &realtime).await;
        }

        if cancel_rx.try_recv().is_ok() {
            return;
        }

        let home_dir = resolve_user_home_dir(&data_dir);
        let env_path = std::env::var("PATH").ok();
        let enriched_path = build_enriched_path(Some(&home_dir), env_path.as_deref());
        let Some(binary) =
            resolve_test_or_system_binary(&state, &session.provider, &home_dir, env_path.as_deref())
        else {
            if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                return;
            }
            fail_turn_and_notify(
                &db,
                &realtime,
                &session.id,
                &thread_id,
                &turn_id,
                "binary_not_found",
                &format!(
                    "Provider CLI '{}' was not found in PATH or standard installation paths",
                    session.provider
                ),
            )
            .await;
            return;
        };

        let is_agy = matches!(
            session.provider.trim().to_ascii_lowercase().as_str(),
            "agy" | "antigravity"
        );
        let agy_env = if is_agy {
            Some(
                resolve_agy_env_for_session(
                    &db,
                    &data_dir,
                    &home_dir,
                    session.account_id.as_deref(),
                )
                .await,
            )
        } else {
            None
        };

        let invocation = build_cli_invocation(
            &session.provider,
            &prompt,
            session.resume_token.as_deref(),
            session.model.as_deref(),
            session.effort.as_deref(),
            agy_env.as_ref(),
        );

        let mut cmd = Command::new(&binary);
        cmd.args(&invocation.args)
            .env("PATH", &enriched_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in &invocation.env {
            cmd.env(k, v);
        }

        let preferred_cwd = session
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(session.cwd.as_str());
        let cwd_path = Path::new(preferred_cwd);
        if cwd_path.is_dir() {
            cmd.current_dir(cwd_path);
        } else if data_dir.is_dir() {
            cmd.current_dir(&data_dir);
        }

        if cancel_rx.try_recv().is_ok() {
            return;
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    return;
                }
                fail_turn_and_notify(
                    &db,
                    &realtime,
                    &session.id,
                    &thread_id,
                    &turn_id,
                    "cli_spawn_failed",
                    &format!("Failed to start {}: {err}", binary.display()),
                )
                .await;
                return;
            }
        };

        let stdout_task = tokio::spawn(read_pipe_to_string(child.stdout.take()));
        let stderr_task = tokio::spawn(read_pipe_to_string(child.stderr.take()));
        let timeout = turn_timeout_duration();

        enum WaitOutcome {
            Exited(std::io::Result<std::process::ExitStatus>),
            Cancelled,
            TimedOut,
        }

        let outcome = tokio::select! {
            res = child.wait() => WaitOutcome::Exited(res),
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                WaitOutcome::Cancelled
            }
            _ = tokio::time::sleep(timeout) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                WaitOutcome::TimedOut
            }
        };

        match outcome {
            WaitOutcome::Cancelled => {
                stdout_task.abort();
                stderr_task.abort();
            }
            WaitOutcome::TimedOut => {
                stdout_task.abort();
                stderr_task.abort();
                if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    return;
                }
                fail_turn_and_notify(
                    &db,
                    &realtime,
                    &session.id,
                    &thread_id,
                    &turn_id,
                    "turn_timeout",
                    &format!("Turn timed out after {}s", timeout.as_secs()),
                )
                .await;
            }
            WaitOutcome::Exited(wait_res) => {
                let stdout_str = stdout_task.await.unwrap_or_default();
                let stderr_str = stderr_task.await.unwrap_or_default();
                if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    return;
                }
                match wait_res {
                    Ok(status) if status.success() => {
                        let parsed = parse_cli_output(&session.provider, &stdout_str);
                        let sid = session.id.clone();
                        let tid = thread_id.clone();
                        let trid = turn_id.clone();
                        let text = parsed.text;
                        let resume = parsed.resume_token;
                        if let Err(err) = run_db(&db, move |d| {
                            d.complete_session_turn(&sid, &tid, &trid, &text, resume.as_deref())
                        })
                        .await
                        {
                            fail_turn_and_notify(
                                &db,
                                &realtime,
                                &session.id,
                                &thread_id,
                                &turn_id,
                                "turn_commit_failed",
                                &err.to_string(),
                            )
                            .await;
                            return;
                        }
                        sync_db_events_and_notify(&db, &realtime).await;
                    }
                    Ok(status) => {
                        let detail = if !stderr_str.trim().is_empty() {
                            stderr_str.trim().to_string()
                        } else if !stdout_str.trim().is_empty() {
                            stdout_str.trim().to_string()
                        } else {
                            format!(
                                "Provider CLI exited with status {}",
                                status.code().map_or_else(|| "signal".to_string(), |c| c.to_string())
                            )
                        };
                        fail_turn_and_notify(
                            &db,
                            &realtime,
                            &session.id,
                            &thread_id,
                            &turn_id,
                            "cli_exit_nonzero",
                            &detail,
                        )
                        .await;
                    }
                    Err(err) => {
                        fail_turn_and_notify(
                            &db,
                            &realtime,
                            &session.id,
                            &thread_id,
                            &turn_id,
                            "cli_wait_failed",
                            &format!("Failed waiting on provider CLI: {err}"),
                        )
                        .await;
                    }
                }
            }
        }
    });
}
