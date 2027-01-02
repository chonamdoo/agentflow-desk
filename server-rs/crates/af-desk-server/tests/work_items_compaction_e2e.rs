#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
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

async fn http_req_with_bearer(
    port: u16,
    method: Method,
    path: &str,
    bearer: &str,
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
        .header("authorization", format!("Bearer {bearer}"))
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

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), String> {
    http_req_with_bearer(port, method, path, TEST_TOKEN, body).await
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
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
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
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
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
case " $* " in
  *" --input-format stream-json "*) IFS= read -r PROMPT ;;
esac
printf '%s' "$PROMPT" > "$CALLS_DIR/call-$SEQ.prompt.tmp"
/bin/mv -f "$CALLS_DIR/call-$SEQ.prompt.tmp" "$CALLS_DIR/call-$SEQ.prompt"
MODE="normal"
if [ -f "$MODE_FILE" ]; then
  MODE=$(cat "$MODE_FILE")
fi
if [ "$MODE" = "auto_compact_token_drop" ]; then
  printf '{{"type":"assistant","message":{{"id":"msg-drop-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":28000,"output_tokens":300,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","session_id":"fake-resume-1","result":"ok-drop-%s","usage":{{"input_tokens":28000,"output_tokens":300}}}}\n' "$SEQ"
elif [ "$MODE" = "auto_compact_boundary" ]; then
  printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":118000}}}}\n'
  printf '{{"type":"assistant","message":{{"id":"msg-bound-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":34000,"output_tokens":250,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  printf '{{"type":"result","subtype":"success","session_id":"fake-resume-1","result":"ok-bound-%s","usage":{{"input_tokens":34000,"output_tokens":250}}}}\n' "$SEQ"
elif [ "$MODE" = "failed_after_compact_boundary" ]; then
  printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto","pre_tokens":120000}}}}\n'
  printf '{{"type":"assistant","message":{{"id":"msg-fail-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":32000,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
  exit 1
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
            let prompt = fs::read_to_string(&target).expect("read prompt file");
            if let Ok(frame) = serde_json::from_str::<Value>(&prompt)
                && frame["type"] == "user"
            {
                return frame["message"]["content"]
                    .as_str()
                    .expect("user prompt")
                    .to_owned();
            }
            return prompt;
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
        .unwrap_or_else(|| panic!("prompt must contain [Open Work Items]: {prompt:?}"));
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
        (
            "wi-3",
            1,
            "REST 엔드포인트 구현",
            "허위 완료는 반드시 HTTP 400",
        ),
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
                "verbatimConstraint": constraint,
                "expectedRevision": 0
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
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-5",
                    "originTurnSeq": 1,
                    "title": "스레드 체크리스트 바",
                    "verbatimConstraint": "raw hex 0건 + nowrap 필수",
                    "expectedRevision": 0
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
        Some(json!({ "status": "verified_done", "expectedRevision": 1 })),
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
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "verified_done",
                    "evidenceRef": "cargo test -p af-desk-db PASS",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("attempt self-reported completion via MCP");
    assert_eq!(st_fake_mcp, StatusCode::OK, "resp={fake_mcp}");
    assert!(fake_mcp.get("result").is_none(), "resp={fake_mcp}");
    assert_eq!(fake_mcp["error"]["code"], -32003, "resp={fake_mcp}");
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
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "verified_done",
                    "evidenceRef": "user_confirmed",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("attempt user_confirmed spoof via MCP");
    assert_eq!(st_spoof_mcp, StatusCode::OK, "resp={spoof_mcp}");
    assert!(spoof_mcp.get("result").is_none(), "resp={spoof_mcp}");
    assert_eq!(spoof_mcp["error"]["code"], -32003, "resp={spoof_mcp}");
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
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-2",
                    "status": "dropped_by_user",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("attempt dropped_by_user via MCP");
    assert_eq!(st_drop_mcp, StatusCode::OK, "resp={drop_mcp}");
    assert!(drop_mcp.get("result").is_none(), "resp={drop_mcp}");
    assert_eq!(drop_mcp["error"]["code"], -32003, "resp={drop_mcp}");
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
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-5",
                    "title": "스레드 체크리스트 바",
                    "verbatimConstraint": "완화된 제약",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("attempt verbatimConstraint overwrite via MCP");
    assert_eq!(st_mut_c_mcp, StatusCode::OK, "resp={mut_c_mcp}");
    assert!(mut_c_mcp.get("result").is_none(), "resp={mut_c_mcp}");
    assert_eq!(mut_c_mcp["error"]["code"], -32003, "resp={mut_c_mcp}");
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
            "evidenceRef": "cargo test -p af-desk-db PASS",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("verify wi-1 with evidence");
    assert_eq!(st_done, StatusCode::OK);

    let (st_reopen_missing_mcp, reopen_missing_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1131,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "open"
                }
            }
        })),
    )
    .await
    .expect("attempt terminal reopen without expectedRevision via MCP");
    assert_eq!(
        st_reopen_missing_mcp,
        StatusCode::OK,
        "resp={reopen_missing_mcp}"
    );
    assert!(reopen_missing_mcp.get("result").is_none());
    assert_eq!(reopen_missing_mcp["error"]["code"], -32009);
    assert_eq!(
        reopen_missing_mcp["error"]["data"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_reopen_stale_mcp, reopen_stale_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1132,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "open",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("attempt terminal reopen with stale expectedRevision via MCP");
    assert_eq!(
        st_reopen_stale_mcp,
        StatusCode::OK,
        "resp={reopen_stale_mcp}"
    );
    assert!(reopen_stale_mcp.get("result").is_none());
    assert_eq!(reopen_stale_mcp["error"]["code"], -32009);
    assert_eq!(
        reopen_stale_mcp["error"]["data"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_reopen_mcp, reopen_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 114,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-1",
                    "status": "open",
                    "expectedRevision": 2
                }
            }
        })),
    )
    .await
    .expect("attempt terminal reopen via MCP");
    assert_eq!(st_reopen_mcp, StatusCode::OK, "resp={reopen_mcp}");
    assert!(reopen_mcp.get("result").is_none(), "resp={reopen_mcp}");
    assert_eq!(reopen_mcp["error"]["code"], -32003, "resp={reopen_mcp}");
    assert_eq!(
        reopen_mcp["error"]["data"]["code"].as_str(),
        Some("mcp_terminal_status_locked")
    );

    let (st_upsert_term_missing_mcp, upsert_term_missing_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1141,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-1",
                    "title": "Missing revision terminal upsert"
                }
            }
        })),
    )
    .await
    .expect("attempt terminal upsert without expectedRevision via MCP");
    assert_eq!(
        st_upsert_term_missing_mcp,
        StatusCode::OK,
        "resp={upsert_term_missing_mcp}"
    );
    assert!(upsert_term_missing_mcp.get("result").is_none());
    assert_eq!(upsert_term_missing_mcp["error"]["code"], -32009);
    assert_eq!(
        upsert_term_missing_mcp["error"]["data"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_upsert_term_stale_mcp, upsert_term_stale_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1142,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-1",
                    "title": "Stale revision terminal upsert",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("attempt terminal upsert with stale expectedRevision via MCP");
    assert_eq!(
        st_upsert_term_stale_mcp,
        StatusCode::OK,
        "resp={upsert_term_stale_mcp}"
    );
    assert!(upsert_term_stale_mcp.get("result").is_none());
    assert_eq!(upsert_term_stale_mcp["error"]["code"], -32009);
    assert_eq!(
        upsert_term_stale_mcp["error"]["data"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_upsert_term_match_mcp, upsert_term_match_mcp) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1143,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-1",
                    "title": "Matching revision terminal upsert",
                    "expectedRevision": 2
                }
            }
        })),
    )
    .await
    .expect("attempt terminal upsert with matching expectedRevision via MCP");
    assert_eq!(
        st_upsert_term_match_mcp,
        StatusCode::OK,
        "resp={upsert_term_match_mcp}"
    );
    assert!(upsert_term_match_mcp.get("result").is_none());
    assert_eq!(upsert_term_match_mcp["error"]["code"], -32003);
    assert_eq!(
        upsert_term_match_mcp["error"]["data"]["code"].as_str(),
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
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "sessionId": sid,
                    "id": "wi-1",
                    "title": "Overwritten terminal title",
                    "status": "verified_done",
                    "evidenceRef": "tampered",
                    "expectedRevision": 2
                }
            }
        })),
    )
    .await
    .expect("attempt terminal field overwrite via MCP");
    assert_eq!(st_mutate_term_mcp, StatusCode::OK, "resp={mutate_term_mcp}");
    assert!(
        mutate_term_mcp.get("result").is_none(),
        "resp={mutate_term_mcp}"
    );
    assert_eq!(
        mutate_term_mcp["error"]["code"], -32003,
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
            "status": "dropped_by_user",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("drop wi-2 via REST user route");
    assert_eq!(st_drop, StatusCode::OK);

    let (st_prog, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-3"),
        Some(json!({ "status": "in_progress", "expectedRevision": 1 })),
    )
    .await
    .expect("set wi-3 in_progress");
    assert_eq!(st_prog, StatusCode::OK);

    let (st_blk, _) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-4"),
        Some(json!({ "status": "blocked", "expectedRevision": 1 })),
    )
    .await
    .expect("set wi-4 blocked");
    assert_eq!(st_blk, StatusCode::OK);

    fs::write(&mode_file, "normal").expect("set normal mode with resume token");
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
    let snap_after_t1 = wait_for_session_idle(srv.port, &sid, false).await;
    assert_eq!(
        snap_after_t1["session"]["resumeToken"].as_str(),
        Some("fake-resume-1"),
        "Turn 1 must establish resumeToken so subsequent turns run as resumed turns"
    );

    for (id, title, constraint) in [
        (
            "wi-6",
            "오토 컴팩션 토큰 급감 감지",
            "35% 이상 급감 시 재주입",
        ),
        (
            "wi-7",
            "스냅샷 하위 호환 검증",
            "serde(default) workItems 유지",
        ),
    ] {
        let (st, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "id": id,
                "originTurnSeq": 2,
                "title": title,
                "verbatimConstraint": constraint,
                "expectedRevision": 0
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
    let snap_after_t2 = wait_for_session_idle(srv.port, &sid, false).await;
    assert_eq!(
        snap_after_t2["session"]["resumeToken"].as_str(),
        Some("fake-resume-1"),
        "Turn 2 must preserve identical resumeToken so Turn 3 proves context_token_drop alone triggers reinjection"
    );

    let expected_open = [
        (
            "wi-3",
            "REST 엔드포인트 구현",
            "허위 완료는 반드시 HTTP 400",
        ),
        ("wi-4", "컴팩션 재주입 경계", "상한 1536 바이트 이하"),
        ("wi-5", "스레드 체크리스트 바", "raw hex 0건 + nowrap 필수"),
        (
            "wi-6",
            "오토 컴팩션 토큰 급감 감지",
            "35% 이상 급감 시 재주입",
        ),
        (
            "wi-7",
            "스냅샷 하위 호환 검증",
            "serde(default) workItems 유지",
        ),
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

    fs::write(&mode_file, "auto_compact_token_drop").expect("set token drop mode");
    let (st_drop_turn, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Resumed turn whose context tokens drop" })),
    )
    .await
    .expect("send resumed turn with token drop");
    assert_eq!(st_drop_turn, StatusCode::OK);
    let token_drop_turn_prompt = wait_for_prompt_file(&calls_dir, 5).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    assert!(
        !token_drop_turn_prompt.contains("[Open Work Items]"),
        "an unchanged resumed turn must inject 0 bytes: {token_drop_turn_prompt}"
    );

    fs::write(&mode_file, "auto_compact_boundary").expect("set compact_boundary mode");
    let (st_t3, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Continue after CLI token-drop auto-compaction" })),
    )
    .await
    .expect("send turn 3 after token drop");
    assert_eq!(st_t3, StatusCode::OK);
    let post_token_drop_prompt = wait_for_prompt_file(&calls_dir, 6).await;
    let snap_after_t3 = wait_for_session_idle(srv.port, &sid, false).await;
    let notices = snap_after_t3["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["item"]["code"] == "provider_compaction")
        .collect::<Vec<_>>();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0]["item"]["data"]["estimated"], false);
    assert_eq!(
        snap_after_t3["session"]["resumeToken"].as_str(),
        Some("fake-resume-1"),
        "resumeToken must remain Some(fake-resume-1) with unchanged digest so Turn 3 proves context_token_drop alone triggered reinjection"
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
    let post_boundary_prompt = wait_for_prompt_file(&calls_dir, 7).await;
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
    let turn5_unchanged_prompt = wait_for_prompt_file(&calls_dir, 8).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    assert!(
        turn5_unchanged_prompt.contains("Unchanged resumed turn should skip redundant block"),
        "{turn5_unchanged_prompt}"
    );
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
            "evidenceRef": "user_confirmed",
            "expectedRevision": 2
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
    let turn6_prompt = wait_for_prompt_file(&calls_dir, 9).await;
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
    let turn7_prompt = wait_for_prompt_file(&calls_dir, 10).await;
    wait_for_session_idle(srv.port, &sid, false).await;
    assert!(
        turn7_prompt.contains("Another unchanged resumed turn"),
        "{turn7_prompt}"
    );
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
    let _ = wait_for_prompt_file(&calls_dir, 11).await;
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
    let turn9_prompt = wait_for_prompt_file(&calls_dir, 12).await;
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
                "name": "desk_session_work_items_upsert",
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
    assert_eq!(st_arch_mcp_upsert, StatusCode::OK, "resp={arch_mcp_upsert}");
    assert!(
        arch_mcp_upsert.get("result").is_none(),
        "resp={arch_mcp_upsert}"
    );
    assert_eq!(
        arch_mcp_upsert["error"]["code"], -32009,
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
        Some(json!({ "id": "wi-p1", "title": "Project item", "expectedRevision": 0 })),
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
        Some(json!({ "status": "in_progress", "expectedRevision": 1 })),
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
                "name": "desk_session_work_items_transition",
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
    assert_eq!(st_pmcp, StatusCode::OK, "resp={pmcp}");
    assert!(pmcp.get("result").is_none(), "resp={pmcp}");
    assert_eq!(pmcp["error"]["code"], -32009, "resp={pmcp}");
    assert_eq!(
        pmcp["error"]["data"]["code"].as_str(),
        Some("session_archived")
    );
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
            "verbatimConstraint": "CLASS_B_OFF_SENTINEL_CONSTRAINT",
            "expectedRevision": 0
        })),
    )
    .await
    .expect("create work item under AFDESK_B_OFF=1");
    assert_eq!(st_add, StatusCode::CREATED);

    let (st_fake, fake_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-b-off"),
        Some(json!({ "status": "verified_done", "expectedRevision": 1 })),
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

    fs::write(&mode_file, "auto_compact_boundary").expect("set boundary mode");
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

const PYTHON_MCP_ROUNDTRIP_HELPER: &str = r#"
def run_work_items_mcp_roundtrip(url, token, other_sid):
    def post(payload):
        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(
            url,
            data=data,
            method="POST",
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {token}",
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=5) as resp:
                return resp.status, json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as err:
            raw = err.read().decode("utf-8")
            return err.code, json.loads(raw) if raw else {}

    st_init, _ = post({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}})
    assert st_init == 200, f"initialize status={st_init}"

    st_tools, tools_resp = post({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
    assert st_tools == 200, f"tools/list status={st_tools}"
    tool_names = [t["name"] for t in tools_resp["result"]["tools"]]
    assert tool_names == [
        "desk_session_work_items_list",
        "desk_session_work_items_upsert",
        "desk_session_work_items_transition",
        "propose_schedule",
    ], f"unexpected tools/list: {tool_names}"

    st_estop, estop_resp = post({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {"name": "desk_bots_estop", "arguments": {}},
    })
    assert st_estop == 200, f"estop status={st_estop} resp={estop_resp}"
    assert "result" not in estop_resp, estop_resp
    assert estop_resp["error"]["code"] == -32003, estop_resp
    assert estop_resp["error"]["data"]["code"] == "mcp_tool_not_allowed_for_scope", estop_resp

    st_batch, batch_resp = post({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_upsert",
            "arguments": {
                "items": [
                    {"id": "wi-1", "originTurnSeq": 1, "title": "First open step", "verbatimConstraint": "Preserve constraint 1", "expectedRevision": 0},
                    {"id": "wi-2", "originTurnSeq": 1, "title": "Blocked step", "status": "blocked", "expectedRevision": 0},
                    {"id": "wi-3", "originTurnSeq": 2, "title": "Third step to prioritize", "expectedRevision": 0},
                ]
            },
        },
    })
    assert st_batch == 200, f"batch upsert status={st_batch} resp={batch_resp}"
    assert batch_resp["result"]["structuredContent"]["createdCount"] == 3, batch_resp

    st_bad_batch, bad_batch_resp = post({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_upsert",
            "arguments": {
                "items": [
                    {"id": "wi-rollback", "title": "Must roll back", "expectedRevision": 0},
                    {"id": "wi-empty", "title": "   ", "expectedRevision": 0},
                ]
            },
        },
    })
    assert st_bad_batch == 200, f"invalid batch status={st_bad_batch} resp={bad_batch_resp}"
    assert "result" not in bad_batch_resp, bad_batch_resp
    assert bad_batch_resp["error"]["code"] == -32602, bad_batch_resp

    st_trans, trans_resp = post({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_transition",
            "arguments": {"itemId": "wi-3", "status": "in_progress", "expectedRevision": 1},
        },
    })
    assert st_trans == 200, f"transition status={st_trans} resp={trans_resp}"

    st_self_done, self_done_resp = post({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_transition",
            "arguments": {"itemId": "wi-3", "status": "verified_done", "evidenceRef": "self-claimed", "expectedRevision": 2},
        },
    })
    assert st_self_done == 200, f"verified_done status={st_self_done} resp={self_done_resp}"
    assert "result" not in self_done_resp, self_done_resp
    assert self_done_resp["error"]["code"] == -32003, self_done_resp
    assert self_done_resp["error"]["data"]["code"] == "mcp_user_only_status", self_done_resp

    st_cross, cross_resp = post({
        "jsonrpc": "2.0",
        "id": 8,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_list",
            "arguments": {"sessionId": other_sid},
        },
    })
    assert st_cross == 200, f"cross session status={st_cross} resp={cross_resp}"
    assert "result" not in cross_resp, cross_resp
    assert cross_resp["error"]["code"] == -32003, cross_resp
    assert cross_resp["error"]["data"]["code"] == "mcp_session_scope_mismatch", cross_resp

    st_list, list_resp = post({
        "jsonrpc": "2.0",
        "id": 9,
        "method": "tools/call",
        "params": {"name": "desk_session_work_items_list", "arguments": {}},
    })
    assert st_list == 200, f"list status={st_list} resp={list_resp}"
    ordered_ids = [item["id"] for item in list_resp["result"]["structuredContent"]["workItems"]]
    assert ordered_ids == ["wi-3", "wi-2", "wi-1"], f"unexpected priority order: {ordered_ids}"
    return {
        "toolNames": tool_names,
        "orderedIds": ordered_ids,
        "crossStatus": st_cross,
        "selfDoneStatus": st_self_done,
        "estopStatus": st_estop,
    }
