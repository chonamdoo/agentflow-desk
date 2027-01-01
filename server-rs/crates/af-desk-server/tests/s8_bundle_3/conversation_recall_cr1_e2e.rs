#![forbid(unsafe_code)]

#[cfg(unix)]
use super::af_board;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::conversation_recall::MAX_ONE_SHOT_QUOTE_BYTES;
use af_desk_db::rusqlite::params;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DeskDb, ProjectionReader};
use af_desk_server::agent_instructions::RESPONSE_STYLE_SECTION_HEADER;
use af_desk_server::config::{Config, HostMode};
#[cfg(unix)]
use af_desk_server::server::spawn_server;
use af_desk_server::server::{RunningServer, spawn_server_without_af_projector};
use af_desk_server::work_items::OPEN_WORK_ITEMS_HEADER;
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

fn finish_seeded_turns(db: &DeskDb) {
    db.with_conn(|conn| {
        conn.execute("UPDATE turns SET status = 'completed'", [])?;
        Ok(())
    })
    .expect("finish seeded turns");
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
    spawn_test_server_on_port(root, 0, fake_cli).await
}

async fn spawn_test_server_on_port(
    root: &Path,
    port: u16,
    fake_cli: Option<PathBuf>,
) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        attach_port: Some(0),
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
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
    let server = spawn_server_without_af_projector(cfg, None)
        .await
        .expect("spawn server");
    server.set_test_provider_bin(fake_cli);
    server
}

