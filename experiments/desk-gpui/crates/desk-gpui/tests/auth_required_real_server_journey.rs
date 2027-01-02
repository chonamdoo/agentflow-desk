use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_protocol::{
    AccountAuthState, CreateProviderAccountRequest, DeskClient, DeskConfig, HostMode, Item,
    ProviderAccountAuthMode, RealtimeClient, RealtimeNotice, SetupCheckState, StartSessionOutcome,
    StartSessionRequest, WhenBusy,
};
use gpui::{
    App, AppContext, Application, AsyncApp, Bounds, Entity, WindowBounds, WindowOptions, point, px,
    size,
};
use serde_json::json;

use crate::backend::{BackendController, BackendMsg, ConnectionMode, ThreadLoadedPayload};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{
    DeskApp, SessionModelMeta, backend, build_app_keybindings, platform_titlebar_options,
    thread_pane,
};

#[derive(Clone)]
struct FakeProviderControls {
    claude_setup_state: PathBuf,
    claude_turn_mode: PathBuf,
    claude_setup_hits: PathBuf,
    claude_profile_hits: PathBuf,
    codex_setup_state: PathBuf,
    codex_profile_hits: PathBuf,
}

struct TestAccounts {
    claude_a_id: String,
    claude_b_id: String,
    codex_a_id: String,
}

struct TempRealServer {
    child: Option<Child>,
    root: PathBuf,
    data_dir: PathBuf,
    project_dir: PathBuf,
    url: String,
    token: String,
    controls: FakeProviderControls,
}

impl TempRealServer {
    fn shutdown_and_cleanup(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Drop for TempRealServer {
    fn drop(&mut self) {
        self.shutdown_and_cleanup();
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn hit_count(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|raw| raw.lines().count())
        .unwrap_or(0)
}

fn spawn_isolated_real_server() -> TempRealServer {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-gpui-a4-e2e-{}-{nanos}", std::process::id()));
    let home = root.join("home");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let project_dir = root.join("project");
    let bin_dir = root.join("fake-bin");
    for dir in [&home, &lock_dir, &data_dir, &project_dir, &bin_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    fs::write(
        data_dir.join("settings.json"),
        json!({ "sessions": { "autoRetry": false } }).to_string(),
    )
    .expect("settings");

    let claude_setup_state = root.join("claude.setup_state");
    let claude_turn_mode = root.join("claude.turn_mode");
    let claude_setup_hits = root.join("claude.setup_hits");
    let claude_profile_hits = root.join("claude.profile_hits");
    let codex_setup_state = root.join("codex.setup_state");
    let codex_profile_hits = root.join("codex.profile_hits");
    fs::write(&claude_setup_state, "in\n").expect("claude setup state");
    fs::write(&claude_turn_mode, "ambiguous\n").expect("claude turn mode");
    fs::write(&codex_setup_state, "in\n").expect("codex setup state");

    let fake_claude = bin_dir.join("claude");
    write_executable(
        &fake_claude,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then\n\
               echo '2.1.300 (Claude Code)'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"auth\" ]; then\n\
               if [ -n \"${{CLAUDE_CONFIG_DIR:-}}\" ]; then\n\
                 echo hit >> '{profile_hits}'\n\
                 if [ -f \"$CLAUDE_CONFIG_DIR/authenticated\" ]; then\n\
                   read -r email < \"$CLAUDE_CONFIG_DIR/authenticated\"\n\
                   printf '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"%s\"}}\\n' \"$email\"\n\
                   exit 0\n\
                 fi\n\
                 echo '{{\"loggedIn\":false}}'\n\
                 exit 1\n\
               fi\n\
               echo hit >> '{setup_hits}'\n\
               read -r state < '{setup_state}'\n\
               if [ \"$state\" = \"in\" ]; then\n\
                 echo '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"email\":\"claude@example.com\"}}'\n\
               else\n\
                 echo '{{\"loggedIn\":false}}'\n\
               fi\n\
               exit 0\n\
             fi\n\
             read -r mode < '{turn_mode}'\n\
             case \"$mode\" in\n\
               limit:*)\n\
                 reset_at=\"${{mode#limit:}}\"\n\
                 printf '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"rateLimitType\":\"five_hour\",\"status\":\"rejected\",\"resetsAt\":\"%s\"}}}}\\n' \"$reset_at\"\n\
                 printf '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets %s\"}}\\n' \"$reset_at\"\n\
                 exit 0\n\
                 ;;\n\
             esac\n\
             if [ \"$mode\" = \"ambiguous\" ]; then\n\
               echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"unauthorized\",\"session_id\":\"cl-gpui-a4-ambig\",\"api_error_status\":401}}'\n\
             else\n\
               echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"OAuth token has expired, please log in\",\"session_id\":\"cl-gpui-a4-1\",\"api_error_status\":401}}'\n\
             fi\n\
             exit 1\n",
            profile_hits = claude_profile_hits.display(),
            setup_hits = claude_setup_hits.display(),
            setup_state = claude_setup_state.display(),
            turn_mode = claude_turn_mode.display(),
        ),
    );

    let fake_codex = bin_dir.join("codex");
    write_executable(
        &fake_codex,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then\n\
               echo 'codex-cli 0.160.0'\n\
               exit 0\n\
             fi\n\
             if [ \"$1\" = \"login\" ] && [ \"$2\" = \"status\" ]; then\n\
               if [ -n \"${{CODEX_HOME:-}}\" ]; then\n\
                 echo hit >> '{codex_profile_hits}'\n\
                 if [ -f \"$CODEX_HOME/authenticated\" ]; then\n\
                   echo 'Logged in using ChatGPT'\n\
                   exit 0\n\
                 fi\n\
                 echo 'Not logged in'\n\
                 exit 1\n\
               fi\n\
               read -r state < '{codex_setup_state}'\n\
               if [ \"$state\" = \"in\" ]; then\n\
                 echo 'Logged in using ChatGPT'\n\
                 exit 0\n\
               fi\n\
               echo 'Not logged in'\n\
               exit 1\n\
             fi\n\
             if [ \"$1\" = \"app-server\" ]; then\n\
               while IFS= read -r line; do\n\
                 case \"$line\" in\n\
                   *'\"method\":\"initialize\"'*)\n\
                     printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"codexHome\":\"%s\"}}}}\\n' \"${{CODEX_HOME:-}}\"\n\
                     ;;\n\
                   *'\"method\":\"config/read\"'*)\n\
                     echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"config\":{{\"cli_auth_credentials_store\":\"file\"}}}}}}'\n\
                     ;;\n\
                   *'\"method\":\"account/read\"'*)\n\
                     if [ -n \"${{CODEX_HOME:-}}\" ] && [ -f \"$CODEX_HOME/authenticated\" ]; then\n\
                       echo '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"requiresOpenaiAuth\":true,\"userId\":\"u-codex\",\"account\":{{\"type\":\"chatgpt\",\"email\":\"codex@example.com\",\"planType\":\"pro\"}}}}}}'\n\
                     else\n\
                       echo '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"requiresOpenaiAuth\":true,\"account\":null}}}}'\n\
                     fi\n\
                     break\n\
                     ;;\n\
                 esac\n\
               done\n\
               exit 0\n\
             fi\n\
             printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"cx-gpui-a4-1\"}}'\n\
             printf '%s\\n' '{{\"type\":\"turn.failed\",\"error\":{{\"message\":\"OAuth token expired, please login\"}}}}'\n\
             exit 1\n",
            codex_profile_hits = codex_profile_hits.display(),
            codex_setup_state = codex_setup_state.display(),
        ),
    );

    let migrations_dir = crate::test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let token = format!("gpui-a4-token-{nanos}");
    let mut child = Command::new(&bin)
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin_dir)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .env("PATH", &bin_dir)
        .env_remove("AGY_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    TempRealServer {
        child: Some(child),
        root,
        data_dir,
        project_dir,
        url,
        token,
        controls: FakeProviderControls {
            claude_setup_state,
            claude_turn_mode,
            claude_setup_hits,
            claude_profile_hits,
            codex_setup_state,
            codex_profile_hits,
        },
    }
}

#[derive(Clone)]
struct StageTracker {
    started: Instant,
    current: Arc<Mutex<&'static str>>,
}

impl StageTracker {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            current: Arc::new(Mutex::new("init")),
        }
    }

    fn mark(&self, stage: &'static str) {
        if let Ok(mut guard) = self.current.lock() {
            *guard = stage;
        }
        eprintln!(
            "auth_required_real_server_journey: stage={stage} elapsed_ms={}",
            self.started.elapsed().as_millis()
        );
    }

    fn current(&self) -> &'static str {
        self.current.lock().map(|g| *g).unwrap_or("unknown")
    }

    fn elapsed_ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }
}

struct JourneyDropGuard {
    completed: Arc<AtomicBool>,
    server_guard: Arc<Mutex<Option<TempRealServer>>>,
    stages: StageTracker,
}

impl Drop for JourneyDropGuard {
    fn drop(&mut self) {
        if !self.completed.load(Ordering::SeqCst) {
            eprintln!(
                "FAIL [dropped stage={} elapsed_ms={}]: journey task dropped before completion",
                self.stages.current(),
                self.stages.elapsed_ms()
            );
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            cleanup_server(&self.server_guard);
            std::process::exit(1);
        }
    }
}

fn bound_error_message(msg: &str) -> String {
    const MAX_CHARS: usize = 600;
    let mut bounded = String::new();
    for (idx, ch) in msg.chars().enumerate() {
        if idx >= MAX_CHARS {
            bounded.push_str("...");
            break;
        }
        if ch == '\r' || ch == '\n' {
            bounded.push(' ');
        } else {
            bounded.push(ch);
        }
    }
    bounded
}

fn cleanup_server(server_guard: &Arc<Mutex<Option<TempRealServer>>>) {
    if let Ok(mut guard) = server_guard.lock()
        && let Some(mut srv) = guard.take()
    {
        srv.shutdown_and_cleanup();
    }
}

