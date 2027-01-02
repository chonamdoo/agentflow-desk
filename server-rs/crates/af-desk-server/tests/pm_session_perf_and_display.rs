#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::params;
use af_desk_db::{DeskDb, SessionLatestUsage};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::{
    PM_SESSION_RESEED_TOKEN_THRESHOLD, SessionReseedReason, evaluate_session_resume_policy,
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "pm-perf-display-test-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-pm-perf-{label}-{}-{seq}-{nanos}",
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

struct TestHarness {
    root: PathBuf,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    calls_log: PathBuf,
    server: RunningServer,
}

impl TestHarness {
    async fn start(label: &str, script_template: &str) -> Self {
        let root = unique_temp_dir(label);
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&repo_dir).expect("repo dir");

        let calls_log = root.join("calls.log");
        let cli = root.join("fake-claude.sh");
        let script = script_template.replace("__CALLS_LOG__", &calls_log.display().to_string());
        write_executable(&cli, &script);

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
                version: "0.7.10-pm-perf-test".to_string(),
                instance_id: format!("pm-perf-{label}"),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_bin(Some(cli));

        Self {
            root,
            data_dir,
            repo_dir,
            calls_log,
            server,
        }
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode json"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TOKEN}"));
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_idle(&self, session_id: &str, min_settled_turns: usize) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (status, detail) = self
                .req(Method::GET, &format!("/api/sessions/{session_id}"), None)
                .await;
            assert_eq!(status, StatusCode::OK, "{detail}");
            let settled = detail["turns"]
                .as_array()
                .map(|turns| {
                    turns
                        .iter()
                        .filter(|t| {
                            !matches!(
                                t["status"].as_str(),
                                Some("running" | "starting" | "queued")
                            )
                        })
                        .count()
                })
                .unwrap_or(0);
            if detail["session"]["status"] == "idle" && settled >= min_settled_turns {
                return detail;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for session {session_id} idle (last detail: {detail})"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn get_session_detail_returns_position_33_assistant_message_with_file_evidence_and_gaps() {
    let harness = TestHarness::start(
        "display-pos33",
        "#!/bin/sh\necho '{\"type\":\"result\",\"result\":\"ok\",\"session_id\":\"s-1\"}'\n",
    )
    .await;

    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "PerfProj",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "cwd": harness.repo_dir.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let thread_id = session.root_thread_id.clone().expect("root thread");
    let now = "2026-12-03T11:49:41.265127+00:00";

    db.with_conn(|conn| {
        for idx in 1..=14 {
            let turn_id = format!("turn-{idx:02}");
            let turn_ts = format!("2026-12-01T00:{idx:02}:00+00:00");
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) \
                 VALUES (?1, ?2, ?3, 'completed', ?4, ?4, 'messages')",
                params![session.id, turn_id, thread_id, turn_ts],
            )?;
            let user_pos = (idx * 2 - 1) as i64;
            let asst_pos = (idx * 2) as i64;
            let user_id = format!("item-u-{idx:02}");
            let asst_id = format!("item-a-{idx:02}");
            let user_json = json!({
                "id": user_id,
                "kind": "user_message",
                "status": "completed",
                "input": { "text": format!("question-{idx:02}"), "attachments": [] }
            })
            .to_string();
            let asst_json = json!({
                "id": asst_id,
                "kind": "assistant_message",
                "status": "completed",
                "text": format!("answer-{idx:02}")
            })
            .to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 'user_message', 'completed', ?6, ?7, ?7)",
                params![session.id, user_id, thread_id, turn_id, user_pos, user_json, now],
            )?;
            if idx < 14 {
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'assistant_message', 'completed', ?6, ?7, ?7)",
                    params![session.id, asst_id, thread_id, turn_id, asst_pos, asst_json, now],
                )?;
            }
        }
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, error, kind) \
             VALUES (?1, 'turn-timeout-1', ?2, 'failed', '2026-12-02T08:49:30+00:00', '2026-12-02T08:59:30+00:00', ?3, 'messages')",
            params![
                session.id,
                thread_id,
                json!({"code":"turn_timeout","message":"Turn timed out after 600s","recoverable":true}).to_string()
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-err-29', ?2, 'turn-timeout-1', 29, 'error', 'failed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({
                    "id": "item-err-29",
                    "kind": "error",
                    "status": "failed",
                    "error": {"code": "turn_timeout", "message": "Turn timed out after 600s", "recoverable": true}
                })
                .to_string(),
                now
            ],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, error, kind) \
             VALUES (?1, 'turn-timeout-2', ?2, 'failed', '2026-12-02T08:50:50+00:00', '2026-12-02T09:09:30+00:00', ?3, 'messages')",
            params![
                session.id,
                thread_id,
                json!({"code":"turn_timeout","message":"Turn timed out after 600s","recoverable":true}).to_string()
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-u-30', ?2, 'turn-timeout-2', 30, 'user_message', 'completed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({"id":"item-u-30","kind":"user_message","status":"completed","input":{"text":"chatbot 참고","attachments":[]}}).to_string(),
                now
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-err-31', ?2, 'turn-timeout-2', 31, 'error', 'failed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({"id":"item-err-31","kind":"error","status":"failed","error":{"code":"turn_timeout","message":"Turn timed out after 600s","recoverable":true}}).to_string(),
                now
            ],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) \
             VALUES (?1, 'turn-final', ?2, 'completed', '2026-12-03T11:48:08+00:00', '2026-12-03T11:49:41+00:00', 'messages')",
            params![session.id, thread_id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'item-u-32', ?2, 'turn-final', 32, 'user_message', 'completed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({"id":"item-u-32","kind":"user_message","status":"completed","input":{"text":"아","attachments":[]}}).to_string(),
                now
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, '4628b85a-1c3d-417e-a422-902c72c2bdf2', ?2, 'turn-final', 33, 'assistant_message', 'completed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({
                    "id": "4628b85a-1c3d-417e-a422-902c72c2bdf2",
                    "kind": "assistant_message",
                    "status": "completed",
                    "text": "**아니요, 아직 완료가 아니에요.**",
                    "fileEvidence": {
                        "files": [
                            {
                                "action": "read",
                                "patchTruncated": false,
                                "path": "/repo/MarkdownText.swift",
                                "state": "read"
                            }
                        ],
                        "truncated": false
                    }
                })
                .to_string(),
                now
            ],
        )?;
        Ok(())
    })
    .expect("seed 32 items with gap at pos 28");

    let (status, detail) = harness
        .req(Method::GET, &format!("/api/sessions/{}", session.id), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["session"]["status"], "idle");
    let items = detail["items"].as_array().expect("items array");
    assert_eq!(items.len(), 32);
    let pos32 = &items[30];
    let pos33 = &items[31];
    assert_eq!(pos32["position"], 32);
    assert_eq!(pos32["item"]["kind"], "user_message");
    assert_eq!(pos32["item"]["input"]["text"], "아");
    assert_eq!(pos33["position"], 33);
    assert_eq!(pos33["item"]["id"], "4628b85a-1c3d-417e-a422-902c72c2bdf2");
    assert_eq!(pos33["item"]["kind"], "assistant_message");
    assert_eq!(pos33["item"]["status"], "completed");
    assert_eq!(pos33["item"]["text"], "**아니요, 아직 완료가 아니에요.**");
    assert_eq!(
        pos33["item"]["fileEvidence"]["files"][0]["path"],
        "/repo/MarkdownText.swift"
    );

    let (snap_status, snap) = harness
        .req(
            Method::GET,
            &format!("/api/sessions/{}/snapshot?turns=2", session.id),
            None,
        )
        .await;
    assert_eq!(snap_status, StatusCode::OK, "{snap}");
    assert_eq!(snap["hasMoreTurns"], true);
    assert!(snap["earlierTurns"].as_i64().unwrap_or(0) > 0);
    let snap_items = snap["items"].as_array().expect("snapshot items");
    let snap_last = snap_items.last().expect("snapshot last item");
    assert_eq!(snap_last["position"], 33);
    assert_eq!(
        snap_last["item"]["id"],
        "4628b85a-1c3d-417e-a422-902c72c2bdf2"
    );
    assert_eq!(
        snap_last["item"]["fileEvidence"]["files"][0]["path"],
        "/repo/MarkdownText.swift"
    );

    harness.finish().await;
}