"#;

async fn wait_for_file(path: &Path) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if path.is_file() {
            return fs::read_to_string(path).expect("read report file");
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn assert_post_turn_ledger_and_revocation(
    port: u16,
    sid: &str,
    other_sid: &str,
    captured_token: &str,
) {
    let (st_items, items_resp) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items"),
        None,
    )
    .await
    .expect("get session work items");
    assert_eq!(st_items, StatusCode::OK, "resp={items_resp}");
    let ids: Vec<&str> = items_resp["workItems"]
        .as_array()
        .expect("workItems array")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["wi-3", "wi-2", "wi-1"]);
    assert_eq!(items_resp["workItems"][0]["status"], "in_progress");
    assert_eq!(items_resp["workItems"][1]["status"], "blocked");
    assert_eq!(items_resp["workItems"][2]["status"], "open");

    let (st_other, other_resp) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{other_sid}/work-items"),
        None,
    )
    .await
    .expect("get other session work items");
    assert_eq!(st_other, StatusCode::OK);
    assert_eq!(
        other_resp["workItems"].as_array().map(Vec::len),
        Some(0),
        "other session must stay untouched"
    );

    let (st_revoked, revoked_resp) = http_req_with_bearer(
        port,
        Method::POST,
        "/mcp",
        captured_token,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "tools/list",
            "params": {}
        })),
    )
    .await
    .expect("call mcp with revoked token");
    assert_eq!(
        st_revoked,
        StatusCode::UNAUTHORIZED,
        "per-turn token must be revoked after turn completion: {revoked_resp}"
    );
}

#[tokio::test]
async fn claude_session_mcp_roundtrip_e2e() {
    for class_b_off in [false, true] {
        let label = if class_b_off {
            "claude-mcp-b-off"
        } else {
            "claude-mcp-e2e"
        };
        let root = unique_temp_dir(label);
        let cwd = root.join("workspace");
        fs::create_dir_all(&cwd).expect("workspace dir");
        let report_path = root.join("claude-probe.json");
        let other_sid_path = root.join("other-sid.txt");
        let script_path = root.join("bin/claude");
        let template = r#"#!/usr/bin/env python3
import json, os, stat, sys, urllib.error, urllib.request
__HELPER__
argv = sys.argv[1:]
assert "--strict-mcp-config" in argv, argv
cfg_idx = argv.index("--mcp-config")
cfg_path = argv[cfg_idx + 1]
mode = stat.S_IMODE(os.stat(cfg_path).st_mode)
assert mode == 0o600, oct(mode)
with open(cfg_path, "r", encoding="utf-8") as f:
    cfg = json.load(f)
entry = cfg["mcpServers"]["afdesk_work_items"]
url = entry["url"]
auth = entry["headers"]["Authorization"]
assert auth.startswith("Bearer "), auth
token = auth[len("Bearer "):]
assert all(token not in a for a in argv), "token leaked in argv"
assert all(token not in v for v in os.environ.values()), "token leaked in env"
with open(__OTHER_SID__, "r", encoding="utf-8") as f:
    other_sid = f.read().strip()
summary = run_work_items_mcp_roundtrip(url, token, other_sid)
summary["token"] = token
summary["configPath"] = cfg_path
with open(__REPORT__, "w", encoding="utf-8") as f:
    json.dump(summary, f)
print(json.dumps({"type": "result", "subtype": "success", "result": "claude mcp ok"}))
"#;
        let script = template
            .replace("__HELPER__", PYTHON_MCP_ROUNDTRIP_HELPER)
            .replace(
                "__OTHER_SID__",
                &serde_json::to_string(&other_sid_path.display().to_string()).expect("encode path"),
            )
            .replace(
                "__REPORT__",
                &serde_json::to_string(&report_path.display().to_string()).expect("encode path"),
            );
        write_executable(&script_path, &script);

        let srv = spawn_server_subprocess(&root, &script_path, class_b_off).await;
        let (_, other_created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "worker",
                "cwd": cwd.to_str().unwrap(),
                "title": "Other Claude session"
            })),
        )
        .await
        .expect("create other session");
        let other_sid = other_created["sessionId"].as_str().unwrap().to_string();
        fs::write(&other_sid_path, &other_sid).expect("write other sid");

        let (st_sess, created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "worker",
                "cwd": cwd.to_str().unwrap(),
                "title": "Claude MCP roundtrip"
            })),
        )
        .await
        .expect("create claude session");
        assert_eq!(st_sess, StatusCode::CREATED);
        let sid = created["sessionId"].as_str().unwrap().to_string();

        let (st_msg, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Track three steps via MCP" })),
        )
        .await
        .expect("send claude message");
        assert_eq!(st_msg, StatusCode::OK);

        let snap = wait_for_session_idle(srv.port, &sid, false).await;
        assert_eq!(
            snap["session"]["status"].as_str(),
            Some("idle"),
            "snap={snap}"
        );
        assert_eq!(
            snap["turns"][0]["status"].as_str(),
            Some("completed"),
            "claude turn failed: {snap}"
        );
        let report_raw = wait_for_file(&report_path).await;
        let report: Value = serde_json::from_str(&report_raw).expect("parse claude report");
        let captured_token = report["token"].as_str().expect("captured token");
        let cfg_path = PathBuf::from(report["configPath"].as_str().expect("configPath"));
        assert!(
            !cfg_path.exists(),
            "Claude temp --mcp-config file must be deleted after turn: {}",
            cfg_path.display()
        );
        assert_post_turn_ledger_and_revocation(srv.port, &sid, &other_sid, captured_token).await;

        let (st_rest_batch, rest_batch) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "items": [
                    { "id": "wi-rest-1", "title": "REST batch item 1", "expectedRevision": 0 },
                    { "id": "wi-rest-2", "title": "REST batch item 2", "expectedRevision": 0 }
                ]
            })),
        )
        .await
        .expect("rest batch upsert");
        assert_eq!(st_rest_batch, StatusCode::CREATED, "resp={rest_batch}");
        assert_eq!(rest_batch["createdCount"], 2);
        assert_eq!(rest_batch["workItems"].as_array().map(Vec::len), Some(5));
    }
}

#[tokio::test]
async fn codex_session_mcp_roundtrip_e2e() {
    let root = unique_temp_dir("codex-mcp-e2e");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let report_path = root.join("codex-probe.json");
    let other_sid_path = root.join("other-sid.txt");
    let script_path = root.join("bin/codex");
    let template = r#"#!/usr/bin/env python3
import json, os, sys, urllib.error, urllib.request
__HELPER__
argv = sys.argv[1:]
url = None
env_var = None
enabled_tools = None
for item in argv:
    if item.startswith("mcp_servers.afdesk_work_items.url="):
        url = json.loads(item.split("=", 1)[1])
    elif item.startswith("mcp_servers.afdesk_work_items.bearer_token_env_var="):
        env_var = json.loads(item.split("=", 1)[1])
    elif item.startswith("mcp_servers.afdesk_work_items.enabled_tools="):
        enabled_tools = json.loads(item.split("=", 1)[1])
assert url, f"missing codex mcp url in {argv}"
assert env_var == "AFDESK_WORK_ITEMS_TOKEN", f"unexpected env_var={env_var}"
assert enabled_tools == [
    "desk_session_work_items_list",
    "desk_session_work_items_upsert",
    "desk_session_work_items_transition",
    "propose_schedule",
], f"unexpected enabled_tools={enabled_tools}"
token = os.environ[env_var]
assert all(token not in a for a in argv), "token leaked in codex argv"
with open(__OTHER_SID__, "r", encoding="utf-8") as f:
    other_sid = f.read().strip()
summary = run_work_items_mcp_roundtrip(url, token, other_sid)
summary["token"] = token
with open(__REPORT__, "w", encoding="utf-8") as f:
    json.dump(summary, f)
print(json.dumps({"type": "thread.started", "thread_id": "codex-thread-mcp-1"}))
print(json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "codex mcp ok"}}))
print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 100, "output_tokens": 20}}))
"#;
    let script = template
        .replace("__HELPER__", PYTHON_MCP_ROUNDTRIP_HELPER)
        .replace(
            "__OTHER_SID__",
            &serde_json::to_string(&other_sid_path.display().to_string()).expect("encode path"),
        )
        .replace(
            "__REPORT__",
            &serde_json::to_string(&report_path.display().to_string()).expect("encode path"),
        );
    write_executable(&script_path, &script);

    let srv = spawn_server_subprocess(&root, &script_path, false).await;
    let (_, other_created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Other Codex session"
        })),
    )
    .await
    .expect("create other codex session");
    let other_sid = other_created["sessionId"].as_str().unwrap().to_string();
    fs::write(&other_sid_path, &other_sid).expect("write other sid");

    let (st_sess, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Codex MCP roundtrip"
        })),
    )
    .await
    .expect("create codex session");
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st_msg, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Track three steps via Codex MCP" })),
    )
    .await
    .expect("send codex message");
    assert_eq!(st_msg, StatusCode::OK);

    let snap = wait_for_session_idle(srv.port, &sid, false).await;
    assert_eq!(
        snap["session"]["status"].as_str(),
        Some("idle"),
        "snap={snap}"
    );
    assert_eq!(
        snap["turns"][0]["status"].as_str(),
        Some("completed"),
        "codex turn failed: {snap}"
    );
    let report_raw = wait_for_file(&report_path).await;
    let report: Value = serde_json::from_str(&report_raw).expect("parse codex report");
    let captured_token = report["token"].as_str().expect("captured token");
    assert_post_turn_ledger_and_revocation(srv.port, &sid, &other_sid, captured_token).await;
}

#[tokio::test]
async fn agy_session_mcp_roundtrip_e2e() {
    let root = unique_temp_dir("agy-mcp-e2e");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let report_path = root.join("agy-probe.json");
    let other_sid_path = root.join("other-sid.txt");
    let script_path = root.join("bin/agy");
    let template = r#"#!/usr/bin/env python3
import json, os, sys, urllib.error, urllib.request
__HELPER__
def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

mcp_url = None
mcp_token = None
session_id = "acp-work-items-1"
with open(__OTHER_SID__, "r", encoding="utf-8") as f:
    other_sid = f.read().strip()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": 1,
                "agentCapabilities": {
                    "mcpCapabilities": {"http": True},
                    "sessionCapabilities": {"close": {}},
                },
            },
        })
    elif method == "session/new":
        params = msg.get("params", {})
        servers = params.get("mcpServers", [])
        matched = [s for s in servers if s.get("name") == "afdesk_work_items"]
        assert len(matched) == 1, f"expected afdesk_work_items server: {servers}"
        entry = matched[0]
        assert entry.get("type") == "http", entry
        mcp_url = entry["url"]
        auth = entry["headers"][0]["value"]
        assert auth.startswith("Bearer "), auth
        mcp_token = auth[len("Bearer "):]
        eager = params.get("_meta", {}).get("antigravity", {}).get("eagerMcpServers", [])
        assert "afdesk_work_items" in eager, eager
        assert all(mcp_token not in a for a in sys.argv), "token leaked in agy argv"
        assert all(mcp_token not in v for v in os.environ.values()), "token leaked in agy env"
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "sessionId": session_id,
                "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}]},
            },
        })
    elif method == "session/prompt":
        emit({
            "jsonrpc": "2.0",
            "id": "perm-wi-1",
            "method": "session/request_permission",
            "params": {
                "sessionId": session_id,
                "toolCall": {
                    "toolCallId": "tc-wi-1",
                    "title": "desk_session_work_items_upsert",
                    "_meta": {
                        "is_mcp_tool_call": True,
                        "mcp": {
                            "server": "afdesk_work_items",
                            "tool": "desk_session_work_items_upsert",
                        },
                    },
                },
                "options": [
                    {"optionId": "allow_once", "kind": "allow_once"},
                    {"optionId": "reject_once", "kind": "reject_once"},
                ],
            },
        })
        perm_raw = sys.stdin.readline().strip()
        perm_resp = json.loads(perm_raw)
        assert perm_resp["result"]["outcome"]["optionId"] == "allow_once", perm_resp
        summary = run_work_items_mcp_roundtrip(mcp_url, mcp_token, other_sid)
        summary["token"] = mcp_token
        summary["permOptionId"] = perm_resp["result"]["outcome"]["optionId"]
        with open(__REPORT__, "w", encoding="utf-8") as f:
            json.dump(summary, f)
        emit({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session_id,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "agy mcp ok"},
                },
            },
        })
        emit({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"stopReason": "end_turn"},
        })
    elif method == "session/close":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {}})
        break
"#;
    let script = template
        .replace("__HELPER__", PYTHON_MCP_ROUNDTRIP_HELPER)
        .replace(
            "__OTHER_SID__",
            &serde_json::to_string(&other_sid_path.display().to_string()).expect("encode path"),
        )
        .replace(
            "__REPORT__",
            &serde_json::to_string(&report_path.display().to_string()).expect("encode path"),
        );
    write_executable(&script_path, &script);

    let srv = spawn_server_subprocess(&root, &script_path, false).await;
    let (_, other_created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Other AGY session"
        })),
    )
    .await
    .expect("create other agy session");
    let other_sid = other_created["sessionId"].as_str().unwrap().to_string();
    fs::write(&other_sid_path, &other_sid).expect("write other sid");

    let (st_sess, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "AGY MCP roundtrip"
        })),
    )
    .await
    .expect("create agy session");
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st_msg, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Track three steps via AGY ACP MCP" })),
    )
    .await
    .expect("send agy message");
    assert_eq!(st_msg, StatusCode::OK);

    let snap = wait_for_session_idle(srv.port, &sid, false).await;
    assert_eq!(
        snap["session"]["status"].as_str(),
        Some("idle"),
        "snap={snap}"
    );
    assert_eq!(
        snap["turns"][0]["status"].as_str(),
        Some("completed"),
        "agy turn failed: {snap}"
    );
    let report_raw = wait_for_file(&report_path).await;
    let report: Value = serde_json::from_str(&report_raw).expect("parse agy report");
    assert_eq!(report["permOptionId"].as_str(), Some("allow_once"));
    let captured_token = report["token"].as_str().expect("captured token");
    assert_post_turn_ledger_and_revocation(srv.port, &sid, &other_sid, captured_token).await;
}