async fn wait_for(
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut pred: impl FnMut(&mut AsyncApp) -> bool,
    mut diag: impl FnMut(&mut AsyncApp) -> String,
) -> Result<(), String> {
    let started = Instant::now();
    while !pred(cx) {
        if started.elapsed() >= timeout {
            return Err(format!(
                "timed out after {}ms waiting for {label} ({})",
                started.elapsed().as_millis(),
                diag(cx)
            ));
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    Ok(())
}

fn create_local_project(base_url: &str, token: &str, project_dir: &Path) -> String {
    let addr = base_url.strip_prefix("http://").expect("http:// base_url");
    let mut stream = TcpStream::connect(addr).expect("connect server for project");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("set project socket timeout");
    let payload = serde_json::to_vec(&json!({
        "name": "auth-required-journey",
        "path": project_dir.display().to_string(),
    }))
    .expect("encode create project body");
    let req = format!(
        "POST /api/projects HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream.write_all(req.as_bytes()).expect("write headers");
    stream.write_all(&payload).expect("write body");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .expect("read create project response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_raw) = text.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("parse HTTP status");
    let trimmed = body_raw.trim();
    let parsed: serde_json::Value = if trimmed.is_empty() {
        serde_json::Value::Null
    } else if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut decoded = String::new();
        let mut rest = body_raw;
        while let Some((size_hex, after)) = rest.split_once("\r\n") {
            let chunk_len = usize::from_str_radix(size_hex.trim(), 16).unwrap_or(0);
            if chunk_len == 0 {
                break;
            }
            if after.len() >= chunk_len {
                decoded.push_str(&after[..chunk_len]);
                rest = &after[chunk_len..];
                if let Some(stripped) = rest.strip_prefix("\r\n") {
                    rest = stripped;
                }
            } else {
                break;
            }
        }
        serde_json::from_str(&decoded).unwrap_or(serde_json::Value::Null)
    } else {
        serde_json::from_str(trimmed).unwrap_or(serde_json::Value::Null)
    };
    assert!(
        status == 200 || status == 201,
        "POST /api/projects failed: status={status} body={parsed}"
    );
    parsed
        .get("project")
        .and_then(|p| p.get("id"))
        .or_else(|| parsed.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .expect("created project id")
}

async fn create_idle_session(
    client: &DeskClient,
    project_id: &str,
    provider: &str,
    account_id: &str,
    purpose: &str,
) -> Result<String, String> {
    let start = client
        .start_session(&StartSessionRequest {
            project_id: Some(project_id.to_string()),
            provider: Some(provider.to_string()),
            account_id: Some(account_id.to_string()),
            purpose: Some(purpose.to_string()),
            text: None,
            ..Default::default()
        })
        .await
        .map_err(|e| format!("start session ({purpose}): {e}"))?;
    match start {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => Ok(session_id),
        other => Err(format!("unexpected start outcome ({purpose}): {other:?}")),
    }
}

async fn wait_for_turn_failed_notice(
    notices: &mut tokio::sync::broadcast::Receiver<RealtimeNotice>,
    session_id: &str,
    expected_code: &str,
) -> Result<RealtimeNotice, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(12);
    let mut seen_codes: Vec<String> = Vec::new();
    let mut lagged_count: usize = 0;
    let mut channel_closed = false;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(remaining, notices.recv()).await {
            Ok(Ok(notice)) => {
                if let RealtimeNotice::SessionTurnFailed {
                    session_id: sid,
                    error_code,
                    ..
                } = &notice
                {
                    if sid == session_id && error_code.as_deref() == Some(expected_code) {
                        return Ok(notice);
                    }
                    if seen_codes.len() < 8 {
                        let code_tag = error_code.as_deref().unwrap_or("<none>");
                        let sid_tag = if sid == session_id {
                            "same_sid"
                        } else {
                            "other_sid"
                        };
                        seen_codes.push(format!("{sid_tag}:{code_tag}"));
                    }
                }
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(n))) => {
                lagged_count = lagged_count.saturating_add(n as usize);
                continue;
            }
            Ok(Err(_)) => {
                channel_closed = true;
                break;
            }
            Err(_) => break,
        }
    }
    Err(format!(
        "did not receive SessionTurnFailed({expected_code}) over /ws for {session_id} after {}ms (seen_codes={seen_codes:?}, lagged={lagged_count}, closed={channel_closed})",
        started.elapsed().as_millis()
    ))
}

fn find_error_item(
    snap: &desk_protocol::SessionSnapshot,
) -> Result<&desk_protocol::ServerErrorInfo, String> {
    snap.items
        .iter()
        .find_map(|row| match &row.item {
            Item::Error(err) => Some(&err.error),
            _ => None,
        })
        .ok_or_else(|| format!("error item missing in session {}", snap.session.id))
}

fn unresolved_session_meta() -> SessionModelMeta {
    SessionModelMeta {
        role: "orchestrator".to_string(),
        provider: String::new(),
        model: None,
        effort: None,
        service_tier: None,
        account_id: None,
        host_login_in_use: None,
        autonomy: None,
        effective_autonomy: None,
        project_id: None,
        cwd: "/tmp".to_string(),
        branch: None,
        worktree_path: None,
        status: "starting".to_string(),
        archived: false,
    }
}

fn resolved_thread_loaded(
    session_id: &str,
    generation: u64,
    provider: &str,
    seq: u64,
) -> BackendMsg {
    BackendMsg::ThreadLoaded {
        session_id: session_id.to_string(),
        generation,
        result: Ok(ThreadLoadedPayload {
            title: "Resolved Auto Session".to_string(),
            status: "idle".to_string(),
            provider: provider.to_string(),
            host_login_in_use: None,
            autonomy: None,
            effective_autonomy: None,
            limit_resume: None,
            limit_notification: None,
            latest_turn_id: None,
            latest_limit_resets_at: None,
            item_error_resets_at: HashMap::new(),
            items: Vec::new(),
            item_thread_ids: HashMap::new(),
            rail_meta_by_item_id: HashMap::new(),
            latest_turn_plan: None,
            plans_by_turn: HashMap::new(),
            has_more_before: false,
            side_chat_deliveries: HashMap::new(),
            side_chat_completed_answer: None,
            forked_from: None,
            raw_item_count: 0,
            work_items: Vec::new(),
            seq,
            archived: false,
            af_bound: false,
            project_archived: false,
            project_id: None,
            last_user_prompt: None,
            subagents: None,
            user_questions: Vec::new(),
            followups: None,
        }),
    }
}

fn needs_login_of(
    app: &Entity<DeskApp>,
    cx: &mut AsyncApp,
    provider_id: &str,
) -> Result<bool, String> {
    app.read_with(cx, |a, _| {
        let row = a
            .provider_accounts_state
            .provider_toggle_rows()
            .into_iter()
            .find(|r| r.id == provider_id)
            .ok_or_else(|| format!("provider row missing: {provider_id}"))?;
        Ok(row.needs_login)
    })
    .map_err(|e| format!("read DeskApp: {e}"))?
}

fn account_expired_of(
    app: &Entity<DeskApp>,
    cx: &mut AsyncApp,
    account_id: &str,
) -> Result<bool, String> {
    app.read_with(cx, |a, _| {
        a.provider_accounts_state
            .is_account_auth_expired(account_id)
    })
    .map_err(|e| format!("read DeskApp: {e}"))
}

fn describe_login_card(app: &Entity<DeskApp>, cx: &mut AsyncApp) -> String {
    app.read_with(cx, |a, cx| {
        let pane = a.thread_pane.read(cx);
        format!(
            "center_mode={:?} draft={:?} card={:?}",
            a.center_mode,
            pane.composer.text(),
            pane.current_login_again()
        )
    })
    .unwrap_or_else(|e| format!("read_err={e}"))
}

fn describe_accounts_and_setup(
    app: &Entity<DeskApp>,
    cx: &mut AsyncApp,
    claude_a_id: &str,
    claude_b_id: &str,
    codex_a_id: &str,
) -> String {
    app.read_with(cx, |a, _| {
        let acct_state = |target_id: &str| -> String {
            match a
                .provider_accounts_state
                .accounts
                .iter()
                .find(|entry| entry.account.id == target_id)
            {
                Some(entry) => format!("{:?}", entry.status.auth_state),
                None => "missing".to_string(),
            }
        };
        let setup_summary = match &a.setup_state.status {
            Some(status) => {
                let checks: Vec<String> = status
                    .checks
                    .iter()
                    .map(|c| format!("{}:{:?}:{:?}", c.id, c.state, c.logged_in))
                    .collect();
                format!("[{}]", checks.join(","))
            }
            None => "none".to_string(),
        };
        format!(
            "list_loaded={:?} total_accounts={} claude_a={} claude_b={} codex_a={} setup_loading={} setup={}",
            a.provider_accounts_state.account_list_loaded,
            a.provider_accounts_state.accounts.len(),
            acct_state(claude_a_id),
            acct_state(claude_b_id),
            acct_state(codex_a_id),
            a.setup_state.loading,
            setup_summary
        )
    })
    .unwrap_or_else(|e| format!("read_err={e}"))
}

fn describe_auth_expiry(
    app: &Entity<DeskApp>,
    cx: &mut AsyncApp,
    claude_a_id: &str,
    claude_b_id: &str,
    codex_a_id: &str,
) -> String {
    app.read_with(cx, |a, _| {
        let needs = |id: &str| {
            a.provider_accounts_state
                .provider_toggle_rows()
                .into_iter()
                .find(|r| r.id == id)
                .map(|r| r.needs_login)
        };
        format!(
            "claude_a_exp={} claude_b_exp={} codex_a_exp={} claude_needs_login={:?} codex_needs_login={:?} probing={} pending_recheck={} setup_loading={}",
            a.provider_accounts_state.is_account_auth_expired(claude_a_id),
            a.provider_accounts_state.is_account_auth_expired(claude_b_id),
            a.provider_accounts_state.is_account_auth_expired(codex_a_id),
            needs("claude"),
            needs("codex"),
            a.provider_accounts_state.probing_account_id.is_some(),
            a.pending_account_reauth_recheck.is_some(),
            a.setup_state.loading
        )
    })
    .unwrap_or_else(|e| format!("read_err={e}"))
}

fn describe_session_meta(
    app: &Entity<DeskApp>,
    cx: &mut AsyncApp,
    session_id: &str,
    expected_account_id: &str,
) -> String {
    app.read_with(cx, |a, _| match a.sessions_meta.get(session_id) {
        Some(m) => format!(
            "present provider={} status={} acct_match={} actual_acct={:?} expected_acct={} total_meta={}",
            m.provider,
            m.status,
            m.account_id.as_deref() == Some(expected_account_id),
            m.account_id,
            expected_account_id,
            a.sessions_meta.len()
        ),
        None => format!(
            "missing expected_acct={} total_meta={}",
            expected_account_id,
            a.sessions_meta.len()
        ),
    })
    .unwrap_or_else(|e| format!("read_err={e}"))
}

struct JourneyEnv {
    data_dir: PathBuf,
    window: gpui::AnyWindowHandle,
    backend_ctrl: Arc<BackendController>,
    ui_tx: async_channel::Sender<BackendMsg>,
    rt: Arc<tokio::runtime::Runtime>,
    client: DeskClient,
    project_id: String,
    accounts: TestAccounts,
    controls: FakeProviderControls,
    stages: StageTracker,
}

async fn run_connected_journey(
    cx: &mut AsyncApp,
    app: Entity<DeskApp>,
    env: JourneyEnv,
) -> Result<(), String> {
    let JourneyEnv {
        data_dir,
        window,
        backend_ctrl,
        ui_tx,
        rt,
        client,
        project_id,
        accounts,
        controls,
        stages,
    } = env;
    let TestAccounts {
        claude_a_id,
        claude_b_id,
        codex_a_id,
    } = accounts;
    let FakeProviderControls {
        claude_setup_state,
        claude_turn_mode,
        claude_setup_hits,
        claude_profile_hits,
        codex_setup_state,
        codex_profile_hits,
    } = controls;
    let session_slot = Arc::new(Mutex::new(None::<String>));
    let gen_id = backend_ctrl.connection_generation();
    if gen_id == 0 {
        return Err("connected BackendController must have non-zero generation".to_string());
    }

    stages.mark("connect_and_registry");
    wait_for(
        cx,
        "connected DeskApp connection generation and registry hydration",
        Duration::from_secs(12),
        |cx| {
            app.read_with(cx, |a, _| {
                a.quota_connection_generation.load(Ordering::Acquire) == gen_id
                    && a.provider_accounts_state
                        .registry
                        .descriptors()
                        .iter()
                        .any(|d| d.id == "claude")
                    && a.provider_accounts_state
                        .registry
                        .descriptors()
                        .iter()
                        .any(|d| d.id == "codex")
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, _| {
                let ids: Vec<String> = a
                    .provider_accounts_state
                    .registry
                    .descriptors()
                    .iter()
                    .map(|d| d.id.clone())
                    .collect();
                format!(
                    "expected_gen={} actual_gen={} registry_ids={:?}",
                    gen_id,
                    a.quota_connection_generation.load(Ordering::Acquire),
                    ids
                )
            })
            .unwrap_or_else(|e| format!("read_err={e}"))
        },
    )
    .await?;

    stages.mark("initial_accounts_and_setup");
    backend_ctrl.refresh_provider_accounts();
    if !backend_ctrl.fetch_setup_status(gen_id, false) {
        return Err("connected BackendController::fetch_setup_status returned false".to_string());
    }

    wait_for(
        cx,
        "initial ProviderAccountsLoaded(Ready) and SetupStatusLoaded(Ok)",
        Duration::from_secs(12),
        |cx| {
            app.read_with(cx, |a, _| {
                let accounts_ready = a.provider_accounts_state.account_list_loaded == Some(true)
                    && [&claude_a_id, &claude_b_id, &codex_a_id].iter().all(|id| {
                        a.provider_accounts_state.accounts.iter().any(|entry| {
                            &entry.account.id == *id
                                && entry.status.auth_state == AccountAuthState::Ready
                        })
                    });
                let setup_ready = !a.setup_state.loading
                    && a.setup_state.status.as_ref().is_some_and(|s| {
                        s.checks
                            .iter()
                            .any(|c| c.id == "claude" && c.logged_in == Some(true))
                            && s.checks
                                .iter()
                                .any(|c| c.id == "codex" && c.logged_in == Some(true))
                    });
                accounts_ready && setup_ready
            })
            .unwrap_or(false)
        },
        |cx| describe_accounts_and_setup(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id),
    )
    .await?;

    if needs_login_of(&app, cx, "claude")? || needs_login_of(&app, cx, "codex")? {
        return Err("expected both claude and codex healthy initially".to_string());
    }

    stages.mark("stale_epoch_ignored");
    let rt_handle = rt.clone();
    let ws_client = client.clone();
    let realtime = rt_handle
        .block_on(async { RealtimeClient::new(ws_client).start().await })
        .map_err(|e| format!("start observer realtime: {e}"))?;
    let mut notices = realtime.subscribe_notices();

    let codex_sid = rt.block_on(create_idle_session(
        &client,
        &project_id,
        "codex",
        &codex_a_id,
        "Healthy codex session",
    ))?;
    wait_for(
        cx,
        "codex session metadata synced",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, _| {
                a.sessions_meta
                    .get(&codex_sid)
                    .is_some_and(|m| m.account_id.as_deref() == Some(codex_a_id.as_str()))
            })
            .unwrap_or(false)
        },
        |cx| describe_session_meta(&app, cx, &codex_sid, &codex_a_id),
    )
    .await?;

    let stale_msg = BackendMsg::SessionTurnFailed {
        connection: gen_id + 99,
        session_id: codex_sid.clone(),
        error_code: Some("auth_required".to_string()),
    };
    app.update(cx, |a, cx| {
        a.handle_backend_msg(stale_msg, &session_slot, cx);
    })
    .map_err(|e| format!("stale msg update: {e}"))?;
    if needs_login_of(&app, cx, "codex")? || account_expired_of(&app, cx, &codex_a_id)? {
        return Err("stale-connection SessionTurnFailed must be ignored".to_string());
    }

    stages.mark("ambiguous_401_non_expiry");
    fs::write(&claude_setup_state, "out\n")
        .map_err(|e| format!("write claude setup state: {e}"))?;
    fs::write(&claude_turn_mode, "ambiguous\n")
        .map_err(|e| format!("write claude turn mode: {e}"))?;

    let ambiguous_sid = rt.block_on(create_idle_session(
        &client,
        &project_id,
        "claude",
        &claude_a_id,
        "A4 ambiguous 401 session",
    ))?;
    wait_for(
        cx,
        "ambiguous claude session metadata and task_pane synced",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                a.sessions_meta
                    .get(&ambiguous_sid)
                    .is_some_and(|m| m.account_id.as_deref() == Some(claude_a_id.as_str()))
                    && a.projects.iter().any(|p| p.id == project_id)
                    && a.task_pane.read(cx).sessions.iter().any(|s| {
                        s.id == ambiguous_sid
                            && s.project_id.as_deref() == Some(project_id.as_str())
                    })
            })
            .unwrap_or(false)
        },
        |cx| {
            let meta_summary = describe_session_meta(&app, cx, &ambiguous_sid, &claude_a_id);
            let pane_summary = app
                .read_with(cx, |a, cx| {
                    let has_project = a.projects.iter().any(|p| p.id == project_id);
                    let pane_session = a
                        .task_pane
                        .read(cx)
                        .sessions
                        .iter()
                        .find(|s| s.id == ambiguous_sid)
                        .map(|s| s.project_id.clone());
                    format!(
                        "has_project={has_project} total_projects={} pane_session_project={pane_session:?}",
                        a.projects.len()
                    )
                })
                .unwrap_or_else(|e| format!("read_err={e}"));
            format!("{meta_summary} {pane_summary}")
        },
    )
    .await?;

    ui_tx
        .try_send(BackendMsg::SelectSession(ambiguous_sid.clone()))
        .map_err(|e| format!("select ambiguous claude session: {e}"))?;
    wait_for(
        cx,
        "ambiguous claude session selected in thread_pane",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                a.active_session_id.as_deref() == Some(ambiguous_sid.as_str())
                    && pane.session_id.as_deref() == Some(ambiguous_sid.as_str())
                    && pane.displayed_session_id.as_deref() == Some(ambiguous_sid.as_str())
                    && !pane.loading
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                format!(
                    "active_sid_match={} pane_sid_match={} displayed_match={} loading={} items={} pane_error={:?}",
                    a.active_session_id.as_deref() == Some(ambiguous_sid.as_str()),
                    pane.session_id.as_deref() == Some(ambiguous_sid.as_str()),
                    pane.displayed_session_id.as_deref() == Some(ambiguous_sid.as_str()),
                    pane.loading,
                    pane.items.len(),
                    pane.error_message
                )
            })
            .unwrap_or_else(|e| format!("read_err={e}"))
        },
    )
    .await?;

    let (ambiguous_snap, setup_after_ambiguous) = rt.block_on(async {
        client
            .send_session_message(&ambiguous_sid, "trigger ambiguous 401", WhenBusy::Queue)
            .await
            .map_err(|e| format!("send ambiguous message: {e}"))?;
        let _ =
            wait_for_turn_failed_notice(&mut notices, &ambiguous_sid, "auth_check_delayed").await?;
        let snap = client
            .get_session_snapshot(&ambiguous_sid, None)
            .await
            .map_err(|e| format!("get ambiguous snapshot: {e}"))?;
        let setup = client
            .get_setup_status(false)
            .await
            .map_err(|e| format!("get setup after ambiguous: {e}"))?;
        Ok::<_, String>((snap, setup))
    })?;
    let ambiguous_err = find_error_item(&ambiguous_snap)?;
    if ambiguous_err.code.as_deref() != Some("auth_check_delayed") {
        return Err(format!(
            "expected auth_check_delayed for ambiguous 401, got {:?}",
            ambiguous_err.code
        ));
    }
    if ambiguous_err.retryable != Some(true) {
        return Err(format!(
            "expected retryable=true for auth_check_delayed, got {:?}",
            ambiguous_err.retryable
        ));
    }
    let claude_after_ambiguous = setup_after_ambiguous
        .checks
        .iter()
        .find(|c| c.id == "claude")
        .ok_or_else(|| "claude setup check missing after ambiguous 401".to_string())?;
    if claude_after_ambiguous.logged_in != Some(true) {
        return Err(format!(
            "ambiguous 401 must not invalidate cached claude logged_in=true, got {:?}",
            claude_after_ambiguous.logged_in
        ));
    }
    let ambiguous_err_id = ambiguous_snap
        .items
        .iter()
        .find_map(|row| match &row.item {
            Item::Error(err) if err.error.code.as_deref() == Some("auth_check_delayed") => {
                Some(err.id.clone())
            }
            _ => None,
        })
        .ok_or_else(|| {
            format!(
                "auth_check_delayed error item id missing in session {}",
                ambiguous_snap.session.id
            )
        })?;
    let ambiguous_expected_status = format!("{:?}", ambiguous_snap.session.status).to_lowercase();
    wait_for(
        cx,
        "DeskApp reflects ambiguous 401 auth_check_delayed failure in thread_pane",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                a.active_session_id.as_deref() == Some(ambiguous_sid.as_str())
                    && pane.session_id.as_deref() == Some(ambiguous_sid.as_str())
                    && pane.displayed_session_id.as_deref() == Some(ambiguous_sid.as_str())
                    && !pane.loading
                    && pane.session_status == ambiguous_expected_status
                    && a.sessions_meta
                        .get(&ambiguous_sid)
                        .is_some_and(|m| m.status == ambiguous_expected_status)
                    && pane.items.iter().any(|item| {
                        item.id == ambiguous_err_id
                            && item.role_kind == thread_pane::ThreadRoleKind::Error
                            && item.meta.as_deref() == Some("auth_check_delayed")
                    })
            })
            .unwrap_or(false)
        },
        |cx| {
            let pane_summary = app
                .read_with(cx, |a, cx| {
                    let pane = a.thread_pane.read(cx);
                    let error_items: Vec<String> = pane
                        .items
                        .iter()
                        .filter(|item| item.role_kind == thread_pane::ThreadRoleKind::Error)
                        .map(|item| format!("{}:{:?}", item.id, item.meta))
                        .collect();
                    format!(
                        "active_sid_match={} pane_sid_match={} displayed_match={} loading={} pane_status={} meta_status={:?} expected_status={} expected_err_id={} error_items={:?}",
                        a.active_session_id.as_deref() == Some(ambiguous_sid.as_str()),
                        pane.session_id.as_deref() == Some(ambiguous_sid.as_str()),
                        pane.displayed_session_id.as_deref() == Some(ambiguous_sid.as_str()),
                        pane.loading,
                        pane.session_status,
                        a.sessions_meta.get(&ambiguous_sid).map(|m| m.status.as_str()),
                        ambiguous_expected_status,
                        ambiguous_err_id,
                        error_items
                    )
                })
                .unwrap_or_else(|e| format!("read_err={e}"));
            format!(
                "{pane_summary} {}",
                describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;
    if needs_login_of(&app, cx, "claude")?
        || account_expired_of(&app, cx, &claude_a_id)?
        || needs_login_of(&app, cx, "codex")?
    {
        return Err(
            "ambiguous 401 auth_check_delayed must not mark claude or codex expired".to_string(),
        );
    }

    stages.mark("claude_a_auth_required");
    fs::write(&claude_turn_mode, "expired\n").map_err(|e| format!("write expired mode: {e}"))?;
    let claude_a_sid = rt.block_on(create_idle_session(
        &client,
        &project_id,
        "claude",
        &claude_a_id,
        "A4 GPUI auth_required claude A",
    ))?;
    wait_for(
        cx,
        "claude A session metadata synced",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, _| {
                a.sessions_meta
                    .get(&claude_a_sid)
                    .is_some_and(|m| m.account_id.as_deref() == Some(claude_a_id.as_str()))
            })
            .unwrap_or(false)
        },
        |cx| describe_session_meta(&app, cx, &claude_a_sid, &claude_a_id),
    )
    .await?;

    let (claude_a_snap, setup_after_expired) = rt.block_on(async {
        client
            .send_session_message(
                &claude_a_sid,
                "trigger explicit auth expiry",
                WhenBusy::Queue,
            )
            .await
            .map_err(|e| format!("send expired message A: {e}"))?;
        let _ = wait_for_turn_failed_notice(&mut notices, &claude_a_sid, "auth_required").await?;
        let snap = client
            .get_session_snapshot(&claude_a_sid, None)
            .await
            .map_err(|e| format!("get claude A snapshot: {e}"))?;
        let setup = client
            .get_setup_status(false)
            .await
            .map_err(|e| format!("get setup after expired: {e}"))?;
        Ok::<_, String>((snap, setup))
    })?;
    let expired_err = find_error_item(&claude_a_snap)?;
    if expired_err.code.as_deref() != Some("auth_required") {
        return Err(format!(
            "expected auth_required for explicit expiry, got {:?}",
            expired_err.code
        ));
    }
    if expired_err.retryable != Some(false) {
        return Err(format!(
            "expected retryable=false for auth_required, got {:?}",
            expired_err.retryable
        ));
    }
    let claude_after_expired = setup_after_expired
        .checks
        .iter()
        .find(|c| c.id == "claude")
        .ok_or_else(|| "claude setup check missing after auth_required".to_string())?;
    if claude_after_expired.logged_in != Some(false) {
        return Err(format!(
            "expected claude logged_in=false after explicit auth_required, got {:?}",
            claude_after_expired.logged_in
        ));
    }

    wait_for(
        cx,
        "DeskApp marks claude A expired from real /ws SessionTurnFailed",
        Duration::from_secs(10),
        |cx| account_expired_of(&app, cx, &claude_a_id).unwrap_or(false),
        |cx| describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id),
    )
    .await?;
    if account_expired_of(&app, cx, &claude_b_id)? {
        return Err("claude B must remain unaffected when only claude A expired".to_string());
    }
    if needs_login_of(&app, cx, "claude")? {
        return Err(
            "claude provider needs_login must stay false while sibling claude B is still Ready"
                .to_string(),
        );
    }
    if needs_login_of(&app, cx, "codex")? {
        return Err("codex must remain unaffected when only claude failed".to_string());
    }

    let thread_items = backend::build_thread_items(&claude_a_snap);
    let now = Instant::now();
    let card = thread_pane::build_thread_working_card_data(
        &claude_a_sid,
        "idle",
        false,
        &thread_items,
        None,
        Some(now),
        Some(now),
        Some(1200),
        false,
        false,
        now + Duration::from_secs(2),
    )
    .ok_or_else(|| "failed real-server turn did not build working card".to_string())?;
    let note = card
        .note
        .ok_or_else(|| "working card note missing".to_string())?;
    if note.lead.as_deref() != Some("프로바이더 로그인이 만료되었습니다.") {
        return Err(format!(
            "unexpected working card lead: {:?} (body={})",
            note.lead, note.body
        ));
    }

    stages.mark("claude_b_auth_required");
    let claude_b_sid = rt.block_on(create_idle_session(
        &client,
        &project_id,
        "claude",
        &claude_b_id,
        "A4 GPUI auth_required claude B",
    ))?;
    wait_for(
        cx,
        "claude B session metadata synced",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, _| {
                a.sessions_meta
                    .get(&claude_b_sid)
                    .is_some_and(|m| m.account_id.as_deref() == Some(claude_b_id.as_str()))
            })
            .unwrap_or(false)
        },
        |cx| describe_session_meta(&app, cx, &claude_b_sid, &claude_b_id),
    )
    .await?;
    rt.block_on(async {
        client
            .send_session_message(
                &claude_b_sid,
                "trigger explicit auth expiry B",
                WhenBusy::Queue,
            )
            .await
            .map_err(|e| format!("send expired message B: {e}"))?;
        let _ = wait_for_turn_failed_notice(&mut notices, &claude_b_sid, "auth_required").await?;
        Ok::<_, String>(())
    })?;
    wait_for(
        cx,
        "DeskApp marks claude B expired and claude provider needs_login",
        Duration::from_secs(10),
        |cx| {
            account_expired_of(&app, cx, &claude_b_id).unwrap_or(false)
                && needs_login_of(&app, cx, "claude").unwrap_or(false)
        },
        |cx| describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id),
    )
    .await?;
    if needs_login_of(&app, cx, "codex")? {
        return Err("codex must remain unaffected when only claude accounts expired".to_string());
    }

    stages.mark("codex_auth_required");
    fs::write(&codex_setup_state, "out\n").map_err(|e| format!("write codex setup state: {e}"))?;
    rt.block_on(async {
        client
            .send_session_message(&codex_sid, "trigger codex auth expiry", WhenBusy::Queue)
            .await
            .map_err(|e| format!("send codex expired message: {e}"))?;
        let _ = wait_for_turn_failed_notice(&mut notices, &codex_sid, "auth_required").await?;
        Ok::<_, String>(())
    })?;
    wait_for(
        cx,
        "DeskApp marks codex expired from real /ws SessionTurnFailed",
        Duration::from_secs(10),
        |cx| {
            account_expired_of(&app, cx, &codex_a_id).unwrap_or(false)
                && needs_login_of(&app, cx, "codex").unwrap_or(false)
        },
        |cx| describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id),
    )
    .await?;

    stages.mark("probe_claude_a_recovery");
    let claude_profile_before = hit_count(&claude_profile_hits);
    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.probe_provider_account(gen_id, claude_a_id.clone()) {
        return Err(
            "connected BackendController::probe_provider_account returned false".to_string(),
        );
    }
    wait_for(
        cx,
        "real probe_provider_account(claude A) + ProviderAccountsLoaded(Ready) + SetupStatusLoaded",
        Duration::from_secs(12),
        |cx| {
            hit_count(&claude_profile_hits) > claude_profile_before
                && hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        a.provider_accounts_state.probing_account_id.is_none()
                            && a.pending_account_reauth_recheck.is_none()
                            && !a.setup_state.loading
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "claude_profile_hits={}>{} claude_setup_hits={}>{} {}",
                hit_count(&claude_profile_hits),
                claude_profile_before,
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;
    if account_expired_of(&app, cx, &claude_a_id)? || needs_login_of(&app, cx, "claude")? {
        return Err(
            "successful ProbeAccount + ProviderAccountsLoaded(Ready) must clear claude A and claude needs_login"
                .to_string(),
        );
    }
    if !account_expired_of(&app, cx, &claude_b_id)? {
        return Err("probing claude A must not clear unprobed sibling claude B expiry".to_string());
    }
    if !needs_login_of(&app, cx, "codex")? || !account_expired_of(&app, cx, &codex_a_id)? {
        return Err(
            "probing claude A must not clear the unprobed codex expiry even though codex is Ready"
                .to_string(),
        );
    }

    stages.mark("probe_codex_a_recovery");
    let codex_profile_before = hit_count(&codex_profile_hits);
    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.probe_provider_account(gen_id, codex_a_id.clone()) {
        return Err("connected probe_provider_account(codex A) returned false".to_string());
    }
    wait_for(
        cx,
        "real probe_provider_account(codex A) recovery",
        Duration::from_secs(12),
        |cx| {
            hit_count(&codex_profile_hits) > codex_profile_before
                && hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        a.provider_accounts_state.probing_account_id.is_none()
                            && a.pending_account_reauth_recheck.is_none()
                            && !a.setup_state.loading
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "codex_profile_hits={}>{} claude_setup_hits={}>{} {}",
                hit_count(&codex_profile_hits),
                codex_profile_before,
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;
    if needs_login_of(&app, cx, "codex")? || account_expired_of(&app, cx, &codex_a_id)? {
        return Err("probing codex A must clear codex needs_login".to_string());
    }

    stages.mark("historical_thread_non_replay");
    wait_for(
        cx,
        "project and claude A session synced in task_pane before SelectSession",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                a.projects.iter().any(|p| p.id == project_id)
                    && a.task_pane.read(cx).sessions.iter().any(|s| {
                        s.id == claude_a_sid && s.project_id.as_deref() == Some(project_id.as_str())
                    })
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                let has_project = a.projects.iter().any(|p| p.id == project_id);
                let pane_session = a
                    .task_pane
                    .read(cx)
                    .sessions
                    .iter()
                    .find(|s| s.id == claude_a_sid)
                    .map(|s| s.project_id.clone());
                format!(
                    "has_project={has_project} total_projects={} pane_session_project={pane_session:?}",
                    a.projects.len()
                )
            })
            .unwrap_or_else(|e| format!("read_err={e}"))
        },
    )
    .await?;
    let _ = ui_tx.try_send(BackendMsg::SelectSession(claude_a_sid.clone()));
    wait_for(
        cx,
        "historical claude A ThreadLoaded from real server",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                pane.session_id.as_deref() == Some(claude_a_sid.as_str())
                    && !pane.loading
                    && !pane.items.is_empty()
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                format!(
                    "center_mode={:?} active_sid_match={} pane_sid_match={} loading={} items={} pane_error={:?}",
                    a.center_mode,
                    a.active_session_id.as_deref() == Some(claude_a_sid.as_str()),
                    pane.session_id.as_deref() == Some(claude_a_sid.as_str()),
                    pane.loading,
                    pane.items.len(),
                    pane.error_message
                )
            })
            .unwrap_or_else(|e| format!("read_err={e}"))
        },
    )
    .await?;
    if needs_login_of(&app, cx, "claude")? || account_expired_of(&app, cx, &claude_a_id)? {
        return Err(
            "re-opening historical ThreadLoaded with past auth_required must not re-mark claude"
                .to_string(),
        );
    }

    stages.mark("auto_session_provider_race");

    let auto_sid = "sess-auto-provider-race".to_string();
    app.update(cx, |a, cx| {
        a.sessions_meta
            .insert(auto_sid.clone(), unresolved_session_meta());
        a.handle_backend_msg(
            BackendMsg::SessionTurnFailed {
                connection: gen_id,
                session_id: auto_sid.clone(),
                error_code: Some("auth_required".to_string()),
            },
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("auto session failed msg: {e}"))?;
    if needs_login_of(&app, cx, "claude")? {
        return Err("unknown-provider auto session must wait for provider resolution".to_string());
    }

    app.update(cx, |a, cx| {
        let current_thread_gen = a.thread_gen.load(Ordering::Relaxed);
        a.active_session_id = Some(auto_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&auto_sid, current_thread_gen, "claude", 2),
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("resolve auto session: {e}"))?;
    if !needs_login_of(&app, cx, "claude")? {
        return Err(
            "pending live SessionTurnFailed for auto session must mark claude once ThreadLoaded resolves provider"
                .to_string(),
        );
    }

    stages.mark("probe_provider_level_recovery");
    let claude_profile_before = hit_count(&claude_profile_hits);
    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.probe_provider_account(gen_id, claude_a_id.clone()) {
        return Err("probe_provider_account for provider-level expiry returned false".to_string());
    }
    wait_for(
        cx,
        "provider-level claude expiry cleared by real probe_provider_account + ProviderAccountsLoaded",
        Duration::from_secs(12),
        |cx| {
            hit_count(&claude_profile_hits) > claude_profile_before
                && hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        a.provider_accounts_state.probing_account_id.is_none()
                            && a.pending_account_reauth_recheck.is_none()
                            && !a.setup_state.loading
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "claude_profile_hits={}>{} claude_setup_hits={}>{} {}",
                hit_count(&claude_profile_hits),
                claude_profile_before,
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;
    if needs_login_of(&app, cx, "claude")? {
        return Err(
            "successful ProbeAccount + ProviderAccountsLoaded(Ready) must clear provider-level claude needs_login"
                .to_string(),
        );
    }
    if !account_expired_of(&app, cx, &claude_b_id)? {
        return Err(
            "provider-level claude probe recovery must still preserve unprobed claude B expiry"
                .to_string(),
        );
    }

    let auto_setup_sid = "sess-auto-setup-recovery".to_string();
    app.update(cx, |a, cx| {
        a.sessions_meta
            .insert(auto_setup_sid.clone(), unresolved_session_meta());
        a.handle_backend_msg(
            BackendMsg::SessionTurnFailed {
                connection: gen_id,
                session_id: auto_setup_sid.clone(),
                error_code: Some("auth_required".to_string()),
            },
            &session_slot,
            cx,
        );
        let current_thread_gen = a.thread_gen.load(Ordering::Relaxed);
        a.active_session_id = Some(auto_setup_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&auto_setup_sid, current_thread_gen, "claude", 3),
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("auto setup session: {e}"))?;
    if !needs_login_of(&app, cx, "claude")? {
        return Err(
            "expected claude needs_login=true before SetupStatusLoaded recovery".to_string(),
        );
    }

    stages.mark("setup_status_recovery");
    fs::write(&claude_setup_state, "in\n").map_err(|e| format!("write claude setup in: {e}"))?;
    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.fetch_setup_status(gen_id, true) {
        return Err("fetch_setup_status(refresh=true) returned false".to_string());
    }
    wait_for(
        cx,
        "real SetupStatusLoaded(Ok, logged_in=true) clears claude needs_login",
        Duration::from_secs(12),
        |cx| {
            hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        !a.setup_state.loading
                            && a.setup_state.status.as_ref().is_some_and(|s| {
                                s.checks.iter().any(|c| {
                                    c.id == "claude"
                                        && c.state == SetupCheckState::Ok
                                        && c.logged_in == Some(true)
                                })
                            })
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "claude_setup_hits={}>{} {}",
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_accounts_and_setup(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;
    if needs_login_of(&app, cx, "claude")? {
        return Err(
            "SetupStatusLoaded(Ok, logged_in=true) must clear claude needs_login".to_string(),
        );
    }

    stages.mark("probe_pending_scoping");

    fs::write(&claude_setup_state, "out\n").map_err(|e| format!("write claude setup out: {e}"))?;
    fs::write(&codex_setup_state, "out\n").map_err(|e| format!("write codex setup out: {e}"))?;
    let recovered_sid = "sess-auto-before-recovery".to_string();
    let codex_pending_sid = "sess-auto-codex-across-claude-recovery".to_string();
    app.update(cx, |a, cx| {
        for sid in [&recovered_sid, &codex_pending_sid] {
            a.sessions_meta
                .insert(sid.clone(), unresolved_session_meta());
            a.handle_backend_msg(
                BackendMsg::SessionTurnFailed {
                    connection: gen_id,
                    session_id: sid.clone(),
                    error_code: Some("auth_required".to_string()),
                },
                &session_slot,
                cx,
            );
        }
    })
    .map_err(|e| format!("queue pending before probe recovery: {e}"))?;

    let claude_profile_before = hit_count(&claude_profile_hits);
    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.probe_provider_account(gen_id, claude_a_id.clone()) {
        return Err("probe_provider_account before pending resolution returned false".to_string());
    }
    wait_for(
        cx,
        "real probe_provider_account(claude A) for pending recovery scoping",
        Duration::from_secs(12),
        |cx| {
            hit_count(&claude_profile_hits) > claude_profile_before
                && hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        a.provider_accounts_state.probing_account_id.is_none()
                            && a.pending_account_reauth_recheck.is_none()
                            && !a.setup_state.loading
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "claude_profile_hits={}>{} claude_setup_hits={}>{} {}",
                hit_count(&claude_profile_hits),
                claude_profile_before,
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;

    app.update(cx, |a, cx| {
        let current_thread_gen = a.thread_gen.load(Ordering::Relaxed);
        a.active_session_id = Some(recovered_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&recovered_sid, current_thread_gen, "claude", 4),
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("resolve recovered claude sid: {e}"))?;
    if needs_login_of(&app, cx, "claude")? {
        return Err(
            "pending unresolved auth_required from before a successful probe recovery must not re-mark claude"
                .to_string(),
        );
    }

    app.update(cx, |a, cx| {
        let current_thread_gen = a.thread_gen.load(Ordering::Relaxed);
        a.active_session_id = Some(codex_pending_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&codex_pending_sid, current_thread_gen, "codex", 5),
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("resolve pending codex sid: {e}"))?;
    if !needs_login_of(&app, cx, "codex")? {
        return Err(
            "claude probe recovery must not erase an unresolved pending auth_required that later resolves to codex"
                .to_string(),
        );
    }
    if needs_login_of(&app, cx, "claude")? {
        return Err("codex pending resolution must not mark claude".to_string());
    }

    let codex_profile_before = hit_count(&codex_profile_hits);
    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.probe_provider_account(gen_id, codex_a_id.clone()) {
        return Err(
            "probe_provider_account(codex A) after pending resolution returned false".to_string(),
        );
    }
    wait_for(
        cx,
        "codex A probe recovery after pending resolution",
        Duration::from_secs(12),
        |cx| {
            hit_count(&codex_profile_hits) > codex_profile_before
                && hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        a.provider_accounts_state.probing_account_id.is_none()
                            && a.pending_account_reauth_recheck.is_none()
                            && !a.setup_state.loading
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "codex_profile_hits={}>{} claude_setup_hits={}>{} {}",
                hit_count(&codex_profile_hits),
                codex_profile_before,
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_auth_expiry(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;
    if needs_login_of(&app, cx, "codex")? {
        return Err("codex probe recovery must clear codex needs_login".to_string());
    }

    stages.mark("setup_pending_scoping");

    fs::write(&claude_setup_state, "in\n").map_err(|e| format!("write claude setup in 2: {e}"))?;
    fs::write(&codex_setup_state, "out\n").map_err(|e| format!("write codex setup out 2: {e}"))?;
    let setup_claude_sid = "sess-auto-claude-before-setup-recovery".to_string();
    let setup_codex_sid = "sess-auto-codex-before-setup-recovery".to_string();
    app.update(cx, |a, cx| {
        for sid in [&setup_claude_sid, &setup_codex_sid] {
            a.sessions_meta
                .insert(sid.clone(), unresolved_session_meta());
            a.handle_backend_msg(
                BackendMsg::SessionTurnFailed {
                    connection: gen_id,
                    session_id: sid.clone(),
                    error_code: Some("auth_required".to_string()),
                },
                &session_slot,
                cx,
            );
        }
    })
    .map_err(|e| format!("queue pending before setup recovery: {e}"))?;

    let claude_setup_before = hit_count(&claude_setup_hits);
    if !backend_ctrl.fetch_setup_status(gen_id, true) {
        return Err("fetch_setup_status for pending scoping returned false".to_string());
    }
    wait_for(
        cx,
        "real SetupStatusLoaded(claude Ok, codex logged_in=false)",
        Duration::from_secs(12),
        |cx| {
            hit_count(&claude_setup_hits) > claude_setup_before
                && app
                    .read_with(cx, |a, _| {
                        !a.setup_state.loading
                            && a.setup_state.status.as_ref().is_some_and(|s| {
                                s.checks.iter().any(|c| {
                                    c.id == "claude"
                                        && c.state == SetupCheckState::Ok
                                        && c.logged_in == Some(true)
                                }) && s
                                    .checks
                                    .iter()
                                    .any(|c| c.id == "codex" && c.logged_in == Some(false))
                            })
                    })
                    .unwrap_or(false)
        },
        |cx| {
            format!(
                "claude_setup_hits={}>{} {}",
                hit_count(&claude_setup_hits),
                claude_setup_before,
                describe_accounts_and_setup(&app, cx, &claude_a_id, &claude_b_id, &codex_a_id)
            )
        },
    )
    .await?;

    app.update(cx, |a, cx| {
        let current_thread_gen = a.thread_gen.load(Ordering::Relaxed);
        a.active_session_id = Some(setup_claude_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&setup_claude_sid, current_thread_gen, "claude", 6),
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("resolve setup claude sid: {e}"))?;
    if needs_login_of(&app, cx, "claude")? {
        return Err(
            "pending auth_required resolved to claude after SetupStatusLoaded claude recovery must not re-mark claude"
                .to_string(),
        );
    }

    app.update(cx, |a, cx| {
        let current_thread_gen = a.thread_gen.load(Ordering::Relaxed);
        a.active_session_id = Some(setup_codex_sid.clone());
        a.handle_backend_msg(
            resolved_thread_loaded(&setup_codex_sid, current_thread_gen, "codex", 7),
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("resolve setup codex sid: {e}"))?;
    if !needs_login_of(&app, cx, "codex")? {
        return Err(
            "SetupStatusLoaded claude recovery must not erase pending auth_required that resolves to codex"
                .to_string(),
        );
    }
    if needs_login_of(&app, cx, "claude")? {
        return Err(
            "codex pending resolution after setup recovery must not mark claude".to_string(),
        );
    }

    stages.mark("login_again_card");
    let (login_provider_id, login_provider_label) = app
        .read_with(cx, |a, _| {
            let kind = a
                .provider_accounts_state
                .accounts
                .iter()
                .find(|entry| entry.account.id == claude_a_id)
                .map(|entry| entry.account.provider_kind.clone())
                .ok_or_else(|| format!("missing seeded account {claude_a_id}"))?;
            let label = a.provider_registry.display_name(&kind);
            Ok::<_, String>((kind, label))
        })
        .map_err(|e| format!("read provider metadata: {e}"))??;
    let expected_login_title = format!("{login_provider_label} 로그인이 만료됐어요");
    fs::write(&claude_turn_mode, "expired\n").map_err(|e| format!("write expired mode: {e}"))?;
    let again_sid = rt.block_on(create_idle_session(
        &client,
        &project_id,
        &login_provider_id,
        &claude_a_id,
        "login again card",
    ))?;
    wait_for(
        cx,
        "the new conversation is listed before it is opened",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                a.sessions_meta.contains_key(&again_sid)
                    && a.task_pane
                        .read(cx)
                        .sessions
                        .iter()
                        .any(|s| s.id == again_sid)
            })
            .unwrap_or(false)
        },
        |_| format!("session={again_sid}"),
    )
    .await?;
    let _ = ui_tx.try_send(BackendMsg::SelectSession(again_sid.clone()));
    rt.block_on(async {
        client
            .send_session_message(&again_sid, "finish the report", WhenBusy::Queue)
            .await
            .map_err(|e| format!("send message before expiry: {e}"))?;
        wait_for_turn_failed_notice(&mut notices, &again_sid, "auth_required")
            .await
            .map(|_| ())
    })?;
    wait_for(
        cx,
        "the expired login card is offered in the conversation",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                pane.session_id.as_deref() == Some(again_sid.as_str())
                    && pane.current_login_again().is_some_and(|view| {
                        !view.signed_in
                            && !view.busy
                            && view.blocked.is_none()
                            && view.title == expected_login_title
                            && view.action == "다시 로그인"
                            && view.detail.starts_with("auth_required · ")
                    })
            })
            .unwrap_or(false)
        },
        |cx| describe_login_card(&app, cx),
    )
    .await?;
    let login_requests_before = backend_ctrl.login_command_request_count();
    let busy_after_press = app
        .update(cx, |a, cx| {
            a.thread_pane.update(cx, |pane, cx| {
                pane.set_composer_prefill("half written reply", cx);
                let view = pane.current_login_again().expect("expired login card");
                pane.press_login_again(&view, cx);
                let busy = pane.current_login_again().is_some_and(|v| v.busy);
                pane.press_login_again(&view, cx);
                busy
            })
        })
        .map_err(|e| format!("press the login button: {e}"))?;
    if !busy_after_press {
        return Err("the login button must lock busy immediately on press".to_string());
    }
    wait_for(
        cx,
        "the button opens the model settings with the login command",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                a.settings_open
                    && a.settings_page
                        == crate::SettingsPage::Native(crate::settings_pane::SettingsTab::Models)
                    && a.provider_accounts_state.login_command.is_some()
                    && a.thread_pane
                        .read(cx)
                        .current_login_again()
                        .is_some_and(|v| !v.busy)
            })
            .unwrap_or(false)
        },
        |cx| describe_login_card(&app, cx),
    )
    .await?;
    let login_requests_sent = backend_ctrl.login_command_request_count() - login_requests_before;
    if login_requests_sent != 1 {
        return Err(format!(
            "double-clicking login again must issue exactly 1 login_command request, got {login_requests_sent}"
        ));
    }
    let claude_a_login = data_dir
        .join("profiles")
        .join(&claude_a_id)
        .join("authenticated");
    fs::remove_file(&claude_a_login).map_err(|e| format!("sign claude A out: {e}"))?;
    let probed_before = hit_count(&claude_profile_hits);
    if !backend_ctrl.probe_provider_account(gen_id, claude_a_id.clone()) {
        return Err("probe_provider_account while still signed out returned false".to_string());
    }
    wait_for(
        cx,
        "a check that still finds no login keeps the card expired",
        Duration::from_secs(12),
        |cx| {
            hit_count(&claude_profile_hits) > probed_before
                && app
                    .read_with(cx, |a, cx| {
                        a.provider_accounts_state.probing_account_id.is_none()
                            && a.pending_account_reauth_recheck.is_none()
                            && a.provider_accounts_state.accounts.iter().any(|entry| {
                                entry.account.id == claude_a_id
                                    && entry.status.auth_state != AccountAuthState::Ready
                            })
                            && a.thread_pane
                                .read(cx)
                                .current_login_again()
                                .is_some_and(|view| !view.signed_in)
                    })
                    .unwrap_or(false)
        },
        |cx| describe_login_card(&app, cx),
    )
    .await?;
    fs::write(&claude_a_login, "claude-a@example.com\n")
        .map_err(|e| format!("sign claude A in: {e}"))?;
    if !backend_ctrl.probe_provider_account(gen_id, claude_a_id.clone()) {
        return Err("probe_provider_account after signing in again returned false".to_string());
    }
    wait_for(
        cx,
        "after the login the card offers to send this request again",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let pane = a.thread_pane.read(cx);
                pane.composer.text() == "half written reply"
                    && pane.current_login_again().is_some_and(|view| {
                        view.signed_in
                            && view.title == "다시 로그인했어요"
                            && view.action == "이 요청만 다시 시도"
                    })
            })
            .unwrap_or(false)
        },
        |cx| describe_login_card(&app, cx),
    )
    .await?;
    let asked = rt
        .block_on(client.get_session_snapshot(&again_sid, None))
        .map_err(|e| format!("read the conversation after login: {e}"))?;
    let asked = backend::build_thread_items(&asked)
        .iter()
        .filter(|item| item.role_kind == thread_pane::ThreadRoleKind::User)
        .count();
    if asked != 1 {
        return Err(format!("nothing may be sent without a press, sent {asked}"));
    }

    stages.mark("login_again_addon_off");
    let shown_when_switched_off = app
        .update(cx, |a, cx| {
            let prev = a.provider_accounts_state.is_b_off;
            a.provider_accounts_state.is_b_off = true;
            a.sync_session_login(cx);
            let shown = a.thread_pane.read(cx).current_login_again().is_some();
            a.provider_accounts_state.is_b_off = prev;
            a.sync_session_login(cx);
            shown
        })
        .map_err(|e| format!("switch the login card off: {e}"))?;
    if shown_when_switched_off {
        return Err("the login card must be gone while the add-on is switched off".to_string());
    }

    let patched_default_auto = rt
        .block_on(client.patch_settings_document(&json!({ "autonomy": { "default": "auto" } })))
        .map_err(|e| format!("PATCH /api/settings default=auto: {e}"))?;
    if patched_default_auto.autonomy.default != "auto" {
        return Err(format!(
            "expected patched settings default 'auto', got {:?}",
            patched_default_auto.autonomy.default
        ));
    }
    let patched_project = rt
        .block_on(client.patch_project_settings(
            &project_id,
            &desk_protocol::ProjectSettingsPatch {
                autonomy: Some(Some("read_only".to_string())),
                ..Default::default()
            },
        ))
        .map_err(|e| format!("PATCH /api/projects/{project_id} autonomy=read_only: {e}"))?;
    let real_snapshot = rt
        .block_on(client.get_snapshot())
        .map_err(|e| format!("GET /api/snapshot after autonomy patch: {e}"))?;
    let real_settings_auto = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("GET /api/settings after autonomy patch: {e}"))?;
    if real_settings_auto.autonomy.default != "auto" {
        return Err(format!(
            "expected persisted GET /api/settings default 'auto', got {:?}",
            real_settings_auto.autonomy.default
        ));
    }
    let snap_proj_autonomy = real_snapshot
        .projects
        .iter()
        .find(|p| p.id == project_id)
        .and_then(|p| p.autonomy.as_deref());
    if snap_proj_autonomy != Some("read_only") {
        return Err(format!(
            "expected GET /api/snapshot project autonomy 'read_only' (patch={patched_project:?}), got {snap_proj_autonomy:?}"
        ));
    }
    let real_state = realtime.replace_snapshot(real_snapshot);
    let project_session_sid = "sess-real-project-autonomy".to_string();
    let projectless_session_sid = "sess-real-projectless-autonomy".to_string();
    let real_autonomy_project_id = project_id.clone();
    app.update(cx, |a, cx| {
        a.apply_desk_state(real_state, None, &session_slot, cx);
        let t_gen = a.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
        a.active_session_id = Some(project_session_sid.clone());
        a.handle_backend_msg(
            BackendMsg::ThreadLoaded {
                session_id: project_session_sid.clone(),
                generation: t_gen,
                result: Ok(ThreadLoadedPayload {
                    title: "Project Autonomy Thread".to_string(),
                    status: "idle".to_string(),
                    provider: "claude".to_string(),
                    host_login_in_use: None,
                    autonomy: None,
                    effective_autonomy: None,
                    limit_resume: None,
                    limit_notification: None,
                    latest_turn_id: None,
                    latest_limit_resets_at: None,
                    item_error_resets_at: HashMap::new(),
                    latest_turn_plan: None,
                    plans_by_turn: HashMap::new(),
                    project_id: Some(real_autonomy_project_id.clone()),
                    archived: false,
                    af_bound: false,
                    project_archived: false,
                    items: Vec::new(),
                    item_thread_ids: HashMap::new(),
                    rail_meta_by_item_id: HashMap::new(),
                    has_more_before: false,
                    side_chat_deliveries: HashMap::new(),
                    side_chat_completed_answer: None,
                    forked_from: None,
                    last_user_prompt: None,
                    seq: 1,
                    work_items: Vec::new(),
                    raw_item_count: 0,
                    subagents: None,
                    user_questions: Vec::new(),
                    followups: None,
                }),
            },
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("apply real snapshot and project thread: {e}"))?;
    let project_badge = app
        .read_with(cx, |a, cx| a.thread_pane.read(cx).session_autonomy)
        .map_err(|e| format!("read project autonomy badge: {e}"))?;
    if project_badge != Some(crate::ui_components::nara::NaraAutonomyLevel::ReadOnly) {
        return Err(format!(
            "expected real server project autonomy badge ReadOnly, got {project_badge:?}"
        ));
    }

    let real_settings_full = rt
        .block_on(client.patch_settings_document(&json!({ "autonomy": { "default": "full" } })))
        .map_err(|e| format!("PATCH /api/settings default=full: {e}"))?;
    if real_settings_full.autonomy.default != "full" {
        return Err(format!(
            "expected patched settings default 'full', got {:?}",
            real_settings_full.autonomy.default
        ));
    }
    let persisted_settings_full = rt
        .block_on(client.get_settings_document())
        .map_err(|e| format!("GET /api/settings default=full: {e}"))?;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::SettingsDocumentLoaded {
                connection: gen_id,
                from_patch: false,
                lang_seq: None,
                install_origin_recovery_seq: None,
                factory_request: 0,
                self_improvement_request: 0,
                result: Ok(Box::new(persisted_settings_full.clone())),
            },
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("deliver real SettingsDocumentLoaded full (project): {e}"))?;
    let project_badge_after_global = app
        .read_with(cx, |a, cx| a.thread_pane.read(cx).session_autonomy)
        .map_err(|e| format!("read project autonomy badge after global change: {e}"))?;
    if project_badge_after_global != Some(crate::ui_components::nara::NaraAutonomyLevel::ReadOnly) {
        return Err(format!(
            "project override badge must remain ReadOnly after global default=full, got {project_badge_after_global:?}"
        ));
    }

    app.update(cx, |a, cx| {
        let t_gen = a.thread_gen.fetch_add(1, Ordering::Relaxed) + 1;
        a.active_session_id = Some(projectless_session_sid.clone());
        a.handle_backend_msg(
            BackendMsg::ThreadLoaded {
                session_id: projectless_session_sid.clone(),
                generation: t_gen,
                result: Ok(ThreadLoadedPayload {
                    title: "Projectless Autonomy Thread".to_string(),
                    status: "idle".to_string(),
                    provider: "claude".to_string(),
                    host_login_in_use: None,
                    autonomy: None,
                    effective_autonomy: None,
                    limit_resume: None,
                    limit_notification: None,
                    latest_turn_id: None,
                    latest_limit_resets_at: None,
                    item_error_resets_at: HashMap::new(),
                    latest_turn_plan: None,
                    plans_by_turn: HashMap::new(),
                    project_id: None,
                    archived: false,
                    af_bound: false,
                    project_archived: false,
                    items: Vec::new(),
                    item_thread_ids: HashMap::new(),
                    rail_meta_by_item_id: HashMap::new(),
                    has_more_before: false,
                    side_chat_deliveries: HashMap::new(),
                    side_chat_completed_answer: None,
                    forked_from: None,
                    last_user_prompt: None,
                    seq: 2,
                    work_items: Vec::new(),
                    raw_item_count: 0,
                    subagents: None,
                    user_questions: Vec::new(),
                    followups: None,
                }),
            },
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("load projectless thread: {e}"))?;
    let projectless_badge_full = app
        .read_with(cx, |a, cx| a.thread_pane.read(cx).session_autonomy)
        .map_err(|e| format!("read projectless autonomy badge (full): {e}"))?;
    if projectless_badge_full != Some(crate::ui_components::nara::NaraAutonomyLevel::Full) {
        return Err(format!(
            "projectless session must show real server default Full, got {projectless_badge_full:?}"
        ));
    }

    let real_settings_auto_2 = rt
        .block_on(client.patch_settings_document(&json!({ "autonomy": { "default": "auto" } })))
        .map_err(|e| format!("PATCH /api/settings default=auto (2): {e}"))?;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::SettingsDocumentLoaded {
                connection: gen_id,
                from_patch: true,
                lang_seq: None,
                install_origin_recovery_seq: None,
                factory_request: 0,
                self_improvement_request: 0,
                result: Ok(Box::new(real_settings_auto_2)),
            },
            &session_slot,
            cx,
        );
    })
    .map_err(|e| format!("deliver real SettingsDocumentLoaded auto (projectless): {e}"))?;
    let projectless_badge_auto = app
        .read_with(cx, |a, cx| a.thread_pane.read(cx).session_autonomy)
        .map_err(|e| format!("read projectless autonomy badge (auto): {e}"))?;
    if projectless_badge_auto != Some(crate::ui_components::nara::NaraAutonomyLevel::Auto) {
        return Err(format!(
            "projectless session badge must live-update to Auto after real settings patch, got {projectless_badge_auto:?}"
        ));
    }

    let captured_relogin = Arc::new(Mutex::new(Vec::<String>::new()));
    let captured_relogin_cb = Arc::clone(&captured_relogin);
    let callbacks = app
        .update(cx, |a, cx| {
            let pane_entity = a.thread_pane.clone();
            let captured = a.thread_pane.update(cx, |pane, _| {
                pane.on_connect_provider = Some(Arc::new(move |pid| {
                    captured_relogin_cb.lock().expect("relogin log").push(pid);
                }));
                pane.set_session_provider(Some("claude".to_string()));
                pane.session_status = "stopped".to_string();
                pane.set_items(
                    setup_claude_sid.clone(),
                    vec![crate::thread_pane::ThreadItemView {
                        id: "journey-stop-err".to_string(),
                        badge: "오류".to_string(),
                        role_kind: crate::thread_pane::ThreadRoleKind::Error,
                        body: "attach_stalled|HTTP: 503".to_string(),
                        meta: None,
                        error_summary: None,
                        file_evidence: None,
                        genui_blocks: None,
                    }],
                );
                let card = pane
                    .build_working_card_data(std::time::Instant::now())
                    .ok_or_else(|| {
                        "stopped journey thread must produce working card".to_string()
                    })?;
                if card.visual_state != crate::working_card::WorkingVisualState::Stopped {
                    return Err("stopped journey thread must use Stopped visual state".to_string());
                }
                let body = card
                    .note
                    .as_ref()
                    .map(|n| n.body.as_str())
                    .unwrap_or_default();
                if !body.contains("진행이 없어서 멈췄어요.")
                    || !body.contains("HTTP: 503")
                    || body.contains("attach_stalled")
                {
                    return Err(format!("unexpected stopped card note body: {body}"));
                }
                if pane.is_working_card_dismissed() {
                    return Err("stopped card must not be dismissed before on_dismiss".to_string());
                }
                Ok::<Option<String>, String>(pane.relogin_provider_id())
            })?;
            Ok::<_, String>(
                crate::thread_pane::ThreadPane::build_working_card_callbacks_for_provider(
                    pane_entity,
                    captured,
                ),
            )
        })
        .map_err(|e| format!("verify live thread pane behavior: {e}"))??;
    app.update(cx, |a, cx| {
        a.thread_pane.update(cx, |pane, _| {
            pane.set_session_provider(Some("codex".to_string()));
        });
        if let Some(on_relogin) = callbacks.on_relogin.as_ref() {
            on_relogin(cx);
        }
        if let Some(on_dismiss) = callbacks.on_dismiss.as_ref() {
            on_dismiss(cx);
        }
    })
    .map_err(|e| format!("invoke working card callbacks: {e}"))?;
    let dismissed_after_click = app
        .read_with(cx, |a, cx| {
            a.thread_pane.read(cx).is_working_card_dismissed()
        })
        .map_err(|e| format!("read dismissed state after on_dismiss: {e}"))?;
    if !dismissed_after_click {
        return Err("on_dismiss must hide the current working card".to_string());
    }
    app.update(cx, |a, cx| {
        a.thread_pane.update(cx, |pane, cx| {
            pane.session_status = "running".to_string();
            pane.sync_working_timer(cx);
            pane.session_status = "stopped".to_string();
        });
    })
    .map_err(|e| format!("start next turn after dismiss: {e}"))?;
    let dismissed_after_new_turn = app
        .read_with(cx, |a, cx| {
            a.thread_pane.read(cx).is_working_card_dismissed()
        })
        .map_err(|e| format!("read dismissed state after new turn: {e}"))?;
    if dismissed_after_new_turn {
        return Err("new turn must reset working card dismissal state".to_string());
    }
    if captured_relogin.lock().expect("relogin log").as_slice() != ["claude"] {
        return Err(format!(
            "expected captured relogin provider [claude], got {:?}",
            captured_relogin.lock().expect("relogin log")
        ));
    }

    let real_resolved_from_server = rt
        .block_on(client.list_resolved_inbox(50))
        .map_err(|e| format!("GET /api/inbox?status=resolved&limit=50: {e}"))?;
    let real_snapshot_for_inbox = rt
        .block_on(client.get_snapshot())
        .map_err(|e| format!("GET /api/snapshot for inbox persistence check: {e}"))?;
    if real_snapshot_for_inbox
        .inbox
        .iter()
        .any(|it| it.status == desk_protocol::InboxItemStatus::Resolved)
    {
        return Err("expected GET /api/snapshot inbox to exclude resolved items".to_string());
    }
    let live_session_sid = real_snapshot_for_inbox
        .sessions
        .first()
        .map(|s| s.id.clone())
        .ok_or_else(|| "expected at least one real live session in snapshot".to_string())?;
    let real_resolved_count = real_resolved_from_server.len();

    let resolved_live: desk_protocol::InboxItem = serde_json::from_value(json!({
        "id": "inb-r-live",
        "kind": "approval",
        "status": "resolved",
        "priority": "normal",
        "title": "라이브 세션 승인 완료",
        "projectId": "proj-live",
        "sessionId": live_session_sid,
        "resolvedAt": "2026-12-27T01:30:00Z"
    }))
    .map_err(|e| format!("build resolved_live: {e}"))?;
    let resolved_deleted: desk_protocol::InboxItem = serde_json::from_value(json!({
        "id": "inb-r-deleted",
        "kind": "approval",
        "status": "resolved",
        "priority": "normal",
        "title": "삭제된 세션 승인 완료",
        "projectId": "proj-live",
        "sessionId": "sess-deleted-missing"
    }))
    .map_err(|e| format!("build resolved_deleted: {e}"))?;
    let resolved_blank: desk_protocol::InboxItem = serde_json::from_value(json!({
        "id": "inb-r-blank",
        "kind": "approval",
        "status": "resolved",
        "priority": "normal",
        "title": "공백 세션 승인 완료",
        "projectId": "   ",
        "sessionId": "   "
    }))
    .map_err(|e| format!("build resolved_blank: {e}"))?;
    let resolved_stale_gen: desk_protocol::InboxItem = serde_json::from_value(json!({
        "id": "inb-r-stale-gen",
        "kind": "approval",
        "status": "resolved",
        "priority": "normal",
        "title": "이전 세대 응답"
    }))
    .map_err(|e| format!("build resolved_stale_gen: {e}"))?;
    let resolved_stale_seq: desk_protocol::InboxItem = serde_json::from_value(json!({
        "id": "inb-r-stale-seq",
        "kind": "approval",
        "status": "resolved",
        "priority": "normal",
        "title": "이전 순번 응답"
    }))
    .map_err(|e| format!("build resolved_stale_seq: {e}"))?;
    let question_proto: desk_protocol::InboxItem = serde_json::from_value(json!({
        "id": "inb-q-live",
        "kind": "question",
        "status": "open",
        "priority": "normal",
        "title": "질문 항목",
        "sessionId": live_session_sid,
        "itemId": "item-q-1",
        "requestId": "req-q-1",
        "questions": [
            {
                "id": "q1",
                "header": "확인",
                "question": "계속할까요?",
                "options": [
                    { "id": "opt-1", "label": "예", "description": "진행" }
                ]
            }
        ]
    }))
    .map_err(|e| format!("build question_proto: {e}"))?;
    let question_meta =
        crate::session_question_card::SessionQuestionMeta::from_inbox_item(&question_proto)
            .ok_or_else(|| "expected valid SessionQuestionMeta for question_proto".to_string())?;

    let verified_sids: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let verified_sids_cb = Arc::clone(&verified_sids);
    let snap_seq = real_snapshot_for_inbox.seq;
    let snap_inbox = real_snapshot_for_inbox.inbox.clone();

    app.update(cx, |a, cx| {
        a.inbox_pane.update(cx, |pane, _| {
            pane.set_on_verify_sent(Some(Arc::new(move |sid| {
                verified_sids_cb.lock().expect("verified_sids").push(sid);
            })));
        });
        a.handle_backend_msg(
            BackendMsg::ResolvedInboxLoaded {
                generation: gen_id,
                request_seq: 1,
                result: Ok(real_resolved_from_server),
            },
            &session_slot,
            cx,
        );
        if a.inbox_pane.read(cx).sent_items.len() != real_resolved_count {
            return Err(format!(
                "expected real resolved inbox count {real_resolved_count}, got {}",
                a.inbox_pane.read(cx).sent_items.len()
            ));
        }
        a.handle_backend_msg(
            BackendMsg::ResolvedInboxLoaded {
                generation: gen_id,
                request_seq: 2,
                result: Ok(vec![resolved_live, resolved_deleted, resolved_blank]),
            },
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ResolvedInboxLoaded {
                generation: gen_id.wrapping_sub(1),
                request_seq: 99,
                result: Ok(vec![resolved_stale_gen]),
            },
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::ResolvedInboxLoaded {
                generation: gen_id,
                request_seq: 1,
                result: Ok(vec![resolved_stale_seq]),
            },
            &session_slot,
            cx,
        );
        a.handle_backend_msg(
            BackendMsg::StateUpdated(Box::new(desk_protocol::DeskState {
                snapshot: Some(real_snapshot_for_inbox),
                inbox: snap_inbox,
                last_seq: snap_seq,
                connection: desk_protocol::ConnectionState::Open,
                resync_count: 0,
                last_error: None,
            })),
            &session_slot,
            cx,
        );
        let q_item = crate::inbox_pane::InboxItemView {
            id: "inb-q-live".to_string(),
            kind: "question".to_string(),
            status: "open".to_string(),
            priority: "normal".to_string(),
            title: "질문 항목".to_string(),
            body: String::new(),
            project_id: None,
            session_id: Some(live_session_sid.clone()),
            request_id: Some("req-q-1".to_string()),
            is_factory_paused: false,
        };
        let a_item = crate::inbox_pane::InboxItemView {
            id: "inb-a-live".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "normal".to_string(),
            title: "승인 항목".to_string(),
            body: "실행 승인 요청".to_string(),
            project_id: None,
            session_id: Some(live_session_sid.clone()),
            request_id: Some("req-a-1".to_string()),
            is_factory_paused: false,
        };
        let mut stale_item = a_item.clone();
        stale_item.request_id = Some("req-a-stale".to_string());

        a.inbox_pane.update(cx, |pane, cx| {
            pane.set_items(vec![q_item.clone(), a_item.clone()]);
            pane.set_question_metas(HashMap::from([(q_item.id.clone(), question_meta)]));
            pane.selected_item_id = Some(q_item.id.clone());
            pane.view_mode = crate::inbox_pane::InboxViewMode::Sift;
            pane.gate_blocked = false;
            if pane.is_sift_eligible(&q_item) || pane.current_sift_target(&q_item).is_some() {
                return Err("question item must not be sift-eligible".to_string());
            }
            if !pane.is_sift_eligible(&a_item) || pane.current_sift_target(&a_item).is_none() {
                return Err("approval item must be sift-eligible".to_string());
            }
            if pane.current_sift_target(&stale_item).is_some() {
                return Err("stale request_id item must fail sift revalidation".to_string());
            }
            if crate::inbox_pane::sift_action_button_id("confirm", &a_item)
                == crate::inbox_pane::sift_action_button_id("confirm", &stale_item)
            {
                return Err("sift button ids must distinguish request_id".to_string());
            }
            pane.defer_sift_item(&a_item);
            if !pane
                .deferred_item_keys
                .contains(&crate::inbox_pane::sift_defer_key(&a_item))
            {
                return Err("defer_sift_item must record defer key".to_string());
            }
            if pane.sent_items.len() != 3 {
                return Err(format!(
                    "expected 3 sent items to survive snapshot refresh and stale responses, got {}",
                    pane.sent_items.len()
                ));
            }
            if pane
                .sent_items
                .iter()
                .any(|it| it.id == "inb-r-stale-gen" || it.id == "inb-r-stale-seq")
            {
                return Err("stale generation or request_seq overwrote sent_items".to_string());
            }
            if pane
                .sent_items
                .iter()
                .any(|it| it.status != crate::ui_components::nara::NaraSentStatus::Resolved)
            {
                return Err("resolved inbox items must map to NaraSentStatus::Resolved".to_string());
            }
            if pane.sent_items[2].recipient != "확인함" {
                return Err(format!(
                    "blank project_id must normalize to 확인함, got {}",
                    pane.sent_items[2].recipient
                ));
            }
            if crate::inbox_pane::sent_item_verify_label(
                pane.sent_items[0].status,
                pane.sent_sessions.get("inb-r-live").map(String::as_str),
                pane.gate_blocked,
                true,
            ) != Some("확인")
            {
                return Err("live session sent item must expose 확인 button".to_string());
            }
            if !pane.verify_sent_item("inb-r-live") {
                return Err("verify_sent_item must succeed for live session".to_string());
            }
            for missing_id in ["inb-r-deleted", "inb-r-blank"] {
                if pane.sent_sessions.contains_key(missing_id) {
                    return Err(format!("{missing_id} must not be present in sent_sessions"));
                }
                if crate::inbox_pane::sent_item_verify_label(
                    crate::ui_components::nara::NaraSentStatus::Resolved,
                    pane.sent_sessions.get(missing_id).map(String::as_str),
                    pane.gate_blocked,
                    true,
                )
                .is_some()
                {
                    return Err(format!("{missing_id} must not expose verify button"));
                }
                if pane.verify_sent_item(missing_id) {
                    return Err(format!(
                        "verify_sent_item must return false for {missing_id}"
                    ));
                }
            }
            cx.notify();
            Ok::<(), String>(())
        })?;
        a.center_mode = crate::CenterMode::Confirm;
        if !a.inbox_detail_question_card_visible(cx) {
            return Err(
                "selected answerable question card must be visible in Sift view".to_string(),
            );
        }
        a.inbox_pane.update(cx, |pane, cx| {
            pane.view_mode = crate::inbox_pane::InboxViewMode::Sent;
            cx.notify();
        });
        if a.inbox_detail_question_card_visible(cx) {
            return Err("hidden question card must not accept keyboard in Sent view".to_string());
        }
        a.sessions_meta.remove(&live_session_sid);
        a.sync_inbox_sent_items(cx);
        let removed_after_delete = a
            .inbox_pane
            .read(cx)
            .sent_sessions
            .contains_key("inb-r-live");
        if removed_after_delete {
            return Err("deleted session must be pruned from sent_sessions".to_string());
        }
        a.inbox_pane.update(cx, |pane, cx| {
            pane.view_mode = crate::inbox_pane::InboxViewMode::Sift;
            cx.notify();
        });
        Ok::<(), String>(())
    })
    .map_err(|e| format!("verify inbox sift/sent invariants: {e}"))??;

    let got_verified = verified_sids.lock().expect("verified_sids").clone();
    if got_verified.as_slice() != [live_session_sid.as_str()] {
        return Err(format!(
            "expected verified session [{live_session_sid}], got {got_verified:?}"
        ));
    }

    let (usage_query, schedule_window) = app
        .update(cx, |a, cx| {
            let reports = a.reports_pane.clone();
            let schedule = a.schedule_pane.clone();
            let automations = a.automations_pane.clone();
            let factory_stop = a.factory_stop.clone();

            let usage_query = reports.update(cx, |pane, cx| {
                pane.reload_all(cx);
                pane.usage_query()
            });
            let schedule_window = schedule.update(cx, |pane, cx| {
                pane.reload_current_range(cx);
                pane.current_query_window()
            });
            automations.update(cx, |pane, cx| {
                pane.set_context(Some(client.clone()), None, None, cx);
            });
            a.sync_factory_stop(cx);
            factory_stop.update(cx, |ctrl, cx| {
                if ctrl.state() == crate::ui_components::factory_stop::StopState::Unknown {
                    ctrl.refresh(cx);
                }
            });
            (usage_query, schedule_window)
        })
        .map_err(|e| format!("trigger real-server reloads for tools/usage panes: {e}"))?;

    wait_for(
        cx,
        "reports_pane real-server load",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let r = a.reports_pane.read(cx);
                !r.is_report_loading()
                    && r.stored_report_summary().is_some()
                    && r.limits_window_count().is_some()
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                let r = a.reports_pane.read(cx);
                format!(
                    "report_loading={}, summary={:?}, limits={:?}",
                    r.is_report_loading(),
                    r.stored_report_summary(),
                    r.limits_window_count()
                )
            })
            .unwrap_or_else(|e| format!("read error: {e}"))
        },
    )
    .await?;

    wait_for(
        cx,
        "schedule_pane real-server load",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                let s = a.schedule_pane.read(cx);
                !s.is_loading() && (s.loaded_window_value().is_some() || s.has_load_failed())
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                let s = a.schedule_pane.read(cx);
                format!(
                    "loading={}, loaded_window={:?}, load_failed={}",
                    s.is_loading(),
                    s.loaded_window_value(),
                    s.has_load_failed()
                )
            })
            .unwrap_or_else(|e| format!("read error: {e}"))
        },
    )
    .await?;

    wait_for(
        cx,
        "automations_pane real-server load",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| !a.automations_pane.read(cx).loading)
                .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                let p = a.automations_pane.read(cx);
                format!("loading={}, error={:?}", p.loading, p.error_message)
            })
            .unwrap_or_else(|e| format!("read error: {e}"))
        },
    )
    .await?;

    wait_for(
        cx,
        "factory_stop settled from real server",
        Duration::from_secs(10),
        |cx| {
            app.read_with(cx, |a, cx| {
                matches!(
                    a.factory_stop.read(cx).state(),
                    crate::ui_components::factory_stop::StopState::On(_)
                        | crate::ui_components::factory_stop::StopState::Off
                )
            })
            .unwrap_or(false)
        },
        |cx| {
            app.read_with(cx, |a, cx| {
                format!("state={:?}", a.factory_stop.read(cx).state())
            })
            .unwrap_or_else(|e| format!("read error: {e}"))
        },
    )
    .await?;

    let real_usage_report = rt
        .block_on(client.get_usage_report(&usage_query))
        .map_err(|e| format!("GET /api/usage/report: {e}"))?;
    let real_rate_limits = rt
        .block_on(client.get_usage_rate_limits())
        .map_err(|e| format!("GET /api/usage/rate-limits: {e}"))?;
    let real_schedule_cal = rt
        .block_on(client.get_schedule_calendar(
            schedule_window.0,
            schedule_window.1,
            schedule_window.2,
            25,
        ))
        .map_err(|e| format!("GET /api/schedules/calendar: {e}"))?;
    let real_automations = rt
        .block_on(client.list_automations(None))
        .map_err(|e| format!("GET /api/automations: {e}"))?;
    let real_factory_settings = rt
        .block_on(client.get_factory_settings())
        .map_err(|e| format!("GET /api/factory/settings: {e}"))?;

    let expected_report_summary = (
        real_usage_report.totals.turns,
        real_usage_report.totals.total_tokens,
    );
    let expected_limits_count = real_rate_limits.windows.len();
    let expected_upcoming_count = real_schedule_cal.upcoming.len();
    let mut expected_automation_ids: Vec<String> = real_automations
        .into_iter()
        .map(|item| {
            item.automation
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| "automation record missing id".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    expected_automation_ids.sort();
    let expected_kill_switch = real_factory_settings.kill_switch;

    app.update(cx, |a, cx| {
        let reports = a.reports_pane.read(cx);
        if reports.stored_report_summary() != Some(expected_report_summary) {
            return Err(format!(
                "reports_pane summary mismatch: expected {:?}, got {:?}",
                Some(expected_report_summary),
                reports.stored_report_summary()
            ));
        }
        if reports.limits_window_count() != Some(expected_limits_count) {
            return Err(format!(
                "reports_pane limits count mismatch: expected {:?}, got {:?}",
                Some(expected_limits_count),
                reports.limits_window_count()
            ));
        }

        let schedule = a.schedule_pane.read(cx);
        if schedule.has_load_failed() || schedule.loaded_window_value() != Some(schedule_window) {
            return Err(format!(
                "schedule_pane window mismatch: expected {:?}, got {:?} (load_failed={})",
                Some(schedule_window),
                schedule.loaded_window_value(),
                schedule.has_load_failed()
            ));
        }
        if schedule.upcoming_count() != expected_upcoming_count {
            return Err(format!(
                "schedule_pane upcoming count mismatch: expected {expected_upcoming_count}, got {}",
                schedule.upcoming_count()
            ));
        }

        let automations = a.automations_pane.read(cx);
        if automations.error_message.is_some() {
            return Err(format!(
                "automations_pane reload failed: {:?}",
                automations.error_message
            ));
        }
        let mut actual_automation_ids = automations.automation_ids();
        actual_automation_ids.sort();
        if actual_automation_ids != expected_automation_ids {
            return Err(format!(
                "automations_pane ids mismatch: expected {expected_automation_ids:?}, got {actual_automation_ids:?}"
            ));
        }

        let stop_state = a.factory_stop.read(cx).state();
        match (expected_kill_switch, stop_state) {
            (true, crate::ui_components::factory_stop::StopState::On(_))
            | (false, crate::ui_components::factory_stop::StopState::Off) => {}
            other => {
                return Err(format!(
                    "factory_stop state mismatch: server kill_switch={expected_kill_switch}, ui={other:?}"
                ));
            }
        }
        cx.notify();
        Ok::<(), String>(())
    })
    .map_err(|e| format!("verify nara tools/usage real-server wiring: {e}"))??;

    let diff_probe: crate::bots_pane::LayoutProbe =
        Arc::new(Mutex::new(std::collections::BTreeMap::new()));
    let browser_probe: crate::bots_pane::LayoutProbe =
        Arc::new(Mutex::new(std::collections::BTreeMap::new()));
    let workbench_probe: crate::ui_components::ChildLayoutProbe =
        std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (diff, browser, workbench) = app
        .update(cx, |a, cx| {
            a.center_mode = crate::CenterMode::Home;
            a.right_panel.close_image_preview();
            a.right_panel.set_diff_open(true);
            let diff = a.diff_pane.clone();
            let (browser, workbench) = diff.update(cx, |pane, cx| {
                pane.session_id = Some(live_session_sid.clone());
                pane.layout_probe = Some(Arc::clone(&diff_probe));
                pane.browser.update(cx, |b, _| {
                    b.layout_probe = Some(Arc::clone(&browser_probe));
                });
                pane.workbench_git.update(cx, |w, _| {
                    w.layout_probe = Some(std::rc::Rc::clone(&workbench_probe));
                });
                (pane.browser.clone(), pane.workbench_git.clone())
            });
            cx.notify();
            (diff, browser, workbench)
        })
        .map_err(|e| format!("prepare diff_pane probes: {e}"))?;

    let expected_tabs = [
        crate::diff_pane::InspectorTab::Files,
        crate::diff_pane::InspectorTab::Changes,
        crate::diff_pane::InspectorTab::Browser,
        crate::diff_pane::InspectorTab::Workbench,
        crate::diff_pane::InspectorTab::Files,
    ];
    for tab in expected_tabs {
        diff_probe.lock().expect("clear diff probe").clear();
        browser_probe.lock().expect("clear browser probe").clear();
        workbench_probe.borrow_mut().clear();
        app.update(cx, |a, cx| {
            a.diff_pane.update(cx, |pane, cx| {
                pane.set_tab(tab, cx);
            });
            cx.notify();
        })
        .map_err(|e| format!("switch diff_pane tab to {tab:?}: {e}"))?;
        window
            .update(cx, |_, win, cx| {
                win.draw(cx).clear();
                win.draw(cx).clear();
            })
            .map_err(|e| format!("draw window for diff_pane tab {tab:?}: {e}"))?;
        wait_for(
            cx,
            &format!("diff_pane rendered view for tab {tab:?}"),
            Duration::from_secs(5),
            |cx| {
                let active_matches = app
                    .read_with(cx, |a, cx| a.diff_pane.read(cx).active_tab == tab)
                    .unwrap_or(false);
                if !active_matches {
                    return false;
                }
                let dp = diff_probe.lock().expect("lock diff probe");
                let has_shell = dp.contains_key("diff-header") && dp.contains_key("diff-body");
                if !has_shell {
                    return false;
                }
                let has_status = dp.contains_key("diff-status-left");
                let has_changes_bar =
                    dp.contains_key("diff-toolbar-picker") && dp.contains_key("diff-toolbar-mode");
                let has_browser = !browser_probe.lock().expect("lock browser probe").is_empty();
                let has_workbench = !workbench_probe.borrow().is_empty();
                match tab {
                    crate::diff_pane::InspectorTab::Files => {
                        has_status && !has_changes_bar && !has_browser && !has_workbench
                    }
                    crate::diff_pane::InspectorTab::Changes => {
                        has_status && has_changes_bar && !has_browser && !has_workbench
                    }
                    crate::diff_pane::InspectorTab::Browser => {
                        !has_status && !has_changes_bar && has_browser && !has_workbench
                    }
                    crate::diff_pane::InspectorTab::Workbench => {
                        !has_status && !has_changes_bar && !has_browser && has_workbench
                    }
                }
            },
            |cx| {
                let active = app
                    .read_with(cx, |a, cx| a.diff_pane.read(cx).active_tab)
                    .ok();
                let diff_keys: Vec<&'static str> = diff_probe
                    .lock()
                    .expect("lock diff probe")
                    .keys()
                    .copied()
                    .collect();
                let browser_keys: Vec<&'static str> = browser_probe
                    .lock()
                    .expect("lock browser probe")
                    .keys()
                    .copied()
                    .collect();
                let wb_keys: Vec<String> = workbench_probe
                    .borrow()
                    .iter()
                    .map(|(k, _)| k.clone())
                    .collect();
                format!(
                    "tab={tab:?}, active={active:?}, diff_keys={diff_keys:?}, browser_keys={browser_keys:?}, workbench_keys={wb_keys:?}"
                )
            },
        )
        .await?;
    }
    let _ = app.update(cx, |_, cx| {
        diff.update(cx, |p, _| p.layout_probe = None);
        browser.update(cx, |b, _| b.layout_probe = None);
        workbench.update(cx, |w, _| w.layout_probe = None);
    });

    verify_issue_2764_limit_resume_real_server(LimitResumeJourneyCtx {
        cx,
        app: &app,
        rt: &rt,
        client: &client,
        project_id: &project_id,
        claude_account_id: &claude_a_id,
        claude_turn_mode: &claude_turn_mode,
        stages: &stages,
    })?;

    rt.block_on(realtime.shutdown());
    println!(
        "auth_required_real_server_journey: PASSED (connected BackendController, ambiguous 401 auth_check_delayed retryable=true non-expiry, explicit auth_required -> account/provider isolation, stale epoch ignored, real ProbeAccount+ProviderAccountsLoaded recovery, historical ThreadLoaded non-replay, auto-session deferred resolution, real SetupStatusLoaded recovery, probe & setup recovery scoped per provider/account, inbox GET /api/inbox?status=resolved survives GET /api/snapshot, stale gen/seq rejected, sift eligibility/revalidation/defer, live-vs-deleted session verify gating, Sift true -> Sent false question keyboard, real-server usage/limits/schedule/automations/factory + diff_pane tab switching + #2764 limitResume scheduled->setting_off->setting_off->setting_off after stop)"
    );
    Ok(())
}

struct LimitResumeJourneyCtx<'a> {
    cx: &'a mut AsyncApp,
    app: &'a Entity<DeskApp>,
    rt: &'a tokio::runtime::Runtime,
    client: &'a DeskClient,
    project_id: &'a str,
    claude_account_id: &'a str,
    claude_turn_mode: &'a Path,
    stages: &'a StageTracker,
}

