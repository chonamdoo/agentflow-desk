#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::chat_attachments::encode_base64;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::project_materials::encode_material_id;
use af_desk_server::server::spawn_server;
use af_desk_server::session_runner::{
    build_cli_invocation, build_enriched_path, extract_cli_error, parse_cli_output,
    resolve_provider_binary, resolve_provider_binary_with_system_dirs,
};
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
    af_desk_db::test_support::migrations_dir()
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

async fn spawn_server_subprocess(root: &Path, fake_provider_bin: &Path) -> ChildServer {
    spawn_server_subprocess_with_env(root, fake_provider_bin, &[]).await
}

async fn spawn_server_subprocess_with_env(
    root: &Path,
    fake_provider_bin: &Path,
    envs: &[(&str, &Path)],
) -> ChildServer {
    spawn_server_with_environment(root, fake_provider_bin, envs, false).await
}

async fn spawn_server_with_environment(
    root: &Path,
    fake_provider_bin: &Path,
    envs: &[(&str, &Path)],
    clear_env: bool,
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
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    if clear_env {
        cmd.env_clear();
    }
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir());
    if envs.iter().any(|(k, _)| *k == "AFDESK_ISOLATED_BIN_DIR") {
        cmd.env("AFDESK_TEST", "1");
    }
    let mut child = cmd
        .envs(envs.iter().copied())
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
                    .filter(|t| {
                        t["status"] != "running"
                            && t["status"] != "starting"
                            && t["status"] != "queued"
                    })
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
async fn codex_shell_output_is_reported_only_on_the_issuing_turn() {
    let root = unique_temp_dir("shell-evidence");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("unrelated.txt"), "before").unwrap();
    let provider = root.join("offline-provider");
    write_executable(
        &provider,
        r#"#!/bin/sh
set -eu
if [ ! -e c882.txt ]; then
  printf private > c882.txt
  cat c882.txt > "$0.actual"
  cat <<'EOF'
{"type":"item.completed","item":{"id":"w","type":"command_execution","status":"completed","exit_code":0,"command":"/bin/zsh -lc 'printf private > c882.txt'"}}
{"type":"item.completed","item":{"id":"no","type":"command_execution","status":"failed","exit_code":1,"command":"echo bad > failed.txt"}}
{"type":"item.completed","item":{"id":"literal","type":"command_execution","status":"completed","exit_code":0,"command":"echo 'a > fake.txt'"}}
{"type":"item.completed","item":{"id":"conditional","type":"command_execution","status":"completed","exit_code":0,"command":"true || printf ignored > ignored.txt"}}
EOF
fi
printf '%s\n' '{"type":"item.completed","item":{"id":"answer","type":"agent_message","text":"reply"}}'
"#,
    );
    let server = spawn_server_subprocess(&root, &provider).await;
    let (st, project) = http_req(
        server.port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name":"Turn files","path":repo.display().to_string()
        })),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::CREATED);
    let (st, created) = http_req(server.port, Method::POST, "/api/sessions", Some(json!({
        "projectId":project["project"]["id"],"provider":"codex","cwd":repo.display().to_string(),
        "input":{"text":"edit"}
    }))).await.unwrap();
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap();
    let snap = wait_for_session_idle(server.port, sid, 1).await;
    let items = snap["items"].as_array().unwrap();
    let kinds: Vec<_> = items
        .iter()
        .map(|record| record["item"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "user_message",
            "tool_call",
            "tool_call",
            "tool_call",
            "tool_call",
            "assistant_message"
        ]
    );
    let record = &items[5];
    assert_eq!(record["turnId"], snap["turns"][0]["id"]);
    assert_eq!(
        fs::read_to_string(provider.with_extension("actual")).unwrap(),
        "private"
    );
    let evidence = &record["item"]["fileEvidence"];
    assert_eq!(
        evidence["files"],
        json!([{"path":"c882.txt","action":"edit","state":"reported","patchTruncated":false}])
    );
    let (st, _) = http_req(
        server.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({"input": {"text": "status"}})),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::OK);
    let next = wait_for_session_idle(server.port, sid, 2).await;
    assert_eq!(next["items"].as_array().unwrap().len(), 8);
    assert_eq!(next["items"][7]["item"]["kind"], "assistant_message");
    assert!(next["items"][7]["item"].get("fileEvidence").is_none());
    let (st, diff) = http_req(
        server.port,
        Method::POST,
        &format!("/api/sessions/{sid}/diff"),
        Some(json!({"kind":"turn","turnId":record["turnId"]})),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&diff["fileEvidence"], evidence);
    drop(server);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn turn_diff_snapshot_keeps_all_files_from_provider_output_after_restart() {
    let root = unique_temp_dir("turn-files");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let provider = root.join("offline-provider");
    write_executable(
        &provider,
        r#"#!/bin/sh
printf '%s\n' '{"type":"item.completed","item":{"id":"f","type":"file_change","status":"completed","changes":[{"path":"one","kind":"add","diff":"+first"},{"path":"two","kind":"update"}]}}'
printf '%s\n' '{"type":"item.completed","item":{"id":"answer","type":"agent_message","text":"reply"}}'
"#,
    );
    let server = spawn_server_subprocess(&root, &provider).await;
    let (st, project) = http_req(
        server.port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name":"Turn files","path":repo.display().to_string()
        })),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::CREATED);
    let (st, created) = http_req(server.port, Method::POST, "/api/sessions", Some(json!({
        "projectId":project["project"]["id"],"provider":"codex","cwd":repo.display().to_string(),
        "input":{"text":"edit"}
    }))).await.unwrap();
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap();
    let snap = wait_for_session_idle(server.port, sid, 1).await;
    let record = snap["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["item"]["kind"] == "assistant_message")
        .unwrap();
    let evidence = &record["item"]["fileEvidence"];
    assert_eq!(evidence["files"][0]["path"], "one");
    assert_eq!(evidence["files"][0]["patch"], "+first");
    assert_eq!(evidence["files"][1]["path"], "two");
    assert_eq!(evidence["files"][1]["state"], "applied");
    assert!(evidence["files"][1].get("patch").is_none());
    drop(server);
    let restarted = spawn_server_subprocess(&root, &provider).await;
    let (st, diff) = http_req(
        restarted.port,
        Method::POST,
        &format!("/api/sessions/{sid}/diff"),
        Some(json!({
            "kind":"turn","turnId":record["turnId"]
        })),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::OK);
    assert_eq!(&diff["fileEvidence"], evidence);
    drop(restarted);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn turn_diff_keeps_applied_event_after_stdout_cap_and_nonzero_exit() {
    let root = unique_temp_dir("turn-files-failure");
    let provider = root.join("offline-provider");
    write_executable(
        &provider,
        r#"#!/bin/sh
awk 'BEGIN { for (i=0; i<257; i++) printf "%4096s\n", "" }'
printf '%s\n' '{"type":"item.completed","item":{"id":"f","type":"file_change","status":"completed","changes":[{"path":"before-failure","kind":"add","diff":"+kept"}]}}'
echo 'provider stopped' >&2
exit 17
"#,
    );
    let server = spawn_server_subprocess(&root, &provider).await;
    let (st, created) = http_req(
        server.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider":"codex","cwd":root.display().to_string(),"text":"edit"
        })),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap();
    let snap = wait_for_session_idle(server.port, sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "failed");
    let item = snap["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["item"]["kind"] == "error")
        .unwrap();
    assert_eq!(item["item"]["fileEvidence"]["files"][0]["state"], "applied");
    assert_eq!(item["item"]["fileEvidence"]["truncated"], false);
    let (st, diff) = http_req(
        server.port,
        Method::POST,
        &format!("/api/sessions/{sid}/diff"),
        Some(json!({"kind":"turn","turnId":item["turnId"]})),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::OK);
    assert_eq!(diff["fileEvidence"]["files"].as_array().unwrap().len(), 1);
    assert_eq!(diff["fileEvidence"]["files"][0]["patch"], "+kept");
    drop(server);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn post_session_with_initial_text_creates_per_chat_pm_runs_fake_cli_and_resumes_followup() {
    let root = unique_temp_dir("happy-pm");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let calls_log = root.join("calls.log");
    let fake_cli = root.join("fake-claude");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         printf '%s\\n' \"$(printf '%s ' \"$@\" | tr '\\n' ' ')\" >> \"{}\"\n\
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
    assert_eq!(items1[1]["item"]["text"], "안녕! 무엇을 도와드릴까요?");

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
    assert!(lines[0].contains("--append-system-prompt"));
    assert!(lines[0].contains("ChatProj"));
    assert!(lines[1].contains("--resume claude-sess-42"));
    assert!(lines[1].contains("--append-system-prompt"));
    assert!(lines[1].contains("ChatProj"));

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
        .create_session(
            &json!({
                "projectId": "proj-orphan",
                "status": "running",
                "cwd": "/tmp"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create running session");
    let (s_start, _) = db
        .create_session(
            &json!({
                "projectId": "proj-orphan",
                "status": "starting",
                "cwd": "/tmp"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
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
    assert_eq!(snap.items[0].item["id"], format!("legacy-{}-1", s_run.id));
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
    let expected_ask_settings = serde_json::json!({
        "permissions": {
            "ask": af_desk_server::tool_approvals::CLAUDE_SUPERVISED_ASK_TOOLS,
        }
    })
    .to_string();
    assert_eq!(
        claude_inv.args,
        vec![
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--no-chrome",
            "--settings",
            expected_ask_settings.as_str(),
            "--resume",
            "tok-1",
            "--model",
            "claude-sonnet-5-5",
            "--effort",
            "high",
            "--input-format",
            "stream-json",
            "--permission-prompt-tool",
            "stdio",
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
        vec![
            "exec",
            "--json",
            "--skip-git-repo-check",
            "--disable",
            "browser_use",
            "--disable",
            "browser_use_external",
            "--disable",
            "browser_use_full_cdp_access",
            "--disable",
            "in_app_browser",
            "--disable",
            "computer_use",
            "--disable",
            "plugins",
            "--disable",
            "remote_plugin",
            "--disable",
            "apps",
            "--disable",
            "skill_search",
            "--disable",
            "skill_mcp_dependency_install",
            "--enable",
            "skip_host_skill_discovery",
            "-c",
            "mcp_servers={}",
            "-c",
            "plugins={}",
            "-c",
            r#"skills.config=[{name="ego-browser",enabled=false},{name="orchestration",enabled=false},{name="herdr",enabled=false}]"#,
            "-m",
            "gpt-5.4",
            "--sandbox",
            "read-only",
            "-c",
            "approval_policy=\"never\"",
            "-"
        ]
    );
    assert_eq!(codex_fresh.input.as_deref(), Some("fix bug"));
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
        vec![
            "exec",
            "resume",
            "th-99",
            "--json",
            "--skip-git-repo-check",
            "--disable",
            "browser_use",
            "--disable",
            "browser_use_external",
            "--disable",
            "browser_use_full_cdp_access",
            "--disable",
            "in_app_browser",
            "--disable",
            "computer_use",
            "--disable",
            "plugins",
            "--disable",
            "remote_plugin",
            "--disable",
            "apps",
            "--disable",
            "skill_search",
            "--disable",
            "skill_mcp_dependency_install",
            "--enable",
            "skip_host_skill_discovery",
            "-c",
            "mcp_servers={}",
            "-c",
            "plugins={}",
            "-c",
            r#"skills.config=[{name="ego-browser",enabled=false},{name="orchestration",enabled=false},{name="herdr",enabled=false}]"#,
            "-m",
            "gpt-5.4",
            "-c",
            "sandbox_mode=\"read-only\"",
            "-c",
            "approval_policy=\"never\"",
            "-"
        ]
    );
    assert_eq!(codex_resume.input.as_deref(), Some("next step"));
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
    let mut expected_agy_args = af_desk_server::agy_acp::AGY_ACP_ARGS.to_vec();
    expected_agy_args.push("--sandbox");
    assert_eq!(agy_inv.args, expected_agy_args);
    assert!(
        !agy_inv
            .args
            .iter()
            .any(|arg| arg == "-p" || arg == "--print")
    );
    assert_eq!(
        agy_inv.env.get("AGY_HOME").map(String::as_str),
        Some("/tmp/agy-profile")
    );
    assert_eq!(
        agy_inv
            .env
            .get("AGY_CLI_DISABLE_AUTO_UPDATE")
            .map(String::as_str),
        Some("true")
    );
    let agy_plan = agy_inv.acp_turn.expect("agy acp plan");
    assert_eq!(agy_plan.prompt, "안녕");
    assert_eq!(agy_plan.fallback_prompt.as_deref(), Some("안녕"));
    assert_eq!(agy_plan.resume_session_id.as_deref(), Some("conv-55"));
    assert_eq!(agy_plan.effort.as_deref(), Some("medium"));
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
    let captured_args_file = root.join("captured_agy_args.txt");
    let fake_cli = root.join("fake-agy");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s
' "$*" > "{args}"
if [ "$1" != "acp" ]; then
  exit 64
fi
printf '%s
' "$AGY_HOME" > "{env}"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}
' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-conv-1"}}}}
' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-conv-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY 응답"}}}}}}}}
'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}
' "$id" ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id"
      exit 0 ;;
  esac
done
"#,
        args = captured_args_file.display(),
        env = captured_env_file.display()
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
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
    let args = fs::read_to_string(&captured_args_file).expect("read captured agy args");
    let expected_att_dir = fs::canonicalize(root.join("data"))
        .expect("canonical data dir")
        .join("chat-attachments")
        .join("sessions-v2")
        .join(af_desk_db::write::sha256_lower_hex(sid.as_bytes()));
    assert_eq!(
        af_desk_server::chat_attachments::session_attachments_dir_if_exists(
            &root.join("data"),
            &sid
        ),
        Some(expected_att_dir.clone())
    );
    assert_eq!(
        args.trim(),
        format!(
            "acp --stdio --process-per-session --add-dir {} --gemini-dir {} --app-data-dir review",
            expected_att_dir.display(),
            af_desk_server::agy_account::isolated_acp_home(&agy_profile)
                .unwrap()
                .display()
        )
    );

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
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         printf '%s\\n' \"$(printf '%s ' \"$@\" | tr '\\n' ' ')\" >> \"{}\"\n\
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
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
            && seen_types
                .iter()
                .filter(|t| t.as_str() == "agent.item.completed")
                .count()
                >= 2
        {
            break;
        }
        let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(500), ws.next()).await
        else {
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
    let count_log = root.join("count.log");
    let fake_cli = root.join("fake-claude");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         echo invoked >> \"{}\"\n\
         echo \"$@\" >> \"{}\"\n\
         echo '{{\"result\":\"첨부 확인 완료\",\"session_id\":\"att-sess-1\"}}'\n",
        count_log.display(),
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
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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

    let (st, incomplete_err) = http_req(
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
    .expect("incomplete attachment message");
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(incomplete_err["error"]["code"], "empty_message");

    let (st, missing_err) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "",
                "attachments": [{
                    "type": "file",
                    "mediaType": "text/plain",
                    "name": "missing.log",
                    "source": { "type": "artifact", "artifactId": "art-missing-4589" }
                }]
            }
        })),
    )
    .await
    .expect("missing artifact reference");
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(missing_err["error"]["code"], "attachment_unavailable");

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
    assert!(
        snap_after_err["turns"]
            .as_array()
            .expect("turns")
            .is_empty()
    );
    assert!(!count_log.exists());

    let trace_bytes = b"trace line 1\ntrace line 2\n";
    let trace_b64 = encode_base64(trace_bytes);
    let (st, att_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "",
                "attachments": [{
                    "type": "file",
                    "mediaType": "text/plain",
                    "name": "trace.log",
                    "source": { "type": "base64", "data": trace_b64 }
                }]
            }
        })),
    )
    .await
    .expect("attachment-only message");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(att_resp["status"], "running");

    let snap = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap["session"]["status"], "idle");
    assert_eq!(snap["turns"].as_array().expect("turns").len(), 1);
    assert_eq!(snap["turns"][0]["status"], "completed");
    assert_eq!(snap["items"][0]["item"]["kind"], "user_message");
    assert!(
        snap["items"][0]["item"]["input"]["attachments"][0]["source"]["artifactId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
    assert_eq!(snap["items"][1]["item"]["kind"], "assistant_message");
    assert_eq!(snap["items"][1]["item"]["text"], "첨부 확인 완료");
    let count_text = fs::read_to_string(&count_log).expect("read invocation count");
    assert_eq!(count_text.lines().count(), 1);
    let log_text = fs::read_to_string(&calls_log).expect("read calls");
    assert!(log_text.contains("trace.log"));
    assert!(log_text.contains(&format!("{} bytes", trace_bytes.len())));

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
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
            Some(json!({ "text": "첫번째", "whenBusy": "steer" })),
        ),
        http_req(
            port,
            Method::POST,
            &msg_path,
            Some(json!({ "text": "두번째", "whenBusy": "steer" })),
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

#[cfg(not(feature = "synthetic-provider"))]
const ALTERNATIVES_TO_CLAUDE: &[&str] = &["codex", "agy", "grok"];
#[cfg(feature = "synthetic-provider")]
const ALTERNATIVES_TO_CLAUDE: &[&str] = &["codex", "agy", "grok", "synthetic", "synthetic-local"];

fn assert_switch_alternatives(msg: &str, current: &str, expected: &[&str]) {
    let prefix = "하단 모델 선택에서 다른 프로바이더(";
    let suffix = ")나 계정으로 전환";
    let rest = msg
        .split_once(prefix)
        .unwrap_or_else(|| panic!("missing switch hint prefix in: {msg}"))
        .1;
    let raw = rest
        .split_once(suffix)
        .unwrap_or_else(|| panic!("missing switch hint suffix in: {msg}"))
        .0;
    let actual: Vec<&str> = raw.split(", ").filter(|s| !s.is_empty()).collect();
    let mut seen = std::collections::BTreeSet::new();
    for id in &actual {
        assert_ne!(
            *id, current,
            "current provider {current} must be excluded: {actual:?}"
        );
        assert!(seen.insert(*id), "duplicate provider {id} in: {actual:?}");
    }
    assert_eq!(actual, expected, "unexpected switch alternatives in: {msg}");
}

#[test]
fn extract_cli_error_parses_claude_codex_agy_without_leaking_json() {
    let claude_429 = r#"{"type":"result","subtype":"success","is_error":true,"duration_ms":12,"duration_api_ms":10,"num_turns":1,"result":"You've hit your weekly limit · resets Dec 1 at 1pm (Asia/Seoul)","session_id":"sess-secret-1","usage":{"input_tokens":5},"api_error_status":429,"api_error_type":"rate_limit_error","api_error":"usage_limit_reached","credential_expires_at":"2026-12-01T00:00:00Z"}"#;
    let (code, msg) = extract_cli_error("claude", claude_429, "", Some(1));
    assert_eq!(code, "usage_limit_reached");
    assert!(msg.contains("You've hit your weekly limit"));
    assert_switch_alternatives(&msg, "claude", ALTERNATIVES_TO_CLAUDE);
    assert!(!msg.contains("credential_expires_at"));
    assert!(!msg.contains("duration_api_ms"));
    assert!(!msg.contains("session_id"));
    assert!(!msg.contains("sess-secret-1"));
    assert!(!msg.contains('{'));
    assert!(!msg.contains('}'));

    let codex_jsonl = concat!(
        r#"{"type":"thread.started","thread_id":"th-err-1"}"#,
        "\n",
        r#"{"type":"error","message":"Reconnecting... 1/3"}"#,
        "\n",
        r#"{"type":"turn.failed","error":{"message":"You have exceeded your current quota"}}"#,
        "\n"
    );
    let (codex_code, codex_msg) = extract_cli_error("codex", codex_jsonl, "", Some(1));
    assert_eq!(codex_code, "cli_error");
    assert_eq!(codex_msg, "You have exceeded your current quota");

    let codex_rate_limit =
        r#"{"type":"turn.failed","error":{"message":"Rate limit reached for requests"}}"#;
    let (codex_rl_code, codex_rl_msg) = extract_cli_error("codex", codex_rate_limit, "", Some(1));
    assert_eq!(codex_rl_code, "usage_limit_reached");
    assert!(codex_rl_msg.contains("Rate limit reached for requests"));
    #[cfg(not(feature = "synthetic-provider"))]
    let alternatives = &["claude", "agy", "grok"];
    #[cfg(feature = "synthetic-provider")]
    let alternatives = &["claude", "agy", "grok", "synthetic", "synthetic-local"];
    assert_switch_alternatives(&codex_rl_msg, "codex", alternatives);

    let agy_auth = r#"{"error":{"message":"Unauthorized: token expired","status":401},"session_id":"agy-s-1"}"#;
    let (agy_code, agy_msg) = extract_cli_error("agy", agy_auth, "", Some(1));
    assert_eq!(agy_code, "auth_required");
    assert!(agy_msg.contains("Unauthorized: token expired"));
    assert!(agy_msg.contains("agy acp --login"));
    assert!(!agy_msg.contains("agy-s-1"));

    let agy_str = r#"{"error":"Backend model temporarily unavailable"}"#;
    let (agy_err_code, agy_err_msg) = extract_cli_error("agy", agy_str, "", Some(1));
    assert_eq!(agy_err_code, "network_error");
    assert_eq!(
        agy_err_msg,
        "일시적인 네트워크 또는 응답 지연으로 작업을 완료하지 못했습니다 (Backend model temporarily unavailable)"
    );

    let (plain_code, plain_msg) = extract_cli_error("claude", "", "plain stderr failure", Some(2));
    assert_eq!(plain_code, "cli_exit_nonzero");
    assert_eq!(plain_msg, "plain stderr failure");

    let prefixed_json = r#"{"is_error":true,"result":"API Error: 429 {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Too many requests in flight\"},\"session_id\":\"nested-sid\"}","session_id":"outer-sid"}"#;
    let (pref_code, pref_msg) = extract_cli_error("claude", prefixed_json, "", Some(1));
    assert_eq!(pref_code, "usage_limit_reached");
    assert!(pref_msg.contains("Too many requests in flight"));
    assert!(!pref_msg.contains("nested-sid"));
    assert!(!pref_msg.contains("outer-sid"));
    assert!(!pref_msg.contains('{'));
    assert!(!pref_msg.contains('}'));

    let prefixed_stderr = r#"API Error: 503 {"type":"error","error":{"message":"Upstream overloaded"},"request_id":"req-9"}"#;
    let (stderr_pref_code, stderr_pref_msg) =
        extract_cli_error("agy", "", prefixed_stderr, Some(1));
    assert_eq!(stderr_pref_code, "cli_exit_nonzero");
    assert_eq!(stderr_pref_msg, "Upstream overloaded");
    assert!(!stderr_pref_msg.contains('{'));
}

#[tokio::test]
async fn claude_429_json_on_exit_one_and_exit_zero_fails_cleanly_without_raw_json_leak() {
    let payload = r#"{"type":"result","subtype":"success","is_error":true,"duration_ms":25,"duration_api_ms":19,"num_turns":1,"result":"You've hit your weekly limit · resets Dec 1 at 1pm (Asia/Seoul)","session_id":"sess-429-leak","usage":{"input_tokens":0},"api_error_status":429,"api_error_type":"rate_limit_error","api_error":"usage_limit_reached","credential_expires_at":"2026-12-01T00:00:00Z"}"#;
    #[cfg(not(feature = "synthetic-provider"))]
    const CODEX_DISABLED_IDS: &[&str] = &["agy", "grok"];
    #[cfg(feature = "synthetic-provider")]
    const CODEX_DISABLED_IDS: &[&str] = &["agy", "grok", "synthetic", "synthetic-local"];
    let cases: [(&str, i32, &[&str], &[&str]); 4] = [
        ("exit1", 1, &[], ALTERNATIVES_TO_CLAUDE),
        ("exit0", 0, &[], ALTERNATIVES_TO_CLAUDE),
        ("exit1-disabled-codex", 1, &["codex"], CODEX_DISABLED_IDS),
        ("exit1-all-others-disabled", 1, ALTERNATIVES_TO_CLAUDE, &[]),
    ];

    for (label, exit_code, disabled, expected_alternatives) in cases {
        let root = unique_temp_dir(&format!("claude-429-{label}"));
        let lock_dir = root.join("lock");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&lock_dir).expect("lock");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&repo_dir).expect("repo");

        let fake_cli = root.join("fake-claude");
        let script = format!("#!/bin/sh\ncat <<'AFEOF'\n{payload}\nAFEOF\nexit {exit_code}\n");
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
            instance_id: format!("claude-429-{label}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        srv.set_test_provider_bin(Some(fake_cli));
        let port = srv.port();

        if !disabled.is_empty() {
            let (st_settings, updated_settings) = http_req(
                port,
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "disabled": disabled } })),
            )
            .await
            .expect("disable providers");
            assert_eq!(st_settings, StatusCode::OK);
            assert_eq!(updated_settings["providers"]["disabled"], json!(disabled));
        }

        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "text": "한도 테스트",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await
        .expect("create session");
        assert_eq!(st, StatusCode::CREATED);
        let sid = created["sessionId"].as_str().expect("sid").to_string();

        let snap = wait_for_session_idle(port, &sid, 1).await;
        assert_eq!(snap["session"]["status"], "idle");
        assert!(snap["session"]["resumeToken"].is_null());
        assert_eq!(snap["turns"][0]["status"], "failed");
        assert_eq!(snap["turns"][0]["error"]["code"], "usage_limit_reached");

        let items = snap["items"].as_array().expect("items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["item"]["kind"], "user_message");
        assert_eq!(items[1]["item"]["kind"], "error");
        assert_eq!(items[1]["item"]["status"], "failed");
        assert_eq!(items[1]["item"]["error"]["code"], "usage_limit_reached");

        let (st_api_snap, api_snap) = http_req(port, Method::GET, "/api/snapshot", None)
            .await
            .expect("get snapshot");
        assert_eq!(st_api_snap, StatusCode::OK);
        let snapshot_alternatives: Vec<&str> = api_snap["providers"]
            .as_array()
            .expect("snapshot providers")
            .iter()
            .filter(|p| p["enabled"] == true)
            .filter_map(|p| p["id"].as_str())
            .filter(|id| *id != "claude")
            .collect();
        assert_eq!(snapshot_alternatives, expected_alternatives);

        let err_msg = items[1]["item"]["error"]["message"]
            .as_str()
            .expect("error message");
        assert!(err_msg.contains("You've hit your weekly limit"));
        if expected_alternatives.is_empty() {
            assert!(!err_msg.contains("()"), "empty parens in: {err_msg}");
            assert!(
                !err_msg.contains("다른 프로바이더("),
                "impossible switch hint in: {err_msg}"
            );
            for id in ALTERNATIVES_TO_CLAUDE {
                assert!(
                    !err_msg.contains(*id),
                    "disabled provider {id} must not be suggested in: {err_msg}"
                );
            }
            assert!(
                err_msg.contains("현재 사용 가능한 다른 프로바이더가 없습니다"),
                "missing empty-alternatives hint in: {err_msg}"
            );
        } else {
            assert_switch_alternatives(err_msg, "claude", expected_alternatives);
        }
        assert!(!err_msg.contains("credential_expires_at"));
        assert!(!err_msg.contains("duration_api_ms"));
        assert!(!err_msg.contains("sess-429-leak"));
        assert!(!err_msg.contains('{'));
        assert!(!err_msg.contains('}'));

        srv.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn patch_session_provider_and_account_switches_live_and_clears_resume_token() {
    let root = unique_temp_dir("provider-switch");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let calls_log = root.join("calls.log");
    let fake_cli = root.join("fake-cli");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         printf '%s\\n' \"$(printf '%s ' \"$@\" | tr '\\n' ' ')\" >> \"{}\"\n\
         case \"$1\" in\n\
           exec)\n\
             echo '{{\"type\":\"thread.started\",\"thread_id\":\"codex-th-99\"}}'\n\
             echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"Codex 전환 완료\"}}}}'\n\
             ;;\n\
           *)\n\
             echo '{{\"result\":\"Claude 첫 응답\",\"session_id\":\"claude-tok-77\"}}'\n\
             ;;\n\
         esac\n",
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
        instance_id: "provider-switch-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
        Some(json!({
            "provider": "claude",
            "text": "초기 질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create claude session");
    assert_eq!(st, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let snap1 = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap1["session"]["provider"], "claude");
    assert_eq!(snap1["session"]["resumeToken"], "claude-tok-77");

    let (st, bad_patch) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "provider": "not-a-provider" })),
    )
    .await
    .expect("unknown provider patch");
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_patch["error"]["code"], "unknown_provider");

    let (st, disable_codex) = http_req(
        port,
        Method::PATCH,
        "/api/providers/codex",
        Some(json!({ "enabled": false })),
    )
    .await
    .expect("disable codex");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(disable_codex["enabled"], false);
    assert_eq!(disable_codex["disabled"], json!(["codex"]));

    let (st, blocked_switch) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "provider": "codex" })),
    )
    .await
    .expect("switch to disabled codex");
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(blocked_switch["error"]["code"], "provider_disabled");

    let (st, same_prov_ok) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "provider": "claude-code", "title": "Updated Title" })),
    )
    .await
    .expect("same provider patch allowed");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(same_prov_ok["provider"], "claude");
    assert_eq!(same_prov_ok["title"], "Updated Title");
    assert_eq!(same_prov_ok["resumeToken"], "claude-tok-77");

    let (st, enable_codex) = http_req(
        port,
        Method::PATCH,
        "/api/providers/codex",
        Some(json!({ "enabled": true })),
    )
    .await
    .expect("re-enable codex");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(enable_codex["enabled"], true);

    for (account_id, provider_kind) in [("codex-acc-1", "codex"), ("agy-acc-2", "agy")] {
        let (st, _) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": account_id,
                "providerKind": provider_kind,
                "label": account_id,
                "authMode": "subscription_cli"
            })),
        )
        .await
        .expect("create provider account");
        assert_eq!(st, StatusCode::CREATED);
    }

    let (st, switched) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({
            "provider": "codex",
            "accountId": "codex-acc-1",
            "model": null
        })),
    )
    .await
    .expect("switch to codex");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(switched["provider"], "codex");
    assert_eq!(switched["accountId"], "codex-acc-1");
    assert!(switched["resumeToken"].is_null());

    let (st, cleared_acc) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "accountId": null })),
    )
    .await
    .expect("clear accountId");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cleared_acc["provider"], "codex");
    assert!(cleared_acc["accountId"].is_null());
    assert!(cleared_acc["resumeToken"].is_null());

    let (st, msg2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "Codex로 이어서 진행" } })),
    )
    .await
    .expect("send message after switch");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(msg2["status"], "running");

    let snap2 = wait_for_session_idle(port, &sid, 2).await;
    assert_eq!(snap2["session"]["status"], "idle");
    assert_eq!(snap2["session"]["provider"], "codex");
    assert_eq!(snap2["session"]["resumeToken"], "codex-th-99");
    let items2 = snap2["items"].as_array().expect("items2");
    assert_eq!(items2.len(), 4);
    assert_eq!(items2[3]["item"]["kind"], "assistant_message");
    assert_eq!(items2[3]["item"]["text"], "Codex 전환 완료");

    let (st, switched_agy) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({ "provider": "antigravity", "account_id": "agy-acc-2" })),
    )
    .await
    .expect("switch to agy");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(switched_agy["provider"], "agy");
    assert_eq!(switched_agy["accountId"], "agy-acc-2");
    assert!(switched_agy["resumeToken"].is_null());

    let log_text = fs::read_to_string(&calls_log).expect("read calls.log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[1].starts_with("exec --json"));
    assert!(lines[1].contains("[Previous Conversation Handoff]"));
    assert!(!lines[1].contains("claude-tok-77"));
    assert!(!lines[1].contains("--resume"));
    assert!(!lines[1].contains("resume"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn snapshot_refresh_models_and_codex_session_model_effort_end_to_end() {
    use std::io::{BufRead, BufReader};

    let root = unique_temp_dir("provider-catalog-e2e");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let home_dir = root.join("home");
    let tmp_dir = root.join("tmp");
    let bin_dir = root.join("bin");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&home_dir).expect("home");
    fs::create_dir_all(&tmp_dir).expect("tmp");
    fs::create_dir_all(&bin_dir).expect("bin");
    fs::create_dir_all(&repo_dir).expect("repo");

    write_executable(
        &bin_dir.join("claude"),
        "#!/bin/sh\nif [ \"$1\" = auth ]; then echo '{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"subscriptionType\":\"free\"}'; exit 0; fi\nread -r line\necho '{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{\"models\":[{\"value\":\"default\",\"resolvedModel\":\"claude-live-1\",\"displayName\":\"Default (recommended)\",\"supportedEffortLevels\":[\"low\",\"medium\",\"high\"]}]}}}'\n",
    );
    let calls_log = root.join("calls.log");
    let codex_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"app-server\" ]; then\n\
           while IFS= read -r line; do\n\
             case \"$line\" in\n\
               *\"\\\"initialize\\\"\"*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"userAgent\":\"codex-mock\",\"codexHome\":\"%s\"}}}}\\n' \"$CODEX_HOME\" ;;\n\
               *account/read*) plan=plus; [ -f \"$HOME/free-plan\" ] && plan=free; case \"$CODEX_HOME\" in */free) plan=free ;; esac; echo '{{\"jsonrpc\":\"2.0\",\"id\":42,\"result\":{{\"account\":{{\"type\":\"chatgpt\", \"planType\":\"'\"$plan\"'\"}}}}}}' ;;\n\
               *\"\\\"id\\\":2\"*) echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"data\":[{{\"model\":\"gpt-5.4\",\"displayName\":\"GPT-5.4\",\"supportedReasoningEfforts\":[{{\"reasoningEffort\":\"low\"}},{{\"reasoningEffort\":\"medium\"}},{{\"reasoningEffort\":\"high\"}}],\"defaultReasoningEffort\":\"medium\",\"isDefault\":true}}],\"nextCursor\":null}}}}' ; break ;;\n\
             esac\n\
           done\n\
           exit 0\n\
         fi\n\
         case \" $* \" in\n\
           *\" exec \"*)\n\
             afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             echo \"profile=${{CODEX_HOME##*/}} apiKey=${{OPENAI_API_KEY:+present}} $@\" >> \"{log}\"\n\
             echo '{{\"type\":\"thread.started\",\"thread_id\":\"codex-e2e-1\"}}'\n\
             echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"Codex 모델 응답\"}}}}'\n\
             exit 0\n\
             ;;\n\
         esac\n\
         exit 1\n",
        log = calls_log.display()
    );
    write_executable(&bin_dir.join("codex"), &codex_script);
    write_executable(
        &bin_dir.join("agy"),
        "#!/bin/sh\necho 'Fetching available models...'\nprintf 'gemini-4-neon-high\\tGemini 4 Neon (High)\\n'\n",
    );
    write_executable(
        &bin_dir.join("grok"),
        "#!/bin/sh\necho 'unexpected grok invocation' >&2\nexit 1\n",
    );

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env_clear()
        .env("AFDESK_TEST", "1")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "0")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", bin_dir.join("claude"))
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", bin_dir.join("codex"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", bin_dir.join("agy"))
        .env("AFDESK_TEST_DISCOVERY_BIN_GROK", root.join("missing-grok"))
        .env("OPENAI_API_KEY", "synthetic-api-key")
        .env("HOME", &home_dir)
        .env("TMPDIR", &tmp_dir)
        .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1");
    let mut child = cmd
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
    let mut srv = ChildServer { child, port: 0 };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;
    let port = srv.port;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok((status, _)) = http_req(port, Method::GET, "/api/health", None).await
            && status == StatusCode::OK
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for af-desk-server on port {port}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    for prov in ["claude", "codex", "agy"] {
        let (st, refreshed) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await
        .expect("refresh provider models");
        assert_eq!(st, StatusCode::OK);
        assert_eq!(refreshed["id"], prov);
        assert_eq!(refreshed["status"], "live");
    }

    let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None)
        .await
        .expect("get snapshot");
    assert_eq!(st, StatusCode::OK);
    let providers = snap["runner"]["providers"]
        .as_array()
        .expect("runner.providers array");
    let provider_ids: Vec<&str> = providers.iter().filter_map(|p| p["id"].as_str()).collect();
    assert!(provider_ids.contains(&"claude"));
    assert!(provider_ids.contains(&"codex"));
    assert!(provider_ids.contains(&"agy"));

    let claude_entry = providers
        .iter()
        .find(|p| p["id"] == "claude")
        .expect("claude provider in snapshot");
    assert_eq!(claude_entry["capabilities"]["discoveryStatus"], "live");
    assert_eq!(claude_entry["models"][0]["resolvedId"], "claude-live-1");

    let agy_entry = providers
        .iter()
        .find(|p| p["id"] == "agy")
        .expect("agy provider in snapshot");
    assert_eq!(agy_entry["displayName"], "Antigravity");
    assert_eq!(agy_entry["capabilities"]["reasoningEffort"], true);
    assert_eq!(agy_entry["capabilities"]["discoveryStatus"], "live");
    assert_eq!(agy_entry["models"].as_array().expect("agy models").len(), 1);
    assert_eq!(agy_entry["models"][0]["id"], "gemini-4-neon-high");
    assert_eq!(agy_entry["models"][0]["efforts"], json!([]));
    assert!(agy_entry["models"][0]["defaultEffort"].is_null());

    let (st, refreshed) = http_req(
        port,
        Method::POST,
        "/api/providers/codex/refresh-models",
        Some(json!({})),
    )
    .await
    .expect("refresh codex models");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(refreshed["id"], "codex");
    assert_eq!(refreshed["status"], "live");
    let codex_models = refreshed["models"].as_array().expect("codex models array");
    assert!(codex_models.iter().any(|m| m["id"] == "gpt-5.4"));

    write_executable(
        &bin_dir.join("agy"),
        "#!/bin/sh\necho 'broken agy cli' >&2\nexit 1\n",
    );
    let (st, failed_refresh) = http_req(
        port,
        Method::POST,
        "/api/providers/agy/refresh-models",
        Some(json!({})),
    )
    .await
    .expect("refresh failed agy");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(failed_refresh["status"], "failed");
    assert_eq!(failed_refresh["models"], json!([]));

    let (st, fail_snap) = http_req(port, Method::GET, "/api/snapshot", None)
        .await
        .expect("get snapshot after agy fail");
    assert_eq!(st, StatusCode::OK);
    let agy_failed = fail_snap["runner"]["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .find(|p| p["id"] == "agy")
        .expect("agy entry");
    assert_eq!(agy_failed["capabilities"]["discoveryStatus"], "failed");
    assert_eq!(agy_failed["models"], json!([]));

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "high",
            "text": "모델과 effort 테스트",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create codex session");
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["session"]["provider"], "codex");
    assert_eq!(created["session"]["model"], "gpt-5.4");
    assert_eq!(created["session"]["effort"], "high");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let done_snap = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(done_snap["session"]["provider"], "codex");
    assert_eq!(done_snap["session"]["model"], "gpt-5.4");
    assert_eq!(done_snap["session"]["effort"], "high");
    assert_eq!(done_snap["items"][1]["item"]["text"], "Codex 모델 응답");

    let log_text = fs::read_to_string(&calls_log).expect("read calls.log");
    let first_line = log_text.lines().next().expect("logged cli call");
    assert!(first_line.contains("--skip-git-repo-check"));
    assert!(first_line.contains("-m gpt-5.4"));
    assert!(first_line.contains("-c model_reasoning_effort=high"));
    assert!(
        first_line.contains("apiKey=present"),
        "expected synthetic OPENAI_API_KEY on host turn, got: {first_line}"
    );

    let (status, bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "displayName": "Picker", "role": "assistant", "kind": "primary"
        })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED);
    let bot_id = bot["bot"]["botId"].as_str().unwrap();
    let catalog_path = format!("/api/bots/{bot_id}/chat-models");
    let messages_path = format!("/api/bots/{bot_id}/messages");
    write_executable(
        &bin_dir.join("agy"),
        "#!/bin/sh\nprintf 'agy-model\\tAgy Model\\n'\n",
    );
    let (status, agy_account) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({ "providerKind": "agy", "authMode": "subscription_cli", "enabled": true })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED);
    let (status, agy_catalog) = http_req(
        port,
        Method::POST,
        "/api/providers/agy/refresh-models",
        Some(json!({})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(agy_catalog["models"][0]["id"], "agy-model");
    let (status, host) = http_req(port, Method::GET, &catalog_path, None)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    let host_models = host["models"].as_array().unwrap();
    let codex_host = host_models
        .iter()
        .find(|entry| entry["accountId"] == "host:codex")
        .expect("host:codex entry");
    assert_eq!(codex_host["providerLabel"], "Codex");
    assert_eq!(codex_host["efforts"], json!(["low", "medium", "high"]));
    assert_eq!(codex_host["defaultEffort"], "medium");
    assert!(host_models.iter().any(|entry| {
        entry["provider"] == "agy"
            && entry["providerLabel"] == "Antigravity"
            && entry["accountId"] == agy_account["id"]
            && entry["model"] == "agy-model"
    }));
    let (status, error) = http_req(
        port,
        Method::POST,
        &messages_path,
        Some(json!({
            "content": "agy effort rejected",
            "modelSelection": {"accountId": agy_account["id"], "model": "agy-model", "effort": "high"}
        })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["code"], "invalid_effort");
    let (status, error) = http_req(
        port,
        Method::POST,
        &messages_path,
        Some(json!({
            "content": "unknown agy model",
            "modelSelection": {"accountId": agy_account["id"], "model": "nonexistent-agy"}
        })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["code"], "model_unavailable");
    let mut subscription_id = String::new();
    for (mode, profile_dir) in [
        ("api_key", "profiles/api-key"),
        ("subscription_cli", "profiles/paid"),
    ] {
        let (status, response) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "label": mode, "providerKind": "codex", "authMode": mode,
                "profileIsolation": "isolated_dir", "profileDir": profile_dir
            })),
        )
        .await
        .unwrap();
        assert_eq!(
            status,
            StatusCode::CREATED,
            "create provider account ({mode}) failed: {response}"
        );
        if mode == "subscription_cli" {
            subscription_id = response["id"].as_str().unwrap().to_owned();
        }
    }
    let (status, _) = http_req(port, Method::POST, "/api/provider-accounts", Some(json!({
        "providerKind": "codex", "authMode": "subscription_cli", "profileIsolation": "isolated_dir",
        "profileDir": "profiles/free", "label": "Free profile"
    }))).await.unwrap();
    assert_eq!(status, StatusCode::CREATED);
    let (status, options) = http_req(port, Method::GET, &catalog_path, None)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    let entries = options["models"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert!(
        entries
            .iter()
            .any(|option| option["accountId"] == "host:codex")
    );
    assert!(entries.iter().any(|option| {
        option["accountId"] == subscription_id
            && option["model"] == "gpt-5.4"
            && option["efforts"] == json!(["low", "medium", "high"])
            && option["defaultEffort"] == "medium"
    }));
    assert!(entries.iter().any(|option| {
        option["accountId"] == agy_account["id"]
            && option["provider"] == "agy"
            && option["model"] == "agy-model"
    }));
    let selected = json!({"accountId":subscription_id,"model":"gpt-5.4","effort":"low"});
    let invalid = json!({"accountId":subscription_id,"model":"unknown"});
    let bad_effort = json!({"accountId":subscription_id,"model":"gpt-5.4","effort":"xhigh"});
    let unsafe_effort = json!({"accountId":subscription_id,"model":"gpt-5.4","effort":"high;rm"});
    for bad in [&invalid, &bad_effort, &unsafe_effort] {
        let (status, err) = http_req(
            port,
            Method::POST,
            &messages_path,
            Some(json!({"content":"invalid", "modelSelection": bad})),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        if bad != &invalid {
            assert_eq!(err["error"]["code"], "invalid_effort");
        }
    }
    let (status, history) = http_req(port, Method::GET, &messages_path, None)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["messages"], json!([]));
    let (status, _) = http_req(
        port,
        Method::POST,
        &messages_path,
        Some(json!({"content":"use selected model","modelSelection":selected})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::CREATED);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let calls = fs::read_to_string(&calls_log).unwrap();
        if calls.lines().skip(1).any(|args| {
            args.contains("-m gpt-5.4")
                && args.contains("-c model_reasoning_effort=low")
                && args.starts_with("profile=paid apiKey= ")
        }) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "selected model and effort never reached CLI"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let session_path = format!("/api/sessions/{sid}");
    let (status, session_models) = http_req(
        port,
        Method::GET,
        &format!("{session_path}/chat-models"),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session_models, options);
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/messages"),
        Some(json!({"input":{"text":"unavailable"},"modelSelection":invalid})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, err) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/messages"),
        Some(json!({"input":{"text":"bad effort"},"modelSelection":bad_effort})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_effort");
    let (status, err) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/messages"),
        Some(json!({"input":{"text":"unsafe default effort"},"effort":"bad;effort"})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_effort");
    let (status, err) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/steer"),
        Some(json!({"input":{"text":"unsafe steer effort"},"effort":"bad;x"})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_effort");
    let (status, err) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({"provider":"codex","model":"gpt-5.4","effort":"bad;x","cwd":repo_dir.display().to_string()})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_effort");
    let call_count = fs::read_to_string(&calls_log).unwrap().lines().count();
    let session_selected = json!({"accountId":subscription_id,"model":"gpt-5.4","effort":"medium"});
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/messages"),
        Some(json!({"input":{"text":"selected subscription"},"modelSelection":session_selected})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    let result = wait_for_session_idle(port, &sid, 2).await;
    assert_eq!(result["session"]["accountId"], subscription_id);
    assert_eq!(result["session"]["model"], "gpt-5.4");
    assert_eq!(result["session"]["effort"], "medium");
    assert!(
        fs::read_to_string(&calls_log)
            .unwrap()
            .lines()
            .skip(call_count)
            .any(|args| {
                args.contains("-m gpt-5.4")
                    && args.contains("-c model_reasoning_effort=medium")
                    && args.starts_with("profile=paid apiKey= ")
            })
    );

    let call_count = fs::read_to_string(&calls_log).unwrap().lines().count();
    let clear_effort_selected =
        json!({"accountId":subscription_id,"model":"gpt-5.4","effort": Value::Null});
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/messages"),
        Some(json!({"input":{"text":"reset effort to default"},"modelSelection":clear_effort_selected})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    let result = wait_for_session_idle(port, &sid, 3).await;
    assert!(result["session"]["effort"].is_null());
    assert!(
        fs::read_to_string(&calls_log)
            .unwrap()
            .lines()
            .skip(call_count)
            .any(|args| {
                args.contains("-m gpt-5.4")
                    && !args.contains("model_reasoning_effort=")
                    && args.starts_with("profile=paid apiKey= ")
            })
    );

    let call_count = fs::read_to_string(&calls_log).unwrap().lines().count();
    let mention_selected = json!({"accountId":subscription_id,"model":"gpt-5.4","effort":"high"});
    let (status, _) = http_req(
        port,
        Method::POST,
        &format!("{session_path}/messages"),
        Some(json!({"input":{"text":"@Picker check this"},"modelSelection":mention_selected})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    let result = wait_for_session_idle(port, &sid, 4).await;
    assert!(
        result["items"].as_array().unwrap().last().unwrap()["item"]["text"]
            .as_str()
            .unwrap()
            .contains("[Picker]")
    );
    assert!(
        fs::read_to_string(&calls_log)
            .unwrap()
            .lines()
            .skip(call_count)
            .any(|args| {
                args.contains("-m gpt-5.4")
                    && args.contains("-c model_reasoning_effort=high")
                    && args.starts_with("profile=paid apiKey= ")
            })
    );

    fs::write(home_dir.join("free-plan"), "").unwrap();
    let (status, error) = http_req(
        port,
        Method::POST,
        &messages_path,
        Some(json!({"content": "subscription changed", "modelSelection": selected})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["error"]["code"], "model_unavailable");
    fs::rename(home_dir.join("free-plan"), home_dir.join("paid-plan")).unwrap();

    let (status, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/provider-accounts/{subscription_id}"),
        Some(json!({"enabled":false})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    let (status, _) = http_req(
        port,
        Method::POST,
        &messages_path,
        Some(json!({"content":"stale model","modelSelection":selected})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pm_and_orchestrator_codex_turns_inject_role_prompt_and_skip_git_check_without_mutating_items()
 {
    let root = unique_temp_dir("role-prompt-e2e");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("trading-bot");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let args_dir = root.join("captured-args");
    fs::create_dir_all(&args_dir).expect("args dir");
    let counter_file = root.join("call-count.txt");
    let fake_cli = root.join("fake-codex-role");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         count=0\n\
         if [ -f \"{counter}\" ]; then count=$(cat \"{counter}\"); fi\n\
         count=$((count + 1))\n\
         printf '%s' \"$count\" > \"{counter}\"\n\
         out=\"{dir}/call-${{count}}.txt\"\n\
         : > \"$out\"\n\
         for arg in \"$@\"; do\n\
           printf 'ARG:%s\\n---END---\\n' \"$arg\" >> \"$out\"\n\
         done\n\
         echo '{{\"type\":\"thread.started\",\"thread_id\":\"codex-role-th-1\"}}'\n\
         echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"네, AgentFlow PM입니다.\"}}}}'\n",
        counter = counter_file.display(),
        dir = args_dir.display(),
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
        instance_id: "role-prompt-e2e-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "trading", "name": "TradingBot", "path": repo_dir.display().to_string() })),
    )
    .await
    .expect("create project");
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (st, pm_created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": pid,
            "provider": "codex",
            "input": { "text": "너 pm역할하는거지?" },
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create pm codex session");
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(pm_created["session"]["role"], "pm");
    let pm_sid = pm_created["sessionId"]
        .as_str()
        .expect("pm sid")
        .to_string();

    let pm_snap1 = wait_for_session_idle(port, &pm_sid, 1).await;
    assert_eq!(pm_snap1["items"][0]["item"]["kind"], "user_message");
    assert_eq!(
        pm_snap1["items"][0]["item"]["input"]["text"],
        "너 pm역할하는거지?"
    );

    let (st, pm_follow) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{pm_sid}/messages"),
        Some(json!({ "input": { "text": "현재 상태 알려줘" } })),
    )
    .await
    .expect("pm follow-up");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pm_follow["status"], "running");

    let pm_snap2 = wait_for_session_idle(port, &pm_sid, 2).await;
    assert_eq!(
        pm_snap2["items"][2]["item"]["input"]["text"],
        "현재 상태 알려줘"
    );

    let (st, orch_created) = http_req(
        port,
        Method::POST,
        "/api/orchestration/orchestrator",
        Some(json!({ "provider": "codex" })),
    )
    .await
    .expect("ensure orchestrator");
    assert_eq!(st, StatusCode::OK);
    let orch_sid = orch_created["session"]["id"]
        .as_str()
        .expect("orch sid")
        .to_string();

    let (st, orch_msg) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{orch_sid}/messages"),
        Some(json!({ "input": { "text": "전체 프로젝트 현황 보여줘" } })),
    )
    .await
    .expect("orchestrator message");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(orch_msg["status"], "running");

    let orch_snap = wait_for_session_idle(port, &orch_sid, 1).await;
    assert_eq!(orch_snap["items"][0]["item"]["kind"], "user_message");
    assert_eq!(
        orch_snap["items"][0]["item"]["input"]["text"],
        "전체 프로젝트 현황 보여줘"
    );

    let call1 = fs::read_to_string(args_dir.join("call-1.txt")).expect("call 1 args");
    assert!(call1.contains("ARG:--skip-git-repo-check\n"));
    assert!(call1.contains("[Role & Workspace Context]"));
    assert!(call1.contains("Project Manager (PM)"));
    assert!(call1.contains("TradingBot"));
    assert!(call1.contains("[User Message]\n너 pm역할하는거지?"));

    let call2 = fs::read_to_string(args_dir.join("call-2.txt")).expect("call 2 args");
    assert!(call2.contains("ARG:resume\n"));
    assert!(call2.contains("ARG:--skip-git-repo-check\n"));
    assert!(!call2.contains("[Role & Workspace Context]"));
    assert!(!call2.contains("[Auto-Loaded Stack Skills]"));
    assert!(!call2.contains("[Active Stack Skills Reminder]"));
    assert!(call2.contains("[Turn Context]"));
    assert!(call2.contains("[User Message]\n현재 상태 알려줘\n"));

    let call3 = fs::read_to_string(args_dir.join("call-3.txt")).expect("call 3 args");
    assert!(call3.contains("ARG:--skip-git-repo-check\n"));
    assert!(call3.contains("[Role & Workspace Context]"));
    assert!(call3.contains("Home Orchestrator"));
    assert!(
        call3.contains("Registered projects: 1 (TradingBot). Use get_project_brief for details.")
    );
    assert!(!call3.contains(repo_dir.to_str().expect("repo path")));
    assert!(call3.contains("[User Message]\n전체 프로젝트 현황 보여줘"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn concurrent_omitted_when_busy_queues_without_interrupting_and_preserves_handoff_order() {
    let root = unique_temp_dir("concurrent-omitted-queue");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let args_log = root.join("args.log");
    let first_flag = root.join("first.started");
    let fake_cli = root.join("fake-claude");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf '%s\\n---\\n' \"$*\" >> \"{}\"\n\
             if [ ! -f \"{}\" ]; then\n\
               touch \"{}\"\n\
               /bin/sleep 0.2\n\
               printf '%s\\n' '{{\"result\":\"첫번째 응답\"}}'\n\
             else\n\
               printf '%s\\n' '{{\"result\":\"두번째 응답\"}}'\n\
             fi\n",
            args_log.display(),
            first_flag.display(),
            first_flag.display()
        ),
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
        instance_id: "omitted-queue-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
    let (r1, r2) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &msg_path,
            Some(json!({ "input": { "text": "첫번째" } })),
        ),
        http_req(
            port,
            Method::POST,
            &msg_path,
            Some(json!({ "input": { "text": "두번째" } })),
        ),
    );
    let (st1, body1) = r1.expect("r1");
    let (st2, body2) = r2.expect("r2");
    assert_eq!(st1, StatusCode::OK);
    assert_eq!(st2, StatusCode::OK);
    let statuses = [
        body1["status"].as_str().unwrap_or(""),
        body2["status"].as_str().unwrap_or(""),
    ];
    assert!(statuses.contains(&"running"), "{statuses:?}");
    assert!(statuses.contains(&"queued"), "{statuses:?}");

    let snap = wait_for_session_idle(port, &sid, 2).await;
    assert_eq!(snap["session"]["status"], "idle");
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["status"], "completed");
    assert_eq!(turns[1]["status"], "completed");

    let items = snap["items"].as_array().expect("items");
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["item"]["kind"], "user_message");
    assert_eq!(items[1]["item"]["kind"], "assistant_message");
    assert_eq!(items[2]["item"]["kind"], "user_message");
    assert_eq!(items[3]["item"]["kind"], "assistant_message");

    let first_reply = items[1]["item"]["text"].as_str().unwrap_or("");
    let logged = fs::read_to_string(&args_log).expect("read args log");
    assert!(
        logged.contains(&format!("Assistant: {first_reply}")),
        "second turn handoff must include first assistant reply: {logged}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn resume_recovery_executes_persisted_queued_turns_after_restart() {
    let root = unique_temp_dir("restart-queued-recovery");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let db_path = data_dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open seeded db");
    let (sess, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "cwd": repo_dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create seeded session");
    let t1 = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "첫번째 턴" }),
            TurnOrigin::Host,
        )
        .expect("t1");
    let t1_id = t1["turnId"].as_str().expect("t1 id").to_string();
    let tid = t1["threadId"].as_str().expect("tid").to_string();
    let t2 = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "재시작 후 대기 턴 1" }),
            TurnOrigin::Host,
        )
        .expect("t2 queued");
    assert_eq!(t2["status"], "queued");
    let t2_id = t2["turnId"].as_str().expect("t2 id").to_string();
    let t3 = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "재시작 후 대기 턴 2" }),
            TurnOrigin::Host,
        )
        .expect("t3 queued");
    assert_eq!(t3["status"], "queued");
    let t3_id = t3["turnId"].as_str().expect("t3 id").to_string();
    db.complete_session_turn(&sess.id, &tid, &t1_id, "첫번째 완료", None, None)
        .expect("complete t1");
    db.close().expect("close seeded db");
    drop(db);

    let prompts_log = root.join("prompts.log");
    let fake_cli = root.join("fake-claude");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf '%s\\n===\\n' \"$*\" >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"복구 실행 완료\"}}'\n",
            prompts_log.display()
        ),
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
        instance_id: "restart-q-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, rec) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/resume-recovery", sess.id),
        Some(json!({})),
    )
    .await
    .expect("resume recovery");
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec["alreadyQueued"], true);

    let snap = wait_for_session_idle(port, &sess.id, 3).await;
    assert_eq!(snap["session"]["status"], "idle");
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(turns.len(), 3);
    let t2_rec = turns.iter().find(|t| t["id"] == t2_id).expect("t2");
    let t3_rec = turns.iter().find(|t| t["id"] == t3_id).expect("t3");
    assert_eq!(t2_rec["status"], "completed");
    assert_eq!(t3_rec["status"], "completed");

    let logged = fs::read_to_string(&prompts_log).expect("prompts log");
    assert!(logged.contains("재시작 후 대기 턴 1"), "{logged}");
    assert!(logged.contains("재시작 후 대기 턴 2"), "{logged}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn db_first_queue_executes_recovered_and_newly_queued_turns_in_strict_order() {
    let root = unique_temp_dir("db-first-queue-order");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");

    let db_path = data_dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open seeded db");
    let (sess, _) = db
        .create_session(
            &json!({
                "provider": "claude",
                "cwd": repo_dir.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create seeded session");
    let ta = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "턴 A" }),
            TurnOrigin::Host,
        )
        .expect("ta");
    let ta_id = ta["turnId"].as_str().expect("ta id").to_string();
    let tid = ta["threadId"].as_str().expect("tid").to_string();
    let tb = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "턴 B" }),
            TurnOrigin::Host,
        )
        .expect("tb queued");
    assert_eq!(tb["status"], "queued");
    let tb_id = tb["turnId"].as_str().expect("tb id").to_string();
    let tc = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "턴 C" }),
            TurnOrigin::Host,
        )
        .expect("tc queued");
    assert_eq!(tc["status"], "queued");
    let tc_id = tc["turnId"].as_str().expect("tc id").to_string();
    db.complete_session_turn(&sess.id, &tid, &ta_id, "응답 A", None, None)
        .expect("complete ta");
    db.close().expect("close seeded db");
    drop(db);

    let prompts_log = root.join("prompts.log");
    let b_started = root.join("b.started");
    let release_b = root.join("release.b");
    let fake_cli = root.join("fake-claude");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf '%s\\n===\\n' \"$*\" >> \"{}\"\n\
             if [ ! -f \"{}\" ]; then\n\
               touch \"{}\"\n\
               i=0\n\
               while [ ! -f \"{}\" ] && [ \"$i\" -lt 250 ]; do\n\
                 /bin/sleep 0.02\n\
                 i=$((i + 1))\n\
               done\n\
               printf '%s\\n' '{{\"result\":\"응답 B\"}}'\n\
             else\n\
               printf '%s\\n' '{{\"result\":\"후속 응답\"}}'\n\
             fi\n",
            prompts_log.display(),
            b_started.display(),
            b_started.display(),
            release_b.display()
        ),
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
        instance_id: "db-first-q-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st_rec, rec) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/resume-recovery", sess.id),
        Some(json!({})),
    )
    .await
    .expect("resume recovery");
    assert_eq!(st_rec, StatusCode::OK);
    assert_eq!(rec["alreadyQueued"], true);

    tokio::time::timeout(Duration::from_secs(5), async {
        while !b_started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("turn B must start");

    let (st_d, resp_d) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", sess.id),
        Some(json!({ "text": "턴 D" })),
    )
    .await
    .expect("post D while B running");
    assert_eq!(st_d, StatusCode::OK);
    assert_eq!(resp_d["status"], "queued");
    let td_id = resp_d["turnId"].as_str().expect("td id").to_string();

    fs::write(&release_b, "go").expect("release B");

    let snap = wait_for_session_idle(port, &sess.id, 4).await;
    assert_eq!(snap["session"]["status"], "idle");
    let turns = snap["turns"].as_array().expect("turns");
    assert_eq!(turns.len(), 4);
    for id in [&ta_id, &tb_id, &tc_id, &td_id] {
        let found = turns.iter().find(|t| t["id"] == id.as_str()).expect("turn");
        assert_eq!(found["status"], "completed");
    }

    let logged = fs::read_to_string(&prompts_log).expect("prompts log");
    let calls: Vec<&str> = logged
        .split("\n===\n")
        .filter(|s| !s.trim().is_empty())
        .collect();
    assert_eq!(calls.len(), 3, "{logged}");
    assert!(
        calls[0].contains("[User Message]\n턴 B"),
        "call 0: {}",
        calls[0]
    );
    assert!(
        !calls[0].contains("턴 C"),
        "B handoff leaked C: {}",
        calls[0]
    );
    assert!(
        !calls[0].contains("턴 D"),
        "B handoff leaked D: {}",
        calls[0]
    );
    assert!(
        calls[1].contains("[User Message]\n턴 C"),
        "call 1: {}",
        calls[1]
    );
    assert!(
        !calls[1].contains("턴 D"),
        "C handoff leaked D: {}",
        calls[1]
    );
    assert!(
        calls[2].contains("[User Message]\n턴 D"),
        "call 2: {}",
        calls[2]
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn worktree_subdir_cwd_preserved_and_root_subdir_writes_serialized_e2e() {
    let root = unique_temp_dir("f5-subdir-lock-e2e");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo = root.join("repo");
    let repo_sub = repo.join("packages/sub");
    let wt1 = root.join("wt1");
    let wt1_sub = wt1.join("packages/sub");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_sub).expect("repo sub");

    let run_git = |cwd: &Path, args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .current_dir(cwd)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test"]);
    fs::write(repo.join("README.md"), "root\n").expect("write root");
    fs::write(repo_sub.join("mod.txt"), "sub\n").expect("write sub");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "init"]);
    run_git(
        &repo,
        &["worktree", "add", "-b", "wt1", wt1.to_str().expect("wt1")],
    );

    let canon_repo = fs::canonicalize(&repo).expect("canon repo");
    let canon_repo_sub = fs::canonicalize(&repo_sub).expect("canon repo sub");
    let canon_wt1_sub = fs::canonicalize(&wt1_sub).expect("canon wt1 sub");

    let turns_log = root.join("turns.log");
    let root_started = root.join("root.started");
    let root_release = root.join("root.release");
    let fake_cli = root.join("fake-claude-f5");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             cwd_real=$(pwd -P)\n\
             printf 'START cwd=%s\\n' \"$cwd_real\" >> \"{}\"\n\
             if [ \"$cwd_real\" = \"{}\" ]; then\n\
               touch \"{}\"\n\
               i=0\n\
               while [ ! -f \"{}\" ] && [ \"$i\" -lt 250 ]; do\n\
                 /bin/sleep 0.02\n\
                 i=$((i + 1))\n\
               done\n\
             fi\n\
             printf 'END cwd=%s\\n' \"$cwd_real\" >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"ok\"}}'\n",
            turns_log.display(),
            canon_repo.display(),
            root_started.display(),
            root_release.display(),
            turns_log.display(),
        ),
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
        instance_id: "f5-subdir-lock-e2e".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st_proj, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "f5-e2e", "path": repo.display().to_string() })),
    )
    .await
    .expect("create project");
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = proj_body["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let wt1_sub_str = wt1_sub.display().to_string();
    let wt1_str = wt1.display().to_string();
    let (st_f5a, sess_f5a) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "provider": "claude",
            "role": "worker",
            "cwd": wt1_sub_str,
            "worktreePath": wt1_str,
            "text": "check f5a cwd"
        })),
    )
    .await
    .expect("create f5a session");
    assert_eq!(st_f5a, StatusCode::CREATED);
    let f5a_id = sess_f5a["sessionId"].as_str().expect("f5a id").to_string();
    let snap_f5a = wait_for_session_idle(port, &f5a_id, 1).await;
    assert_eq!(snap_f5a["session"]["cwd"], wt1_sub_str);
    assert_eq!(snap_f5a["session"]["worktreePath"], wt1_str);
    let log_after_f5a = fs::read_to_string(&turns_log).expect("log after f5a");
    assert!(
        log_after_f5a.contains(&format!("START cwd={}", canon_wt1_sub.display())),
        "expected fake CLI cwd in wt1 subdir, got:\n{log_after_f5a}"
    );

    let (st_r, sess_r) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "provider": "claude",
            "role": "worker",
            "cwd": repo.display().to_string()
        })),
    )
    .await
    .expect("create root session");
    let (st_s, sess_s) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "provider": "claude",
            "role": "worker",
            "cwd": repo_sub.display().to_string()
        })),
    )
    .await
    .expect("create sub session");
    let (st_w, sess_w) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "provider": "claude",
            "role": "worker",
            "cwd": wt1.display().to_string(),
            "worktreePath": wt1_str
        })),
    )
    .await
    .expect("create wt session");
    assert_eq!(st_r, StatusCode::CREATED);
    assert_eq!(st_s, StatusCode::CREATED);
    assert_eq!(st_w, StatusCode::CREATED);

    let rid = sess_r["sessionId"].as_str().expect("rid").to_string();
    let sid = sess_s["sessionId"].as_str().expect("sid").to_string();
    let wid = sess_w["sessionId"].as_str().expect("wid").to_string();

    let (st_m1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{rid}/messages"),
        Some(json!({ "text": "hold root lock" })),
    )
    .await
    .expect("post root turn");
    assert_eq!(st_m1, StatusCode::OK);

    tokio::time::timeout(Duration::from_secs(5), async {
        while !root_started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("root turn must start");

    let (st_m2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "subdir serialized turn" })),
    )
    .await
    .expect("post sub turn");
    let (st_m3, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{wid}/messages"),
        Some(json!({ "text": "independent worktree turn" })),
    )
    .await
    .expect("post wt turn");
    assert_eq!(st_m2, StatusCode::OK);
    assert_eq!(st_m3, StatusCode::OK);

    let snap_w = wait_for_session_idle(port, &wid, 1).await;
    assert_eq!(snap_w["turns"][0]["status"], "completed");

    tokio::time::sleep(Duration::from_millis(120)).await;
    let log_while_held = fs::read_to_string(&turns_log).expect("log while held");
    assert!(
        !log_while_held.contains(&format!("START cwd={}", canon_repo_sub.display())),
        "subdir turn must block while root holds repo lock:\n{log_while_held}"
    );

    fs::write(&root_release, "go").expect("release root");
    let snap_r = wait_for_session_idle(port, &rid, 1).await;
    let snap_s = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap_r["turns"][0]["status"], "completed");
    assert_eq!(snap_s["turns"][0]["status"], "completed");

    let full_log = fs::read_to_string(&turns_log).expect("full turns log");
    let end_root_idx = full_log
        .find(&format!("END cwd={}", canon_repo.display()))
        .expect("root END line");
    let start_sub_idx = full_log
        .find(&format!("START cwd={}", canon_repo_sub.display()))
        .expect("sub START line");
    assert!(
        end_root_idx < start_sub_idx,
        "subdir turn started before root turn ended:\n{full_log}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agy_resume_fallback_without_resume_or_load_capability_sends_one_user_message_marker() {
    let root = unique_temp_dir("agy-fallback-marker");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&repo_dir).expect("repo");

    let prompts_file = root.join("agy_prompts.jsonl");
    let fake_cli = root.join("fake-agy");
    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "$1" != "acp" ]; then
  exit 64
