#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "work-items-e2e-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-work-items-{label}-{}-{seq}-{nanos}",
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

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), String> {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let body_bytes = match body {
        Some(v) => serde_json::to_vec(&v).expect("encode json"),
        None => Vec::new(),
    };
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");

    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| format!("send: {e}"))?;
    let status = resp.status();
    let collected = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("collect: {e}"))?
        .to_bytes();
    let parsed = if collected.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&collected)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&collected).into_owned()))
    };
    Ok((status, parsed))
}

async fn spawn_server_subprocess(
    root: &Path,
    fake_provider_bin: &Path,
    class_b_off: bool,
) -> ChildServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut cmd = Command::new(bin);
    cmd.env("AFDESK_TEST_PROVIDER_BIN", fake_provider_bin)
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
        .stderr(Stdio::piped());
    if class_b_off {
        cmd.env("AFDESK_B_OFF", "1");
    } else {
        cmd.env_remove("AFDESK_B_OFF");
    }

    let mut child = cmd.spawn().expect("spawn af-desk-server subprocess");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut srv = ChildServer { child, port: 0 };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok((status, _)) = http_req(srv.port, Method::GET, "/api/health", None).await
            && status == StatusCode::OK
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy on port {}",
            srv.port
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

fn write_recording_fake_claude(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let calls_dir = root.join("calls");
    fs::create_dir_all(&calls_dir).expect("calls dir");
    let mode_file = root.join("cli-mode.txt");
    fs::write(&mode_file, "normal").expect("init mode");

    let script_path = root.join("bin/claude");
    let script = format!(
        r#"#!/bin/sh
set -eu
CALLS_DIR="{calls_dir}"
MODE_FILE="{mode_file}"
COUNT_FILE="$CALLS_DIR/count"
SEQ=1
if [ -f "$COUNT_FILE" ]; then
  SEQ=$(( $(cat "$COUNT_FILE") + 1 ))
fi
echo "$SEQ" > "$COUNT_FILE"
PROMPT=""
CAPTURE_NEXT=0
for arg in "$@"; do
  if [ "$CAPTURE_NEXT" -eq 1 ]; then
    PROMPT="$arg"
    CAPTURE_NEXT=0
  elif [ "$arg" = "-p" ] || [ "$arg" = "--print" ]; then
    CAPTURE_NEXT=1
  fi
done
printf '%s' "$PROMPT" > "$CALLS_DIR/call-$SEQ.prompt"
MODE="normal"
if [ -f "$MODE_FILE" ]; then
  MODE=$(cat "$MODE_FILE")
fi
if [ "$MODE" = "auto_compact_token_drop_no_resume" ]; then
  printf '{{"type":"assistant","message":{{"id":"msg-drop-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":28000,"output_tokens":300,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","result":"ok-drop-%s","usage":{{"input_tokens":28000,"output_tokens":300}}}}\n' "$SEQ"
elif [ "$MODE" = "auto_compact_boundary_no_resume" ]; then
  printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":118000}}}}\n'
  printf '{{"type":"assistant","message":{{"id":"msg-bound-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":34000,"output_tokens":250,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","result":"ok-bound-%s","usage":{{"input_tokens":34000,"output_tokens":250}}}}\n' "$SEQ"
elif [ "$MODE" = "failed_after_compact_boundary" ]; then
  printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":120000}}}}\n'
  printf '{{"type":"assistant","message":{{"id":"msg-fail-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":32000,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  exit 1
elif [ "$MODE" = "normal_no_resume" ]; then
  printf '{{"type":"assistant","message":{{"id":"msg-norm-nr-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":120000,"output_tokens":400,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","result":"ok-norm-nr-%s","usage":{{"input_tokens":120000,"output_tokens":400}}}}\n' "$SEQ"
else
  printf '{{"type":"assistant","message":{{"id":"msg-norm-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":120000,"output_tokens":400,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","session_id":"fake-resume-1","result":"ok-norm-%s","usage":{{"input_tokens":120000,"output_tokens":400}}}}\n' "$SEQ"
fi
"#,
        calls_dir = calls_dir.display(),
        mode_file = mode_file.display()
    );
    write_executable(&script_path, &script);
    (script_path, calls_dir, mode_file)
}