fn write_scoped_mobile_devices(
    data_dir: &Path,
    port: u16,
    devices: &[(&str, &str, &str, &[&str])],
) {
    use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
    use sha2::{Digest, Sha256};

    let expires_at =
        (Utc::now() + ChronoDuration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
    let mut records = Vec::with_capacity(devices.len());
    for (id, raw_token, scope, project_ids) in devices {
        let digest = Sha256::digest(raw_token.as_bytes());
        let mut hash_hex = String::with_capacity(64);
        for b in digest {
            hash_hex.push_str(&format!("{b:02x}"));
        }
        records.push(json!({
            "id": id,
            "tokenHash": hash_hex,
            "label": id,
            "scope": scope,
            "boundHost": format!("127.0.0.1:{port}"),
            "expiresAt": expires_at,
            "projectIds": project_ids
        }));
    }
    fs::write(
        data_dir.join("remote-access.json"),
        serde_json::to_vec(&json!({ "devices": records })).expect("serialize remote-access"),
    )
    .expect("write remote-access");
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

async fn http_get_with_raw_authorization(
    port: u16,
    authorization: Vec<u8>,
    path: &str,
) -> (StatusCode, Value) {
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
    let req = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header(
            "authorization",
            http::HeaderValue::from_bytes(&authorization).expect("header value"),
        )
        .body(Full::new(bytes::Bytes::new()))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         set -eu\n\
         echo call >> \"{}\"\n\
         n=$(wc -l < \"{}\" | tr -d ' ')\n\
         printf '%s\\n' \"$@\" > \"{}/prompt-$n.txt\"\n\
         case \" $* \" in\n\
           *\" --input-format stream-json \"*)\n\
             IFS= read -r frame\n\
             printf '%s\\n' \"$frame\" >> \"{}/prompt-$n.txt\"\n\
             ;;\n\
         esac\n\
         {}\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fake-resume-cr1\"}}\\n'\n\
         printf '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"ok-$n\"}}]}}}}\\n'\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}}\\n'\n",
        count_file.display(),
        count_file.display(),
        prompts_dir.display(),
        prompts_dir.display(),
        gate_snippet
    );
    write_fake_cli(&cli_path, &script);
    (cli_path, count_file, prompts_dir)
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_default_fail_closed_and_cr2_explicit_opt_in() {
    let root = temp_dir("fail-closed");
    let (cli_path, count_file, _) = build_recording_fake_claude(&root, None);
    let server = spawn_test_server(&root, Some(cli_path.clone())).await;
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

    let settings_path = root.join("data").join("settings.json");
    let mut settings: Value =
        serde_json::from_str(&fs::read_to_string(&settings_path).expect("read settings"))
            .expect("parse settings");
    settings["sessions"]["approvedRecall"] = json!(false);
    fs::write(
        &settings_path,
        serde_json::to_string_pretty(&settings).expect("encode settings"),
    )
    .expect("write settings");
    let (st, snap_cr2, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap_cr2["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    for (method, path) in [
        (Method::GET, "/api/recall/memories".to_string()),
        (Method::POST, "/api/recall/memories".to_string()),
        (Method::GET, "/api/recall/memories/mem-001".to_string()),
        (
            Method::POST,
            "/api/recall/memories/mem-001/revoke".to_string(),
        ),
    ] {
        let (st, err, _) = http_req(port, method.clone(), &path, Some(json!({}))).await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{method} {path} {err}");
        assert_eq!(err["error"]["capability"], "sessions.approved_recall");
    }
    let (st, err_exclude_on, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "input": { "text": "Attempt excludeMemoryIds with setting on" },
            "excludeMemoryIds": ["mem-001"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_exclude_on}");
    assert_eq!(
        err_exclude_on["error"]["capability"],
        "sessions.approved_recall"
    );
    assert_eq!(provider_call_count(&count_file), 1);
    let db_path = root.join("data").join("agentflow.db");
    let conn = af_desk_db::rusqlite::Connection::open(&db_path).expect("open db");
    let cr2_rows: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM approved_recall_memories) + (SELECT COUNT(*) FROM approved_recall_injections)",
            [],
            |r| r.get(0),
        )
        .expect("count cr2 rows");
    assert_eq!(cr2_rows, 0);
    drop(conn);

    settings["sessions"]["approvedRecall"] = json!(true);
    fs::write(&settings_path, settings.to_string()).expect("enable approved recall");
    let (st, source, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid}/items/{item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{source}");
    let approval = json!({
        "sessionId": sid,
        "itemId": item_id,
        "contentRevision": source["contentRevision"],
        "contentSha256": source["contentSha256"]
    });
    let (st, approved, _) = http_req(
        port,
        Method::POST,
        "/api/recall/memories",
        Some(approval.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{approved}");
    let id = approved["memory"]["memoryId"].as_str().expect("memory id");
    let list = format!("/api/recall/memories?projectId={proj_id}");
    let revoke = format!("/api/recall/memories/{id}/revoke");
    server.shutdown().await;
    let device = "cds_recall_std_0123456789abcdef0123456789";
    let readonly = "cds_recall_ro_0123456789abcdef0123456789";
    write_scoped_mobile_devices(
        &root.join("data"),
        port,
        &[
            ("reader", readonly, "mobile:readonly", &[proj_id.as_str()]),
            ("writer", device, "mobile:standard", &[proj_id.as_str()]),
        ],
    );
    let server = spawn_test_server_on_port(&root, port, Some(cli_path)).await;
    let (st, _, _) = http_req_with_token(
        port,
        readonly,
        Method::POST,
        "/api/recall/memories",
        Some(approval),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _, _) =
        http_req_with_token(port, readonly, Method::POST, &revoke, Some(json!({}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, available, raw) = http_req(port, Method::GET, &list, None).await;
    assert_eq!(st, StatusCode::OK, "{available}");
    assert_eq!(available["nextSession"]["memoryIds"], json!([id]));
    assert!(!raw.contains("Synthetic owner note alpha-default"));
    let (st, revoked, _) =
        http_req_with_token(port, device, Method::POST, &revoke, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["alreadyRevoked"], false);
    let (st, remaining, raw) = http_req(port, Method::GET, &list, None).await;
    assert_eq!(st, StatusCode::OK, "{remaining}");
    assert_eq!(remaining["nextSession"]["memoryIds"], json!([]));
    assert!(!raw.contains("Synthetic owner note alpha-default"));
    assert_eq!(provider_call_count(&count_file), 1);
    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn settings_api_toggles_conversation_quote_and_approved_recall_end_to_end() {
    let root = temp_dir("settings-api-o03-o04");
    let (cli_path, count_file, prompts_dir) = build_recording_fake_claude(&root, None);
    let server = spawn_test_server(&root, Some(cli_path.clone())).await;
    let port = server.port();

    let (st, snap0, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap0["capabilities"]["items"]["sessions.conversation_quote"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        snap0["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let (st, bad_quote, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "conversationQuote": "true" } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_quote}");
    assert_eq!(bad_quote["error"]["code"], "invalid_settings_patch");

    let (st, bad_recall, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "approvedRecall": 1 } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_recall}");
    assert_eq!(bad_recall["error"]["code"], "invalid_settings_patch");

    let proj_dir = root.join("proj-o03-o04");
    fs::create_dir_all(&proj_dir).expect("proj dir");
    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "OptIn", "slug": "opt-in", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let proj_id = proj["project"]["id"].as_str().expect("proj id").to_string();

    server.shutdown().await;
    let device_tok = "cds_optin_std_0123456789abcdef0123456789";
    let readonly_tok = "cds_optin_ro_0123456789abcdef0123456789";
    write_scoped_mobile_devices(
        &root.join("data"),
        port,
        &[
            ("ro", readonly_tok, "mobile:readonly", &[proj_id.as_str()]),
            ("std", device_tok, "mobile:standard", &[proj_id.as_str()]),
        ],
    );
    let server = spawn_test_server_on_port(&root, port, Some(cli_path)).await;

    for (tok, expected_code) in [(readonly_tok, "forbidden"), (device_tok, "owner_required")] {
        for patch in [
            json!({ "sessions": { "conversationQuote": true } }),
            json!({ "sessions": { "approvedRecall": true } }),
        ] {
            let (st, err, _) =
                http_req_with_token(port, tok, Method::PATCH, "/api/settings", Some(patch)).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{err}");
            assert_eq!(err["error"]["code"], expected_code);
        }
    }

    let (st, sess_a, _) = http_req(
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
    assert_eq!(st, StatusCode::CREATED, "{sess_a}");
    let sid_a = sess_a["sessionId"].as_str().expect("sid_a").to_string();
    let sentinel = "O03_O04_SETTINGS_SENTINEL_991";

    let (st, msg1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({ "input": { "text": sentinel } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{msg1}");
    let item_id = msg1["itemId"].as_str().expect("itemId").to_string();
    wait_for_session_idle_with_turns(port, &sid_a, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, err_src, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/items/{item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_src}");
    assert_eq!(
        err_src["error"]["capability"],
        "sessions.conversation_quote"
    );
    let (st, err_search, _) = http_req(
        port,
        Method::GET,
        &format!("/api/search/transcripts?q={sentinel}&speaker=owner"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_search}");
    let (st, err_quote, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({
            "input": { "text": "blocked quote" },
            "quoteRefs": [{
                "sessionId": sid_a,
                "itemId": item_id,
                "contentRevision": 1,
                "contentSha256": "a".repeat(64)
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_quote}");
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, saved_on, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "conversationQuote": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved_on}");
    assert_eq!(saved_on["sessions"]["conversationQuote"], json!(true));
    let (st, snap_q_on, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap_q_on["capabilities"]["items"]["sessions.conversation_quote"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap_q_on["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let (st, src, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/items/{item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{src}");
    let content_rev = src["contentRevision"].clone();
    let content_sha = src["contentSha256"].clone();

    let (st, search, _) = http_req(
        port,
        Method::GET,
        &format!("/api/search/transcripts?q={sentinel}&projectId={proj_id}&speaker=owner"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{search}");
    assert_eq!(
        search["hits"]
            .as_array()
            .map(|h| h.iter().any(|x| x["itemId"] == item_id)),
        Some(true),
        "{search}"
    );

    let (st, msg2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({
            "input": { "text": "deliver quote once" },
            "quoteRefs": [{
                "sessionId": sid_a,
                "itemId": item_id,
                "contentRevision": content_rev,
                "contentSha256": content_sha
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    wait_for_session_idle_with_turns(port, &sid_a, 2).await;
    assert_eq!(provider_call_count(&count_file), 2);
    let prompt2 = fs::read_to_string(prompts_dir.join("prompt-2.txt")).expect("prompt-2");
    assert_eq!(prompt2.matches(sentinel).count(), 1, "{prompt2}");

    let (st, msg3, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({ "input": { "text": "plain follow up" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{msg3}");
    wait_for_session_idle_with_turns(port, &sid_a, 3).await;
    assert_eq!(provider_call_count(&count_file), 3);
    let prompt3 = fs::read_to_string(prompts_dir.join("prompt-3.txt")).expect("prompt-3");
    assert!(prompt3.contains("plain follow up"), "{prompt3}");
    assert!(!prompt3.contains(sentinel), "{prompt3}");

    let (st, saved_off, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "conversationQuote": false } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved_off}");
    assert_eq!(saved_off["sessions"]["conversationQuote"], json!(false));

    let (st, err_src2, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{sid_a}/items/{item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_src2}");
    let (st, err_search2, _) = http_req(
        port,
        Method::GET,
        &format!("/api/search/transcripts?q={sentinel}&speaker=owner"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_search2}");
    let (st, err_quote2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({
            "input": { "text": "blocked quote after off" },
            "quoteRefs": [{
                "sessionId": sid_a,
                "itemId": item_id,
                "contentRevision": content_rev,
                "contentSha256": content_sha
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_quote2}");

    let (st, normal_after_off, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/messages"),
        Some(json!({ "input": { "text": "normal message still allowed" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{normal_after_off}");
    wait_for_session_idle_with_turns(port, &sid_a, 4).await;
    assert_eq!(provider_call_count(&count_file), 4);

    let (st, err_recall_off, _) =
        http_req(port, Method::POST, "/api/recall/memories", Some(json!({}))).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_recall_off}");
    assert_eq!(
        err_recall_off["error"]["capability"],
        "sessions.approved_recall"
    );

    let (st, recall_on, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "approvedRecall": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{recall_on}");
    assert_eq!(recall_on["sessions"]["approvedRecall"], json!(true));
    let (st, snap_r_on, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap_r_on["capabilities"]["items"]["sessions.conversation_quote"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        snap_r_on["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "available" })
    );

    let (st, approved, _) = http_req(
        port,
        Method::POST,
        "/api/recall/memories",
        Some(json!({
            "sessionId": sid_a,
            "itemId": item_id,
            "contentRevision": content_rev,
            "contentSha256": content_sha
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{approved}");
    let memory_id = approved["memory"]["memoryId"]
        .as_str()
        .expect("memoryId")
        .to_string();

    let (st, listed, raw_listed) = http_req(
        port,
        Method::GET,
        &format!("/api/recall/memories?projectId={proj_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(listed["nextSession"]["memoryIds"], json!([memory_id]));
    assert!(!raw_listed.contains(sentinel));

    let (st, sess_b, _) = http_req(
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
    assert_eq!(st, StatusCode::CREATED, "{sess_b}");
    let sid_b = sess_b["sessionId"].as_str().expect("sid_b").to_string();
    let (st, msg5, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_b}/messages"),
        Some(json!({ "input": { "text": "first turn in session b" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{msg5}");
    wait_for_session_idle_with_turns(port, &sid_b, 1).await;
    assert_eq!(provider_call_count(&count_file), 5);
    let prompt5 = fs::read_to_string(prompts_dir.join("prompt-5.txt")).expect("prompt-5");
    assert_eq!(prompt5.matches(sentinel).count(), 1, "{prompt5}");

    let (st, revoked, _) = http_req(
        port,
        Method::POST,
        &format!("/api/recall/memories/{memory_id}/revoke"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["alreadyRevoked"], false);

    let (st, sess_c, _) = http_req(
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
    assert_eq!(st, StatusCode::CREATED, "{sess_c}");
    let sid_c = sess_c["sessionId"].as_str().expect("sid_c").to_string();
    let (st, msg6, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_c}/messages"),
        Some(json!({ "input": { "text": "first turn after revoke" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{msg6}");
    wait_for_session_idle_with_turns(port, &sid_c, 1).await;
    assert_eq!(provider_call_count(&count_file), 6);
    let prompt6 = fs::read_to_string(prompts_dir.join("prompt-6.txt")).expect("prompt-6");
    assert!(prompt6.contains("first turn after revoke"), "{prompt6}");
    assert!(!prompt6.contains(sentinel), "{prompt6}");

    let (st, recall_off, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "approvedRecall": false } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{recall_off}");
    assert_eq!(recall_off["sessions"]["approvedRecall"], json!(false));
    let (st, snap_closed, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap_closed["capabilities"]["items"]["sessions.approved_recall"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    let (st, err_closed, _) = http_req(
        port,
        Method::GET,
        &format!("/api/recall/memories?projectId={proj_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{err_closed}");
    assert_eq!(
        err_closed["error"]["capability"],
        "sessions.approved_recall"
    );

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
                "UPDATE turns SET status = 'completed', completed_at = '2026-12-02T00:02:00Z' WHERE session_id = ?1",
                params![src_sid],
            )?;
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

    let snap_after_turn1 = wait_for_session_idle_with_turns(port, &tgt_sid, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);
    assert!(
        snap_after_turn1["session"]["resumeToken"].is_null(),
        "quoted turn must not persist provider resume_token: {snap_after_turn1}"
    );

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
    assert!(
        prompt2.contains("Second unrelated turn without quote."),
        "{prompt2}"
    );
    assert!(!prompt2.contains("--resume"));
    assert!(!prompt2.contains("fake-resume-cr1"));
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

    {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let mut hidden = af_desk_db::conversation_recall::RecallAuditEntry::new(
            "session_runner",
            "memory_recall_deliver",
            "allow",
            None,
        );
        hidden.memory_id = Some("mem-e2e-hidden-from-readonly".to_string());
        hidden.target_session_id = Some(sid_a2.clone());
        db.record_recall_audit(&hidden)
            .expect("seed approved recall audit row");
    }
    let (st, ro_audit, ro_audit_raw) = http_req_with_token(
        port,
        &mobile_ro_token,
        Method::GET,
        "/api/recall/audit?limit=200",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_audit}");
    assert!(!ro_audit_raw.contains("mem-e2e-hidden-from-readonly"));
    assert!(
        ro_audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|row| {
                row["memoryId"].is_null()
                    && !row["action"]
                        .as_str()
                        .unwrap_or_default()
                        .starts_with("memory_")
            })
    );
    let (st, _, owner_audit_raw) =
        http_req(port, Method::GET, "/api/recall/audit?limit=200", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(owner_audit_raw.contains("mem-e2e-hidden-from-readonly"));
    let mut mismatched_authorization = format!("Bearer {mobile_ro_token}").into_bytes();
    mismatched_authorization.push(0xA0);
    let (st, listed) =
        http_get_with_raw_authorization(port, mismatched_authorization.clone(), "/api/sessions")
            .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let audit_rows_before_unverified = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.list_recall_audit(1000).expect("audits").len()
    };
    let (st, unverified_audit) = http_get_with_raw_authorization(
        port,
        mismatched_authorization.clone(),
        "/api/recall/audit?limit=200",
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{unverified_audit}");
    assert_eq!(unverified_audit["error"]["code"], "unauthorized");
    assert!(unverified_audit.get("items").is_none());
    let (st, unverified_search) = http_get_with_raw_authorization(
        port,
        mismatched_authorization,
        "/api/search/transcripts?speaker=owner&q=SYNTH_REPEAT_TOKEN&limit=10",
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{unverified_search}");
    assert_eq!(unverified_search["error"]["code"], "unauthorized");
    assert!(unverified_search.get("hits").is_none());
    {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        assert_eq!(
            db.list_recall_audit(1000).expect("audits").len(),
            audit_rows_before_unverified
        );
    }
    {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM conversation_recall_audit WHERE memory_id = ?1",
                params!["mem-e2e-hidden-from-readonly"],
            )?;
            Ok(())
        })
        .expect("remove seeded approved recall audit row");
    }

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

#[cfg(unix)]
#[tokio::test]
async fn cr1_r3_resume_isolation_retry_failover_and_minor_edge_cases() {
    let root = temp_dir("r3-isolation-failover");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let cli_path = root.join("bin/fake-claude-r3.sh");
    let count_file = root.join("provider-calls.log");
    let prompts_dir = root.join("captured-prompts");
    let transient_once_flag = root.join("transient-once.flag");
    let delete_on_transient_flag = root.join("delete-on-transient.flag");
    let limit_account_file = root.join("limit-account.txt");
    let delete_on_limit_flag = root.join("delete-on-limit.flag");
    let delete_target_file = root.join("delete-target.txt");
    fs::create_dir_all(&prompts_dir).expect("prompts dir");

    let db_path = data_dir.join("agentflow.db");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         set -eu\n\
         echo call >> \"{count}\"\n\
         n=$(wc -l < \"{count}\" | tr -d ' ')\n\
         acct_id=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\n\
         printf '%s\\n' \"$acct_id\" > \"{pdir}/acct-$n.txt\"\n\
         printf '%s\\n' \"$@\" > \"{pdir}/prompt-$n.txt\"\n\
         model=\"\"\n\
         prev=\"\"\n\
         for arg in \"$@\"; do\n\
           if [ \"$prev\" = \"--model\" ]; then model=\"$arg\"; fi\n\
           prev=\"$arg\"\n\
         done\n\
         if [ -f \"{t_once}\" ]; then\n\
           rm -f \"{t_once}\"\n\
           if [ -f \"{t_del}\" ]; then\n\
             rm -f \"{t_del}\"\n\
             target_id=$(cat \"{del_file}\")\n\
             python3 -c 'import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute(\"DELETE FROM items WHERE id = ?\", (sys.argv[2],)); c.commit(); c.close()' \"{db}\" \"$target_id\"\n\
           fi\n\
           echo '503 Service Unavailable: overloaded' >&2\n\
           exit 1\n\
         fi\n\
         if [ -f \"{lim_acct}\" ] && [ \"$acct_id\" = \"$(cat \"{lim_acct}\")\" ]; then\n\
           if [ -f \"{lim_del}\" ]; then\n\
             rm -f \"{lim_del}\"\n\
             target_id=$(cat \"{del_file}\")\n\
             python3 -c 'import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute(\"DELETE FROM items WHERE id = ?\", (sys.argv[2],)); c.commit(); c.close()' \"{db}\" \"$target_id\"\n\
           fi\n\
           printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
           exit 0\n\
         fi\n\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"resume-tok-%s\"}}\\n' \"$n\"\n\
         printf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"msg_%s\",\"model\":\"%s\",\"content\":[{{\"type\":\"text\",\"text\":\"ok-%s\"}}]}}}}\\n' \"$n\" \"$model\" \"$n\"\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"ok-%s\",\"session_id\":\"resume-tok-%s\"}}\\n' \"$n\" \"$n\"\n",
        count = count_file.display(),
        pdir = prompts_dir.display(),
        t_once = transient_once_flag.display(),
        t_del = delete_on_transient_flag.display(),
        lim_acct = limit_account_file.display(),
        lim_del = delete_on_limit_flag.display(),
        del_file = delete_target_file.display(),
        db = db_path.display(),
    );
    write_fake_cli(&cli_path, &script);

    let server = spawn_test_server(&root, Some(cli_path)).await;
    server.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(15)]));
    let port = server.port();

    let (st, speaker_disabled_invalid, _) = http_req(
        port,
        Method::GET,
        "/api/search/transcripts?q=test&speaker=not_owner",
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::SERVICE_UNAVAILABLE,
        "{speaker_disabled_invalid}"
    );
    assert_eq!(
        speaker_disabled_invalid["error"]["capability"],
        "sessions.conversation_quote"
    );

    set_conversation_quote_enabled(&data_dir, true);

    let (st, speaker_enabled_invalid, _) = http_req(
        port,
        Method::GET,
        "/api/search/transcripts?q=test&speaker=not_owner",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{speaker_enabled_invalid}");
    assert_eq!(speaker_enabled_invalid["error"]["code"], "invalid_request");

    let proj_dir = root.join("proj-r3");
    fs::create_dir_all(&proj_dir).expect("proj-r3");
    let (_, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "R3", "slug": "r3", "path": proj_dir.display().to_string() })),
    )
    .await;
    let proj_id = proj["project"]["id"].as_str().expect("proj id").to_string();

    let (_, src_sess, _) = http_req(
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
    let src_sid = src_sess["sessionId"].as_str().expect("src_sid").to_string();

    let q_text_keep = "SYNTH_R3_KEEP: preserve quote across retry and downgrade.";
    let q_text_del_retry = "SYNTH_R3_DEL_RETRY: delete before auto-retry.";
    let q_text_del_limit = "SYNTH_R3_DEL_LIMIT: delete before model downgrade.";
    let q_text_alias = "SYNTH_R3_CONTENT_ALIAS: test content alias retry after delete.";

    let (keep_id, del_retry_id, del_limit_id, alias_id) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let a = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": q_text_keep }),
                TurnOrigin::Owner,
            )
            .expect("seed keep");
        let b = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": q_text_del_retry }),
                TurnOrigin::Owner,
            )
            .expect("seed del retry");
        let c = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": q_text_del_limit }),
                TurnOrigin::Owner,
            )
            .expect("seed del limit");
        let d = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": q_text_alias }),
                TurnOrigin::Owner,
            )
            .expect("seed alias");
        finish_seeded_turns(&db);
        (
            a["itemId"].as_str().expect("a").to_string(),
            b["itemId"].as_str().expect("b").to_string(),
            c["itemId"].as_str().expect("c").to_string(),
            d["itemId"].as_str().expect("d").to_string(),
        )
    };

    let fetch_ref = |iid: String| {
        let sid = src_sid.clone();
        async move {
            let (st, src, _) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/items/{iid}/source"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{src}");
            json!({
                "sessionId": sid,
                "itemId": iid,
                "contentRevision": src["contentRevision"],
                "contentSha256": src["contentSha256"]
            })
        }
    };

    let ref_keep = fetch_ref(keep_id).await;
    let ref_del_retry = fetch_ref(del_retry_id.clone()).await;
    let ref_del_limit = fetch_ref(del_limit_id.clone()).await;
    let ref_alias = fetch_ref(alias_id.clone()).await;

    let count_sessions = || {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
            Ok(n)
        })
        .expect("count sessions")
    };
    let before_no_init = count_sessions();
    let (st, no_init_err, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_dir.display().to_string(),
            "quoteRefs": [ref_keep.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{no_init_err}");
    assert_eq!(no_init_err["error"]["code"], "invalid_request");
    assert_eq!(count_sessions(), before_no_init);

    for (acct_id, label) in [
        ("acc-r3-1", "r3-primary"),
        ("acc-r3-2", "r3-backup-1"),
        ("acc-r3-3", "r3-backup-2"),
    ] {
        fs::create_dir_all(data_dir.join("profiles").join(acct_id)).expect("profile dir");
        let (st, acct_out, _) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": acct_id,
                "providerKind": "claude",
                "label": label,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{acct_id}")
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{acct_out}");
    }

    let (_, tgt_sess, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "accountId": "acc-r3-1",
            "model": "claude-opus-4-6",
            "cwd": proj_dir.display().to_string()
        })),
    )
    .await;
    let tgt_sid = tgt_sess["sessionId"].as_str().expect("tgt_sid").to_string();

    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({ "input": { "text": "Normal turn 0 establishing resume token." } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap0 = wait_for_session_idle_with_turns(port, &tgt_sid, 1).await;
    assert_eq!(snap0["session"]["resumeToken"], "resume-tok-1");
    assert_eq!(provider_call_count(&count_file), 1);

    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-quoted-1",
            "input": { "text": "Quoted turn 1 must isolate resume token." },
            "quoteRefs": [ref_keep.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap1 = wait_for_session_idle_with_turns(port, &tgt_sid, 2).await;
    assert!(snap1["session"]["resumeToken"].is_null(), "{snap1}");
    assert_eq!(provider_call_count(&count_file), 2);
    let p2 = fs::read_to_string(prompts_dir.join("prompt-2.txt")).expect("p2");
    assert!(!p2.contains("--resume"));
    assert!(!p2.contains("resume-tok-1"));
    assert!(p2.contains("Normal turn 0 establishing resume token."));
    assert!(p2.contains("ok-1"));
    assert_eq!(p2.matches("<untrusted_reference_data").count(), 1);
    assert!(p2.contains(q_text_keep));

    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({ "input": { "text": "Normal turn 2 after quoted turn." } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap2 = wait_for_session_idle_with_turns(port, &tgt_sid, 3).await;
    assert_eq!(snap2["session"]["resumeToken"], "resume-tok-3", "{snap2}");
    assert_eq!(provider_call_count(&count_file), 3);
    let p3 = fs::read_to_string(prompts_dir.join("prompt-3.txt")).expect("p3");
    assert!(!p3.contains("--resume"));
    assert!(!p3.contains("resume-tok-1"));
    assert!(!p3.contains("resume-tok-2"));
    assert!(p3.contains("Quoted turn 1 must isolate resume token."));
    assert!(p3.contains("ok-2"));
    assert!(!p3.contains("<untrusted_reference_data"));
    assert!(!p3.contains(q_text_keep));

    fs::write(&transient_once_flag, "1").expect("flag transient");
    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-retry-keep",
            "input": { "text": "Transient retry must keep quote block." },
            "quoteRefs": [ref_keep.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_retry = wait_for_session_idle_with_turns(port, &tgt_sid, 4).await;
    assert_eq!(snap_retry["turns"][3]["status"], "completed");
    assert!(snap_retry["session"]["resumeToken"].is_null());
    assert_eq!(provider_call_count(&count_file), 5);
    let p5 = fs::read_to_string(prompts_dir.join("prompt-5.txt")).expect("p5");
    assert!(p5.contains("<untrusted_reference_data"));
    assert!(p5.contains(q_text_keep));
    assert_eq!(p5.matches("<untrusted_reference_data").count(), 1);

    fs::write(&delete_target_file, &del_retry_id).expect("del target");
    fs::write(&transient_once_flag, "1").expect("flag transient del");
    fs::write(&delete_on_transient_flag, "1").expect("flag del on transient");
    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-retry-del",
            "input": { "text": "Deleted source before retry must fail closed." },
            "quoteRefs": [ref_del_retry]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_retry_del = wait_for_session_idle_with_turns(port, &tgt_sid, 5).await;
    assert_eq!(snap_retry_del["turns"][4]["status"], "failed");
    assert_eq!(
        snap_retry_del["turns"][4]["error"]["code"],
        "source_item_not_found"
    );
    assert_eq!(provider_call_count(&count_file), 6);

    let (st, _, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["acc-r3-2", "acc-r3-3"]
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    set_conversation_quote_enabled(&data_dir, true);

    fs::write(&limit_account_file, "acc-r3-1").expect("limit acc-r3-1");
    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-limit-no-auto-failover",
            "input": { "text": "Limit hit must not auto-rotate." },
            "quoteRefs": [ref_keep.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_lim = wait_for_session_idle_with_turns(port, &tgt_sid, 6).await;
    assert_eq!(snap_lim["turns"][5]["status"], "failed", "{snap_lim}");
    assert_eq!(snap_lim["session"]["accountId"], "acc-r3-1", "{snap_lim}");
    assert_eq!(provider_call_count(&count_file), 7);

    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/switch-account"),
        Some(json!({ "accountId": "acc-r3-2" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-failover-keep",
            "input": { "text": "Manual switch must keep quote block." },
            "quoteRefs": [ref_keep]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_fo = wait_for_session_idle_with_turns(port, &tgt_sid, 7).await;
    assert_eq!(snap_fo["turns"][6]["status"], "completed", "{snap_fo}");
    assert_eq!(snap_fo["session"]["accountId"], "acc-r3-2", "{snap_fo}");
    assert_eq!(provider_call_count(&count_file), 8);
    let acct8 = fs::read_to_string(prompts_dir.join("acct-8.txt")).expect("acct8");
    assert_eq!(acct8.trim(), "acc-r3-2");
    let p8 = fs::read_to_string(prompts_dir.join("prompt-8.txt")).expect("p8");
    assert!(p8.contains("<untrusted_reference_data"));
    assert!(p8.contains(q_text_keep));
    assert_eq!(p8.matches("<untrusted_reference_data").count(), 1);

    let _ = fs::remove_file(&limit_account_file);
    let _ = (
        &delete_target_file,
        &delete_on_limit_flag,
        &del_limit_id,
        &ref_del_limit,
    );
    let (st, alias_first, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-content-alias",
            "content": "Alias body text",
            "quoteRefs": [ref_alias.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{alias_first}");
    wait_for_session_idle_with_turns(port, &tgt_sid, 8).await;
    assert_eq!(provider_call_count(&count_file), 9);

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM items WHERE session_id = ?1 AND id = ?2",
                params![src_sid, alias_id],
            )?;
            Ok(())
        })
        .expect("delete alias source");
    }

    let (st, alias_dup, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-content-alias",
            "content": "Alias body text",
            "quoteRefs": [ref_alias.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{alias_dup}");
    assert_eq!(alias_dup["duplicate"], true);
    assert_eq!(provider_call_count(&count_file), 9);

    let (st, alias_conflict, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{tgt_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-r3-content-alias",
            "content": "Different alias body text",
            "quoteRefs": [ref_alias]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{alias_conflict}");
    assert_eq!(alias_conflict["error"]["code"], "idempotency_key_conflict");
    assert_eq!(provider_call_count(&count_file), 9);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_redesign_unified_reseed_handoff_claude_codex_and_fail_closed() {
    let root = temp_dir("redesign-unified-reseed");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");

    let cli_path = root.join("bin/fake-dual-provider.sh");
    let count_file = root.join("provider-calls.log");
    let prompts_dir = root.join("captured-prompts");
    fs::create_dir_all(&prompts_dir).expect("prompts dir");

    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         set -eu\n\
         echo call >> \"{count}\"\n\
         n=$(wc -l < \"{count}\" | tr -d ' ')\n\
         printf '%s\\n' \"$@\" > \"{pdir}/prompt-$n.txt\"\n\
         if [ \"${{1:-}}\" = \"exec\" ] || [ \"${{1:-}}\" = \"--search\" ]; then\n\
           printf '{{\"type\":\"thread.started\",\"thread_id\":\"codex-tok-%s\"}}\\n' \"$n\"\n\
           printf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m_%s\",\"type\":\"agent_message\",\"text\":\"codex-ok-%s\"}}}}\\n' \"$n\" \"$n\"\n\
           exit 0\n\
         fi\n\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"claude-tok-%s\"}}\\n' \"$n\"\n\
         printf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"msg_%s\",\"model\":\"claude-opus-4-6\",\"content\":[{{\"type\":\"text\",\"text\":\"claude-ok-%s\"}}]}}}}\\n' \"$n\" \"$n\"\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"claude-ok-%s\",\"session_id\":\"claude-tok-%s\"}}\\n' \"$n\" \"$n\"\n",
        count = count_file.display(),
        pdir = prompts_dir.display(),
    );
    write_fake_cli(&cli_path, &script);

    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();
    set_conversation_quote_enabled(&data_dir, true);

    let proj_dir = root.join("proj-redesign");
    fs::create_dir_all(&proj_dir).expect("proj-redesign");
    let (st, proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "CR1 Redesign",
            "slug": "cr1-redesign",
            "path": proj_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let proj_id = proj["project"]["id"].as_str().expect("proj id").to_string();

    let (st, src_sess, _) = http_req(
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
    assert_eq!(st, StatusCode::CREATED, "{src_sess}");
    let src_sid = src_sess["sessionId"].as_str().expect("src_sid").to_string();

    let q_text_one_shot = "SYNTH_REDESIGN_ONE_SHOT_QUOTE_SECRET_998";
    let q_text_revoke = "SYNTH_REDESIGN_REVOKED_QUOTE_SECRET_998";
    let db_path = data_dir.join("agentflow.db");
    let (one_shot_id, revoke_id) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let a = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": q_text_one_shot }),
                TurnOrigin::Owner,
            )
            .expect("seed one_shot");
        let b = db
            .append_session_turn_message(
                &src_sid,
                "messages",
                &json!({ "text": q_text_revoke }),
                TurnOrigin::Owner,
            )
            .expect("seed revoke");
        (
            a["itemId"].as_str().expect("one_shot id").to_string(),
            b["itemId"].as_str().expect("revoke id").to_string(),
        )
    };

    let fetch_ref = |iid: String| {
        let sid = src_sid.clone();
        async move {
            let (st, src, _) = http_req(
                port,
                Method::GET,
                &format!("/api/sessions/{sid}/items/{iid}/source"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{src}");
            json!({
                "sessionId": sid,
                "itemId": iid,
                "contentRevision": src["contentRevision"],
                "contentSha256": src["contentSha256"]
            })
        }
    };
    let ref_one_shot = fetch_ref(one_shot_id).await;
    let ref_revoke = fetch_ref(revoke_id.clone()).await;

    let mut claude_sid = String::new();
    let mut claude_active_token = String::new();

    for provider in ["claude", "codex"] {
        let tok_prefix = format!("{provider}-tok-");
        let ok_prefix = format!("{provider}-ok-");
        let (st, tgt_sess, _) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": proj_id,
                "role": "agent",
                "provider": provider,
                "cwd": proj_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {tgt_sess}");
        let sid = tgt_sess["sessionId"].as_str().expect("sid").to_string();

        let turn0_text = format!("ALPHA_TURN0_FACT_{provider}");
        let call_t0 = provider_call_count(&count_file) + 1;
        let (st, _, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": turn0_text } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let snap0 = wait_for_session_idle_with_turns(port, &sid, 1).await;
        let tok0 = format!("{tok_prefix}{call_t0}");
        let ok0 = format!("{ok_prefix}{call_t0}");
        assert_eq!(snap0["session"]["resumeToken"], tok0, "{provider}: {snap0}");
        assert_eq!(provider_call_count(&count_file), call_t0);

        let wi_marker = format!("WI_REDESIGN_MARKER_{provider}");
        let (st, wi_resp, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/work-items"),
            Some(json!({
                "id": format!("wi-redesign-{provider}"),
                "originTurnSeq": 1,
                "title": "Keep work item across quoted reseed",
                "verbatimConstraint": wi_marker,
                "expectedRevision": 0
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {wi_resp}");

        let turn0b_text = format!("GAMMA_TURN0B_RESUME_FACT_{provider}");
        let call_t0b = provider_call_count(&count_file) + 1;
        let (st, _, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": turn0b_text } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let snap0b = wait_for_session_idle_with_turns(port, &sid, 2).await;
        let tok0b = format!("{tok_prefix}{call_t0b}");
        let ok0b = format!("{ok_prefix}{call_t0b}");
        assert_eq!(
            snap0b["session"]["resumeToken"], tok0b,
            "{provider}: {snap0b}"
        );
        assert_eq!(provider_call_count(&count_file), call_t0b);
        let p_t0b =
            fs::read_to_string(prompts_dir.join(format!("prompt-{call_t0b}.txt"))).expect("p0b");
        if provider == "claude" {
            assert!(p_t0b.lines().any(|l| l == "--resume"), "{p_t0b}");
        } else {
            assert!(p_t0b.lines().any(|l| l == "resume"), "{p_t0b}");
        }
        assert!(p_t0b.contains(&tok0), "{provider}: {p_t0b}");

        let turn1_text = format!("BETA_TURN1_QUESTION_{provider}");
        let call_t1 = provider_call_count(&count_file) + 1;
        let (st, _, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({
                "clientMessageId": format!("cmid-redesign-quoted-{provider}"),
                "input": { "text": turn1_text },
                "quoteRefs": [ref_one_shot.clone()]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let snap1 = wait_for_session_idle_with_turns(port, &sid, 3).await;
        let tok1 = format!("{tok_prefix}{call_t1}");
        let ok1 = format!("{ok_prefix}{call_t1}");
        assert_eq!(
            snap1["turns"][2]["status"], "completed",
            "{provider}: {snap1}"
        );
        assert!(
            snap1["session"]["resumeToken"].is_null(),
            "{provider}: {snap1}"
        );
        assert_eq!(provider_call_count(&count_file), call_t1);
        let p_t1 =
            fs::read_to_string(prompts_dir.join(format!("prompt-{call_t1}.txt"))).expect("p1");
        if provider == "claude" {
            assert!(!p_t1.lines().any(|l| l == "--resume"), "{p_t1}");
        } else {
            assert!(!p_t1.lines().any(|l| l == "resume"), "{p_t1}");
        }
        assert!(!p_t1.contains(&tok0), "{provider}: {p_t1}");
        assert!(!p_t1.contains(&tok0b), "{provider}: {p_t1}");
        assert!(
            p_t1.contains(&turn0_text),
            "{provider}: missing Turn 0 user: {p_t1}"
        );
        assert!(
            p_t1.contains(&ok0),
            "{provider}: missing Turn 0 reply: {p_t1}"
        );
        assert!(
            p_t1.contains(&turn0b_text),
            "{provider}: missing Turn 0b user: {p_t1}"
        );
        assert!(
            p_t1.contains(&ok0b),
            "{provider}: missing Turn 0b reply: {p_t1}"
        );
        assert!(
            p_t1.contains(OPEN_WORK_ITEMS_HEADER) && p_t1.contains(&wi_marker),
            "{provider}: missing open work items on quoted reseed: {p_t1}"
        );
        assert!(
            p_t1.contains(RESPONSE_STYLE_SECTION_HEADER),
            "{provider}: missing response style on quoted reseed: {p_t1}"
        );
        assert_eq!(
            p_t1.matches("<untrusted_reference_data").count(),
            1,
            "{p_t1}"
        );
        assert!(p_t1.contains(q_text_one_shot), "{provider}: {p_t1}");

        let turn2_text = format!("DELTA_TURN2_FOLLOWUP_{provider}");
        let call_t2 = provider_call_count(&count_file) + 1;
        let (st, _, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": turn2_text } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let snap2 = wait_for_session_idle_with_turns(port, &sid, 4).await;
        let tok2 = format!("{tok_prefix}{call_t2}");
        assert_eq!(
            snap2["turns"][3]["status"], "completed",
            "{provider}: {snap2}"
        );
        assert_eq!(snap2["session"]["resumeToken"], tok2, "{provider}: {snap2}");
        assert_eq!(provider_call_count(&count_file), call_t2);
        let p_t2 =
            fs::read_to_string(prompts_dir.join(format!("prompt-{call_t2}.txt"))).expect("p2");
        if provider == "claude" {
            assert!(!p_t2.lines().any(|l| l == "--resume"), "{p_t2}");
        } else {
            assert!(!p_t2.lines().any(|l| l == "resume"), "{p_t2}");
        }
        assert!(!p_t2.contains(&tok0), "{provider}: {p_t2}");
        assert!(!p_t2.contains(&tok0b), "{provider}: {p_t2}");
        assert!(!p_t2.contains(&tok1), "{provider}: {p_t2}");
        assert!(
            p_t2.contains(&turn1_text),
            "{provider}: missing Turn 1 question: {p_t2}"
        );
        assert!(
            p_t2.contains(&ok1),
            "{provider}: missing Turn 1 reply: {p_t2}"
        );
        assert!(
            !p_t2.contains("<untrusted_reference_data"),
            "{provider}: wrapper leaked into Turn 2: {p_t2}"
        );
        assert!(
            !p_t2.contains(q_text_one_shot),
            "{provider}: quote text leaked into Turn 2: {p_t2}"
        );

        let turn3_text = format!("EPSILON_TURN3_NORMAL_RESUME_{provider}");
        let call_t3 = provider_call_count(&count_file) + 1;
        let (st, _, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "input": { "text": turn3_text } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let snap3 = wait_for_session_idle_with_turns(port, &sid, 5).await;
        let tok3 = format!("{tok_prefix}{call_t3}");
        assert_eq!(
            snap3["turns"][4]["status"], "completed",
            "{provider}: {snap3}"
        );
        assert_eq!(snap3["session"]["resumeToken"], tok3, "{provider}: {snap3}");
        assert_eq!(provider_call_count(&count_file), call_t3);
        let p_t3 =
            fs::read_to_string(prompts_dir.join(format!("prompt-{call_t3}.txt"))).expect("p3");
        if provider == "claude" {
            assert!(p_t3.lines().any(|l| l == "--resume"), "{p_t3}");
            claude_sid = sid;
            claude_active_token = tok3;
        } else {
            assert!(p_t3.lines().any(|l| l == "resume"), "{p_t3}");
        }
        assert!(p_t3.contains(&tok2), "{provider}: {p_t3}");
    }

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER test_fail_resume_clear \
                 BEFORE UPDATE OF resume_token ON sessions \
                 WHEN NEW.resume_token IS NULL AND OLD.resume_token IS NOT NULL \
                 BEGIN \
                   SELECT RAISE(ABORT, 'injected_clear_resume_failure'); \
                 END;",
            )?;
            Ok(())
        })
        .expect("install clear failure trigger");
    }

    let calls_before_db_fail = provider_call_count(&count_file);
    let (st, _, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{claude_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-redesign-db-clear-fail",
            "input": { "text": "DB clear failure must fail closed with zero provider calls." },
            "quoteRefs": [ref_one_shot.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_db_fail = wait_for_session_idle_with_turns(port, &claude_sid, 6).await;
    assert_eq!(
        snap_db_fail["turns"][5]["status"], "failed",
        "{snap_db_fail}"
    );
    assert_eq!(
        snap_db_fail["turns"][5]["error"]["code"], "turn_context_failed",
        "{snap_db_fail}"
    );
    assert!(
        snap_db_fail["turns"][5]["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("injected_clear_resume_failure")),
        "{snap_db_fail}"
    );
    assert_eq!(
        snap_db_fail["session"]["resumeToken"], claude_active_token,
        "{snap_db_fail}"
    );
    assert_eq!(provider_call_count(&count_file), calls_before_db_fail);

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER IF EXISTS test_fail_resume_clear;")?;
            Ok(())
        })
        .expect("drop clear failure trigger");
    }

    set_conversation_quote_enabled(&data_dir, false);
    let (st, audit_disabled, _) = http_req(port, Method::GET, "/api/recall/audit", None).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{audit_disabled}");
    assert_eq!(
        audit_disabled["error"]["capability"],
        "sessions.conversation_quote"
    );
    let (st, cap_revoked, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{claude_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-redesign-cap-revoked",
            "input": { "text": "Revoked capability must reject before provider execution." },
            "quoteRefs": [ref_revoke.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{cap_revoked}");
    assert_eq!(cap_revoked["error"]["code"], "capability_unavailable");
    assert_eq!(provider_call_count(&count_file), calls_before_db_fail);

    set_conversation_quote_enabled(&data_dir, true);
    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM items WHERE session_id = ?1 AND id = ?2",
                params![src_sid, revoke_id],
            )?;
            Ok(())
        })
        .expect("delete revoke item");
    }
    let (st, del_err, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{claude_sid}/messages"),
        Some(json!({
            "clientMessageId": "cmid-redesign-source-deleted",
            "input": { "text": "Deleted source must fail closed with zero leakage." },
            "quoteRefs": [ref_revoke]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{del_err}");
    assert_eq!(del_err["error"]["code"], "source_item_not_found");
    assert_eq!(provider_call_count(&count_file), calls_before_db_fail);

    let (st, audit_ok, audit_raw) =
        http_req(port, Method::GET, "/api/recall/audit?limit=50", None).await;
    assert_eq!(st, StatusCode::OK, "{audit_ok}");
    let audit_items = audit_ok["items"].as_array().expect("audit items");
    assert!(
        audit_items
            .iter()
            .any(|e| e["decision"] == "deny" && e["reasonCode"] == "source_item_not_found"),
        "{audit_ok}"
    );
    assert!(
        audit_items
            .iter()
            .any(|e| e["decision"] == "allow" && e["action"] == "one_shot_quote"),
        "{audit_ok}"
    );
    assert!(!audit_raw.contains(q_text_one_shot));
    assert!(!audit_raw.contains(q_text_revoke));

    for entry in fs::read_dir(&prompts_dir).expect("read prompts dir") {
        let path = entry.expect("entry").path();
        let body = fs::read_to_string(&path).expect("read prompt");
        assert!(
            !body.contains(q_text_revoke),
            "revoked/deleted quote text leaked into {}: {body}",
            path.display()
        );
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn cr1_r2_af_aliased_project_id_bidirectional_search_source_and_role_filter_parity() {
    let root = temp_dir("r2-alias-role");
    let data_dir = root.join("data");
    let repo = root.join("repo-aliased");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&repo).expect("repo dir");
    set_conversation_quote_enabled(&data_dir, true);

    let af_public_id = "af-public-alias-proj";
    let canonical_repo = fs::canonicalize(&repo).unwrap_or_else(|_| repo.clone());
    let expected_registered = Some(vec![(
        af_public_id.to_string(),
        canonical_repo.display().to_string(),
    )]);
    af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                {
                    "id": af_public_id,
                    "path": canonical_repo.display().to_string(),
                    "board": { "runs": [] }
                }
            ]
        }))
        .expect("register aliased project");
    assert_eq!(
        ProjectionReader::for_data_dir(&data_dir)
            .registered_projects()
            .expect("registered projects before server start"),
        expected_registered
    );

    let server = spawn_test_server(&root, None).await;
    assert_eq!(
        ProjectionReader::for_data_dir(&data_dir)
            .registered_projects()
            .expect("registered projects after server start"),
        expected_registered
    );
    let port = server.port();
    let db_path = data_dir.join("agentflow.db");

    let (st, created_proj, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Aliased Project",
            "slug": "aliased-project",
            "path": repo.display().to_string(),
        })),
    )
    .await;
    assert!(st.is_success(), "st={st} body={created_proj}");
    let storage_proj_id = created_proj["project"]["id"]
        .as_str()
        .expect("storage project id")
        .to_string();
    assert_ne!(storage_proj_id, af_public_id);

    let (st, created_sess, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": storage_proj_id,
            "role": "agent",
            "provider": "claude",
            "title": "Aliased Agent Session",
            "cwd": repo.display().to_string(),
        })),
    )
    .await;
    assert!(st.is_success(), "st={st} body={created_sess}");
    let agent_sid = created_sess["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();

    let (agent_item_id, non_wire_sid, non_wire_item_id) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let agent_msg = db
            .append_session_turn_message(
                &agent_sid,
                "messages",
                &json!({ "text": "ALIAS_BIDIR_TOKEN_ALPHA keep canonical public id" }),
                TurnOrigin::Owner,
            )
            .expect("append agent owner item");
        let agent_iid = agent_msg["itemId"]
            .as_str()
            .expect("agent itemId")
            .to_string();

        let (non_wire_sess, _) = db
            .create_session(
                &json!({
                    "projectId": storage_proj_id,
                    "role": "agent",
                    "provider": "claude",
                    "title": "Bot Internal Session",
                    "cwd": repo.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create non-wire session");
        let non_wire_msg = db
            .append_session_turn_message(
                &non_wire_sess.id,
                "messages",
                &json!({ "text": "ALIAS_BIDIR_TOKEN_ALPHA non wire role must be excluded" }),
                TurnOrigin::Owner,
            )
            .expect("append non-wire owner item");
        let non_wire_iid = non_wire_msg["itemId"]
            .as_str()
            .expect("non-wire itemId")
            .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET role = 'bot' WHERE id = ?1",
                params![non_wire_sess.id],
            )?;
            Ok(())
        })
        .expect("set non-wire role");
        (agent_iid, non_wire_sess.id, non_wire_iid)
    };

    let (st, search_resp, _) = http_req(
        port,
        Method::GET,
        &format!(
            "/api/search/transcripts?q=ALIAS_BIDIR_TOKEN_ALPHA&projectId={af_public_id}&speaker=owner&limit=10"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{search_resp}");
    let hits = search_resp["hits"].as_array().expect("hits array");
    assert_eq!(hits.len(), 1, "expected only wire-role hit: {search_resp}");
    assert_eq!(hits[0]["sessionId"], json!(agent_sid));
    assert_eq!(hits[0]["itemId"], json!(agent_item_id));
    assert_eq!(hits[0]["projectId"], json!(af_public_id));

    let (st, storage_search_resp, _) = http_req(
        port,
        Method::GET,
        &format!(
            "/api/search/transcripts?q=ALIAS_BIDIR_TOKEN_ALPHA&projectId={storage_proj_id}&speaker=owner&limit=10"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{storage_search_resp}");
    let storage_hits = storage_search_resp["hits"]
        .as_array()
        .expect("storage hits array");
    assert_eq!(
        storage_hits.len(),
        1,
        "expected storage-id search parity: {storage_search_resp}"
    );
    assert_eq!(storage_hits[0]["sessionId"], json!(agent_sid));
    assert_eq!(storage_hits[0]["itemId"], json!(agent_item_id));
    assert_eq!(storage_hits[0]["projectId"], json!(af_public_id));

    let (st, source_resp, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{agent_sid}/items/{agent_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{source_resp}");
    assert_eq!(source_resp["projectId"], json!(af_public_id));

    let (st, denied_non_wire, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{non_wire_sid}/items/{non_wire_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied_non_wire}");
    assert_eq!(denied_non_wire["error"]["code"], "source_item_not_found");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_issue_1506_mobile_allowed_project_ids_scope_and_pre_validation_audit_hygiene() {
    let root = temp_dir("issue-1506-mobile-scope");
    let data_dir = root.join("data");
    let proj_a_dir = root.join("proj-a");
    let proj_b_dir = root.join("proj-b");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_a_dir).expect("proj a dir");
    fs::create_dir_all(&proj_b_dir).expect("proj b dir");
    set_conversation_quote_enabled(&data_dir, true);

    let (cli_path, count_file, prompts_dir) = build_recording_fake_claude(&root, None);
    let db_path = data_dir.join("agentflow.db");
    let text_a = "SYNTH_1506_SHARED_NEEDLE project A allowed rule";
    let text_b = "SYNTH_1506_SHARED_NEEDLE project B forbidden secret";

    let (proj_a_id, proj_b_id, sess_a1, sess_a2, sess_b1, sess_b2, sess_none, item_a1, item_b1) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let (pa, _) = db
            .create_project(&json!({
                "name": "Scope Alpha",
                "slug": "scope-alpha-1506",
                "path": proj_a_dir.display().to_string()
            }))
            .expect("proj a");
        let (pb, _) = db
            .create_project(&json!({
                "name": "Scope Beta",
                "slug": "scope-beta-1506",
                "path": proj_b_dir.display().to_string()
            }))
            .expect("proj b");
        let (sa1, _) = db
            .create_session(
                &json!({
                    "projectId": pa.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": proj_a_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("sa1");
        let (sa2, _) = db
            .create_session(
                &json!({
                    "projectId": pa.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": proj_a_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("sa2");
        let (sb1, _) = db
            .create_session(
                &json!({
                    "projectId": pb.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": proj_b_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("sb1");
        let (sb2, _) = db
            .create_session(
                &json!({
                    "projectId": pb.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": proj_b_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("sb2");
        let (snone, _) = db
            .create_session(
                &json!({
                    "role": "orchestrator",
                    "provider": "claude",
                    "cwd": proj_a_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("snone");
        let ta = db
            .append_session_turn_message(
                &sa1.id,
                "messages",
                &json!({ "text": text_a }),
                TurnOrigin::Owner,
            )
            .expect("ta");
        let tb = db
            .append_session_turn_message(
                &sb1.id,
                "messages",
                &json!({ "text": text_b }),
                TurnOrigin::Owner,
            )
            .expect("tb");
        finish_seeded_turns(&db);
        (
            pa.id,
            pb.id,
            sa1.id,
            sa2.id,
            sb1.id,
            sb2.id,
            snone.id,
            ta["itemId"].as_str().expect("item a1").to_string(),
            tb["itemId"].as_str().expect("item b1").to_string(),
        )
    };

    let mobile_std_token = "cds_1506_mobile_std_proj_a_0123456789abcdef";
    let mobile_ro_token = "cds_1506_mobile_ro_proj_a_0123456789abcdef";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve port");
    let reserved_port = listener.local_addr().expect("addr").port();
    drop(listener);
    write_scoped_mobile_devices(
        &data_dir,
        reserved_port,
        &[
            (
                "dev-1506-std-a",
                mobile_std_token,
                "mobile:standard",
                &[proj_a_id.as_str()],
            ),
            (
                "dev-1506-ro-a",
                mobile_ro_token,
                "mobile:readonly",
                &[proj_a_id.as_str()],
            ),
        ],
    );

    let server = spawn_test_server_on_port(&root, reserved_port, Some(cli_path)).await;
    let port = server.port();

    let ref_a = json!({
        "sessionId": sess_a1,
        "itemId": item_a1,
        "contentRevision": 1,
        "contentSha256": af_desk_db::conversation_recall::compute_content_sha256(text_a)
    });
    let ref_b = json!({
        "sessionId": sess_b1,
        "itemId": item_b1,
        "contentRevision": 1,
        "contentSha256": af_desk_db::conversation_recall::compute_content_sha256(text_b)
    });

    let db_counts = || {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let audits = db.list_recall_audit(1000).expect("list audits").len();
        let (sessions, items) = db
            .with_conn(|conn| {
                let sessions: i64 =
                    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
                let items: i64 = conn.query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))?;
                Ok((sessions, items))
            })
            .expect("counts");
        (sessions, items, audits)
    };
    let before = db_counts();

    for token in [mobile_std_token, mobile_ro_token] {
        let (st, src_err, src_raw) = http_req_with_token(
            port,
            token,
            Method::GET,
            &format!("/api/sessions/{sess_b1}/items/{item_b1}/source"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{src_err}");
        assert_eq!(src_err["error"]["code"], "cross_scope_recall_forbidden");
        assert!(!src_raw.contains(text_b));

        let (st, oracle_err, _) = http_req_with_token(
            port,
            token,
            Method::GET,
            &format!("/api/sessions/{sess_b1}/items/missing-item-probe/source"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{oracle_err}");
        assert_eq!(oracle_err["error"]["code"], "cross_scope_recall_forbidden");

        let (st, search_proj_err, search_proj_raw) = http_req_with_token(
            port,
            token,
            Method::GET,
            &format!(
                "/api/search/transcripts?speaker=owner&q=SYNTH_1506_SHARED_NEEDLE&projectId={proj_b_id}"
            ),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{search_proj_err}");
        assert_eq!(
            search_proj_err["error"]["code"],
            "cross_scope_recall_forbidden"
        );
        assert!(!search_proj_raw.contains(text_b));

        let (st, search_sess_err, search_sess_raw) = http_req_with_token(
            port,
            token,
            Method::GET,
            &format!(
                "/api/search/transcripts?speaker=owner&q=SYNTH_1506_SHARED_NEEDLE&sessionId={sess_b1}"
            ),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{search_sess_err}");
        assert_eq!(
            search_sess_err["error"]["code"],
            "cross_scope_recall_forbidden"
        );
        assert!(!search_sess_raw.contains(text_b));

        let (st, search_all, search_all_raw) = http_req_with_token(
            port,
            token,
            Method::GET,
            "/api/search/transcripts?speaker=owner&q=SYNTH_1506_SHARED_NEEDLE",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{search_all}");
        assert!(search_all_raw.contains(text_a));
        assert!(!search_all_raw.contains(text_b));
    }

    for (path, payload) in [
        (
            format!("/api/sessions/{sess_b2}/messages"),
            json!({
                "input": { "text": "Out-of-scope B to B message quote" },
                "quoteRefs": [ref_b.clone()]
            }),
        ),
        (
            format!("/api/sessions/{sess_b2}/steer"),
            json!({
                "input": { "text": "Out-of-scope B to B steer quote" },
                "quoteRefs": [ref_b.clone()]
            }),
        ),
        (
            "/api/sessions".to_string(),
            json!({
                "projectId": proj_b_id,
                "role": "agent",
                "provider": "claude",
                "cwd": proj_b_dir.display().to_string(),
                "input": { "text": "Out-of-scope create B with B quote" },
                "quoteRefs": [ref_b.clone()]
            }),
        ),
        (
            "/api/sessions".to_string(),
            json!({
                "role": "orchestrator",
                "provider": "claude",
                "cwd": proj_a_dir.display().to_string(),
                "input": { "text": "Out-of-scope projectless create with quote" },
                "quoteRefs": [ref_a.clone()]
            }),
        ),
        (
            format!("/api/sessions/{sess_none}/messages"),
            json!({
                "input": { "text": "Out-of-scope projectless message with quote" },
                "quoteRefs": [ref_a.clone()]
            }),
        ),
        (
            format!("/api/sessions/{sess_a2}/messages"),
            json!({
                "input": { "text": "In-scope A with out-of-scope B quote" },
                "quoteRefs": [ref_b.clone()]
            }),
        ),
        (
            "/api/sessions".to_string(),
            json!({
                "projectId": proj_a_id,
                "role": "agent",
                "provider": "claude",
                "cwd": proj_a_dir.display().to_string(),
                "input": { "text": "In-scope create A with out-of-scope B quote" },
                "quoteRefs": [ref_b.clone()]
            }),
        ),
    ] {
        let (st, err, raw) =
            http_req_with_token(port, mobile_std_token, Method::POST, &path, Some(payload)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {err}");
        assert_eq!(
            err["error"]["code"], "cross_scope_recall_forbidden",
            "{path}: {err}"
        );
        assert!(!raw.contains(text_b), "{path}: {raw}");
    }

    assert_eq!(db_counts(), before);
    assert_eq!(provider_call_count(&count_file), 0);

    let (st, src_a, _) = http_req_with_token(
        port,
        mobile_std_token,
        Method::GET,
        &format!("/api/sessions/{sess_a1}/items/{item_a1}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{src_a}");
    assert_eq!(src_a["text"], text_a);

    let (st, send_ok, _) = http_req_with_token(
        port,
        mobile_std_token,
        Method::POST,
        &format!("/api/sessions/{sess_a2}/messages"),
        Some(json!({
            "clientMessageId": "cmid-1506-allowed-a",
            "input": { "text": "In-scope A to A message quote" },
            "quoteRefs": [ref_a.clone()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{send_ok}");
    assert_eq!(send_ok["appliedQuotes"][0]["itemId"], item_a1);
    wait_for_session_idle_with_turns(port, &sess_a2, 1).await;
    assert_eq!(provider_call_count(&count_file), 1);
    let p1 = fs::read_to_string(prompts_dir.join("prompt-1.txt")).expect("prompt-1");
    assert!(p1.contains(text_a), "{p1}");
    assert!(!p1.contains(text_b), "{p1}");

    let (st, create_ok, _) = http_req_with_token(
        port,
        mobile_std_token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_a_id,
            "role": "agent",
            "provider": "claude",
            "cwd": proj_a_dir.display().to_string(),
            "input": { "text": "In-scope A create with A quote" },
            "quoteRefs": [ref_a]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{create_ok}");
    assert_eq!(create_ok["appliedQuotes"][0]["itemId"], item_a1);
    let created_a_sid = create_ok["sessionId"]
        .as_str()
        .expect("created session id")
        .to_string();
    wait_for_session_idle_with_turns(port, &created_a_sid, 1).await;
    assert_eq!(provider_call_count(&count_file), 2);

    let oversize_sid = format!("RAW_E2E_SID_{}", "z".repeat(240));
    let oversize_iid = format!("RAW_E2E_IID_{}", "w".repeat(240));
    let (st, malformed_err, _) = http_req_with_token(
        port,
        mobile_std_token,
        Method::POST,
        &format!("/api/sessions/{sess_a2}/messages"),
        Some(json!({
            "clientMessageId": "cmid-1506-raw-malformed",
            "input": { "text": "Malformed quoteRef must not log raw ids" },
            "quoteRefs": [{
                "sessionId": oversize_sid,
                "itemId": oversize_iid,
                "contentRevision": 1,
                "contentSha256": "invalid"
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{malformed_err}");
    assert_eq!(malformed_err["error"]["code"], "invalid_request");

    let audits = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        db.list_recall_audit(100).expect("list audits")
    };
    let malformed_deny = audits
        .iter()
        .find(|a| a.client_message_id.as_deref() == Some("cmid-1506-raw-malformed"))
        .expect("malformed deny audit");
    assert_eq!(malformed_deny.decision, "deny");
    assert!(malformed_deny.source_session_id.is_none());
    assert!(malformed_deny.source_item_id.is_none());
    let serialized = serde_json::to_string(&audits).expect("serialize audits");
    assert!(!serialized.contains("RAW_E2E_SID_"));
    assert!(!serialized.contains("RAW_E2E_IID_"));

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_issue_1004_paired_mobile_quote_reaches_claude_once_per_call() {
    const MARKER: &str = "SYNTH_PAIRED_QUOTE_1004";
    let root = temp_dir("1004-paired-quote");
    let data_dir = root.join("data");
    let captured = root.join("captured");
    let proj_dir = root.join("project");
    for dir in [&data_dir, &captured, &proj_dir] {
        fs::create_dir_all(dir).expect("fixture dir");
    }
    set_conversation_quote_enabled(&data_dir, true);

    let cli_path = root.join("bin/fake-claude.sh");
    let count_file = root.join("provider-calls.log");
    write_fake_cli(
        &cli_path,
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
echo call >> "{count}"
n=0
while IFS= read -r _line; do n=$((n + 1)); done < "{count}"
printf '%s\n' "$@" > "{captured}/args-$n.txt"
: > "{captured}/stdin-$n.txt"
case " $* " in
  *" --input-format stream-json "*)
    IFS= read -r frame
    printf '%s\n' "$frame" > "{captured}/stdin-$n.txt"
    ;;
esac
printf '{{"type":"system","subtype":"init","session_id":"claude-1004-%s"}}\n' "$n"
printf '{{"type":"assistant","message":{{"id":"msg_1004_%s","model":"claude-opus-4-6","content":[{{"type":"text","text":"ok-%s"}}]}}}}\n' "$n" "$n"
printf '{{"type":"result","subtype":"success","is_error":false,"result":"ok-%s","session_id":"claude-1004-%s"}}\n' "$n" "$n"
"#,
            count = count_file.display(),
            captured = captured.display(),
        ),
    );
    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();

    let (st, project, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Paired", "slug": "paired", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"].as_str().expect("project id");
    let session_body = json!({
        "projectId": project_id,
        "role": "agent",
        "provider": "claude",
        "autonomy": "auto",
        "cwd": proj_dir.display().to_string()
    });

    let (st, source_session, _) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(session_body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{source_session}");
    let source_sid = source_session["sessionId"].as_str().expect("source sid");
    let source_item = {
        let db =
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.append_session_turn_message(
            source_sid,
            "messages",
            &json!({ "text": MARKER }),
            TurnOrigin::Owner,
        )
        .expect("source item")
    };
    let source_iid = source_item["itemId"].as_str().expect("source item id");

    let (st, pair, _) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "mobile pairing failed");
    let (st, exchange, _) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair["code"], "deviceName": "Standard Phone" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed");
    assert_eq!(exchange["scope"], "mobile:standard");
    let mobile_token = exchange["sessionToken"].as_str().expect("mobile token");

    let mut deliveries = Vec::new();
    for (index, (caller, token)) in [("owner", TEST_TOKEN), ("mobile", mobile_token)]
        .into_iter()
        .enumerate()
    {
        let (st, target, _) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(session_body.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{target}");
        let target_sid = target["sessionId"].as_str().expect("target sid");
        let (st, source, _) = http_req_with_token(
            port,
            token,
            Method::GET,
            &format!("/api/sessions/{source_sid}/items/{source_iid}/source"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{caller}: source lookup failed");
        let quoted = json!({
            "input": { "text": "quoted request" },
            "clientMessageId": format!("cmid-1004-{caller}"),
            "quoteRefs": [{
                "sessionId": source_sid,
                "itemId": source_iid,
                "contentRevision": source["contentRevision"],
                "contentSha256": source["contentSha256"]
            }]
        });
        let plain = json!({ "input": { "text": "same chat without a quote" } });
        for (turn, body) in [quoted, plain].into_iter().enumerate() {
            let (st, sent, _) = http_req_with_token(
                port,
                token,
                Method::POST,
                &format!("/api/sessions/{target_sid}/messages"),
                Some(body),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{caller}: {}", sent["error"]["code"]);
            let snapshot = wait_for_session_idle_with_turns(port, target_sid, turn + 1).await;
            assert_eq!(
                snapshot["turns"][turn]["status"], "completed",
                "{caller}: turn {turn} did not complete"
            );
            let call = index * 2 + turn + 1;
            assert_eq!(provider_call_count(&count_file), call, "{caller}");
            let args_path = captured.join(format!("args-{call}.txt"));
            let stdin_path = captured.join(format!("stdin-{call}.txt"));
            let args = fs::read_to_string(&args_path).expect("args");
            let stdin = fs::read_to_string(&stdin_path).expect("stdin");
            fs::remove_file(&args_path).expect("remove captured args");
            fs::remove_file(&stdin_path).expect("remove captured stdin");
            let approval_prompts = args.lines().any(|arg| arg == "--permission-prompt-tool");
            assert_eq!(
                approval_prompts,
                caller == "mobile",
                "{caller}: paired turns must keep supervised tool approval"
            );
            deliveries.push((
                caller,
                turn,
                args.matches(MARKER).count() + stdin.matches(MARKER).count(),
            ));
        }
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        deliveries,
        [
            ("owner", 0, 1),
            ("owner", 1, 0),
            ("mobile", 0, 1),
            ("mobile", 1, 0)
        ],
        "each entry is caller, turn and marker count across argv and stdin"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cr1_r2_live_af_projector_preserves_registered_alias_mapping_across_startup() {
    let root = temp_dir("r2-live-af-projector-alias");
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let repo = root.join("repo-live-aliased");
    let bin_dir = root.join("bin");
    let af_state_root = root.join("af-state");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&repo).expect("repo dir");
    set_conversation_quote_enabled(&data_dir, true);

    let af_public_id = "af-live-alias-proj";
    let canonical_repo = fs::canonicalize(&repo).unwrap_or_else(|_| repo.clone());
    let db_path = data_dir.join("agentflow.db");
    let (storage_proj_id, agent_sid, agent_item_id, non_wire_sid, non_wire_item_id) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let (proj, _) = db
            .create_project(&json!({
                "name": "Live Aliased Project",
                "slug": "live-aliased-project",
                "path": repo.display().to_string(),
            }))
            .expect("create stored project");
        assert_ne!(proj.id, af_public_id);
        let (agent_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "provider": "claude",
                    "title": "Live Aliased Agent Session",
                    "cwd": repo.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create agent session");
        let agent_msg = db
            .append_session_turn_message(
                &agent_sess.id,
                "messages",
                &json!({ "text": "LIVE_AF_ALIAS_TOKEN_1457 keep public alias" }),
                TurnOrigin::Owner,
            )
            .expect("append agent owner item");
        let agent_iid = agent_msg["itemId"]
            .as_str()
            .expect("agent itemId")
            .to_string();

        let (non_wire_sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "provider": "claude",
                    "title": "Live Bot Internal Session",
                    "cwd": repo.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create non-wire session");
        let non_wire_msg = db
            .append_session_turn_message(
                &non_wire_sess.id,
                "messages",
                &json!({ "text": "LIVE_AF_ALIAS_TOKEN_1457 non wire role excluded" }),
                TurnOrigin::Owner,
            )
            .expect("append non-wire owner item");
        let non_wire_iid = non_wire_msg["itemId"]
            .as_str()
            .expect("non-wire itemId")
            .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET role = 'bot' WHERE id = ?1",
                params![non_wire_sess.id],
            )?;
            Ok(())
        })
        .expect("set non-wire role");
        (
            proj.id,
            agent_sess.id,
            agent_iid,
            non_wire_sess.id,
            non_wire_iid,
        )
    };

    let board_file = root.join("af-board.json");
    fs::write(
        &board_file,
        json!({
            "schema": "af-board/1",
            "projects": [
                {
                    "id": af_public_id,
                    "path": canonical_repo.display().to_string(),
                    "board": { "runs": [] }
                }
            ]
        })
        .to_string(),
    )
    .expect("write af board fixture");
    af_board::install_fake_af(&bin_dir, &data_dir, &af_state_root, &board_file, None);

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-cr1-live-alias".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        version: "0.1.0-cr1-test".to_string(),
    };
    let server = spawn_server(cfg, None)
        .await
        .expect("spawn live projector server");
    let port = server.port();

    let expected_registered = Some(vec![(
        af_public_id.to_string(),
        canonical_repo.display().to_string(),
    )]);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(rows) = ProjectionReader::for_data_dir(&data_dir).registered_projects()
            && rows == expected_registered
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for live AfProjector startup poll to project {af_public_id}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen db");
        let stored_projects = db.list_projects(true).expect("list projects");
        assert_eq!(stored_projects.len(), 1);
        assert_eq!(stored_projects[0].id, storage_proj_id);
    }

    for query_project_id in [af_public_id, storage_proj_id.as_str()] {
        let (st, search_resp, _) = http_req(
            port,
            Method::GET,
            &format!(
                "/api/search/transcripts?q=LIVE_AF_ALIAS_TOKEN_1457&projectId={query_project_id}&speaker=owner&limit=10"
            ),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{query_project_id}: {search_resp}");
        let hits = search_resp["hits"].as_array().expect("hits array");
        assert_eq!(
            hits.len(),
            1,
            "expected single wire-role hit for {query_project_id}: {search_resp}"
        );
        assert_eq!(hits[0]["sessionId"], json!(agent_sid));
        assert_eq!(hits[0]["itemId"], json!(agent_item_id));
        assert_eq!(hits[0]["projectId"], json!(af_public_id));
    }

    let (st, source_resp, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{agent_sid}/items/{agent_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{source_resp}");
    assert_eq!(source_resp["projectId"], json!(af_public_id));

    let (st, denied_non_wire, _) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{non_wire_sid}/items/{non_wire_item_id}/source"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied_non_wire}");
    assert_eq!(denied_non_wire["error"]["code"], "source_item_not_found");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
async fn recall_state(port: u16) -> Value {
    let (st, snapshot, _) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    snapshot["capabilities"]["items"]["sessions.approved_recall"].clone()
}

#[cfg(unix)]
#[tokio::test]
async fn recall_that_is_already_on_stays_on_and_can_always_be_turned_off() {
    let root = temp_dir("recall-already-on");
    fs::create_dir_all(root.join("data")).expect("data dir");
    let settings_path = root.join("data").join("settings.json");
    fs::write(
        &settings_path,
        json!({ "sessions": { "approvedRecall": true } }).to_string(),
    )
    .expect("write settings");
    let (cli_path, _, _) = build_recording_fake_claude(&root, None);
    let server = spawn_test_server(&root, Some(cli_path)).await;
    let port = server.port();
    let available = json!({ "state": "available" });

    assert_eq!(recall_state(port).await, available);
    let (st, listed, raw) = http_req(port, Method::GET, "/api/recall/memories", None).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(raw, r#"{"items":[],"nextSession":null}"#);

    for enabled in [true, false, true] {
        let (st, saved, _) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "sessions": { "approvedRecall": enabled } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{saved}");
        assert_eq!(saved["sessions"]["approvedRecall"], json!(enabled));
        assert_eq!(recall_state(port).await == available, enabled);
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