#[tokio::test]
async fn pm_session_auto_reseeds_when_last_context_tokens_reaches_150k_and_resumes_after_fresh_turn()
 {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
LOG="__CALLS_LOG__"
COUNT=0
if [ -f "$LOG" ]; then
  COUNT=$(wc -l < "$LOG" | tr -d ' ')
fi
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "$LOG"
if [ "$COUNT" -eq 0 ]; then
  printf '%s\n' '{"type":"assistant","message":{"id":"msg-1","model":"claude-opus-5-5","usage":{"input_tokens":2,"output_tokens":831,"cache_read_input_tokens":185445,"cache_creation_input_tokens":2053}}}'
  printf '%s\n' '{"type":"result","subtype":"success","result":"초기 분석을 완료했습니다. 제약조건: 서버 전용 변경만 허용.","session_id":"bloated-claude-tok-1","usage":{"input_tokens":2,"output_tokens":831,"cache_read_input_tokens":185445,"cache_creation_input_tokens":2053}}'
elif [ "$COUNT" -eq 1 ]; then
  printf '%s\n' '{"type":"assistant","message":{"id":"msg-2","model":"claude-opus-5-5","usage":{"input_tokens":200,"output_tokens":120,"cache_read_input_tokens":11000,"cache_creation_input_tokens":800}}}'
  printf '%s\n' '{"type":"result","subtype":"success","result":"네, 무엇을 도와드릴까요?","session_id":"fresh-claude-tok-2","usage":{"input_tokens":200,"output_tokens":120,"cache_read_input_tokens":11000,"cache_creation_input_tokens":800}}'
else
  printf '%s\n' '{"type":"assistant","message":{"id":"msg-3","model":"claude-opus-5-5","usage":{"input_tokens":150,"output_tokens":90,"cache_read_input_tokens":12500,"cache_creation_input_tokens":200}}}'
  printf '%s\n' '{"type":"result","subtype":"success","result":"계속 이어서 진행할게요.","session_id":"fresh-claude-tok-2","usage":{"input_tokens":150,"output_tokens":90,"cache_read_input_tokens":12500,"cache_creation_input_tokens":200}}'
fi
"#;
    let harness = TestHarness::start("reseed-150k", script).await;

    let (st, proj) = harness
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "PmReseedProj",
                "path": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, created) = harness
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "cwd": harness.repo_dir.display().to_string(),
                "text": "모바일 앱 릴리즈 전에 반드시 서버만 수정해야 해"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    let d1 = harness.wait_idle(&sid, 1).await;
    assert_eq!(d1["session"]["resumeToken"], "bloated-claude-tok-1");

    let (st, msg2) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "아" })),
        )
        .await;
    assert!(
        matches!(st, StatusCode::OK | StatusCode::ACCEPTED),
        "{msg2}"
    );
    let d2 = harness.wait_idle(&sid, 2).await;
    assert_eq!(d2["session"]["resumeToken"], "fresh-claude-tok-2");

    let (st, msg3) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "다음 단계 알려줘" })),
        )
        .await;
    assert!(
        matches!(st, StatusCode::OK | StatusCode::ACCEPTED),
        "{msg3}"
    );
    let _ = harness.wait_idle(&sid, 3).await;

    let log_text = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 3, "{log_text}");
    assert!(!lines[0].contains("--resume"), "turn 1: {}", lines[0]);
    assert!(
        !lines[1].contains("--resume"),
        "turn 2 must reseed instead of resuming 187.5K context: {}",
        lines[1]
    );
    assert!(
        !lines[1].contains("bloated-claude-tok-1"),
        "turn 2 must drop bloated resume token: {}",
        lines[1]
    );
    assert!(
        lines[1].contains("[Conversation Summary]"),
        "turn 2 reseed must include structured conversation summary: {}",
        lines[1]
    );
    assert!(
        lines[1].contains("[Previous Conversation Handoff]"),
        "turn 2 reseed must include handoff header: {}",
        lines[1]
    );
    assert!(
        lines[1].contains("반드시 서버만 수정해야 해"),
        "turn 2 reseed must preserve user constraint: {}",
        lines[1]
    );
    assert!(
        lines[2].contains("--resume fresh-claude-tok-2"),
        "turn 3 after low-context reseed must resume fresh session: {}",
        lines[2]
    );

    harness.finish().await;
}