#[tokio::test]
async fn c52_compaction_restart_device_switch_concurrency_idempotency_and_zero_side_effects_e2e() {
    let root = unique_temp_dir("c52-restart-device");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let (fake_claude, calls_dir, mode_file) = write_recording_fake_claude(&root);
    let srv1 = spawn_server_subprocess(&root, &fake_claude, false).await;

    let (st_sess, created) = http_req(
        srv1.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "C52 recovery session"
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st_base, base_resp) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-base",
            "originTurnSeq": 1,
            "title": "Persist ledger schema",
            "assignee": "device-a-owner",
            "verbatimConstraint": "Keep SQLite CHECK intact",
            "expectedRevision": 0,
            "idempotencyKey": "c52-base-create-1"
        })),
    )
    .await
    .expect("create base item");
    assert_eq!(st_base, StatusCode::CREATED, "resp={base_resp}");
    assert_eq!(base_resp["deduplicated"], json!(false));
    assert_eq!(
        base_resp["completionAuthority"],
        json!("session_work_item_ledger")
    );
    assert_eq!(base_resp["isRunDoneTruth"], json!(false));
    assert_eq!(base_resp["workItem"]["revision"], json!(1));
    assert_eq!(base_resp["workItem"]["assignee"], json!("device-a-owner"));
    let seq_after_base = base_resp["seq"].as_i64().expect("seq");

    let (st_base_retry, base_retry) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-base",
            "originTurnSeq": 1,
            "title": "Persist ledger schema",
            "assignee": "device-a-owner",
            "verbatimConstraint": "Keep SQLite CHECK intact",
            "expectedRevision": 0,
            "idempotencyKey": "c52-base-create-1"
        })),
    )
    .await
    .expect("retry identical create");
    assert_eq!(st_base_retry, StatusCode::OK, "resp={base_retry}");
    assert_eq!(base_retry["deduplicated"], json!(true));
    assert_eq!(base_retry["seq"], json!(seq_after_base));
    assert_eq!(base_retry["workItems"].as_array().map(Vec::len), Some(1));

    let (st_idem_conflict, idem_conflict) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-base",
            "title": "Conflicting title under same key",
            "expectedRevision": 0,
            "idempotencyKey": "c52-base-create-1"
        })),
    )
    .await
    .expect("conflict idempotency key");
    assert_eq!(
        st_idem_conflict,
        StatusCode::CONFLICT,
        "resp={idem_conflict}"
    );
    assert_eq!(
        idem_conflict["error"]["code"].as_str(),
        Some("work_item_idempotency_conflict")
    );

    let (st_gen_1, gen_1) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "title": "Generated ID offline retry check",
            "assignee": "device-a-owner",
            "idempotencyKey": "c52-gen-id-1"
        })),
    )
    .await
    .expect("create generated id item");
    assert_eq!(st_gen_1, StatusCode::CREATED, "resp={gen_1}");
    let gen_id = gen_1["workItem"]["id"].as_str().unwrap().to_string();

    let (st_gen_2, gen_2) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "title": "Generated ID offline retry check",
            "assignee": "device-a-owner",
            "idempotencyKey": "c52-gen-id-1"
        })),
    )
    .await
    .expect("retry generated id item");
    assert_eq!(st_gen_2, StatusCode::OK, "resp={gen_2}");
    assert_eq!(gen_2["deduplicated"], json!(true));
    assert_eq!(gen_2["workItem"]["id"], json!(gen_id));
    assert_eq!(gen_2["workItems"].as_array().map(Vec::len), Some(2));

    let (st_dep, dep_resp) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-dep",
            "originTurnSeq": 2,
            "title": "Verify compaction and device switch recovery",
            "assignee": "device-b-reviewer",
            "dependsOn": ["wi-base"],
            "verbatimConstraint": "Zero side effects on stale retry",
            "expectedRevision": 0,
            "idempotencyKey": "c52-dep-create-1"
        })),
    )
    .await
    .expect("create dependent item");
    assert_eq!(st_dep, StatusCode::CREATED, "resp={dep_resp}");
    assert_eq!(dep_resp["workItem"]["dependsOn"], json!(["wi-base"]));
    assert_eq!(dep_resp["workItem"]["assignee"], json!("device-b-reviewer"));

    let (st_self_dep, self_dep) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({ "dependsOn": ["wi-base"], "expectedRevision": 1 })),
    )
    .await
    .expect("self dependency");
    assert_eq!(st_self_dep, StatusCode::BAD_REQUEST, "resp={self_dep}");
    assert_eq!(
        self_dep["error"]["code"].as_str(),
        Some("work_item_self_dependency")
    );

    let (st_cycle, cycle) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({ "dependsOn": ["wi-dep"], "expectedRevision": 1 })),
    )
    .await
    .expect("cycle dependency");
    assert_eq!(st_cycle, StatusCode::BAD_REQUEST, "resp={cycle}");
    assert_eq!(
        cycle["error"]["code"].as_str(),
        Some("work_item_dependency_cycle")
    );

    let (st_unmet, unmet) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-dep"),
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "cargo test PASS",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("complete dependent before base");
    assert_eq!(st_unmet, StatusCode::CONFLICT, "resp={unmet}");
    assert_eq!(
        unmet["error"]["code"].as_str(),
        Some("work_item_unmet_dependencies")
    );

    let (st_checklist_ev, checklist_ev) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "TodoWrite:all_done",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("close using provider checklist evidence");
    assert_eq!(
        st_checklist_ev,
        StatusCode::BAD_REQUEST,
        "resp={checklist_ev}"
    );
    assert_eq!(
        checklist_ev["error"]["code"].as_str(),
        Some("provider_checklist_not_completion_evidence")
    );

    let (st_base_prog, base_prog) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({
            "status": "in_progress",
            "expectedRevision": 1,
            "idempotencyKey": "c52-base-prog-1"
        })),
    )
    .await
    .expect("move base to in_progress");
    assert_eq!(st_base_prog, StatusCode::OK, "resp={base_prog}");
    assert_eq!(base_prog["workItem"]["revision"], json!(2));

    let (st_stale_b, stale_b) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({
            "title": "Stale device B overwrite",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("stale device B edit");
    assert_eq!(st_stale_b, StatusCode::CONFLICT, "resp={stale_b}");
    assert_eq!(
        stale_b["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_base_done, base_done) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "cargo test af-desk-db PASS",
            "expectedRevision": 2,
            "idempotencyKey": "c52-base-done-1"
        })),
    )
    .await
    .expect("verify base item");
    assert_eq!(st_base_done, StatusCode::OK, "resp={base_done}");
    assert_eq!(base_done["workItem"]["revision"], json!(3));

    let (st_compact, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await
    .expect("compact session");
    assert_eq!(st_compact, StatusCode::OK);

    fs::write(&mode_file, "normal").expect("set normal mode");
    let (st_t1, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Continue after compaction before restart" })),
    )
    .await
    .expect("send post-compact turn");
    assert_eq!(st_t1, StatusCode::OK);
    let p1 = wait_for_prompt_file(&calls_dir, 1).await;
    wait_for_session_idle(srv1.port, &sid, false).await;
    let p1_block = extract_open_work_items_block(&p1);
    assert!(p1_block.contains("wi-dep"), "missing wi-dep in {p1_block}");
    assert!(
        p1_block.contains("assignee=device-b-reviewer"),
        "missing assignee in {p1_block}"
    );
    assert!(
        p1_block.contains("depends_on=wi-base"),
        "missing depends_on in {p1_block}"
    );
    assert!(
        !p1_block.contains("Persist ledger schema"),
        "completed wi-base must not leak as open item in {p1_block}"
    );

    let dead_port = srv1.port;
    drop(srv1);
    assert!(
        http_req(
            dead_port,
            Method::GET,
            &format!("/api/sessions/{sid}/work-items"),
            None
        )
        .await
        .is_err(),
        "stopped server must be offline"
    );

    let srv2 = spawn_server_subprocess(&root, &fake_claude, false).await;

    let (st_snap_b, snap_b) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("device B fetch snapshot after restart");
    assert_eq!(st_snap_b, StatusCode::OK, "snap={snap_b}");
    let snap_items = snap_b["workItems"].as_array().expect("workItems array");
    assert_eq!(snap_items.len(), 3);
    let recovered_dep = snap_items
        .iter()
        .find(|i| i["id"] == "wi-dep")
        .expect("recovered wi-dep");
    assert_eq!(recovered_dep["assignee"], json!("device-b-reviewer"));
    assert_eq!(recovered_dep["dependsOn"], json!(["wi-base"]));
    assert_eq!(recovered_dep["revision"], json!(1));
    let recovered_base = snap_items
        .iter()
        .find(|i| i["id"] == "wi-base")
        .expect("recovered wi-base");
    assert_eq!(recovered_base["status"], json!("verified_done"));
    assert_eq!(
        recovered_base["evidenceRef"],
        json!("cargo test af-desk-db PASS")
    );
    assert_eq!(recovered_base["revision"], json!(3));

    let (st_hist, hist_resp) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items/wi-base/history"),
        None,
    )
    .await
    .expect("fetch wi-base history after restart");
    assert_eq!(st_hist, StatusCode::OK, "hist={hist_resp}");
    assert_eq!(hist_resp["isRunDoneTruth"], json!(false));
    let hist_entries = hist_resp["history"].as_array().expect("history array");
    assert_eq!(hist_entries.len(), 3);
    assert_eq!(hist_entries[0]["action"], json!("created"));
    assert_eq!(hist_entries[0]["revision"], json!(1));
    assert_eq!(hist_entries[1]["action"], json!("transitioned"));
    assert_eq!(hist_entries[1]["toStatus"], json!("in_progress"));
    assert_eq!(hist_entries[2]["action"], json!("transitioned"));
    assert_eq!(hist_entries[2]["toStatus"], json!("verified_done"));
    assert_eq!(
        hist_entries[2]["evidenceRef"],
        json!("cargo test af-desk-db PASS")
    );

    let (st_all_hist, all_hist) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items/history"),
        None,
    )
    .await
    .expect("fetch session work-items history");
    assert_eq!(st_all_hist, StatusCode::OK, "all_hist={all_hist}");
    let hist_count_before_retries = all_hist["history"].as_array().unwrap().len();
    assert_eq!(hist_count_before_retries, 5);

    let (st_offline_retry, offline_retry) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "title": "Generated ID offline retry check",
            "assignee": "device-a-owner",
            "idempotencyKey": "c52-gen-id-1"
        })),
    )
    .await
    .expect("offline retry after restart");
    assert_eq!(st_offline_retry, StatusCode::OK, "resp={offline_retry}");
    assert_eq!(offline_retry["deduplicated"], json!(true));
    assert_eq!(offline_retry["workItem"]["id"], json!(gen_id));
    assert_eq!(offline_retry["workItems"].as_array().map(Vec::len), Some(3));

    let (st_revive_post, revive_post) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-base",
            "title": "Revive completed after resume",
            "status": "open",
            "expectedRevision": 3
        })),
    )
    .await
    .expect("attempt terminal revival via POST upsert");
    assert_eq!(st_revive_post, StatusCode::CONFLICT, "resp={revive_post}");
    assert_eq!(
        revive_post["error"]["code"].as_str(),
        Some("work_item_terminal_revival_blocked")
    );

    let (st_revive_patch, revive_patch) = http_req(
        srv2.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-base"),
        Some(json!({
            "status": "open",
            "expectedRevision": 3,
            "allowReopen": false
        })),
    )
    .await
    .expect("attempt terminal revival with allowReopen=false");
    assert_eq!(st_revive_patch, StatusCode::CONFLICT, "resp={revive_patch}");
    assert_eq!(
        revive_patch["error"]["code"].as_str(),
        Some("work_item_terminal_revival_blocked")
    );

    let (st_unauth, _) = http_req_with_bearer(
        srv2.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-dep"),
        "revoked-invalid-bearer-token",
        Some(json!({ "status": "in_progress", "expectedRevision": 1 })),
    )
    .await
    .expect("unauthenticated patch");
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let (st_all_hist_after, all_hist_after) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items/history"),
        None,
    )
    .await
    .expect("history count after blocked/retried calls");
    assert_eq!(st_all_hist_after, StatusCode::OK);
    assert_eq!(
        all_hist_after["history"].as_array().unwrap().len(),
        hist_count_before_retries,
        "retries, stale edits, revival attempts, and revoked auth must add 0 history rows"
    );

    let (st_t2, _) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Resume after server restart" })),
    )
    .await
    .expect("send resumed turn after restart");
    assert_eq!(st_t2, StatusCode::OK);
    let p2 = wait_for_prompt_file(&calls_dir, 2).await;
    wait_for_session_idle(srv2.port, &sid, false).await;
    let p2_block = extract_open_work_items_block(&p2);
    assert!(p2_block.contains("wi-dep"));
    assert!(p2_block.contains("assignee=device-b-reviewer"));
    assert!(p2_block.contains("depends_on=wi-base"));
    assert!(!p2_block.contains("Persist ledger schema"));

    let (st_arch, _) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        Some(json!({})),
    )
    .await
    .expect("archive session");
    assert_eq!(st_arch, StatusCode::OK);

    let (st_ro_hist, ro_hist) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items/wi-base/history"),
        None,
    )
    .await
    .expect("read history on archived session");
    assert_eq!(st_ro_hist, StatusCode::OK);
    assert_eq!(ro_hist["history"].as_array().map(Vec::len), Some(3));

    let (st_ro_write, ro_write) = http_req(
        srv2.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-dep"),
        Some(json!({ "status": "in_progress", "expectedRevision": 1 })),
    )
    .await
    .expect("write on archived session");
    assert_eq!(st_ro_write, StatusCode::CONFLICT);
    assert_eq!(ro_write["error"]["code"].as_str(), Some("session_archived"));

    let (st_enc_sess, enc_sess) = http_req(
        srv2.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "C52 URI decode and batch key check"
        })),
    )
    .await
    .expect("create encoded id test session");
    assert_eq!(st_enc_sess, StatusCode::CREATED);
    let enc_sid = enc_sess["sessionId"].as_str().unwrap().to_string();

    let (st_bad_batch_idem, bad_batch_idem) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{enc_sid}/work-items"),
        Some(json!({
            "items": [{ "id": "wi:batch-bad", "title": "Bad per-item key", "idempotencyKey": "k-1" }]
        })),
    )
    .await
    .expect("reject per-item idempotencyKey in REST batch");
    assert_eq!(
        st_bad_batch_idem,
        StatusCode::BAD_REQUEST,
        "resp={bad_batch_idem}"
    );
    assert_eq!(
        bad_batch_idem["error"]["code"].as_str(),
        Some("invalid_work_items_batch")
    );

    let (st_colon_create, colon_create) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{enc_sid}/work-items"),
        Some(json!({ "id": "wi:encoded-1", "title": "Colon ID item", "expectedRevision": 0 })),
    )
    .await
    .expect("create colon id item");
    assert_eq!(st_colon_create, StatusCode::CREATED, "resp={colon_create}");

    let (st_colon_patch, colon_patch) = http_req(
        srv2.port,
        Method::PATCH,
        &format!("/api/sessions/{enc_sid}/work-items/wi%3Aencoded-1"),
        Some(json!({ "status": "in_progress", "expectedRevision": 1 })),
    )
    .await
    .expect("patch percent-encoded item id");
    assert_eq!(st_colon_patch, StatusCode::OK, "resp={colon_patch}");
    assert_eq!(colon_patch["workItem"]["id"], json!("wi:encoded-1"));
    assert_eq!(colon_patch["workItem"]["status"], json!("in_progress"));

    let (st_colon_hist, colon_hist) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{enc_sid}/work-items/wi%3Aencoded-1/history"),
        None,
    )
    .await
    .expect("get history for percent-encoded item id");
    assert_eq!(st_colon_hist, StatusCode::OK, "resp={colon_hist}");
    assert_eq!(colon_hist["workItemId"], json!("wi:encoded-1"));
    assert_eq!(colon_hist["history"].as_array().map(Vec::len), Some(2));

    drop(srv2);
    let _ = fs::remove_dir_all(&root);
}

const PYTHON_C52_PROVIDER_CHECKLIST_HELPER: &str = r#"
def run_c52_mcp_checks(url, token, provider_tag):
    def post(payload):
        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(
            url,
            data=data,
            method="POST",
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {token}",
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=5) as resp:
                return resp.status, json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as err:
            raw = err.read().decode("utf-8")
            return err.code, json.loads(raw) if raw else {}

    st_init, _ = post({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}})
    assert st_init == 200, st_init

    st_create, create_resp = post({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_upsert",
            "arguments": {
                "id": f"wi-{provider_tag}-1",
                "title": f"{provider_tag} tracked work item",
                "assignee": f"{provider_tag}-agent",
                "expectedRevision": 0,
                "idempotencyKey": f"idem-{provider_tag}-1"
            }
        }
    })
    assert st_create == 200, create_resp
    assert create_resp["result"]["structuredContent"]["deduplicated"] is False, create_resp

    st_dup, dup_resp = post({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_upsert",
            "arguments": {
                "id": f"wi-{provider_tag}-1",
                "title": f"{provider_tag} tracked work item",
                "assignee": f"{provider_tag}-agent",
                "expectedRevision": 0,
                "idempotencyKey": f"idem-{provider_tag}-1"
            }
        }
    })
    assert st_dup == 200, dup_resp
    assert dup_resp["result"]["structuredContent"]["deduplicated"] is True, dup_resp

    st_spoof, spoof_resp = post({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_transition",
            "arguments": {
                "itemId": f"wi-{provider_tag}-1",
                "status": "verified_done",
                "evidenceRef": "user_confirmed",
                "expectedRevision": 1
            }
        }
    })
    assert st_spoof == 200, spoof_resp
    assert spoof_resp["error"]["code"] == -32003, spoof_resp
    assert spoof_resp["error"]["data"]["code"] == "mcp_user_confirmed_forbidden", spoof_resp

    st_batch_spoof, batch_spoof_resp = post({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "desk_session_work_items_upsert",
            "arguments": {
                "items": [{
                    "id": f"wi-{provider_tag}-1",
                    "title": f"{provider_tag} tracked work item",
                    "status": "verified_done",
                    "evidenceRef": "user_confirmed"
                }]
            }
        }
    })
    assert st_batch_spoof == 200, batch_spoof_resp
    assert batch_spoof_resp["error"]["code"] == -32003, batch_spoof_resp
    assert batch_spoof_resp["error"]["data"]["code"] == "mcp_user_confirmed_forbidden", batch_spoof_resp

    return {"token": token, "provider": provider_tag}
