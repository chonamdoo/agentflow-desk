#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::bot_chat_runner::{
    DEFAULT_MAX_CONCURRENT_BOT_TURNS, build_bot_pass_invocation, tool_profile_for_bot,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::lock::is_pid_alive;
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::{
    CliTurnInvocationInput, MAX_CLI_STDERR_BYTES, MAX_CLI_STDOUT_BYTES, RolePromptContext,
    ToolProfile, TurnPermissionPolicy, build_cli_turn_invocation, build_role_system_prompt,
    current_utc_date_instruction, finalize_capped_stream_bytes,
    format_session_turn_context_for_date, is_safe_child_pgid, tool_profile_for_session_role,
};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "proc-profiles-hardening-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(12);
type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

struct Fixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
}

impl Fixture {
    async fn start(label: &str, cli_body: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("af-hardening-{label}-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("create lock dir");
        fs::create_dir_all(&data_dir).expect("create data dir");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
                version: "hardening-test".to_string(),
                instance_id: "hardening-test".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("start server");
        let cli = root.join("fake-provider.sh");
        write_executable(&cli, cli_body);
        server.set_test_provider_bin(Some(cli));
        server.set_progress_heartbeat_interval(Some(Duration::from_millis(30)));
        Self {
            server,
            root,
            data_dir,
        }
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        http_req(self.server.port(), method, path, body).await
    }

    async fn ws(&self) -> TestSocket {
        let url = self.server.url().replacen("http", "ws", 1);
        let mut req = format!("{url}/ws")
            .into_client_request()
            .expect("WS request");
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {TOKEN}").parse().expect("auth header"),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("WS connect");
        let hello = ws.next().await.expect("hello").expect("WS frame");
        let hello: Value =
            serde_json::from_str(hello.to_text().expect("hello text")).expect("hello JSON");
        assert_eq!(hello["type"], "hello");
        ws
    }

    async fn wait_session_idle(&self, session_id: &str, min_done_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (status, snap) = self
                    .request(
                        Method::GET,
                        &format!("/api/sessions/{session_id}/snapshot"),
                        Value::Null,
                    )
                    .await;
                assert_eq!(status, StatusCode::OK, "{snap}");
                let done_turns = snap["turns"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|t| {
                                !matches!(
                                    t["status"].as_str(),
                                    Some("running" | "starting" | "queued")
                                )
                            })
                            .count()
                    })
                    .unwrap_or(0);
                if snap["session"]["status"] == "idle" && done_turns >= min_done_turns {
                    return snap;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("session reached idle")
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

struct ChildServer {
    child: Child,
    port: u16,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn http_req(port: u16, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
    let socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .expect("HTTP handshake");
    tokio::spawn(conn);
    let payload = if body.is_null() {
        Vec::new()
    } else {
        body.to_string().into_bytes()
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"));
    if !payload.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let request = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("request");
    let response = sender.send_request(request).await.expect("HTTP response");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn spawn_server_subprocess_with_env(
    root: &Path,
    fake_provider_bin: &Path,
    extra_env: &[(&str, &str)],
) -> ChildServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_home.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    let port = ready["port"].as_u64().expect("port") as u16;
    let srv = ChildServer { child, port };

    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let (status, _) = http_req(port, Method::GET, "/api/health", Value::Null).await;
        if status == StatusCode::OK {
            return srv;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server health timeout"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

async fn wait_bot_terminal_content(
    port: u16,
    slug: &str,
    message_id: &str,
    pending_marker: &str,
) -> String {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let (status, history) = http_req(
                port,
                Method::GET,
                &format!("/api/bots/{slug}/messages"),
                Value::Null,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{history}");
            if let Some(msg) = history["messages"]
                .as_array()
                .and_then(|arr| arr.iter().find(|m| m["messageId"] == message_id))
                && let Some(content) = msg["content"].as_str()
                && content != pending_marker
            {
                return content.to_string();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("bot message reached terminal state")
}

#[tokio::test]
async fn estop_epoch_increments_monotonically_within_same_ms_and_interrupts_active_turn() {
    let dir = std::env::temp_dir().join(format!("af-estop-epoch-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let db = DeskDb::open(&dir.join("estop.sqlite"), Some(&migrations_dir())).expect("open db");
    assert_eq!(db.get_estop_epoch().expect("initial epoch"), 0);

    let mut prev_epoch = 0i64;
    for step in 0..20 {
        let enabled = step % 2 == 0;
        let res = db.set_estop(enabled).expect("toggle estop");
        let epoch = res["estopEpoch"].as_i64().expect("estopEpoch");
        let updated_at = res["updatedAt"].as_i64().expect("updatedAt");
        assert_eq!(epoch, prev_epoch + 1, "estop_epoch must strictly increment");
        let (flag, ts, stored_epoch) = db.get_estop_state().expect("get_estop_state");
        assert_eq!(flag, enabled);
        assert_eq!(ts, updated_at);
        assert_eq!(stored_epoch, epoch);
        prev_epoch = epoch;
    }
    let pinned_ms = 1_700_000_000_000i64;
    let mut saw_same_ms_collision = false;
    let mut prev_ts = -1i64;
    for step in 0..20 {
        let enabled = step % 2 == 0;
        let res = db
            .set_estop_at_for_test(enabled, pinned_ms)
            .expect("toggle pinned estop");
        let epoch = res["estopEpoch"].as_i64().expect("pinned epoch");
        let updated_at = res["updatedAt"].as_i64().expect("pinned updatedAt");
        assert_eq!(epoch, prev_epoch + 1, "step {step}");
        assert_eq!(updated_at, pinned_ms, "step {step}");
        let (flag, ts, stored_epoch) = db.get_estop_state().expect("pinned state");
        assert_eq!(flag, enabled);
        assert_eq!(ts, pinned_ms);
        assert_eq!(ts, updated_at);
        assert_eq!(stored_epoch, epoch);
        if ts == prev_ts {
            saw_same_ms_collision = true;
        }
        prev_epoch = epoch;
        prev_ts = ts;
    }
    assert!(
        saw_same_ms_collision,
        "pinned toggles must share one stored millisecond timestamp"
    );
    drop(db);
    let _ = fs::remove_dir_all(&dir);

    let gate_dir = std::env::temp_dir().join(format!("af-estop-gate-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&gate_dir).expect("gate dir");
    let started_file = gate_dir.join("started");
    let release_file = gate_dir.join("release");
    let cli_body = format!(
        "#!/bin/sh\n\
afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
set -eu\n\
for arg do prompt=$arg; done\n\
case \"$prompt\" in\n\
  *\"second-turn\")\n\
    printf '%s\\n' '{{\"thread_id\":\"t2\",\"last_agent_message\":\"fresh-turn-ok\"}}'\n\
    ;;\n\
  *\"first-turn\")\n\
    touch \"{}\"\n\
    while [ ! -f \"{}\" ]; do /bin/sleep 0.02; done\n\
    printf '%s\\n' '{{\"thread_id\":\"t1\",\"last_agent_message\":\"stale-should-not-commit\"}}'\n\
    ;;\n\
  *)\n\
    printf '%s\\n' '{{\"thread_id\":\"t3\",\"last_agent_message\":\"unexpected\"}}'\n\
    ;;\n\
esac\n",
        started_file.display(),
        release_file.display()
    );
    let fixture = Fixture::start("estop-same-ms", &cli_body).await;
    let (status, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "estop-bot",
                "slug": "estop-bot",
                "displayName": "Estop Bot",
                "agentHarness": "codex"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, first) = fixture
        .request(
            Method::POST,
            "/api/bots/estop-bot/messages",
            json!({"content": "first-turn"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let first_msg_id = first["assistantMessage"]["messageId"]
        .as_str()
        .expect("first msg id")
        .to_string();

    let start_deadline = tokio::time::Instant::now() + TIMEOUT;
    while !started_file.exists() {
        assert!(
            tokio::time::Instant::now() < start_deadline,
            "first turn did not start"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let db = DeskDb::open(&fixture.data_dir.join("agentflow.db"), None).expect("open server db");
    let on_res = db.set_estop(true).expect("estop on");
    let off_res = db.set_estop(false).expect("estop off");
    assert!(
        off_res["estopEpoch"].as_i64().expect("off epoch")
            > on_res["estopEpoch"].as_i64().expect("on epoch")
    );
    drop(db);

    let first_terminal = wait_bot_terminal_content(
        fixture.server.port(),
        "estop-bot",
        &first_msg_id,
        "생각 중…",
    )
    .await;
    assert!(
        first_terminal.contains("실행 실패") && first_terminal.contains("emergency stop"),
        "old turn must be fenced by estop_epoch even after same-ms off toggle: {first_terminal}"
    );
    fs::write(&release_file, "").expect("release gate");

    let (status, second) = fixture
        .request(
            Method::POST,
            "/api/bots/estop-bot/messages",
            json!({"content": "second-turn"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    let second_msg_id = second["assistantMessage"]["messageId"]
        .as_str()
        .expect("second msg id")
        .to_string();
    let second_terminal = wait_bot_terminal_content(
        fixture.server.port(),
        "estop-bot",
        &second_msg_id,
        "생각 중…",
    )
    .await;
    assert_eq!(second_terminal, "fresh-turn-ok");

    fixture.finish().await;
    let _ = fs::remove_dir_all(gate_dir);
}

#[tokio::test]
async fn process_group_containment_reaps_orphan_grandchild_on_leader_exit_and_cancel() {
    let probe_dir = std::env::temp_dir().join(format!("af-pgid-e2e-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&probe_dir).expect("probe dir");
    let exit_gc_pid_file = probe_dir.join("exit-grandchild.pid");
    let cancel_gc_pid_file = probe_dir.join("cancel-grandchild.pid");
    let cli_body = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
set -eu\n\
case \"$*\" in\n\
  *\"spawn-pipe-holder\"*)\n\
    /bin/sleep 30 &\n\
    printf '%s\\n' \"$!\" > \"{}\"\n\
    printf '%s\\n' '{{\"result\":\"leader finished cleanly\",\"session_id\":\"pg-sess-1\"}}'\n\
    exit 0\n\
    ;;\n\
  *\"hang-with-grandchild\"*)\n\
    /bin/sleep 30 &\n\
    printf '%s\\n' \"$!\" > \"{}\"\n\
    /bin/sleep 30\n\
    ;;\n\
  *)\n\
    printf '%s\\n' '{{\"result\":\"ok\",\"session_id\":\"pg-sess-1\"}}'\n\
    ;;\n\
esac\n",
        exit_gc_pid_file.display(),
        cancel_gc_pid_file.display()
    );
    let fixture = Fixture::start("pgid-e2e", &cli_body).await;

    let (status, sess) = fixture
        .request(Method::POST, "/api/sessions", json!({"provider": "claude"}))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{sess}");
    let session_id = sess["sessionId"].as_str().expect("sessionId").to_string();

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text": "spawn-pipe-holder"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let snap = fixture.wait_session_idle(&session_id, 1).await;
    assert_eq!(snap["items"][1]["item"]["text"], "leader finished cleanly");

    let exit_gc_pid: u32 = fs::read_to_string(&exit_gc_pid_file)
        .expect("exit grandchild pid")
        .trim()
        .parse()
        .expect("parse pid");
    assert!(
        !is_pid_alive(exit_gc_pid),
        "grandchild pid {exit_gc_pid} holding stdout open must be reaped via -pgid"
    );

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text": "hang-with-grandchild"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let wait_deadline = tokio::time::Instant::now() + TIMEOUT;
    let cancel_gc_pid: u32 = loop {
        if let Ok(raw) = fs::read_to_string(&cancel_gc_pid_file)
            && let Ok(pid) = raw.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(
            tokio::time::Instant::now() < wait_deadline,
            "cancel grandchild did not start"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(is_pid_alive(cancel_gc_pid));

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/interrupt"),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let reap_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while is_pid_alive(cancel_gc_pid) && tokio::time::Instant::now() < reap_deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        !is_pid_alive(cancel_gc_pid),
        "cancelled turn grandchild pid {cancel_gc_pid} must be reaped via -pgid"
    );

    assert!(!is_safe_child_pgid(0));
    assert!(!is_safe_child_pgid(1));
    assert!(!is_safe_child_pgid(std::process::id()));

    fixture.finish().await;
    let _ = fs::remove_dir_all(probe_dir);
}

#[tokio::test]
async fn stdout_1mib_and_stderr_64kib_caps_drain_pipes_without_deadlock_over_http() {
    let cli_body = "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
set -eu\n\
case \"$*\" in\n\
  *\"flood-err\"*)\n\
    python3 -c 'import sys; sys.stdout.buffer.write(b\"Z\" * 1100000); sys.stderr.buffer.write(b\"E\" * 100000); sys.stdout.buffer.flush(); sys.stderr.buffer.flush()'\n\
    exit 2\n\
    ;;\n\
  *\"flood-ok\"*)\n\
    python3 -c 'import sys; sys.stdout.buffer.write(b\"X\" * 1300000); sys.stderr.buffer.write(b\"Y\" * 100000); sys.stdout.buffer.flush(); sys.stderr.buffer.flush()'\n\
    exit 0\n\
    ;;\n\
  *)\n\
    echo 'unexpected fake provider prompt' >&2\n\
    exit 9\n\
    ;;\n\
esac\n";
    let fixture = Fixture::start("pipe-caps", cli_body).await;

    let (status, sess) = fixture
        .request(Method::POST, "/api/sessions", json!({"provider": "codex"}))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = sess["sessionId"].as_str().expect("sessionId").to_string();

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text": "flood-ok"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let snap_ok = fixture.wait_session_idle(&session_id, 1).await;
    let assistant_text = snap_ok["items"][1]["item"]["text"]
        .as_str()
        .expect("assistant text");
    assert!(assistant_text.len() <= MAX_CLI_STDOUT_BYTES);
    assert!(assistant_text.contains("[stdout truncated at 1048576 bytes]"));

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text": "flood-err"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let snap_err = fixture.wait_session_idle(&session_id, 2).await;
    assert_eq!(snap_err["turns"][1]["status"], "failed");
    let err_msg = snap_err["turns"][1]["error"]["message"]
        .as_str()
        .expect("flood-err error message");
    assert!(
        !err_msg.contains("unexpected fake provider prompt"),
        "turn 2 must hit flood-err branch: {err_msg}"
    );
    assert!(
        err_msg.contains("EEEE"),
        "flood-err stderr must surface in turn error: {err_msg}"
    );

    let korean_cap = finalize_capped_stream_bytes(
        "가".repeat(40_000).as_bytes(),
        MAX_CLI_STDERR_BYTES,
        true,
        "stderr",
    );
    assert!(korean_cap.len() <= MAX_CLI_STDERR_BYTES);
    assert!(korean_cap.ends_with("\n[stderr truncated at 65536 bytes]"));

    fixture.finish().await;
}

#[tokio::test]
async fn bot_concurrency_semaphore_caps_parallel_cli_processes_via_env() {
    assert_eq!(DEFAULT_MAX_CONCURRENT_BOT_TURNS, 4);
    let root = std::env::temp_dir().join(format!("af-bot-sem-e2e-{}", uuid::Uuid::new_v4()));
    let active_dir = root.join("active");
    let counts_file = root.join("counts.log");
    fs::create_dir_all(&active_dir).expect("active dir");

    let fake_cli = root.join("fake-bot-sem.sh");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\n\
set -eu\n\
slot=\"{}/$$\"\n\
touch \"$slot\"\n\
active=$(ls -1 \"{}\" | wc -l | tr -d ' ')\n\
printf '%s\\n' \"$active\" >> \"{}\"\n\
/bin/sleep 0.18\n\
rm -f \"$slot\"\n\
printf '%s\\n' '{{\"thread_id\":\"sem-th\",\"last_agent_message\":\"bounded-ok\"}}'\n",
            active_dir.display(),
            active_dir.display(),
            counts_file.display()
        ),
    );

    let srv = spawn_server_subprocess_with_env(
        &root,
        &fake_cli,
        &[("AFDESK_MAX_CONCURRENT_BOT_TURNS", "2")],
    )
    .await;

    let mut pending_turns = Vec::new();
    for idx in 0..4 {
        let slug = format!("burst-bot-{idx}");
        let (status, _) = http_req(
            srv.port,
            Method::POST,
            "/api/bots",
            json!({
                "botId": slug,
                "slug": slug,
                "displayName": format!("Burst Bot {idx}"),
                "agentHarness": "codex"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }

    for idx in 0..4 {
        let slug = format!("burst-bot-{idx}");
        let (status, created) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/bots/{slug}/messages"),
            json!({"content": format!("burst task {idx}")}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let msg_id = created["assistantMessage"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        pending_turns.push((slug, msg_id));
    }

    for (slug, msg_id) in pending_turns {
        let reply = wait_bot_terminal_content(srv.port, &slug, &msg_id, "생각 중…").await;
        assert_eq!(reply, "bounded-ok");
    }

    let counts: Vec<usize> = fs::read_to_string(&counts_file)
        .expect("counts log")
        .lines()
        .filter_map(|line| line.trim().parse::<usize>().ok())
        .collect();
    assert_eq!(counts.len(), 4);
    let max_active = counts.into_iter().max().unwrap_or(0);
    assert!(
        (1..=2).contains(&max_active),
        "semaphore cap=2 must never allow >2 concurrent bot CLI processes, observed {max_active}"
    );

    drop(srv);
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn orchestrator_and_explorer_bot_enforce_readonly_tool_profiles_and_utc_date() {
    let log_dir = std::env::temp_dir().join(format!("af-profiles-e2e-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&log_dir).expect("log dir");
    let cli_body = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
seq_file="{log}/seq"
count=0
if [ -f "$seq_file" ]; then read -r count < "$seq_file"; fi
count=$((count + 1))
printf '%s\n' "$count" > "$seq_file"
for arg in "$@"; do printf 'ARG:%s\n' "$arg"; done > "{log}/call-$count.argv"
if [ "${{1:-}}" = "acp" ]; then
  rpc_log="{log}/call-$count.rpc"
  while IFS= read -r line; do
    printf '%s\n' "$line" >> "$rpc_log"
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}"
        ;;
      *'"method":"session/new"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"prof-conv\",\"modes\":{{\"currentModeId\":\"default\",\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}}}}}}"
        ;;
      *'"method":"session/set_mode"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"modeId\":\"plan\"}}}}"
        ;;
      *'"method":"session/set_config_option"'*)
        case "$line" in
          *'"configId":"mode"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"configOptions\":[{{\"id\":\"mode\",\"currentValue\":\"plan\"}}]}}}}" ;;
          *) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}" ;;
        esac
        ;;
      *'"method":"session/prompt"'*)
        printf '%s\n' '{{"jsonrpc":"2.0","id":501,"method":"session/request_permission","params":{{"sessionId":"prof-conv","toolCall":{{"toolCallId":"edit-1","kind":"edit"}},"options":[{{"optionId":"allow-edit","kind":"allow_once"}},{{"optionId":"reject-edit","kind":"reject_once"}}]}}}}'
        IFS= read -r perm_reply
        printf '%s\n' "$perm_reply" >> "$rpc_log"
        printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"prof-conv","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"profile ok"}}}}}}}}'
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}"
        ;;
      *'"method":"session/close"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}"
        exit 0
        ;;
    esac
  done
  exit 0
fi
printf '%s\n' '{{"result":"profile ok","session_id":"prof-sess","thread_id":"prof-thread","conversation_id":"prof-conv"}}'
"#,
        log = log_dir.display()
    );
    let fixture = Fixture::start("tool-profiles", &cli_body).await;
    let today_line = current_utc_date_instruction();

    let (status, orch_claude) = fixture
        .request(
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            json!({"provider": "claude"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{orch_claude}");
    let orch_claude_id = orch_claude["session"]["id"]
        .as_str()
        .expect("orch claude id")
        .to_string();
    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{orch_claude_id}/messages"),
            json!({"text": "summarize projects"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    fixture.wait_session_idle(&orch_claude_id, 1).await;

    let (status, orch_codex) = fixture
        .request(
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            json!({"provider": "codex"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{orch_codex}");
    let orch_codex_id = orch_codex["session"]["id"]
        .as_str()
        .expect("orch codex id")
        .to_string();
    for msg in ["first codex orch", "second codex orch"] {
        let (status, _) = fixture
            .request(
                Method::POST,
                &format!("/api/sessions/{orch_codex_id}/messages"),
                json!({"text": msg}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        fixture
            .wait_session_idle(&orch_codex_id, if msg.starts_with("first") { 1 } else { 2 })
            .await;
    }

    let (status, orch_agy) = fixture
        .request(
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            json!({"provider": "agy"}),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{orch_agy}");
    assert_eq!(orch_agy["error"]["code"], "capability_unavailable");
    assert_eq!(orch_agy["error"]["capability"], "providers.agy_read_only");

    let (status, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "code-explorer",
                "slug": "code-explorer",
                "displayName": "Code Explorer",
                "role": "explorer",
                "agentHarness": "claude"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, exp_msg) = fixture
        .request(
            Method::POST,
            "/api/bots/code-explorer/messages",
            json!({"content": "inspect module boundaries"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let exp_msg_id = exp_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("exp msg id")
        .to_string();
    wait_bot_terminal_content(
        fixture.server.port(),
        "code-explorer",
        &exp_msg_id,
        "생각 중…",
    )
    .await;

    let (status, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "plain-bot",
                "slug": "plain-bot",
                "displayName": "Plain Bot",
                "role": "assistant",
                "agentHarness": "claude"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, plain_msg) = fixture
        .request(
            Method::POST,
            "/api/bots/plain-bot/messages",
            json!({"content": "summarize notes"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let plain_msg_id = plain_msg["assistantMessage"]["messageId"]
        .as_str()
        .expect("plain msg id")
        .to_string();
    wait_bot_terminal_content(
        fixture.server.port(),
        "plain-bot",
        &plain_msg_id,
        "생각 중…",
    )
    .await;

    let call1 = fs::read_to_string(log_dir.join("call-1.argv")).expect("call 1");
    assert!(call1.contains("ARG:--tools\nARG:Read,Grep,Glob,WebSearch,WebFetch\n"));
    let call1_args: Vec<&str> = call1
        .lines()
        .filter_map(|line| line.strip_prefix("ARG:"))
        .collect();
    let call1_allowed = call1_args
        .windows(2)
        .find(|w| w[0] == "--allowedTools")
        .map(|w| w[1])
        .expect("call1 --allowedTools");
    for required in ["WebSearch", "WebFetch"] {
        assert!(
            call1_allowed.split(',').any(|r| r == required),
            "missing {required} in {call1_allowed}"
        );
    }
    for forbidden in ["Edit", "Write", "Bash"] {
        assert!(
            !call1_allowed.contains(forbidden),
            "read-only call1 must forbid {forbidden}: {call1_allowed}"
        );
    }
    assert!(call1.contains(&today_line));

    let call2 = fs::read_to_string(log_dir.join("call-2.argv")).expect("call 2");
    assert!(call2.contains("ARG:-c\nARG:sandbox_mode=\"read-only\"\n"));
    assert!(call2.contains(&today_line));

    let call3 = fs::read_to_string(log_dir.join("call-3.argv")).expect("call 3");
    assert!(call3.contains("ARG:resume\n"));
    assert!(!call3.contains("ARG:--sandbox\n"));
    assert!(call3.contains("ARG:-c\nARG:sandbox_mode=\"read-only\"\n"));

    let call4 = fs::read_to_string(log_dir.join("call-4.argv")).expect("call 4");
    assert!(call4.contains("ARG:--tools\nARG:Read,Grep,Glob,WebSearch,WebFetch\n"));
    assert!(call4.contains("ARG:--allowedTools\nARG:Read,Grep,Glob,WebSearch,WebFetch\n"));
    assert!(call4.contains(&today_line));

    let call5 = fs::read_to_string(log_dir.join("call-5.argv")).expect("call 5");
    assert!(call5.contains("ARG:--tools\nARG:\n"));
    assert!(call5.contains(&today_line));
    assert!(!log_dir.join("call-6.argv").exists());

    assert_eq!(
        tool_profile_for_session_role("orchestrator"),
        ToolProfile::ReadOnlyExplorer
    );
    assert_eq!(
        tool_profile_for_bot(&json!({"role": "explorer"})),
        ToolProfile::ReadOnlyExplorer
    );
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).expect("date");
    let pm_prompt = build_role_system_prompt(&RolePromptContext {
        role: "pm",
        project_name: Some("Desk"),
        cwd: "/work/desk",
    })
    .expect("pm prompt");
    assert!(!pm_prompt.contains("Current UTC date:"));
    let pm_turn_ctx =
        format_session_turn_context_for_date("pm", &[], day, None).expect("pm turn ctx");
    assert!(pm_turn_ctx.contains("Current UTC date: 2026-11-30."));
    let write_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
        provider: "claude",
        prompt: "edit code",
        resume_token: None,
        model: None,
        effort: None,
        agy_env: None,
        role_prompt: Some(&pm_prompt),
        handoff_context: None,
        tool_profile: ToolProfile::WriteWorker,
        permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
    });
    assert!(!write_inv.args.iter().any(|arg| arg == "--tools"));
    let bot_ro = build_bot_pass_invocation(
        "claude",
        "scan",
        None,
        None,
        "explorer",
        None,
        ToolProfile::ReadOnlyExplorer,
    );
    assert!(
        bot_ro
            .args
            .windows(2)
            .any(|w| w == ["--tools", "Read,Grep,Glob,WebSearch,WebFetch"])
    );
    assert!(
        bot_ro
            .args
            .windows(2)
            .any(|w| w == ["--allowedTools", "Read,Grep,Glob,WebSearch,WebFetch"])
    );

    fixture.finish().await;
    let _ = fs::remove_dir_all(log_dir);
}

#[tokio::test]
async fn session_bot_handoff_propagates_parent_invocation_id_across_ws_and_cli_env() {
    let trace_dir = std::env::temp_dir().join(format!("af-trace-e2e-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&trace_dir).expect("trace dir");
    let cli_body = format!(
        "#!/bin/sh\n\
set -eu\n\
seq_file=\"{}/seq\"\n\
count=0\n\
if [ -f \"$seq_file\" ]; then read -r count < \"$seq_file\"; fi\n\
count=$((count + 1))\n\
printf '%s\\n' \"$count\" > \"$seq_file\"\n\
printf 'INV=%s\\nPARENT=%s\\n' \"${{AFDESK_INVOCATION_ID:-}}\" \"${{AFDESK_PARENT_INVOCATION_ID:-}}\" > \"{}/call-$count.env\"\n\
/bin/sleep 0.05\n\
printf '%s\\n' '{{\"result\":\"traced ok\",\"session_id\":\"trace-sess\",\"thread_id\":\"trace-thread\"}}'\n",
        trace_dir.display(),
        trace_dir.display()
    );
    let fixture = Fixture::start("trace-handoff", &cli_body).await;
    let mut ws = fixture.ws().await;

    let (status, _) = fixture
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "trace-bot",
                "slug": "trace-bot",
                "displayName": "Trace Bot",
                "role": "explorer",
                "agentHarness": "claude"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, sess) = fixture
        .request(Method::POST, "/api/sessions", json!({"provider": "claude"}))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let session_id = sess["sessionId"].as_str().expect("sessionId").to_string();

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text": "normal session turn"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    fixture.wait_session_idle(&session_id, 1).await;

    let (status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            json!({"text": "@trace-bot inspect trace propagation"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (bot_progress, turn_handoff_progress) = tokio::time::timeout(TIMEOUT, async {
        let mut bot_ev = None;
        let mut turn_ev = None;
        while let Some(frame) = ws.next().await {
            let Message::Text(text) = frame.expect("ws frame") else {
                continue;
            };
            let body: Value = serde_json::from_str(&text).expect("ws json");
            for ev in body["events"].as_array().into_iter().flatten() {
                if ev["type"] == "bot.chat.progress" && ev["payload"]["botId"] == "trace-bot" {
                    bot_ev = Some(ev["payload"].clone());
                } else if ev["type"] == "agent.turn.progress"
                    && ev["payload"]["phase"] == "single"
                    && ev["payload"]["sessionId"] == session_id
                {
                    turn_ev = Some(ev["payload"].clone());
                } else if ev["type"] == "agent.turn.completed"
                    && ev["sessionId"] == session_id
                    && let (Some(bot), Some(turn)) = (bot_ev.take(), turn_ev.take())
                {
                    return (bot, turn);
                }
            }
        }
        panic!("ws closed before handoff completion");
    })
    .await
    .expect("handoff progress events");

    let ws_child_inv = bot_progress["invocationId"]
        .as_str()
        .expect("bot invocationId");
    let ws_parent_inv = bot_progress["parentInvocationId"]
        .as_str()
        .expect("bot parentInvocationId");
    assert!(!ws_child_inv.is_empty());
    assert!(!ws_parent_inv.is_empty());
    assert_ne!(ws_child_inv, ws_parent_inv);
    assert_eq!(turn_handoff_progress["invocationId"], ws_child_inv);
    assert_eq!(turn_handoff_progress["parentInvocationId"], ws_parent_inv);

    let call1_env = fs::read_to_string(trace_dir.join("call-1.env")).expect("call 1 env");
    assert!(call1_env.contains("INV=") && !call1_env.contains("INV=\n"));
    assert!(call1_env.contains("PARENT=\n"));

    let call2_env = fs::read_to_string(trace_dir.join("call-2.env")).expect("call 2 env");
    assert_eq!(
        call2_env,
        format!("INV={ws_child_inv}\nPARENT={ws_parent_inv}\n")
    );

    let (status, direct) = fixture
        .request(
            Method::POST,
            "/api/bots/trace-bot/messages",
            json!({"content": "direct bot call"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let direct_msg_id = direct["assistantMessage"]["messageId"]
        .as_str()
        .expect("direct msg id")
        .to_string();
    wait_bot_terminal_content(
        fixture.server.port(),
        "trace-bot",
        &direct_msg_id,
        "생각 중…",
    )
    .await;
    let call3_env = fs::read_to_string(trace_dir.join("call-3.env")).expect("call 3 env");
    assert!(call3_env.contains("INV=") && !call3_env.contains("INV=\n"));
    assert!(call3_env.contains("PARENT=\n"));

    drop(ws);
    fixture.finish().await;
    let _ = fs::remove_dir_all(trace_dir);
}