#[tokio::test]
async fn pm_session_auto_reseeds_on_legacy_zero_last_context_tokens_huge_turn() {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "__CALLS_LOG__"
printf '%s\n' '{"type":"assistant","message":{"id":"msg-leg","model":"claude-opus-5-5","usage":{"input_tokens":120,"output_tokens":80,"cache_read_input_tokens":9000,"cache_creation_input_tokens":400}}}'
printf '%s\n' '{"type":"result","subtype":"success","result":"깔끔하게 새 컨텍스트로 답할게요.","session_id":"fresh-after-legacy","usage":{"input_tokens":120,"output_tokens":80,"cache_read_input_tokens":9000,"cache_creation_input_tokens":400}}'
"#;
    let harness = TestHarness::start("reseed-legacy", script).await;
    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "LegacyProj",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "cwd": harness.repo_dir.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let thread_id = session.root_thread_id.clone().expect("root thread");
    let now = "2026-12-02T09:09:30.645199+00:00";

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET resume_token = 'legacy-bloated-tok' WHERE id = ?1",
            params![session.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) \
             VALUES (?1, 'legacy-turn-1', ?2, 'completed', ?3, ?3, 'messages')",
            params![session.id, thread_id, now],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'legacy-u1', ?2, 'legacy-turn-1', 1, 'user_message', 'completed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({"id":"legacy-u1","kind":"user_message","status":"completed","input":{"text":"기존 결정: Android v19 배포 전 검증 필수","attachments":[]}}).to_string(),
                now
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'legacy-a1', ?2, 'legacy-turn-1', 2, 'assistant_message', 'completed', ?3, ?4, ?4)",
            params![
                session.id,
                thread_id,
                json!({"id":"legacy-a1","kind":"assistant_message","status":"completed","text":"확인했습니다. 배포 전 검증을 우선합니다."}).to_string(),
                now
            ],
        )?;
        conn.execute(
            "INSERT INTO usage_ledger \
             (session_id, turn_id, thread_id, project_id, provider, model, role, source, \
              input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, \
              ts, updated_at, turn_kind, api_request_count, last_context_tokens, peak_context_tokens) \
             VALUES (?1, 'legacy-turn-1', ?2, ?3, 'claude', 'claude-opus-5-5', 'pm', 'user', \
                     316, 70834, 8014566, 361119, 0, ?4, ?4, 'normal', 1, 0, NULL)",
            params![session.id, thread_id, project.id, now],
        )?;
        Ok(())
    })
    .expect("seed legacy pre-wave-a bloated usage");

    let (st, resp) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{}/messages", session.id),
            Some(json!({ "text": "아" })),
        )
        .await;
    assert!(
        matches!(st, StatusCode::OK | StatusCode::ACCEPTED),
        "{resp}"
    );
    let detail = harness.wait_idle(&session.id, 2).await;
    assert_eq!(detail["session"]["resumeToken"], "fresh-after-legacy");

    let log_text = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 1, "{log_text}");
    assert!(
        !lines[0].contains("--resume"),
        "legacy huge turn with last_context_tokens=0 must trigger reseed: {}",
        lines[0]
    );
    assert!(
        !lines[0].contains("legacy-bloated-tok"),
        "legacy bloated resume token must not be passed: {}",
        lines[0]
    );
    assert!(
        lines[0].contains("[Conversation Summary]")
            && lines[0].contains("Android v19 배포 전 검증 필수"),
        "legacy reseed must include structured handoff: {}",
        lines[0]
    );

    harness.finish().await;
}

#[tokio::test]
async fn pm_session_reseeds_cleanly_after_prior_turn_timeout_and_excludes_failed_turn_prompt() {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "__CALLS_LOG__"
printf '%s\n' '{"type":"assistant","message":{"id":"msg-post-to","model":"claude-opus-5-5","usage":{"input_tokens":80,"output_tokens":40,"cache_read_input_tokens":6000,"cache_creation_input_tokens":300}}}'
printf '%s\n' '{"type":"result","subtype":"success","result":"네, 말씀하세요!","session_id":"clean-post-timeout-tok","usage":{"input_tokens":80,"output_tokens":40,"cache_read_input_tokens":6000,"cache_creation_input_tokens":300}}'
"#;
    let harness = TestHarness::start("reseed-timeout", script).await;
    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "TimeoutProj",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "cwd": harness.repo_dir.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let thread_id = session.root_thread_id.clone().expect("root thread");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET resume_token = 'poisoned-timeout-tok' WHERE id = ?1",
            params![session.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, kind) \
             VALUES (?1, 'turn-ok-1', ?2, 'completed', '2026-12-02T08:45:00+00:00', '2026-12-02T08:46:00+00:00', 'messages')",
            params![session.id, thread_id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'ok-u1', ?2, 'turn-ok-1', 1, 'user_message', 'completed', ?3, '2026-12-02T08:45:00+00:00', '2026-12-02T08:45:00+00:00')",
            params![
                session.id,
                thread_id,
                json!({"id":"ok-u1","kind":"user_message","status":"completed","input":{"text":"프로젝트 목표는 모바일 안정화","attachments":[]}}).to_string(),
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'ok-a1', ?2, 'turn-ok-1', 2, 'assistant_message', 'completed', ?3, '2026-12-02T08:46:00+00:00', '2026-12-02T08:46:00+00:00')",
            params![
                session.id,
                thread_id,
                json!({"id":"ok-a1","kind":"assistant_message","status":"completed","text":"네, 모바일 안정화 목표로 진행할게요."}).to_string(),
            ],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, error, kind) \
             VALUES (?1, 'turn-failed-2', ?2, 'failed', '2026-12-02T08:50:50+00:00', '2026-12-02T09:09:30+00:00', ?3, 'messages')",
            params![
                session.id,
                thread_id,
                json!({"code":"turn_timeout","message":"Turn timed out after 600s","recoverable":true}).to_string(),
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'fail-u2', ?2, 'turn-failed-2', 3, 'user_message', 'completed', ?3, '2026-12-02T08:50:50+00:00', '2026-12-02T08:50:50+00:00')",
            params![
                session.id,
                thread_id,
                json!({"id":"fail-u2","kind":"user_message","status":"completed","input":{"text":"https://github.com/chonamdoo/chatbot 코드보면 ui표시하는 방식이있어 참고해봐","attachments":[]}}).to_string(),
            ],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'fail-e2', ?2, 'turn-failed-2', 4, 'error', 'failed', ?3, '2026-12-02T09:09:30+00:00', '2026-12-02T09:09:30+00:00')",
            params![
                session.id,
                thread_id,
                json!({"id":"fail-e2","kind":"error","status":"failed","error":{"code":"turn_timeout","message":"Turn timed out after 600s","recoverable":true}}).to_string(),
            ],
        )?;
        conn.execute(
            "INSERT INTO usage_ledger \
             (session_id, turn_id, thread_id, project_id, provider, model, role, source, \
              input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, \
              ts, updated_at, turn_kind, api_request_count, last_context_tokens, peak_context_tokens) \
             VALUES (?1, 'turn-failed-2', ?2, ?3, 'claude', 'claude-opus-5-5', 'pm', 'user', \
                     100, 200, 10000, 500, 0, '2026-12-02T09:09:30+00:00', '2026-12-02T09:09:30+00:00', 'normal', 1, 10600, 10600)",
            params![session.id, thread_id, project.id],
        )?;
        Ok(())
    })
    .expect("seed completed + timed-out turns");

    let (st, resp) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{}/messages", session.id),
            Some(json!({ "text": "아" })),
        )
        .await;
    assert!(
        matches!(st, StatusCode::OK | StatusCode::ACCEPTED),
        "{resp}"
    );
    let detail = harness.wait_idle(&session.id, 3).await;
    assert_eq!(detail["session"]["resumeToken"], "clean-post-timeout-tok");

    let log_text = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 1, "{log_text}");
    assert!(
        !lines[0].contains("--resume"),
        "post-timeout turn must NOT resume poisoned thread: {}",
        lines[0]
    );
    assert!(
        !lines[0].contains("poisoned-timeout-tok"),
        "poisoned timeout token must not be reused: {}",
        lines[0]
    );
    assert!(
        lines[0].contains("프로젝트 목표는 모바일 안정화"),
        "handoff must retain completed turn context: {}",
        lines[0]
    );
    assert!(
        !lines[0].contains("chonamdoo/chatbot"),
        "failed/timed-out turn prompt must NOT leak into handoff to hijack new turn: {}",
        lines[0]
    );

    let (turn_timeout_sess, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "pm",
                "provider": "claude",
                "cwd": harness.repo_dir.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create timeout clear session");
    let tt_thread = turn_timeout_sess.root_thread_id.clone().expect("tt thread");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET resume_token = 'tok-before-timeout' WHERE id = ?1",
            params![turn_timeout_sess.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) \
             VALUES (?1, 'tt-turn-1', ?2, 'running', '2026-12-03T12:00:00+00:00', 'messages')",
            params![turn_timeout_sess.id, tt_thread],
        )?;
        Ok(())
    })
    .expect("seed running turn");
    db.fail_session_turn(
        &turn_timeout_sess.id,
        &tt_thread,
        "tt-turn-1",
        "turn_timeout",
        "Turn timed out after 600s",
        None,
    )
    .expect("fail turn_timeout");
    let refreshed = db
        .get_session(&turn_timeout_sess.id)
        .expect("reload session after timeout");
    assert_eq!(
        refreshed.resume_token, None,
        "fail_session_turn(turn_timeout) must immediately clear poisoned resume_token"
    );

    harness.finish().await;
}