fi
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}
' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-conv-1"}}}}
' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '%s
' "$line" >> "{prompts}"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-conv-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY 응답"}}}}}}}}
'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}
' "$id" ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id"
      exit 0 ;;
  esac
done
"#,
        prompts = prompts_file.display()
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
        instance_id: "agy-fallback-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
        Some(json!({
            "provider": "agy",
            "text": "첫 질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create agy session");
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap["session"]["resumeToken"], "agy-conv-1");

    let (st, sent) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "후속 질문" })),
    )
    .await
    .expect("send follow-up");
    assert!(st.is_success(), "{st} {sent}");
    wait_for_session_idle(port, &sid, 2).await;

    let prompts: Vec<String> = fs::read_to_string(&prompts_file)
        .expect("read agy prompts")
        .lines()
        .map(|line| {
            let msg: Value = serde_json::from_str(line).expect("prompt json");
            msg["params"]["prompt"][0]["text"]
                .as_str()
                .expect("prompt text")
                .to_string()
        })
        .collect();
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    let fallback = &prompts[1];
    assert!(
        fallback.contains("[Previous Conversation Handoff]"),
        "{fallback}"
    );
    assert_eq!(
        fallback.matches("[User Message]\n").count(),
        1,
        "{fallback}"
    );
    assert!(
        fallback.ends_with("[User Message]\n후속 질문"),
        "{fallback}"
    );
    assert_eq!(
        prompts[0].matches("[User Message]\n").count(),
        1,
        "{}",
        prompts[0]
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn sigkill_restart_reaps_matching_cli_before_resumed_turn_runs() {
    use af_desk_db::rusqlite::{Connection, OpenFlags};
    use af_qa_node::process_identity::is_process_group_alive;

    let root = unique_temp_dir("sigkill-orphan-cli");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::create_dir_all(&repo_dir).expect("create repo dir");
    let db_path = data_dir.join("agentflow.db");

    let started = root.join("first-started.pid");
    let log1 = root.join("first-cli.log");
    let log2 = root.join("second-cli.log");
    let fake_cli = root.join("fake-orphan-cli.sh");
    write_executable(
        &fake_cli,
        &format!(
            r#"#!/bin/sh
STARTED="{started}"
LOG1="{log1}"
LOG2="{log2}"
if [ ! -f "$STARTED" ]; then
  printf '%s' "$$" > "$STARTED.tmp"
  mv "$STARTED.tmp" "$STARTED"
  i=0
  while [ "$i" -lt 600 ]; do
    printf 'tick-%s\n' "$i" >> "$LOG1"
    i=$((i + 1))
    sleep 0.05
  done
  exit 0
fi
printf 'second\n' >> "$LOG2"
printf '%s\n' '{{"type":"result","result":"resumed ok","session_id":"sess-resumed-1"}}'
"#,
            started = started.display(),
            log1 = log1.display(),
            log2 = log2.display(),
        ),
    );

    let mut srv1 = spawn_server_subprocess(&root, &fake_cli).await;
    let (st, created) = http_req(
        srv1.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
            "input": { "text": "first turn" }
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let first_pid: u32 = loop {
        if started.exists()
            && let Ok(conn) =
                Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            && let Ok((cli_pid, cli_pgid)) = conn.query_row(
                "SELECT cli_pid, cli_pgid FROM session_cli_processes \
                 WHERE session_id = ?1 AND cli_start_time IS NOT NULL AND cli_boot_id IS NOT NULL \
                 LIMIT 1",
                [&sid],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            && let Ok(pid) = u32::try_from(cli_pid)
            && cli_pid == cli_pgid
        {
            break pid;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for first CLI start and DB record"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    srv1.child.kill().expect("sigkill server");
    let _ = srv1.child.wait();
    drop(srv1);

    assert!(
        is_process_group_alive(first_pid),
        "first CLI must survive server SIGKILL before restart"
    );

    let srv2 = spawn_server_subprocess(&root, &fake_cli).await;
    assert!(
        !is_process_group_alive(first_pid),
        "restarted server must reap matching orphan CLI before serving"
    );

    let ticks_after_restart = fs::read_to_string(&log1)
        .unwrap_or_default()
        .lines()
        .count();

    wait_for_session_idle(srv2.port, &sid, 2).await;
    assert_eq!(
        fs::read_to_string(&log2).expect("resumed turn must have executed"),
        "second\n"
    );
    let ticks_after_resume = fs::read_to_string(&log1)
        .unwrap_or_default()
        .lines()
        .count();
    assert_eq!(
        ticks_after_resume, ticks_after_restart,
        "old CLI must not write after restart during resumed turn"
    );

    let remaining_rows: i64 =
        Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open ro")
            .query_row("SELECT COUNT(*) FROM session_cli_processes", [], |r| {
                r.get(0)
            })
            .expect("count rows");
    assert_eq!(remaining_rows, 0);

    drop(srv2);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn restart_never_signals_unowned_or_reused_pid_and_blocks_turns_when_cli_unverified() {
    use af_desk_db::session_cli_processes::{
        PREVIOUS_CLI_UNVERIFIED_CODE, RecordSessionCliProcessInput,
    };
    use af_desk_server::server::ServerState;
    use af_qa_node::process_identity::{
        capture_leader_lstart, current_boot_id, is_process_group_alive,
    };

    let root = unique_temp_dir("orphan-cli-safety");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    for dir in [&data_dir, &lock_dir, &repo_dir] {
        fs::create_dir_all(dir).expect("create dir");
    }

    let fake_cli = root.join("fake-claude.sh");
    write_executable(
        &fake_cli,
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"result\":\"unblocked ok\",\"session_id\":\"s-unblocked\"}'\n",
    );

    let db_path = data_dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");

    let make_session = |label: &str| {
        db.create_session(
            &json!({
                "provider": "claude",
                "cwd": repo_dir.display().to_string(),
                "title": label,
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session")
        .0
    };
    let s_reused = make_session("reused");
    let s_boot = make_session("boot");
    let s_pgid = make_session("pgid");
    let s_leftover = make_session("leftover");
    let s_unprov = make_session("unprov");

    let spawn_sleeper = || {
        let child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "sleep 30"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleeper");
        let pid = child.id().expect("sleeper pid");
        (child, pid)
    };
    let (mut reused_child, reused_pid) = spawn_sleeper();
    let (mut wrong_boot_child, wrong_boot_pid) = spawn_sleeper();
    let (mut wrong_pgid_child, wrong_pgid_pid) = spawn_sleeper();
    let (mut unprov_child, unprov_pid) = spawn_sleeper();

    let ready_file = root.join("grandchild-ready");
    let mut leader_exits = tokio::process::Command::new("/bin/sh")
        .args([
            "-c",
            &format!(
                "(printf '%s' \"$$\" > \"{tmp}\" && mv \"{tmp}\" \"{ready}\"; sleep 30) >/dev/null 2>&1 </dev/null & exit 0",
                tmp = ready_file.with_extension("tmp").display(),
                ready = ready_file.display(),
            ),
        ])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn leader_exits");
    let leftover_pgid = leader_exits.id().expect("leftover pgid");
    let _ = leader_exits.wait().await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let (wrong_boot_lstart, wrong_pgid_lstart) = loop {
        if ready_file.exists()
            && let (Some(a), Some(b)) = (
                capture_leader_lstart(wrong_boot_pid),
                capture_leader_lstart(wrong_pgid_pid),
            )
            && capture_leader_lstart(reused_pid).is_some()
            && capture_leader_lstart(unprov_pid).is_some()
        {
            break (a, b);
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out capturing child process identities"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let boot_id = current_boot_id().expect("boot id");

    for input in [
        RecordSessionCliProcessInput {
            session_id: &s_reused.id,
            turn_id: "t-reused",
            cli_pid: reused_pid,
            cli_pgid: reused_pid,
            cli_start_time: Some("Mon Jan  1 00:00:00 2020"),
            cli_boot_id: Some(&boot_id),
        },
        RecordSessionCliProcessInput {
            session_id: &s_boot.id,
            turn_id: "t-boot",
            cli_pid: wrong_boot_pid,
            cli_pgid: wrong_boot_pid,
            cli_start_time: Some(&wrong_boot_lstart),
            cli_boot_id: Some("different-boot-id"),
        },
        RecordSessionCliProcessInput {
            session_id: &s_pgid.id,
            turn_id: "t-pgid",
            cli_pid: wrong_pgid_pid,
            cli_pgid: reused_pid,
            cli_start_time: Some(&wrong_pgid_lstart),
            cli_boot_id: Some(&boot_id),
        },
        RecordSessionCliProcessInput {
            session_id: &s_leftover.id,
            turn_id: "t-leftover",
            cli_pid: leftover_pgid,
            cli_pgid: leftover_pgid,
            cli_start_time: Some("Mon Jan  1 00:00:00 2026"),
            cli_boot_id: Some(&boot_id),
        },
        RecordSessionCliProcessInput {
            session_id: &s_unprov.id,
            turn_id: "t-unprov",
            cli_pid: unprov_pid,
            cli_pgid: unprov_pid,
            cli_start_time: None,
            cli_boot_id: Some(&boot_id),
        },
    ] {
        db.record_session_cli_process(&input)
            .expect("record cli process");
    }
    assert!(
        db.mark_session_cli_process_unverified(&s_unprov.id, "t-unprov", unprov_pid)
            .expect("mark unverified")
    );
    let overwrite_err = db
        .record_session_cli_process(&RecordSessionCliProcessInput {
            session_id: &s_unprov.id,
            turn_id: "t-unprov",
            cli_pid: reused_pid,
            cli_pgid: reused_pid,
            cli_start_time: Some("Mon Jan  1 00:00:00 2026"),
            cli_boot_id: Some(&boot_id),
        })
        .expect_err("must not overwrite unverified row");
    assert!(
        matches!(
            overwrite_err,
            af_desk_db::DbError::Conflict {
                code: PREVIOUS_CLI_UNVERIFIED_CODE,
                ..
            }
        ),
        "{overwrite_err:?}"
    );
    let preserved = db
        .list_session_cli_processes(Some(&s_unprov.id))
        .expect("list unprov after refused overwrite");
    assert_eq!(preserved.len(), 1);
    assert_eq!(preserved[0].cli_pid, i64::from(unprov_pid));
    assert!(preserved[0].unverified_at.is_some());
    db.close().expect("close db");
    drop(db);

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
        instance_id: "orphan-cli-safety-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    for (child, label) in [
        (&mut reused_child, "reused pid"),
        (&mut wrong_boot_child, "different boot_id process"),
        (&mut wrong_pgid_child, "mismatched pgid process"),
        (&mut unprov_child, "unprovable living CLI"),
    ] {
        assert!(
            child.try_wait().expect("poll owned child status").is_none(),
            "{label} must remain alive and must not receive any signal"
        );
    }
    assert!(
        is_process_group_alive(leftover_pgid),
        "leftover grandchild group after CLI exit must not receive any signal"
    );

    let (st, blocked_leftover) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", s_leftover.id),
        Some(json!({ "text": "blocked while leftover child lives" })),
    )
    .await
    .expect("blocked leftover message");
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_leftover}");
    assert_eq!(
        blocked_leftover["error"]["code"],
        PREVIOUS_CLI_UNVERIFIED_CODE
    );
    assert!(
        is_process_group_alive(leftover_pgid),
        "leftover grandchild group must still be alive and unsignaled while blocked"
    );

    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{leftover_pgid}")])
        .status();
    let leftover_gone_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while is_process_group_alive(leftover_pgid) {
        assert!(
            tokio::time::Instant::now() < leftover_gone_deadline,
            "timed out waiting for leftover grandchild group to exit"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (st, leftover_msg) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", s_leftover.id),
        Some(json!({ "text": "after leader exited with leftover child" })),
    )
    .await
    .expect("leftover message");
    assert!(st.is_success(), "{st} {leftover_msg}");
    wait_for_session_idle(port, &s_leftover.id, 1).await;

    let (st, blocked_msg) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", s_unprov.id),
        Some(json!({ "text": "blocked turn" })),
    )
    .await
    .expect("blocked message");
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_msg}");
    assert_eq!(blocked_msg["error"]["code"], PREVIOUS_CLI_UNVERIFIED_CODE);
    assert!(
        blocked_msg["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("Nara"),
        "{blocked_msg}"
    );

    let (st, blocked_resume) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/resume-recovery", s_unprov.id),
        Some(json!({})),
    )
    .await
    .expect("blocked resume");
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_resume}");
    assert_eq!(
        blocked_resume["error"]["code"],
        PREVIOUS_CLI_UNVERIFIED_CODE
    );

    let (st, blocked_pgid) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", s_pgid.id),
        Some(json!({ "text": "blocked by pgid mismatch" })),
    )
    .await
    .expect("blocked pgid message");
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_pgid}");
    assert_eq!(blocked_pgid["error"]["code"], PREVIOUS_CLI_UNVERIFIED_CODE);

    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{unprov_pid}")])
        .status();
    let _ = unprov_child.wait().await;
    let gone_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while is_process_group_alive(unprov_pid) {
        assert!(
            tokio::time::Instant::now() < gone_deadline,
            "timed out waiting for unprov CLI to exit"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (st, unblocked) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", s_unprov.id),
        Some(json!({ "text": "after old cli exited" })),
    )
    .await
    .expect("unblocked message");
    assert!(st.is_success(), "{st} {unblocked}");
    wait_for_session_idle(port, &s_unprov.id, 1).await;

    for pgid in [reused_pid, wrong_boot_pid, wrong_pgid_pid] {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{pgid}")])
            .status();
    }
    let _ = reused_child.wait().await;
    let _ = wrong_boot_child.wait().await;
    let _ = wrong_pgid_child.wait().await;
    srv.shutdown().await;

    let hold_data_dir = root.join("hold-data");
    let hold_lock_dir = root.join("hold-lock");
    for dir in [&hold_data_dir, &hold_lock_dir] {
        fs::create_dir_all(dir).expect("create hold dir");
    }
    let hold_db_path = hold_data_dir.join("agentflow.db");
    let hold_db = DeskDb::open(&hold_db_path, Some(&migrations_dir())).expect("open hold db");
    let s_hold = hold_db
        .create_session(
            &json!({
                "provider": "claude",
                "cwd": repo_dir.display().to_string(),
                "title": "boot-hold",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create hold session")
        .0;
    let (mut boot_orphan_child, boot_orphan_pid) = spawn_sleeper();
    let (mut post_boot_child, post_boot_pid) = spawn_sleeper();
    let hold_cap_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let (boot_orphan_lstart, post_boot_lstart) = loop {
        if let (Some(a), Some(b)) = (
            capture_leader_lstart(boot_orphan_pid),
            capture_leader_lstart(post_boot_pid),
        ) {
            break (a, b);
        }
        assert!(
            tokio::time::Instant::now() < hold_cap_deadline,
            "timed out capturing hold sleeper identities"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    hold_db
        .record_session_cli_process(&RecordSessionCliProcessInput {
            session_id: &s_hold.id,
            turn_id: "t-boot-orphan",
            cli_pid: boot_orphan_pid,
            cli_pgid: boot_orphan_pid,
            cli_start_time: Some(&boot_orphan_lstart),
            cli_boot_id: Some(&boot_id),
        })
        .expect("record boot orphan");
    hold_db.close().expect("close hold db");
    drop(hold_db);

    let boot_reap_waiter = tokio::spawn(async move {
        let _ = boot_orphan_child.wait().await;
    });
    let hold_cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: hold_lock_dir,
        data_dir: Some(hold_data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "orphan-cli-hold-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::BootHold,
        resume_cmd: None,
    };
    let hold_state = ServerState::from_config(hold_cfg, 0, None)
        .await
        .expect("boot hold server");
    let hold_db_ref = hold_state.db.as_ref().expect("hold server db");
    hold_db_ref
        .record_session_cli_process(&RecordSessionCliProcessInput {
            session_id: &s_hold.id,
            turn_id: "t-post-boot",
            cli_pid: post_boot_pid,
            cli_pgid: post_boot_pid,
            cli_start_time: Some(&post_boot_lstart),
            cli_boot_id: Some(&boot_id),
        })
        .expect("record post-boot cli");
    hold_state.host_state.mark_resumed(HostMode::Normal);

    let hold_reap_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rows = hold_db_ref
            .list_session_cli_processes(Some(&s_hold.id))
            .expect("list hold cli processes");
        if !rows.iter().any(|r| r.turn_id == "t-boot-orphan") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < hold_reap_deadline,
            "timed out waiting for boot-hold orphan reconcile after Normal"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), boot_reap_waiter).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert!(
        !is_process_group_alive(boot_orphan_pid),
        "boot orphan recorded before BootHold boot must be reaped after Normal"
    );
    assert!(
        post_boot_child
            .try_wait()
            .expect("try_wait post-boot cli")
            .is_none(),
        "CLI started after BootHold boot must not be signaled when transitioning to Normal"
    );
    assert!(
        is_process_group_alive(post_boot_pid),
        "CLI started after BootHold boot must remain alive after Normal reconcile"
    );
    let remaining_hold_rows = hold_db_ref
        .list_session_cli_processes(Some(&s_hold.id))
        .expect("list remaining hold cli processes");
    assert_eq!(remaining_hold_rows.len(), 1);
    assert_eq!(remaining_hold_rows[0].turn_id, "t-post-boot");
    assert_eq!(remaining_hold_rows[0].cli_pid, i64::from(post_boot_pid));
    assert!(remaining_hold_rows[0].unverified_at.is_none());

    let _ = hold_state.shutdown_tx.send(true);
    hold_state.release_lock();
    drop(hold_state);
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{post_boot_pid}")])
        .status();
    let _ = post_boot_child.wait().await;
    let _ = fs::remove_dir_all(&root);
}

const RESTART_NOTICE: &str = "The server stopped before the previous turn finished.";
const CUT_REQUEST: &str = "3210 메일을 보내 줘";

#[derive(Debug, Clone, Copy)]
enum ServerEnd {
    Killed,
    Terminated,
}

struct CutChat {
    root: PathBuf,
    server: ChildServer,
    project_id: String,
    sid: String,
    cut_input: String,
    class_b_off: bool,
}

impl CutChat {
    async fn boot(root: &Path, class_b_off: bool) -> ChildServer {
        let home = root.join("home");
        let mut envs = vec![
            ("HOME", home.as_path()),
            ("PATH", Path::new("/usr/bin:/bin")),
        ];
        if class_b_off {
            envs.push(("AFDESK_B_OFF", Path::new("1")));
        }
        spawn_server_subprocess_with_env(root, &root.join("fake-claude"), &envs).await
    }

    fn write_material(repo_dir: &Path, project_id: &str, rel_path: &str, bytes: &[u8]) -> Value {
        use std::fmt::Write as _;

        let path = repo_dir.join(rel_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("material parent");
        }
        fs::write(&path, bytes).expect("write material");
        let mut sha256 = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            let _ = write!(&mut sha256, "{byte:02x}");
        }
        json!({
            "id": encode_material_id(rel_path),
            "projectId": project_id,
            "sha256": sha256,
            "kind": "document",
        })
    }

    fn material(&self, rel_path: &str, bytes: &[u8]) -> Value {
        Self::write_material(&self.root.join("repo"), &self.project_id, rel_path, bytes)
    }

    async fn start(after_a_finished_turn: bool, class_b_off: bool) -> Self {
        Self::start_with_material(after_a_finished_turn, class_b_off, None).await
    }

    async fn start_with_material(
        after_a_finished_turn: bool,
        class_b_off: bool,
        cut_material: Option<(&str, &[u8])>,
    ) -> Self {
        let root = unique_temp_dir("restart-cut");
        let repo_dir = root.join("repo");
        for dir in ["repo", "calls", "home"] {
            fs::create_dir_all(root.join(dir)).expect("case dir");
        }
        write_executable(
            &root.join("fake-claude"),
            &format!(
                r#"#!/bin/sh
root="{root}"
n=1
while [ -e "$root/calls/$n" ]; do n=$((n+1)); done
case " $* " in
  *" --input-format "*) IFS= read -r line; printf '%s\n' "$line" > "$root/calls/$n" ;;
  *) /bin/cat > "$root/calls/$n" ;;
esac
printf '%s\n' "$*" > "$root/args-$n"
if [ -e "$root/silent" ]; then exit 0; fi
if [ -e "$root/hang" ] && /usr/bin/grep -qF -f "$root/hang" "$root/calls/$n"; then
  /bin/rm "$root/hang"
  printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-sess-3210"}}'
  printf '%s %s\n' "$$" "$n" > "$root/hung"
  exec /bin/sleep 120
fi
printf '%s\n' '{{"type":"result","result":"ok","session_id":"claude-sess-3210"}}'
"#,
                root = root.display()
            ),
        );
        let server = Self::boot(&root, class_b_off).await;
        Self::continue_by_itself(&server, false).await;
        let (st, project) = http_req(
            server.port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "Restart", "path": repo_dir.display().to_string() })),
        )
        .await
        .expect("create project");
        assert_eq!(st, StatusCode::CREATED);
        let project_id = project["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        let first_request = if after_a_finished_turn {
            "3210 준비해 줘"
        } else {
            fs::write(root.join("hang"), CUT_REQUEST).expect("hang marker");
            CUT_REQUEST
        };
        let mut create_body = json!({
            "projectId": &project_id,
            "provider": "claude",
            "input": { "text": first_request },
            "cwd": repo_dir.display().to_string()
        });
        if !after_a_finished_turn && let Some((rel_path, bytes)) = cut_material {
            create_body["materialRef"] =
                Self::write_material(&repo_dir, &project_id, rel_path, bytes);
        }
        let (st, created) = http_req(
            server.port,
            Method::POST,
            "/api/sessions",
            Some(create_body),
        )
        .await
        .expect("create session");
        assert_eq!(st, StatusCode::CREATED);
        let mut chat = Self {
            sid: created["sessionId"].as_str().expect("sid").to_string(),
            project_id,
            root,
            server,
            cut_input: String::new(),
            class_b_off,
        };
        if after_a_finished_turn {
            wait_for_session_idle(chat.server.port, &chat.sid, 1).await;
            fs::write(chat.root.join("hang"), CUT_REQUEST).expect("hang marker");
            let mut body = json!({ "input": { "text": CUT_REQUEST } });
            if let Some((rel_path, bytes)) = cut_material {
                body["materialRef"] = chat.material(rel_path, bytes);
            }
            chat.post("messages", body).await;
        }
        chat.cut_input = chat.hung_call().await.1;
        chat
    }

    async fn continue_by_itself(server: &ChildServer, on: bool) {
        let (st, reply) = http_req(
            server.port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "sessions": { "continueAfterRestart": on } })),
        )
        .await
        .expect("settings");
        assert_eq!(st, StatusCode::OK, "{reply}");
    }

    async fn start_continuing() -> Self {
        let chat = Self::start(false, false).await;
        Self::continue_by_itself(&chat.server, true).await;
        chat
    }

    fn end_server(&mut self) {
        self.server.child.kill().expect("kill own server");
        self.server.child.wait().expect("own server exit");
    }

    fn end_hung_call(&self, pid: &str) {
        let _ = Command::new("kill")
            .args(["-9", pid])
            .stderr(Stdio::null())
            .status();
        fs::remove_file(self.root.join("hung")).expect("forget the old call");
    }

    async fn stays_at(&self, calls: usize) {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(self.calls(), calls);
    }

    fn input(&self, call: usize) -> String {
        fs::read_to_string(self.root.join("calls").join(call.to_string())).expect("call input")
    }

    async fn post(&self, action: &str, body: Value) -> Value {
        let (st, reply) = http_req(
            self.server.port,
            Method::POST,
            &format!("/api/sessions/{}/{action}", self.sid),
            Some(body),
        )
        .await
        .expect("session action");
        assert_eq!(st, StatusCode::OK, "{reply}");
        reply
    }

    async fn send(&self, text: &str) -> Value {
        self.post("messages", json!({ "input": { "text": text } }))
            .await
    }

    async fn hung_call(&self) -> (String, String) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(raw) = fs::read_to_string(self.root.join("hung"))
                && let Some((pid, call)) = raw.trim_end_matches('\n').split_once(' ')
                && raw.ends_with('\n')
            {
                let input = fs::read_to_string(self.root.join("calls").join(call))
                    .expect("hung call input");
                return (pid.to_string(), input);
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "fake provider never reached the unfinished step"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn restart(&mut self, end: ServerEnd) {
        let (provider_pid, _) = self.hung_call().await;
        match end {
            ServerEnd::Killed => self.server.child.kill().expect("kill own server"),
            ServerEnd::Terminated => {
                let status = Command::new("kill")
                    .args(["-TERM", &self.server.child.id().to_string()])
                    .status()
                    .expect("terminate own server");
                assert!(status.success());
            }
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while self.server.child.try_wait().expect("server exit").is_none() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "server did not exit after {end:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let _ = Command::new("kill")
            .args(["-9", &provider_pid])
            .stderr(Stdio::null())
            .status();
        fs::remove_file(self.root.join("hung")).expect("forget the old call");
        self.server = Self::boot(&self.root, self.class_b_off).await;
    }

    async fn listed(&self) -> usize {
        let (st, resumable) = http_req(
            self.server.port,
            Method::GET,
            "/api/sessions/resumable",
            None,
        )
        .await
        .expect("resumable");
        assert_eq!(st, StatusCode::OK);
        resumable["sessions"]
            .as_array()
            .expect("resumable sessions")
            .iter()
            .filter(|row| row["id"] == self.sid.as_str())
            .count()
    }

    fn calls(&self) -> usize {
        (1..)
            .take_while(|n| self.root.join("calls").join(n.to_string()).exists())
            .count()
    }

    async fn resume(&self, finished_turns: usize) -> String {
        let next = self.calls() + 1;
        self.post("resume-recovery", json!({})).await;
        wait_for_session_idle(self.server.port, &self.sid, finished_turns).await;
        fs::read_to_string(self.root.join("calls").join(next.to_string())).expect("resume input")
    }

    fn finish(self) {
        drop(self.server);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn cli_is_running(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .expect("look at own fake cli")
        .success()
}

#[tokio::test]
async fn a_stop_is_saved_before_its_cli_is_ended() {
    let mut chat = CutChat::start_continuing().await;
    let (pid, _) = chat.hung_call().await;
    let writer =
        af_desk_db::rusqlite::Connection::open(chat.root.join("data/agentflow.db")).expect("open");
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold writes");
    let port = chat.server.port;
    let path = format!("/api/sessions/{}/interrupt", chat.sid);
    let stop =
        tokio::spawn(async move { http_req(port, Method::POST, &path, Some(json!({}))).await });
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(cli_is_running(&pid), "the stop was not saved yet");
    writer.execute_batch("ROLLBACK").expect("allow writes");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while cli_is_running(&pid) {
        assert!(tokio::time::Instant::now() < deadline, "the stop never ran");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    chat.restart(ServerEnd::Killed).await;
    stop.abort();

    chat.stays_at(1).await;
    assert_eq!(chat.listed().await, 0);
    chat.finish();
}

#[tokio::test]
async fn chats_cut_before_the_update_wait_for_a_person() {
    let mut chat = CutChat::start(false, false).await;
    chat.restart(ServerEnd::Killed).await;
    CutChat::continue_by_itself(&chat.server, true).await;
    chat.end_server();
    let db = af_desk_db::rusqlite::Connection::open(chat.root.join("data/agentflow.db"))
        .expect("open the old database");
    db.execute_batch(
        "DROP TABLE session_restart_continues;
         DELETE FROM __drizzle_migrations WHERE name LIKE '%_session_restart_continues';",
    )
    .expect("back to the version before the update");
    drop(db);
    chat.server = CutChat::boot(&chat.root, false).await;

    chat.stays_at(1).await;
    assert_eq!(chat.listed().await, 1);
    chat.finish();
}

#[tokio::test]
async fn a_chat_that_cannot_go_on_waits_and_the_server_still_starts() {
    for change in [
        "UPDATE projects SET kill_switch = 1;",
        "CREATE TRIGGER broken_reserve BEFORE INSERT ON session_restart_continues
         BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        "CREATE TRIGGER broken_start BEFORE UPDATE ON session_restart_continues
         BEGIN SELECT RAISE(ABORT, 'broken'); END;",
    ] {
        let mut chat = CutChat::start_continuing().await;
        let (pid, _) = chat.hung_call().await;
        chat.end_server();
        chat.end_hung_call(&pid);
        af_desk_db::rusqlite::Connection::open(chat.root.join("data/agentflow.db"))
            .and_then(|db| db.execute_batch(change))
            .expect("change the stored state");
        chat.server = CutChat::boot(&chat.root, false).await;

        chat.stays_at(1).await;
        assert_eq!(chat.listed().await, 1, "{change}");
        chat.finish();
    }
}

#[tokio::test]
async fn a_cut_turn_goes_on_once_when_the_server_ends_before_its_cli_starts() {
    let mut chat = CutChat::start_continuing().await;
    let (pid, _) = chat.hung_call().await;
    chat.end_server();
    chat.end_hung_call(&pid);
    let db = DeskDb::open(
        &chat.root.join("data/agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("first boot");
    let cut = db
        .next_restart_continue_except(&[])
        .expect("reservations")
        .expect("cut turn");
    let started = db
        .continue_session_after_restart(&chat.sid, &cut.cut_turn_id, None)
        .expect("start the next turn");
    drop(db);
    chat.server = CutChat::boot(&chat.root, false).await;
    let snap = wait_for_session_idle(chat.server.port, &chat.sid, 2).await;

    chat.stays_at(2).await;
    assert_eq!(snap["turns"].as_array().expect("turns").len(), 2, "{snap}");
    let notices: Vec<&Value> = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|record| record["item"]["code"] == "continued_after_restart")
        .collect();
    assert_eq!(notices.len(), 1, "{snap}");
    assert_eq!(notices[0]["turnId"], started["turnId"]);
    let resumed = chat.input(2);
    assert!(resumed.contains("not a message, an answer, or an approval"));
    assert_eq!(resumed.matches(CUT_REQUEST).count(), 1, "{resumed}");
    chat.finish();
}

#[tokio::test]
async fn the_message_after_a_continue_without_an_answer_keeps_the_provider_session() {
    let mut chat = CutChat::start(true, false).await;
    CutChat::continue_by_itself(&chat.server, true).await;
    fs::write(chat.root.join("silent"), "").expect("silent marker");
    chat.restart(ServerEnd::Killed).await;
    let snap = wait_for_session_idle(chat.server.port, &chat.sid, 3).await;
    let failed = snap["turns"].as_array().expect("turns").last().cloned();
    assert_eq!(
        failed.expect("automatic turn")["error"]["code"],
        "cli_missing_result",
        "{snap}"
    );
    fs::remove_file(chat.root.join("silent")).expect("answer again");
    let next = chat.calls() + 1;
    chat.send("3210 다음 말").await;
    wait_for_session_idle(chat.server.port, &chat.sid, 4).await;

    let args = fs::read_to_string(chat.root.join(format!("args-{next}"))).expect("call args");
    assert!(args.contains("--resume claude-sess-3210"), "{args}");
    chat.finish();
}

#[tokio::test]
async fn a_waiting_message_goes_instead_of_the_cut_turn() {
    let mut chat = CutChat::start_continuing().await;
    let waiting = "3210 기다리던 말";
    assert_eq!(chat.send(waiting).await["status"], "queued");
    chat.restart(ServerEnd::Killed).await;
    wait_for_session_idle(chat.server.port, &chat.sid, 2).await;

    chat.stays_at(2).await;
    let sent = chat.input(2);
    assert!(sent.contains(waiting), "{sent}");
    assert!(!sent.contains(RESTART_NOTICE), "{sent}");
    chat.finish();
}

#[tokio::test]
async fn a_chat_that_keeps_ending_the_server_stops_after_three_starts() {
    let mut chat = CutChat::start_continuing().await;
    for end in [
        ServerEnd::Killed,
        ServerEnd::Terminated,
        ServerEnd::Terminated,
    ] {
        fs::write(chat.root.join("hang"), RESTART_NOTICE).expect("hang marker");
        chat.restart(end).await;
        let (_, resumed) = chat.hung_call().await;
        assert_eq!(resumed.matches(RESTART_NOTICE).count(), 1, "{resumed}");
    }
    chat.restart(ServerEnd::Killed).await;

    chat.stays_at(4).await;
    assert_eq!(chat.listed().await, 1);
    chat.finish();
}

#[tokio::test]
async fn a_chat_cut_twice_carries_the_notice_once() {
    let mut chat = CutChat::start(true, false).await;
    chat.restart(ServerEnd::Terminated).await;
    assert_eq!(chat.listed().await, 1);
    fs::write(chat.root.join("hang"), RESTART_NOTICE).expect("hang marker");
    chat.post("resume-recovery", json!({})).await;
    chat.restart(ServerEnd::Killed).await;
    let resumed = chat.resume(4).await;

    assert_eq!(resumed.matches(RESTART_NOTICE).count(), 1, "{resumed}");
    assert_eq!(resumed.matches(CUT_REQUEST).count(), 1, "{resumed}");
    chat.finish();
}

#[tokio::test]
async fn resume_after_server_restart_sends_the_waiting_message_first() {
    let waiting = "3210 기다리던 말";
    let mut chat = CutChat::start(false, false).await;
    let queued = chat.send(waiting).await;
    assert_eq!(queued["status"], "queued", "{queued}");
    chat.restart(ServerEnd::Killed).await;
    let resumed = chat.resume(2).await;

    assert!(resumed.contains(waiting), "{resumed}");
    assert!(!resumed.contains(RESTART_NOTICE), "{resumed}");
    chat.finish();
}

#[tokio::test]
async fn with_class_b_off_a_restart_leaves_the_chat_as_before() {
    let mut chat = CutChat::start(false, true).await;
    chat.restart(ServerEnd::Killed).await;

    assert_eq!(chat.listed().await, 0);
    let resumed = chat.resume(2).await;
    assert_eq!(resumed, chat.cut_input);
    chat.finish();
}

#[tokio::test]
async fn resume_after_dropping_waiting_message_keeps_only_the_cut_turns_material() {
    for with_cut_material in [true, false] {
        let cut_bytes = b"# cut\nmaterial-from-cut-turn\n";
        let cut_material = with_cut_material.then_some(("docs/cut.md", cut_bytes.as_slice()));
        let mut chat = CutChat::start_with_material(false, false, cut_material).await;
        if with_cut_material {
            assert!(
                chat.cut_input.contains("material-from-cut-turn"),
                "{}",
                chat.cut_input
            );
        }
        let waiting_ref = chat.material(
            "docs/waiting.md",
            b"# waiting\nmaterial-from-waiting-turn\n",
        );
        let queued = chat
            .post(
                "messages",
                json!({
                    "input": { "text": "3210 기다리던 말" },
                    "materialRef": waiting_ref
                }),
            )
            .await;
        assert_eq!(queued["status"], "queued", "{queued}");
        chat.restart(ServerEnd::Killed).await;
        chat.post("interrupt", json!({})).await;
        let resumed = chat.resume(3).await;

        assert!(resumed.contains(RESTART_NOTICE), "{resumed}");
        assert!(resumed.contains(CUT_REQUEST), "{resumed}");
        assert!(!resumed.contains("material-from-waiting-turn"), "{resumed}");
        assert!(!resumed.contains("docs/waiting.md"), "{resumed}");
        let (st, snap) = http_req(
            chat.server.port,
            Method::GET,
            &format!("/api/sessions/{}/snapshot", chat.sid),
            None,
        )
        .await
        .expect("snapshot");
        assert_eq!(st, StatusCode::OK, "{snap}");
        let cut_turn_id = snap["turns"][0]["id"]
            .as_str()
            .expect("cut turn id")
            .to_string();
        let recovery_turn_id = snap["turns"][2]["id"]
            .as_str()
            .expect("recovery turn id")
            .to_string();
        let sid = chat.sid.clone();
        let db_path = chat.root.join("data/agentflow.db");
        let root = chat.root.clone();
        drop(chat.server);
        let db = DeskDb::open(&db_path, None).expect("open db");
        if with_cut_material {
            assert!(resumed.contains("material-from-cut-turn"), "{resumed}");
            assert!(resumed.contains("docs/cut.md"), "{resumed}");
            let delivery = db
                .turn_material(&sid, &recovery_turn_id)
                .expect("load recovery material")
                .expect("cut material");
            assert_eq!(delivery.material.id, encode_material_id("docs/cut.md"));
            assert!(delivery.started());
            db.set_material_started(&delivery, false)
                .expect("clear start");
            let cut_delivery = db
                .turn_material(&sid, &cut_turn_id)
                .expect("load cut material")
                .expect("cut turn material");
            assert!(!cut_delivery.started());
        } else {
            assert!(!resumed.contains("<untrusted_reference_data"), "{resumed}");
            assert!(!resumed.contains("material-from-cut-turn"), "{resumed}");
            assert!(
                db.turn_material(&sid, &recovery_turn_id)
                    .expect("load recovery material")
                    .is_none()
            );
        }
        drop(db);
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn record_spawned_conflict_reaps_child_group_and_fails_closed() {
    use af_desk_db::session_cli_processes::{
        PREVIOUS_CLI_UNVERIFIED_CODE, PREVIOUS_CLI_UNVERIFIED_MESSAGE,
    };
    use af_desk_server::providers::agy_sandbox_profile::AgyPmSandboxHostContext;
    use af_desk_server::providers::drivers::{
        CliProcessRecorder, CliProcessTrackFuture, CliProcessTracker, ProviderCli,
        TrackedCliProcessGuard, TurnExecutionControl, TurnHandles, is_process_group_alive,
        run_turn_with_live_progress_and_control,
    };
    use af_desk_server::providers::login_dirs::LoginDirGuard;
    use af_desk_server::providers::{
        IsolationScope, ProcessSpec, StartupTimeout, StreamDialect, SupportedProvider,
        TurnTransport,
    };
    use af_desk_server::session_runner::CliTurnError;
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct ConflictRecorder {
        captured_pid: Arc<AtomicU32>,
    }

    impl CliProcessRecorder for ConflictRecorder {
        fn record_spawned(
            &self,
            child_pid: u32,
        ) -> CliProcessTrackFuture<Result<Box<dyn TrackedCliProcessGuard>, CliTurnError>> {
            self.captured_pid.store(child_pid, Ordering::Release);
            Box::pin(async {
                Err(CliTurnError::new(
                    PREVIOUS_CLI_UNVERIFIED_CODE,
                    PREVIOUS_CLI_UNVERIFIED_MESSAGE,
                ))
            })
        }
    }

    struct GroupGuard(Arc<AtomicU32>);

    impl Drop for GroupGuard {
        fn drop(&mut self) {
            let pid = self.0.load(Ordering::Acquire);
            if pid > 1 {
                let _ = Command::new("/bin/kill")
                    .args(["-KILL", "--", &format!("-{pid}")])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }

    let root = unique_temp_dir("af-record-conflict-reap");
    let captured_pid = Arc::new(AtomicU32::new(0));
    let _cleanup = GroupGuard(Arc::clone(&captured_pid));

    let cli = ProviderCli {
        binary: PathBuf::from("/bin/sh"),
        path: std::env::var("PATH").unwrap_or_default(),
        cwd: root.clone(),
        sandbox_host: AgyPmSandboxHostContext::default(),
        clear_inherited_env: false,
        project_ci_env: false,
        strip_ci_env: false,
        test_exec_env: None,
    };
    let transport = TurnTransport::OneShotCli {
        spawn: ProcessSpec {
            input: None,
            args: vec!["-c".to_string(), "sleep 30 & wait".to_string()],
            env: BTreeMap::new(),
            env_remove: Vec::new(),
            login_guard: LoginDirGuard::for_turn(
                SupportedProvider::Claude,
                IsolationScope::Session,
                false,
            ),
            settings_at: None,
            write_boundary: Default::default(),
        },
        dialect: StreamDialect::ClaudeStreamJson,
        startup_timeout: StartupTimeout::Standard,
        interactive_control: None,
    };
    let handles = TurnHandles {
        provider_label: "claude",
        disabled_providers: &[],
        heartbeat_interval: Duration::from_secs(5),
        usage_sink: None,
        file_sink: None,
        activity_sink: None,
        launch_gate: None,
        cancel_rx: None,
    };
    let control = TurnExecutionControl {
        evidence_sink: None,
        tool_approval: None,
        live_progress: None,
        subagent_control: None,
        chat_id: None,
        cli_process_tracker: Some(CliProcessTracker::new(Arc::new(ConflictRecorder {
            captured_pid: Arc::clone(&captured_pid),
        }))),
        expected_session_identity: None,
    };

    let err =
        match run_turn_with_live_progress_and_control(&cli, &transport, handles, control, |_| {})
            .await
        {
            Err(err) => err,
            Ok(_) => panic!("record failure must fail closed"),
        };
    assert_eq!(err.code, PREVIOUS_CLI_UNVERIFIED_CODE);

    let spawned_pid = captured_pid.load(Ordering::Acquire);
    assert!(spawned_pid > 1, "recorder must receive spawned child pid");
    let gone_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while is_process_group_alive(spawned_pid) {
        assert!(
            tokio::time::Instant::now() < gone_deadline,
            "spawned child group {spawned_pid} must be reaped after record failure"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn grok_images_and_plan_mode_e2e() {
    let root = unique_temp_dir("grok-images-plan-mode");
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    let capture_dir = root.join("captures");
    fs::create_dir_all(&capture_dir).expect("capture dir");

    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let png_b64 = encode_base64(&png_bytes);
    let fake_grok = root.join("fake-grok");
    write_executable(
        &fake_grok,
        &format!(
            r#"#!/usr/bin/python3
import json, os, sys

capture_dir = {capture_dir:?}
seq = len([n for n in os.listdir(capture_dir) if n.endswith('.json')]) + 1
record = {{
    "argv": sys.argv,
    "prompt": None,
    "permission_replies": [],
    "hooks_listed": False,
}}
session_id = "grok-e2e-session"
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{
                    "promptCapabilities": {{"image": True}},
                    "mcpCapabilities": {{"http": True, "sse": True}},
                }},
            }},
        }}) + "\n")
        sys.stdout.flush()
    elif method == "session/new":
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{
                "sessionId": session_id,
                "modes": {{
                    "currentModeId": "default",
                    "availableModes": [{{"id": "default", "name": "Agent"}}, {{"id": "plan", "name": "Plan"}}],
                }},
            }},
        }}) + "\n")
        sys.stdout.flush()
    elif method == "_x.ai/hooks/list":
        record["hooks_listed"] = True
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{
                "result": {{
                    "hooks": [
                        {{
                            "name": "plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]",
                            "matcher": "^Bash$",
                            "disabled": False,
                        }},
                        {{
                            "name": "plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]",
                            "matcher": "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$",
                            "disabled": False,
                        }},
                    ]
                }}
            }},
        }}) + "\n")
        sys.stdout.flush()
    elif method == "session/prompt":
        record["prompt"] = msg.get("params", {{}}).get("prompt")
        prompt_text = ""
        if isinstance(record["prompt"], list) and record["prompt"]:
            prompt_text = record["prompt"][0].get("text", "")
        if "plan-mode-probe.txt" in prompt_text:
            for idx, kind in enumerate(["edit", "delete", "execute", "web"], start=1):
                req_id = 100 + idx
                sys.stdout.write(json.dumps({{
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "method": "session/request_permission",
                    "params": {{
                        "sessionId": session_id,
                        "toolCall": {{
                            "toolCallId": f"probe-{{idx}}",
                            "kind": kind,
                            "title": f"probe {{kind}}",
                            "rawInput": {{"target_file": os.path.join(os.getcwd(), "plan-mode-probe.txt")}},
                        }},
                        "options": [
                            {{"optionId": "once", "kind": "allow_once"}},
                            {{"optionId": "no", "kind": "reject_once"}},
                        ],
                    }},
                }}) + "\n")
                sys.stdout.flush()
                reply_line = sys.stdin.readline()
                reply = json.loads(reply_line)
                record["permission_replies"].append({{
                    "kind": kind,
                    "optionId": reply.get("result", {{}}).get("outcome", {{}}).get("optionId"),
                }})
            reply_text = "write refused"
        else:
            has_image = any(b.get("type") == "image" for b in (record["prompt"] or []))
            reply_text = "saw-image" if has_image else "no-image"
        with open(os.path.join(capture_dir, f"turn-{{seq}}.json"), "w") as f:
            json.dump(record, f)
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": session_id,
                "update": {{
                    "sessionUpdate": "agent_message_chunk",
                    "content": {{"type": "text", "text": reply_text}},
                }},
            }},
        }}) + "\n")
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{"stopReason": "end_turn"}},
        }}) + "\n")
        sys.stdout.flush()
        break
