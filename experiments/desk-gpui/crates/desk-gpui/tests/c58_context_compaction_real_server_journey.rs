use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, HostMode, ProviderRegistry, UpdateSessionRequest};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, EntityInputHandler, Keystroke, Point,
    WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::{BrowserWallAnswer, is_final_bot_view_message};
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::thread_pane::{
    build_session_context_display, should_show_compact_suggestion_for_context,
};
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

#[path = "support/auto_context.rs"]
mod auto_context;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);
const USAGE_THROTTLE: Duration = Duration::from_secs(3);

#[derive(Default)]
struct RequestHeads {
    buf: Vec<u8>,
    body_left: usize,
    upgraded: bool,
}

impl RequestHeads {
    fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        if self.upgraded {
            return lines;
        }
        self.buf.extend_from_slice(bytes);
        loop {
            let skipped = self.body_left.min(self.buf.len());
            self.buf.drain(..skipped);
            self.body_left -= skipped;
            let Some(end) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                return lines;
            };
            let head: Vec<u8> = self.buf.drain(..end + 4).collect();
            let head = String::from_utf8_lossy(&head);
            let mut rows = head.split("\r\n");
            lines.push(rows.next().unwrap_or_default().to_string());
            for (name, value) in rows.filter_map(|row| row.split_once(':')) {
                if name.eq_ignore_ascii_case("content-length") {
                    self.body_left = value.trim().parse().expect("content length");
                }
                assert!(
                    !name.eq_ignore_ascii_case("transfer-encoding"),
                    "usage counter cannot follow chunked requests"
                );
                self.upgraded |= name.eq_ignore_ascii_case("upgrade");
            }
            if self.upgraded {
                return lines;
            }
        }
    }

    fn usage_session(line: &str) -> Option<String> {
        let rest = line.strip_prefix("GET /api/usage/sessions/")?;
        rest.split([' ', '?']).next().map(str::to_string)
    }

    fn wall_request(line: &str) -> Option<String> {
        let rest = line.strip_prefix("POST /api/bots/")?;
        let (bot, _) = rest.split_once("/browser/wall/resolve ")?;
        Some(format!("wall:{bot}"))
    }
}

fn check_request_heads() {
    let usage = |heads: &mut RequestHeads, bytes: &[u8]| -> Vec<String> {
        heads
            .push(bytes)
            .iter()
            .filter_map(|line| RequestHeads::usage_session(line))
            .collect()
    };
    let mut heads = RequestHeads::default();
    assert!(usage(&mut heads, b"GET /api/usage/").is_empty());
    assert!(usage(&mut heads, b"sessions/bot:a HTTP/1.1\r\nHost: x\r\n").is_empty());
    assert_eq!(usage(&mut heads, b"\r\n"), ["bot:a"]);
    assert_eq!(
        usage(
            &mut heads,
            b"GET /api/usage/sessions/bot:b HTTP/1.1\r\n\r\nGET /api/usage/sessions/bot:c?x=1 HTTP/1.1\r\n\r\n"
        ),
        ["bot:b", "bot:c"]
    );
    assert!(
        usage(
            &mut heads,
            b"POST /x HTTP/1.1\r\ncontent-length: 4\r\n\r\nGE"
        )
        .is_empty()
    );
    assert_eq!(
        usage(
            &mut heads,
            b"T GET /api/usage/sessions/bot:d HTTP/1.1\r\n\r\n"
        ),
        ["bot:d"]
    );
    let mut heads = RequestHeads::default();
    assert_eq!(
        usage(
            &mut heads,
            b"POST /x HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}GET /api/usage/sessions/bot:e HTTP/1.1\r\n\r\n"
        ),
        ["bot:e"]
    );
    eprintln!("C58_USAGE_COUNTER_SELF_CHECK_VERIFIED");
}

struct UsageRequestCounter {
    url: String,
    seen: Arc<Mutex<Vec<(Instant, String)>>>,
}

impl UsageRequestCounter {
    fn start(target: &str) -> Self {
        let target = target.trim_start_matches("http://").to_string();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind usage counter");
        let url = format!("http://{}", listener.local_addr().expect("counter addr"));
        let seen: Arc<Mutex<Vec<(Instant, String)>>> = Arc::default();
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let Ok(server) = TcpStream::connect(&target) else {
                    continue;
                };
                let (Ok(client_out), Ok(server_out)) = (client.try_clone(), server.try_clone())
                else {
                    continue;
                };
                Self::pump(client, server_out, Some(Arc::clone(&log)));
                Self::pump(server, client_out, None);
            }
        });
        Self { url, seen }
    }

    fn pump(
        mut from: TcpStream,
        mut to: TcpStream,
        log: Option<Arc<Mutex<Vec<(Instant, String)>>>>,
    ) {
        std::thread::spawn(move || {
            let mut heads = RequestHeads::default();
            let mut buf = vec![0u8; 65536];
            while let Ok(n) = from.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Some(log) = &log {
                    let at = Instant::now();
                    let sessions = heads.push(&buf[..n]);
                    log.lock().expect("usage log").extend(
                        sessions
                            .iter()
                            .filter_map(|line| {
                                RequestHeads::usage_session(line)
                                    .or_else(|| RequestHeads::wall_request(line))
                            })
                            .map(|session| (at, session)),
                    );
                }
                if to.write_all(&buf[..n]).is_err() {
                    let _ = from.shutdown(Shutdown::Read);
                    return;
                }
            }
            let _ = to.shutdown(Shutdown::Write);
        });
    }

    fn times(&self, session: &str) -> Vec<Instant> {
        self.seen
            .lock()
            .expect("usage log")
            .iter()
            .filter(|(_, seen)| seen == session)
            .map(|(at, _)| *at)
            .collect()
    }
}

pub(crate) struct Journey {
    pub(crate) root: PathBuf,
    pub(crate) server: Mutex<Option<Child>>,
}

