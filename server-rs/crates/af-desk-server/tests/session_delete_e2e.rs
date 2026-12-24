#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::Connection;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::host_adopt::{OfflineBackupRestoreOptions, restore_backup_offline};
use af_desk_server::server::{RunningServer, spawn_server};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "session-delete-token-0123456789abcdef";

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-session-delete-{label}-{nanos}"));
    fs::create_dir_all(dir.join("home")).expect("create home");
    fs::create_dir_all(dir.join("data")).expect("create data");
    dir
}

async fn start(root: &Path) -> RunningServer {
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.join("home"),
        data_dir: Some(root.join("data")),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "session-delete-inst".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server(config, None).await.expect("spawn server")
}

async fn http(port: u16, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let response = sender.send_request(request).await.expect("send request");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

fn database(root: &Path) -> Connection {
    let conn = Connection::open(root.join("data").join("agentflow.db")).expect("open database");
    conn.execute_batch("PRAGMA busy_timeout = 5000;")
        .expect("set busy timeout");
    conn
}

fn count(root: &Path, sql: &str) -> i64 {
    database(root)
        .query_row(sql, [], |row| row.get(0))
        .expect("count rows")
}

fn session_row(id: &str, parent: &str, status: &str) -> String {
    format!(
        "INSERT INTO sessions
             (id, role, parent_session_id, started_by, purpose, title, work_key, scope, provider,
              autonomy, status, cwd, resume_token, created_at, updated_at)
         VALUES ('{id}', 'worker', {parent}, 'user', 'PURPOSE-{id}', 'TITLE-{id}', 'key-{id}',
                 'write', 'never-seen-provider', 'standard', '{status}', '/tmp', 'RESUME-{id}',
                 '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');"
    )
}

fn content_rows(id: &str) -> String {
    format!(
        "INSERT INTO threads (session_id, id, created_at)
             VALUES ('{id}', 'main', '2026-12-01T00:00:00Z');
         INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES ('{id}', 'turn-1', 'main', 'completed', '2026-12-01T00:00:00Z');
         INSERT INTO items
             (session_id, id, thread_id, turn_id, position, kind, status, data, created_at,
              updated_at)
             VALUES ('{id}', 'item-1', 'main', 'turn-1', 0, 'message', 'completed',
                     '{{\"text\":\"BODY-{id}\"}}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO item_search (session_id, item_id, text)
             VALUES ('{id}', 'item-1', 'BODY-{id}');
         INSERT INTO usage_ledger
             (session_id, turn_id, thread_id, provider, model, role, source, ts, updated_at)
             VALUES ('{id}', 'turn-1', 'main', 'never-seen-provider', 'm', 'worker', 'user',
                     '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO approved_recall_memories
             (memory_id, approved_by, source_session_id, source_item_id, content_revision,
              content_sha256, target_kind, visibility_scope, approved_at, status, updated_at)
             VALUES ('mem-{id}', 'owner', '{id}', 'item-1', 1, 'sha', 'project', 'project',
                     '2026-12-01T00:00:00Z', 'active', '2026-12-01T00:00:00Z');
         INSERT INTO temp_blob (id, relpath, kind, expires_ms, created_at)
             VALUES ('blob-{id}', 'chat-attachments/sessions/{id}/note.txt', 'chat_attachment',
                     9999999999999, 1);
         INSERT INTO blob_pin (blob_id, kind, owner_id, created_at)
             VALUES ('blob-{id}', 'chat_message', '{id}', 1);"
    )
}

fn attachment_dir(root: &Path, id: &str) -> PathBuf {
    root.join("data")
        .join("chat-attachments")
        .join("sessions")
        .join(id)
}

fn seed_conversation(root: &Path, id: &str) {
    database(root)
        .execute_batch(&format!(
            "{}{}",
            session_row(id, "NULL", "idle"),
            content_rows(id)
        ))
        .expect("seed conversation");
    fs::create_dir_all(attachment_dir(root, id)).expect("attachment dir");
    fs::write(attachment_dir(root, id).join("note.txt"), "ATTACHED").expect("attachment");
}

fn assert_content_hidden(root: &Path, id: &str) {
    assert_eq!(
        count(
            root,
            &format!(
                "SELECT COUNT(*) FROM sessions WHERE id = '{id}' AND deleted_at IS NOT NULL
                   AND title IS NULL AND purpose = '' AND resume_token IS NULL"
            )
        ),
        1
    );
    for sql in [
        format!("SELECT COUNT(*) FROM item_search WHERE session_id = '{id}'"),
        format!("SELECT COUNT(*) FROM blob_pin WHERE owner_id = '{id}'"),
        format!(
            "SELECT COUNT(*) FROM approved_recall_memories
             WHERE source_session_id = '{id}' AND status = 'active'"
        ),
    ] {
        assert_eq!(count(root, &sql), 0, "{sql}");
    }
    assert_eq!(
        count(
            root,
            &format!("SELECT COUNT(*) FROM usage_ledger WHERE session_id = '{id}'")
        ),
        1
    );
}

fn finish_purge(root: &Path) {
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open desk db");
    for _ in 0..20 {
        if db.pending_session_purges().expect("pending").is_empty() {
            break;
        }
        db.run_history_purge_batch(1000).expect("purge batch");
    }
    assert!(db.pending_session_purges().expect("pending").is_empty());
    db.close().expect("close desk db");
}

fn assert_content_purged(root: &Path, id: &str) {
    for table in ["items", "turns", "threads", "events"] {
        assert_eq!(
            count(
                root,
                &format!("SELECT COUNT(*) FROM {table} WHERE session_id = '{id}'")
            ),
            0,
            "{table}"
        );
    }
}

async fn assert_not_reachable(port: u16, id: &str) {
    let (status, body) = http(port, Method::GET, &format!("/api/sessions/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = http(port, Method::GET, "/api/sessions", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(id), "{body}");
}

#[tokio::test]
async fn deleted_conversation_stays_deleted_after_restart_and_backup_restore() {
    let root = temp_root("restore");
    let server = start(&root).await;
    seed_conversation(&root, "s-gone");
    seed_conversation(&root, "s-kept");

    let (status, backup) = http(
        server.port(),
        Method::POST,
        "/api/bots/backups",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{backup}");

    let (status, deleted) = http(server.port(), Method::DELETE, "/api/sessions/s-gone", None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["ok"], true);
    assert_eq!(deleted["purgeQueued"], true);
    assert!(!attachment_dir(&root, "s-gone").exists());
    assert!(attachment_dir(&root, "s-kept").join("note.txt").exists());
    assert_content_hidden(&root, "s-gone");
    assert_not_reachable(server.port(), "s-gone").await;
    let (status, again) = http(server.port(), Method::DELETE, "/api/sessions/s-gone", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{again}");
    server.shutdown().await;

    finish_purge(&root);
    assert_content_purged(&root, "s-gone");
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM items WHERE session_id = 's-kept'"
        ),
        1
    );

    let name = backup["fileName"].as_str().expect("fileName");
    let mut options = OfflineBackupRestoreOptions::new(
        root.join("data"),
        root.join("data").join("backups").join(name),
    );
    options.lock_home = Some(root.join("home"));
    options.migrations_dir = Some(af_desk_db::test_support::migrations_dir());
    restore_backup_offline(options).expect("offline restore");
    assert_content_hidden(&root, "s-gone");

    finish_purge(&root);
    assert_content_purged(&root, "s-gone");
    let server = start(&root).await;
    assert_not_reachable(server.port(), "s-gone").await;
    let (status, kept) = http(server.port(), Method::GET, "/api/sessions/s-kept", None).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn conversation_with_unfinished_work_is_not_deleted() {
    let root = temp_root("unfinished");
    let server = start(&root).await;
    let cases = [
        (
            "s-running",
            "UPDATE sessions SET status = 'running' WHERE id = 's-running';",
            "session_busy",
        ),
        (
            "s-queued",
            "INSERT INTO queued_messages (id, session_id, input, created_at)
             VALUES ('q-1', 's-queued', '{}', '2026-12-01T00:00:00Z');",
            "session_has_queued_messages",
        ),
        (
            "s-approval",
            "INSERT INTO inbox_items
                 (id, kind, status, title, session_id, request_id, created_at, updated_at)
             VALUES ('inbox-1', 'approval', 'open', 'ask', 's-approval', 'req-1',
                     '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');",
            "session_has_pending_approval",
        ),
        (
            "s-bound",
            "UPDATE sessions SET af_run = 'run-1' WHERE id = 's-bound';",
            "session_has_af_run",
        ),
        ("s-parent", "", "session_has_children"),
    ];
    for (id, setup, _) in cases {
        seed_conversation(&root, id);
        database(&root).execute_batch(setup).expect("setup case");
    }
    database(&root)
        .execute_batch(&session_row("s-child", "'s-parent'", "idle"))
        .expect("seed child");

    for (id, _, code) in cases {
        let (status, body) = http(
            server.port(),
            Method::DELETE,
            &format!("/api/sessions/{id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{id}: {body}");
        assert_eq!(body["error"]["code"], code, "{body}");
        assert_eq!(
            count(
                &root,
                &format!("SELECT COUNT(*) FROM sessions WHERE id = '{id}' AND deleted_at IS NULL")
            ),
            1,
            "{id}"
        );
        assert_eq!(
            count(
                &root,
                &format!("SELECT COUNT(*) FROM item_search WHERE session_id = '{id}'")
            ),
            1,
            "{id}"
        );
        assert!(attachment_dir(&root, id).join("note.txt").exists(), "{id}");
    }

    let (status, body) = http(server.port(), Method::DELETE, "/api/sessions/s-child", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = http(
        server.port(),
        Method::DELETE,
        "/api/sessions/s-parent",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

struct SwitchedOffServer {
    child: Child,
    port: u16,
}

impl Drop for SwitchedOffServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn start_with_delete_off(root: &Path) -> SwitchedOffServer {
    let token_path = root.join("token.txt");
    fs::write(&token_path, TOKEN).expect("token file");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");
    let mut child =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .env(
                "AFDESK_MIGRATIONS_DIR",
                af_desk_db::test_support::migrations_dir(),
            )
            .env("AFDESK_SESSION_DELETE_OFF", "1")
            .env("HOME", root.join("home"))
            .env_remove("AFDESK_TEST_PROVIDER_BIN")
            .args(["--host", "127.0.0.1", "--port", "0"])
            .arg("--token-file")
            .arg(&token_path)
            .arg("--lock-home")
            .arg(root.join("home"))
            .arg("--data-dir")
            .arg(root.join("data"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn server");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut server = SwitchedOffServer { child, port: 0 };
    let mut line = String::new();
    reader.read_line(&mut line).expect("ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    server.port = u16::try_from(ready["port"].as_u64().expect("port")).expect("port range");
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while http(server.port, Method::GET, "/api/health", None).await.0 != StatusCode::OK {
        assert!(Instant::now() < deadline, "server did not become healthy");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server
}

#[tokio::test]
async fn switching_delete_off_refuses_new_deletes_and_still_finishes_accepted_ones() {
    let root = temp_root("delete-off");
    let server = start(&root).await;
    seed_conversation(&root, "s-accepted");
    seed_conversation(&root, "s-kept");
    let (status, body) = http(
        server.port(),
        Method::DELETE,
        "/api/sessions/s-accepted",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    server.shutdown().await;
    let unfinished =
        "SELECT COUNT(*) FROM history_purge WHERE owner_id = 's-accepted' AND done = 0";
    assert_eq!(count(&root, unfinished), 1);

    let off = start_with_delete_off(&root).await;
    let (status, body) = http(off.port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["capabilities"]["items"]["sessions.delete"],
        json!({ "state": "unavailable", "reason": "disabled" }),
        "{body}"
    );
    let (status, body) = http(off.port, Method::DELETE, "/api/sessions/s-kept", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "capability_unavailable", "{body}");
    assert_eq!(body["error"]["capability"], "sessions.delete", "{body}");
    assert_eq!(body["error"]["reason"], "disabled", "{body}");
    for sql in [
        "SELECT COUNT(*) FROM sessions WHERE id = 's-kept' AND deleted_at IS NULL",
        "SELECT COUNT(*) FROM items WHERE session_id = 's-kept'",
    ] {
        assert_eq!(count(&root, sql), 1, "{sql}");
    }

    let deadline = Instant::now() + Duration::from_secs(150);
    while count(&root, unfinished) != 0 {
        assert!(Instant::now() < deadline, "accepted delete did not finish");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert_content_purged(&root, "s-accepted");
    drop(off);
    let _ = fs::remove_dir_all(root);
}
