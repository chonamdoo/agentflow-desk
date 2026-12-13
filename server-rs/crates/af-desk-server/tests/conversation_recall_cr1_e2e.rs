#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::conversation_recall::MAX_ONE_SHOT_QUOTE_BYTES;
use af_desk_db::rusqlite::params;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "cr1recall0123456789abcdef0123456789abcdef0123456789abcdef0123456";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-cr1-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[cfg(unix)]
fn write_fake_cli(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, script).expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

fn set_conversation_quote_enabled(data_dir: &Path, enabled: bool) {
    let path = data_dir.join("settings.json");
    let mut settings = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .unwrap_or_else(|| json!({}));
    if !settings.is_object() {
        settings = json!({});
    }
    let root = settings.as_object_mut().expect("settings object");
    if !root.get("sessions").is_some_and(Value::is_object) {
        root.insert("sessions".to_string(), json!({}));
    }
    root["sessions"]["conversationQuote"] = json!(enabled);
    fs::write(
        &path,
        serde_json::to_string_pretty(&settings).expect("encode settings"),
    )
    .expect("write settings");
}

async fn spawn_test_server(root: &Path, fake_cli: Option<PathBuf>) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-cr1".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        version: "0.1.0-cr1-test".to_string(),
    };
    let server = spawn_server(cfg, None).await.expect("spawn server");
    server.set_test_provider_bin(fake_cli);
    server
}

async fn http_req_with_token(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    json_body: Option<Value>,
) -> (StatusCode, Value, String) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    let body_bytes = match json_body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(&v).expect("encode body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let raw_text = String::from_utf8_lossy(&bytes).to_string();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed, raw_text)
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    json_body: Option<Value>,
) -> (StatusCode, Value, String) {
    http_req_with_token(port, TEST_TOKEN, method, path, json_body).await
}