impl Journey {
    fn stop_server(&self) {
        if let Some(mut child) = self.server.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub(crate) fn cleanup(&self) {
        self.stop_server();
        if let Err(err) = fs::remove_dir_all(&self.root) {
            eprintln!("C58 cleanup failed: {err}");
            std::process::exit(1);
        }
    }
}

pub(crate) fn make_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

pub(crate) fn write_fake_c58_cli(dir: &Path) -> PathBuf {
    let claude_path = dir.join("claude");
    let claude_script = r#"#!/bin/sh
set -eu
calls="${0%/*}/calls.log"
if [ "${1:-}" = "auth" ] && [ "${2:-}" = "status" ]; then
  printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","accountId":"acct-c58-e2e-synthetic","orgId":"org-c58-e2e-synthetic"}'
  exit 0
fi
case "$*" in
  *--version*)
    printf 'claude 2.1.0\n'
    exit 0
    ;;
  *--output-format\ stream-json*|*--output-format\ json*)
    resume=no
    for arg do
      case "$arg" in
        --resume|--resume=*) resume=yes ;;
      esac
    done
    case "$*" in
      *"[USAGE:compact-follow]"*)
        printf 'compact-follow resume=%s\n' "$resume" >> "$calls"
        printf '%s\n' '{"type":"assistant","message":{"id":"msg-cf-1","model":"claude-sonnet-4-6","usage":{"input_tokens":25000,"cache_read_input_tokens":5000,"output_tokens":400}}}'
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-2","result":"claude compact follow ok","usage":{"input_tokens":25000,"cache_read_input_tokens":5000,"output_tokens":400}}'
        ;;
      *"[USAGE:high]"*)
        printf 'high\n' >> "$calls"
        printf '%s\n' '{"type":"assistant","message":{"id":"msg-high-1","model":"claude-sonnet-4-6","usage":{"input_tokens":20000,"cache_read_input_tokens":10000,"output_tokens":500}}}'
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude high reply","usage":{"input_tokens":20000,"cache_read_input_tokens":10000,"output_tokens":500}}'
        ;;
      *"[USAGE:unknown]"*)
        printf 'unknown\n' >> "$calls"
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude unknown reply"}'
        ;;
      *"[USAGE:zero]"*)
        printf 'zero\n' >> "$calls"
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude zero reply","usage":{"input_tokens":0,"output_tokens":0}}'
        ;;
      *)
        printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"cl-c58-1","result":"claude compact summary ok","usage":{"input_tokens":1200,"output_tokens":300}}'
        ;;
    esac
    ;;
  *)
    printf '{"models":[{"value":"claude-sonnet-4-6","displayName":"Sonnet 4.6"},{"value":"claude-opus-4-6[1m]","displayName":"Opus 4.6 1M"}]}\n'
    ;;
esac
"#;
    fs::write(&claude_path, claude_script).expect("write fake claude");
    fs::set_permissions(&claude_path, fs::Permissions::from_mode(0o755)).expect("chmod claude");

    claude_path
}

pub(crate) fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("mkdir repo");
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "C58 Test"],
        &["config", "user.email", "c58@example.com"],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git init");
        assert!(st.success(), "git {args:?} failed");
    }
    fs::write(dir.join("README.md"), "# c58 repo\n").expect("write README");
    for args in [&["add", "README.md"][..], &["commit", "-m", "init"]] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git commit");
        assert!(st.success(), "git {args:?} failed");
    }
}

pub(crate) fn seed_settings_with_fake_claude(data_dir: &Path, claude_bin: &Path) {
    fs::create_dir_all(data_dir).expect("mkdir data_dir");
    let settings = json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "providers": {
            "claude": { "path": claude_bin.display().to_string() },
            "allowlist": [
                { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" },
                { "provider": "claude", "model": "claude-opus-4-6[1m]", "account": "default" }
            ]
        }
    });
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).expect("encode settings"),
    )
    .expect("write settings.json");
}

pub(crate) fn start_isolated_server(journey: &Journey, token: &str) -> String {
    let root = &journey.root;
    let data_dir = &root.join("data");
    let lock_home = &root.join("lock-home");
    let claude_bin = &root.join("bin/claude");
    fs::create_dir_all(lock_home).expect("mkdir lock_home");
    let bin = crate::test_server_bin::af_desk_server_bin();
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let state_root = root.join("af-state-root");
    fs::create_dir_all(&state_root).expect("mkdir state_root");
    let mut cmd = Command::new(&bin);
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--data-dir")
        .arg(data_dir)
        .arg("--lock-home")
        .arg(lock_home)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", data_dir)
        .env("AF_DESK_HOME", data_dir)
        .env("HOME", lock_home)
        .env_remove("AF_BIN")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", claude_bin)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    *journey.server.lock().unwrap() = Some(child);
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready JSON");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], json!(true), "unexpected ready: {ready}");
    let port = ready["port"].as_u64().expect("ready port");
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    format!("http://127.0.0.1:{port}")
}

pub(crate) fn http_json(
    base_url: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http:// base_url");
    let mut stream = TcpStream::connect(addr).expect("connect server");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("set timeout");
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("encode body"))
        .unwrap_or_default();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if let Some(tok) = token {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if !payload.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).expect("write headers");
    if !payload.is_empty() {
        stream.write_all(&payload).expect("write payload");
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_raw) = text.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("parse HTTP status");
    let trimmed = body_raw.trim();
    let parsed = if trimmed.is_empty() {
        Value::Null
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
        serde_json::from_str(&decoded).unwrap_or(Value::Null)
    } else {
        serde_json::from_str(trimmed).unwrap_or(Value::Null)
    };
    (status, parsed)
}

fn pair_device(
    base_url: &str,
    host_token: &str,
    scope: &str,
    name: &str,
) -> (String, String, String) {
    let (st_pair, pair_json) = http_json(
        base_url,
        "POST",
        "/api/network/mobile-pair",
        Some(host_token),
        Some(&json!({ "scope": scope, "allowLoopback": true })),
    );
    assert_eq!(st_pair, 200, "mobile-pair failed: {st_pair} {pair_json}");
    let code = pair_json["code"].as_str().expect("pair code");
    let env_id = pair_json["environmentId"].as_str().expect("env id");
    let (st_ex, ex_json) = http_json(
        base_url,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": name,
            "platform": "macos",
            "env": env_id,
        })),
    );
    assert_eq!(st_ex, 200, "pair/exchange failed: {st_ex} {ex_json}");
    let device_id = ex_json["sessionId"]
        .as_str()
        .expect("device sessionId")
        .to_string();
    let device_token = ex_json["sessionToken"]
        .as_str()
        .expect("device sessionToken")
        .to_string();
    let bound_base = format!(
        "http://{}",
        ex_json["boundHost"].as_str().expect("boundHost")
    );
    (device_id, device_token, bound_base)
}

fn desk_db(data_dir: &Path, sql: &str) -> String {
    let output = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(data_dir.join("agentflow.db"))
        .arg(sql)
        .output()
        .expect("spawn sqlite3");
    assert!(
        output.status.success(),
        "sqlite3: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn seed_wall_run(data_dir: &Path, bot_id: &str, run_id: &str) {
    desk_db(
        data_dir,
        &format!(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) VALUES ('{run_id}', '{bot_id}', 'custom', 'chain-{run_id}', 'owner', 0, 1, 1, 'WAITING_HUMAN_WALL', 100000, unixepoch() * 1000, unixepoch() * 1000)"
        ),
    );
}

fn stop_wall_run(data_dir: &Path, run_id: &str) {
    desk_db(
        data_dir,
        &format!("UPDATE bot_runs SET state = 'ESTOPPED' WHERE run_id = '{run_id}'"),
    );
}

fn bot_run_state(data_dir: &Path, run_id: &str) -> String {
    desk_db(
        data_dir,
        &format!("SELECT state FROM bot_runs WHERE run_id = '{run_id}'"),
    )
}