#[tokio::test]
async fn pm_session_preserves_resume_when_context_below_threshold_and_prior_turn_completed() {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
LOG="__CALLS_LOG__"
COUNT=0
if [ -f "$LOG" ]; then
  COUNT=$(wc -l < "$LOG" | tr -d ' ')
fi
printf '%s\n' "$(printf '%s ' "$@" | tr '\n' ' ')" >> "$LOG"
if [ "$COUNT" -eq 0 ]; then
  printf '%s\n' '{"type":"assistant","message":{"id":"msg-small-1","model":"claude-opus-5-5","usage":{"input_tokens":500,"output_tokens":300,"cache_read_input_tokens":34000,"cache_creation_input_tokens":500}}}'
  printf '%s\n' '{"type":"result","subtype":"success","result":"1차 응답 완료","session_id":"healthy-tok-1","usage":{"input_tokens":500,"output_tokens":300,"cache_read_input_tokens":250000,"cache_creation_input_tokens":500}}'
else
  printf '%s\n' '{"type":"assistant","message":{"id":"msg-small-2","model":"claude-opus-5-5","usage":{"input_tokens":400,"output_tokens":200,"cache_read_input_tokens":36000,"cache_creation_input_tokens":300}}}'
  printf '%s\n' '{"type":"result","subtype":"success","result":"2차 응답 완료","session_id":"healthy-tok-1","usage":{"input_tokens":400,"output_tokens":200,"cache_read_input_tokens":36000,"cache_creation_input_tokens":300}}'
fi
"#;
    let harness = TestHarness::start("keep-healthy-resume", script).await;
    let (st, proj) = harness
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "HealthyProj",
                "path": harness.repo_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, created) = harness
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "cwd": harness.repo_dir.display().to_string(),
                "text": "상태 알려줘"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let _ = harness.wait_idle(&sid, 1).await;

    let (st, msg2) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "고마워" })),
        )
        .await;
    assert!(
        matches!(st, StatusCode::OK | StatusCode::ACCEPTED),
        "{msg2}"
    );
    let _ = harness.wait_idle(&sid, 2).await;

    let log_text = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let lines: Vec<&str> = log_text.lines().collect();
    assert_eq!(lines.len(), 2, "{log_text}");
    assert!(
        lines[1].contains("--resume healthy-tok-1"),
        "healthy 35K PM session must keep --resume even when cumulative cache_read is 250K: {}",
        lines[1]
    );

    harness.finish().await;
}