fn provider_call_count(count_file: &Path) -> usize {
    fs::read_to_string(count_file)
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

async fn wait_for_session_idle_with_turns(port: u16, sid: &str, expected_turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, snap, _) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        if st == StatusCode::OK {
            let turns_len = snap["turns"].as_array().map(Vec::len).unwrap_or(0);
            let active = snap["turns"]
                .as_array()
                .map(|arr| {
                    arr.iter().any(|t| {
                        matches!(
                            t["status"].as_str(),
                            Some("running" | "starting" | "queued")
                        )
                    })
                })
                .unwrap_or(true);
            if turns_len >= expected_turns && !active {
                return snap;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {sid} to reach {expected_turns} settled turns"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(unix)]
fn build_recording_fake_claude(
    root: &Path,
    gate_file: Option<&Path>,
) -> (PathBuf, PathBuf, PathBuf) {
    let cli_path = root.join("bin/fake-claude.sh");
    let count_file = root.join("provider-calls.log");
    let prompts_dir = root.join("captured-prompts");
    fs::create_dir_all(&prompts_dir).expect("prompts dir");
    let gate_snippet = match gate_file {
        Some(gate) => format!(
            "if [ -f \"{}\" ]; then\n  while [ -f \"{}\" ]; do sleep 0.05; done\nfi\n",
            gate.display(),
            gate.display()
        ),
        None => String::new(),
    };
    let script = format!(
        "#!/bin/sh\n\
         set -eu\n\
         echo call >> \"{}\"\n\
         n=$(wc -l < \"{}\" | tr -d ' ')\n\
         printf '%s\\n' \"$@\" > \"{}/prompt-$n.txt\"\n\
         {}\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fake-resume-cr1\"}}\\n'\n\
         printf '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"ok-$n\"}}]}}}}\\n'\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}}\\n'\n",
        count_file.display(),
        count_file.display(),
        prompts_dir.display(),
        gate_snippet
    );
    write_fake_cli(&cli_path, &script);
    (cli_path, count_file, prompts_dir)
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_default_fail_closed_and_cr2_permanently_disabled() {
    let root = temp_dir("fail-closed");
    let (cli_path, count_file, _) = build_recording_fake_claude(&root, None);
    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();

    let (st, snap, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["sessions.conversation_quote"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let proj_dir = root.join("proj-a");
    fs::create_dir_all(&proj_dir).expect("proj-a dir");
    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Alpha", "slug": "alpha", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let proj_id = proj["project"]["id"].as_str().expect("proj id").to_string();

    let (st, sess, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let (st, normal_msg, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "input": { "text": "Synthetic owner note alpha-default" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{normal_msg}");
    let item_id = normal_msg["itemId"].as_str().expect("itemId").to_string();
    wait_for_session_idle_with_turns(port, &sid, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, err_src, raw_src) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/items/{item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_src}");
    assert_eq!(err_src["error"]["code"], "capability_unavailable");
    assert_eq!(
        err_src["error"]["capability"],
        "sessions.conversation_quote"
    );
    assert_eq!(err_src["error"]["reason"], "disabled");
    assert!(!raw_src.contains("Synthetic owner note alpha-default"));

    let (st, err_search, raw_search) = http_req(
        port,
        Method::GET,
        "/api/search/transcripts?q=alpha-default&speaker=owner",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_search}");
    assert_eq!(
        err_search["error"]["capability"],
        "sessions.conversation_quote"
    );
    assert!(!raw_search.contains("Synthetic owner note alpha-default"));

    let fake_sha = "a".repeat(64);
    let (st, err_quote, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": { "text": "Quote while disabled" },
            "quoteRefs": [{
                "sessionId": sid,
                "itemId": item_id,
                "contentRevision": 1,
                "contentSha256": fake_sha
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_quote}");
    assert_eq!(
        err_quote["error"]["capability"],
        "sessions.conversation_quote"
    );
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, err_cr2, _) =
        http_req(port, Method::POST, "/api/recall/memories", Some(json!({}))).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_cr2}");
    assert_eq!(err_cr2["error"]["capability"], "sessions.approved_recall");
    assert_eq!(err_cr2["error"]["reason"], "disabled");

    set_conversation_quote_enabled(&root.join("data"), true);
    let (st, snap_on, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap_on["capabilities"]["items"]["sessions.conversation_quote"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap_on["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let (st, err_promote, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": { "text": "Attempt persistent promotion" },
            "promoteToMemory": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_promote}");
    assert_eq!(
        err_promote["error"]["capability"],
        "sessions.approved_recall"
    );
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, err_exclude, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": { "text": "Attempt excludeMemoryIds" },
            "excludeMemoryIds": ["mem-001"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_exclude}");
    assert_eq!(
        err_exclude["error"]["capability"],
        "sessions.approved_recall"
    );
    assert_eq!(provider_call_count(&count_file), 1);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_beyond_200_page2_subthread_archived_compact_restart_and_one_shot_isolation() {
    let root = temp_dir("deep-lifecycle");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    set_conversation_quote_enabled(&data_dir, true);

    let (cli_path, count_file, prompts_dir) = build_recording_fake_claude(&root, None);
    let server = spawn_test_server(&root, Some(cli_path.clone())).await;
    let port = server.port();

    let proj_dir = root.join("proj-deep");
    fs::create_dir_all(&proj_dir).expect("proj dir");
    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Deep", "slug": "deep", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let proj_id = proj["project"]["id"].as_str().expect("proj id").to_string();

    let (st, src_sess_resp, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let src_sid = src_sess_resp["sessionId"]
        .as_str()
        .expect("src_sid")
        .to_string();

    let (st, arch_sess_resp, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let arch_sid = arch_sess_resp["sessionId"]
        .as_str()
        .expect("arch_sid")
        .to_string();

    let (st, tgt_sess_resp, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tgt_sid = tgt_sess_resp["sessionId"]
        .as_str()
        .expect("tgt_sid")
        .to_string();

    let old_text = "SYNTH_DIRECTIVE_201: always verify release checklist before tagging.";
    let subthread_text =
        "SYNTH_DIRECTIVE_201_SUB: run deterministic offline smoke check in subthread.";
    let archived_text = "SYNTH_DIRECTIVE_201_ARCH: keep archived checklist rule intact.";

    let (old_item_id, subthread_item_id, archived_item_id, assistant_echo_id, host_item_id) = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let first = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": old_text }),
                TurnOrigin::Owner,
            )
            .expect("first item");
        let old_id = first["itemId"].as_str().expect("old id").to_string();
        let root_tid = first["threadId"].as_str().expect("root tid").to_string();

        for i in 0..205 {
            let txt = format!("Routine owner filler number {i:03}");
            db.append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": txt }),
                TurnOrigin::Owner,
            )
            .expect("filler");
        }

        let sub_tid = "th-sub-001";
        let sub_iid = "item-sub-001";
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, title, agent_type, created_at) \
                 VALUES (?1, ?2, ?3, ?4, 'Subthread', 'subagent', '2026-12-01T00:00:00Z')",
                params![src_sid, sub_tid, root_tid, old_id],
            )?;
            let sub_data = json!({
                "id": sub_iid,
                "kind": "user_message",
                "status": "completed",
                "input": { "text": subthread_text, "origin": "owner", "attachments": [] }
            })
            .to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'turn-sub-1', 500, 'user_message', 'completed', ?4, '2026-12-02T00:00:00Z', '2026-12-02T00:00:00Z')",
                params![src_sid, sub_iid, sub_tid, sub_data],
            )?;
            let asst_data = json!({
                "id": "item-asst-echo",
                "kind": "assistant_message",
                "text": format!("Assistant quoting user: {old_text}")
            })
            .to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                 VALUES (?1, 'item-asst-echo', ?2, 'turn-asst-1', 501, 'assistant_message', 'completed', ?3, '2026-12-02T00:01:00Z', '2026-12-02T00:01:00Z')",
                params![src_sid, root_tid, asst_data],
            )?;
            Ok(())
        })
        .expect("seed subthread and assistant");

        let host_turn = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": format!("Host replay: {old_text}") }),
                TurnOrigin::Host,
            )
            .expect("host turn");
        let host_iid = host_turn["itemId"].as_str().expect("host id").to_string();

        let arch_turn = db
            .append_session_turn_message(
                &arch_sid,
                "messages",
                &json!({ "text": archived_text }),
                TurnOrigin::Owner,
            )
            .expect("arch turn");
        let arch_iid = arch_turn["itemId"].as_str().expect("arch id").to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET archived_at = '2026-12-03T00:00:00Z' WHERE id = ?1",
                params![arch_sid],
            )?;
            Ok(())
        })
        .expect("archive session");

        (
            old_id,
            sub_iid.to_string(),
            arch_iid,
            "item-asst-echo".to_string(),
            host_iid,
        )
    };

    let (st, compact_resp, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{src_sid}/compact"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{compact_resp}");

    server.shutdown().await;
    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();

    let (st, page1, _) = http_req(
        port,
        Method::GET,
        &format!("/api/search/transcripts?q=SYNTH_DIRECTIVE_201&projectId={proj_id}&role=agent&speaker=owner&limit=2"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page1}");
    let hits1 = page1["hits"].as_array().expect("hits1");
    assert_eq!(hits1.len(), 2, "{page1}");
    let cursor = page1["nextCursor"].as_str().expect("page2 cursor");

    let (st, page2, _) = http_req(
        port,
        Method::GET,
        &format!("/api/search/transcripts?q=SYNTH_DIRECTIVE_201&projectId={proj_id}&role=agent&speaker=owner&limit=2&cursor={cursor}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page2}");
    let hits2 = page2["hits"].as_array().expect("hits2");
    assert_eq!(hits2.len(), 1, "{page2}");
    assert!(page2["nextCursor"].is_null());

    let all_ids: Vec<&str> = hits1
        .iter()
        .chain(hits2.iter())
        .filter_map(|h| h["itemId"].as_str())
        .collect();
    assert!(all_ids.contains(&old_item_id.as_str()), "{all_ids:?}");
    assert!(all_ids.contains(&subthread_item_id.as_str()), "{all_ids:?}");
    assert!(all_ids.contains(&archived_item_id.as_str()), "{all_ids:?}");
    assert!(
        !all_ids.contains(&assistant_echo_id.as_str()),
        "{all_ids:?}"
    );
    assert!(!all_ids.contains(&host_item_id.as_str()), "{all_ids:?}");

    let sub_hit = hits1
        .iter()
        .chain(hits2.iter())
        .find(|h| h["itemId"] == subthread_item_id)
        .expect("subthread hit");
    assert_eq!(sub_hit["threadId"], "th-sub-001");
    assert_eq!(sub_hit["anchorItemId"], old_item_id);
    assert_eq!(sub_hit["speakerOrigin"], "owner");
    assert_eq!(sub_hit["visibilityScope"], "private_session");

    let (st, no_arch, _) = http_req(
        port,
        Method::GET,
        &format!("/api/search/transcripts?q=SYNTH_DIRECTIVE_201&projectId={proj_id}&speaker=owner&includeArchived=false"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{no_arch}");
    let no_arch_ids: Vec<&str> = no_arch["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|h| h["itemId"].as_str())
        .collect();
    assert!(!no_arch_ids.contains(&archived_item_id.as_str()));
    assert!(no_arch_ids.contains(&old_item_id.as_str()));

    let (st, old_src, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{src_sid}/items/{old_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{old_src}");
    assert_eq!(old_src["text"], old_text);
    assert_eq!(old_src["contentRevision"], 1);
    assert_eq!(old_src["speakerOrigin"], "owner");
    assert_eq!(old_src["visibilityScope"], "private_session");

    let (st, asst_err, asst_raw) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{src_sid}/items/{assistant_echo_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{asst_err}");
    assert_eq!(asst_err["error"]["code"], "recall_permission_denied");
    assert!(!asst_raw.contains("SYNTH_DIRECTIVE_201"));

    let (st, arch_src, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{arch_sid}/items/{archived_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{arch_src}");
    assert_eq!(arch_src["text"], archived_text);

    let (st, sub_src, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{src_sid}/items/{subthread_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sub_src}");
    assert_eq!(sub_src["text"], subthread_text);

    let (st, send_resp, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-deep-quote-1",
            "input": { "text": "Apply only to this release draft." },
            "quoteRefs": [
                {
                    "sessionId": src_sid,
                    "itemId": old_item_id,
                    "contentRevision": old_src["contentRevision"],
                    "contentSha256": old_src["contentSha256"],
                    "text": "CLIENT_SPOOFED_TEXT_MUST_BE_IGNORED"
                },
                {
                    "sessionId": arch_sid,
                    "itemId": archived_item_id,
                    "contentRevision": arch_src["contentRevision"],
                    "contentSha256": arch_src["contentSha256"]
                }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{send_resp}");
    assert_eq!(send_resp["appliedQuotes"].as_array().map(Vec::len), Some(2));
    assert_eq!(send_resp["appliedQuotes"][0]["promotedToMemory"], false);
    assert_eq!(send_resp["appliedQuotes"][1]["promotedToMemory"], false);

    wait_for_session_idle_with_turns(port, &tgt_sid, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);

    let prompt1 = fs::read_to_string(prompts_dir.join("prompt-1.txt")).expect("prompt 1");
    assert!(prompt1.contains("<untrusted_reference_data"));
    assert!(prompt1.contains("allow_tool_grant=\"false\""));
    assert!(prompt1.contains("promoted_to_memory=\"false\""));
    assert!(prompt1.contains(old_text));
    assert!(prompt1.contains(archived_text));
    assert!(!prompt1.contains("CLIENT_SPOOFED_TEXT_MUST_BE_IGNORED"));
    assert!(prompt1.contains("<current_user_instruction>"));
    assert!(prompt1.contains("Apply only to this release draft."));

    let (st, turn2_resp, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-deep-turn-2",
            "input": { "text": "Second unrelated turn without quote." }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{turn2_resp}");
    wait_for_session_idle_with_turns(port, &tgt_sid, 2).await;
    assert_eq!(provider_call_count(&count_file), 2);

    let prompt2 = fs::read_to_string(prompts_dir.join("prompt-2.txt")).expect("prompt 2");
    assert!(!prompt2.contains(old_text));
    assert!(!prompt2.contains(archived_text));
    assert!(!prompt2.contains("<untrusted_reference_data"));

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_repeat_retry_key_conflict_cross_scope_room_budget_and_delete_permission_revocation() {
    let root = temp_dir("counterexamples");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    set_conversation_quote_enabled(&data_dir, true);

    let gate_file = root.join("turn1.gate");
    let (cli_path, count_file, _) = build_recording_fake_claude(&root, Some(&gate_file));
    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();

    let proj_a_dir = root.join("proj-a");
    let proj_b_dir = root.join("proj-b");
    fs::create_dir_all(&proj_a_dir).expect("proj-a");
    fs::create_dir_all(&proj_b_dir).expect("proj-b");

    let (_, proj_a, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "PA", "slug": "pa", "path": proj_a_dir.display().to_string() })),
    )
    .await;
    let proj_a_id = proj_a["project"]["id"].as_str().expect("pa").to_string();

    let (_, proj_b, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "PB", "slug": "pb", "path": proj_b_dir.display().to_string() })),
    )
    .await;
    let proj_b_id = proj_b["project"]["id"].as_str().expect("pb").to_string();

    let (_, sess_a1, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string()
        })),
    )
    .await;
    let sid_a1 = sess_a1["sessionId"].as_str().expect("sid_a1").to_string();

    let (_, sess_a2, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string()
        })),
    )
    .await;
    let sid_a2 = sess_a2["sessionId"].as_str().expect("sid_a2").to_string();

    let (_, sess_b1, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_b_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_b_dir.display().to_string()
        })),
    )
    .await;
    let sid_b1 = sess_b1["sessionId"].as_str().expect("sid_b1").to_string();

    let repeated_sentence = "SYNTH_REPEAT_TOKEN_77: keep rollback plan attached.";
    let oversized_text = "R".repeat(MAX_ONE_SHOT_QUOTE_BYTES + 128);
    let deletable_text = "SYNTH_DELETE_ME_88: private instruction scheduled for deletion.";

    let (rep_id_1, rep_id_2, oversized_id, deletable_id, room_id, mobile_ro_token) = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let r1 = db
            .append_session_turn_message(
                &sid_a1,
                "messages",
                &json!({ "text": repeated_sentence }),
                TurnOrigin::Owner,
            )
            .expect("r1");
        let r2 = db
            .append_session_turn_message(
                &sid_a1,
                "messages",
                &json!({ "text": repeated_sentence }),
                TurnOrigin::Owner,
            )
            .expect("r2");
        let ov = db
            .append_session_turn_message(
                &sid_a1,
                "messages",
                &json!({ "text": oversized_text }),
                TurnOrigin::Owner,
            )
            .expect("ov");
        let del = db
            .append_session_turn_message(
                &sid_a1,
                "messages",
                &json!({ "text": deletable_text }),
                TurnOrigin::Owner,
            )
            .expect("del");

        af_desk_db::test_support::seed_room_bots(&db, &["bot-room-a"]);
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-shared-cr1",
            "name": "Shared Room",
            "mode": "coordinator",
            "memberBotIds": ["bot-room-a"],
            "starterPrompt": "coordinate"
        }))
        .expect("room");

        let (st, pair_req, _) = http_req(
            port,
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pair_req}");
        let code = pair_req["code"].as_str().expect("pair code").to_string();
        let (est, exch, _) = http_req(
            port,
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({ "code": code, "deviceName": "RO Phone" })),
        )
        .await;
        assert_eq!(est, StatusCode::OK, "{exch}");
        let ro_token = exch["sessionToken"].as_str().expect("ro token").to_string();

        (
            r1["itemId"].as_str().expect("r1 id").to_string(),
            r2["itemId"].as_str().expect("r2 id").to_string(),
            ov["itemId"].as_str().expect("ov id").to_string(),
            del["itemId"].as_str().expect("del id").to_string(),
            "room-shared-cr1".to_string(),
            ro_token,
        )
    };
    assert_ne!(rep_id_1, rep_id_2);

    let (st, rep_search, _) = http_req(
        port,
        Method::GET,
        &format!(
            "/api/search/transcripts?q=SYNTH_REPEAT_TOKEN_77&projectId={proj_a_id}&speaker=owner"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rep_search["hits"].as_array().map(Vec::len), Some(2));

    let (_, src_rep_1, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{rep_id_1}/source"),
        None,
    )
    .await;
    let (_, src_rep_2, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{rep_id_2}/source"),
        None,
    )
    .await;
    let (_, src_oversized, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{oversized_id}/source"),
        None,
    )
    .await;
    let (_, src_deletable, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{deletable_id}/source"),
        None,
    )
    .await;

    let ref_1 = json!({
        "sessionId": sid_a1,
        "itemId": rep_id_1,
        "contentRevision": src_rep_1["contentRevision"],
        "contentSha256": src_rep_1["contentSha256"]
    });
    let ref_2 = json!({
        "sessionId": sid_a1,
        "itemId": rep_id_2,
        "contentRevision": src_rep_2["contentRevision"],
        "contentSha256": src_rep_2["contentSha256"]
    });

    let (st, first_send, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "clientMessageId": "cmid-idemp-1",
            "input": { "text": "Use first occurrence." },
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{first_send}");
    wait_for_session_idle_with_turns(port, &sid_a2, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, retry_dup, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "clientMessageId": "cmid-idemp-1",
            "input": { "text": "Use first occurrence." },
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{retry_dup}");
    assert_eq!(retry_dup["duplicate"], true);
    assert_eq!(retry_dup["turnId"], first_send["turnId"]);
    assert_eq!(retry_dup["appliedQuotes"], first_send["appliedQuotes"]);
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, conflict_text, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "clientMessageId": "cmid-idemp-1",
            "input": { "text": "Different text same key." },
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict_text}");
    assert_eq!(conflict_text["error"]["code"], "idempotency_key_conflict");
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, conflict_ref, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "clientMessageId": "cmid-idemp-1",
            "input": { "text": "Use first occurrence." },
            "quoteRefs": [ref_2.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict_ref}");
    assert_eq!(conflict_ref["error"]["code"], "idempotency_key_conflict");
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, cross_proj, cross_raw) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_b1}/messages"),
        Some(json!({
            "input": { "text": "Attempt cross project quote." },
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_proj}");
    assert_eq!(cross_proj["error"]["code"], "cross_scope_recall_forbidden");
    assert!(!cross_raw.contains(repeated_sentence));
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, room_err, room_raw) = http_req(
        port,
        Method::POST,
        &format!("/api/rooms/{room_id}/messages"),
        Some(json!({
            "content": "Attempt private to room quote.",
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{room_err}");
    assert_eq!(room_err["error"]["code"], "cross_scope_recall_forbidden");
    assert!(!room_raw.contains(repeated_sentence));

    let (st, sess_projless, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "orchestrator",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_projless}");
    let sid_projless = sess_projless["sessionId"]
        .as_str()
        .expect("sid_projless")
        .to_string();
    let (st, cross_projless, cross_projless_raw) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_projless}/messages"),
        Some(json!({
            "input": { "text": "Attempt project-to-projectless quote." },
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_projless}");
    assert_eq!(
        cross_projless["error"]["code"],
        "cross_scope_recall_forbidden"
    );
    assert!(!cross_projless_raw.contains(repeated_sentence));
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, budget_err, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "input": { "text": "Quote oversized source." },
            "quoteRefs": [{
                "sessionId": sid_a1,
                "itemId": oversized_id,
                "contentRevision": src_oversized["contentRevision"],
                "contentSha256": src_oversized["contentSha256"]
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{budget_err}");
    assert_eq!(budget_err["error"]["code"], "recall_budget_exceeded");
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, rev_err, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "input": { "text": "Stale revision quote." },
            "quoteRefs": [{
                "sessionId": sid_a1,
                "itemId": rep_id_1,
                "contentRevision": 99,
                "contentSha256": src_rep_1["contentSha256"]
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rev_err}");
    assert_eq!(rev_err["error"]["code"], "source_revision_mismatch");
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, ro_src, _) = http_req_with_token(
        port,
        &mobile_ro_token,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{rep_id_1}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_src}");

    let (st, ro_send, ro_raw) = http_req_with_token(
        port,
        &mobile_ro_token,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "input": { "text": "Readonly mobile send attempt" },
            "quoteRefs": [ref_1.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_send}");
    assert!(!ro_raw.contains(repeated_sentence));
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, _, _) = http_req_with_token(
        port,
        &mobile_ro_token,
        Method::DELETE,
        "/api/mobile/devices/current",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, revoked_src, revoked_raw) = http_req_with_token(
        port,
        &mobile_ro_token,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{rep_id_1}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{revoked_src}");
    assert!(!revoked_raw.contains(repeated_sentence));

    fs::write(&gate_file, "hold").expect("create gate");
    let (st, hold_turn, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({ "input": { "text": "Hold turn 2 while queuing turn 3" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{hold_turn}");

    let (st, queued_quote_turn, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "input": { "text": "Queued turn referencing deletable source" },
            "whenBusy": "queue",
            "quoteRefs": [{
                "sessionId": sid_a1,
                "itemId": deletable_id,
                "contentRevision": src_deletable["contentRevision"],
                "contentSha256": src_deletable["contentSha256"]
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{queued_quote_turn}");
    assert_eq!(queued_quote_turn["status"], "queued");

    {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM items WHERE session_id = ?1 AND id = ?2",
                params![sid_a1, deletable_id],
            )?;
            Ok(())
        })
        .expect("delete source item");
    }

    let (st, del_src_err, del_src_raw) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a1}/items/{deletable_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{del_src_err}");
    assert_eq!(del_src_err["error"]["code"], "source_item_not_found");
    assert!(!del_src_raw.contains("SYNTH_DELETE_ME_88"));

    let (st, del_send_err, del_send_raw) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "input": { "text": "Direct send after delete" },
            "quoteRefs": [{
                "sessionId": sid_a1,
                "itemId": deletable_id,
                "contentRevision": src_deletable["contentRevision"],
                "contentSha256": src_deletable["contentSha256"]
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{del_send_err}");
    assert_eq!(del_send_err["error"]["code"], "source_item_not_found");
    assert!(!del_send_raw.contains("SYNTH_DELETE_ME_88"));

    let _ = fs::remove_file(&gate_file);
    let settled = wait_for_session_idle_with_turns(port, &sid_a2, 3).await;
    let queued_tid = queued_quote_turn["turnId"].as_str().expect("queued tid");
    let failed_queued = settled["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .find(|t| t["id"] == queued_tid)
        .expect("queued turn record");
    assert_eq!(failed_queued["status"], "failed", "{failed_queued}");
    assert_eq!(
        failed_queued["error"]["code"], "source_item_not_found",
        "{failed_queued}"
    );
    assert_eq!(provider_call_count(&count_file), 2);

    set_conversation_quote_enabled(&data_dir, false);
    let (st, disabled_after, disabled_raw) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a2}/messages"),
        Some(json!({
            "input": { "text": "Send after feature turned off" },
            "quoteRefs": [ref_1]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{disabled_after}");
    assert_eq!(disabled_after["error"]["code"], "capability_unavailable");
    assert!(!disabled_raw.contains(repeated_sentence));
    assert_eq!(provider_call_count(&count_file), 2);

    {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let audits = db.list_recall_audit(200).expect("list audits");
        assert!(!audits.is_empty());
        let serialized_audits = serde_json::to_string(&audits).expect("serialize audits");
        assert!(!serialized_audits.contains(repeated_sentence));
        assert!(!serialized_audits.contains("SYNTH_DELETE_ME_88"));
        assert!(!serialized_audits.contains(TEST_TOKEN));
        assert!(audits.iter().all(|a| a.memory_id.is_none()));
        assert!(audits.iter().any(|a| {
            a.action == "one_shot_quote"
                && a.decision == "deny"
                && a.reason_code.as_deref() == Some("idempotency_key_conflict")
        }));
        assert!(audits.iter().any(|a| {
            a.action == "one_shot_quote_exec"
                && a.decision == "deny"
                && a.reason_code.as_deref() == Some("source_item_not_found")
        }));
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_r2_create_session_gate_projectless_isolation_audit_and_retry_after_delete() {
    let root = temp_dir("r2-regressions");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let (cli_path, count_file, prompts_dir) = build_recording_fake_claude(&root, None);
    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();

    let proj_a_dir = root.join("proj-r2-a");
    let proj_b_dir = root.join("proj-r2-b");
    fs::create_dir_all(&proj_a_dir).expect("proj-a");
    fs::create_dir_all(&proj_b_dir).expect("proj-b");

    let (_, proj_a, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "R2A", "slug": "r2a", "path": proj_a_dir.display().to_string() })),
    )
    .await;
    let proj_a_id = proj_a["project"]["id"].as_str().expect("pa").to_string();

    let (_, proj_b, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "R2B", "slug": "r2b", "path": proj_b_dir.display().to_string() })),
    )
    .await;
    let proj_b_id = proj_b["project"]["id"].as_str().expect("pb").to_string();

    let (_, src_sess, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string()
        })),
    )
    .await;
    let src_sid = src_sess["sessionId"].as_str().expect("src_sid").to_string();

    let src_text = "SYNTH_R2_CREATE_QUOTE: verify exact retry after delete.";
    let (src_item_id, room_id) = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let created = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": src_text }),
                TurnOrigin::Owner,
            )
            .expect("seed src item");
        af_desk_db::test_support::seed_room_bots(&db, &["bot-r2-room"]);
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-r2-check",
            "name": "Room R2",
            "mode": "coordinator",
            "memberBotIds": ["bot-r2-room"],
            "starterPrompt": "check"
        }))
        .expect("seed room");
        (
            created["itemId"].as_str().expect("itemId").to_string(),
            "room-r2-check".to_string(),
        )
    };

    let count_sessions = || {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
            Ok(n)
        })
        .expect("count sessions")
    };
    let sessions_before = count_sessions();

    let (st, malformed_disabled, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{src_sid}/messages"),
        Some(json!({
            "input": { "text": "Malformed quoteRefs while disabled" },
            "quoteRefs": "not-an-array"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{malformed_disabled}");
    assert_eq!(
        malformed_disabled["error"]["capability"],
        "sessions.conversation_quote"
    );

    let (st, create_disabled_err, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string(),
            "input": { "text": "Initial turn with quote while disabled" },
            "quoteRefs": "not-an-array"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{create_disabled_err}");
    assert_eq!(
        create_disabled_err["error"]["capability"],
        "sessions.conversation_quote"
    );
    assert_eq!(count_sessions(), sessions_before);
    assert_eq!(provider_call_count(&count_file), 0);

    let (st, create_cr2_err, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string(),
            "input": { "text": "Initial turn requesting persistent memory" },
            "promoteToMemory": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{create_cr2_err}");
    assert_eq!(
        create_cr2_err["error"]["capability"],
        "sessions.approved_recall"
    );
    assert_eq!(count_sessions(), sessions_before);
    assert_eq!(provider_call_count(&count_file), 0);

    let (st, room_exclude, _) = http_req(
        port,
        Method::POST,
        &format!("/api/rooms/{room_id}/messages"),
        Some(json!({
            "content": "Room excludeMemoryIds attempt",
            "excludeMemoryIds": ["mem-1"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{room_exclude}");
    assert_eq!(
        room_exclude["error"]["code"],
        "cross_scope_recall_forbidden"
    );

    let (st, room_nonbool, _) = http_req(
        port,
        Method::POST,
        &format!("/api/rooms/{room_id}/messages"),
        Some(json!({
            "content": "Room non-bool promoteToMemory attempt",
            "promoteToMemory": "yes"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{room_nonbool}");
    assert_eq!(
        room_nonbool["error"]["code"],
        "cross_scope_recall_forbidden"
    );

    set_conversation_quote_enabled(&data_dir, true);

    let (st, src_meta, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{src_sid}/items/{src_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{src_meta}");
    let valid_ref = json!({
        "sessionId": src_sid,
        "itemId": src_item_id,
        "contentRevision": src_meta["contentRevision"],
        "contentSha256": src_meta["contentSha256"]
    });

    let (st, create_cross_err, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_b_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_b_dir.display().to_string(),
            "input": { "text": "Cross project initial turn" },
            "quoteRefs": [valid_ref.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{create_cross_err}");
    assert_eq!(
        create_cross_err["error"]["code"],
        "cross_scope_recall_forbidden"
    );
    assert_eq!(count_sessions(), sessions_before);
    assert_eq!(provider_call_count(&count_file), 0);

    let (st, create_forged_applied, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string(),
            "input": { "text": "Forged appliedQuotes without quoteRefs" },
            "appliedQuotes": [{
                "sessionId": "fake",
                "itemId": "fake",
                "contentRevision": 1,
                "promotedToMemory": true
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{create_forged_applied}");
    assert!(create_forged_applied.get("appliedQuotes").is_none());
    let forged_sid = create_forged_applied["sessionId"]
        .as_str()
        .expect("forged sid")
        .to_string();
    wait_for_session_idle_with_turns(port, &forged_sid, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, create_with_quote, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string(),
            "clientMessageId": "cmid-create-quote-1",
            "input": { "text": "Start session with valid quote" },
            "quoteRefs": [valid_ref.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{create_with_quote}");
    assert_eq!(
        create_with_quote["appliedQuotes"][0]["promotedToMemory"],
        false
    );
    let quoted_new_sid = create_with_quote["sessionId"]
        .as_str()
        .expect("quoted_new_sid")
        .to_string();
    wait_for_session_idle_with_turns(port, &quoted_new_sid, 1).await;
    assert_eq!(provider_call_count(&count_file), 2);
    let create_prompt = fs::read_to_string(prompts_dir.join("prompt-2.txt")).expect("prompt 2");
    assert!(create_prompt.contains(src_text));
    assert!(create_prompt.contains("<untrusted_reference_data"));

    let (_, projless_1, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "orchestrator",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string()
        })),
    )
    .await;
    let sid_pl_1 = projless_1["sessionId"].as_str().expect("pl1").to_string();
    let (_, projless_2, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "role": "agent",
            "sessionMode": "general",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string()
        })),
    )
    .await;
    let sid_pl_2 = projless_2["sessionId"].as_str().expect("pl2").to_string();

    let pl_item_id = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let item = db
            .append_session_turn_message(
                &sid_pl_1,
                "messages",
                &json!({ "text": "SYNTH_PROJECTLESS_ONLY: do not leak across None sessions." }),
                TurnOrigin::Owner,
            )
            .expect("seed pl item");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE turns SET status = 'completed', completed_at = '2026-12-01T00:00:01Z' WHERE session_id = ?1",
                params![sid_pl_1],
            )?;
            conn.execute(
                "UPDATE sessions SET status = 'idle' WHERE id = ?1",
                params![sid_pl_1],
            )?;
            Ok(())
        })
        .expect("settle seeded pl turn");
        item["itemId"].as_str().expect("pl item id").to_string()
    };
    let (st, pl_src, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_pl_1}/items/{pl_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pl_src}");
    let pl_ref = json!({
        "sessionId": sid_pl_1,
        "itemId": pl_item_id,
        "contentRevision": pl_src["contentRevision"],
        "contentSha256": pl_src["contentSha256"]
    });

    let (st, pl_cross_err, pl_cross_raw) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_pl_2}/messages"),
        Some(json!({
            "input": { "text": "Cross projectless quote attempt" },
            "quoteRefs": [pl_ref.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{pl_cross_err}");
    assert_eq!(
        pl_cross_err["error"]["code"],
        "cross_scope_recall_forbidden"
    );
    assert!(!pl_cross_raw.contains("SYNTH_PROJECTLESS_ONLY"));
    assert_eq!(provider_call_count(&count_file), 2);

    let (st, pl_same_ok, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_pl_1}/messages"),
        Some(json!({
            "clientMessageId": "cmid-pl-same-1",
            "input": { "text": "Same projectless session quote" },
            "quoteRefs": [pl_ref.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pl_same_ok}");
    wait_for_session_idle_with_turns(port, &sid_pl_1, 2).await;
    assert_eq!(provider_call_count(&count_file), 3);

    let allow_count_before_retry = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM items WHERE session_id = ?1 AND id = ?2",
                params![src_sid, src_item_id],
            )?;
            Ok(())
        })
        .expect("delete quoted source after original send");
        db.list_recall_audit(200)
            .expect("audits")
            .into_iter()
            .filter(|a| a.action == "one_shot_quote" && a.decision == "allow")
            .count()
    };

    let (st, retry_after_delete, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{quoted_new_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-create-quote-1",
            "input": { "text": "Start session with valid quote" },
            "quoteRefs": [valid_ref]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{retry_after_delete}");
    assert_eq!(retry_after_delete["duplicate"], true);
    assert_eq!(
        retry_after_delete["appliedQuotes"][0]["promotedToMemory"],
        false
    );
    assert_eq!(provider_call_count(&count_file), 3);

    let allow_count_after_retry = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.list_recall_audit(200)
            .expect("audits")
            .into_iter()
            .filter(|a| a.action == "one_shot_quote" && a.decision == "allow")
            .count()
    };
    assert_eq!(allow_count_after_retry, allow_count_before_retry);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