"#;

#[tokio::test]
async fn c52_provider_checklist_separation_across_claude_codex_and_agy_e2e() {
    for provider in ["claude", "codex", "agy"] {
        let root = unique_temp_dir(&format!("c52-provider-{provider}"));
        let cwd = root.join("workspace");
        fs::create_dir_all(&cwd).expect("workspace dir");
        let report_path = root.join(format!("{provider}-c52-report.json"));
        let script_path = root.join(format!("bin/{provider}"));

        let template = match provider {
            "claude" => {
                r#"#!/usr/bin/env python3
import json, os, sys, urllib.error, urllib.request
__HELPER__
argv = sys.argv[1:]
cfg_path = argv[argv.index("--mcp-config") + 1]
with open(cfg_path, "r", encoding="utf-8") as f:
    entry = json.load(f)["mcpServers"]["afdesk_work_items"]
token = entry["headers"]["Authorization"][len("Bearer "):]
summary = run_c52_mcp_checks(entry["url"], token, "claude")
with open(__REPORT__, "w", encoding="utf-8") as f:
    json.dump(summary, f)
print(json.dumps({"type": "assistant", "message": {"id": "m1", "content": [{"type": "tool_use", "id": "tu1", "name": "TodoWrite", "input": {"todos": [{"content": "Provider ephemeral checklist", "status": "completed"}]}}]}}))
print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu1", "content": "ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "result": "claude checklist done"}))
"#
            }
            "codex" => {
                r#"#!/usr/bin/env python3
import json, os, sys, urllib.error, urllib.request
__HELPER__
argv = sys.argv[1:]
url = None
env_var = None
for item in argv:
    if item.startswith("mcp_servers.afdesk_work_items.url="):
        url = json.loads(item.split("=", 1)[1])
    elif item.startswith("mcp_servers.afdesk_work_items.bearer_token_env_var="):
        env_var = json.loads(item.split("=", 1)[1])
token = os.environ[env_var]
summary = run_c52_mcp_checks(url, token, "codex")
with open(__REPORT__, "w", encoding="utf-8") as f:
    json.dump(summary, f)
print(json.dumps({"type": "thread.started", "thread_id": "codex-c52-1"}))
print(json.dumps({"type": "item.completed", "item": {"id": "tl1", "type": "todo_list", "items": [{"text": "Provider ephemeral todo", "completed": True}]}}))
print(json.dumps({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "codex checklist done"}}))
print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 120, "output_tokens": 30}}))
"#
            }
            "agy" => {
                r#"#!/usr/bin/env python3
import json, os, sys, urllib.error, urllib.request
__HELPER__
def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()
mcp_url = None
mcp_token = None
session_id = "acp-c52-1"
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    req_id = msg.get("id")
    if method == "initialize":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"protocolVersion": 1, "agentCapabilities": {"mcpCapabilities": {"http": True}, "sessionCapabilities": {"close": {}}}}})
    elif method == "session/new":
        servers = msg.get("params", {}).get("mcpServers", [])
        entry = [s for s in servers if s.get("name") == "afdesk_work_items"][0]
        mcp_url = entry["url"]
        mcp_token = entry["headers"][0]["value"][len("Bearer "):]
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"sessionId": session_id, "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}]}}})
    elif method == "session/prompt":
        summary = run_c52_mcp_checks(mcp_url, mcp_token, "agy")
        with open(__REPORT__, "w", encoding="utf-8") as f:
            json.dump(summary, f)
        emit({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session_id, "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "agy checklist done"}}}})
        emit({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
    elif method == "session/close":
        emit({"jsonrpc": "2.0", "id": req_id, "result": {}})
        break
"#
            }
            _ => unreachable!(),
        };
        let script = template
            .replace("__HELPER__", PYTHON_C52_PROVIDER_CHECKLIST_HELPER)
            .replace(
                "__REPORT__",
                &serde_json::to_string(&report_path.display().to_string()).expect("encode path"),
            );
        write_executable(&script_path, &script);

        let srv = spawn_server_subprocess(&root, &script_path, false).await;
        let (st_sess, created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider,
                "role": "worker",
                "cwd": cwd.to_str().unwrap(),
                "title": format!("C52 {provider} separation")
            })),
        )
        .await
        .expect("create provider session");
        assert_eq!(st_sess, StatusCode::CREATED);
        let sid = created["sessionId"].as_str().unwrap().to_string();

        let (st_msg, _) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Run provider checklist vs work items test" })),
        )
        .await
        .expect("send message");
        assert_eq!(st_msg, StatusCode::OK);
        wait_for_session_idle(srv.port, &sid, false).await;

        let report_raw = wait_for_file(&report_path).await;
        let report: Value = serde_json::from_str(&report_raw).expect("parse report");
        let captured_token = report["token"].as_str().expect("captured token");

        let (st_list, list_resp) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/work-items"),
            None,
        )
        .await
        .expect("list work items");
        assert_eq!(st_list, StatusCode::OK);
        assert_eq!(list_resp["isRunDoneTruth"], json!(false));
        assert_eq!(
            list_resp["completionAuthority"],
            json!("session_work_item_ledger")
        );
        let items = list_resp["workItems"].as_array().expect("workItems");
        assert_eq!(
            items.len(),
            1,
            "{provider}: provider checklist must not create extra session_work_items: {items:?}"
        );
        let expected_id = format!("wi-{provider}-1");
        assert_eq!(items[0]["id"], json!(expected_id));
        assert_eq!(
            items[0]["status"],
            json!("open"),
            "{provider}: provider checklist completion and agent spoof must not close work item"
        );
        assert_eq!(items[0]["revision"], json!(1));

        let (st_revoked, _) = http_req_with_bearer(
            srv.port,
            Method::POST,
            "/mcp",
            captured_token,
            Some(json!({
                "jsonrpc": "2.0",
                "id": 99,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_upsert",
                    "arguments": { "id": "wi-after-revoke", "title": "Must not persist" }
                }
            })),
        )
        .await
        .expect("replay revoked per-turn token");
        assert_eq!(st_revoked, StatusCode::UNAUTHORIZED);

        let (st_after_revoke, after_revoke) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/work-items"),
            None,
        )
        .await
        .expect("list after revoked replay");
        assert_eq!(st_after_revoke, StatusCode::OK);
        assert_eq!(after_revoke["workItems"].as_array().map(Vec::len), Some(1));

        let (st_close, close_resp) = http_req(
            srv.port,
            Method::PATCH,
            &format!("/api/sessions/{sid}/work-items/{expected_id}"),
            Some(json!({
                "status": "verified_done",
                "evidenceRef": "user_confirmed",
                "expectedRevision": 1
            })),
        )
        .await
        .expect("user host closes work item");
        assert_eq!(st_close, StatusCode::OK, "close={close_resp}");
        assert_eq!(close_resp["workItem"]["status"], json!("verified_done"));
        assert_eq!(close_resp["isRunDoneTruth"], json!(false));

        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn c52_compaction_restart_device_switch_and_queue_cancel_preserves_checklist_e2e() {
    let root = unique_temp_dir("c52-queue-cancel");
    let cwd = root.join("workspace");
    let calls_dir = root.join("calls");
    fs::create_dir_all(&cwd).expect("workspace dir");
    fs::create_dir_all(&calls_dir).expect("calls dir");
    let hold_flag = root.join("hold-turn-2");
    let started_flag = root.join("turn-2-started");
    let release_flag = root.join("release-turn-2");
    fs::write(&hold_flag, "1").expect("enable hold");

    let script_path = root.join("bin/claude");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
CALLS_DIR="{calls_dir}"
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
case " $* " in
  *" --input-format stream-json "*) IFS= read -r PROMPT ;;
esac
printf '%s' "$PROMPT" > "$CALLS_DIR/call-$SEQ.prompt.tmp"
/bin/mv -f "$CALLS_DIR/call-$SEQ.prompt.tmp" "$CALLS_DIR/call-$SEQ.prompt"
if [ "$SEQ" -eq 2 ] && [ -f "{hold_flag}" ]; then
  printf 'started\n' > "{started_flag}"
  i=0
  while [ ! -f "{release_flag}" ] && [ "$i" -lt 200 ]; do
    /bin/sleep 0.05
    i=$((i + 1))
  done
fi
RESULT_TEXT="ok-q-$SEQ"
if [ "$SEQ" -eq 1 ]; then
  RESULT_TEXT="VALID_BASELINE_ASSISTANT_REPLY"