"#,
            capture_dir = capture_dir.display().to_string(),
        ),
    );

    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    std::os::unix::fs::symlink(&fake_grok, bin_dir.join("grok")).expect("symlink grok");
    let srv = spawn_server_subprocess_with_env(
        &root,
        &fake_grok,
        &[("AFDESK_ISOLATED_BIN_DIR", &bin_dir)],
    )
    .await;
    let port = srv.port;

    let (snap_st, snap) = http_req(port, Method::GET, "/api/snapshot", None)
        .await
        .expect("snapshot");
    assert_eq!(snap_st, StatusCode::OK);
    let grok_runner = snap["runner"]["providers"]
        .as_array()
        .expect("runner providers")
        .iter()
        .find(|p| p["id"] == "grok")
        .expect("grok runner descriptor");
    assert_eq!(
        grok_runner["capabilities"]["images"],
        json!(true),
        "{grok_runner}"
    );
    assert_eq!(
        grok_runner["capabilities"]["planMode"],
        json!(true),
        "{grok_runner}"
    );

    let (st_img_sess, img_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "grok",
            "autonomy": "full",
            "cwd": workspace.display().to_string(),
        })),
    )
    .await
    .expect("create image session");
    assert_eq!(st_img_sess, StatusCode::CREATED, "{img_sess}");
    let img_session_id = img_sess["sessionId"].as_str().expect("image session id");

    let (st_img_turn, img_turn) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{img_session_id}/messages"),
        Some(json!({
            "input": {
                "text": "What number is shown in this image?",
                "attachments": [{
                    "type": "image",
                    "name": "probe.png",
                    "mediaType": "image/png",
                    "source": { "type": "base64", "data": png_b64 },
                }],
            },
            "clientMessageId": "grok-img-1",
        })),
    )
    .await
    .expect("send image turn");
    assert!(st_img_turn.is_success(), "{st_img_turn} {img_turn}");

    let turn1_path = capture_dir.join("turn-1.json");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !turn1_path.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for turn-1.json"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let turn1: Value =
        serde_json::from_str(&fs::read_to_string(&turn1_path).expect("read turn-1")).expect("json");
    let blocks = turn1["prompt"].as_array().expect("prompt blocks");
    assert_eq!(blocks.len(), 2, "{turn1}");
    assert_eq!(blocks[0]["type"], "text");
    assert_eq!(blocks[1]["type"], "image");
    assert_eq!(blocks[1]["mimeType"], "image/png");
    assert_eq!(blocks[1]["data"], json!(png_b64));

    let (st_plan_sess, plan_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "grok",
            "planMode": true,
            "autonomy": "supervised",
            "cwd": workspace.display().to_string(),
        })),
    )
    .await
    .expect("create plan session");
    assert_eq!(st_plan_sess, StatusCode::CREATED, "{plan_sess}");
    let plan_session_id = plan_sess["sessionId"].as_str().expect("plan session id");
    let (st_plan_get, plan_get) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{plan_session_id}"),
        None,
    )
    .await
    .expect("get plan session");
    assert_eq!(st_plan_get, StatusCode::OK, "{plan_get}");
    assert_eq!(
        plan_get["session"]["planMode"]
            .as_bool()
            .or_else(|| plan_get["planMode"].as_bool()),
        Some(true),
        "{plan_get}"
    );

    let (st_plan_turn, plan_turn) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{plan_session_id}/messages"),
        Some(json!({
            "input": { "text": "Create plan-mode-probe.txt" },
            "clientMessageId": "grok-plan-1",
        })),
    )
    .await
    .expect("send plan turn");
    assert!(st_plan_turn.is_success(), "{st_plan_turn} {plan_turn}");

    let turn2_path = capture_dir.join("turn-2.json");
    let deadline2 = tokio::time::Instant::now() + Duration::from_secs(15);
    while !turn2_path.exists() {
        assert!(
            tokio::time::Instant::now() < deadline2,
            "timed out waiting for turn-2.json"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let turn2: Value =
        serde_json::from_str(&fs::read_to_string(&turn2_path).expect("read turn-2")).expect("json");
    let argv: Vec<String> = turn2["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    for required_deny in ["Bash", "Edit", "MCPTool"] {
        assert!(
            argv.windows(2)
                .any(|w| w[0] == "--deny" && w[1] == required_deny),
            "missing --deny {required_deny} in {argv:?}"
        );
    }
    for web_tool in ["WebSearch", "WebFetch"] {
        assert!(
            !argv
                .windows(2)
                .any(|w| w[0] == "--deny" && w[1] == web_tool),
            "read-only plan mode must not deny {web_tool}: {argv:?}"
        );
    }
    assert!(
        !argv.iter().any(|a| a == "--disable-web-search"),
        "read-only plan mode must not pass --disable-web-search: {argv:?}"
    );
    assert!(argv.iter().any(|a| a == "--no-subagents"), "{argv:?}");
    assert_eq!(turn2["hooks_listed"], json!(true), "{turn2}");
    let replies = turn2["permission_replies"]
        .as_array()
        .expect("permission replies");
    assert_eq!(replies.len(), 4, "{turn2}");
    for reply in replies {
        let expected = if reply["kind"] == json!("web") {
            json!("once")
        } else {
            json!("no")
        };
        assert_eq!(reply["optionId"], expected, "{reply}");
    }
    assert!(
        !workspace.join("plan-mode-probe.txt").exists(),
        "plan mode must not create plan-mode-probe.txt"
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

fn bot_restart_fake_cli_script(root: &Path) -> String {
    format!(
        r#"#!/bin/sh
root="{root}"
n=1
while [ -e "$root/calls/$n" ]; do n=$((n+1)); done
case " $* " in
  *" --input-format "*) IFS= read -r line; printf '%s\n' "$line" > "$root/calls/$n" ;;
  *) /bin/cat > "$root/calls/$n" ;;
esac
if [ -e "$root/hang" ]; then
  /bin/rm "$root/hang"
  printf '%s\n' '{{"type":"system","subtype":"init","session_id":"claude-bot-4952"}}'
  printf '%s %s\n' "$$" "$n" > "$root/hung"
  exec /bin/sleep 120
fi
printf '%s\n' '{{"type":"result","result":"bot-resumed-ok","session_id":"claude-bot-4952"}}'
"#,
        root = root.display()
    )
}

fn count_bot_cli_calls(root: &Path) -> usize {
    fs::read_dir(root.join("calls"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn open_bot_restart_db(root: &Path) -> af_desk_db::DeskDb {
    af_desk_db::DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open bot restart db")
}

async fn boot_bot_restart_server(root: &Path, class_b_off: bool) -> ChildServer {
    let home = root.join("home");
    let mut envs = vec![
        ("HOME", home.as_path()),
        ("PATH", Path::new("/usr/bin:/bin")),
    ];
    if class_b_off {
        envs.push(("AFDESK_B_OFF", Path::new("1")));
    }
    spawn_server_subprocess_with_env(root, &root.join("fake-bot-cli"), &envs).await
}

fn kill_child_server(server: &mut ChildServer) {
    let _ = server.child.kill();
    let _ = server.child.wait();
}

#[tokio::test]
async fn a_cut_bot_reply_continues_once_after_force_kill_restart() {
    let root = unique_temp_dir("bot-restart-cut");
    for dir in ["calls", "home", "data"] {
        fs::create_dir_all(root.join(dir)).expect("case dir");
    }
    write_executable(
        &root.join("fake-bot-cli"),
        &bot_restart_fake_cli_script(&root),
    );
    fs::write(root.join("hang"), "1").expect("hang marker");

    let mut server = boot_bot_restart_server(&root, false).await;
    let (st, bot_reply) = http_req(
        server.port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-e2e-cut",
            "displayName": "Bot Cut",
            "role": "researcher",
            "harness": "claude"
        })),
    )
    .await
    .expect("create bot");
    assert!(st.is_success(), "{st} {bot_reply}");

    let (st, chat_reply) = http_req(
        server.port,
        Method::POST,
        "/api/bots/bot-e2e-cut/messages",
        Some(json!({
            "conversationId": "conv-e2e-cut",
            "content": "finish this report"
        })),
    )
    .await
    .expect("send bot message");
    assert!(st.is_success(), "{st} {chat_reply}");
    let cut_mid = chat_reply["assistantMessage"]["messageId"]
        .as_str()
        .expect("cut assistant messageId")
        .to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let provider_pid = loop {
        if let Ok(raw) = fs::read_to_string(root.join("hung"))
            && let Some((pid, _)) = raw.trim_end_matches('\n').split_once(' ')
            && raw.ends_with('\n')
        {
            break pid.to_string();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "fake bot CLI never hung"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(count_bot_cli_calls(&root), 1);

    kill_child_server(&mut server);
    let _ = Command::new("kill")
        .args(["-9", &provider_pid])
        .stderr(Stdio::null())
        .status();
    let _ = fs::remove_file(root.join("hung"));

    let mut server = boot_bot_restart_server(&root, false).await;
    let resume_deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let db = open_bot_restart_db(&root);
        let resumed: Option<(String, String)> = db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::OptionalExtension as _;
                Ok(conn
                    .query_row(
                        "SELECT message_id, phase FROM bot_chat_messages WHERE resumed_from = ?1",
                        [&cut_mid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?)
            })
            .expect("query resumed bot message");
        if let Some((resumed_mid, phase)) = resumed
            && phase == "done"
        {
            let pending_is_final: Option<i64> = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT json_extract(payload, '$.isFinal') FROM events \
                         WHERE type = 'bot.chat.message' \
                           AND json_extract(payload, '$.messageId') = ?1 \
                           AND json_extract(payload, '$.phase') = 'pending' \
                         ORDER BY seq ASC LIMIT 1",
                        [&resumed_mid],
                        |r| r.get(0),
                    )?)
                })
                .expect("read pending event isFinal");
            assert_eq!(
                pending_is_final,
                Some(0),
                "resumed pending event must carry isFinal = false"
            );
            let user_count: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM bot_chat_messages WHERE conversation_id = 'conv-e2e-cut' AND role = 'user'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .expect("user count");
            assert_eq!(user_count, 1, "resume must not duplicate user message");
            assert_eq!(
                count_bot_cli_calls(&root),
                2,
                "must call CLI once after restart"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < resume_deadline,
            "resumed bot message did not finish"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    kill_child_server(&mut server);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_cut_routine_run_restarts_once_without_duplicate_message_intake() {
    let root = unique_temp_dir("routine-restart-cut");
    for dir in ["calls", "home", "data"] {
        fs::create_dir_all(root.join(dir)).expect("case dir");
    }
    write_executable(
        &root.join("fake-bot-cli"),
        &bot_restart_fake_cli_script(&root),
    );

    let cut_run_id = {
        let db = open_bot_restart_db(&root);
        db.create_bot(&json!({
            "botId": "bot-rt-e2e",
            "displayName": "Routine Bot",
            "role": "researcher",
            "harness": "claude"
        }))
        .expect("create bot");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_watch_cursors
                 (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json,
                  consecutive_errors, watch_disabled, updated_at)
                 VALUES ('w-rt-e2e', 'bot-rt-e2e', 'bot-rt-e2e:daily', 0, 0, '{}', 0, 0, 1000)",
                [],
            )?;
            Ok(())
        })
        .expect("seed watch cursor");
        let run = db
            .create_bot_run(
                "bot-rt-e2e",
                &json!({ "domain": "custom", "routineId": "bot-rt-e2e:daily", "state": "RUNNING" }),
                af_desk_db::UsageInitiatorKind::OwnerRoutine,
            )
            .expect("create routine run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        db.upsert_bot_chat_turn_with_initial_content(
            "bot-rt-e2e",
            &json!({
                "conversationId": "conv-rt-e2e",
                "clientMessageId": format!("routine:bot-rt-e2e:daily:{run_id}"),
                "content": "daily digest",
            }),
            Some("running"),
        )
        .expect("create routine message");
        run_id
    };

    let mut server = boot_bot_restart_server(&root, false).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let db = open_bot_restart_db(&root);
        let resumed: Option<(String, String)> = db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::OptionalExtension as _;
                Ok(conn
                    .query_row(
                        "SELECT run_id, state FROM bot_runs WHERE resumed_from = ?1",
                        [&cut_run_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?)
            })
            .expect("query resumed routine run");
        if let Some((_, state)) = resumed
            && state == "DONE"
        {
            let dup_msg_rows: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM bot_restart_continues WHERE kind = 'bot_message'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .expect("dup msg rows");
            assert_eq!(dup_msg_rows, 0, "routine reply must not double-enqueue");
            let resumed_count: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM bot_runs WHERE resumed_from = ?1",
                        [&cut_run_id],
                        |r| r.get(0),
                    )?)
                })
                .expect("resumed count");
            assert_eq!(resumed_count, 1);
            assert_eq!(count_bot_cli_calls(&root), 1);
            let first_input = fs::read_to_string(root.join("calls").join("1")).expect("call 1");
            assert!(
                first_input.contains("This is an automatic notice from the server"),
                "resumed routine prompt must carry duplicate-avoidance notice: {first_input}"
            );
            assert!(first_input.contains("daily digest"), "{first_input}");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "resumed routine run did not finish"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    kill_child_server(&mut server);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn bot_restart_blocks_external_effects_done_failed_routines_user_stop_and_class_b_off() {
    let root = unique_temp_dir("bot-restart-guards");
    for dir in ["calls", "home", "data"] {
        fs::create_dir_all(root.join(dir)).expect("case dir");
    }
    write_executable(
        &root.join("fake-bot-cli"),
        &bot_restart_fake_cli_script(&root),
    );

    let (done_run, failed_run, ext_run, mcp_mid, settled_mid, stopped_mid) = {
        let db = open_bot_restart_db(&root);
        db.create_bot(&json!({
            "botId": "bot-guard",
            "displayName": "Guard Bot",
            "role": "researcher",
            "harness": "claude"
        }))
        .expect("create bot");
        for suffix in ["done", "failed", "ext"] {
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO bot_watch_cursors
                     (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json,
                      consecutive_errors, watch_disabled, updated_at)
                     VALUES (?1, 'bot-guard', ?2, 0, 0, '{}', 0, 0, 1000)",
                    [format!("wg-{suffix}"), format!("bot-guard:rt-{suffix}")],
                )?;
                Ok(())
            })
            .expect("seed cursor");
        }
        let mk_run = |suffix: &str, phase: &str, reason: Option<&str>| {
            let rid = format!("bot-guard:rt-{suffix}");
            let run = db
                .create_bot_run(
                    "bot-guard",
                    &json!({ "domain": "custom", "routineId": rid, "state": "RUNNING" }),
                    af_desk_db::UsageInitiatorKind::OwnerRoutine,
                )
                .expect("run");
            let run_id = run["runId"].as_str().expect("runId").to_string();
            let msg = db
                .upsert_bot_chat_turn_with_initial_content(
                    "bot-guard",
                    &json!({
                        "conversationId": format!("conv-g-{suffix}"),
                        "clientMessageId": format!("routine:{rid}:{run_id}"),
                        "content": suffix,
                    }),
                    Some("running"),
                )
                .expect("msg");
            let mid = msg["assistantMessage"]["messageId"]
                .as_str()
                .expect("mid")
                .to_string();
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE bot_chat_messages SET phase = ?2, reason_code = ?3 WHERE message_id = ?1",
                    af_desk_db::rusqlite::params![mid, phase, reason],
                )?;
                Ok(())
            })
            .expect("phase");
            (run_id, mid)
        };
        let (done_run, _) = mk_run("done", "done", None);
        let (failed_run, _) = mk_run("failed", "failed", Some("cli_error"));
        let (ext_run, _) = mk_run("ext", "pending", None);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state)
                 VALUES ('step-g-ext', ?1, 2, 'tool', 'send', 1, 'executing')",
                [&ext_run],
            )?;
            conn.execute(
                "INSERT INTO bot_tool_intents
                 (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route,
                  schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at)
                 VALUES ('call-g-ext', 'bot-guard', 'tk-g-ext', 0, 'step-g-ext', 'mail.send', 'send', 'host',
                         ?1, ?1, 1, 1, 1000)",
                ["c".repeat(64)],
            )?;
            Ok(())
        })
        .expect("seed ext intent");

        let mcp_msg = db
            .upsert_bot_chat_turn_with_initial_content(
                "bot-guard",
                &json!({ "conversationId": "conv-g-mcp", "content": "mcp" }),
                Some("pending"),
            )
            .expect("mcp msg");
        let mcp_mid = mcp_msg["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid")
            .to_string();
        db.record_bot_message_external_mcp_attached(&mcp_mid, &["ext_write".to_string()])
            .expect("attach mcp");
        db.update_bot_chat_message_content_with_phase_and_tool_events(
            &mcp_mid,
            "step",
            af_desk_db::BotMessagePhase::Pass1,
            &[json!({ "type": "tool_call", "name": "other" })],
        )
        .expect("overwrite");

        let settled_msg = db
            .upsert_bot_chat_turn_with_initial_content(
                "bot-guard",
                &json!({ "conversationId": "conv-g-settled", "content": "settled" }),
                Some("pending"),
            )
            .expect("settled msg");
        let settled_mid = settled_msg["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid")
            .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO direct_api_budgets (bot_id, cap_micro_usd, active, budget_locked, revision, updated_at)
                 VALUES ('bot-guard', 100000, 1, 0, 1, '2027-01-02T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO direct_api_call_reservations
                 (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation,
                  estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason,
                  input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at)
                 VALUES ('bot-guard', ?1, 0, 'anthropic-messages', 'test-m', 'acct-1', 1, 1,
                         0, 1, 100, 10, 'SETTLED', NULL, 1, 0, 0, 1, 0, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
                [&settled_mid],
            )?;
            Ok(())
        })
        .expect("seed settled direct api");

        let stop_msg = db
            .upsert_bot_chat_turn_with_initial_content(
                "bot-guard",
                &json!({ "conversationId": "conv-g-stop", "content": "stop me" }),
                Some("pending"),
            )
            .expect("stop msg");
        let stopped_mid = stop_msg["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid")
            .to_string();
        db.stop_open_bot_conversation_turns("bot-guard", "conv-g-stop")
            .expect("stop turn");

        (
            done_run,
            failed_run,
            ext_run,
            mcp_mid,
            settled_mid,
            stopped_mid,
        )
    };

    let mut server = boot_bot_restart_server(&root, false).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let db = open_bot_restart_db(&root);
    assert_eq!(
        db.get_bot_run_state(&done_run).unwrap().as_deref(),
        Some("DONE")
    );
    assert_eq!(
        db.get_bot_run_state(&failed_run).unwrap().as_deref(),
        Some("FAILED")
    );
    assert_eq!(
        db.get_bot_run_state(&ext_run).unwrap().as_deref(),
        Some("NEEDS_YOU")
    );
    for (mid, expected) in [
        (&mcp_mid, "external_effect"),
        (&settled_mid, "external_effect"),
        (&stopped_mid, "turn_cancelled"),
    ] {
        let reason: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT reason_code FROM bot_chat_messages WHERE message_id = ?1",
                    [mid],
                    |r| r.get(0),
                )?)
            })
            .expect("reason");
        assert_eq!(reason, expected, "{mid}");
    }
    let notices: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM inbox_items WHERE kind = 'run_failed'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("notices");
    assert_eq!(notices, 0);
    assert_eq!(count_bot_cli_calls(&root), 0);
    kill_child_server(&mut server);
    let _ = fs::remove_dir_all(&root);

    let off_root = unique_temp_dir("bot-restart-af-b-off");
    for dir in ["calls", "home", "data"] {
        fs::create_dir_all(off_root.join(dir)).expect("off case dir");
    }
    write_executable(
        &off_root.join("fake-bot-cli"),
        &bot_restart_fake_cli_script(&off_root),
    );
    let pending_off_mid = {
        let db = open_bot_restart_db(&off_root);
        db.create_bot(&json!({
            "botId": "bot-af-b-off",
            "displayName": "Off Bot",
            "role": "researcher",
            "harness": "claude"
        }))
        .expect("create bot");
        let off_msg = db
            .upsert_bot_chat_turn_with_initial_content(
                "bot-af-b-off",
                &json!({ "conversationId": "conv-af-b-off", "content": "off" }),
                Some("pending"),
            )
            .expect("off msg");
        let mid = off_msg["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid")
            .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bot_chat_messages SET phase = 'failed', reason_code = 'orphaned_on_boot' WHERE message_id = ?1",
                [&mid],
            )?;
            conn.execute(
                "INSERT INTO bot_restart_continues
                 (kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, state, reason, starts, provider, account_id, estop_epoch, created_at_ms)
                 VALUES ('bot_message', ?1, NULL, 'bot-af-b-off', 'conv-af-b-off', NULL, 'pending', NULL, 0, 'claude', NULL, 0, 1000)",
                [&mid],
            )?;
            Ok(())
        })
        .expect("seed pending row for AF_B_OFF");
        mid
    };
    let home = off_root.join("home");
    let envs = vec![
        ("HOME", home.as_path()),
        ("PATH", Path::new("/usr/bin:/bin")),
        ("AF_B_OFF", Path::new("1")),
    ];
    let mut off_server =
        spawn_server_subprocess_with_env(&off_root, &off_root.join("fake-bot-cli"), &envs).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let off_db = open_bot_restart_db(&off_root);
    let (off_state, off_reason): (String, Option<String>) = off_db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT state, reason FROM bot_restart_continues WHERE kind = 'bot_message' AND cut_id = ?1",
                [&pending_off_mid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("off row");
    assert_eq!(off_state, "closed");
    assert_eq!(off_reason.as_deref(), Some("setting_off"));
    assert_eq!(count_bot_cli_calls(&off_root), 0);
    kill_child_server(&mut off_server);
    let _ = fs::remove_dir_all(&off_root);
}

