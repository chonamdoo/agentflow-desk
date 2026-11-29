#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use af_desk_server::session_runner::{
    build_cli_invocation, build_enriched_path, parse_cli_output, resolve_provider_binary,
    resolve_provider_binary_with_system_dirs,
};
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "chat-runner-test-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-chat-runner-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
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

async fn spawn_server_subprocess(
    root: &Path,
    fake_provider_bin: &Path,
) -> ChildServer {
    use std::io::{BufRead, BufReader};

    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = Command::new(bin)
        .env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token path"),
            "--lock-home",
            lock_home.to_str().expect("utf8 lock path"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server subprocess");

    let stdout = child.stdout.take().expect("stdout pipe");
    let srv = ChildServer { child, port: 0 };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    let port = ready["port"].as_u64().expect("ready port") as u16;
    let mut srv = srv;
    srv.port = port;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok((status, _)) = http_req(port, Method::GET, "/api/health", None).await
            && status == StatusCode::OK
        {
            return srv;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for af-desk-server on port {port}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), String> {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| e.to_string())?
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    Ok((status, parsed))
}

async fn wait_for_session_idle(port: u16, session_id: &str, min_turns_completed: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await
        .expect("snapshot");
        assert_eq!(st, StatusCode::OK);
        let status = snap["session"]["status"].as_str().unwrap_or("");
        let done_turns = snap["turns"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|t| t["status"] != "running" && t["status"] != "starting" && t["status"] != "queued")
                    .count()
            })
            .unwrap_or(0);
        if status == "idle" && done_turns >= min_turns_completed {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id} idle (last snap: {snap})"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn post_session_with_initial_text_creates_per_chat_pm_runs_fake_cli_and_resumes_followup() {
    let root = unique_temp_dir("happy-pm");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let calls_log = root.join("calls.log");
    let fake_cli = root.join("fake-claude");
    let script = format!(
        "#!/bin/sh\n\
         echo \"$@\" >> \"{}\"\n\
         case \"$*\" in\n\
           *--resume*)\n\
             echo '{{\"result\":\"후속 응답 완료\",\"session_id\":\"claude-sess-42\"}}'\n\
             ;;\n\
           *)\n\
             echo '{{\"result\":\"안녕! 무엇을 도와드릴까요?\",\"session_id\":\"claude-sess-42\"}}'\n\
             ;;\n\
         esac\n",
        calls_log.display()
    );
    write_executable(&fake_cli, &script);

    let srv = spawn_server_subprocess(&root, &fake_cli).await;
    let port = srv.port;

    let (st, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ChatProj", "path": repo_dir.display().to_string() })),
    )
    .await
    .expect("create project");
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, idle_created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create idle session");
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(idle_created["session"]["role"], "pm");
    assert_eq!(idle_created["session"]["status"], "idle");

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "claude",
            "input": { "text": "어이" },
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create session with initial text");
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["session"]["role"], "pm");
    assert_eq!(created["session"]["title"], "어이");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    assert_ne!(sid, idle_created["sessionId"]);

    let (st, immediate_snap) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("immediate snapshot");
    assert_eq!(st, StatusCode::OK);
    let immediate_items = immediate_snap["items"].as_array().expect("items");
    assert!(!immediate_items.is_empty());
    assert_eq!(immediate_items[0]["item"]["kind"], "user_message");
    assert_eq!(immediate_items[0]["item"]["input"]["text"], "어이");

    let snap1 = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap1["session"]["status"], "idle");
    assert_eq!(snap1["session"]["resumeToken"], "claude-sess-42");
    assert_eq!(snap1["turns"][0]["status"], "completed");
    assert!(snap1["turns"][0]["completedAt"].is_string());
    let items1 = snap1["items"].as_array().expect("items1");
    assert_eq!(items1.len(), 2);
    assert_eq!(items1[0]["item"]["kind"], "user_message");
    assert_eq!(items1[0]["item"]["input"]["text"], "어이");
    assert_eq!(items1[1]["item"]["kind"], "assistant_message");
    assert_eq!(
        items1[1]["item"]["text"],
        "안녕! 무엇을 도와드릴까요?"
    );

    let (st, follow) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "두번째 질문" } })),
    )
    .await
    .expect("follow-up message");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(follow["status"], "running");

    let snap2 = wait_for_session_idle(port, &sid, 2).await;
    let items2 = snap2["items"].as_array().expect("items2");
    assert_eq!(items2.len(), 4);
    assert_eq!(items2[2]["item"]["kind"], "user_message");
    assert_eq!(items2[2]["item"]["input"]["text"], "두번째 질문");
    assert_eq!(items2[3]["item"]["kind"], "assistant_message");
    assert_eq!(items2[3]["item"]["text"], "후속 응답 완료");

    let log_text = fs::read_to_string(&calls_log).expect("read calls.log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(!lines[0].contains("--resume"));
    assert!(lines[1].contains("--resume claude-sess-42"));

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn slow_fake_cli_interrupted_via_api_kills_process_and_returns_session_to_idle() {
    let root = unique_temp_dir("interrupt");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let pid_file = root.join("child.pid");
    let fake_cli = root.join("slow-claude");
    let script = format!(
        "#!/bin/sh\n\
         echo $$ > \"{}\"\n\
         sleep 30\n",
        pid_file.display()
    );
    write_executable(&fake_cli, &script);

    let srv = spawn_server_subprocess(&root, &fake_cli).await;
    let port = srv.port;

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "오래 걸리는 작업",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create slow session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let child_pid: String = loop {
        if let Ok(raw) = fs::read_to_string(&pid_file) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                break trimmed;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for fake CLI PID file"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    let (st, int_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/interrupt"),
        Some(json!({})),
    )
    .await
    .expect("interrupt session");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(int_resp["ok"], true);
    assert_eq!(int_resp["status"], "idle");
    assert!(int_resp["itemId"].is_null());

    let kill_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let alive = Command::new("kill")
            .args(["-0", &child_pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !alive {
            break;
        }
        assert!(
            tokio::time::Instant::now() < kill_deadline,
            "child PID {child_pid} still alive after interrupt"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let (st, snap) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("snapshot after interrupt");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(snap["session"]["status"], "idle");
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["status"], "interrupted");
    assert!(turns[0]["completedAt"].is_string());
    let items = snap["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["item"]["kind"], "user_message");

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn failing_fake_cli_records_error_item_marks_turn_failed_and_returns_idle() {
    let root = unique_temp_dir("fail");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let fake_cli = root.join("fail-claude");
    write_executable(
        &fake_cli,
        "#!/bin/sh\necho 'boom from fake cli' >&2\nexit 17\n",
    );

    let srv = spawn_server_subprocess(&root, &fake_cli).await;
    let port = srv.port;

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "실패 테스트",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create failing session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let snap = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap["session"]["status"], "idle");
    assert_eq!(snap["turns"][0]["status"], "failed");
    assert!(snap["turns"][0]["completedAt"].is_string());
    assert_eq!(snap["turns"][0]["error"]["code"], "cli_exit_nonzero");

    let items = snap["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["item"]["kind"], "user_message");
    assert_eq!(items[1]["item"]["kind"], "error");
    assert_eq!(items[1]["item"]["status"], "failed");
    assert_eq!(items[1]["item"]["error"]["code"], "cli_exit_nonzero");
    assert!(
        items[1]["item"]["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("boom from fake cli")
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn desk_db_open_repairs_orphaned_running_turns_and_decodes_legacy_messages_item() {
    let root = unique_temp_dir("db-repair-legacy");
    let db_path = root.join("agentflow.db");
    let mig = migrations_dir();

    let db = DeskDb::open(&db_path, Some(&mig)).expect("open db");
    let (s_run, _) = db
        .create_session(&json!({
            "projectId": "proj-orphan",
            "status": "running",
            "cwd": "/tmp"
        }))
        .expect("create running session");
    let (s_start, _) = db
        .create_session(&json!({
            "projectId": "proj-orphan",
            "status": "starting",
            "cwd": "/tmp"
        }))
        .expect("create starting session");

    db.with_conn(|conn| {
        let th_run = s_run.root_thread_id.as_deref().expect("root thread");
        let th_start = s_start.root_thread_id.as_deref().expect("root thread");
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
             VALUES (?1, 'turn-run', ?2, 'running', '2026-11-29T00:00:00Z', 'messages')",
            [&s_run.id, th_run],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
             VALUES (?1, 'turn-start', ?2, 'starting', '2026-11-29T00:00:00Z', 'messages')",
            [&s_start.id, th_start],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'legacy-raw-1', ?2, 'turn-run', 1, 'messages', 'completed', \
             '{\"input\":{\"text\":\"어이\",\"attachments\":[]}}', \
             '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [&s_run.id, th_run],
        )?;
        Ok(())
    })
    .expect("seed orphan turns and legacy item");

    db.close().expect("close db");
    drop(db);

    let reopened = DeskDb::open(&db_path, Some(&mig)).expect("reopen db");
    let repaired_run = reopened.get_session(&s_run.id).expect("get s_run");
    let repaired_start = reopened.get_session(&s_start.id).expect("get s_start");
    assert_eq!(repaired_run.status, "idle");
    assert_eq!(repaired_start.status, "idle");

    let run_turns = reopened.list_turns(&s_run.id).expect("turns s_run");
    assert_eq!(run_turns[0].status, "interrupted");
    assert!(run_turns[0].completed_at.is_some());
    let start_turns = reopened.list_turns(&s_start.id).expect("turns s_start");
    assert_eq!(start_turns[0].status, "interrupted");
    assert!(start_turns[0].completed_at.is_some());

    let snap = reopened
        .session_snapshot(&s_run.id, None)
        .expect("session_snapshot");
    assert_eq!(snap.items.len(), 1);
    assert_eq!(
        snap.items[0].item["id"],
        format!("legacy-{}-1", s_run.id)
    );
    assert_eq!(snap.items[0].item["kind"], "user_message");
    assert_eq!(snap.items[0].item["status"], "completed");
    assert_eq!(snap.items[0].item["input"]["text"], "어이");

    reopened.close().expect("close reopened");
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn binary_discovery_finds_local_bin_and_newest_nvm_node_with_minimal_path() {
    let root = unique_temp_dir("bin-discovery");
    let fake_home = root.join("home");
    let local_claude = fake_home.join(".local/bin/claude");
    let old_codex = fake_home.join(".nvm/versions/node/v9.12.0/bin/codex");
    let mid_codex = fake_home.join(".nvm/versions/node/v18.19.0/bin/codex");
    let new_codex = fake_home.join(".nvm/versions/node/v22.11.0/bin/codex");
    let agy_bin = fake_home.join(".npm-global/bin/agy");

    write_executable(&local_claude, "#!/bin/sh\nexit 0\n");
    write_executable(&old_codex, "#!/bin/sh\nexit 0\n");
    write_executable(&mid_codex, "#!/bin/sh\nexit 0\n");
    write_executable(&new_codex, "#!/bin/sh\nexit 0\n");
    write_executable(&agy_bin, "#!/bin/sh\nexit 0\n");

    let minimal_path = "/usr/bin:/bin";
    let enriched = build_enriched_path(Some(&fake_home), Some(minimal_path));
    assert!(enriched.contains("/opt/homebrew/bin"));
    assert!(enriched.contains(&fake_home.join(".local/bin").display().to_string()));
    assert!(
        enriched.contains(
            &fake_home
                .join(".nvm/versions/node/v22.11.0/bin")
                .display()
                .to_string()
        )
    );

    if std::env::var_os("AFDESK_TEST_PROVIDER_BIN").is_none() {
        assert_eq!(
            resolve_provider_binary("claude", Some(&fake_home), Some(minimal_path)),
            Some(local_claude)
        );
        assert_eq!(
            resolve_provider_binary_with_system_dirs(
                "codex",
                Some(&fake_home),
                Some(minimal_path),
                &[],
            ),
            Some(new_codex)
        );
        assert_eq!(
            resolve_provider_binary_with_system_dirs(
                "agy",
                Some(&fake_home),
                Some(minimal_path),
                &[],
            ),
            Some(agy_bin)
        );
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cli_invocation_and_output_parsing_cover_claude_codex_and_agy() {
    let claude_inv = build_cli_invocation(
        "claude-code",
        "어이",
        Some("tok-1"),
        Some("claude-sonnet-5-5"),
        Some("high"),
        None,
    );
    assert_eq!(
        claude_inv.args,
        vec![
            "-p",
            "어이",
            "--output-format",
            "json",
            "--resume",
            "tok-1",
            "--model",
            "claude-sonnet-5-5",
            "--effort",
            "high"
        ]
    );
    let claude_out = parse_cli_output(
        "claude",
        r#"{"type":"result","result":"완료했습니다","session_id":"c-123"}"#,
    );
    assert_eq!(claude_out.text, "완료했습니다");
    assert_eq!(claude_out.resume_token.as_deref(), Some("c-123"));

    let codex_fresh = build_cli_invocation("codex", "fix bug", None, Some("gpt-5.4"), None, None);
    assert_eq!(
        codex_fresh.args,
        vec!["exec", "--json", "-m", "gpt-5.4", "fix bug"]
    );
    let codex_resume = build_cli_invocation(
        "codex",
        "next step",
        Some("th-99"),
        Some("gpt-5.4"),
        None,
        None,
    );
    assert_eq!(
        codex_resume.args,
        vec!["exec", "resume", "th-99", "--json", "-m", "gpt-5.4", "next step"]
    );
    let codex_jsonl = concat!(
        r#"{"type":"thread.started","thread_id":"th-777"}"#,
        "\n",
        r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"첫 응답"}}"#,
        "\n",
        r#"{"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"최종 응답"}}"#,
        "\n"
    );
    let codex_out = parse_cli_output("codex", codex_jsonl);
    assert_eq!(codex_out.text, "최종 응답");
    assert_eq!(codex_out.resume_token.as_deref(), Some("th-777"));

    let mut agy_env = BTreeMap::new();
    agy_env.insert("AGY_HOME".to_string(), "/tmp/agy-profile".to_string());
    let agy_inv = build_cli_invocation(
        "agy",
        "안녕",
        Some("conv-55"),
        None,
        Some("medium"),
        Some(&agy_env),
    );
    assert_eq!(
        agy_inv.args,
        vec![
            "-p",
            "안녕",
            "--output-format",
            "json",
            "--resume",
            "conv-55",
            "--effort",
            "medium"
        ]
    );
    assert_eq!(
        agy_inv.env.get("AGY_HOME").map(String::as_str),
        Some("/tmp/agy-profile")
    );
    let agy_out = parse_cli_output(
        "antigravity",
        r#"{"response":"반가워요","conversation_id":"conv-88"}"#,
    );
    assert_eq!(agy_out.text, "반가워요");
    assert_eq!(agy_out.resume_token.as_deref(), Some("conv-88"));
}

#[tokio::test]
async fn agy_session_injects_resolved_agy_home_env_into_spawned_cli() {
    let root = unique_temp_dir("agy-env");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    let agy_profile = data_dir.join("profiles/agy-chat-1");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&repo_dir).expect("repo");
    fs::create_dir_all(&agy_profile).expect("agy profile");
    fs::write(agy_profile.join("settings.json"), "{}").expect("marker");

    let captured_env_file = root.join("captured_agy_home.txt");
    let fake_cli = root.join("fake-agy");
    let script = format!(
        "#!/bin/sh\n\
         echo \"$AGY_HOME\" > \"{}\"\n\
         echo '{{\"result\":\"AGY 응답\",\"conversation_id\":\"agy-conv-1\"}}'\n",
        captured_env_file.display()
    );
    write_executable(&fake_cli, &script);

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "agy-chat-inst".to_string(),
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "id": "agy-chat-1",
            "providerKind": "agy",
            "label": "AGY Chat",
            "enabled": true,
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-chat-1"
        })),
    )
    .await
    .expect("create agy account");
    assert_eq!(st, StatusCode::CREATED);

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "accountId": "agy-chat-1",
            "text": "테스트",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create agy session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let snap = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap["session"]["resumeToken"], "agy-conv-1");
    assert_eq!(snap["items"][1]["item"]["text"], "AGY 응답");
    let captured = fs::read_to_string(&captured_env_file).expect("read captured agy home");
    assert_eq!(captured.trim(), agy_profile.display().to_string());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ws_receives_turn_lifecycle_events_and_resume_recovery_runs_last_user_prompt() {
    let root = unique_temp_dir("ws-recovery");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let calls_log = root.join("calls.log");
    let fake_cli = root.join("fake-claude");
    let script = format!(
        "#!/bin/sh\n\
         echo \"$@\" >> \"{}\"\n\
         echo '{{\"result\":\"복구 완료\",\"session_id\":\"rec-tok-1\"}}'\n",
        calls_log.display()
    );
    write_executable(&fake_cli, &script);

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "ws-rec-inst".to_string(),
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");
    let hello = ws.next().await.expect("hello").expect("hello ok");
    let hello_json: Value = serde_json::from_str(hello.to_text().expect("txt")).expect("json");
    let seq0 = hello_json["seq"].as_u64().unwrap_or(0);
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": seq0 })
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe");

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "text": "어이 복구",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let mut seen_types: Vec<String> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if seen_types.iter().any(|t| t == "agent.turn.completed")
            && seen_types.iter().filter(|t| t.as_str() == "agent.item.completed").count() >= 2
        {
            break;
        }
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(500), ws.next()).await else {
            continue;
        };
        if let Ok(txt) = msg.to_text()
            && let Ok(frame) = serde_json::from_str::<Value>(txt)
            && let Some(events) = frame["events"].as_array()
        {
            for ev in events {
                if ev["sessionId"] == sid
                    && let Some(ty) = ev["type"].as_str()
                {
                    seen_types.push(ty.to_string());
                }
            }
        }
    }
    assert!(seen_types.iter().any(|t| t == "agent.turn.started"));
    assert!(seen_types.iter().any(|t| t == "agent.turn.completed"));
    assert!(
        seen_types
            .iter()
            .filter(|t| t.as_str() == "agent.item.completed")
            .count()
            >= 2
    );

    let (st, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "status": "interrupted" })),
    )
    .await
    .expect("mark interrupted");
    assert_eq!(st, StatusCode::OK);

    let (st, rec) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/resume-recovery"),
        Some(json!({})),
    )
    .await
    .expect("resume recovery");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec["alreadyQueued"], false);

    let snap = wait_for_session_idle(port, &sid, 2).await;
    assert_eq!(snap["turns"].as_array().expect("turns").len(), 2);
    assert_eq!(snap["turns"][1]["status"], "completed");
    let log_text = fs::read_to_string(&calls_log).expect("read calls log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[1].contains("어이 복구"));
    assert!(lines[1].contains("--resume rec-tok-1"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn empty_message_returns_400_without_interrupting_and_attachment_only_executes() {
    let root = unique_temp_dir("empty-and-attach");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let calls_log = root.join("calls.log");
    let fake_cli = root.join("fake-claude");
    let script = format!(
        "#!/bin/sh\n\
         echo \"$@\" >> \"{}\"\n\
         echo '{{\"result\":\"첨부 확인 완료\",\"session_id\":\"att-sess-1\"}}'\n",
        calls_log.display()
    );
    write_executable(&fake_cli, &script);

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "empty-attach-inst".to_string(),
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "provider": "claude", "cwd": repo_dir.display().to_string() })),
    )
    .await
    .expect("create idle session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (st, empty_err) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({})),
    )
    .await
    .expect("empty message");
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(empty_err["error"]["code"], "empty_message");

    let (st, blank_err) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/respond"),
        Some(json!({ "input": { "text": "   ", "attachments": [] } })),
    )
    .await
    .expect("blank respond");
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(blank_err["error"]["code"], "empty_message");

    let (st, snap_after_err) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("snapshot");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(snap_after_err["session"]["status"], "idle");
    assert!(snap_after_err["turns"].as_array().expect("turns").is_empty());

    let (st, att_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "",
                "attachments": [{ "name": "trace.log", "kind": "file" }]
            }
        })),
    )
    .await
    .expect("attachment-only message");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(att_resp["status"], "running");

    let snap = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap["session"]["status"], "idle");
    assert_eq!(snap["turns"][0]["status"], "completed");
    assert_eq!(snap["items"][0]["item"]["kind"], "user_message");
    assert_eq!(snap["items"][1]["item"]["kind"], "assistant_message");
    assert_eq!(snap["items"][1]["item"]["text"], "첨부 확인 완료");
    let log_text = fs::read_to_string(&calls_log).expect("read calls");
    assert!(log_text.contains("trace.log"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn concurrent_messages_and_interrupt_never_drop_turns_or_leave_running() {
    let root = unique_temp_dir("concurrent-race");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let fake_cli = root.join("fake-claude");
    write_executable(
        &fake_cli,
        "#!/bin/sh\nsleep 0.15\necho '{\"result\":\"최신 응답\",\"session_id\":\"race-sess\"}'\n",
    );

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "race-inst".to_string(),
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "provider": "claude", "cwd": repo_dir.display().to_string() })),
    )
    .await
    .expect("create session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let msg_path = format!("/api/sessions/{sid}/messages");
    let int_path = format!("/api/sessions/{sid}/interrupt");
    let (r1, r2) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &msg_path,
            Some(json!({ "text": "첫번째" })),
        ),
        http_req(
            port,
            Method::POST,
            &msg_path,
            Some(json!({ "text": "두번째" })),
        ),
    );
    assert_eq!(r1.expect("r1").0, StatusCode::OK);
    assert_eq!(r2.expect("r2").0, StatusCode::OK);

    let snap = wait_for_session_idle(port, &sid, 2).await;
    assert_eq!(snap["session"]["status"], "idle");
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["status"], "interrupted");
    assert_eq!(turns[1]["status"], "completed");

    let (rm, ri) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &msg_path,
            Some(json!({ "text": "경합 메시지" })),
        ),
        async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            http_req(port, Method::POST, &int_path, Some(json!({}))).await
        },
    );
    assert_eq!(rm.expect("rm").0, StatusCode::OK);
    assert_eq!(ri.expect("ri").0, StatusCode::OK);

    let snap_after_int = wait_for_session_idle(port, &sid, 3).await;
    assert_eq!(snap_after_int["session"]["status"], "idle");
    let turns_after = snap_after_int["turns"].as_array().expect("turns_after");
    assert_eq!(turns_after.len(), 3);
    assert!(
        turns_after
            .iter()
            .all(|t| matches!(t["status"].as_str(), Some("completed" | "interrupted")))
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