fi
printf '{{"type":"assistant","message":{{"id":"msg-q-%s","model":"claude-sonnet-4-5","usage":{{"input_tokens":40000,"output_tokens":200,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}\n' "$SEQ"
printf '{{"type":"result","subtype":"success","result":"%s","usage":{{"input_tokens":40000,"output_tokens":200}}}}\n' "$RESULT_TEXT"
"#,
        calls_dir = calls_dir.display(),
        hold_flag = hold_flag.display(),
        started_flag = started_flag.display(),
        release_flag = release_flag.display(),
    );
    write_executable(&script_path, &script);

    let srv1 = spawn_server_subprocess(&root, &script_path, false).await;
    let (st_sess, created) = http_req(
        srv1.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "C52 queue cancel recovery"
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st_sess, StatusCode::CREATED, "resp={created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st_done_create, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-q-done",
            "originTurnSeq": 1,
            "title": "Completed foundation task",
            "assignee": "device-a",
            "expectedRevision": 0
        })),
    )
    .await
    .expect("create done item");
    assert_eq!(st_done_create, StatusCode::CREATED);

    let (st_done_close, done_close) = http_req(
        srv1.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-q-done"),
        Some(json!({
            "status": "verified_done",
            "evidenceRef": "cargo test work_items PASS",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("close done item");
    assert_eq!(st_done_close, StatusCode::OK, "resp={done_close}");

    let (st_open_create, open_create) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-q-open",
            "originTurnSeq": 2,
            "title": "Survive compaction and queue cancel",
            "assignee": "device-b",
            "dependsOn": ["wi-q-done"],
            "verbatimConstraint": "Must survive queue cancel and restart",
            "expectedRevision": 0
        })),
    )
    .await
    .expect("create open item");
    assert_eq!(st_open_create, StatusCode::CREATED, "resp={open_create}");

    let (st_t0, t0_resp) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "VALID_BASELINE_GOAL_SENTINEL" })),
    )
    .await
    .expect("send valid baseline turn");
    assert_eq!(st_t0, StatusCode::OK, "resp={t0_resp}");
    let baseline_turn_id = t0_resp["turnId"]
        .as_str()
        .expect("baseline turnId")
        .to_string();
    let _ = wait_for_prompt_file(&calls_dir, 1).await;
    wait_for_session_idle(srv1.port, &sid, false).await;

    let (st_t1, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "HELD_INTERRUPTED_TURN_SENTINEL" })),
    )
    .await
    .expect("start held turn 2");
    assert_eq!(st_t1, StatusCode::OK);
    let _ = wait_for_file(&started_flag).await;

    let (st_q_add, q_add) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({ "input": { "text": "CANCELLED_QUEUE_DRAFT_SENTINEL" } })),
    )
    .await
    .expect("enqueue draft message");
    assert_eq!(st_q_add, StatusCode::CREATED, "q_add={q_add}");
    let q_msg_id = q_add["message"]["id"]
        .as_str()
        .expect("queued draft id")
        .to_string();

    let (st_q_del, q_del) = http_req(
        srv1.port,
        Method::DELETE,
        &format!("/api/sessions/{sid}/queue/{q_msg_id}"),
        None,
    )
    .await
    .expect("cancel queued draft message");
    assert_eq!(st_q_del, StatusCode::OK, "q_del={q_del}");
    assert_eq!(q_del["messages"].as_array().map(Vec::len), Some(0));

    let (st_q_del_again, q_del_again) = http_req(
        srv1.port,
        Method::DELETE,
        &format!("/api/sessions/{sid}/queue/{q_msg_id}"),
        None,
    )
    .await
    .expect("repeat cancel queued draft message");
    assert_eq!(st_q_del_again, StatusCode::NOT_FOUND, "resp={q_del_again}");
    assert_eq!(
        q_del_again["error"]["code"].as_str(),
        Some("queue_item_not_found")
    );

    let (st_queued_turn, queued_turn) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "CANCELLED_QUEUED_TURN_SENTINEL" })),
    )
    .await
    .expect("queue follow-up turn while running");
    assert_eq!(st_queued_turn, StatusCode::OK, "resp={queued_turn}");
    assert_eq!(queued_turn["status"], json!("queued"), "resp={queued_turn}");
    let queued_turn_id = queued_turn["turnId"]
        .as_str()
        .expect("queued turnId")
        .to_string();
    let queued_item_id = queued_turn["itemId"]
        .as_str()
        .expect("queued itemId")
        .to_string();
    assert!(!queued_turn_id.is_empty());
    assert!(!queued_item_id.is_empty());

    let (st_int, int_resp) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/interrupt"),
        Some(json!({})),
    )
    .await
    .expect("interrupt running and queued turns");
    assert_eq!(st_int, StatusCode::OK, "resp={int_resp}");
    fs::write(&release_flag, "1").expect("release gate");
    wait_for_session_idle(srv1.port, &sid, true).await;

    assert_eq!(
        fs::read_to_string(calls_dir.join("count"))
            .unwrap_or_default()
            .trim(),
        "2",
        "cancelled queue items must never execute"
    );
    assert!(!calls_dir.join("call-3.prompt").exists());

    let forbidden_cancelled = [
        "CANCELLED_QUEUE_DRAFT_SENTINEL",
        "CANCELLED_QUEUED_TURN_SENTINEL",
        "HELD_INTERRUPTED_TURN_SENTINEL",
    ];

    let (st_pre_compact, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Pre-compaction follow-up after queue cancel" })),
    )
    .await
    .expect("send pre-compaction turn");
    assert_eq!(st_pre_compact, StatusCode::OK);
    let p3 = wait_for_prompt_file(&calls_dir, 3).await;
    wait_for_session_idle(srv1.port, &sid, false).await;
    assert!(
        p3.contains("[Previous Conversation Handoff]"),
        "pre-compaction turn must include handoff: {p3}"
    );
    assert!(
        p3.contains("VALID_BASELINE_GOAL_SENTINEL")
            && p3.contains("VALID_BASELINE_ASSISTANT_REPLY"),
        "pre-compaction handoff must preserve completed conversation: {p3}"
    );
    let p3_block = extract_open_work_items_block(&p3);
    assert!(
        p3_block.contains("wi-q-open"),
        "missing wi-q-open: {p3_block}"
    );
    assert!(
        !p3_block.contains("Completed foundation task"),
        "completed item must not resurrect before compaction: {p3_block}"
    );
    for forbidden in forbidden_cancelled {
        assert!(
            !p3.contains(forbidden),
            "pre-compaction prompt leaked {forbidden}: {p3}"
        );
    }

    let (st_compact_1, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await
    .expect("compact session before restart");
    assert_eq!(st_compact_1, StatusCode::OK);

    let (st_post_compact, _) = http_req(
        srv1.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Post-compaction check before restart" })),
    )
    .await
    .expect("send post-compaction turn");
    assert_eq!(st_post_compact, StatusCode::OK);
    let p4 = wait_for_prompt_file(&calls_dir, 4).await;
    wait_for_session_idle(srv1.port, &sid, false).await;
    let (p4_summary, p4_handoff) = p4
        .split_once("[Previous Conversation Handoff]")
        .expect("post-compaction prompt must include both summary and handoff");
    assert!(
        p4_summary.contains("[Conversation Summary]"),
        "missing [Conversation Summary]: {p4_summary}"
    );
    assert!(
        p4_summary.contains("VALID_BASELINE_GOAL_SENTINEL"),
        "post-compaction summary must preserve valid baseline: {p4_summary}"
    );
    assert!(
        p4_handoff.contains("VALID_BASELINE_GOAL_SENTINEL")
            && p4_handoff.contains("VALID_BASELINE_ASSISTANT_REPLY"),
        "post-compaction handoff must preserve valid baseline: {p4_handoff}"
    );
    let p4_block = extract_open_work_items_block(&p4);
    assert!(
        p4_block.contains("wi-q-open"),
        "missing wi-q-open: {p4_block}"
    );
    assert!(
        !p4_block.contains("Completed foundation task"),
        "completed item must not resurrect after compaction: {p4_block}"
    );
    for forbidden in forbidden_cancelled {
        assert!(
            !p4_summary.contains(forbidden),
            "post-compaction [Conversation Summary] leaked {forbidden}: {p4_summary}"
        );
        assert!(
            !p4_handoff.contains(forbidden),
            "post-compaction [Previous Conversation Handoff] leaked {forbidden}: {p4_handoff}"
        );
    }

    drop(srv1);
    let srv2 = spawn_server_subprocess(&root, &script_path, false).await;

    let (st_snap, snap) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("device B snapshot after restart");
    assert_eq!(st_snap, StatusCode::OK, "snap={snap}");
    let snap_turns = snap["turns"].as_array().expect("turns after restart");
    let baseline_turn = snap_turns
        .iter()
        .find(|t| t["id"] == baseline_turn_id)
        .expect("baseline completed turn preserved after restart");
    assert_eq!(baseline_turn["status"], json!("completed"));
    let cancelled_turn = snap_turns
        .iter()
        .find(|t| t["id"] == queued_turn_id)
        .expect("queued turn record preserved after restart");
    assert_eq!(
        cancelled_turn["status"],
        json!("interrupted"),
        "cancelled queued turn must settle as interrupted after restart: {cancelled_turn}"
    );
    let snap_items = snap["items"].as_array().expect("items after restart");
    assert!(
        snap_items
            .iter()
            .any(|entry| entry["item"]["input"]["text"] == json!("VALID_BASELINE_GOAL_SENTINEL")),
        "original user transcript must remain intact after restart: {snap}"
    );
    assert!(
        snap_items
            .iter()
            .any(|entry| entry["item"]["text"] == json!("VALID_BASELINE_ASSISTANT_REPLY")),
        "original assistant transcript must remain intact after restart: {snap}"
    );
    assert!(
        snap_items
            .iter()
            .any(|entry| entry["item"]["id"] == queued_item_id),
        "expected queued itemId {queued_item_id} in snapshot: {snap}"
    );

    for (method, path) in [
        (
            Method::DELETE,
            format!("/api/sessions/{sid}/queue/{q_msg_id}"),
        ),
        (
            Method::POST,
            format!("/api/sessions/{sid}/queue/{q_msg_id}/send-now"),
        ),
        (
            Method::DELETE,
            format!("/api/sessions/{sid}/queue/{queued_turn_id}"),
        ),
        (
            Method::DELETE,
            format!("/api/sessions/{sid}/queue/{queued_item_id}"),
        ),
    ] {
        let (st_post_restart_rej, rej_body) = http_req(srv2.port, method, &path, None)
            .await
            .expect("post-restart cancel rejection");
        assert_eq!(
            st_post_restart_rej,
            StatusCode::NOT_FOUND,
            "path={path} body={rej_body}"
        );
        assert_eq!(
            rej_body["error"]["code"].as_str(),
            Some("queue_item_not_found"),
            "path={path} body={rej_body}"
        );
    }

    let (st_stale_after_restart, stale_after_restart) = http_req(
        srv2.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-q-done"),
        Some(json!({
            "status": "open",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("stale revision rejection after restart");
    assert_eq!(
        st_stale_after_restart,
        StatusCode::CONFLICT,
        "resp={stale_after_restart}"
    );
    assert_eq!(
        stale_after_restart["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let items = snap["workItems"].as_array().expect("workItems");
    assert_eq!(items.len(), 2, "items={items:?}");
    let open_item = items.iter().find(|i| i["id"] == "wi-q-open").expect("open");
    assert_eq!(open_item["status"], json!("open"));
    assert_eq!(open_item["revision"], json!(1));
    assert_eq!(open_item["assignee"], json!("device-b"));
    assert_eq!(open_item["dependsOn"], json!(["wi-q-done"]));
    assert_eq!(
        open_item["verbatimConstraint"],
        json!("Must survive queue cancel and restart")
    );
    let done_item = items.iter().find(|i| i["id"] == "wi-q-done").expect("done");
    assert_eq!(done_item["status"], json!("verified_done"));
    assert_eq!(
        done_item["evidenceRef"],
        json!("cargo test work_items PASS")
    );

    let (st_q_list, q_list) = http_req(
        srv2.port,
        Method::GET,
        &format!("/api/sessions/{sid}/queue"),
        None,
    )
    .await
    .expect("check queue after restart");
    assert_eq!(st_q_list, StatusCode::OK, "q_list={q_list}");
    assert_eq!(q_list["messages"].as_array().map(Vec::len), Some(0));

    let (st_compact_2, _) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await
    .expect("compact session after restart");
    assert_eq!(st_compact_2, StatusCode::OK);

    let (st_t2, _) = http_req(
        srv2.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Continue on device B after queue cancel and restart" })),
    )
    .await
    .expect("send post-restart turn");
    assert_eq!(st_t2, StatusCode::OK);
    let p5 = wait_for_prompt_file(&calls_dir, 5).await;
    wait_for_session_idle(srv2.port, &sid, false).await;
    let (p5_summary, p5_handoff) = p5
        .split_once("[Previous Conversation Handoff]")
        .expect("post-restart prompt must include both summary and handoff");
    assert!(
        p5_summary.contains("[Conversation Summary]"),
        "missing post-restart [Conversation Summary]: {p5_summary}"
    );
    assert!(
        p5_summary.contains("VALID_BASELINE_GOAL_SENTINEL"),
        "post-restart summary must preserve valid baseline: {p5_summary}"
    );
    assert!(
        p5_handoff.contains("VALID_BASELINE_GOAL_SENTINEL")
            && p5_handoff.contains("VALID_BASELINE_ASSISTANT_REPLY"),
        "post-restart handoff must preserve valid baseline: {p5_handoff}"
    );
    let p5_block = extract_open_work_items_block(&p5);
    assert!(
        p5_block.contains("wi-q-open"),
        "missing wi-q-open: {p5_block}"
    );
    assert!(
        p5_block.contains("Must survive queue cancel and restart"),
        "missing verbatimConstraint: {p5_block}"
    );
    assert!(
        !p5_block.contains("Completed foundation task"),
        "completed item must not resurrect in {p5_block}"
    );
    for forbidden in forbidden_cancelled {
        assert!(
            !p5_summary.contains(forbidden),
            "post-restart [Conversation Summary] leaked {forbidden}: {p5_summary}"
        );
        assert!(
            !p5_handoff.contains(forbidden),
            "post-restart [Previous Conversation Handoff] leaked {forbidden}: {p5_handoff}"
        );
    }

    drop(srv2);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn d23_s1b_work_items_human_protection_pinning_cas_and_idempotency_e2e() {
    let root = unique_temp_dir("d23-s1b-protection");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let (fake_claude, _, _) = write_recording_fake_claude(&root);
    let srv = spawn_server_subprocess(&root, &fake_claude, false).await;

    let (st_sess, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "D23 S1B protection session"
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st_sess, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().unwrap().to_string();

    let (st_create, create_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-protected",
            "title": "Owner locked requirement",
            "expectedRevision": 0,
            "idempotencyKey": "d23-s1b-create-1"
        })),
    )
    .await
    .expect("human creates item");
    assert_eq!(st_create, StatusCode::CREATED, "resp={create_resp}");
    assert_eq!(create_resp["workItem"]["revision"], json!(1));
    assert_eq!(create_resp["protection"]["humanProtected"], json!(true));
    assert_eq!(create_resp["protection"]["pinned"], json!(false));
    assert_eq!(create_resp["protection"]["aiEditAllowed"], json!(false));
    assert_eq!(create_resp["protection"]["lastEditor"], json!("human"));
    assert!(create_resp["protection"]["lastHumanEditAt"].is_string());

    let (st_replay, replay_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-protected",
            "title": "Owner locked requirement",
            "expectedRevision": 0,
            "idempotencyKey": "d23-s1b-create-1"
        })),
    )
    .await
    .expect("idempotent replay");
    assert_eq!(st_replay, StatusCode::OK, "resp={replay_resp}");
    assert_eq!(replay_resp["deduplicated"], json!(true));

    let (st_idem_mismatch, idem_mismatch) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-protected",
            "title": "Owner locked requirement",
            "expectedRevision": 0,
            "pinned": true,
            "idempotencyKey": "d23-s1b-create-1"
        })),
    )
    .await
    .expect("idempotency mismatch");
    assert_eq!(
        st_idem_mismatch,
        StatusCode::CONFLICT,
        "resp={idem_mismatch}"
    );
    assert_eq!(
        idem_mismatch["error"]["code"].as_str(),
        Some("work_item_idempotency_conflict")
    );

    let (st_dup_create, dup_create) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-protected",
            "title": "Overwrite attempt",
            "expectedRevision": 0
        })),
    )
    .await
    .expect("duplicate create");
    assert_eq!(st_dup_create, StatusCode::CONFLICT, "resp={dup_create}");
    assert_eq!(
        dup_create["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_mcp_block, mcp_block) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 301,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-protected",
                    "status": "in_progress",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("mcp blocked on human protected row");
    assert_eq!(st_mcp_block, StatusCode::OK, "resp={mcp_block}");
    assert!(mcp_block.get("result").is_none());
    assert_eq!(mcp_block["error"]["code"], -32003);
    assert_eq!(
        mcp_block["error"]["data"]["code"].as_str(),
        Some("work_item_human_protected")
    );

    let (st_mcp_flag, mcp_flag) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 302,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-protected",
                    "status": "in_progress",
                    "aiEditAllowed": true
                }
            }
        })),
    )
    .await
    .expect("mcp rejected on unknown protection arg");
    assert_eq!(st_mcp_flag, StatusCode::OK, "resp={mcp_flag}");
    assert!(mcp_flag.get("result").is_none());
    assert_eq!(
        mcp_flag["error"]["data"]["code"].as_str(),
        Some("unknown_mcp_argument")
    );

    let (st_grant, grant_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-protected"),
        Some(json!({
            "aiEditAllowed": true,
            "expectedRevision": 1
        })),
    )
    .await
    .expect("human grants aiEditAllowed");
    assert_eq!(st_grant, StatusCode::OK, "resp={grant_resp}");
    assert_eq!(grant_resp["workItem"]["revision"], json!(2));
    assert_eq!(grant_resp["protection"]["aiEditAllowed"], json!(true));
    assert_eq!(grant_resp["protection"]["humanProtected"], json!(false));

    let (st_mcp_ok, mcp_ok) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 303,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-protected",
                    "status": "in_progress",
                    "expectedRevision": 2
                }
            }
        })),
    )
    .await
    .expect("mcp allowed after human grant");
    assert_eq!(st_mcp_ok, StatusCode::OK, "resp={mcp_ok}");
    assert_eq!(
        mcp_ok["result"]["structuredContent"]["workItem"]["revision"],
        json!(3)
    );

    let (st_stale, stale_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-protected"),
        Some(json!({
            "title": "Stale human edit",
            "expectedRevision": 2
        })),
    )
    .await
    .expect("stale revision rejected");
    assert_eq!(st_stale, StatusCode::CONFLICT, "resp={stale_resp}");
    assert_eq!(
        stale_resp["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );
    assert!(
        stale_resp["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("current revision is 3")
    );

    let (st_pin, pin_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-protected"),
        Some(json!({
            "pinned": true,
            "expectedRevision": 3
        })),
    )
    .await
    .expect("human pins item");
    assert_eq!(st_pin, StatusCode::OK, "resp={pin_resp}");
    assert_eq!(pin_resp["workItem"]["revision"], json!(4));
    assert_eq!(pin_resp["protection"]["pinned"], json!(true));

    let (st_mcp_pin_block, mcp_pin_block) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 304,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-protected",
                    "status": "blocked",
                    "expectedRevision": 4
                }
            }
        })),
    )
    .await
    .expect("mcp blocked by pin");
    assert_eq!(st_mcp_pin_block, StatusCode::OK, "resp={mcp_pin_block}");
    assert!(mcp_pin_block.get("result").is_none());
    assert_eq!(
        mcp_pin_block["error"]["data"]["code"].as_str(),
        Some("work_item_human_protected")
    );

    let (st_list, list_resp) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items"),
        None,
    )
    .await
    .expect("list with protections");
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(
        list_resp["protections"]["wi-protected"]["pinned"],
        json!(true)
    );

    let (st_hist, hist_resp) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items/wi-protected/history"),
        None,
    )
    .await
    .expect("history with protection");
    assert_eq!(st_hist, StatusCode::OK);
    assert_eq!(hist_resp["protection"]["pinned"], json!(true));
    assert_eq!(hist_resp["history"].as_array().map(Vec::len), Some(4));

    let (st_missing_create, missing_create) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-missing-rev",
            "title": "Missing revision on caller ID create"
        })),
    )
    .await
    .expect("missing expectedRevision on caller-chosen create");
    assert_eq!(
        st_missing_create,
        StatusCode::CONFLICT,
        "resp={missing_create}"
    );
    assert_eq!(
        missing_create["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_missing_patch, missing_patch) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-protected"),
        Some(json!({ "title": "Missing revision on patch" })),
    )
    .await
    .expect("missing expectedRevision on patch");
    assert_eq!(
        st_missing_patch,
        StatusCode::CONFLICT,
        "resp={missing_patch}"
    );
    assert_eq!(
        missing_patch["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_zero_existing, zero_existing) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-protected",
            "title": "Zero rev on existing",
            "expectedRevision": 0
        })),
    )
    .await
    .expect("expectedRevision 0 on existing row");
    assert_eq!(
        st_zero_existing,
        StatusCode::CONFLICT,
        "resp={zero_existing}"
    );
    assert_eq!(
        zero_existing["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_nonzero_missing, nonzero_missing) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-does-not-exist",
            "title": "Nonzero rev on missing row",
            "expectedRevision": 1
        })),
    )
    .await
    .expect("non-zero expectedRevision on missing row");
    assert_eq!(
        st_nonzero_missing,
        StatusCode::CONFLICT,
        "resp={nonzero_missing}"
    );
    assert_eq!(
        nonzero_missing["error"]["code"].as_str(),
        Some("work_item_revision_conflict")
    );

    let (st_snap_replay, snap_replay) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "id": "wi-protected",
            "title": "Owner locked requirement",
            "expectedRevision": 0,
            "idempotencyKey": "d23-s1b-create-1"
        })),
    )
    .await
    .expect("replay rev 1 create after rev 4 pin");
    assert_eq!(st_snap_replay, StatusCode::OK, "resp={snap_replay}");
    assert_eq!(snap_replay["deduplicated"], json!(true));
    assert_eq!(snap_replay["workItem"]["revision"], json!(1));
    assert_eq!(snap_replay["protection"]["pinned"], json!(false));

    let (st_batch, batch_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "idempotencyKey": "d23-r3-batch-key-1",
            "items": [{
                "id": "wi-batch-prot",
                "title": "Batch protection item",
                "humanProtected": false,
                "expectedRevision": 0
            }]
        })),
    )
    .await
    .expect("batch create with humanProtected=false");
    assert_eq!(st_batch, StatusCode::CREATED, "resp={batch_resp}");
    assert_eq!(
        batch_resp["protections"]["wi-batch-prot"]["humanProtected"],
        json!(false)
    );
    assert_eq!(
        batch_resp["protections"]["wi-batch-prot"]["aiEditAllowed"],
        json!(true)
    );
    assert_eq!(
        batch_resp["itemProtections"]["wi-batch-prot"]["humanProtected"],
        json!(false)
    );
    assert_eq!(
        batch_resp["protections"]["wi-protected"]["pinned"],
        json!(true)
    );

    let (st_mcp_delegated, mcp_delegated) = http_req(
        srv.port,
        Method::POST,
        "/mcp",
        Some(json!({
            "jsonrpc": "2.0",
            "id": 305,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "sessionId": sid,
                    "itemId": "wi-batch-prot",
                    "status": "in_progress",
                    "expectedRevision": 1
                }
            }
        })),
    )
    .await
    .expect("mcp edits item created with humanProtected=false");
    assert_eq!(st_mcp_delegated, StatusCode::OK, "resp={mcp_delegated}");
    assert_eq!(
        mcp_delegated["result"]["structuredContent"]["workItem"]["revision"],
        json!(2)
    );

    let (st_pin_batch, pin_batch) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-batch-prot"),
        Some(json!({
            "pinned": true,
            "expectedRevision": 2
        })),
    )
    .await
    .expect("pin batch item at rev 3");
    assert_eq!(st_pin_batch, StatusCode::OK, "resp={pin_batch}");
    assert_eq!(pin_batch["protection"]["pinned"], json!(true));

    let (st_batch_replay, batch_replay) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "idempotencyKey": "d23-r3-batch-key-1",
            "items": [{
                "id": "wi-batch-prot",
                "title": "Batch protection item",
                "humanProtected": false,
                "expectedRevision": 0
            }]
        })),
    )
    .await
    .expect("replay batch create after pin");
    assert_eq!(st_batch_replay, StatusCode::OK, "resp={batch_replay}");
    assert_eq!(batch_replay["deduplicated"], json!(true));
    assert_eq!(batch_replay["items"][0]["revision"], json!(1));
    assert_eq!(
        batch_replay["itemProtections"]["wi-batch-prot"]["pinned"],
        json!(false)
    );
    assert_eq!(
        batch_replay["protections"]["wi-batch-prot"]["pinned"],
        json!(true)
    );
    assert_eq!(
        batch_replay["protections"]["wi-protected"]["pinned"],
        json!(true)
    );
    assert_eq!(
        batch_replay["protections"].as_object().map(|m| m.len()),
        batch_replay["workItems"].as_array().map(Vec::len)
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn done_report_e2e_through_mcp_scoped_token_and_rest_across_unseen_provider() {
    let root = unique_temp_dir("done-report-e2e");
    let cwd = root.join("repo");
    fs::create_dir_all(&cwd).expect("create cwd");
    let srv = spawn_server_subprocess(&root, &root.join("no-real-provider-cli"), false).await;

    let (st_a, created_a) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Done report session"
        })),
    )
    .await
    .expect("create session a");
    assert_eq!(st_a, StatusCode::CREATED, "resp={created_a}");
    let sid_a = created_a["sessionId"].as_str().unwrap().to_string();

    let (st_u, created_u) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "Unseen provider session"
        })),
    )
    .await
    .expect("create unseen provider session");
    assert_eq!(st_u, StatusCode::CREATED, "resp={created_u}");
    let sid_u = created_u["sessionId"].as_str().unwrap().to_string();

    let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
        .expect("open server db");
    let tok_a = "wi-done-report-tok-a-0123456789";
    let tok_u = "wi-done-report-tok-u-0123456789";
    db.issue_mcp_token(
        tok_a,
        af_desk_server::work_items::MCP_ROLE_SESSION_WORK_ITEMS,
        &sid_a,
        None,
    )
    .expect("issue token a");
    db.issue_mcp_token(
        tok_u,
        af_desk_server::work_items::MCP_ROLE_SESSION_WORK_ITEMS,
        &sid_u,
        None,
    )
    .expect("issue token u");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET provider = 'unseen_future_provider_xyz' WHERE id = ?1",
            [&sid_u],
        )
        .map_err(af_desk_db::DbError::from)
    })
    .expect("set unseen provider name");

    let (_, upsert_reject) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "id": "wi-dr-1",
                    "title": "Task with report",
                    "status": "in_progress",
                    "expectedRevision": 0,
                    "doneEvidence": "should be rejected"
                }
            }
        })),
    )
    .await
    .expect("upsert with doneEvidence rejected");
    assert_eq!(
        upsert_reject["error"]["data"]["code"].as_str(),
        Some("unknown_mcp_argument"),
        "resp={upsert_reject}"
    );

    let (_, upsert_batch_reject) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "items": [{
                        "id": "wi-dr-1",
                        "title": "Task with report",
                        "expectedRevision": 0,
                        "doneEvidence": "should be rejected"
                    }]
                }
            }
        })),
    )
    .await
    .expect("batch upsert with doneEvidence rejected");
    assert_eq!(
        upsert_batch_reject["error"]["data"]["code"].as_str(),
        Some("unknown_mcp_argument"),
        "resp={upsert_batch_reject}"
    );

    let (st_up, up_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "id": "wi-dr-1",
                    "title": "Task with report",
                    "status": "in_progress",
                    "expectedRevision": 0
                }
            }
        })),
    )
    .await
    .expect("upsert wi-dr-1");
    assert_eq!(st_up, StatusCode::OK, "resp={up_resp}");
    assert_eq!(
        up_resp["result"]["structuredContent"]["workItem"]["doneReport"],
        json!(null),
        "resp={up_resp}"
    );
    assert_eq!(
        up_resp["result"]["structuredContent"]["workItem"]["revision"],
        json!(1),
        "resp={up_resp}"
    );

    let bad_cases = [
        (
            "in_progress",
            json!("   "),
            -32602,
            "evidence_required_for_completion",
        ),
        (
            "in_progress",
            json!("x".repeat(2_001)),
            -32602,
            "invalid_work_item_evidence_too_long",
        ),
        (
            "in_progress",
            json!("가".repeat(2_001)),
            -32602,
            "invalid_work_item_evidence_too_long",
        ),
        (
            "in_progress",
            json!(format!("  {}  ", "x".repeat(1_999))),
            -32602,
            "invalid_work_item_evidence_too_long",
        ),
        (
            "in_progress",
            json!(null),
            -32602,
            "invalid_work_item_evidence",
        ),
        (
            "in_progress",
            json!(123),
            -32602,
            "invalid_work_item_evidence",
        ),
        (
            "in_progress",
            json!(true),
            -32602,
            "invalid_work_item_evidence",
        ),
        (
            "in_progress",
            json!(["bad"]),
            -32602,
            "invalid_work_item_evidence",
        ),
        (
            "in_progress",
            json!("user_confirmed"),
            -32003,
            "mcp_user_confirmed_forbidden",
        ),
        (
            "in_progress",
            json!("todo_list:1"),
            -32602,
            "provider_checklist_not_completion_evidence",
        ),
        (
            "open",
            json!("cargo test PASS"),
            -32602,
            "invalid_work_item_evidence",
        ),
        (
            "verified_done",
            json!("cargo test PASS"),
            -32003,
            "mcp_user_only_status",
        ),
    ];
    for (idx, (status, ev, rpc_code, err_code)) in bad_cases.into_iter().enumerate() {
        let (_, resp) = http_req_with_bearer(
            srv.port,
            Method::POST,
            "/mcp",
            tok_a,
            Some(json!({
                "jsonrpc": "2.0",
                "id": 100 + idx,
                "method": "tools/call",
                "params": {
                    "name": "desk_session_work_items_transition",
                    "arguments": {
                        "itemId": "wi-dr-1",
                        "status": status,
                        "expectedRevision": 1,
                        "doneEvidence": ev
                    }
                }
            })),
        )
        .await
        .expect("reject invalid doneEvidence");
        assert!(resp.get("result").is_none(), "resp={resp}");
        assert_eq!(resp["error"]["code"], rpc_code, "resp={resp}");
        assert_eq!(
            resp["error"]["data"]["code"].as_str(),
            Some(err_code),
            "resp={resp}"
        );
    }

    let (st_rest_patch, rest_patch) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid_a}/work-items/wi-dr-1"),
        Some(json!({
            "status": "in_progress",
            "expectedRevision": 1,
            "doneEvidence": "rest cannot set"
        })),
    )
    .await
    .expect("rest patch ignores doneEvidence");
    assert_eq!(st_rest_patch, StatusCode::OK, "resp={rest_patch}");
    assert_eq!(
        rest_patch["workItem"]["doneReport"],
        json!(null),
        "resp={rest_patch}"
    );
    assert_eq!(rest_patch["workItem"]["revision"], json!(1));

    let events_before: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'session.work_items.updated'",
                [&sid_a],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count events before report");

    let secret = "sk-proj-canary1234567890abcdef";
    let report_evidence = format!("unit tests ok token={secret}");
    let (_, report_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 200,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 1,
                    "idempotencyKey": "dr-key-1",
                    "doneEvidence": report_evidence
                }
            }
        })),
    )
    .await
    .expect("report doneEvidence via mcp");
    assert_eq!(
        report_resp["result"]["isError"],
        json!(false),
        "resp={report_resp}"
    );
    let reported_item = &report_resp["result"]["structuredContent"]["workItem"];
    assert_eq!(reported_item["status"], json!("in_progress"));
    assert_eq!(reported_item["evidenceRef"], json!(null));
    assert_eq!(reported_item["revision"], json!(2));
    let ev_text = reported_item["doneReport"]["evidence"]
        .as_str()
        .expect("doneReport.evidence");
    assert!(ev_text.contains("unit tests ok"), "ev={ev_text}");
    assert!(!ev_text.contains(secret), "secret leaked: {ev_text}");
    assert_eq!(
        reported_item["doneReport"]["reportedAt"],
        reported_item["updatedAt"]
    );

    let events_after: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'session.work_items.updated'",
                [&sid_a],
                |r| r.get(0),
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count events after report");
    assert_eq!(events_after, events_before + 1);

    let (st_list, rest_list) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/work-items"),
        None,
    )
    .await
    .expect("rest list work items");
    assert_eq!(st_list, StatusCode::OK, "resp={rest_list}");
    assert_eq!(rest_list["isRunDoneTruth"], json!(false));
    assert_eq!(
        rest_list["workItems"][0]["doneReport"],
        reported_item["doneReport"]
    );

    let (st_snap, snap) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/snapshot"),
        None,
    )
    .await
    .expect("get snapshot");
    assert_eq!(st_snap, StatusCode::OK, "resp={snap}");
    assert_eq!(
        snap["workItems"][0]["doneReport"],
        reported_item["doneReport"]
    );

    let (_, null_after_set) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2002,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 2,
                    "doneEvidence": null
                }
            }
        })),
    )
    .await
    .expect("explicit null doneEvidence must fail without clearing");
    assert!(
        null_after_set.get("result").is_none(),
        "resp={null_after_set}"
    );
    assert_eq!(
        null_after_set["error"]["code"], -32602,
        "resp={null_after_set}"
    );
    assert_eq!(
        null_after_set["error"]["data"]["code"].as_str(),
        Some("invalid_work_item_evidence"),
        "resp={null_after_set}"
    );
    let (st_after_null, list_after_null) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/work-items"),
        None,
    )
    .await
    .expect("list after explicit null rejection");
    assert_eq!(st_after_null, StatusCode::OK, "resp={list_after_null}");
    assert_eq!(
        list_after_null["workItems"][0]["doneReport"],
        reported_item["doneReport"]
    );

    let (_, replay_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2003,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 1,
                    "idempotencyKey": "dr-key-1",
                    "doneEvidence": report_evidence
                }
            }
        })),
    )
    .await
    .expect("idempotent replay for doneEvidence");
    assert_eq!(
        replay_resp["result"]["isError"],
        json!(false),
        "resp={replay_resp}"
    );
    assert_eq!(
        replay_resp["result"]["structuredContent"]["deduplicated"],
        json!(true)
    );
    assert_eq!(
        replay_resp["result"]["structuredContent"]["workItem"]["doneReport"],
        reported_item["doneReport"]
    );
    assert_eq!(
        replay_resp["result"]["structuredContent"]["workItem"]["revision"],
        json!(2)
    );

    let (_, conflict_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2004,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 1,
                    "idempotencyKey": "dr-key-1",
                    "doneEvidence": "different proof"
                }
            }
        })),
    )
    .await
    .expect("idempotency conflict for different doneEvidence");
    assert!(
        conflict_resp.get("result").is_none(),
        "resp={conflict_resp}"
    );
    assert_eq!(
        conflict_resp["error"]["code"], -32009,
        "resp={conflict_resp}"
    );
    assert_eq!(
        conflict_resp["error"]["data"]["code"].as_str(),
        Some("work_item_idempotency_conflict"),
        "resp={conflict_resp}"
    );

    let (st_pin, pin_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid_a}/work-items/wi-dr-1"),
        Some(json!({ "pinned": true, "expectedRevision": 2 })),
    )
    .await
    .expect("protection-only pin preserves doneReport");
    assert_eq!(st_pin, StatusCode::OK, "resp={pin_resp}");
    assert_eq!(pin_resp["workItem"]["revision"], json!(3));
    assert_eq!(
        pin_resp["workItem"]["doneReport"],
        reported_item["doneReport"]
    );
    assert_eq!(pin_resp["protection"]["pinned"], json!(true));
    assert_eq!(pin_resp["protection"]["humanProtected"], json!(false));
    assert_eq!(pin_resp["protection"]["aiEditAllowed"], json!(true));

    let (st_unpin, unpin_resp) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid_a}/work-items/wi-dr-1"),
        Some(json!({ "pinned": false, "expectedRevision": 3 })),
    )
    .await
    .expect("protection-only unpin preserves doneReport");
    assert_eq!(st_unpin, StatusCode::OK, "resp={unpin_resp}");
    assert_eq!(unpin_resp["workItem"]["revision"], json!(4));
    assert_eq!(
        unpin_resp["workItem"]["doneReport"],
        reported_item["doneReport"]
    );
    assert_eq!(unpin_resp["protection"]["pinned"], json!(false));
    assert_eq!(unpin_resp["protection"]["humanProtected"], json!(false));
    assert_eq!(unpin_resp["protection"]["aiEditAllowed"], json!(true));

    let utf8_exact = "가".repeat(2_000);
    let (_, utf8_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2001,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 4,
                    "doneEvidence": utf8_exact
                }
            }
        })),
    )
    .await
    .expect("exact 2000-char utf8 doneEvidence succeeds");
    assert_eq!(
        utf8_resp["result"]["isError"],
        json!(false),
        "resp={utf8_resp}"
    );
    assert_eq!(
        utf8_resp["result"]["structuredContent"]["workItem"]["doneReport"]["evidence"],
        json!(utf8_exact)
    );
    assert_eq!(
        utf8_resp["result"]["structuredContent"]["workItem"]["revision"],
        json!(5)
    );

    let (st_verify_no_ev, verify_no_ev) = http_req(
        srv.port,
        Method::PATCH,
        &format!("/api/sessions/{sid_a}/work-items/wi-dr-1"),
        Some(json!({ "status": "verified_done", "expectedRevision": 5 })),
    )
    .await
    .expect("human verify without evidenceRef must fail");
    assert_eq!(
        st_verify_no_ev,
        StatusCode::BAD_REQUEST,
        "resp={verify_no_ev}"
    );
    assert_eq!(
        verify_no_ev["error"]["code"].as_str(),
        Some("evidence_required_for_completion")
    );

    let (_, omit_clear_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2005,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 5
                }
            }
        })),
    )
    .await
    .expect("omitting doneEvidence on agent in_progress transition clears doneReport");
    assert_eq!(
        omit_clear_resp["result"]["isError"],
        json!(false),
        "resp={omit_clear_resp}"
    );
    let omit_cleared_item = &omit_clear_resp["result"]["structuredContent"]["workItem"];
    assert!(
        omit_cleared_item
            .as_object()
            .unwrap()
            .contains_key("doneReport")
    );
    assert_eq!(omit_cleared_item["doneReport"], json!(null));
    assert_eq!(omit_cleared_item["revision"], json!(6));

    let (_, rereport_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 2006,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "in_progress",
                    "expectedRevision": 6,
                    "doneEvidence": "re-reported proof"
                }
            }
        })),
    )
    .await
    .expect("re-report doneEvidence before blocked clear");
    assert_eq!(
        rereport_resp["result"]["isError"],
        json!(false),
        "resp={rereport_resp}"
    );
    assert_eq!(
        rereport_resp["result"]["structuredContent"]["workItem"]["doneReport"]["evidence"],
        json!("re-reported proof")
    );
    assert_eq!(
        rereport_resp["result"]["structuredContent"]["workItem"]["revision"],
        json!(7)
    );

    let (_, clear_resp) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-dr-1",
                    "status": "blocked",
                    "expectedRevision": 7
                }
            }
        })),
    )
    .await
    .expect("status change clears doneReport");
    let blocked_cleared_item = &clear_resp["result"]["structuredContent"]["workItem"];
    assert!(
        blocked_cleared_item
            .as_object()
            .unwrap()
            .contains_key("doneReport")
    );
    assert_eq!(
        blocked_cleared_item["doneReport"],
        json!(null),
        "resp={clear_resp}"
    );
    assert_eq!(blocked_cleared_item["revision"], json!(8));

    let (st_after_clear, list_after_clear) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/work-items"),
        None,
    )
    .await
    .expect("rest list after clear");
    assert_eq!(st_after_clear, StatusCode::OK, "resp={list_after_clear}");
    let cleared_item = list_after_clear["workItems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "wi-dr-1")
        .expect("find wi-dr-1 after clear");
    assert_eq!(cleared_item["doneReport"], json!(null));

    let (st_hp, hp_created) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/work-items"),
        Some(json!({
            "id": "wi-human-dr",
            "title": "Human protected task",
            "status": "in_progress",
            "expectedRevision": 0
        })),
    )
    .await
    .expect("create human protected work item");
    assert_eq!(st_hp, StatusCode::CREATED, "resp={hp_created}");
    let (_, hp_reject) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_a,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 250,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-human-dr",
                    "status": "in_progress",
                    "expectedRevision": 1,
                    "doneEvidence": "agent cannot report on human-protected row"
                }
            }
        })),
    )
    .await
    .expect("agent doneEvidence blocked on human-protected row");
    assert_eq!(
        hp_reject["error"]["data"]["code"].as_str(),
        Some("work_item_human_protected"),
        "resp={hp_reject}"
    );

    let (_, u_up) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_u,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 300,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "id": "wi-u-1",
                    "title": "Unseen provider task",
                    "status": "in_progress",
                    "expectedRevision": 0
                }
            }
        })),
    )
    .await
    .expect("upsert unseen provider item");
    assert_eq!(u_up["result"]["isError"], json!(false), "resp={u_up}");

    let (_, u_rep) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_u,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 301,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_transition",
                "arguments": {
                    "itemId": "wi-u-1",
                    "status": "in_progress",
                    "expectedRevision": 1,
                    "doneEvidence": "unseen provider proof"
                }
            }
        })),
    )
    .await
    .expect("report unseen provider item");
    assert_eq!(
        u_rep["result"]["structuredContent"]["workItem"]["status"],
        json!("in_progress"),
        "resp={u_rep}"
    );
    assert_eq!(
        u_rep["result"]["structuredContent"]["workItem"]["doneReport"]["evidence"],
        json!("unseen provider proof")
    );

    let (st_u_list, u_list) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid_u}/work-items"),
        None,
    )
    .await
    .expect("rest list unseen provider");
    assert_eq!(st_u_list, StatusCode::OK, "resp={u_list}");
    assert_eq!(
        u_list["workItems"][0]["doneReport"]["evidence"],
        json!("unseen provider proof")
    );

    let (_, u_clear) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/mcp",
        tok_u,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 302,
            "method": "tools/call",
            "params": {
                "name": "desk_session_work_items_upsert",
                "arguments": {
                    "id": "wi-u-1",
                    "title": "Unseen provider task renamed",
                    "status": "in_progress",
                    "expectedRevision": 2
                }
            }
        })),
    )
    .await
    .expect("title change clears the report");
    assert_eq!(u_clear["result"]["isError"], json!(false), "resp={u_clear}");
    let u_cleared_item = &u_clear["result"]["structuredContent"]["workItem"];
    assert_eq!(
        u_cleared_item["title"],
        json!("Unseen provider task renamed")
    );
    assert_eq!(u_cleared_item["revision"], json!(3));
    assert!(
        u_cleared_item
            .as_object()
            .unwrap()
            .contains_key("doneReport"),
        "resp={u_clear}"
    );
    assert_eq!(u_cleared_item["doneReport"], json!(null), "resp={u_clear}");
    let (st_u_after, u_list_after) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid_u}/work-items"),
        None,
    )
    .await
    .expect("rest list unseen provider after rename");
    assert_eq!(st_u_after, StatusCode::OK, "resp={u_list_after}");
    let u_after_item = &u_list_after["workItems"][0];
    assert_eq!(u_after_item["title"], json!("Unseen provider task renamed"));
    assert_eq!(u_after_item["revision"], json!(3));
    assert!(u_after_item.as_object().unwrap().contains_key("doneReport"));
    assert_eq!(u_after_item["doneReport"], json!(null));

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn d23_s2a2_session_todos_rest_lifecycle_snapshot_and_rejections_e2e() {
    let root = unique_temp_dir("d23-s2a2-todos");
    let cwd = root.join("workspace");
    fs::create_dir_all(&cwd).expect("workspace dir");
    let (fake_claude, _, _) = write_recording_fake_claude(&root);
    let srv = spawn_server_subprocess(&root, &fake_claude, false).await;

    let (st_missing_get, missing_get) = http_req(
        srv.port,
        Method::GET,
        "/api/sessions/nonexistent-session/todos",
        None,
    )
    .await
    .expect("missing session get todos");
    assert_eq!(st_missing_get, StatusCode::NOT_FOUND, "{missing_get}");
    assert_eq!(missing_get["error"]["code"], "session_not_found");

    let (st_missing_hist, missing_hist) = http_req(
        srv.port,
        Method::GET,
        "/api/sessions/nonexistent-session/todos/history",
        None,
    )
    .await
    .expect("missing session get todos history");
    assert_eq!(st_missing_hist, StatusCode::NOT_FOUND, "{missing_hist}");
    assert_eq!(missing_hist["error"]["code"], "session_not_found");

    let (st_missing_put, missing_put) = http_req(
        srv.port,
        Method::PUT,
        "/api/sessions/nonexistent-session/todos",
        Some(json!({
            "envelope": {
                "sessionId": "nonexistent-session",
                "rootThreadId": "thr-missing",
                "turnId": "turn-1",
                "attemptId": "att-1",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-missing",
                "baseRevision": 0,
                "semantics": "replace_complete",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-missing"
            }
        })),
    )
    .await
    .expect("missing session put todos");
    assert_eq!(st_missing_put, StatusCode::NOT_FOUND, "{missing_put}");
    assert_eq!(missing_put["error"]["code"], "session_not_found");

    let (st_sess, created) = http_req(
        srv.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd.to_str().unwrap(),
            "title": "D23 S2A-2 todos session"
        })),
    )
    .await
    .expect("create session");
    assert_eq!(st_sess, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().unwrap().to_string();
    let root_thread_id = created["rootThreadId"]
        .as_str()
        .unwrap_or("thr-root")
        .to_string();

    let (st_init, init_todos) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/todos"),
        None,
    )
    .await
    .expect("initial get todos");
    assert_eq!(st_init, StatusCode::OK, "{init_todos}");
    assert_eq!(init_todos["sessionId"], sid);
    assert!(
        init_todos
            .as_object()
            .unwrap()
            .contains_key("activeTodoPlan")
            && init_todos["activeTodoPlan"].is_null(),
        "{init_todos}"
    );
    assert_eq!(init_todos["entryTimestamps"], json!([]));
    assert_eq!(init_todos["completionAuthority"], "session_todo_plan");
    assert_eq!(init_todos["isRunDoneTruth"], false);

    let (st_post_method, _) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-post",
                "attemptId": "att-post",
                "generation": 1,
                "planId": "plan-post",
                "source": "native_tool",
                "operationId": "op-post",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-post"
            }
        })),
    )
    .await
    .expect("post todos method rejected");
    assert!(
        st_post_method == StatusCode::NOT_FOUND || st_post_method == StatusCode::METHOD_NOT_ALLOWED,
        "POST must not be accepted: {st_post_method}"
    );

    let (st_client_mode, client_mode) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "trackingMode": "native_structured_plan_tool",
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-1",
                "attemptId": "att-1",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-client-mode",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-client-mode"
            }
        })),
    )
    .await
    .expect("client trackingMode rejected");
    assert_eq!(st_client_mode, StatusCode::BAD_REQUEST, "{client_mode}");
    assert_eq!(client_mode["error"]["code"], "invalid_todo_payload");

    let (st_unknown_field, unknown_field) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-1",
                "attemptId": "att-1",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-unknown",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-unknown",
                "markRunDone": true
            }
        })),
    )
    .await
    .expect("unknown field rejection");
    assert_eq!(st_unknown_field, StatusCode::BAD_REQUEST, "{unknown_field}");
    assert_eq!(unknown_field["error"]["code"], "invalid_todo_payload");

    let (st_mismatch, mismatch) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": "other-session",
                "rootThreadId": root_thread_id,
                "turnId": "turn-1",
                "attemptId": "att-1",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-mismatch",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-mismatch"
            }
        })),
    )
    .await
    .expect("session scope mismatch");
    assert_eq!(st_mismatch, StatusCode::BAD_REQUEST, "{mismatch}");
    assert_eq!(mismatch["error"]["code"], "todo_session_scope_mismatch");

    let replace_payload = json!({
        "envelope": {
            "sessionId": sid,
            "rootThreadId": root_thread_id,
            "turnId": "turn-1",
            "attemptId": "att-1",
            "generation": 1,
            "planId": "plan-1",
            "source": "native_tool",
            "sourceCursor": "seq-10",
            "operationId": "op-replace-1",
            "baseRevision": 0,
            "semantics": "replace_complete",
            "entries": [
                {
                    "entryId": "e1",
                    "nativeId": "n1",
                    "position": 0,
                    "entryRevision": 1,
                    "text": "Inspect protocol crate",
                    "status": "completed",
                    "source": "native_tool"
                },
                {
                    "entryId": "e2",
                    "position": 1,
                    "entryRevision": 1,
                    "text": "Add route handlers",
                    "status": "in_progress",
                    "source": "native_tool"
                }
            ],
            "remove": [],
            "completeInput": true,
            "confirmed": true,
            "correlationId": "corr-1"
        }
    });

    let (st_create, created_todo) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(replace_payload.clone()),
    )
    .await
    .expect("create todo plan");
    assert_eq!(st_create, StatusCode::CREATED, "{created_todo}");
    assert_eq!(created_todo["changed"], true);
    assert_eq!(created_todo["deduplicated"], false);
    assert_eq!(created_todo["activeCount"], 2);
    assert_eq!(created_todo["trackingMode"], "native_structured_plan_tool");
    assert_eq!(created_todo["activeTodoPlan"]["planRevision"], 1);
    assert_eq!(created_todo["isRunDoneTruth"], false);

    let (st_replay, replayed) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(replace_payload),
    )
    .await
    .expect("replay todo plan");
    assert_eq!(st_replay, StatusCode::OK, "{replayed}");
    assert_eq!(replayed["deduplicated"], true);
    assert_eq!(replayed["seq"], created_todo["seq"]);

    let (st_idemp_err, idemp_err) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-1",
                "attemptId": "att-1",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-replace-1",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-1-diff"
            }
        })),
    )
    .await
    .expect("idempotency mismatch");
    assert_eq!(st_idemp_err, StatusCode::CONFLICT, "{idemp_err}");
    assert_eq!(idemp_err["error"]["code"], "todo_idempotency_mismatch");

    let (st_writer_err, writer_err) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-1",
                "attemptId": "att-1",
                "generation": 1,
                "planId": "plan-1",
                "source": "fallback_mcp",
                "operationId": "op-wrong-writer",
                "baseRevision": 1,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-wrong-writer"
            }
        })),
    )
    .await
    .expect("single writer mismatch");
    assert_eq!(st_writer_err, StatusCode::CONFLICT, "{writer_err}");
    assert_eq!(writer_err["error"]["code"], "todo_single_writer_conflict");

    let (st_rev, rev_err) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-2",
                "attemptId": "att-2",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-stale-rev",
                "baseRevision": 0,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-stale"
            }
        })),
    )
    .await
    .expect("stale revision conflict");
    assert_eq!(st_rev, StatusCode::CONFLICT, "{rev_err}");
    assert_eq!(rev_err["error"]["code"], "todo_revision_conflict");

    let (st_patch, patched) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-2",
                "attemptId": "att-2",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-patch-1",
                "baseRevision": 1,
                "semantics": "patch",
                "entries": [{
                    "entryId": "e2",
                    "position": 1,
                    "entryRevision": 2,
                    "text": "Add route handlers and tests",
                    "status": "completed",
                    "source": "native_tool"
                }],
                "remove": [],
                "completeInput": false,
                "confirmed": true,
                "correlationId": "corr-2"
            }
        })),
    )
    .await
    .expect("patch todo");
    assert_eq!(st_patch, StatusCode::OK, "{patched}");
    assert_eq!(patched["activeTodoPlan"]["planRevision"], 2);

    let (st_split, split_resp) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-3",
                "attemptId": "att-3",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-split-1",
                "baseRevision": 2,
                "semantics": "split",
                "entries": [
                    {
                        "entryId": "e2a",
                        "position": 1,
                        "entryRevision": 1,
                        "text": "Wire REST routes",
                        "status": "in_progress",
                        "source": "native_tool",
                        "supersedesId": "e2"
                    },
                    {
                        "entryId": "e2b",
                        "position": 2,
                        "entryRevision": 1,
                        "text": "Verify WS broadcast",
                        "status": "pending",
                        "source": "native_tool",
                        "supersedesId": "e2"
                    }
                ],
                "remove": [],
                "completeInput": false,
                "confirmed": true,
                "correlationId": "corr-3"
            }
        })),
    )
    .await
    .expect("split todo");
    assert_eq!(st_split, StatusCode::OK, "{split_resp}");
    assert_eq!(split_resp["activeTodoPlan"]["planRevision"], 3);
    assert_eq!(split_resp["activeCount"], 3);

    for snap_path in [
        format!("/api/sessions/{sid}/snapshot"),
        format!("/api/sessions/{sid}/snapshot?turns=1"),
    ] {
        let (st_snap, snap) = http_req(srv.port, Method::GET, &snap_path, None)
            .await
            .expect("snapshot after split");
        assert_eq!(st_snap, StatusCode::OK, "{snap_path}: {snap}");
        assert_eq!(snap["activeTodoPlan"], split_resp["activeTodoPlan"]);
        assert_eq!(snap["workItems"], json!([]));
    }

    for bad_query in [
        "planId=%20",
        "planId=bad%E2%80%AEid",
        "planId=bad%E2%80%8Bid",
        "limit=0",
        "limit=abc",
    ] {
        let (st_bq, bq) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/todos/history?{bad_query}"),
            None,
        )
        .await
        .expect(bad_query);
        assert_eq!(st_bq, StatusCode::BAD_REQUEST, "{bad_query}: {bq}");
        assert_eq!(bq["error"]["code"], "invalid_query", "{bad_query}");
    }

    let (st_hist_lim, hist_lim) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/todos/history?limit=2"),
        None,
    )
    .await
    .expect("limited history query");
    assert_eq!(st_hist_lim, StatusCode::OK, "{hist_lim}");
    assert_eq!(hist_lim["limit"], 2);
    assert_eq!(hist_lim["history"].as_array().map(Vec::len), Some(2));

    let (st_hist_clamp, hist_clamp) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/todos/history?limit=9999"),
        None,
    )
    .await
    .expect("clamped history limit");
    assert_eq!(st_hist_clamp, StatusCode::OK, "{hist_clamp}");
    assert_eq!(hist_clamp["limit"], 500);

    let (st_hist, hist) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/todos/history?planId=plan-1"),
        None,
    )
    .await
    .expect("history query");
    assert_eq!(st_hist, StatusCode::OK, "{hist}");
    assert_eq!(hist["history"].as_array().map(Vec::len), Some(3));
    assert_eq!(hist["completionAuthority"], "session_todo_plan");
    assert_eq!(hist["isRunDoneTruth"], false);

    let (st_clear, cleared) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-4",
                "attemptId": "att-4",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-clear-1",
                "baseRevision": 3,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-4"
            }
        })),
    )
    .await
    .expect("clear todos");
    assert_eq!(st_clear, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["activeTodoPlan"]["active"], false);
    assert_eq!(cleared["activeTodoPlan"]["entries"], json!([]));
    assert_eq!(cleared["activeCount"], 0);

    let (st_arch, arch_resp) = http_req(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/archive"),
        Some(json!({})),
    )
    .await
    .expect("archive session");
    assert_eq!(st_arch, StatusCode::OK, "{arch_resp}");

    for path in [
        format!("/api/sessions/{sid}/todos"),
        format!("/api/sessions/{sid}/todos/history"),
    ] {
        let (st_arch_get, arch_get) = http_req(srv.port, Method::GET, &path, None)
            .await
            .expect("get todos after archive");
        assert_eq!(st_arch_get, StatusCode::FORBIDDEN, "{path}: {arch_get}");
        assert_eq!(
            arch_get["error"]["code"], "todo_read_disabled",
            "{path}: {arch_get}"
        );
    }

    let (st_arch_put, arch_put) = http_req(
        srv.port,
        Method::PUT,
        &format!("/api/sessions/{sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": sid,
                "rootThreadId": root_thread_id,
                "turnId": "turn-5",
                "attemptId": "att-5",
                "generation": 1,
                "planId": "plan-1",
                "source": "native_tool",
                "operationId": "op-after-archive",
                "baseRevision": 4,
                "semantics": "clear",
                "entries": [],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-5"
            }
        })),
    )
    .await
    .expect("write after archive");
    assert_eq!(st_arch_put, StatusCode::FORBIDDEN, "{arch_put}");
    assert_eq!(arch_put["error"]["code"], "todo_write_disabled");

    let (st_arch_snap, arch_snap) = http_req(
        srv.port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await
    .expect("snapshot after archive");
    assert_eq!(st_arch_snap, StatusCode::OK, "{arch_snap}");
    assert_eq!(arch_snap.get("activeTodoPlan"), Some(&Value::Null));

    drop(srv);

    let root_b_off = unique_temp_dir("d23-s2a2-b-off");
    let cwd_b_off = root_b_off.join("workspace");
    fs::create_dir_all(&cwd_b_off).expect("b_off workspace dir");
    let (fake_claude_b_off, _, _) = write_recording_fake_claude(&root_b_off);
    let srv_b_off = spawn_server_subprocess(&root_b_off, &fake_claude_b_off, true).await;
    let (st_bo_sess, bo_sess) = http_req(
        srv_b_off.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "role": "worker",
            "cwd": cwd_b_off.to_str().unwrap(),
            "title": "D23 S2A-2 AFDESK_B_OFF native session"
        })),
    )
    .await
    .expect("create b_off session");
    assert_eq!(st_bo_sess, StatusCode::CREATED, "{bo_sess}");
    let bo_sid = bo_sess["sessionId"].as_str().unwrap();
    let bo_thr = bo_sess["rootThreadId"].as_str().unwrap_or("thr-bo");
    let (st_bo_write, bo_write) = http_req(
        srv_b_off.port,
        Method::PUT,
        &format!("/api/sessions/{bo_sid}/todos"),
        Some(json!({
            "envelope": {
                "sessionId": bo_sid,
                "rootThreadId": bo_thr,
                "turnId": "turn-bo-1",
                "attemptId": "att-bo-1",
                "generation": 1,
                "planId": "plan-bo-1",
                "source": "native_tool",
                "operationId": "op-bo-1",
                "baseRevision": 0,
                "semantics": "replace_complete",
                "entries": [{
                    "entryId": "bo1",
                    "position": 0,
                    "entryRevision": 1,
                    "text": "Native unaffected by AFDESK_B_OFF",
                    "status": "in_progress",
                    "source": "native_tool"
                }],
                "remove": [],
                "completeInput": true,
                "confirmed": true,
                "correlationId": "corr-bo-1"
            }
        })),
    )
    .await
    .expect("native write under AFDESK_B_OFF=1");
    assert_eq!(st_bo_write, StatusCode::CREATED, "{bo_write}");
    assert_eq!(bo_write["trackingMode"], "native_structured_plan_tool");

    for path in [
        format!("/api/sessions/{bo_sid}/todos"),
        format!("/api/sessions/{bo_sid}/todos/history"),
    ] {
        let (st_head, head_body) = http_req(srv_b_off.port, Method::HEAD, &path, None)
            .await
            .expect("HEAD todos");
        assert_eq!(st_head, StatusCode::OK, "{path}: {head_body}");
        assert_eq!(head_body, Value::Null, "{path}: {head_body}");
    }

    drop(srv_b_off);
    let _ = fs::remove_dir_all(&root_b_off);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn d23_s2c_live_turn_stream_persists_session_todos_and_guards_e2e() {
    let write_todo_fake_claude = |root: &Path| {
        let script = root.join("fake-claude-s2c.py");
        let body = r#"#!/usr/bin/env python3
import json
print(json.dumps({"type": "assistant", "message": {"id": "m1", "content": [{"type": "tool_use", "id": "tu-tw-1", "name": "TodoWrite", "input": {"todos": [{"id": "s1", "content": "Inspect auth", "status": "completed"}, {"id": "s2", "content": "Patch timeout", "status": "in_progress"}]}}]}}))
print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu-tw-1", "is_error": False, "content": "ok"}]}}))
print(json.dumps({"type": "assistant", "message": {"id": "m2", "content": [{"type": "tool_use", "id": "tu-tw-dup", "name": "TodoWrite", "input": {"todos": [{"id": "s1", "content": "Inspect auth", "status": "completed"}, {"id": "s2", "content": "Patch timeout", "status": "in_progress"}]}}]}}))
print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu-tw-dup", "is_error": False, "content": "ok"}]}}))
print(json.dumps({"type": "assistant", "message": {"id": "m3", "content": [{"type": "tool_use", "id": "tu-tw-bad", "name": "TodoWrite", "input": {"todos": [{"id": "s1", "content": "Keep valid", "status": "completed"}, {"broken": True}]}}]}}))
print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu-tw-bad", "is_error": False, "content": "ok"}]}}))
print(json.dumps({"type": "assistant", "message": {"id": "m4", "content": [{"type": "tool_use", "id": "tu-tc-1", "name": "TaskCreate", "input": {"subject": "Run regression"}}]}}))
print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu-tc-1", "is_error": False, "content": "Task #3 created"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "result": "s2c done"}))
"#;
        fs::write(&script, body).expect("write fake claude s2c script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod script");
        script
    };

    for class_b_off in [false, true] {
        let root = unique_temp_dir(if class_b_off {
            "d23-s2c-b-off"
        } else {
            "d23-s2c-live"
        });
        let cwd = root.join("workspace");
        fs::create_dir_all(&cwd).expect("workspace dir");
        let fake_claude = write_todo_fake_claude(&root);
        let srv = spawn_server_subprocess(&root, &fake_claude, class_b_off).await;

        let (st_sess, created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "worker",
                "autonomy": "full",
                "cwd": cwd.to_str().unwrap(),
                "title": "D23 S2C live todos"
            })),
        )
        .await
        .expect("create session");
        assert_eq!(st_sess, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().unwrap().to_string();

        let (st_wi, wi_created) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "id": "wi-user-1",
                "originTurnSeq": 1,
                "title": "Keep existing auth contract",
                "verbatimConstraint": "Never change login format",
                "expectedRevision": 0
            })),
        )
        .await
        .expect("create user work item");
        assert_eq!(st_wi, StatusCode::CREATED, "{wi_created}");

        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let mut ws_req = format!("ws://127.0.0.1:{}/ws", srv.port)
            .into_client_request()
            .expect("ws req");
        ws_req.headers_mut().insert(
            "Authorization",
            format!("Bearer {TEST_TOKEN}").parse().expect("ws auth"),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
            .await
            .expect("connect ws");
        let hello = ws.next().await.expect("ws hello").expect("ws hello ok");
        let hello_json: Value =
            serde_json::from_str(hello.to_text().expect("hello text")).expect("hello json");
        assert_eq!(hello_json["type"], "hello");

        let (st_msg, msg_resp) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Inspect auth, patch timeout, and run regression" })),
        )
        .await
        .expect("send turn message");
        assert_eq!(st_msg, StatusCode::OK, "{msg_resp}");
        wait_for_session_idle(srv.port, &sid, false).await;

        let mut ws_todo_revs = Vec::new();
        let ws_deadline = tokio::time::Instant::now() + Duration::from_millis(800);
        while tokio::time::Instant::now() < ws_deadline {
            let Ok(Some(Ok(msg))) =
                tokio::time::timeout(Duration::from_millis(120), ws.next()).await
            else {
                continue;
            };
            let Ok(text) = msg.to_text() else {
                continue;
            };
            let Ok(frame) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if let Some(events) = frame["events"].as_array() {
                for ev in events {
                    if ev["type"] == "session.todo_plan.changed"
                        && ev["payload"]["sessionId"] == sid
                    {
                        ws_todo_revs.push(
                            ev["payload"]["planRevision"]
                                .as_u64()
                                .expect("planRevision"),
                        );
                    }
                }
            }
        }
        assert_eq!(
            ws_todo_revs,
            vec![1, 2],
            "class_b_off={class_b_off}: expected exactly 2 WS broadcasts without duplicates"
        );
        drop(ws);

        let (st_todos, todos_body) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/todos"),
            None,
        )
        .await
        .expect("get session todos");
        assert_eq!(st_todos, StatusCode::OK, "{todos_body}");
        assert_eq!(todos_body["completionAuthority"], "session_todo_plan");
        assert_eq!(todos_body["isRunDoneTruth"], false);
        assert_eq!(todos_body["trackingMode"], "native_structured_plan_tool");
        let plan = &todos_body["activeTodoPlan"];
        assert_eq!(plan["planRevision"], 2, "{todos_body}");
        assert_eq!(plan["active"], true, "{todos_body}");
        assert_eq!(plan["source"], "native_tool", "{todos_body}");
        let entries = plan["entries"].as_array().expect("entries array");
        assert_eq!(entries.len(), 3, "{todos_body}");
        assert_eq!(entries[0]["entryId"], "s1");
        assert_eq!(entries[0]["position"], 0);
        assert_eq!(entries[0]["status"], "completed");
        assert_eq!(entries[1]["entryId"], "s2");
        assert_eq!(entries[1]["position"], 1);
        assert_eq!(entries[1]["status"], "in_progress");
        assert_eq!(entries[2]["entryId"], "3");
        assert_eq!(entries[2]["position"], 2);
        assert_eq!(entries[2]["text"], "Run regression");
        assert_eq!(entries[2]["status"], "pending");

        let (st_wi_after, wi_after) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/work-items"),
            None,
        )
        .await
        .expect("get work items after turn");
        assert_eq!(st_wi_after, StatusCode::OK, "{wi_after}");
        let items = wi_after["workItems"].as_array().expect("work items array");
        assert_eq!(items.len(), 1, "{wi_after}");
        assert_eq!(items[0]["id"], "wi-user-1");
        assert_eq!(items[0]["title"], "Keep existing auth contract");
        assert_eq!(items[0]["status"], "open");
        assert_eq!(items[0]["revision"], 1);

        let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
            .expect("open server db");
        let todo_ev_count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND type = 'session.todo_plan.changed'",
                    [&sid],
                    |r| r.get(0),
                )?)
            })
            .expect("count todo plan events");
        assert_eq!(todo_ev_count, 2, "class_b_off={class_b_off}");

        drop(db);
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn d23_s3_class_b_fallback_todo_and_active_ai_plan_e2e() {
    let write_fake_claude_s3 = |root: &Path, log_path: &Path| {
        let script = root.join("fake-claude-s3.py");
        let body = format!(
            r#"#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

log_file = Path({log_path:?})
args = sys.argv[1:]
prompt = ""
for i, a in enumerate(args):
    if a == "-p" and i + 1 < len(args) and not args[i + 1].startswith("-"):
        prompt = args[i + 1]
if not prompt and not sys.stdin.isatty():
    prompt = sys.stdin.read()
turn_num = 1
if log_file.exists():
    turn_num = len(log_file.read_text().splitlines()) + 1
with log_file.open("a") as fh:
    fh.write(json.dumps({{"turn": turn_num, "prompt": prompt}}) + "\n")

if turn_num == 1:
    print(json.dumps({{"type": "assistant", "message": {{"id": "m1", "content": [{{"type": "tool_use", "id": "tu-1", "name": "TodoWrite", "input": {{"todos": [{{"id": "s1", "content": "Inspect auth", "status": "completed"}}, {{"id": "s2", "content": "Patch timeout", "status": "in_progress"}}, {{"id": "s3", "content": "Run regression", "status": "pending"}}]}}}}]}}}}))
    print(json.dumps({{"type": "user", "message": {{"role": "user", "content": [{{"type": "tool_result", "tool_use_id": "tu-1", "is_error": False, "content": "ok"}}]}}}}))
print(json.dumps({{"type": "result", "subtype": "success", "session_id": "resume-s3-1", "result": f"turn-{{turn_num}}-ok"}}))
"#,
            log_path = log_path.to_str().unwrap(),
        );
        fs::write(&script, body).expect("write fake claude s3");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod script");
        script
    };

    for class_b_off in [false, true] {
        let root = unique_temp_dir(if class_b_off {
            "d23-s3-b-off"
        } else {
            "d23-s3-b-on"
        });
        let cwd = root.join("workspace");
        fs::create_dir_all(&cwd).expect("workspace dir");
        let log_path = root.join("prompts.jsonl");
        let fake_claude = write_fake_claude_s3(&root, &log_path);
        let srv = spawn_server_subprocess(&root, &fake_claude, class_b_off).await;

        let (st_list, list_body) = http_req(
            srv.port,
            Method::POST,
            "/mcp",
            Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
        )
        .await
        .expect("mcp tools/list");
        assert_eq!(st_list, StatusCode::OK, "{list_body}");
        let host_tools: Vec<&str> = list_body["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(!host_tools.contains(&"afdesk_todo"));

        let (_, host_call) = http_req(
            srv.port,
            Method::POST,
            "/mcp",
            Some(json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "afdesk_todo",
                    "arguments": { "op": "read", "operationId": "op-host", "baseRevision": 0 }
                }
            })),
        )
        .await
        .expect("mcp tools/call afdesk_todo");
        assert_eq!(
            host_call["error"]["data"]["code"],
            "mcp_tool_not_allowed_for_scope"
        );

        let (st_sess, created) = http_req(
            srv.port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "worker",
                "autonomy": "full",
                "cwd": cwd.to_str().unwrap(),
                "title": "D23 S3 active AI plan"
            })),
        )
        .await
        .expect("create session");
        assert_eq!(st_sess, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"].as_str().unwrap().to_string();

        let (st_wi, wi_created) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "id": "wi-user-s3",
                "originTurnSeq": 1,
                "title": "Preserve public API schema",
                "verbatimConstraint": "Zero breaking wire changes",
                "expectedRevision": 0
            })),
        )
        .await
        .expect("create work item");
        assert_eq!(st_wi, StatusCode::CREATED, "{wi_created}");

        for text in ["turn 1", "turn 2", "turn 3"] {
            let (st_m, mb) = http_req(
                srv.port,
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": text })),
            )
            .await
            .expect("send message");
            assert_eq!(st_m, StatusCode::OK, "{mb}");
            wait_for_session_idle(srv.port, &sid, false).await;
        }

        let (st_cmp, cmp_body) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await
        .expect("manual compact");
        assert!(st_cmp.is_success(), "{st_cmp}: {cmp_body}");

        let (st_m4, mb4) = http_req(
            srv.port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "turn 4 after compact" })),
        )
        .await
        .expect("send turn 4");
        assert_eq!(st_m4, StatusCode::OK, "{mb4}");
        wait_for_session_idle(srv.port, &sid, false).await;

        let prompts: Vec<String> = fs::read_to_string(&log_path)
            .expect("read prompts log")
            .lines()
            .map(|line| {
                let v: Value = serde_json::from_str(line).expect("parse prompt line");
                v["prompt"].as_str().unwrap_or_default().to_string()
            })
            .collect();
        assert_eq!(prompts.len(), 4, "class_b_off={class_b_off}");

        if class_b_off {
            for (idx, prompt) in prompts.iter().enumerate() {
                assert!(
                    !prompt.contains("[Active AI Plan]"),
                    "AFDESK_B_OFF=1 must inject 0 AI plan bytes on turn {}",
                    idx + 1
                );
                assert!(
                    !prompt.contains("[Open Work Items]"),
                    "AFDESK_B_OFF=1 must inject 0 work item bytes on turn {}",
                    idx + 1
                );
            }
        } else {
            assert!(prompts[0].contains("[Open Work Items]"));
            assert!(!prompts[0].contains("[Active AI Plan]"));

            let p2 = &prompts[1];
            assert!(
                !p2.contains("[Open Work Items]"),
                "unchanged work items must not be re-sent on turn 2"
            );
            let ai_pos2 = p2.find("[Active AI Plan]").expect("turn 2 active ai plan");
            assert!(p2.contains("[Active AI Plan] (rev=1)"));
            assert!(p2.contains("Patch timeout"));
            assert!(!p2.contains("Inspect auth"));
            let ai_section2 = p2[ai_pos2..].split("\n\n").next().unwrap_or("");
            assert!(
                ai_section2.len() <= 512,
                "ai plan exceeded 512 bytes: {}",
                ai_section2.len()
            );

            assert!(
                !prompts[2].contains("[Active AI Plan]"),
                "unchanged normal resume must inject 0 AI plan bytes"
            );
            assert!(
                !prompts[2].contains("[Open Work Items]"),
                "unchanged normal resume must inject 0 work item bytes"
            );

            let p4 = &prompts[3];
            let wi_pos4 = p4.find("[Open Work Items]").expect("turn 4 work items");
            let ai_pos4 = p4.find("[Active AI Plan]").expect("turn 4 active ai plan");
            assert!(
                wi_pos4 < ai_pos4,
                "work items must precede AI plan after compact"
            );
            assert!(p4.contains("Preserve public API schema"));
            assert!(p4.contains("Patch timeout"));
            let ai_section4 = p4[ai_pos4..].split("\n\n").next().unwrap_or("");
            assert!(ai_section4.len() <= 512);
        }

        let (st_todos, todos_body) = http_req(
            srv.port,
            Method::GET,
            &format!("/api/sessions/{sid}/todos"),
            None,
        )
        .await
        .expect("get todos");
        assert_eq!(st_todos, StatusCode::OK, "{todos_body}");
        assert_eq!(todos_body["activeTodoPlan"]["planRevision"], 1);
        assert_eq!(
            todos_body["activeTodoPlan"]["entries"]
                .as_array()
                .expect("entries")
                .len(),
            3
        );

        let db = af_desk_db::DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
            .expect("open db");
        let fb_tok_count: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM mcp_tokens WHERE role = 'session_todo_fallback'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count fallback tokens");
        assert_eq!(
            fb_tok_count, 0,
            "native session must issue 0 fallback todo tokens"
        );

        let tmp_dir = root.join("data/tmp");
        if tmp_dir.exists() {
            let leaked_files = fs::read_dir(&tmp_dir)
                .expect("read tmp")
                .filter_map(Result::ok)
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("afdesk-todo-mcp")
                })
                .count();
            assert_eq!(leaked_files, 0);
        }

        drop(db);
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}