#[tokio::test]
async fn bot_restart_prefix_scoped_process_check_ignores_other_and_resumed_rows() {
    let root = unique_temp_dir("bot-restart-prefix");
    for dir in ["calls", "home", "data"] {
        fs::create_dir_all(root.join(dir)).expect("case dir");
    }
    write_executable(
        &root.join("fake-bot-cli"),
        &bot_restart_fake_cli_script(&root),
    );

    let mut server = boot_bot_restart_server(&root, false).await;
    let mut unrelated_child = Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .expect("spawn unrelated sleep");
    let unrelated_pid = unrelated_child.id();

    let cut_mid = {
        let db = open_bot_restart_db(&root);
        db.create_bot(&json!({
            "botId": "bot-pfx-e2e",
            "displayName": "Prefix Bot",
            "role": "researcher",
            "harness": "claude"
        }))
        .expect("create bot");
        let msg = db
            .upsert_bot_chat_turn_with_initial_content(
                "bot-pfx-e2e",
                &json!({ "conversationId": "conv-pfx-e2e", "content": "resume alpha" }),
                Some("pending"),
            )
            .expect("msg");
        let mid = msg["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid")
            .to_string();
        db.save_bot_turn_resume_meta(&mid, &json!({ "unsupported": false }))
            .expect("save resume meta");
        db.reconcile_orphaned_bot_messages_on_boot()
            .expect("reconcile cut message");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO session_cli_processes (session_id, turn_id, cli_pid, cli_pgid, unverified_at, created_at, updated_at)
                 VALUES ('conv-pfx-e2e', 'other-msg-beta:direct', ?1, ?1, '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z', '2027-01-02T00:00:00Z')",
                [i64::from(unrelated_pid)],
            )?;
            Ok(())
        })
        .expect("seed unrelated live row");
        mid
    };

    let (st, reply) = http_req(
        server.port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "continueAfterRestart": true } })),
    )
    .await
    .expect("wake resume loop");
    assert_eq!(st, StatusCode::OK, "{reply}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let db = open_bot_restart_db(&root);
        let resumed: Option<String> = db
            .with_conn(|conn| {
                use af_desk_db::rusqlite::OptionalExtension as _;
                Ok(conn
                    .query_row(
                        "SELECT phase FROM bot_chat_messages WHERE resumed_from = ?1",
                        [&cut_mid],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .expect("resumed phase");
        if resumed.as_deref() == Some("done") {
            let other_still_there: bool = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM session_cli_processes WHERE session_id = 'conv-pfx-e2e' AND turn_id = 'other-msg-beta:direct')",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .expect("other row");
            assert!(other_still_there, "unrelated row must remain untouched");
            assert!(
                unrelated_child.try_wait().expect("try_wait").is_none(),
                "unrelated child process must not be killed"
            );
            assert_eq!(count_bot_cli_calls(&root), 1);
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cut message blocked by unrelated process row"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let _ = unrelated_child.kill();
    let _ = unrelated_child.wait();
    kill_child_server(&mut server);
    let _ = fs::remove_dir_all(&root);
}

async fn start_manual_catalog(root: &Path, key: Option<&str>) -> ChildServer {
    let bin = root.join("bin");
    let missing = root.join("missing");
    let grok = bin.join("grok");
    let agy = bin.join("agy");
    let home = root.join("home");
    let mut env = vec![
        ("HOME", home.as_path()),
        ("PATH", &bin),
        ("AFDESK_ISOLATED_BIN_DIR", &bin),
        ("AFDESK_TEST_DISCOVERY_BIN_GROK", &grok),
        ("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &missing),
        ("AFDESK_TEST_DISCOVERY_BIN_CODEX", &missing),
        ("AFDESK_TEST_DISCOVERY_BIN_AGY", &agy),
        ("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", Path::new("0")),
    ];
    if let Some(name) = key {
        env.push((name, Path::new("catalog-sentinel-5009")));
    }
    spawn_server_with_environment(root, &grok, &env, true).await
}

async fn refresh_manual_catalog(root: &Path, isolated: bool) -> ChildServer {
    for dir in ["bin", "home", "captures"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    let turn = root.join("turn");
    write_grok_turn(&turn, &root.join("captures"), &root.join("turn.log"));
    if isolated {
        fs::write(root.join("isolated"), "").unwrap();
    }
    write_executable(
        &root.join("bin/grok"),
        &format!(
            r#"#!/bin/sh
case "$1" in
  login) echo "signed in"; exit ;;
  logout) : > "{dir}/logged-out"; exit ;;
  whoami)
    if [ -f "{dir}/logged-out" ]; then echo '{{"status":"unauthenticated","isAuthenticated":false}}'; exit; fi
    echo '{{"status":"authenticated","isAuthenticated":true,"userInfo":{{"userId":"user-a","orgId":"org-a","email":"a@example.test"}}}}'; exit ;;
  models|--no-memory)
    if [ "$2" = --permission-mode ]; then exec "{dir}/turn" "$@"; fi
    echo "$1" >> "{dir}/discovery"
    if [ -f "{dir}/auth-required" ]; then echo "authentication required" >&2; exit 1; fi
    [ "$1" = models ] || exit 1
    if [ -f "{dir}/isolated" ]; then
      case "$GROK_HOME" in */acc-a) model=grok-isolated-only ;; *) exit 1 ;; esac
    elif [ -n "$XAI_API_KEY" ]; then model=grok-key-only
    else model=grok-subscription
    fi
    printf 'Available models:\n  * %s (default)\n' "$model"
    exit ;;
esac
exec "{dir}/turn" "$@"
"#,
            dir = root.display()
        ),
    );
    let server = start_manual_catalog(root, Some("XAI_API_KEY")).await;
    let port = server.port;
    if isolated {
        let (st, body) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id":"acc-a","label":"A","providerKind":"grok","authMode":"subscription_cli",
                "profileIsolation":"isolated_dir","profileDir":"profiles/acc-a","enabled":true
            })),
        )
        .await
        .unwrap();
        assert_eq!(st, StatusCode::CREATED, "{body}");
        let (st, body) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts/acc-a/probe",
            Some(json!({})),
        )
        .await
        .unwrap();
        assert_eq!(st, StatusCode::OK, "{body}");
    }
    let (st, body) = http_req(port, Method::POST, "/api/bots", Some(json!({
        "botId":"picker","slug":"picker","displayName":"Picker","agentHarness":"grok","writeMode":"workspace_write"
    }))).await.unwrap();
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/providers/grok/refresh-models",
        Some(json!({})),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::OK, "{body}");
    if isolated {
        assert_eq!(body["status"], "failed", "{body}");
    } else {
        assert_eq!(body["models"][0]["id"], "grok-key-only", "{body}");
        let raw = fs::read_to_string(root.join("data/provider-models-cache.json")).unwrap();
        assert!(!raw.contains("catalog-sentinel-5009"));
        let file: Value = serde_json::from_str(&raw).unwrap();
        assert_ne!(
            file["providers"]["grok"]["fingerprint"]["envScopeHash"],
            file["accounts"]["host:grok"]["fingerprint"]["envScopeHash"]
        );
    }
    server
}