fn wait_server_session_idle(base_url: &str, token: &str, sid: &str, min_turns: usize) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        let (st, snap) = http_json(
            base_url,
            "GET",
            &format!("/api/sessions/{sid}/snapshot"),
            Some(token),
            None,
        );
        if st == 200 {
            if snap["turns"].as_array().is_some_and(|turns| {
                turns
                    .iter()
                    .any(|t| matches!(t["status"].as_str(), Some("failed" | "cancelled")))
            }) {
                panic!(
                    "C58 session {sid} turn failed: status={} turns={}",
                    snap["session"]["status"], snap["turns"]
                );
            }
            let done_turns = snap["turns"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|t| {
                            t["status"] != "running"
                                && t["status"] != "starting"
                                && t["status"] != "queued"
                        })
                        .count()
                })
                .unwrap_or(0);
            if snap["session"]["status"] == "idle" && done_turns >= min_turns {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    panic!("timed out waiting for session {sid} idle with >= {min_turns} turns");
}

pub(crate) async fn wait_for(
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut pred: impl FnMut(&mut AsyncApp) -> bool,
) {
    let started = Instant::now();
    while !pred(cx) {
        assert!(started.elapsed() < timeout, "timed out waiting for {label}");
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-c58-gpui-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));
    let root = &journey.root;
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let repo_dir = root.join("demo-repo");
    fs::create_dir_all(&bin_dir).expect("mkdir bin_dir");
    init_git_repo(&repo_dir);
    let args_log = bin_dir.join("calls.log");
    let claude_bin = write_fake_c58_cli(&bin_dir);
    seed_settings_with_fake_claude(&data_dir, &claude_bin);

    let host_token = "c58-gpui-journey-token-0123456789";
    let base_url = start_isolated_server(&journey, host_token);

    let (st_proj, proj_json) = http_json(
        &base_url,
        "POST",
        "/api/projects",
        Some(host_token),
        Some(&json!({
            "name": "c58-demo-repo",
            "path": repo_dir.display().to_string(),
        })),
    );
    assert!(
        st_proj == 200 || st_proj == 201,
        "create project: {st_proj} {proj_json}"
    );
    let project_id = proj_json["project"]["id"]
        .as_str()
        .or_else(|| proj_json["id"].as_str())
        .expect("project_id")
        .to_string();

    let (st_sess, sess_json) = http_json(
        &base_url,
        "POST",
        "/api/sessions",
        Some(host_token),
        Some(&json!({
            "projectId": project_id,
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "role": "worker",
            "title": "C58 GPUI Context Session",
            "cwd": repo_dir.display().to_string(),
        })),
    );
    assert!(
        st_sess == 200 || st_sess == 201,
        "create session: {st_sess} {sess_json}"
    );
    let sid = sess_json["sessionId"]
        .as_str()
        .or_else(|| sess_json["session"]["id"].as_str())
        .expect("session_id")
        .to_string();

    let (_ro_id, ro_token, ro_base) =
        pair_device(&base_url, host_token, "mobile:readonly", "C58 Readonly");
    let (std_id, std_token, std_base) =
        pair_device(&base_url, host_token, "mobile:standard", "C58 Standard");

    let base_url_for_app = base_url;
    let data_dir_for_app = data_dir;

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    check_request_heads();
    let usage_requests = UsageRequestCounter::start(&base_url_for_app);
    let client = DeskClient::new(DeskConfig::new(&usage_requests.url, host_token).expect("cfg"))
        .expect("client");
    backend.connect_client(client);
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let journey_completed = Arc::new(AtomicBool::new(false));
    let journey_completed_app = Arc::clone(&journey_completed);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());

            let backend_for_win = Arc::clone(&backend);
            let args_win = args.clone();
            let window_bounds = WindowBounds::Windowed(Bounds::new(
                Point::new(px(-20000.0), px(-20000.0)),
                size(px(1440.0), px(900.0)),
            ));
            let entity_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let entity_slot_init = Arc::clone(&entity_slot);
            let app_handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(window_bounds),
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
                                backend_for_win,
                                bench,
                                ui_rx,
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

            let app_entity = entity_slot
                .lock()
                .expect("entity_slot")
                .take()
                .expect("DeskApp entity");

            cx.spawn(async move |cx: &mut AsyncApp| {
                wait_for(
                    cx,
                    "session metadata loaded",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| app.sessions_meta.contains_key(&sid))
                            .unwrap_or(false)
                    },
                )
                .await;

                let _ = ui_tx.try_send(BackendMsg::SelectSession(sid.clone()));
                wait_for(
                    cx,
                    "initial unknown contextUsage loaded in ThreadPane",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let pane = app.thread_pane.read(cx);
                                pane.session_id.as_deref() == Some(sid.as_str())
                                    && pane.session_context_usage.is_some()
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                let initial_ctx = app_entity
                    .read_with(cx, |app, cx| {
                        app.thread_pane
                            .read(cx)
                            .session_context_usage
                            .clone()
                            .expect("initial context_usage")
                    })
                    .expect("read initial context_usage");
                assert_eq!(initial_ctx.usage_status, "unknown");
                assert_eq!(initial_ctx.used_tokens, None);
                assert_eq!(initial_ctx.context_window_tokens, Some(200_000));
                assert_eq!(initial_ctx.compaction.owner, "provider");
                assert_eq!(initial_ctx.compaction.source, "provider_default");
                assert_eq!(initial_ctx.compaction.auto_compact_count, 0);
                assert_eq!(initial_ctx.compaction.manual_compact_count, 0);
                let d_init = build_session_context_display(&initial_ctx);
                assert!(!d_init.is_observed);
                assert_eq!(d_init.usage_summary, "미상(—) / 200K · 잔량 —");
                assert_eq!(d_init.used_percent_clamped, None);
                eprintln!("C58_STEP1_UNKNOWN_VS_ZERO_INITIAL_VERIFIED");

                let (st_u, _) = http_json(
                    &base_url_for_app,
                    "POST",
                    &format!("/api/sessions/{sid}/messages"),
                    Some(host_token),
                    Some(&json!({ "text": "[USAGE:unknown] turn 1" })),
                );
                assert_eq!(st_u, 200);
                wait_server_session_idle(&base_url_for_app, host_token, &sid, 1);
                let (st_u_usage, u_usage_json) = http_json(
                    &base_url_for_app,
                    "GET",
                    &format!("/api/usage/sessions/{sid}"),
                    Some(host_token),
                    None,
                );
                assert_eq!(st_u_usage, 200);
                assert_eq!(u_usage_json["turns"], json!(0));
                assert_eq!(u_usage_json["totals"]["usageStatus"], json!("no_data"));
                assert_eq!(
                    u_usage_json["contextUsage"]["usageStatus"],
                    json!("unknown")
                );
                assert!(u_usage_json["contextUsage"]["usedTokens"].is_null());
                backend.refresh_status_bar_session_usage(sid.clone());
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                wait_for(
                    cx,
                    "post-unknown turn usage",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.usage_status == "unknown" && u.used_tokens.is_none()
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                let fetches_before_zero = usage_requests.times(&sid).len();
                let (st_z, _) = http_json(
                    &base_url_for_app,
                    "POST",
                    &format!("/api/sessions/{sid}/messages"),
                    Some(host_token),
                    Some(&json!({ "text": "[USAGE:zero] turn 2" })),
                );
                assert_eq!(st_z, 200);
                wait_server_session_idle(&base_url_for_app, host_token, &sid, 2);
                let zero_idle_at = Instant::now();
                wait_for(
                    cx,
                    "observed zero contextUsage in ThreadPane without a manual fetch",
                    USAGE_THROTTLE * 3,
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.usage_status == "observed" && u.used_tokens == Some(0)
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                let zero_ctx = app_entity
                    .read_with(cx, |app, cx| {
                        app.thread_pane
                            .read(cx)
                            .session_context_usage
                            .clone()
                            .expect("zero context_usage")
                    })
                    .expect("read zero context");
                let d_zero = build_session_context_display(&zero_ctx);
                assert!(d_zero.is_observed);
                assert_eq!(d_zero.usage_summary, "0 / 200K · 잔량 200K · 0%");
                assert_eq!(d_zero.used_percent_clamped, Some(0.0));
                let zero_fetches = usage_requests.times(&sid).len() - fetches_before_zero;
                assert!(
                    (1..=2).contains(&zero_fetches),
                    "expected 1..=2 automatic usage fetches after turn 2, got {zero_fetches}"
                );
                eprintln!(
                    "C58_STEP2_OBSERVED_ZERO_VERIFIED refreshed_after={:?} fetches={zero_fetches}",
                    zero_idle_at.elapsed()
                );

                let [bot_a, bot_b] = ["c58-usage-a", "c58-usage-b"].map(|slug| {
                    let (status, body) = http_json(
                        &base_url_for_app,
                        "POST",
                        "/api/bots",
                        Some(host_token),
                        Some(&json!({
                            "slug": slug,
                            "displayName": slug,
                            "kind": "specialist",
                            "role": "ops",
                            "autonomyLevel": 2,
                            "agentHarness": "claude",
                            "model": "claude-sonnet-4-6",
                        })),
                    );
                    assert!(
                        matches!(status, 200 | 201),
                        "create {slug}: {status} {body}"
                    );
                    body["botId"]
                        .as_str()
                        .or_else(|| body["bot"]["botId"].as_str())
                        .expect("bot_id")
                        .to_string()
                });
                let usage_a = format!("bot:{bot_a}");
                let usage_b = format!("bot:{bot_b}");
                backend.refresh_bots();
                wait_for(cx, "usage bots listed", Duration::from_secs(15), |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let bots = app.bots_pane.read(cx).bots();
                            [&bot_a, &bot_b]
                                .iter()
                                .all(|id| bots.iter().any(|b| &b.bot_id == *id))
                        })
                        .unwrap_or(false)
                })
                .await;
                let usage_observed = |cx: &mut AsyncApp, id: &str| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let pane = app.bots_pane.read(cx);
                            (pane.usage_id().as_deref() == Some(id))
                                .then(|| pane.usage_display().map(|d| d.is_observed))
                                .flatten()
                        })
                        .ok()
                        .flatten()
                };
                let replies = |cx: &mut AsyncApp| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            app.bots_pane
                                .read(cx)
                                .messages_by_bot
                                .get(&bot_a)
                                .map_or(0, |list| {
                                    list.iter()
                                        .filter(|m| {
                                            m.role == "assistant"
                                                && is_final_bot_view_message(m)
                                                && m.content == "claude compact summary ok"
                                        })
                                        .count()
                                })
                        })
                        .unwrap_or(0)
                };
                let refetch_pending = |cx: &mut AsyncApp| {
                    app_entity
                        .read_with(cx, |app, _| app.bots_usage_refetch.is_some())
                        .expect("read pending refetch")
                };
                let dispatched_at = |cx: &mut AsyncApp, id: &str| {
                    app_entity
                        .read_with(cx, |app, _| {
                            app.bots_last_usage_fetch
                                .as_ref()
                                .filter(|fetch| fetch.session_id == id)
                                .map(|fetch| fetch.at)
                        })
                        .expect("read last usage fetch")
                        .expect("usage fetch dispatched")
                };
                let assert_inside_throttle = |fetched_at: Instant| {
                    let elapsed = fetched_at.elapsed();
                    assert!(
                        elapsed < USAGE_THROTTLE - Duration::from_millis(300),
                        "reply took {elapsed:?}, so the usage throttle was not exercised"
                    );
                    elapsed
                };
                let window_handle: AnyWindowHandle = app_handle.into();
                let send = |cx: &mut AsyncApp, text: &str| {
                    window_handle
                        .update(cx, |_, window, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.bots_pane.update(cx, |pane, cx| {
                                    pane.focus_handle.focus(window);
                                    pane.replace_text_in_range(None, text, window, cx);
                                });
                            });
                            window.draw(cx).clear();
                            window.dispatch_keystroke(
                                Keystroke::parse("enter").expect("enter keystroke"),
                                cx,
                            );
                        })
                        .expect("send bot message");
                };

                ui_tx
                    .try_send(BackendMsg::SelectBot(bot_a.clone()))
                    .expect("select bot A");
                wait_for(
                    cx,
                    "bot A usage before the first turn",
                    Duration::from_secs(15),
                    |cx| usage_observed(cx, &usage_a) == Some(false),
                )
                .await;
                assert_eq!(
                    usage_requests.times(&usage_a).len(),
                    1,
                    "opening bot A fetches usage once"
                );
                let opened_at = dispatched_at(cx, &usage_a);
                send(cx, "C58 bot turn 1");
                wait_for(cx, "bot reply 1 rendered", Duration::from_secs(15), |cx| {
                    replies(cx) == 1
                })
                .await;
                let reply_after = assert_inside_throttle(opened_at);
                assert_eq!(
                    usage_requests.times(&usage_a).len(),
                    1,
                    "usage refresh after the reply must be throttled"
                );
                assert!(refetch_pending(cx), "throttled refresh must be rescheduled");
                wait_for(
                    cx,
                    "bot usage refreshed after the completed turn",
                    Duration::from_secs(15),
                    |cx| usage_observed(cx, &usage_a) == Some(true),
                )
                .await;
                cx.background_executor().timer(USAGE_THROTTLE * 2).await;
                let gap = dispatched_at(cx, &usage_a) - opened_at;
                eprintln!("C58_STEP2A reply_after={reply_after:?} dispatch_gap={gap:?}");
                assert_eq!(
                    usage_requests.times(&usage_a).len(),
                    2,
                    "one trailing usage fetch"
                );
                assert!(
                    gap >= USAGE_THROTTLE,
                    "trailing usage fetch came before the throttle ended: {gap:?}"
                );
                let bot_display = app_entity
                    .read_with(cx, |app, cx| app.bots_pane.read(cx).usage_display())
                    .expect("read bot usage display")
                    .expect("bot usage display present");
                assert_eq!(bot_display.owner_label, "Desk");
                assert_eq!(bot_display.source_label, "Desk 직접 요약 (최근 20개)");
                assert_eq!(
                    bot_display.policy_summary,
                    "설정 기준 · 최근 20개 유지 (전역 임계값 미적용)"
                );
                assert_eq!(
                    bot_display.counts_summary,
                    "실제 압축 · Desk 0 · 프로바이더 0 · 합계 0"
                );
                eprintln!("C58_STEP2A_BOT_USAGE_REFRESHED_VERIFIED");

                send(cx, "C58 bot turn 2");
                wait_for(
                    cx,
                    "usage fetch triggered by the second send",
                    Duration::from_secs(15),
                    |_| usage_requests.times(&usage_a).len() == 3,
                )
                .await;
                let resent_at = dispatched_at(cx, &usage_a);
                wait_for(cx, "bot reply 2 rendered", Duration::from_secs(15), |cx| {
                    replies(cx) == 2
                })
                .await;
                assert_inside_throttle(resent_at);
                let before_switch = usage_requests.times(&usage_a).len();
                assert_eq!(before_switch, 3, "reply 2 must wait for the throttle");
                assert!(
                    refetch_pending(cx),
                    "bot A must have a pending usage refetch before the switch"
                );
                ui_tx
                    .try_send(BackendMsg::SelectBot(bot_b.clone()))
                    .expect("select bot B");
                wait_for(cx, "bot B usage", Duration::from_secs(15), |cx| {
                    usage_observed(cx, &usage_b) == Some(false)
                })
                .await;
                let still_pending = refetch_pending(cx);
                cx.background_executor().timer(USAGE_THROTTLE * 2).await;
                let fetched_b = usage_requests.times(&usage_b);
                eprintln!("C58_STEP2A switch still_pending={still_pending}");
                assert!(!still_pending, "opening bot B must cancel bot A's refetch");
                assert_eq!(fetched_b.len(), 1, "bot B fetches usage once");
                assert_eq!(
                    usage_requests.times(&usage_a).len(),
                    before_switch,
                    "bot A must not fetch usage after the switch"
                );
                eprintln!("C58_STEP2A_BOT_SWITCH_CANCELS_REFETCH_VERIFIED");

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane
                            .update(cx, |pane, _| pane.messages_by_bot.remove(&bot_a))
                    })
                    .expect("drop bot A history");
                ui_tx
                    .try_send(BackendMsg::SelectBot(bot_a.clone()))
                    .expect("reopen bot A");
                wait_for(cx, "bot A history", Duration::from_secs(15), |cx| {
                    replies(cx) == 2
                })
                .await;
                cx.background_executor().timer(USAGE_THROTTLE * 3).await;
                assert_eq!(
                    usage_requests.times(&usage_a).len(),
                    before_switch + 2,
                    "reopening fetches once, and once more for history loaded later"
                );
                assert!(!refetch_pending(cx), "history must not keep refetching");
                eprintln!("C58_STEP2A_LATE_HISTORY_ONE_EXTRA_FETCH_VERIFIED");

                let wall_requests = format!("wall:{bot_a}");
                let wall_card = |cx: &mut AsyncApp| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let state = app.bots_pane.read(cx).browser_view_state(&bot_a);
                            (
                                state.is_some_and(|state| state.active_wall.is_some()),
                                state.map(|state| state.wall_card.clone()).unwrap_or_default(),
                            )
                        })
                        .expect("read browser wall card")
                };
                let wall_event = |run_id: &str| desk_protocol::BotBrowserWallEvent {
                    bot_id: bot_a.clone(),
                    run_id: Some(run_id.to_string()),
                    wall_kind: "sign_in".to_string(),
                    site_etld1: "example.com".to_string(),
                    ..Default::default()
                };
                let show_wall = |run_id: &str| {
                    ui_tx
                        .try_send(BackendMsg::BotBrowserWall(wall_event(run_id)))
                        .expect("show browser wall");
                };
                seed_wall_run(&data_dir_for_app, &bot_a, "run-wall");
                show_wall("run-wall");
                wait_for(cx, "browser wall card", Duration::from_secs(15), |cx| {
                    wall_card(cx).0
                })
                .await;
                for collapsed in [true, false, true] {
                    app_entity
                        .update(cx, |app, cx| {
                            app.bots_pane.update(cx, |pane, cx| {
                                pane.set_browser_wall_collapsed(&bot_a, collapsed, cx);
                            });
                        })
                        .expect("fold browser wall");
                    window_handle
                        .update(cx, |_, window, cx| window.draw(cx).clear())
                        .expect("draw browser wall");
                    let (shown, card) = wall_card(cx);
                    assert!(shown && card.collapsed == collapsed);
                }
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                assert_eq!(usage_requests.times(&wall_requests).len(), 0);
                assert_eq!(
                    bot_run_state(&data_dir_for_app, "run-wall"),
                    "WAITING_HUMAN_WALL"
                );
                eprintln!("C58_STEP2A_WALL_LATER_SENDS_NOTHING_VERIFIED");

                let answer_wall = |answer: BrowserWallAnswer, cx: &mut AsyncApp| {
                    app_entity
                        .update(cx, |app, cx| {
                            app.bots_pane.update(cx, |pane, cx| {
                                pane.answer_browser_wall(&bot_a, answer, cx);
                                pane.answer_browser_wall(&bot_a, answer, cx);
                            });
                        })
                        .expect("answer browser wall");
                };
                answer_wall(BrowserWallAnswer::Abort, cx);
                assert!(wall_card(cx).0, "the card stays until the server answers");
                wait_for(cx, "browser wall closed", Duration::from_secs(15), |cx| {
                    !wall_card(cx).0
                })
                .await;
                assert_eq!(usage_requests.times(&wall_requests).len(), 1);
                assert_eq!(
                    bot_run_state(&data_dir_for_app, "run-wall"),
                    "CANCELLED"
                );
                eprintln!("C58_STEP2A_WALL_QUIT_CANCELS_ONCE_VERIFIED");
                wait_for(
                    cx,
                    "browser session closed",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.bots_pane
                                    .read(cx)
                                    .browser_view_state(&bot_a)
                                    .and_then(|state| state.steps.last())
                                    .is_some_and(|step| step.kind == "close")
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.apply_browser_wall(wall_event("run-wall"), cx);
                            pane.answer_browser_wall(&bot_a, BrowserWallAnswer::Abort, cx);
                            pane.answer_browser_wall(&bot_a, BrowserWallAnswer::Abort, cx);
                        });
                    })
                    .expect("answer a wall whose run is already over");
                assert!(wall_card(cx).0);
                wait_for(
                    cx,
                    "rejected quit keeps the card and says why",
                    Duration::from_secs(15),
                    |cx| {
                        let (shown, card) = wall_card(cx);
                        shown && card.sending.is_none() && card.error.is_some()
                    },
                )
                .await;
                window_handle
                    .update(cx, |_, window, cx| window.draw(cx).clear())
                    .expect("draw rejected browser wall");
                assert_eq!(usage_requests.times(&wall_requests).len(), 2);
                assert_eq!(
                    wall_card(cx).1.error.as_deref(),
                    Some("그만두지 못했어요. 이미 끝났거나 취소한 일이에요.")
                );
                eprintln!("C58_STEP2A_WALL_REJECTED_QUIT_KEEPS_CARD_VERIFIED");
                assert!(wall_card(cx).1.run_over);
                app_entity
                    .update(cx, |app, cx| {
                        app.bots_pane.update(cx, |pane, cx| {
                            pane.close_finished_browser_wall(&bot_a, cx);
                        });
                    })
                    .expect("close the finished browser wall");
                assert!(!wall_card(cx).0);
                assert_eq!(usage_requests.times(&wall_requests).len(), 2);
                eprintln!("C58_STEP2A_WALL_OVER_CLOSES_WITHOUT_ASKING_VERIFIED");

                seed_wall_run(&data_dir_for_app, &bot_a, "run-wall-stopped");
                show_wall("run-wall-stopped");
                wait_for(cx, "wall before the stop", Duration::from_secs(15), |cx| {
                    wall_card(cx).0
                })
                .await;
                backend.refresh_bots();
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                assert!(wall_card(cx).0, "a waiting run keeps its wall");
                stop_wall_run(&data_dir_for_app, "run-wall-stopped");
                backend.refresh_bots();
                wait_for(
                    cx,
                    "wall removed after its run was stopped",
                    Duration::from_secs(15),
                    |cx| !wall_card(cx).0,
                )
                .await;
                assert_eq!(usage_requests.times(&wall_requests).len(), 2);
                eprintln!("C58_STEP2A_WALL_STOPPED_ELSEWHERE_GOES_AWAY_VERIFIED");

                seed_wall_run(&data_dir_for_app, &bot_a, "run-wall-done");
                show_wall("run-wall-done");
                wait_for(cx, "next browser wall card", Duration::from_secs(15), |cx| {
                    let (shown, card) = wall_card(cx);
                    shown && card.error.is_none()
                })
                .await;
                answer_wall(BrowserWallAnswer::Finish, cx);
                assert!(wall_card(cx).0, "the card stays until the server answers");
                wait_for(cx, "finished browser wall", Duration::from_secs(15), |cx| {
                    !wall_card(cx).0
                })
                .await;
                assert_eq!(usage_requests.times(&wall_requests).len(), 3);
                assert_eq!(
                    bot_run_state(&data_dir_for_app, "run-wall-done"),
                    "DONE"
                );
                eprintln!("C58_STEP2A_WALL_FINISH_COMPLETES_ONCE_VERIFIED");

                let expected_conn = backend.connection_generation();
                backend.refresh_settings_document();
                wait_for(
                    cx,
                    "settings document loaded for current connection",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, _| {
                                app.settings_document_connection.load(Ordering::Acquire)
                                    == expected_conn
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                eprintln!("C58_STEP2B_SETTINGS_DOC_READY conn={expected_conn}");

                app_entity
                    .update(cx, |app, cx| {
                        app.navigate_to_settings(None, cx);
                        app.settings_pane.update(cx, |pane, cx| {
                            pane.apply_global_compaction_threshold(50, cx);
                        });
                    })
                    .expect("apply global 50% threshold");
                wait_for(
                    cx,
                    "global 50% inherited into ThreadPane",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.compaction.source == "user_setting"
                                            && u.compaction.owner == "user"
                                            && u.compaction.inherited_from.as_deref()
                                                == Some("global")
                                            && u.compaction.threshold_percent == Some(50)
                                            && u.compaction.threshold_tokens == Some(100_000)
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                eprintln!("C58_STEP2C_GLOBAL_50_INHERITED_VERIFIED");

                let idle_shown = |cx: &AsyncApp| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let compaction = &app.settings_pane.read(cx).settings.compaction;
                            (
                                compaction.idle_compact_enabled,
                                compaction.idle_compact_min_used_percent,
                            )
                        })
                        .expect("read idle compaction")
                };
                let idle_saved = || {
                    let (status, body) = http_json(
                        &base_url_for_app,
                        "GET",
                        "/api/settings",
                        Some(host_token),
                        None,
                    );
                    assert_eq!(status, 200, "read saved settings");
                    let settings = body.get("settings").unwrap_or(&body);
                    (
                        settings["compaction"]["idleCompactEnabled"].as_bool(),
                        settings["compaction"]["idleCompactMinUsedPercent"].as_u64(),
                        settings["compaction"]["autoCompactThresholdPercent"].as_u64(),
                    )
                };
                assert_eq!(idle_shown(cx), (Some(false), Some(50)));
                app_entity
                    .update(cx, |app, cx| {
                        app.settings_pane.update(cx, |pane, cx| {
                            pane.set_idle_compaction_enabled(true, cx);
                        });
                    })
                    .expect("turn on idle compaction");
                wait_for(
                    cx,
                    "idle compaction saved",
                    Duration::from_secs(15),
                    |_| idle_saved() == (Some(true), Some(50), Some(50)),
                )
                .await;
                app_entity
                    .update(cx, |app, cx| {
                        app.settings_pane.update(cx, |pane, cx| {
                            pane.set_idle_compaction_min_used_percent(75, cx);
                        });
                    })
                    .expect("choose idle compaction size");
                wait_for(
                    cx,
                    "idle compaction size saved",
                    Duration::from_secs(15),
                    |cx| {
                        idle_saved() == (Some(true), Some(75), Some(50))
                            && app_entity
                                .read_with(cx, |app, cx| {
                                    app.settings_pane.read(cx).settings_are_saved()
                                })
                                .unwrap_or(false)
                    },
                )
                .await;
                app_entity
                    .update(cx, |app, cx| {
                        app.settings_pane.update(cx, |pane, _| {
                            pane.settings.compaction.idle_compact_enabled = None;
                            pane.settings.compaction.idle_compact_min_used_percent = None;
                        });
                    })
                    .expect("forget idle compaction");
                backend.refresh_settings_document();
                wait_for(
                    cx,
                    "idle compaction read back from the server",
                    Duration::from_secs(15),
                    |cx| idle_shown(cx) == (Some(true), Some(75)),
                )
                .await;
                eprintln!("C58_STEP2D_IDLE_COMPACTION_SAVED_AND_READ_BACK_VERIFIED");

                app_entity
                    .update(cx, |app, cx| {
                        app.settings_pane.update(cx, |pane, cx| {
                            pane.set_idle_compaction_min_used_percent(20, cx);
                            assert_eq!(
                                pane.settings.compaction.idle_compact_min_used_percent,
                                Some(20)
                            );
                        });
                    })
                    .expect("send a size the server rejects");
                wait_for(
                    cx,
                    "rejected idle compaction size rolls back with a reason",
                    Duration::from_secs(15),
                    |cx| {
                        idle_shown(cx) == (Some(true), Some(75))
                            && app_entity
                                .read_with(cx, |app, cx| {
                                    app.settings_pane
                                        .read(cx)
                                        .notice
                                        .as_ref()
                                        .is_some_and(|(text, is_error)| {
                                            *is_error && !text.trim().is_empty()
                                        })
                                })
                                .expect("read settings notice")
                    },
                )
                .await;
                assert_eq!(idle_saved(), (Some(true), Some(75), Some(50)));
                eprintln!("C58_STEP2D_IDLE_COMPACTION_REJECTION_ROLLS_BACK_VERIFIED");
                app_entity
                    .update(cx, |app, cx| {
                        assert_eq!(app.center_mode, crate::CenterMode::Settings);
                        app.thread_pane.update(cx, |pane, _| {
                            pane.compaction_threshold_draft_percent = Some(25);
                        });
                    })
                    .expect("select unapplied preset");

                let conn_gen = backend.connection_generation();
                backend.update_session_model(
                    conn_gen,
                    sid.clone(),
                    1,
                    UpdateSessionRequest {
                        provider: Some("claude".to_string()),
                        model: Some(Some("claude-opus-4-6[1m]".to_string())),
                        ..Default::default()
                    },
                    None,
                    ProviderRegistry::default(),
                );
                wait_for(
                    cx,
                    "model switch updates contextWindow to 1M and threshold to 500K",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.model.as_deref() == Some("claude-opus-4-6[1m]")
                                            && u.context_window_tokens == Some(1_000_000)
                                            && u.remaining_tokens == Some(1_000_000)
                                            && u.compaction.threshold_tokens == Some(500_000)
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                app_entity
                    .read_with(cx, |app, cx| {
                        assert_eq!(
                            app.thread_pane.read(cx).compaction_threshold_draft_percent,
                            Some(25)
                        );
                    })
                    .expect("model usage refresh preserves unapplied preset");
                eprintln!("C58_STEP3_MODEL_SWITCH_WINDOW_VERIFIED");

                backend.update_session_model(
                    conn_gen,
                    sid.clone(),
                    2,
                    UpdateSessionRequest {
                        provider: Some("claude".to_string()),
                        model: Some(Some("claude-sonnet-4-6".to_string())),
                        ..Default::default()
                    },
                    None,
                    ProviderRegistry::default(),
                );
                wait_for(
                    cx,
                    "model switch back to 200K",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.model.as_deref() == Some("claude-sonnet-4-6")
                                            && u.context_window_tokens == Some(200_000)
                                            && u.compaction.threshold_tokens == Some(100_000)
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.apply_session_compaction_custom_percent(10, cx);
                        });
                    })
                    .expect("apply session custom 10%");
                wait_for(
                    cx,
                    "session_override 10% reflected in ThreadPane",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let pane = app.thread_pane.read(cx);
                                !pane.compaction_policy_pending
                                    && pane.session_context_usage.as_ref().is_some_and(|u| {
                                        u.compaction.source == "session_override"
                                            && u.compaction.owner == "session"
                                            && u.compaction.threshold_percent == Some(10)
                                            && u.compaction.threshold_tokens == Some(20_000)
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.delegate_session_compaction_to_provider(cx);
                        });
                    })
                    .expect("delegate session to provider");
                wait_for(
                    cx,
                    "session_provider_delegation reflected",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let pane = app.thread_pane.read(cx);
                                !pane.compaction_policy_pending
                                    && pane.session_context_usage.as_ref().is_some_and(|u| {
                                        u.compaction.source == "session_provider_delegation"
                                            && u.compaction.owner == "provider"
                                            && u.compaction.threshold_percent.is_none()
                                            && u.compaction.threshold_tokens.is_none()
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.release_session_compaction_override(cx);
                        });
                    })
                    .expect("release override to inherit global");
                wait_for(
                    cx,
                    "inherit restores user_setting 50%",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                let pane = app.thread_pane.read(cx);
                                !pane.compaction_policy_pending
                                    && pane.session_context_usage.as_ref().is_some_and(|u| {
                                        u.compaction.source == "user_setting"
                                            && u.compaction.owner == "user"
                                            && u.compaction.threshold_percent == Some(50)
                                            && u.compaction.threshold_tokens == Some(100_000)
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                app_entity
                    .update(cx, |app, cx| {
                        app.settings_pane.update(cx, |pane, cx| {
                            pane.clear_global_compaction_threshold(cx);
                        });
                    })
                    .expect("clear global threshold");
                wait_for(
                    cx,
                    "clearing global reverts to provider_default",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.compaction.source == "provider_default"
                                            && u.compaction.owner == "provider"
                                            && u.compaction.threshold_percent.is_none()
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                eprintln!("C58_STEP4_OWNER_OVERRIDE_DELEGATE_RELEASE_VERIFIED");

                let auto_context = auto_context::Screen {
                    app: &app_entity,
                    window: window_handle,
                    open: &ui_tx,
                    bot_id: &bot_a,
                    token: host_token,
                };
                auto_context.save(cx, &base_url_for_app).await;

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.apply_session_compaction_custom_percent(10, cx);
                        });
                    })
                    .expect("re-apply custom 10% for actual compaction test");
                wait_for(cx, "custom 10% active", Duration::from_secs(15), |cx| {
                    app_entity
                        .read_with(cx, |app, cx| {
                            let pane = app.thread_pane.read(cx);
                            !pane.compaction_policy_pending
                                && pane.session_context_usage.as_ref().is_some_and(|u| {
                                    u.compaction.source == "session_override"
                                        && u.compaction.threshold_percent == Some(10)
                                })
                        })
                        .unwrap_or(false)
                })
                .await;

                let fetches_before_turn = usage_requests.times(&sid).len();
                let (st_hi, _) = http_json(
                    &base_url_for_app,
                    "POST",
                    &format!("/api/sessions/{sid}/messages"),
                    Some(host_token),
                    Some(&json!({ "text": "[USAGE:high] turn 3 exceeds 10% threshold" })),
                );
                assert_eq!(st_hi, 200);
                wait_server_session_idle(&base_url_for_app, host_token, &sid, 3);
                let idle_at = Instant::now();
                wait_for(
                    cx,
                    "session usage refreshed after the turn without a manual fetch",
                    USAGE_THROTTLE * 3,
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.used_tokens == Some(30_000)
                                            && u.compaction.would_trigger == Some(true)
                                            && u.compaction.auto_compact_count == 0
                                            && u.compaction.manual_compact_count == 0
                                            && u.compaction.total_compact_count == 0
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                let pre_compact_ctx = app_entity
                    .read_with(cx, |app, cx| {
                        app.thread_pane
                            .read(cx)
                            .session_context_usage
                            .clone()
                            .expect("pre_compact_ctx")
                    })
                    .expect("read pre_compact_ctx");
                let high_fetches = usage_requests.times(&sid).len() - fetches_before_turn;
                assert!(
                    (1..=2).contains(&high_fetches),
                    "expected 1..=2 automatic usage fetches after turn 3, got {high_fetches}"
                );
                eprintln!(
                    "C58_STEP5A_SESSION_USAGE_REFRESHED_AFTER_TURN refreshed_after={:?} fetches={high_fetches}",
                    idle_at.elapsed()
                );
                assert!(should_show_compact_suggestion_for_context(
                    false,
                    Some(&pre_compact_ctx),
                    None,
                    false
                ));

                let (st_cf, _) = http_json(
                    &base_url_for_app,
                    "POST",
                    &format!("/api/sessions/{sid}/messages"),
                    Some(host_token),
                    Some(&json!({ "text": "[USAGE:compact-follow] turn 4 auto compact" })),
                );
                assert_eq!(st_cf, 200);
                wait_server_session_idle(&base_url_for_app, host_token, &sid, 4);
                wait_for(
                    cx,
                    "actual autoCompactCount incremented to 1 without a manual fetch",
                    USAGE_THROTTLE * 3,
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.compaction.auto_compact_count == 1
                                            && u.compaction.manual_compact_count == 0
                                            && u.compaction.total_compact_count == 1
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;

                let calls = fs::read_to_string(&args_log).expect("read provider turn log");
                assert_eq!(
                    calls, "unknown\nzero\nhigh\ncompact-follow resume=no\n",
                    "expected four turns and no --resume on the auto-compact reseed"
                );

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, cx| {
                            pane.trigger_manual_compact(cx);
                        });
                    })
                    .expect("trigger manual compact");
                wait_for(
                    cx,
                    "actual manualCompactCount incremented to 1 and total to 2",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.compaction.auto_compact_count == 1
                                            && u.compaction.manual_compact_count == 1
                                            && u.compaction.total_compact_count == 2
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                eprintln!("C58_STEP5_ACTUAL_AUTO_AND_MANUAL_COMPACTION_COUNTS_VERIFIED");

                let (st_ro_patch, _) = http_json(
                    &ro_base,
                    "PATCH",
                    &format!("/api/sessions/{sid}"),
                    Some(&ro_token),
                    Some(
                        &json!({ "autoCompactMode": "custom", "autoCompactThresholdPercent": 80 }),
                    ),
                );
                assert_eq!(st_ro_patch, 403, "readonly PATCH session must return 403");
                let (st_ro_compact, _) = http_json(
                    &ro_base,
                    "POST",
                    &format!("/api/sessions/{sid}/compact"),
                    Some(&ro_token),
                    None,
                );
                assert_eq!(st_ro_compact, 403, "readonly POST compact must return 403");
                let (st_ro_settings, _) = http_json(
                    &ro_base,
                    "PATCH",
                    "/api/settings",
                    Some(&ro_token),
                    Some(&json!({ "compaction": { "autoCompactThresholdPercent": 80 } })),
                );
                assert_eq!(
                    st_ro_settings, 403,
                    "readonly PATCH settings must return 403"
                );

                let (st_rev_del, _) = http_json(
                    &base_url_for_app,
                    "DELETE",
                    &format!("/api/network/devices/{std_id}"),
                    Some(host_token),
                    None,
                );
                assert_eq!(st_rev_del, 200, "revoke standard device");
                let (st_rev_patch, _) = http_json(
                    &std_base,
                    "PATCH",
                    &format!("/api/sessions/{sid}"),
                    Some(&std_token),
                    Some(&json!({ "autoCompactMode": "provider" })),
                );
                assert_eq!(st_rev_patch, 401, "revoked device PATCH must return 401");

                journey.stop_server();
                auto_context.refuse_while_cut_off(cx).await;
                let base_url_after = start_isolated_server(&journey, host_token);
                let (status, reloaded) = http_json(
                    &base_url_after,
                    "GET",
                    &format!("/api/usage/sessions/{sid}"),
                    Some(host_token),
                    None,
                );
                assert_eq!(status, 200);
                let policy = &reloaded["contextUsage"]["compaction"];
                assert_eq!(policy["source"], "session_override");
                assert_eq!(policy["thresholdPercent"], 10);
                assert_eq!(policy["autoCompactCount"], 1);
                assert_eq!(policy["manualCompactCount"], 1);
                assert_eq!(policy["totalCompactCount"], 2);

                app_entity
                    .update(cx, |app, cx| {
                        app.thread_pane.update(cx, |pane, _| {
                            pane.compaction_policy_pending = true;
                            pane.compaction_threshold_draft_percent = Some(75);
                        });
                    })
                    .expect("pending policy before reconnect");
                let gen_before = backend.connection_generation();
                let client_after = DeskClient::new(
                    DeskConfig::new(&base_url_after, host_token).expect("cfg after"),
                )
                .expect("client after");
                backend.connect_client(client_after);
                wait_for(
                    cx,
                    "GPUI reconnect after server restart",
                    Duration::from_secs(15),
                    |cx| {
                        backend.connection_generation() > gen_before
                            && app_entity
                                .read_with(cx, |app, cx| {
                                    app.quota_connection_generation.load(Ordering::Acquire)
                                        == backend.connection_generation()
                                        && app.sessions_meta.contains_key(&sid)
                                        && !app.thread_pane.read(cx).compaction_policy_pending
                                        && app
                                            .thread_pane
                                            .read(cx)
                                            .compaction_threshold_draft_percent
                                            .is_none()
                                })
                                .unwrap_or(false)
                    },
                )
                .await;
                let _ = ui_tx.try_send(BackendMsg::SelectSession(sid.clone()));
                backend.refresh_status_bar_session_usage(sid.clone());
                wait_for(
                    cx,
                    "C58 policy and counts persisted across restart",
                    Duration::from_secs(15),
                    |cx| {
                        app_entity
                            .read_with(cx, |app, cx| {
                                app.thread_pane
                                    .read(cx)
                                    .session_context_usage
                                    .as_ref()
                                    .is_some_and(|u| {
                                        u.compaction.source == "session_override"
                                            && u.compaction.owner == "session"
                                            && u.compaction.threshold_percent == Some(10)
                                            && u.compaction.auto_compact_count == 1
                                            && u.compaction.manual_compact_count == 1
                                            && u.compaction.total_compact_count == 2
                                    })
                            })
                            .unwrap_or(false)
                    },
                )
                .await;
                app_entity
                    .read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        assert!(!pane.compaction_policy_pending);
                        assert_eq!(pane.compaction_threshold_draft_percent, None);
                    })
                    .expect("policy unlocked after reconnect");
                eprintln!("C58_STEP6_READONLY_REVOKE_AND_RESTART_PERSISTENCE_VERIFIED");
                auto_context.survives_restart(cx, &base_url_after).await;
                auto_context.refuse_view_only(cx, &base_url_after).await;

                journey.cleanup();
                journey_completed_app.store(true, Ordering::SeqCst);
                eprintln!("C58_CONTEXT_COMPACTION_REAL_SERVER_JOURNEY: PASSED");
                let _ = std::io::stdout().flush();
                let _ = std::io::stderr().flush();
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    assert!(
        journey_completed.load(Ordering::SeqCst),
        "GPUI Application::run exited before C58 journey completed"
    );
}