#[test]
fn evaluate_session_resume_policy_covers_thresholds_legacy_rows_roles_providers_and_failures() {
    let below = SessionLatestUsage {
        last_context_tokens: PM_SESSION_RESEED_TOKEN_THRESHOLD - 1,
        peak_context_tokens: PM_SESSION_RESEED_TOKEN_THRESHOLD - 1,
        input_tokens: 100,
        output_tokens: 200,
        cache_read_tokens: 500_000,
        cache_write_tokens: 1_000,
    };
    let d_below = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-1"),
        Some(&below),
        Some(("completed", None)),
    );
    assert_eq!(d_below.effective_resume_token.as_deref(), Some("tok-1"));
    assert_eq!(d_below.reseed_reason, None);
    assert!(!d_below.use_structured_handoff);

    let at_threshold = SessionLatestUsage {
        last_context_tokens: PM_SESSION_RESEED_TOKEN_THRESHOLD,
        ..below.clone()
    };
    let d_at = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-1"),
        Some(&at_threshold),
        Some(("completed", None)),
    );
    assert_eq!(d_at.effective_resume_token, None);
    assert_eq!(
        d_at.reseed_reason,
        Some(SessionReseedReason::ContextThresholdExceeded)
    );
    assert!(d_at.use_structured_handoff);

    let d_orch = evaluate_session_resume_policy(
        "orchestrator",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-orch"),
        Some(&at_threshold),
        Some(("completed", None)),
    );
    assert_eq!(d_orch.effective_resume_token, None);
    assert!(d_orch.use_structured_handoff);

    let d_agent = evaluate_session_resume_policy(
        "agent",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-agent"),
        Some(&at_threshold),
        Some(("completed", None)),
    );
    assert_eq!(d_agent.effective_resume_token.as_deref(), Some("tok-agent"));
    assert_eq!(d_agent.reseed_reason, None);

    let d_agent_timeout = evaluate_session_resume_policy(
        "agent",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-agent"),
        Some(&below),
        Some(("failed", Some("turn_timeout"))),
    );
    assert_eq!(d_agent_timeout.effective_resume_token, None);
    assert_eq!(
        d_agent_timeout.reseed_reason,
        Some(SessionReseedReason::PriorTurnPoisoned)
    );
    assert!(d_agent_timeout.use_structured_handoff);

    for non_poisoning_code in [
        "usage_limit_reached",
        "account_unavailable",
        "turn_context_failed",
        "unsupported_provider",
    ] {
        let d_keep = evaluate_session_resume_policy(
            "agent",
            "claude",
            Some("claude-opus-5-5"),
            Some("tok-agent"),
            Some(&below),
            Some(("failed", Some(non_poisoning_code))),
        );
        assert_eq!(
            d_keep.effective_resume_token.as_deref(),
            Some("tok-agent"),
            "non-poisoning failure {non_poisoning_code} must preserve resume_token"
        );
        assert_eq!(d_keep.reseed_reason, None);
        assert!(!d_keep.use_structured_handoff);
    }

    let legacy_small = SessionLatestUsage {
        last_context_tokens: 0,
        peak_context_tokens: 0,
        input_tokens: 500,
        output_tokens: 1_200,
        cache_read_tokens: 20_000,
        cache_write_tokens: 3_000,
    };
    let d_leg_small = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-leg"),
        Some(&legacy_small),
        Some(("completed", None)),
    );
    assert_eq!(
        d_leg_small.effective_resume_token.as_deref(),
        Some("tok-leg")
    );
    assert_eq!(d_leg_small.reseed_reason, None);

    let legacy_huge_output = SessionLatestUsage {
        last_context_tokens: 0,
        peak_context_tokens: 0,
        input_tokens: 100,
        output_tokens: 35_000,
        cache_read_tokens: 5_000,
        cache_write_tokens: 500,
    };
    let d_leg_out = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5"),
        Some("tok-leg"),
        Some(&legacy_huge_output),
        Some(("completed", None)),
    );
    assert_eq!(d_leg_out.effective_resume_token, None);
    assert_eq!(
        d_leg_out.reseed_reason,
        Some(SessionReseedReason::ContextThresholdExceeded)
    );

    let codex_cumulative_multistep = SessionLatestUsage {
        last_context_tokens: 0,
        peak_context_tokens: 0,
        input_tokens: 25_000,
        output_tokens: 3_000,
        cache_read_tokens: 130_000,
        cache_write_tokens: 0,
    };
    for non_claude in ["codex", "agy"] {
        let d_non_claude = evaluate_session_resume_policy(
            "pm",
            non_claude,
            Some("gpt-5.4"),
            Some("tok-non-claude"),
            Some(&codex_cumulative_multistep),
            Some(("completed", None)),
        );
        assert_eq!(
            d_non_claude.effective_resume_token.as_deref(),
            Some("tok-non-claude"),
            "non-Claude provider {non_claude} with cumulative multi-step tokens and last_context_tokens=0 must keep resume_token"
        );
        assert_eq!(d_non_claude.reseed_reason, None);
    }

    let gpt4o_mid = SessionLatestUsage {
        last_context_tokens: 96_000,
        peak_context_tokens: 96_000,
        input_tokens: 100,
        output_tokens: 100,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
    };
    let d_gpt4o = evaluate_session_resume_policy(
        "pm",
        "codex",
        Some("gpt-4o"),
        Some("tok-gpt"),
        Some(&gpt4o_mid),
        Some(("completed", None)),
    );
    assert_eq!(d_gpt4o.effective_resume_token, None);
    assert_eq!(
        d_gpt4o.reseed_reason,
        Some(SessionReseedReason::ContextThresholdExceeded)
    );

    let below_1m = SessionLatestUsage {
        last_context_tokens: 749_999,
        peak_context_tokens: 749_999,
        ..below.clone()
    };
    let d_below_1m = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5[1m]"),
        Some("tok-1m"),
        Some(&below_1m),
        Some(("completed", None)),
    );
    assert_eq!(d_below_1m.effective_resume_token.as_deref(), Some("tok-1m"));
    assert_eq!(d_below_1m.reseed_reason, None);
    assert!(!d_below_1m.use_structured_handoff);

    let at_1m = SessionLatestUsage {
        last_context_tokens: 750_000,
        peak_context_tokens: 750_000,
        ..below.clone()
    };
    let d_at_1m = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5[1m]"),
        Some("tok-1m"),
        Some(&at_1m),
        Some(("completed", None)),
    );
    assert_eq!(d_at_1m.effective_resume_token, None);
    assert_eq!(
        d_at_1m.reseed_reason,
        Some(SessionReseedReason::ContextThresholdExceeded)
    );
    assert!(d_at_1m.use_structured_handoff);

    let d_no_tok_after_timeout = evaluate_session_resume_policy(
        "pm",
        "claude",
        Some("claude-opus-5-5"),
        None,
        Some(&below),
        Some(("failed", Some("turn_timeout"))),
    );
    assert_eq!(d_no_tok_after_timeout.effective_resume_token, None);
    assert_eq!(d_no_tok_after_timeout.reseed_reason, None);
    assert!(d_no_tok_after_timeout.use_structured_handoff);
}