fn verify_issue_2764_limit_resume_real_server(
    ctx: LimitResumeJourneyCtx<'_>,
) -> Result<(), String> {
    let LimitResumeJourneyCtx {
        cx,
        app,
        rt,
        client,
        project_id,
        claude_account_id,
        claude_turn_mode,
        stages,
    } = ctx;
    stages.mark("issue_2764_limit_resume");
    rt.block_on(client.patch_settings_document(&json!({
        "sessions": { "autoRetry": true, "limitResumeMode": "auto_resume" }
    })))
    .map_err(|e| format!("PATCH /api/settings auto_resume: {e}"))?;

    let reset_dt = chrono::Utc::now() + chrono::Duration::hours(1);
    let reset_at = reset_dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    fs::write(claude_turn_mode, format!("limit:{reset_at}\n"))
        .map_err(|e| format!("write limit turn mode: {e}"))?;

    let outcome = rt
        .block_on(client.start_session(&StartSessionRequest {
            project_id: Some(project_id.to_string()),
            provider: Some("claude".to_string()),
            account_id: Some(claude_account_id.to_string()),
            text: Some("trigger usage limit for #2764".to_string()),
            ..Default::default()
        }))
        .map_err(|e| format!("start #2764 limit session: {e}"))?;
    let sid = match outcome {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => session_id,
        other => return Err(format!("unexpected #2764 start outcome: {other:?}")),
    };

    let deadline = Instant::now() + Duration::from_secs(20);
    let snap_scheduled = loop {
        let snap = rt
            .block_on(client.get_session_snapshot(&sid, None))
            .map_err(|e| format!("get #2764 session snapshot: {e}"))?;
        let failed = snap
            .turns
            .last()
            .is_some_and(|t| t.status == desk_protocol::TurnStatus::Failed);
        if failed {
            break snap;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out waiting for #2764 failed limit turn: turns={:?}",
                snap.turns
            ));
        }
        std::thread::sleep(Duration::from_millis(120));
    };

    let failed_turn = snap_scheduled
        .turns
        .last()
        .ok_or_else(|| "#2764 snapshot missing failed turn".to_string())?;
    if failed_turn.error.as_ref().and_then(|e| e.code.as_deref()) != Some("usage_limit_reached") {
        return Err(format!(
            "expected usage_limit_reached turn error, got {:?}",
            failed_turn.error
        ));
    }
    assert_eq!(
        failed_turn
            .error
            .as_ref()
            .and_then(|e| e.resets_at.as_deref()),
        Some(reset_at.as_str()),
        "expected real server turns[].error.resetsAt directly on failed turn"
    );
    let scheduled_lr = snap_scheduled
        .session
        .limit_resume
        .as_ref()
        .ok_or_else(|| {
            "#2764 expected session.limitResume scheduled from real server".to_string()
        })?;
    if !scheduled_lr.is_scheduled() {
        return Err(format!(
            "expected real server limitResume scheduled, got {scheduled_lr:?}"
        ));
    }

    let (item_resets, latest_turn_id, latest_limit_resets_at) =
        backend::extract_error_resets_at(&snap_scheduled);
    if latest_limit_resets_at.as_deref() != Some(reset_at.as_str()) {
        return Err(format!(
            "expected latest_limit_resets_at={reset_at}, got {latest_limit_resets_at:?}"
        ));
    }
    let err_item_id = snap_scheduled
        .items
        .iter()
        .find_map(|rec| match &rec.item {
            Item::Error(err) if err.error.code.as_deref() == Some("usage_limit_reached") => {
                Some(err.id.clone())
            }
            _ => None,
        })
        .ok_or_else(|| "#2764 expected usage_limit_reached error item in snapshot".to_string())?;
    if item_resets.get(&err_item_id).map(String::as_str) != Some(reset_at.as_str()) {
        return Err(format!(
            "expected error item resetsAt={reset_at}, got {:?}",
            item_resets.get(&err_item_id)
        ));
    }

    let now_secs = chrono::Utc::now().timestamp();
    let lang = crate::ui_components::nara::NaraDisplayLang::Ko;
    app.update(cx, |a, cx| {
        a.thread_pane.update(cx, |pane, _| {
            pane.set_limit_resume_state(
                snap_scheduled.session.limit_resume.clone(),
                latest_turn_id.clone(),
                latest_limit_resets_at.clone(),
                item_resets.clone(),
            );
        });
    })
    .map_err(|e| format!("apply #2764 scheduled state: {e}"))?;
    let (sched_banner, sched_err_note) = app
        .read_with(cx, |a, cx| {
            let pane = a.thread_pane.read(cx);
            (
                thread_pane::format_limit_resume_banner(
                    pane.session_limit_resume.as_ref(),
                    pane.latest_turn_id.as_deref(),
                    pane.latest_limit_resets_at.as_deref(),
                    false,
                    false,
                    now_secs,
                    lang,
                ),
                thread_pane::format_error_row_reset_note(
                    &err_item_id,
                    &thread_pane::ThreadRoleKind::Error,
                    &pane.item_error_resets_at,
                    pane.session_limit_resume.as_ref(),
                    pane.session_limit_notification.as_ref(),
                    false,
                    now_secs,
                    lang,
                ),
            )
        })
        .map_err(|e| format!("read #2764 scheduled banner: {e}"))?;
    let sched_banner =
        sched_banner.ok_or_else(|| "expected scheduled banner from real server".to_string())?;
    if !sched_banner.scheduled || !sched_banner.message.contains("저절로 이어서 해요") {
        return Err(format!("unexpected scheduled banner: {sched_banner:?}"));
    }
    if !sched_err_note
        .as_deref()
        .is_some_and(|n| n.contains("초기화 시각:"))
    {
        return Err(format!(
            "unexpected scheduled error row reset note: {sched_err_note:?}"
        ));
    }

    rt.block_on(client.patch_settings_document(&json!({ "sessions": { "autoRetry": false } })))
        .map_err(|e| format!("PATCH /api/settings autoRetry=false: {e}"))?;
    let snap_off = rt
        .block_on(client.get_session_snapshot(&sid, None))
        .map_err(|e| format!("get #2764 session snapshot after autoRetry=false: {e}"))?;
    let off_lr = snap_off
        .session
        .limit_resume
        .as_ref()
        .ok_or_else(|| "expected setting_off limitResume".to_string())?;
    if off_lr.is_scheduled() || off_lr.reason_code() != Some("setting_off") {
        return Err(format!("expected setting_off limitResume, got {off_lr:?}"));
    }
    let off_banner = thread_pane::format_limit_resume_banner(
        Some(off_lr),
        latest_turn_id.as_deref(),
        latest_limit_resets_at.as_deref(),
        false,
        false,
        now_secs,
        lang,
    )
    .ok_or_else(|| "expected setting_off banner".to_string())?;
    if off_banner.scheduled
        || off_banner.badge != "자동 이어 하기 예약 안 됨"
        || !off_banner.message.contains("자동 이어 하기가 꺼져 있어요")
        || !off_banner.message.contains("다시 쓸 수 있어요")
    {
        return Err(format!("unexpected setting_off banner: {off_banner:?}"));
    }

    rt.block_on(client.patch_settings_document(&json!({ "sessions": { "autoRetry": true } })))
        .map_err(|e| format!("PATCH /api/settings autoRetry=true (restore): {e}"))?;
    let snap_retry_only = rt
        .block_on(client.get_session_snapshot(&sid, None))
        .map_err(|e| format!("get #2764 retry-only snapshot: {e}"))?;
    let retry_only_lr = snap_retry_only
        .session
        .limit_resume
        .as_ref()
        .ok_or_else(|| "expected unchanged setting_off limitResume".to_string())?;
    if retry_only_lr != off_lr {
        return Err(format!(
            "expected unchanged setting_off limitResume, got {retry_only_lr:?}"
        ));
    }
    let retry_only_banner = thread_pane::format_limit_resume_banner(
        Some(retry_only_lr),
        latest_turn_id.as_deref(),
        latest_limit_resets_at.as_deref(),
        false,
        false,
        now_secs,
        lang,
    )
    .ok_or_else(|| "expected retry-only banner".to_string())?;
    if retry_only_banner != off_banner {
        return Err(format!(
            "unexpected retry-only banner: {retry_only_banner:?}"
        ));
    }
    let retry_only_err_note = thread_pane::format_error_row_reset_note(
        &err_item_id,
        &thread_pane::ThreadRoleKind::Error,
        &item_resets,
        Some(retry_only_lr),
        None,
        false,
        now_secs,
        lang,
    );
    if !retry_only_err_note
        .as_deref()
        .is_some_and(|n| n.contains("초기화 시각:"))
    {
        return Err(format!(
            "unexpected retry-only error row reset note: {retry_only_err_note:?}"
        ));
    }

    rt.block_on(client.stop_session(&sid))
        .map_err(|e| format!("POST stop #2764 session: {e}"))?;
    let snap_stopped = rt
        .block_on(client.get_session_snapshot(&sid, None))
        .map_err(|e| format!("get #2764 stopped snapshot: {e}"))?;
    let stopped_lr = snap_stopped
        .session
        .limit_resume
        .as_ref()
        .ok_or_else(|| "expected unchanged setting_off limitResume after stop".to_string())?;
    if stopped_lr != off_lr {
        return Err(format!(
            "expected unchanged setting_off limitResume after stop, got {stopped_lr:?}"
        ));
    }
    let stopped_banner = thread_pane::format_limit_resume_banner(
        Some(stopped_lr),
        latest_turn_id.as_deref(),
        latest_limit_resets_at.as_deref(),
        false,
        false,
        now_secs,
        lang,
    )
    .ok_or_else(|| "expected stopped banner".to_string())?;
    if stopped_banner != off_banner {
        return Err(format!("unexpected stopped banner: {stopped_banner:?}"));
    }

    Ok(())
}

