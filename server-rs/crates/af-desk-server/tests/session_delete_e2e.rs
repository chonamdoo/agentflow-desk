#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::Connection;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::disk_guard::{DiskGuard, StorageGate};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::host_adopt::{OfflineBackupRestoreOptions, restore_backup_offline};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::storage_maintenance_task::spawn_storage_maintenance;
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
    for table in ["items", "item_search", "turns", "threads", "events"] {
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

    assert_eq!(
        search_hits(server.port(), "q=BODY-s-gone").await,
        owned(&[("s-gone", "item-1")])
    );
    let (status, deleted) = http(server.port(), Method::DELETE, "/api/sessions/s-gone", None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(
        search_hits(server.port(), "q=BODY-s-gone").await,
        owned(&[])
    );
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
    wait_until_server_releases_database(&root).await;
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

async fn delete_conversation(port: u16, id: &str) -> (StatusCode, Value) {
    http(port, Method::DELETE, &format!("/api/sessions/{id}"), None).await
}

fn rows_not_deleted(root: &Path, id: &str) -> i64 {
    count(
        root,
        &format!("SELECT COUNT(*) FROM sessions WHERE id = '{id}' AND deleted_at IS NULL"),
    )
}

#[tokio::test]
async fn conversation_with_open_work_tasks_is_not_deleted() {
    let root = temp_root("work-tasks");
    let server = start(&root).await;
    seed_conversation(&root, "s-pm");
    seed_conversation(&root, "s-task");
    database(&root)
        .execute_batch(
            "UPDATE sessions SET role = 'pm', project_id = 'p-work' WHERE id = 's-pm';
             UPDATE sessions SET parent_session_id = 's-pm', project_id = 'p-work'
                 WHERE id = 's-task';
             INSERT INTO pm_swarm_notes
                 (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at,
                  consumed_at, created_at, updated_at)
                 VALUES ('note-1', 'p-work', 'plan', '{}', 'plan-1', 'sha',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
             INSERT INTO pm_swarm_slices
                 (slice_id, project_id, mode, state, provenance, declared_owned_paths_json,
                  plan_id, plan_sha, authorized_estop_epoch, request_id, pinned_provider,
                  pinned_model, executor, completion_kind, parent_session_id, session_id,
                  stopped_at, stop_reason, created_at, updated_at)
                 VALUES
                 ('task-1', 'p-work', 'single', 'approved', 'user', '[]', 'plan-1', 'sha', 999,
                  'plan-1:a', 'claude', 'm', 'desk_session', 'human_approval', 's-pm', NULL,
                  NULL, NULL, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'),
                 ('task-2', 'p-work', 'single', 'approved', 'user', '[]', 'plan-1', 'sha', 999,
                  'plan-1:b', 'claude', 'm', 'desk_session', 'human_approval', 's-pm', 's-task',
                  '2026-12-01T00:00:00Z', 'user', '2026-12-01T00:00:00Z',
                  '2026-12-01T00:00:00Z');",
        )
        .expect("seed work tasks");
    for id in ["s-pm", "s-task"] {
        let (status, body) = delete_conversation(server.port(), id).await;
        assert_eq!(status, StatusCode::CONFLICT, "{id}: {body}");
        assert_eq!(body["error"]["code"], "session_has_open_work", "{body}");
        assert_eq!(rows_not_deleted(&root, id), 1, "{id}");
    }

    database(&root)
        .execute_batch("UPDATE pm_swarm_slices SET state = 'withdrawn';")
        .expect("withdraw work tasks");

    let (status, body) = delete_conversation(server.port(), "s-pm").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "session_has_children", "{body}");
    for id in ["s-task", "s-pm"] {
        let (status, body) = delete_conversation(server.port(), id).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
        assert_eq!(rows_not_deleted(&root, id), 0, "{id}");
    }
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

fn maintenance_db(root: &Path) -> Arc<DeskDb> {
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open desk db");
    Arc::new(db)
}

fn start_maintenance(root: &Path, db: &Arc<DeskDb>) -> tokio::sync::watch::Sender<bool> {
    let (shutdown, stopped) = tokio::sync::watch::channel(false);
    spawn_storage_maintenance(
        Arc::clone(db),
        Arc::new(Batch4State::default()),
        Arc::new(StorageGate::default()),
        Arc::new(DiskGuard::new()),
        root.join("data"),
        stopped,
    );
    shutdown
}

fn hold_database(db: &Arc<DeskDb>) -> impl FnOnce() {
    let (locked, wait_locked) = std::sync::mpsc::channel();
    let (release, wait_release) = std::sync::mpsc::channel::<()>();
    let db = Arc::clone(db);
    let holder = std::thread::spawn(move || {
        db.with_conn(|_| {
            locked.send(()).expect("report lock");
            let _ = wait_release.recv();
            Ok(())
        })
        .expect("hold database");
    });
    wait_locked.recv().expect("database locked");
    move || {
        drop(release);
        holder.join().expect("release database");
    }
}

fn unfinished_deletes(root: &Path, id: &str) -> i64 {
    count(
        root,
        &format!("SELECT COUNT(*) FROM history_purge WHERE owner_id = '{id}' AND done = 0"),
    )
}

async fn delete_finishes(root: &Path, id: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while unfinished_deletes(root, id) != 0 {
        assert!(Instant::now() < deadline, "accepted delete did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_content_purged(root, id);
}

#[tokio::test]
async fn accepted_delete_waits_for_a_busy_database_and_then_runs() {
    let root = temp_root("busy");
    let db = maintenance_db(&root);
    seed_conversation(&root, "s-gone");
    db.delete_session("s-gone").expect("accept delete");
    let release = hold_database(&db);
    let skipped = db.run_history_purge_batch(50).expect("purge while busy");
    assert_eq!((skipped.deleted_rows, skipped.jobs_completed), (0, 0));

    let shutdown = start_maintenance(&root, &db);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(unfinished_deletes(&root, "s-gone"), 1);
    release();

    delete_finishes(&root, "s-gone").await;
    assert!(!attachment_dir(&root, "s-gone").exists());
    let _ = shutdown.send(true);
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn long_conversation_delete_finishes_in_one_round() {
    let root = temp_root("long");
    let db = maintenance_db(&root);
    seed_conversation(&root, "s-long");
    database(&root)
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 120)
             INSERT INTO items
                 (session_id, id, thread_id, turn_id, position, kind, status, data, created_at,
                  updated_at)
             SELECT 's-long', 'more-' || i, 'main', 'turn-1', i, 'message', 'completed', '{}',
                    '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z' FROM n;",
        )
        .expect("add items");
    db.delete_session("s-long").expect("accept delete");

    let shutdown = start_maintenance(&root, &db);
    delete_finishes(&root, "s-long").await;
    let _ = shutdown.send(true);
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn shutdown_stops_a_waiting_delete_and_the_next_start_finishes_it() {
    let root = temp_root("stop");
    let db = maintenance_db(&root);
    seed_conversation(&root, "s-gone");
    db.delete_session("s-gone").expect("accept delete");
    let release = hold_database(&db);

    let first = start_maintenance(&root, &db);
    tokio::time::sleep(Duration::from_millis(100)).await;
    first.send(true).expect("signal shutdown");
    tokio::time::sleep(Duration::from_millis(100)).await;
    release();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(unfinished_deletes(&root, "s-gone"), 1);

    let second = start_maintenance(&root, &db);
    delete_finishes(&root, "s-gone").await;
    let _ = second.send(true);
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn older_room_delete_does_not_hold_up_a_conversation_delete() {
    let root = temp_root("queue");
    let db = maintenance_db(&root);
    database(&root)
        .execute_batch(
            "INSERT INTO history_purge
                 (kind, owner_id, cursor_seq, requested_ms, done, finished_ms)
             VALUES ('room', 'room-old', -1, 1, 0, NULL);",
        )
        .expect("queue older room delete");
    seed_conversation(&root, "s-gone");
    db.delete_session("s-gone").expect("accept delete");

    let shutdown = start_maintenance(&root, &db);
    delete_finishes(&root, "s-gone").await;
    assert_eq!(unfinished_deletes(&root, "room-old"), 1);
    db.run_history_purge_batch(50).expect("room purge batch");
    assert_eq!(unfinished_deletes(&root, "room-old"), 0);
    let _ = shutdown.send(true);
    let _ = fs::remove_dir_all(root);
}

async fn start_after_first_purge_round(root: &Path) -> RunningServer {
    let db = maintenance_db(root);
    seed_conversation(root, "s-before");
    db.delete_session("s-before").expect("accept delete");
    drop(db);
    let server = start(root).await;
    delete_finishes(root, "s-before").await;
    server
}

async fn wait_until_server_releases_database(root: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let released = {
            let conn = database(root);
            conn.execute_batch("PRAGMA busy_timeout = 0;")
                .expect("set busy timeout");
            conn.query_row("PRAGMA journal_mode = DELETE", [], |row| {
                row.get::<_, String>(0)
            })
            .is_ok_and(|mode| mode == "delete")
                && conn.execute_batch("PRAGMA journal_mode = WAL;").is_ok()
        };
        if released {
            return;
        }
        assert!(Instant::now() < deadline, "server kept the database open");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn said_rows(id: &str) -> String {
    format!(
        "INSERT INTO items
             (session_id, id, thread_id, turn_id, position, kind, status, data, created_at,
              updated_at)
             VALUES
             ('{id}', 'item-said', 'main', 'turn-1', 1, 'user_message', 'completed',
              '{{\"input\":{{\"origin\":\"owner\",\"text\":\"SEARCHWORD said in {id}\"}}}}',
              '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'),
             ('{id}', 'item-raw', 'main', 'turn-1', 2, 'user_message', 'completed',
              '{{\"text\":\"SEARCHWORD unindexed in {id}\"}}',
              '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO item_search (session_id, item_id, text)
             VALUES ('{id}', 'item-said', 'SEARCHWORD said in {id}');"
    )
}

fn owned(pairs: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    pairs
        .iter()
        .map(|(session, item)| ((*session).to_owned(), (*item).to_owned()))
        .collect()
}

async fn search_hits(port: u16, query: &str) -> BTreeSet<(String, String)> {
    let path = format!("/api/search/transcripts?{query}");
    let (status, body) = http(port, Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| {
            (
                hit["sessionId"].as_str().expect("sessionId").to_owned(),
                hit["itemId"].as_str().expect("itemId").to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn accepted_delete_is_not_searchable_before_the_purge_runs() {
    let root = temp_root("search");
    fs::write(
        root.join("data").join("settings.json"),
        r#"{"sessions":{"conversationQuote":true}}"#,
    )
    .expect("settings");
    let server = start_after_first_purge_round(&root).await;
    for id in ["s-gone", "s-kept"] {
        seed_conversation(&root, id);
        database(&root)
            .execute_batch(&said_rows(id))
            .expect("add searchable messages");
    }
    let everything = owned(&[
        ("s-gone", "item-said"),
        ("s-gone", "item-raw"),
        ("s-kept", "item-said"),
        ("s-kept", "item-raw"),
    ]);
    assert_eq!(search_hits(server.port(), "q=SEARCHWORD").await, everything);
    assert_eq!(
        search_hits(server.port(), "q=SEARCHWORD&speaker=owner").await,
        owned(&[("s-gone", "item-said"), ("s-kept", "item-said")])
    );

    let (status, deleted) = http(server.port(), Method::DELETE, "/api/sessions/s-gone", None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");

    let kept = owned(&[("s-kept", "item-said"), ("s-kept", "item-raw")]);
    assert_eq!(search_hits(server.port(), "q=SEARCHWORD").await, kept);
    assert_eq!(
        search_hits(server.port(), "q=SEARCHWORD&includeArchived=true").await,
        kept
    );
    assert_eq!(
        search_hits(server.port(), "q=SEARCHWORD&speaker=owner").await,
        owned(&[("s-kept", "item-said")])
    );
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM items WHERE session_id = 's-gone'"
        ),
        3
    );
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn accepted_delete_hides_recorded_file_changes_before_the_purge_runs() {
    let root = temp_root("diff");
    let server = start_after_first_purge_round(&root).await;
    for id in ["s-gone", "s-kept"] {
        seed_conversation(&root, id);
        database(&root)
            .execute_batch(&format!(
                "INSERT INTO items
                     (session_id, id, thread_id, turn_id, position, kind, status, data,
                      created_at, updated_at)
                     VALUES ('{id}', 'item-patch', 'main', 'turn-1', 1, 'assistant_message',
                             'completed',
                             '{{\"fileEvidence\":{{\"files\":[{{\"path\":\"a.rs\",\"state\":\"applied\",\"action\":\"edit\",\"patch\":\"@@ -1 +1 @@\\n+PATCH-{id}\"}}]}}}}',
                             '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');"
            ))
            .expect("add file evidence");
    }
    let scopes = [
        json!({ "kind": "session" }),
        json!({ "kind": "turn", "turnId": "turn-1" }),
    ];
    for scope in &scopes {
        let (status, body) = http(
            server.port(),
            Method::POST,
            "/api/sessions/s-gone/diff",
            Some(scope.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.to_string().contains("PATCH-s-gone"), "{body}");
    }

    let (status, deleted) = http(server.port(), Method::DELETE, "/api/sessions/s-gone", None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");

    for scope in &scopes {
        let (status, body) = http(
            server.port(),
            Method::POST,
            "/api/sessions/s-gone/diff",
            Some(scope.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert!(!body.to_string().contains("PATCH-s-gone"), "{body}");
        let (status, body) = http(
            server.port(),
            Method::POST,
            "/api/sessions/s-kept/diff",
            Some(scope.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.to_string().contains("PATCH-s-kept"), "{body}");
    }
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM items WHERE session_id = 's-gone'"
        ),
        2
    );
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}