#[tokio::test]
async fn legacy_pm_session_with_dot_cwd_resolves_project_path_and_passes_claude_auto_mode() {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
echo "PWD=$(pwd)" >> "__CALLS_LOG__"
for arg in "$@"; do
  printf 'ARG=%s\n' "$arg" >> "__CALLS_LOG__"
done
printf '{"type":"system","subtype":"init","session_id":"cli-auto-cwd-1"}\n'
printf '{"type":"assistant","message":{"id":"msg_auto_1","content":[{"type":"text","text":"QA 테스트 실행 완료"}],"usage":{"input_tokens":120,"output_tokens":40,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}\n'
printf '{"type":"result","subtype":"success","session_id":"cli-auto-cwd-1","result":"QA 테스트 실행 완료"}\n'
"#;

    let harness = TestHarness::start("dot-cwd-auto-mode", script).await;
    fs::write(harness.repo_dir.join("qa-marker.txt"), "ok\n").expect("write marker file");

    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "agentflow-desk",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "cwd": harness.repo_dir.display().to_string(),
                "startMeta": { "autonomyExplicit": false }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create pm session");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET cwd = '.', autonomy = 'auto', start_meta = NULL WHERE id = ?1",
            params![session.id],
        )?;
        Ok(())
    })
    .expect("simulate legacy dot cwd session");

    let (post_status, _) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{}/messages", session.id),
            Some(json!({ "text": "버그가 더 있을지 모르니 qa봇 호출해서 테스트 진행해" })),
        )
        .await;
    assert_eq!(post_status, StatusCode::OK);

    let detail = harness.wait_idle(&session.id, 1).await;
    assert_eq!(detail["turns"][0]["status"].as_str(), Some("completed"));

    let logged = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let expected_leader =
        af_desk_db::resolve_leader_project_workspace_path(&harness.data_dir, &project.id);
    let canonical_leader = fs::canonicalize(&expected_leader).expect("canonical leader");
    let logged_pwd = logged
        .lines()
        .find_map(|line| line.strip_prefix("PWD="))
        .expect("logged PWD line");
    assert_eq!(
        fs::canonicalize(logged_pwd).expect("canonical logged pwd"),
        canonical_leader,
        "legacy cwd='.' PM session must spawn Claude inside per-project leader dir, got log:\n{logged}"
    );

    let logged_args: Vec<&str> = logged
        .lines()
        .filter_map(|line| line.strip_prefix("ARG="))
        .collect();
    assert!(
        logged_args
            .windows(2)
            .any(|w| w == ["--permission-mode", "dontAsk"]),
        "PM ReadOnlyExplorer session must pass --permission-mode dontAsk to Claude, got: {logged_args:?}"
    );
    assert!(
        logged_args
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == harness.repo_dir.display().to_string()),
        "PM session outside checkout must pass project.path via --add-dir: {logged_args:?}"
    );
    assert!(
        !logged_args.windows(2).any(
            |w| w == ["--permission-mode", "auto"] || w == ["--permission-mode", "acceptEdits"]
        ),
        "PM ReadOnlyExplorer must never receive auto/acceptEdits: {logged_args:?}"
    );
    let system_prompt = logged_args
        .windows(2)
        .find_map(|w| (w[0] == "--append-system-prompt").then_some(w[1]))
        .expect("append-system-prompt arg");
    assert!(
        system_prompt.contains(&format!("(workspace: {})", harness.repo_dir.display())),
        "PM role prompt must embed resolved project path, got: {system_prompt}"
    );
    assert!(
        !system_prompt.contains("(workspace: .)"),
        "PM role prompt must not embed placeholder dot workspace: {system_prompt}"
    );

    let (files_status, files_body) = harness
        .req(
            Method::GET,
            &format!("/api/sessions/{}/files", session.id),
            None,
        )
        .await;
    assert_eq!(files_status, StatusCode::OK, "{files_body}");
    let files_json = files_body.to_string();
    assert!(
        files_json.contains("qa-marker.txt"),
        "session files API must list project.path for legacy cwd='.' session, got: {files_json}"
    );
}

#[tokio::test]
async fn explicit_supervised_session_omits_auto_permission_mode_flags() {
    let script = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
for arg in "$@"; do
  printf 'ARG=%s\n' "$arg" >> "__CALLS_LOG__"
done
printf '{"type":"system","subtype":"init","session_id":"cli-sup-1"}\n'
printf '{"type":"assistant","message":{"id":"msg_sup_1","content":[{"type":"text","text":"supervised ok"}],"usage":{"input_tokens":50,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}\n'
printf '{"type":"result","subtype":"success","session_id":"cli-sup-1","result":"supervised ok"}\n'
"#;

    let harness = TestHarness::start("explicit-supervised", script).await;
    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "sup-proj",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "worker",
                "provider": "claude",
                "autonomy": "supervised",
                "cwd": harness.repo_dir.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create explicit supervised session");

    let (status, _) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{}/messages", session.id),
            Some(json!({ "text": "check supervised boundary" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let detail = harness.wait_idle(&session.id, 1).await;
    assert_eq!(detail["turns"][0]["status"].as_str(), Some("completed"));

    let logged = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let args: Vec<&str> = logged
        .lines()
        .filter_map(|line| line.strip_prefix("ARG="))
        .collect();
    assert!(
        !args
            .iter()
            .any(|a| *a == "--permission-mode" || *a == "--dangerously-skip-permissions"),
        "explicit supervised session must never receive --permission-mode or bypass flags: {args:?}"
    );
}

#[tokio::test]
async fn dot_cwd_session_with_missing_or_archived_project_fails_closed() {
    let script = r#"#!/bin/sh
echo "SHOULD_NOT_SPAWN" >> "__CALLS_LOG__"
exit 0
"#;
    let harness = TestHarness::start("dot-cwd-fail-closed", script).await;
    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "archived-proj",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "pm",
                "provider": "claude",
                "cwd": ".",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET cwd = '.' WHERE id = ?1",
            params![session.id],
        )?;
        conn.execute(
            "UPDATE projects SET archived_at = '2026-12-03T00:00:00Z' WHERE id = ?1",
            params![project.id],
        )?;
        Ok(())
    })
    .expect("archive project and force dot cwd");

    let (files_status, files_body) = harness
        .req(
            Method::GET,
            &format!("/api/sessions/{}/files", session.id),
            None,
        )
        .await;
    assert_eq!(files_status, StatusCode::NOT_FOUND, "{files_body}");
    assert_eq!(
        files_body["error"]["code"].as_str(),
        Some("invalid_session_cwd"),
        "{files_body}"
    );

    let (post_status, _) = harness
        .req(
            Method::POST,
            &format!("/api/sessions/{}/messages", session.id),
            Some(json!({ "text": "must fail closed" })),
        )
        .await;
    assert_eq!(post_status, StatusCode::OK);
    let detail = harness.wait_idle(&session.id, 1).await;
    assert_eq!(detail["turns"][0]["status"].as_str(), Some("failed"));
    assert_eq!(
        detail["turns"][0]["error"]["code"].as_str(),
        Some("invalid_session_cwd"),
        "{detail}"
    );
    assert!(
        !harness.calls_log.exists(),
        "fail-closed cwd must never spawn provider CLI in server directory"
    );
}