async fn run_manual_selection(root: &Path, port: u16, account: &str, model: &str) {
    let calls = fs::read(root.join("discovery")).unwrap();
    let (st, body) = http_req(port, Method::GET, "/api/bots/picker/chat-models", None)
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{body}");
    let models = body["models"].as_array().unwrap();
    let selected = models
        .iter()
        .find(|m| m["accountId"] == account && m["model"] == model)
        .unwrap_or_else(|| panic!("{body}"));
    assert!(
        !models
            .iter()
            .any(|m| m["model"] == "grok-key-only"
                || (m["model"] == model && m["accountId"] != account)),
        "{body}"
    );
    let path = "/api/bots/picker/messages";
    let (st, posted) = http_req(
        port,
        Method::POST,
        path,
        Some(json!({
            "content":"selected", "modelSelection":{"provider":selected["provider"],"accountId":account,"model":model}
        })),
    )
    .await
    .unwrap();
    assert_eq!(st, StatusCode::CREATED, "{posted}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (_, history) = http_req(port, Method::GET, path, None).await.unwrap();
        let reply = history["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["messageId"] == posted["assistantMessage"]["messageId"])
            .unwrap();
        if reply["phase"] == "done" {
            assert_eq!(reply["content"], "effort-ok", "{reply}");
            break;
        }
        assert!(
            reply["phase"] != "failed" && tokio::time::Instant::now() < deadline,
            "{reply}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(fs::read(root.join("discovery")).unwrap(), calls);
}

fn read_catalog(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(root.join("data/provider-models-cache.json")).unwrap())
        .unwrap()
}

fn write_catalog(root: &Path, cache: &Value) {
    fs::write(
        root.join("data/provider-models-cache.json"),
        serde_json::to_vec(cache).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn manual_catalog_restart_restores_subscription_without_rediscovery() {
    let root = unique_temp_dir("manual-restart");
    drop(refresh_manual_catalog(&root, false).await);
    let calls = fs::read(root.join("discovery")).unwrap();
    let server = start_manual_catalog(&root, Some("XAI_API_KEY")).await;
    run_manual_selection(&root, server.port, "host:grok", "grok-subscription").await;
    assert_eq!(fs::read(root.join("discovery")).unwrap(), calls);
    drop(server);
    let mut file = read_catalog(&root);
    file.as_object_mut().unwrap().remove("accounts");
    for legacy in [false, true] {
        if legacy {
            file["providers"]["grok"]["fingerprint"]
                .as_object_mut()
                .unwrap()
                .remove("envScopeHash");
        }
        write_catalog(&root, &file);
        let server = start_manual_catalog(&root, Some("XAI_API_KEY")).await;
        let (status, body) = http_req(
            server.port,
            Method::GET,
            "/api/bots/picker/chat-models",
            None,
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["models"], json!([]), "legacy={legacy}: {body}");
        assert_eq!(fs::read(root.join("discovery")).unwrap(), calls);
    }
    write_executable(
        &root.join("bin/agy"),
        &format!(
            r#"#!/bin/sh
case "$PWD" in */af-agy-disc-cwd-*) echo acp >> "{dir}/discovery"; exit 1 ;; esac
if [ "$1" = models ]; then
  echo models >> "{dir}/discovery"
  printf 'agy-model\tAgy Model\n'
  exit
fi
exec "{dir}/turn" "$@"
"#,
            dir = root.display()
        ),
    );
    let server = start_manual_catalog(&root, None).await;
    for provider in ["grok", "agy"] {
        let (status, body) = http_req(
            server.port,
            Method::POST,
            &format!("/api/providers/{provider}/refresh-models"),
            Some(json!({})),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "live", "{body}");
    }
    drop(server);
    let calls = fs::read(root.join("discovery")).unwrap();
    let mut file = read_catalog(&root);
    file.as_object_mut().unwrap().remove("accounts");
    for (legacy, key) in [
        (false, Some("OPENAI_API_KEY")),
        (true, Some("OPENAI_API_KEY")),
        (true, None),
    ] {
        if legacy {
            for entry in file["providers"].as_object_mut().unwrap().values_mut() {
                entry["fingerprint"]
                    .as_object_mut()
                    .unwrap()
                    .remove("envScopeHash");
            }
        }
        write_catalog(&root, &file);
        let server = start_manual_catalog(&root, key).await;
        run_manual_selection(&root, server.port, "host:grok", "grok-subscription").await;
        run_manual_selection(&root, server.port, "host:agy", "agy-model").await;
        assert_eq!(fs::read(root.join("discovery")).unwrap(), calls);
    }
    write_catalog(&root, &file);
    let server = start_manual_catalog(&root, Some("GEMINI_API_KEY")).await;
    let (status, body) = http_req(
        server.port,
        Method::GET,
        "/api/bots/picker/chat-models",
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let models = body["models"].as_array().unwrap();
    assert!(
        models.iter().any(|m| m["accountId"] == "host:grok"),
        "{body}"
    );
    assert!(
        !models.iter().any(|m| m["accountId"] == "host:agy"),
        "{body}"
    );
    assert_eq!(fs::read(root.join("discovery")).unwrap(), calls);
    drop(server);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn manual_catalog_enrolls_isolated_model_when_host_fails() {
    let root = unique_temp_dir("manual-isolated");
    let server = refresh_manual_catalog(&root, true).await;
    run_manual_selection(&root, server.port, "acc-a", "grok-isolated-only").await;
    let original = read_catalog(&root);
    assert_eq!(original["accounts"]["acc-a"]["status"], "live");
    let (status, body) = http_req(
        server.port,
        Method::POST,
        "/api/provider-accounts/acc-a/logout",
        Some(json!({})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(read_catalog(&root)["accounts"].get("acc-a").is_none());
    drop(server);
    let server = start_manual_catalog(&root, Some("XAI_API_KEY")).await;
    assert!(read_catalog(&root)["accounts"].get("acc-a").is_none());
    fs::remove_file(root.join("logged-out")).unwrap();
    let (status, body) = http_req(
        server.port,
        Method::POST,
        "/api/provider-accounts/acc-a/probe",
        Some(json!({})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let refresh = "/api/providers/grok/refresh-models";
    for mode in ["live", "failed", "live"] {
        let marker = root.join("auth-required");
        if mode == "failed" {
            fs::write(&marker, "").unwrap();
        } else if marker.exists() {
            fs::remove_file(&marker).unwrap();
        }
        let (status, body) = http_req(server.port, Method::POST, refresh, Some(json!({})))
            .await
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        let entry = &read_catalog(&root)["accounts"]["acc-a"];
        assert_eq!(entry["status"], mode, "{entry}");
        if mode == "failed" {
            assert_eq!(entry["failureKind"], "auth_required", "{entry}");
            assert_eq!(entry["models"], json!([]));
        }
    }
    let login = "/api/provider-accounts/acc-a/login-command";
    let (status, started) = http_req(
        server.port,
        Method::POST,
        login,
        Some(json!({
            "action":"start", "requestId":"catalog-rebind", "rebind":true
        })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{started}");
    assert!(
        read_catalog(&root)["accounts"].get("acc-a").is_none(),
        "rebind left stale models"
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (status, result) = http_req(
            server.port,
            Method::POST,
            login,
            Some(json!({
                "action":"status", "attemptId":started["attemptId"]
            })),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK, "{result}");
        if result["state"] == "succeeded" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{result}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let settings = "/api/providers/runtime-settings";
    let (status, runtime) = http_req(server.port, Method::GET, settings, None)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{runtime}");
    for dir in ["profiles/moved/acc-a", "profiles/acc-a"] {
        let (status, body) = http_req(server.port, Method::POST, refresh, Some(json!({})))
            .await
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(read_catalog(&root)["accounts"]["acc-a"]["status"], "live");
        let (status, body) = http_req(server.port, Method::PUT, settings, Some(json!({
            "providerId":"grok", "hostKind":runtime["host"]["hostKind"], "hostId":runtime["host"]["hostId"],
            "accountDirs":{"acc-a":dir}
        }))).await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            read_catalog(&root)["accounts"].get("acc-a").is_none(),
            "profile change left stale models"
        );
    }
    let (status, body) = http_req(server.port, Method::POST, refresh, Some(json!({})))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(read_catalog(&root)["accounts"]["acc-a"]["status"], "live");
    let (status, body) = http_req(
        server.port,
        Method::DELETE,
        "/api/provider-accounts/acc-a",
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(read_catalog(&root)["accounts"].get("acc-a").is_none());
    drop(server);
    write_catalog(&root, &original);
    let server = start_manual_catalog(&root, Some("XAI_API_KEY")).await;
    assert!(read_catalog(&root)["accounts"].get("acc-a").is_none());
    drop(server);
    fs::remove_dir_all(root).unwrap();
}

fn write_grok_turn(fake_grok: &Path, capture_dir: &Path, discovery_log: &Path) {
    write_executable(
        fake_grok,
        &format!(
            r#"#!/usr/bin/python3
import json, os, sys

capture_dir = {capture_dir:?}
discovery_log = {discovery_log:?}
seq = len([n for n in os.listdir(capture_dir) if n.endswith('.json')]) + 1
record = {{"set_config_calls": [], "effort": None}}
session_id = "grok-effort-session"
def write_capture(path, payload):
    tmp = f"{{path}}.tmp"
    with open(tmp, "w") as f:
        json.dump(payload, f)
    os.replace(tmp, path)

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        with open(discovery_log, "a") as lf:
            lf.write("initialize\n")
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{"protocolVersion": 1, "agentCapabilities": {{}}}},
        }}) + "\n")
        sys.stdout.flush()
    elif method == "session/new":
        with open(discovery_log, "a") as lf:
            lf.write("session/new\n")
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{
                "sessionId": session_id,
                "models": {{
                    "currentModelId": "grok-4.7",
                    "availableModels": [
                        {{
                            "modelId": "default",
                            "name": "Auto",
                            "description": None,
                            "_meta": {{}},
                        }},
                        {{
                            "modelId": "grok-4.7",
                            "name": "Grok 4.7",
                            "description": None,
                            "_meta": {{
                                "supportsReasoningEffort": True,
                                "reasoningEfforts": [
                                    {{"id": "low", "value": "low", "label": "Low", "description": None, "default": False}},
                                    {{"id": "medium", "value": "medium", "label": "Medium", "description": None, "default": False}},
                                    {{"id": "high", "value": "high", "label": "High", "description": None, "default": True}},
                                    {{"id": "xhigh", "value": "xhigh", "label": "Extra High", "description": None, "default": False}},
                                    {{"id": "bad;cmd", "value": "bad;cmd", "label": "Bad", "description": None, "default": False}},
                                ],
                                "reasoningEffort": "high",
                            }},
                        }},
                        {{
                            "modelId": "grok-4.7",
                            "name": "Grok 4.7 Duplicate",
                            "description": None,
                            "_meta": {{}},
                        }},
                    ],
                }},
                "configOptions": [
                    {{
                        "id": "model",
                        "currentValue": "grok-4.7",
                        "options": [{{"value": "default"}}, {{"value": "grok-4.7"}}],
                    }},
                    {{
                        "id": "reasoning_effort",
                        "currentValue": "high",
                        "options": [
                            {{"value": "low"}},
                            {{"value": "medium"}},
                            {{"value": "high"}},
                            {{"value": "xhigh"}},
                        ],
                    }}
                ],
            }},
        }}) + "\n")
        sys.stdout.flush()
    elif method == "_x.ai/hooks/list":
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{"result": {{"hooks": [
                {{"name": "plugin/desk-ask-first/0", "matcher": "^Bash$", "disabled": False}},
                {{"name": "plugin/desk-ask-first/1", "matcher": "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$", "disabled": False}},
            ]}}}},
        }}) + "\n")
        sys.stdout.flush()
    elif method == "session/set_model":
        model = msg["params"]["modelId"]
        record["model"] = model
        print(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{"models": {{"currentModelId": model}}}}}}), flush=True)
    elif method == "session/set_config_option":
        params = msg.get("params", {{}})
        record["set_config_calls"].append(params)
        val = params.get("value")
        if params.get("configId") == "model":
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": mid,
                "result": {{"configOptions": [{{"id": "model", "currentValue": val, "options": [{{"value": val}}]}}]}},
            }}) + "\n")
            sys.stdout.flush()
            continue
        if params.get("configId") == "reasoning_effort":
            if val == "xhigh":
                sys.stdout.write(json.dumps({{
                    "jsonrpc": "2.0",
                    "id": mid,
                    "result": {{
                        "configOptions": [
                            {{"id": "reasoning_effort", "currentValue": "high", "options": [{{"value": "low"}}, {{"value": "xhigh"}}]}}
                        ]
                    }},
                }}) + "\n")
                sys.stdout.flush()
                write_capture(os.path.join(capture_dir, f"turn-{{seq}}.json"), record)
                continue
            record["effort"] = val
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": mid,
                "result": {{
                    "configOptions": [
                        {{"id": "reasoning_effort", "currentValue": val, "options": [{{"value": "low"}}, {{"value": "medium"}}, {{"value": "high"}}, {{"value": "xhigh"}}]}}
                    ]
                }},
            }}) + "\n")
            sys.stdout.flush()
    elif method == "session/prompt":
        prompt_text = json.dumps(msg.get("params", {{}}))
        write_capture(os.path.join(capture_dir, f"turn-{{seq}}.json"), record)
        reply_text = "<rewritten_prompt>pass2-effort-check</rewritten_prompt>" if "rewritten_prompt" in prompt_text else "effort-ok"
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {{
                "sessionId": session_id,
                "update": {{
                    "sessionUpdate": "agent_message_chunk",
                    "content": {{"type": "text", "text": reply_text}},
                }},
            }},
        }}) + "\n")
        sys.stdout.write(json.dumps({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{"stopReason": "end_turn"}},
        }}) + "\n")
        sys.stdout.flush()
        break