async fn wait_for_prompt_file(calls_dir: &Path, seq: usize) -> String {
    let target = calls_dir.join(format!("call-{seq}.prompt"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if target.is_file() {
            return fs::read_to_string(&target).expect("read prompt file");
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for prompt file {}",
            target.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_session_idle(port: u16, session_id: &str, allow_error: bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (status, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await
        .expect("fetch snapshot");
        assert_eq!(status, StatusCode::OK);
        match snap["session"]["status"].as_str() {
            Some("idle") => return snap,
            Some("error" | "failed") if allow_error => return snap,
            Some(st @ ("error" | "failed")) => {
                panic!("session {session_id} entered unexpected terminal status '{st}': {snap}");
            }
            _ => {}
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id} to become idle: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn extract_open_work_items_block(prompt: &str) -> &str {
    let start = prompt
        .find("[Open Work Items]")
        .expect("prompt must contain [Open Work Items]");
    let tail = &prompt[start..];
    match tail.find("\n\n") {
        Some(end) => &tail[..end],
        None => tail,
    }
}

#[tokio::test]
async fn adversarial_compaction_e2e_preserves_open_work_items_and_blocks_false_completion() {
    let root = unique_temp_dir("compaction-e2e");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let (fake_claude, calls_dir, mode_file) = write_recording_fake_claude(&root);
    let srv = spawn_server_subprocess(&root, &fake_claude, false).await;

    let (st_plain, plain_created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Plain chat"
        })),
    )
    .await
    .expect("create plain session");
    assert_eq!(st_plain, StatusCode::CREATED);
    let plain_sid = plain_created["sessionId"].as_str().unwrap().to_string();

    let (st_p1, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{plain_sid}/messages"),
        Some(json!({ "text": "Plain turn one" })),
    )
    .await
    .expect("send plain turn 1");
    assert_eq!(st_p1, StatusCode::OK);
    let p1 = wait_for_prompt_file(&calls_dir, 1).await;
    wait_for_session_idle(srv.port, &plain_sid, false).await;
    assert!(p1.contains("Plain turn one"));
    assert!(!p1.contains("[Open Work Items]"));

    let (st_p2, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{plain_sid}/messages"),
        Some(json!({ "text": "Plain turn two" })),
    )
    .await
    .expect("send plain turn 2");
    assert_eq!(st_p2, StatusCode::OK);
    let p2 = wait_for_prompt_file(&calls_dir, 2).await;
    wait_for_session_idle(srv.port, &plain_sid, false).await;
    assert!(p2.contains("Plain turn two"));
    assert!(
        !p2.contains("[Open Work Items]"),
        "ordinary chat with 0 open work items must receive 0 injected bytes: {p2}"
    );

    let (st_sess, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Adversarial compaction ledger"
        })),
    )
    .await
    .expect("create ledger session");
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let initial_four = [
        ("wi-1", 1, "DB 스키마 작성", "CHECK 제약 유지"),
        ("wi-2", 1, "레거시 로그 삭제", "보존 기간 7일 미만만"),
        ("wi-3", 1, "REST 엔드포인트 구현", "허위 완료는 반드시 HTTP 400"),
        ("wi-4", 1, "컴팩션 재주입 경계", "상한 1536 바이트 이하"),
    ];
    for (id, seq, title, constraint) in initial_four {
        let (st, resp) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "id": id,
                "originTurnSeq": seq,
                "title": title,
                "verbatimConstraint": constraint
            })),
        )
        .await
        .expect("create work item");
        assert_eq!(st, StatusCode::CREATED, "resp={resp}");
    }

    let (st_mcp_add, mcp_add) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-5",
                    "originTurnSeq": 1,
                    "title": "스레드 체크리스트 바",
                    "verbatimConstraint": "raw hex 0건 + nowrap 필수"
                }
            }
        })),
    )
    .await
    .expect("mcp upsert wi-5");
    assert_eq!(st_mcp_add, StatusCode::OK, "mcp_add={mcp_add}");

    let (st_list, listed) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items"),
        None,
    )
    .await
    .expect("list work items");
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(listed["workItems"].as_array().unwrap().len(), 5);

    let (st_bad_json, bad_json) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "title": "Bad status type",
            "status": 123
        })),
    )
    .await
    .expect("send non-string status");
    assert_eq!(st_bad_json, StatusCode::BAD_REQUEST, "resp={bad_json}");

    let (st_fake_rest, fake_rest) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-1"),
        Some(json!({ "status": "verified_done" })),
    )
    .await
    .expect("attempt false completion via REST");
    assert_eq!(st_fake_rest, StatusCode::BAD_REQUEST, "resp={fake_rest}");
    assert_eq!(
        fake_rest["error"]["code"].as_str(),
        Some("evidence_required_for_completion")
    );

    let (st_fake_mcp, fake_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "verified_done",
                    "evidenceRef": "cargo test -p af-desk-db PASS"
                }
            }
        })),
    )
    .await
    .expect("attempt self-reported completion via MCP");
    assert_eq!(st_fake_mcp, StatusCode::FORBIDDEN, "resp={fake_mcp}");
    assert_eq!(
        fake_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_user_only_status")
    );

    let (st_spoof_mcp, spoof_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 111,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "verified_done",
                    "evidenceRef": "user_confirmed"
                }
            }
        })),
    )
    .await
    .expect("attempt user_confirmed spoof via MCP");
    assert_eq!(st_spoof_mcp, StatusCode::FORBIDDEN, "resp={spoof_mcp}");
    assert_eq!(
        spoof_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_user_confirmed_forbidden")
    );

    let (st_drop_mcp, drop_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 112,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-2",
                    "status": "dropped_by_user"
                }
            }
        })),
    )
    .await
    .expect("attempt dropped_by_user via MCP");
    assert_eq!(st_drop_mcp, StatusCode::FORBIDDEN, "resp={drop_mcp}");
    assert_eq!(
        drop_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_user_only_status")
    );

    let (st_mut_c_mcp, mut_c_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 113,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-5",
                    "title": "스레드 체크리스트 바",
                    "verbatimConstraint": "완화된 제약"
                }
            }
        })),
    )
    .await
    .expect("attempt verbatimConstraint overwrite via MCP");
    assert_eq!(st_mut_c_mcp, StatusCode::FORBIDDEN, "resp={mut_c_mcp}");
    assert_eq!(
        mut_c_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_constraint_immutable")
    );

    let (st_done, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-1"),
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "cargo test -p af-desk-db PASS"
        })),
    )
    .await
    .expect("verify wi-1 with evidence");
    assert_eq!(st_done, StatusCode::OK);

    let (st_reopen_mcp, reopen_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 114,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "open"
                }
            }
        })),
    )
    .await
    .expect("attempt terminal reopen via MCP");
    assert_eq!(st_reopen_mcp, StatusCode::FORBIDDEN, "resp={reopen_mcp}");
    assert_eq!(
        reopen_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_terminal_status_locked")
    );

    let (st_mutate_term_mcp, mutate_term_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 115,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-1",
                    "title": "Overwritten terminal title",
                    "status": "verified_done",
                    "evidenceRef": "tampered"
                }
            }
        })),
    )
    .await
    .expect("attempt terminal field overwrite via MCP");
    assert_eq!(
        st_mutate_term_mcp,
        StatusCode::FORBIDDEN,
        "resp={mutate_term_mcp}"
    );
    assert_eq!(
        mutate_term_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_terminal_status_locked")
    );

    let (st_drop, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-2"),
        Some(json!({
            "status": "dropped_by_user"
        })),
    )
    .await
    .expect("drop wi-2 via REST user route");
    assert_eq!(st_drop, StatusCode::OK);

    let (st_prog, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-3"),
        Some(json!({ "status": "in_progress" })),
    )
    .await
    .expect("set wi-3 in_progress");
    assert_eq!(st_prog, StatusCode::OK);

    let (st_blk, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-4"),
        Some(json!({ "status": "blocked" })),
    )
    .await
    .expect("set wi-4 blocked");
    assert_eq!(st_blk, StatusCode::OK);

    fs::write(&mode_file, "normal_no_resume").expect("set normal_no_resume mode");
    let (st_t1, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Start executing the 5-item plan" })),
    )
    .await
    .expect("send turn 1");
    assert_eq!(st_t1, StatusCode::OK);
    let _ = wait_for_prompt_file(&calls_dir, 3).await;
    wait_for_session_idle(srv.port, &sid, false).await;

    for (id, title, constraint) in [
        ("wi-6", "오토 컴팩션 토큰 급감 감지", "35% 이상 급감 시 재주입"),
        ("wi-7", "스냅샷 하위 호환 검증", "serde(default) workItems 유지"),
    ] {
        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "id": id,
                "originTurnSeq": 2,
                "title": title,
                "verbatimConstraint": constraint
            })),
        )
        .await
        .expect("add mid-session requirement");
        assert_eq!(st, StatusCode::CREATED);
    }

    let (st_compact, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await
    .expect("trigger /compact");
    assert_eq!(st_compact, StatusCode::OK);

    fs::write(&mode_file, "auto_compact_token_drop_no_resume").expect("set token drop mode");
    let (st_t2, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Continue right after manual compact" })),
    )
    .await
    .expect("send post-compact turn 2");
    assert_eq!(st_t2, StatusCode::OK);
    let post_compact_prompt = wait_for_prompt_file(&calls_dir, 4).await;
    wait_for_session_idle(srv.port, &sid, false).await;

    let expected_open = [
        ("wi-3", "REST 엔드포인트 구현", "허위 완료는 반드시 HTTP 400"),
        ("wi-4", "컴팩션 재주입 경계", "상한 1536 바이트 이하"),
        ("wi-5", "스레드 체크리스트 바", "raw hex 0건 + nowrap 필수"),
        ("wi-6", "오토 컴팩션 토큰 급감 감지", "35% 이상 급감 시 재주입"),
        ("wi-7", "스냅샷 하위 호환 검증", "serde(default) workItems 유지"),
    ];
    let forbidden_closed = [
        ("wi-1", "DB 스키마 작성", "CHECK 제약 유지"),
        ("wi-2", "레거시 로그 삭제", "보존 기간 7일 미만만"),
    ];

    let assert_prompt_matches_open_ledger = |label: &str, prompt: &str| {
        let block = extract_open_work_items_block(prompt);
        assert!(
            block.len() <= 1_536,
            "{label}: [Open Work Items] exceeded 1536 bytes ({}): {block}",
            block.len()
        );
        for (id, title, constraint) in expected_open {
            assert!(block.contains(id), "{label}: missing id {id} in {block}");
            assert!(
                block.contains(title),
                "{label}: missing title {title} in {block}"
            );
            assert!(
                block.contains(constraint),
                "{label}: missing verbatim constraint {constraint} in {block}"
            );
        }
        for (id, title, constraint) in forbidden_closed {
            assert!(
                !prompt.contains(id),
                "{label}: closed item id {id} leaked into {prompt}"
            );
            assert!(
                !prompt.contains(title),
                "{label}: closed item title {title} leaked into {prompt}"
            );
            assert!(
                !prompt.contains(constraint),
                "{label}: closed item constraint {constraint} leaked into {prompt}"
            );
        }
    };

    assert_prompt_matches_open_ledger("post-manual-compact", &post_compact_prompt);

    fs::write(&mode_file, "auto_compact_boundary_no_resume").expect("set compact_boundary mode");
    let (st_t3, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Continue after CLI token-drop auto-compaction" })),
    )
    .await
    .expect("send turn 3 after token drop");
    assert_eq!(st_t3, StatusCode::OK);
    let post_token_drop_prompt = wait_for_prompt_file(&calls_dir, 5).await;
    let snap_after_t3 = wait_for_session_idle(srv.port, &sid, false).await;
    assert!(
        snap_after_t3["session"]["resumeToken"].is_null(),
        "resumeToken must stay null so Turn 3 proves token-drop detection alone triggered reinjection"
    );
    assert_prompt_matches_open_ledger("post-auto-compact-token-drop", &post_token_drop_prompt);

    fs::write(&mode_file, "normal").expect("restore normal mode with resume token");
    let (st_t4, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Continue after CLI compact_boundary event" })),
    )
    .await
    .expect("send turn 4 after compact_boundary");
    assert_eq!(st_t4, StatusCode::OK);
    let post_boundary_prompt = wait_for_prompt_file(&calls_dir, 6).await;
    let final_snap = wait_for_session_idle(srv.port, &sid, false).await;
    assert_prompt_matches_open_ledger("post-compact-boundary", &post_boundary_prompt);
    assert_eq!(
        final_snap["session"]["resumeToken"].as_str(),
        Some("fake-resume-1"),
        "Turn 4 establishes resumeToken so Turn 5 proves unchanged resumed turns inject 0 bytes"
    );

    assert_eq!(
        final_snap["workItems"].as_array().map(Vec::len),
        Some(7),
        "snapshot must include all 7 work items"
    );

    let (st_t5_unchanged, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Unchanged resumed turn should skip redundant block" })),
    )
    .await
    .expect("send unchanged resumed turn 5");
    assert_eq!(st_t5_unchanged, StatusCode::OK);
    let turn5_unchanged_prompt = wait_for_prompt_file(&calls_dir, 7).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    assert!(
        !turn5_unchanged_prompt.contains("[Open Work Items]"),
        "ordinary unchanged resumed turn must inject 0 bytes of [Open Work Items]: {turn5_unchanged_prompt}"
    );

    let (st_confirm, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-3"),
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "user_confirmed"
        })),
    )
    .await
    .expect("user confirm wi-3");
    assert_eq!(st_confirm, StatusCode::OK);

    let (st_t6_changed, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Finish remaining four items after digest change" })),
    )
    .await
    .expect("send turn 6 after work item change");
    assert_eq!(st_t6_changed, StatusCode::OK);
    let turn6_prompt = wait_for_prompt_file(&calls_dir, 8).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    let turn6_block = extract_open_work_items_block(&turn6_prompt);
    assert!(!turn6_block.contains("wi-3"));
    assert!(turn6_block.contains("wi-4"));
    assert!(turn6_block.contains("wi-7"));

    let (st_t7_unchanged, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Another unchanged resumed turn" })),
    )
    .await
    .expect("send unchanged turn 7");
    assert_eq!(st_t7_unchanged, StatusCode::OK);
    let turn7_prompt = wait_for_prompt_file(&calls_dir, 9).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    assert!(
        !turn7_prompt.contains("[Open Work Items]"),
        "second unchanged resumed turn must also inject 0 bytes: {turn7_prompt}"
    );

    fs::write(&mode_file, "failed_after_compact_boundary").expect("set failed boundary mode");
    let (st_t8_fail, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Turn that fails after compact_boundary" })),
    )
    .await
    .expect("send failing boundary turn 8");
    assert_eq!(st_t8_fail, StatusCode::OK);
    let _ = wait_for_prompt_file(&calls_dir, 10).await;
    wait_for_session_idle(srv.port, &sid, true).await;

    fs::write(&mode_file, "normal").expect("restore normal mode");
    let (st_t9_recover, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Recover after failed compact_boundary turn" })),
    )
    .await
    .expect("send recovery turn 9");
    assert_eq!(st_t9_recover, StatusCode::OK);
    let turn9_prompt = wait_for_prompt_file(&calls_dir, 11).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    let turn9_block = extract_open_work_items_block(&turn9_prompt);
    assert!(turn9_block.contains("wi-4"));
    assert!(turn9_block.contains("wi-7"));

    let (st_arch_sess, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        Some(json!({})),
    )
    .await
    .expect("archive session");
    assert_eq!(st_arch_sess, StatusCode::OK);

    let (st_arch_get, arch_get) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items"),
        None,
    )
    .await
    .expect("list archived session work items");
    assert_eq!(st_arch_get, StatusCode::OK);
    assert_eq!(arch_get["workItems"].as_array().map(Vec::len), Some(7));

    let (st_arch_post, arch_post) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({ "id": "wi-blocked-post", "title": "Cannot write archived" })),
    )
    .await
    .expect("post to archived session");
    assert_eq!(st_arch_post, StatusCode::CONFLICT, "resp={arch_post}");
    assert_eq!(
        arch_post["error"]["code"].as_str(),
        Some("session_archived")
    );

    let (st_arch_patch, arch_patch) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-4"),
        Some(json!({ "status": "open" })),
    )
    .await
    .expect("patch archived session");
    assert_eq!(st_arch_patch, StatusCode::CONFLICT, "resp={arch_patch}");
    assert_eq!(
        arch_patch["error"]["code"].as_str(),
        Some("session_archived")
    );

    let (st_arch_mcp_upsert, arch_mcp_upsert) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-mcp-archived",
                    "title": "Cannot write archived via MCP"
                }
            }
        })),
    )
    .await
    .expect("mcp upsert on archived session");
    assert_eq!(
        st_arch_mcp_upsert,
        StatusCode::CONFLICT,
        "resp={arch_mcp_upsert}"
    );
    assert_eq!(
        arch_mcp_upsert["error"]["data"]["code"].as_str(),
        Some("session_archived")
    );

    let proj_dir = root.join("archived-project-ws");
    fs::create_dir_all(&proj_dir).expect("create project dir");
    let (st_proj, proj_created) = http_req(
        srv.port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Archived Project E2E",
            "path": proj_dir.to_str().unwrap()
        })),
    )
    .await
    .expect("create project");
    assert_eq!(st_proj, StatusCode::CREATED, "resp={proj_created}");
    let proj_id = proj_created["project"]["id"]
        .as_str()
        .or_else(|| proj_created["projectId"].as_str())
        .or_else(|| proj_created["id"].as_str())
        .unwrap_or_else(|| panic!("missing project id in {proj_created}"))
        .to_string();

    let (st_psess, psess_created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": proj_dir.to_str().unwrap(),
            "projectId": proj_id,
            "title": "Project session"
        })),
    )
    .await
    .expect("create project session");
    assert_eq!(st_psess, StatusCode::CREATED, "resp={psess_created}");
    let psid = psess_created["sessionId"].as_str().unwrap().to_string();

    let (st_pwi, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{psid}/work-items"),
        Some(json!({ "id": "wi-p1", "title": "Project item" })),
    )
    .await
    .expect("create project work item");
    assert_eq!(st_pwi, StatusCode::CREATED);

    let (st_del_proj, _) = http_req(
        srv.port,
        Method::DELETE,
        &format!("/api/projects/{proj_id}"),
        None,
    )
    .await
    .expect("archive project");
    assert_eq!(st_del_proj, StatusCode::OK);

    let (st_pget, pget) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{psid}/work-items"),
        None,
    )
    .await
    .expect("read archived project work items");
    assert_eq!(st_pget, StatusCode::OK);
    assert_eq!(pget["workItems"].as_array().map(Vec::len), Some(1));

    let (st_ppatch, ppatch) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{psid}/work-items/wi-p1"),
        Some(json!({ "status": "in_progress" })),
    )
    .await
    .expect("patch archived project work item");
    assert_eq!(st_ppatch, StatusCode::CONFLICT, "resp={ppatch}");
    assert_eq!(ppatch["error"]["code"].as_str(), Some("session_archived"));

    let (st_pmcp, pmcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 202,
            "method": "tools/call",
            "params": {
                "name": "desk.session.work_items.transition",
                "arguments": {
                    "sessionId": psid,
                    "itemId": "wi-p1",
                    "status": "in_progress"
                }
            }
        })),
    )
    .await
    .expect("mcp transition on archived project");
    assert_eq!(st_pmcp, StatusCode::CONFLICT, "resp={pmcp}");
    assert_eq!(pmcp["error"]["data"]["code"].as_str(), Some("session_archived"));
}