#[tokio::test]
async fn claude_auto_mode_rejection_falls_back_once_to_accept_edits() {
    let script = r#"#!/bin/sh
mode=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "--permission-mode" ]; then
    mode="$arg"
  fi
  prev="$arg"
done
echo "MODE=$mode" >> "__CALLS_LOG__"
if [ "$mode" = "auto" ]; then
  echo "error: option '--permission-mode <mode>' argument 'auto' is invalid choice. Allowed choices are acceptEdits, bypassPermissions, dontAsk, plan." >&2
  exit 1
fi
printf '{"type":"system","subtype":"init","session_id":"cli-fb-1"}\n'
printf '{"type":"assistant","message":{"id":"msg_fb_1","content":[{"type":"text","text":"fallback acceptEdits ok"}],"usage":{"input_tokens":60,"output_tokens":20,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}\n'
printf '{"type":"result","subtype":"success","session_id":"cli-fb-1","result":"fallback acceptEdits ok"}\n'
"#;

    let harness = TestHarness::start("claude-auto-fallback", script).await;
    let db = harness.open_db();
    let (project, _) = db
        .create_project(&json!({
            "name": "fb-proj",
            "path": harness.repo_dir.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "worker",
                "provider": "claude",
                "cwd": harness.repo_dir.display().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");

    let db_arc = std::sync::Arc::new(db);
    let state = std::sync::Arc::new(af_desk_server::session_state::SessionRuntimeState::new(
        std::sync::Arc::new(af_desk_server::runtime_state::BotRuntimeState::new(
            std::sync::Arc::new(af_desk_server::runtime_state::ExecEnvState::default()),
        )),
    ));
    *state.env.test_provider_bin.lock().expect("bin") = Some(harness.root.join("fake-claude.sh"));
    let turn_val = db_arc
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "test fallback" }),
            af_desk_db::write_sessions::TurnOrigin::Host,
        )
        .expect("append turn");
    af_desk_server::session_runner::spawn_session_turn_with_provenance(
        af_desk_server::session_runner::SpawnTurnParams {
            db: std::sync::Arc::clone(&db_arc),
            state: std::sync::Arc::clone(&state),
            realtime: std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default()),
            data_dir: harness.data_dir.clone(),
            session: db_arc.get_session(&session.id).expect("reload session"),
            thread_id: turn_val["threadId"].as_str().expect("tid").to_string(),
            turn_id: turn_val["turnId"].as_str().expect("trid").to_string(),
            prompt: "test fallback".to_string(),
            attachments: Vec::new(),
            is_queued_recovery: false,
            turn_wake: None,
        },
        af_desk_server::policy_shadow::TurnProvenance {
            grant: af_protocol::policy::ElevationGrant::Owner,
            attended: false,
        },
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let turns = db_arc.list_turns(&session.id).expect("list turns");
        if turns.len() == 1 && turns[0].status == "completed" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{turns:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let logged = fs::read_to_string(&harness.calls_log).expect("read calls log");
    let modes: Vec<&str> = logged
        .lines()
        .filter_map(|line| line.strip_prefix("MODE="))
        .collect();
    assert_eq!(
        modes,
        vec!["auto", "acceptEdits"],
        "unattended WorkspaceAutoEdit must try auto first then fall back once to acceptEdits"
    );
}

#[tokio::test]
async fn bot_routine_crud_exposes_canonical_fields_and_emits_realtime_events() {
    let script = "#!/bin/sh\nexit 0\n";
    let harness = TestHarness::start("routine-crud-sync", script).await;
    let (bot_status, bot_body) = harness
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "routine-test-bot",
                "displayName": "루틴 테스트 봇",
                "role": "스케줄 동기화 검증",
                "provider": "claude"
            })),
        )
        .await;
    assert_eq!(bot_status, StatusCode::CREATED, "{bot_body}");
    let bot_id = bot_body["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (create_status, created) = harness
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/routines"),
            Some(json!({
                "name": "매일 아침 QA",
                "scheduleKind": "cron",
                "scheduleExpr": "0 9 * * *",
                "timezone": "Asia/Seoul",
                "promptMd": "QA 점검",
                "paused": false
            })),
        )
        .await;
    assert_eq!(create_status, StatusCode::CREATED, "{created}");
    let routine_id = created["routineId"]
        .as_str()
        .expect("routineId")
        .to_string();
    assert_eq!(created["routine"]["title"].as_str(), Some("매일 아침 QA"));
    assert_eq!(created["routine"]["cron"].as_str(), Some("0 9 * * *"));
    assert_eq!(created["routine"]["scheduleMode"].as_str(), Some("cron"));

    let (patch_status, patched) = harness
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/routines/{routine_id}"),
            Some(json!({ "paused": true })),
        )
        .await;
    assert_eq!(patch_status, StatusCode::OK, "{patched}");
    assert_eq!(patched["routineId"].as_str(), Some(routine_id.as_str()));
    assert_eq!(patched["botId"].as_str(), Some(bot_id.as_str()));
    assert_eq!(patched["paused"].as_bool(), Some(true));
    assert_eq!(patched["state"].as_str(), Some("paused"));
    assert_eq!(patched["routine"]["title"].as_str(), Some("매일 아침 QA"));
    assert_eq!(patched["routine"]["cron"].as_str(), Some("0 9 * * *"));

    let (del_status, _) = harness
        .req(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/routines/{routine_id}"),
            None,
        )
        .await;
    assert_eq!(del_status, StatusCode::OK);

    let db = harness.open_db();
    let schedule_events: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'schedule.updated'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count schedule.updated events");
    assert!(
        schedule_events >= 3,
        "routine create/patch/delete must append and broadcast schedule.updated events, got {schedule_events}"
    );
}