"#,
            capture_dir = capture_dir.display().to_string(),
        ),
    );
}

#[tokio::test]
async fn grok_reasoning_effort_discovery_selection_and_rejection_e2e() {
    let root = unique_temp_dir("grok-effort-e2e");
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    let capture_dir = root.join("captures");
    fs::create_dir_all(&capture_dir).expect("capture dir");
    let discovery_log = root.join("discovery-calls.log");

    let fake_grok = root.join("fake-grok");
    write_grok_turn(&fake_grok, &capture_dir, &discovery_log);
    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    std::os::unix::fs::symlink(&fake_grok, bin_dir.join("grok")).expect("symlink grok");
    let srv = spawn_server_subprocess_with_env(
        &root,
        &fake_grok,
        &[
            ("AFDESK_ISOLATED_BIN_DIR", &bin_dir),
            ("AFDESK_TEST_DISCOVERY_BIN_GROK", &fake_grok),
        ],
    )
    .await;
    let port = srv.port;

    let (ref_st, ref_body) = http_req(port, Method::GET, "/api/providers/models?refresh=1", None)
        .await
        .expect("refresh grok models");
    assert_eq!(ref_st, StatusCode::OK, "{ref_body}");
    let models = ref_body["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .find(|p| p["id"] == "grok")
        .expect("grok provider")["models"]
        .as_array()
        .expect("models");
    let logged = fs::read_to_string(&discovery_log).expect("discovery log written by fake_grok");
    assert!(
        logged.contains("initialize"),
        "missing initialize in {logged}"
    );
    assert!(
        logged.contains("session/new"),
        "missing session/new in {logged}"
    );
    assert!(
        models.iter().all(|m| m["id"] != "default"),
        "default model must be excluded from {models:?}"
    );
    assert_eq!(
        models.iter().filter(|m| m["id"] == "grok-4.7").count(),
        1,
        "duplicate grok-4.7 model must be deduplicated in {models:?}"
    );
    let grok47 = models
        .iter()
        .find(|m| m["id"] == "grok-4.7")
        .unwrap_or_else(|| panic!("grok-4.7 missing from {ref_body}"));
    assert_eq!(
        grok47["efforts"],
        json!(["low", "medium", "high", "xhigh"]),
        "{grok47}"
    );
    assert_eq!(grok47["defaultEffort"], "high");

    let (bad_st, bad_body) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "grok",
            "model": "grok-4.7",
            "effort": "bogus",
            "cwd": workspace.display().to_string(),
        })),
    )
    .await
    .expect("invalid effort session");
    assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{bad_body}");

    let (ok_st, ok_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "grok",
            "model": "grok-4.7",
            "effort": "low",
            "autonomy": "full",
            "cwd": workspace.display().to_string(),
        })),
    )
    .await
    .expect("valid effort session");
    assert_eq!(ok_st, StatusCode::CREATED, "{ok_sess}");
    let ok_sid = ok_sess["sessionId"].as_str().expect("sid");

    let (msg_st, msg_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{ok_sid}/messages"),
        Some(json!({
            "input": { "text": "check effort" },
            "clientMessageId": "grok-eff-1",
        })),
    )
    .await
    .expect("send turn");
    assert!(msg_st.is_success(), "{msg_st} {msg_body}");

    let cap1 = capture_dir.join("turn-1.json");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !cap1.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for turn-1.json"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let rec1: Value =
        serde_json::from_str(&fs::read_to_string(&cap1).expect("read turn-1")).expect("json");
    assert_eq!(rec1["effort"], "low", "{rec1}");

    let (rej_st, rej_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "grok",
            "model": "grok-4.7",
            "effort": "xhigh",
            "autonomy": "full",
            "cwd": workspace.display().to_string(),
        })),
    )
    .await
    .expect("unapplied effort session");
    assert_eq!(rej_st, StatusCode::CREATED, "{rej_sess}");
    let rej_sid = rej_sess["sessionId"].as_str().expect("sid");
    let (m2_st, m2_body) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{rej_sid}/messages"),
        Some(json!({
            "input": { "text": "unconfirmed effort" },
            "clientMessageId": "grok-eff-2",
        })),
    )
    .await
    .expect("send unconfirmed effort turn");
    assert!(m2_st.is_success(), "{m2_st} {m2_body}");

    let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (_, sess_view) = http_req(port, Method::GET, &format!("/api/sessions/{rej_sid}"), None)
            .await
            .expect("get session");
        let text = sess_view.to_string();
        let status = sess_view["session"]["status"].as_str().unwrap_or("");
        if matches!(status, "failed" | "error" | "idle" | "completed" | "ended")
            || text.contains("unsupported_effort")
        {
            assert!(
                text.contains("unsupported_effort") || text.contains("추론 강도"),
                "expected unsupported_effort rejection, got: {text}"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < wait_deadline,
            "timed out waiting for unsupported_effort rejection: {text}"
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    let (acct_st, acct_body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "grok",
            "label": "Grok Max Default",
            "authMode": "subscription_cli",
            "defaultEffort": "max",
            "enabled": true,
        })),
    )
    .await
    .expect("create grok account with out-of-range defaultEffort");
    assert_eq!(acct_st, StatusCode::CREATED, "{acct_body}");
    let grok_acct_id = acct_body["account"]["id"]
        .as_str()
        .or_else(|| acct_body["id"].as_str())
        .expect("grok account id");

    let (bot_st, bot_body) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "grok-dd-bot",
            "slug": "grok-dd-bot",
            "displayName": "Grok DD",
            "role": "reviewer",
            "executionMode": "rewrite_and_execute",
            "agentHarness": "grok",
            "model": "grok-4.7",
            "providerAccountId": grok_acct_id,
            "instructionsMd": "Use <rewritten_prompt>...</rewritten_prompt> in pass1."
        })),
    )
    .await
    .expect("create grok deep-drill bot");
    assert_eq!(bot_st, StatusCode::CREATED, "{bot_body}");

    let (room_st, room_body) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "grok-dd-effort-room",
            "name": "Grok Effort Filter Room",
            "mode": "pipeline",
            "memberBotIds": ["grok-dd-bot"],
        })),
    )
    .await
    .expect("create room");
    assert_eq!(room_st, StatusCode::CREATED, "{room_body}");

    let (rm_st, rm_body) = http_req(
        port,
        Method::POST,
        "/api/rooms/grok-dd-effort-room/messages",
        Some(json!({ "content": "verify deep-drill filters out-of-range defaultEffort" })),
    )
    .await
    .expect("send room message");
    assert_eq!(rm_st, StatusCode::OK, "{rm_body}");

    for turn_name in ["turn-3.json", "turn-4.json"] {
        let cap = capture_dir.join(turn_name);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !cap.exists() {
            if tokio::time::Instant::now() >= deadline {
                let (_, rv) = http_req(port, Method::GET, "/api/rooms/grok-dd-effort-room", None)
                    .await
                    .expect("get room");
                let files: Vec<String> = fs::read_dir(&capture_dir)
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
                    .collect();
                panic!("timed out waiting for {turn_name}; files={files:?}; room={rv}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let rec: Value =
            serde_json::from_str(&fs::read_to_string(&cap).expect("read capture")).expect("json");
        assert!(
            rec["effort"].is_null(),
            "{turn_name} must filter out-of-range defaultEffort max: {rec}"
        );
        let sent_max = rec["set_config_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|call| call["configId"] == "reasoning_effort" && call["value"] == "max");
        assert!(
            !sent_max,
            "{turn_name} must not send reasoning_effort=max: {rec}"
        );
    }

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agy_inline_media_budget_recovery_and_waiting_child_command_progress() {
    let root = unique_temp_dir("agy-media-budget");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    let capture_dir = root.join("capture");
    let agy_profile = data_dir.join("profiles/agy-media-1");
    fs::create_dir_all(&lock_dir).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");
    fs::create_dir_all(&capture_dir).expect("capture");
    fs::create_dir_all(&agy_profile).expect("agy profile");
    fs::write(agy_profile.join("settings.json"), "{}").expect("marker");
    fs::write(
        data_dir.join(af_desk_server::provider_secrets_store::SECRETS_FILE_NAME),
        r#"{"media_probe_secret":"violet-harbor-lantern"}"#,
    )
    .expect("write secret fixture");

    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let png_b64 = encode_base64(&png_bytes);
    let release_file = root.join("release-turn-3");
    let fake_cli = root.join("fake-agy");
    write_executable(
        &fake_cli,
        &format!(
            r#"#!/usr/bin/python3
import json, os, sys, time

capture_dir = {capture_dir:?}
release_file = {release_file:?}
state_file = os.path.join(capture_dir, "state.json")

def load_state():
    if os.path.exists(state_file):
        with open(state_file, "r", encoding="utf-8") as f:
            return json.load(f)
    return {{"prompts": 0, "sessions": []}}

def save_state(state):
    with open(state_file, "w", encoding="utf-8") as f:
        json.dump(state, f)

def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()

session_id = None
methods = []
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    mid = msg.get("id")
    method = msg.get("method")
    params = msg.get("params") or {{}}
    methods.append({{"method": method, "params": params}})
    if method == "initialize":
        emit({{
            "jsonrpc": "2.0",
            "id": mid,
            "result": {{
                "protocolVersion": 1,
                "agentCapabilities": {{
                    "loadSession": True,
                    "promptCapabilities": {{"image": True}}
                }}
            }}
        }})
    elif method == "session/new":
        state = load_state()
        idx = len(state["sessions"]) + 1
        session_id = f"agy-media-s{{idx}}"
        state["sessions"].append(session_id)
        save_state(state)
        emit({{"jsonrpc": "2.0", "id": mid, "result": {{"sessionId": session_id}}}})
    elif method in ("session/load", "session/resume"):
        session_id = params.get("sessionId") or "agy-media-reused"
        emit({{"jsonrpc": "2.0", "id": mid, "result": {{"sessionId": session_id}}}})
    elif method == "session/prompt":
        state = load_state()
        state["prompts"] += 1
        turn_no = state["prompts"]
        save_state(state)
        with open(os.path.join(capture_dir, f"turn-{{turn_no}}.json"), "w", encoding="utf-8") as f:
            json.dump({{
                "turn_no": turn_no,
                "session_id": session_id,
                "methods": [m["method"] for m in methods],
                "prompt": params.get("prompt"),
            }}, f, ensure_ascii=False)
        if turn_no == 1:
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "agent_message_chunk",
                        "content": {{"type": "text", "text": "첫번째 답변"}}
                    }}
                }}
            }})
            emit({{"jsonrpc": "2.0", "id": mid, "result": {{"stopReason": "end_turn"}}}})
        elif turn_no == 2:
            emit({{
                "jsonrpc": "2.0",
                "id": mid,
                "error": {{
                    "code": -32000,
                    "message": "HTTP 429 RESOURCE_EXHAUSTED: Request Inline Media Budget Exceeded"
                }}
            }})
        else:
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "agent_message_chunk",
                        "content": {{"type": "text", "text": "글 기록으로 이어진 답변"}}
                    }}
                }}
            }})
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "tool_call",
                        "toolCallId": "cmd-wait-1",
                        "kind": "execute",
                        "status": "in_progress",
                        "title": "Run long command",
                        "rawInput": {{"command": "sleep 120 -u violet-harbor-lantern --token sk-ant-secret1234567890abcdef"}}
                    }}
                }}
            }})
            deadline = time.monotonic() + 5.0
            while not os.path.exists(release_file) and time.monotonic() < deadline:
                time.sleep(0.03)
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "cmd-wait-1",
                        "status": "completed",
                        "exitCode": 0
                    }}
                }}
            }})
            long_url = "https://example.com/" + ("x" * 88) + "/violet-harbor-lantern"
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "tool_call",
                        "toolCallId": "fetch-wait-2",
                        "kind": "fetch",
                        "status": "in_progress",
                        "title": "Fetch documentation",
                        "rawInput": {{"url": long_url}}
                    }}
                }}
            }})
            url_release = release_file + ".url"
            deadline = time.monotonic() + 5.0
            while not os.path.exists(url_release) and time.monotonic() < deadline:
                time.sleep(0.03)
            emit({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": session_id,
                    "update": {{
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "fetch-wait-2",
                        "status": "completed"
                    }}
                }}
            }})
            emit({{"jsonrpc": "2.0", "id": mid, "result": {{"stopReason": "end_turn"}}}})
    elif method == "session/close":
        emit({{"jsonrpc": "2.0", "id": mid, "result": {{}}}})
        break