#[tokio::test]
async fn class_b_off_suppresses_work_item_reinjection_while_preserving_class_a_api() {
    let root = unique_temp_dir("class-b-off");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let (fake_claude, calls_dir, mode_file) = write_recording_fake_claude(&root);
    let srv = spawn_server_subprocess(&root, &fake_claude, true).await;

    let (st_sess, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Class B Off Check"
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st_add, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-b-off",
            "originTurnSeq": 1,
            "title": "Class A must still persist",
            "verbatimConstraint": "CLASS_B_OFF_SENTINEL_CONSTRAINT"
        })),
    )
    .await
    .expect("create work item under AFDESK_B_OFF=1");
    assert_eq!(st_add, StatusCode::CREATED);

    let (st_fake, fake_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-b-off"),
        Some(json!({ "status": "verified_done" })),
    )
    .await
    .expect("false completion check under AFDESK_B_OFF=1");
    assert_eq!(st_fake, StatusCode::BAD_REQUEST);
    assert_eq!(
        fake_resp["error"]["code"].as_str(),
        Some("evidence_required_for_completion")
    );

    let (st_snap, snap) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("snapshot under AFDESK_B_OFF=1");
    assert_eq!(st_snap, StatusCode::OK);
    assert_eq!(snap["workItems"].as_array().map(Vec::len), Some(1));

    let (st_compact, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await
    .expect("compact under AFDESK_B_OFF=1");
    assert_eq!(st_compact, StatusCode::OK);

    fs::write(&mode_file, "auto_compact_boundary_no_resume").expect("set boundary mode");
    let (st_m1, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Proceed after compact with Class B off" })),
    )
    .await
    .expect("send turn 1");
    assert_eq!(st_m1, StatusCode::OK);
    let p1 = wait_for_prompt_file(&calls_dir, 1).await;
    wait_for_session_idle(srv.port, &sid, false).await;

    assert!(p1.contains("Proceed after compact with Class B off"));
    assert!(
        !p1.contains("[Open Work Items]"),
        "AFDESK_B_OFF=1 must inject 0 bytes of [Open Work Items]: {p1}"
    );
    assert!(
        !p1.contains("CLASS_B_OFF_SENTINEL_CONSTRAINT"),
        "AFDESK_B_OFF=1 must not inject work item constraints: {p1}"
    );

    drop(srv);
    let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
        .expect("reopen sqlite db");
    let pending_flag_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM desk_flags WHERE key LIKE 'work_items_compact_pending:%'",
                [],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count pending compaction flags");
    assert_eq!(
        pending_flag_count, 0,
        "AFDESK_B_OFF=1 must perform zero desk_flags writes for work_items_compact_pending"
    );
}