pub fn run() {
    let stages = StageTracker::new();
    let srv = spawn_isolated_real_server();
    stages.mark("server_ready");
    let controls = srv.controls.clone();
    let url = srv.url.clone();
    let token = srv.token.clone();
    let data_dir = srv.data_dir.clone();
    let project_dir = srv.project_dir.clone();
    let server_guard = Arc::new(Mutex::new(Some(srv)));

    let panic_server_guard = Arc::clone(&server_guard);
    let panic_stages = stages.clone();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!(
            "FAIL [panic stage={} elapsed_ms={}]: {}",
            panic_stages.current(),
            panic_stages.elapsed_ms(),
            bound_error_message(&info.to_string())
        );
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        cleanup_server(&panic_server_guard);
        default_hook(info);
        std::process::exit(1);
    }));

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let client =
        DeskClient::new(DeskConfig::new(&url, &token).expect("desk config")).expect("desk client");
    let project_id = create_local_project(&url, &token, &project_dir);

    let accounts = rt.block_on(async {
        let claude_a = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: "claude".to_string(),
                label: Some("Claude Primary".to_string()),
                display_alias: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: Some("isolated_dir".to_string()),
                api_key: None,
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
            .await
            .expect("create claude A");
        let claude_b = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: "claude".to_string(),
                label: Some("Claude Secondary".to_string()),
                display_alias: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: Some("isolated_dir".to_string()),
                api_key: None,
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
            .await
            .expect("create claude B");
        let codex_a = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: "codex".to_string(),
                label: Some("Codex Primary".to_string()),
                display_alias: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: Some("isolated_dir".to_string()),
                api_key: None,
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
            .await
            .expect("create codex A");

        for (id, marker) in [
            (&claude_a.account.id, "claude-a@example.com\n"),
            (&claude_b.account.id, "claude-b@example.com\n"),
            (&codex_a.account.id, "1\n"),
        ] {
            let profile_dir = data_dir.join("profiles").join(id);
            fs::create_dir_all(&profile_dir).expect("mkdir profile");
            fs::write(profile_dir.join("authenticated"), marker).expect("write authenticated");
            let probed = client
                .probe_provider_account_manual(id)
                .await
                .expect("initial probe");
            assert_eq!(
                probed.status.auth_state,
                AccountAuthState::Ready,
                "initial probe for {id} must be Ready: {:?}",
                probed.status
            );
        }

        TestAccounts {
            claude_a_id: claude_a.account.id,
            claude_b_id: claude_b.account.id,
            codex_a_id: codex_a.account.id,
        }
    });
    stages.mark("accounts_seeded");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend_ctrl = Arc::new(BackendController::new(Arc::clone(&rt), ui_tx.clone()));
    backend_ctrl.connect_client(client.clone());
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = Args::parse_from(["desk-gpui"]);
    let journey_completed = Arc::new(AtomicBool::new(false));
    let journey_completed_app = Arc::clone(&journey_completed);
    let journey_completed_quit = Arc::clone(&journey_completed);
    let server_guard_app = Arc::clone(&server_guard);
    let server_guard_quit = Arc::clone(&server_guard);
    let stages_quit = stages.clone();
    let stages_app = stages.clone();

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            cx.on_app_quit(move |_| {
                if !journey_completed_quit.load(Ordering::SeqCst) {
                    eprintln!(
                        "FAIL [unexpected_quit stage={} elapsed_ms={}]: GPUI app quit before auth_required_real_server_journey completed",
                        stages_quit.current(),
                        stages_quit.elapsed_ms()
                    );
                    let _ = std::io::stdout().flush();
                    let _ = std::io::stderr().flush();
                    cleanup_server(&server_guard_quit);
                    std::process::exit(1);
                }
                async {}
            })
            .detach();

            let bounds = Bounds::new(point(px(-20000.0), px(-20000.0)), size(px(1280.0), px(800.0)));
            let entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let entity_slot_init = Arc::clone(&entity_slot);
            let backend_win = Arc::clone(&backend_ctrl);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();

            let window_handle = cx
                .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(platform_titlebar_options()),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let entity = cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args_win,
                            backend_win,
                            bench,
                            ui_rx_win,
                            None,
                            ConnectionMode::Local {
                                is_standalone: true,
                                identity: None,
                            },
                            Some(HostMode::Normal),
                            None,
                        )
                    });
                    *entity_slot_init.lock().expect("entity_slot") = Some(entity.clone());
                    entity
                },
            )
            .expect("open hidden DeskApp window");
            stages_app.mark("gpui_window_opened");

            let app_entity = entity_slot
                .lock()
                .expect("entity_slot")
                .take()
                .expect("DeskApp entity");
            let backend_flow = Arc::clone(&backend_ctrl);
            let rt_flow = Arc::clone(&rt);
            let client_flow = client.clone();
            let stages_flow = stages_app.clone();
            let data_dir_flow = data_dir.clone();

            cx.spawn(async move |cx: &mut AsyncApp| {
                let _drop_guard = JourneyDropGuard {
                    completed: Arc::clone(&journey_completed_app),
                    server_guard: Arc::clone(&server_guard_app),
                    stages: stages_flow.clone(),
                };
                let outcome = run_connected_journey(
                    cx,
                    app_entity,
                    JourneyEnv {
                        data_dir: data_dir_flow,
                        window: window_handle.into(),
                        backend_ctrl: backend_flow,
                        ui_tx,
                        rt: rt_flow,
                        client: client_flow,
                        project_id,
                        accounts,
                        controls,
                        stages: stages_flow.clone(),
                    },
                )
                .await;
                match outcome {
                    Ok(()) => {
                        stages_flow.mark("completed");
                        journey_completed_app.store(true, Ordering::SeqCst);
                        cleanup_server(&server_guard_app);
                        let _ = std::io::stdout().flush();
                        let _ = std::io::stderr().flush();
                        let _ = cx.update(|cx| cx.quit());
                    }
                    Err(err) => {
                        eprintln!(
                            "FAIL [stage={} elapsed_ms={}]: {}",
                            stages_flow.current(),
                            stages_flow.elapsed_ms(),
                            bound_error_message(&err)
                        );
                        let _ = std::io::stdout().flush();
                        let _ = std::io::stderr().flush();
                        cleanup_server(&server_guard_app);
                        std::process::exit(1);
                    }
                }
            })
            .detach();
        });
}