"#,
        ),
    );

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "agy-media-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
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
            "id": "agy-media-1",
            "providerKind": "agy",
            "label": "AGY Media",
            "enabled": true,
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-media-1"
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
            "accountId": "agy-media-1",
            "autonomy": "full",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await
    .expect("create agy session");
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (st, msg1) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "첫번째 글 기록",
                "attachments": [{
                    "type": "image",
                    "name": "diagram.png",
                    "mediaType": "image/png",
                    "source": { "type": "base64", "data": png_b64 },
                }],
            },
            "clientMessageId": "agy-media-m1",
        })),
    )
    .await
    .expect("send turn 1");
    assert!(st.is_success(), "{st} {msg1}");
    let snap1 = wait_for_session_idle(port, &sid, 1).await;
    assert_eq!(snap1["session"]["resumeToken"], "agy-media-s1");
    let att_dir =
        af_desk_server::chat_attachments::session_attachments_dir_if_exists(&data_dir, &sid)
            .expect("session attachment dir exists");
    let saved_files: Vec<(PathBuf, Vec<u8>)> = fs::read_dir(&att_dir)
        .expect("read att dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .map(|p| {
            let bytes = fs::read(&p).expect("read saved image");
            (p, bytes)
        })
        .collect();
    assert!(!saved_files.is_empty(), "expected saved image file on disk");

    let (st, msg2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": {
                "text": "그림 더 보내기",
                "attachments": [{
                    "type": "image",
                    "name": "diagram2.png",
                    "mediaType": "image/png",
                    "source": { "type": "base64", "data": png_b64 },
                }],
            },
            "clientMessageId": "agy-media-m2",
        })),
    )
    .await
    .expect("send turn 2");
    assert!(st.is_success(), "{st} {msg2}");
    let snap2 = wait_for_session_idle(port, &sid, 2).await;
    assert!(
        snap2["session"]["resumeToken"].is_null(),
        "resumeToken must be cleared after inline_media_budget_exceeded: {}",
        snap2["session"]
    );
    let err_item = snap2["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|entry| entry["item"]["kind"] == "error")
        .expect("error item for turn 2");
    assert_eq!(
        err_item["item"]["error"]["code"], "inline_media_budget_exceeded",
        "{err_item}"
    );
    assert_eq!(
        err_item["item"]["error"]["retryable"],
        json!(false),
        "{err_item}"
    );
    let err_msg = err_item["item"]["error"]["message"]
        .as_str()
        .expect("error message");
    assert!(
        err_msg.contains("그림")
            && err_msg.contains("한도")
            && err_msg.contains("자동으로 다시 보내지 않았습니다"),
        "expected Korean inline media budget guidance, got: {err_msg}"
    );
    let state_after_t2: Value =
        serde_json::from_str(&fs::read_to_string(capture_dir.join("state.json")).expect("state"))
            .expect("state json");
    assert_eq!(
        state_after_t2["prompts"], 2,
        "must not auto-resend on inline_media_budget_exceeded: {state_after_t2}"
    );
    for (path, expected_bytes) in &saved_files {
        assert_eq!(
            &fs::read(path).expect("original image still exists"),
            expected_bytes,
            "original image must be preserved: {}",
            path.display()
        );
    }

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

    let (st, msg3) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": { "text": "다음 글로 이어서" },
            "clientMessageId": "agy-media-m3",
        })),
    )
    .await
    .expect("send turn 3");
    assert!(st.is_success(), "{st} {msg3}");

    let mut saw_waiting_label: Option<String> = None;
    let mut saw_url_waiting_label: Option<String> = None;
    let url_release_file = format!("{}.url", release_file.display());
    let ws_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < ws_deadline
        && (saw_waiting_label.is_none() || saw_url_waiting_label.is_none())
    {
        let Ok(Some(Ok(Message::Text(text)))) =
            tokio::time::timeout(Duration::from_millis(200), ws.next()).await
        else {
            continue;
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        for ev in frame["events"].as_array().into_iter().flatten() {
            if ev["type"] == "agent.turn.progress"
                && ev["payload"]["sessionId"] == sid
                && let Some(label) = ev["payload"]["label"].as_str()
            {
                if saw_waiting_label.is_none()
                    && label.contains("대기")
                    && label.contains("sleep 120")
                {
                    saw_waiting_label = Some(label.to_string());
                    fs::write(&release_file, "ok").expect("release cmd-wait-1");
                } else if saw_waiting_label.is_some()
                    && saw_url_waiting_label.is_none()
                    && label.contains("조회 작업")
                    && label.contains("https://example.com/")
                {
                    saw_url_waiting_label = Some(label.to_string());
                    fs::write(&url_release_file, "ok").expect("release fetch-wait-2");
                }
            }
        }
    }
    let _ = fs::write(&release_file, "ok");
    let _ = fs::write(&url_release_file, "ok");

    let snap3 = wait_for_session_idle(port, &sid, 3).await;
    let waiting_label = saw_waiting_label.expect("expected waiting child command progress event");
    assert!(
        waiting_label.contains("응답 출력 후 남은 명령 완료 대기 중"),
        "expected post-answer waiting label, got: {waiting_label}"
    );
    assert!(
        !waiting_label.contains("sk-ant-secret1234567890abcdef"),
        "waiting label must redact syntax secrets: {waiting_label}"
    );
    assert!(
        !waiting_label.contains("violet-harbor-lantern"),
        "waiting label must redact KnownSecrets values: {waiting_label}"
    );
    let url_waiting_label =
        saw_url_waiting_label.expect("expected waiting fetch url progress event");
    assert!(
        url_waiting_label.contains("응답 출력 후 남은 조회 작업 완료 대기 중"),
        "expected post-answer fetch waiting label, got: {url_waiting_label}"
    );
    assert!(
        !url_waiting_label.contains("violet-harbor-lantern")
            && !url_waiting_label.contains("violet-har"),
        "url waiting label must redact secret spanning char 120 before truncation: {url_waiting_label}"
    );

    let turn3_rec: Value =
        serde_json::from_str(&fs::read_to_string(capture_dir.join("turn-3.json")).expect("t3"))
            .expect("t3 json");
    let turn3_methods: Vec<&str> = turn3_rec["methods"]
        .as_array()
        .expect("methods")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        turn3_methods.contains(&"session/new")
            && !turn3_methods.contains(&"session/load")
            && !turn3_methods.contains(&"session/resume"),
        "turn 3 must start a fresh agy session: {turn3_methods:?}"
    );
    let turn3_blocks = turn3_rec["prompt"]
        .as_array()
        .expect("turn 3 prompt blocks");
    assert!(
        turn3_blocks.iter().all(|b| b["type"] != "image"),
        "turn 3 must not send image blocks: {turn3_blocks:?}"
    );
    let turn3_text = turn3_blocks
        .iter()
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        turn3_text.contains("첫번째 글 기록")
            && turn3_text.contains("첫번째 답변")
            && turn3_text.contains("그림 더 보내기")
            && turn3_text.contains("Previous images were omitted"),
        "turn 3 must carry text history including failed turn 2 user text and omission note: {turn3_text}"
    );
    assert!(
        !turn3_text.contains("[Attachments:"),
        "turn 3 text-only handoff must omit prior attachment lines: {turn3_text}"
    );

    let items3 = snap3["items"].as_array().expect("items3");
    let notice = items3
        .iter()
        .find(|entry| {
            entry["item"]["kind"] == "notice" && entry["item"]["code"] == "inline_media_omitted"
        })
        .expect("expected inline_media_omitted notice item");
    assert!(
        notice["item"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("이전 그림") && m.contains("글 기록")),
        "unexpected notice: {notice}"
    );
    assert!(
        items3
            .iter()
            .any(|entry| entry["item"]["kind"] == "user_message"
                && entry["item"]["input"]["attachments"][0]["name"] == "diagram.png"),
        "DB attachment record for turn 1 must remain intact"
    );
    assert!(
        items3
            .iter()
            .any(|entry| entry["item"]["kind"] == "assistant_message"
                && entry["item"]["text"] == "글 기록으로 이어진 답변"),
        "turn 3 must complete cleanly without killing the waiting child process"
    );
    for (path, expected_bytes) in &saved_files {
        assert_eq!(
            &fs::read(path).expect("original image still exists after turn 3"),
            expected_bytes
        );
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