#[tokio::test]
async fn schedules_parse_and_calendar_deep_drill_http_contract() {
    let harness = TestHarness::start("schedule-parse-dd", "#!/bin/sh\nexit 0\n").await;

    let preview = json!({
        "timezoneRule": "local", "timezone": "Asia/Seoul",
        "scheduleMode": "daily", "timeOfDay": "09:00"
    });
    let (status, body) = harness
        .req(
            Method::POST,
            "/api/schedules/preview",
            Some(preview.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["timezone"], "Asia/Seoul");
    assert_eq!(body["timezoneRule"], "local");
    let runs = body["nextRunsMs"].as_array().expect("UTC runs");
    assert_eq!(runs.len(), 3);
    let first = runs[0].as_i64().expect("epoch ms");
    assert_eq!(first.rem_euclid(86_400_000), 0);
    assert_eq!(runs[1], first + 86_400_000);
    assert_eq!(runs[2], first + 172_800_000);
    for (field, value, code) in [
        ("timezone", json!("UTC+05:30"), "invalid_timezone"),
        ("timezoneRule", json!("legacy"), "invalid_schedule"),
        ("timeOfDay", json!("24:00"), "invalid_schedule"),
        ("nowMs", json!(0), "invalid_schedule"),
        ("scheduleMode", json!("off"), "invalid_schedule"),
    ] {
        let mut invalid = preview.clone();
        invalid[field] = value;
        let (status, body) = harness
            .req(Method::POST, "/api/schedules/preview", Some(invalid))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
        assert_eq!(body["error"]["code"], code, "{field}: {body}");
    }

    let (bad_status, bad_body) = harness
        .req(
            Method::POST,
            "/api/schedules/parse",
            Some(json!({ "text": "   ", "tzOffsetMinutes": 540 })),
        )
        .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST, "{bad_body}");
    assert_eq!(
        bad_body["error"]["code"].as_str(),
        Some("invalid_schedule_text"),
        "{bad_body}"
    );

    let (oversize_status, oversize_body) = harness
        .req(
            Method::POST,
            "/api/schedules/parse",
            Some(json!({ "text": "a".repeat(4097), "tzOffsetMinutes": 540 })),
        )
        .await;
    assert_eq!(oversize_status, StatusCode::BAD_REQUEST, "{oversize_body}");
    assert_eq!(
        oversize_body["error"]["code"].as_str(),
        Some("invalid_schedule_text"),
        "{oversize_body}"
    );

    let (clamp_status, clamp_body) = harness
        .req(
            Method::POST,
            "/api/schedules/parse",
            Some(json!({ "text": "매일 09:00 점검", "tzOffsetMinutes": 4_294_967_296i64 })),
        )
        .await;
    assert_eq!(clamp_status, StatusCode::OK, "{clamp_body}");
    assert_eq!(clamp_body["timezone"].as_str(), Some("UTC+14:00"));

    let (parse_status, parsed) = harness
        .req(
            Method::POST,
            "/api/schedules/parse",
            Some(json!({
                "text": "매일 밤 10시 딥드릴로 업스트림 신규 기능 비교 및 반영 제안",
                "tzOffsetMinutes": 540
            })),
        )
        .await;
    assert_eq!(parse_status, StatusCode::OK, "{parsed}");
    assert_eq!(parsed["scheduleMode"].as_str(), Some("daily"));
    assert_eq!(parsed["timeOfDay"].as_str(), Some("22:00"));
    assert_eq!(parsed["cron"].as_str(), Some("0 22 * * *"));
    assert_eq!(parsed["deepDrill"].as_bool(), Some(true));

    let (bot_status, created_bot) = harness
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "displayName": "기능 비교 봇",
                "role": "업스트림 신규 기능 비교 및 개선 제안",
                "soul": "신규 기능 비교 후 구현 계획을 제안합니다."
            })),
        )
        .await;
    assert_eq!(bot_status, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"]
        .as_str()
        .or_else(|| created_bot["botId"].as_str())
        .expect("botId")
        .to_string();

    let (rt_status, created_rt) = harness
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/routines"),
            Some(json!({
                "title": parsed["title"],
                "promptMd": parsed["promptMd"],
                "scheduleMode": "weekly",
                "daysOfWeek": [1, 3, 5],
                "timeOfDay": "22:00",
                "cron": "0 22 * * 1,3,5",
                "timezone": "Asia/Seoul",
                "executionMode": "rewrite_and_execute",
                "deepDrill": true,
                "paused": false
            })),
        )
        .await;
    assert_eq!(rt_status, StatusCode::CREATED, "{created_rt}");
    let routine_id = created_rt["routineId"]
        .as_str()
        .expect("routineId")
        .to_string();

    let (cal_status, cal) = harness
        .req(
            Method::GET,
            "/api/schedules/calendar?tzOffsetMinutes=540",
            None,
        )
        .await;
    assert_eq!(cal_status, StatusCode::OK, "{cal}");
    let routines = cal["routines"].as_array().expect("routines array");
    let found = routines
        .iter()
        .find(|r| r["botId"].as_str() == Some(bot_id.as_str()))
        .expect("created routine in calendar");
    assert_eq!(found["deepDrill"].as_bool(), Some(true));
    assert_eq!(found["timeOfDay"].as_str(), Some("22:00"));
    assert!(
        found["promptMd"]
            .as_str()
            .unwrap_or_default()
            .contains("업스트림 신규 기능 비교")
    );

    let (patch_status, patched) = harness
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/routines/{routine_id}"),
            Some(json!({
                "title": Value::Null,
                "scheduleMode": "daily",
                "timeOfDay": "08:30",
                "cron": "30 8 * * *",
                "deepDrill": false
            })),
        )
        .await;
    assert_eq!(patch_status, StatusCode::OK, "{patched}");
    assert_eq!(patched["routine"]["deepDrill"].as_bool(), Some(false));
    assert_eq!(patched["routine"]["cron"].as_str(), Some("30 8 * * *"));
    assert!(
        patched["routine"]["title"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );
    assert!(patched["routine"]["daysOfWeek"].is_null());
}

#[tokio::test]
async fn schedules_parse_reads_day_lists_and_refuses_what_cannot_repeat() {
    let harness = TestHarness::start("schedule-parse-cycle", "#!/bin/sh\nexit 0\n").await;

    let (status, parsed) = harness
        .req(
            Method::POST,
            "/api/schedules/parse",
            Some(json!({ "text": "매주 월수금 7시 운동", "tzOffsetMinutes": 540 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{parsed}");
    assert_eq!(parsed["scheduleMode"].as_str(), Some("weekly"), "{parsed}");
    assert_eq!(parsed["cron"].as_str(), Some("0 7 * * 1,3,5"), "{parsed}");

    for (text, reason) in [
        ("내일 오후 3시에 회의 준비", "한 번만"),
        ("격주 월요일 10시 정리", "격주"),
    ] {
        let (status, body) = harness
            .req(
                Method::POST,
                "/api/schedules/parse",
                Some(json!({ "text": text, "tzOffsetMinutes": 540 })),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text}: {body}");
        assert_eq!(
            body["error"]["code"].as_str(),
            Some("invalid_schedule_text"),
            "{text}: {body}"
        );
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(reason)),
            "{text}: {body}"
        );
    }
}
