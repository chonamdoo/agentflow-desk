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
use af_desk_server::server::{RunningServer, spawn_server_without_af_projector};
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
    fs::create_dir_all(dir.join("xdg-state")).expect("create xdg state");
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
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server_without_af_projector(config, None)
        .await
        .expect("spawn server")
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
    let hash = af_desk_db::write::sha256_lower_hex(id.as_bytes());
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
             VALUES ('blob-{id}', 'chat-attachments/sessions-v2/{hash}/note.txt', 'chat_attachment',
                     9999999999999, 1);
         INSERT INTO blob_pin (blob_id, kind, owner_id, created_at)
             VALUES ('blob-{id}', 'chat_message', '{id}', 1);"
    )
}

fn attachment_dir(root: &Path, id: &str) -> PathBuf {
    root.join("data")
        .join("chat-attachments")
        .join("sessions-v2")
        .join(af_desk_db::write::sha256_lower_hex(id.as_bytes()))
}

fn seed_conversation(root: &Path, id: &str) {
    let conn = database(root);
    conn.execute_batch(&format!(
        "{}{}",
        session_row(id, "NULL", "idle"),
        content_rows(id)
    ))
    .expect("seed conversation");
    af_desk_db::write_sessions::sync_item_search_by_id_on_conn(&conn, id, "item-1")
        .expect("index conversation");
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
    database(&root)
        .execute_batch(
            "INSERT INTO session_schedules
                 (id, session_id, state, revision, title, prompt_md, schedule_json, autonomy,
                  elevation_grant, next_slot_ms, created_at_ms, updated_at_ms)
             VALUES ('ss-kept', 's-kept', 'active', 'r1', 't', 'p', '{}', 'read_only', 'none',
                     9999999999999, 1, 1);",
        )
        .expect("seed schedule");
    let legacy_gone = root
        .join("data")
        .join("chat-attachments")
        .join("sessions")
        .join("s-gone");
    fs::create_dir_all(&legacy_gone).expect("legacy gone dir");
    fs::write(legacy_gone.join("secret.txt"), b"legacy-owner").expect("legacy secret");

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
    assert_eq!(
        fs::read(legacy_gone.join("secret.txt")).expect("legacy secret intact"),
        b"legacy-owner"
    );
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
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM session_schedules
             WHERE state = 'paused' AND pause_reason = 'host_restored'"
        ),
        1
    );

    finish_purge(&root);
    assert_content_purged(&root, "s-gone");
    let server = start(&root).await;
    assert_not_reachable(server.port(), "s-gone").await;
    let (status, kept) = http(server.port(), Method::GET, "/api/sessions/s-kept", None).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

fn seed_runs(root: &Path, runs: &str) {
    Connection::open(root.join("data").join("projection.db"))
        .expect("open projection")
        .execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS projects (id TEXT, path TEXT, kit_json TEXT);
             CREATE TABLE IF NOT EXISTS runs
                 (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT,
                  row_json TEXT);
             CREATE TABLE IF NOT EXISTS cards
                 (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT,
                  request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
             CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
             INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES {runs};"
        ))
        .expect("seed projection");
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
            "UPDATE sessions SET project_id = 'p-run', af_run = 'run-1' WHERE id = 's-bound';",
            "session_has_af_run",
        ),
        ("s-parent", "", "session_has_children"),
    ];
    seed_runs(&root, "('p-run', 'run-1', 'o', 'WORKING', 'live', '{}')");
    for (id, setup, _) in cases {
        seed_conversation(&root, id);
        database(&root).execute_batch(setup).expect("setup case");
    }
    database(&root)
        .execute_batch(&session_row("s-child", "'s-parent'", "idle"))
        .expect("seed child");
    seed_conversation(&root, "s-origin");
    let derived = [
        (
            "s-fork",
            "s-origin",
            r#"{"sessionId":"s-origin","checkpoint":null,"kind":"fork"}"#,
        ),
        (
            "s-side",
            "s-origin",
            r#"{"sessionId":"s-origin","checkpoint":null,"kind":"side_chat"}"#,
        ),
        ("s-old-fork", "s-origin", "s-origin"),
        (
            "s-beside-task",
            "s-parent",
            r#"{"sessionId":"s-parent","checkpoint":null,"kind":"side_chat"}"#,
        ),
    ];
    for (id, parent, forked_from) in derived {
        seed_conversation(&root, id);
        change(
            &root,
            &format!(
                "UPDATE sessions SET parent_session_id = '{parent}', forked_from = '{forked_from}'
                 WHERE id = '{id}';"
            ),
        );
    }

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
    let (status, body) = delete(server.port(), "s-origin").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (id, _, _) in derived {
        let path = format!("/api/sessions/{id}");
        let (status, body) = http(server.port(), Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

async fn delete(port: u16, id: &str) -> (StatusCode, Value) {
    http(port, Method::DELETE, &format!("/api/sessions/{id}"), None).await
}

fn change(root: &Path, sql: &str) {
    database(root).execute_batch(sql).expect("change rows");
}

async fn refusal(port: u16, root: &Path, id: &str) -> Value {
    let (status, body) = delete(port, id).await;
    assert_eq!(status, StatusCode::CONFLICT, "{id}: {body}");
    let kept = format!("SELECT COUNT(*) FROM sessions WHERE id = '{id}' AND deleted_at IS NULL");
    assert_eq!(count(root, &kept), 1, "{id}");
    body["error"]["code"].clone()
}

#[tokio::test]
async fn conversation_with_open_server_work_is_not_deleted() {
    let root = temp_root("server-work");
    let server = start(&root).await;
    for id in ["s-check", "s-resume", "s-pm", "s-task"] {
        seed_conversation(&root, id);
    }
    change(
        &root,
        "UPDATE sessions SET role = 'pm', project_id = 'p-work' WHERE id = 's-pm';
         UPDATE sessions SET parent_session_id = 's-pm', project_id = 'p-work'
             WHERE id = 's-task';
         INSERT INTO completion_check_chains
             (id, project_id, session_id, origin_turn_id, state, commands_hash, estop_epoch,
              origin_elevation_grant, origin_autonomy, created_at, updated_at)
             VALUES ('chain-1', 'p-work', 's-check', 'turn-1', 'check_pending', 'h', 0, 'owner',
                     'auto', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO session_limit_resumes
             (session_id, failed_turn_id, resume_at, estop_epoch, provider, provenance)
             VALUES ('s-resume', 'turn-1', '2099-01-01T00:00:00Z', 0, 'never-seen-provider',
                     'user');
         INSERT INTO pm_swarm_notes
             (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at, consumed_at,
              created_at, updated_at)
             VALUES ('note-1', 'p-work', 'plan', '{}', 'plan-1', 'sha', '2026-12-01T00:00:00Z',
                     '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO pm_swarm_slices
             (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id,
              plan_sha, authorized_estop_epoch, request_id, pinned_provider, pinned_model,
              executor, completion_kind, parent_session_id, session_id, stopped_at, stop_reason,
              created_at, updated_at)
             VALUES
             ('task-1', 'p-work', 'single', 'approved', 'user', '[]', 'plan-1', 'sha', 999,
              'plan-1:a', 'claude', 'm', 'desk_session', 'human_approval', 's-pm', NULL, NULL,
              NULL, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'),
             ('task-2', 'p-work', 'single', 'approved', 'user', '[]', 'plan-1', 'sha', 999,
              'plan-1:b', 'claude', 'm', 'desk_session', 'human_approval', 's-pm', 's-task',
              '2026-12-01T00:00:00Z', 'user', '2026-12-01T00:00:00Z',
              '2026-12-01T00:00:00Z');",
    );

    let port = server.port();
    assert_eq!(
        refusal(port, &root, "s-check").await,
        "session_has_running_check"
    );
    assert_eq!(
        refusal(port, &root, "s-resume").await,
        "session_has_scheduled_resume"
    );
    assert_eq!(refusal(port, &root, "s-pm").await, "session_has_open_work");
    assert_eq!(
        refusal(port, &root, "s-task").await,
        "session_has_open_work"
    );

    change(
        &root,
        "UPDATE completion_check_chains
             SET state = 'reported', status = 'not_run', stopped_by = 'cancel';
         UPDATE session_limit_resumes SET resume_at = NULL, reason = 'stopped';
         UPDATE pm_swarm_slices SET stopped_at = '2026-12-01T00:00:00Z', stop_reason = 'user'
             WHERE slice_id = 'task-1';",
    );
    assert_eq!(refusal(port, &root, "s-pm").await, "session_has_open_work");
    assert_eq!(
        refusal(port, &root, "s-task").await,
        "session_has_open_work"
    );
    change(&root, "UPDATE pm_swarm_slices SET state = 'withdrawn';");
    assert_eq!(refusal(port, &root, "s-pm").await, "session_has_children");
    for id in ["s-check", "s-resume", "s-task", "s-pm"] {
        let (status, body) = delete(server.port(), id).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
    assert_eq!(
        count(&root, "SELECT COUNT(*) FROM session_limit_resumes"),
        0
    );
    assert_eq!(
        count(&root, "SELECT COUNT(*) FROM completion_check_chains"),
        1
    );
    server.shutdown().await;

    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open desk db");
    assert!(db.list_pm_work_parents().expect("work parents").is_empty());
    db.close().expect("close desk db");
    let _ = fs::remove_dir_all(root);
}

fn git(folder: &Path, args: &[&str]) -> String {
    let output = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

async fn input_tokens(port: u16) -> Value {
    let (status, report) = http(
        port,
        Method::GET,
        "/api/usage/report?from=2026-12-01&to=2026-12-31",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    report["totals"]["inputTokens"].clone()
}

#[tokio::test]
async fn deletion_keeps_usage_totals_run_records_and_unsaved_work() {
    let root = temp_root("kept");
    let server = start(&root).await;
    seed_conversation(&root, "s-work");

    let folder = root.join("work");
    fs::create_dir_all(folder.join(".agent-flow")).expect("work folder");
    git(&folder, &["init", "-q"]);
    fs::write(folder.join("done.txt"), "committed").expect("write");
    git(&folder, &["add", "done.txt"]);
    git(&folder, &["commit", "-q", "-m", "not pushed"]);
    fs::write(folder.join("done.txt"), "changed").expect("write");
    fs::write(folder.join("new.txt"), "untracked").expect("write");
    fs::write(folder.join(".agent-flow").join("events.jsonl"), "{}\n").expect("ledger");
    let unsaved = git(&folder, &["status", "--porcelain"]);

    change(
        &root,
        &format!(
            "UPDATE sessions SET project_id = 'p-work', cwd = '{folder}',
                 worktree_path = '{folder}', worktree_origin = 'desk_created'
                 WHERE id = 's-work';
             UPDATE usage_ledger SET input_tokens = 321 WHERE session_id = 's-work';
             INSERT INTO automation_runs
                 (id, automation_id, status, triggered_by, started_by, purpose, work_key, scope,
                  session_id, started_at)
                 VALUES ('run-1', 'auto-1', 'success', 'schedule', 'user', 'p', 'k', 'write',
                         's-work', '2026-12-01T00:00:00Z');",
            folder = folder.display()
        ),
    );
    assert_eq!(input_tokens(server.port()).await, 321);

    let (status, body) = delete(server.port(), "s-work").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["worktree"]["removed"], false);
    assert_eq!(body["worktree"]["reason"], "kept_on_delete");
    assert_eq!(input_tokens(server.port()).await, 321);
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM automation_runs WHERE session_id = 's-work'"
        ),
        1
    );
    server.shutdown().await;

    finish_purge(&root);
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open desk db");
    assert!(
        !db.begin_worktree_retirement_sweep("9999-01-01T00:00:00Z")
            .expect("sweep")
    );
    db.close().expect("close desk db");
    assert_eq!(git(&folder, &["status", "--porcelain"]), unsaved);
    assert_eq!(git(&folder, &["rev-list", "--count", "HEAD"]).trim(), "1");
    assert_eq!(
        fs::read_to_string(folder.join(".agent-flow").join("events.jsonl")).expect("ledger"),
        "{}\n"
    );
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn deletion_cleans_only_session_checkpoint_refs_and_ignores_missing_repo() {
    let root = temp_root("cp-cleanup");
    let server = start(&root).await;
    seed_conversation(&root, "s-del");
    seed_conversation(&root, "s-missing");

    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("f.txt"), "v1").expect("write v1");
    git(&repo, &["add", "f.txt"]);
    git(&repo, &["commit", "-q", "-m", "v1"]);
    let sha1 = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
    fs::write(repo.join("f.txt"), "v2").expect("write v2");
    git(&repo, &["add", "f.txt"]);
    git(&repo, &["commit", "-q", "-m", "v2"]);
    let sha2 = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();

    let target_0 = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s-del", 0);
    let target_orphan = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s-del", 1);
    let other_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s-other", 0);
    let prefix_twin = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s-del2", 0);
    let user_branch = "refs/heads/s-del";
    git(&repo, &["update-ref", &target_0, &sha1]);
    git(&repo, &["update-ref", &target_orphan, &sha2]);
    git(&repo, &["update-ref", &other_ref, &sha1]);
    git(&repo, &["update-ref", &prefix_twin, &sha1]);
    git(&repo, &["update-ref", user_branch, &sha1]);

    let missing_repo = root.join("already-deleted-repo");
    change(
        &root,
        &format!(
            "UPDATE sessions SET cwd = '{repo}', worktree_path = NULL WHERE id = 's-del';
             UPDATE sessions SET cwd = '{missing}', worktree_path = '{missing}' WHERE id = 's-missing';
             INSERT INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at)
                 VALUES
                 ('s-del', 0, '{target_0}', '{sha1}', 'turn-1', '2026-12-01T00:00:00Z'),
                 ('s-del', 99, 'refs/heads/main', '{sha2}', NULL, '2026-12-01T00:00:00Z'),
                 ('s-del', 100, '{other_ref}', '{sha1}', NULL, '2026-12-01T00:00:00Z');",
            repo = repo.display(),
            missing = missing_repo.display()
        ),
    );

    let (status, body) = delete(server.port(), "s-del").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let refs = git(
        &repo,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    );
    assert!(
        !refs.contains(&format!("{target_0} ")),
        "target_0 leaked: {refs}"
    );
    assert!(
        !refs.contains(&format!("{target_orphan} ")),
        "orphan ref leaked: {refs}"
    );
    assert!(
        refs.contains(&format!("{other_ref} {sha1}")),
        "other session ref disturbed: {refs}"
    );
    assert!(
        refs.contains(&format!("{prefix_twin} {sha1}")),
        "prefix twin ref disturbed: {refs}"
    );
    assert!(
        refs.contains(&format!("refs/heads/main {sha2}")),
        "main branch disturbed: {refs}"
    );
    assert!(
        refs.contains(&format!("{user_branch} {sha1}")),
        "user branch disturbed: {refs}"
    );

    let (missing_status, missing_body) = delete(server.port(), "s-missing").await;
    assert_eq!(missing_status, StatusCode::OK, "{missing_body}");
    assert_eq!(missing_body["ok"], true);

    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn deletion_of_removed_worktree_cleans_shared_repo_checkpoint_refs() {
    let root = temp_root("wt-removed-cp");
    let server = start(&root).await;
    seed_conversation(&root, "s-wt");

    let main_repo = root.join("main-repo");
    fs::create_dir_all(&main_repo).expect("main repo dir");
    git(&main_repo, &["init", "-q", "-b", "main"]);
    fs::write(main_repo.join("f.txt"), "base").expect("write base");
    git(&main_repo, &["add", "f.txt"]);
    git(&main_repo, &["commit", "-q", "-m", "base"]);
    let sha = git(&main_repo, &["rev-parse", "HEAD"]).trim().to_string();

    let wt_dir = root.join("wt-session");
    git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "wt-branch",
            &wt_dir.to_string_lossy(),
        ],
    );
    let wt_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s-wt", 0);
    let other_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s-keep", 0);
    git(&wt_dir, &["update-ref", &wt_ref, &sha]);
    git(&wt_dir, &["update-ref", &other_ref, &sha]);
    git(
        &main_repo,
        &["worktree", "remove", "--force", &wt_dir.to_string_lossy()],
    );
    assert!(!wt_dir.exists());

    change(
        &root,
        &format!(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-wt', 'repo', 'wt-proj', 'wt-proj', '{main_repo}',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
             UPDATE sessions
                 SET project_id = 'p-wt', cwd = '{wt_dir}', worktree_path = '{wt_dir}'
                 WHERE id = 's-wt';
             INSERT INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at)
                 VALUES ('s-wt', 0, '{wt_ref}', '{sha}', 'turn-1', '2026-12-01T00:00:00Z');",
            main_repo = main_repo.display(),
            wt_dir = wt_dir.display()
        ),
    );

    let (status, body) = delete(server.port(), "s-wt").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let refs = git(
        &main_repo,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    );
    assert!(
        !refs.contains(&format!("{wt_ref} ")),
        "wt ref leaked: {refs}"
    );
    assert!(
        refs.contains(&format!("{other_ref} {sha}")),
        "other ref disturbed: {refs}"
    );
    assert!(
        refs.contains(&format!("refs/heads/main {sha}")),
        "main branch disturbed: {refs}"
    );
    assert!(
        refs.contains(&format!("refs/heads/wt-branch {sha}")),
        "wt branch disturbed: {refs}"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn deletion_of_dot_session_preserves_underscore_session_checkpoint_refs() {
    let root = temp_root("dot-vs-under");
    let server = start(&root).await;
    seed_conversation(&root, "s.1");
    seed_conversation(&root, "s_1");

    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("f.txt"), "base").expect("write base");
    git(&repo, &["add", "f.txt"]);
    git(&repo, &["commit", "-q", "-m", "base"]);

    let dot_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s.1", 0);
    let under_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref("s_1", 0);
    assert_ne!(dot_ref, under_ref);
    let dot_sha = git(
        &repo,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-m",
            "AgentFlow checkpoint 0\n\nSession: s.1\n",
        ],
    )
    .trim()
    .to_string();
    let under_sha = git(
        &repo,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-m",
            "AgentFlow checkpoint 0\n\nSession: s_1\n",
        ],
    )
    .trim()
    .to_string();
    git(&repo, &["update-ref", &dot_ref, &dot_sha]);
    git(&repo, &["update-ref", &under_ref, &under_sha]);

    change(
        &root,
        &format!(
            "UPDATE sessions SET cwd = '{repo}', worktree_path = NULL WHERE id IN ('s.1', 's_1');
             INSERT INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at)
                 VALUES
                 ('s.1', 0, '{dot_ref}', '{dot_sha}', 'turn-1', '2026-12-01T00:00:00Z'),
                 ('s_1', 0, '{under_ref}', '{under_sha}', 'turn-1', '2026-12-01T00:00:00Z');",
            repo = repo.display()
        ),
    );

    let (status, body) = delete(server.port(), "s.1").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let refs = git(
        &repo,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    );
    assert!(
        !refs.contains(&format!("{dot_ref} ")),
        "dot ref leaked: {refs}"
    );
    assert!(
        refs.contains(&format!("{under_ref} {under_sha}")),
        "underscore ref disturbed: {refs}"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn deletion_of_underscore_session_preserves_dot_session_legacy_ref() {
    let root = temp_root("under-vs-dot-legacy");
    let server = start(&root).await;
    seed_conversation(&root, "s.1");
    seed_conversation(&root, "s_1");

    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("f.txt"), "base").expect("write base");
    git(&repo, &["add", "f.txt"]);
    git(&repo, &["commit", "-q", "-m", "base"]);

    let legacy_dot_ref = "refs/codeden/checkpoints/s_1/0";
    let under_ref = "refs/codeden/checkpoints/s_1/1";
    let dot_sha = git(
        &repo,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-m",
            "AgentFlow checkpoint 0\n\nSession: s.1\n",
        ],
    )
    .trim()
    .to_string();
    let under_sha = git(
        &repo,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-m",
            "AgentFlow checkpoint 1\n\nSession: s_1\n",
        ],
    )
    .trim()
    .to_string();
    git(&repo, &["update-ref", legacy_dot_ref, &dot_sha]);
    git(&repo, &["update-ref", under_ref, &under_sha]);

    change(
        &root,
        &format!(
            "UPDATE sessions SET cwd = '{repo}', worktree_path = NULL WHERE id IN ('s.1', 's_1');
             INSERT INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at)
                 VALUES
                 ('s.1', 0, '{legacy_dot_ref}', '{dot_sha}', 'turn-1', '2026-12-01T00:00:00Z'),
                 ('s_1', 1, '{under_ref}', '{under_sha}', 'turn-1', '2026-12-01T00:00:00Z');",
            repo = repo.display()
        ),
    );

    let (status, body) = delete(server.port(), "s_1").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let refs = git(
        &repo,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    );
    assert!(
        !refs.contains(&format!("{under_ref} ")),
        "underscore ref leaked: {refs}"
    );
    assert!(
        refs.contains(&format!("{legacy_dot_ref} {dot_sha}")),
        "live dot session legacy ref disturbed: {refs}"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn conversation_bound_to_a_run_is_deleted_only_when_the_run_is_over() {
    let root = temp_root("bound-run");
    let server = start(&root).await;
    seed_runs(
        &root,
        "('p-run', 'run-live', 'o', 'WORKING', 'live', '{}'),
         ('p-run', 'run-held', 'o', 'WAITING', 'held', '{}'),
         ('p-run', 'run-done', 'o', 'DONE', 'done', '{}'),
         ('p-run', 'run-aborted', 'o', 'ABORTED', 'aborted', '{}')",
    );
    let cases = [
        ("s-live", "run-live"),
        ("s-held", "run-held"),
        ("s-unseen", "run-unseen"),
        ("s-done", "run-done"),
        ("s-aborted", "run-aborted"),
    ];
    for (id, run) in cases {
        seed_conversation(&root, id);
        change(
            &root,
            &format!(
                "UPDATE sessions SET project_id = 'p-run', af_run = '{run}', status = 'archived',
                     archived_at = '2026-12-01T00:00:00Z' WHERE id = '{id}';"
            ),
        );
    }

    let port = server.port();
    assert_eq!(refusal(port, &root, "s-live").await, "session_has_af_run");
    assert_eq!(refusal(port, &root, "s-held").await, "session_has_af_run");
    assert_eq!(
        refusal(port, &root, "s-unseen").await,
        "session_af_run_unverified"
    );
    seed_conversation(&root, "s-unbound");
    change(
        &root,
        r#"UPDATE sessions SET project_id = 'p-run', start_meta = '{"af_run":"run-live"}'
           WHERE id = 's-unbound';"#,
    );
    let claimed = "af:p-run:card:kind";
    seed_conversation(&root, claimed);
    change(
        &root,
        &format!(
            "UPDATE sessions SET project_id = 'p-run', start_meta = '{{\"af_run\":\"run-done\"}}'
                 WHERE id = '{claimed}';"
        ),
    );
    assert_eq!(
        refusal(port, &root, claimed).await,
        "session_af_run_unverified"
    );
    for id in ["s-done", "s-aborted", "s-unbound"] {
        let (status, body) = delete(port, id).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

async fn archive(port: u16, id: &str) {
    let (status, body) = http(
        port,
        Method::POST,
        &format!("/api/sessions/{id}/archive"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{id}: {body}");
}

const PM_PLAN_NOTE: &str =
    "UPDATE sessions SET role = 'pm', project_id = 'p-work' WHERE id = 's-pm';
     INSERT INTO pm_swarm_notes
         (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at, consumed_at,
          created_at, updated_at)
         VALUES ('note-1', 'p-work', 'plan', '{}', 'plan-1', 'sha', '2026-12-01T00:00:00Z',
                 '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');";

fn work_slice(id: &str, state: &str, epoch: i64, parent: &str, session: &str) -> String {
    format!(
        "INSERT INTO pm_swarm_slices
             (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id,
              plan_sha, authorized_estop_epoch, request_id, pinned_provider, pinned_model,
              executor, completion_kind, parent_session_id, session_id, created_at, updated_at)
             VALUES ('{id}', 'p-work', 'single', '{state}', 'user', '[]', 'plan-1', 'sha', {epoch},
                     'plan-1:{id}', 'claude', 'm', 'desk_session', 'human_approval', '{parent}',
                     {session}, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');"
    )
}

#[tokio::test]
async fn a_conversation_whose_run_cannot_be_checked_can_be_archived_but_not_deleted() {
    let root = temp_root("unverified");
    let server = start(&root).await;
    let ids = ["s-gone-run", "af:p-gone:card:kind"];
    for id in ids {
        seed_conversation(&root, id);
    }
    change(
        &root,
        "UPDATE sessions SET project_id = 'p-gone', af_run = 'run-gone' WHERE id = 's-gone-run';",
    );
    assert!(!root.join("data").join("projection.db").exists());

    let port = server.port();
    for id in ids {
        assert_eq!(refusal(port, &root, id).await, "session_af_run_unverified");
        archive(port, id).await;
        assert_eq!(refusal(port, &root, id).await, "session_af_run_unverified");
        assert_eq!(
            count(
                &root,
                &format!(
                    "SELECT COUNT(*) FROM sessions WHERE id = '{id}' AND archived_at IS NOT NULL"
                )
            ),
            1
        );
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn archiving_closes_a_scheduled_resume_and_the_conversation_can_then_be_deleted() {
    let root = temp_root("resume-archive");
    let server = start(&root).await;
    seed_conversation(&root, "s-resume");
    change(
        &root,
        "INSERT INTO session_limit_resumes
             (session_id, failed_turn_id, resume_at, estop_epoch, provider, provenance)
             VALUES ('s-resume', 'turn-1', '2099-01-01T00:00:00Z', 0, 'never-seen-provider',
                     'user');",
    );

    let port = server.port();
    assert_eq!(
        refusal(port, &root, "s-resume").await,
        "session_has_scheduled_resume"
    );
    archive(port, "s-resume").await;
    let scheduled = "SELECT COUNT(*) FROM session_limit_resumes WHERE resume_at IS NOT NULL";
    assert_eq!(count(&root, scheduled), 0);
    let (status, body) = http(
        port,
        Method::POST,
        "/api/sessions/s-resume/unarchive",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(count(&root, scheduled), 0);
    let (status, body) = delete(port, "s-resume").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn several_unfinished_things_are_refused_until_each_one_is_ended() {
    let root = temp_root("several");
    let server = start(&root).await;
    seed_conversation(&root, "s-many");
    change(
        &root,
        "INSERT INTO queued_messages (id, session_id, input, created_at)
             VALUES ('q-many', 's-many', '{}', '2026-12-01T00:00:00Z');
         INSERT INTO inbox_items
             (id, kind, status, title, session_id, request_id, created_at, updated_at)
             VALUES ('inbox-many', 'approval', 'open', 'ask', 's-many', 'req-many',
                     '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO completion_check_chains
             (id, project_id, session_id, origin_turn_id, state, commands_hash, estop_epoch,
              origin_elevation_grant, origin_autonomy, created_at, updated_at)
             VALUES ('chain-many', 'p-work', 's-many', 'turn-1', 'check_pending', 'h', 0, 'owner',
                     'auto', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
         INSERT INTO session_limit_resumes
             (session_id, failed_turn_id, resume_at, estop_epoch, provider, provenance)
             VALUES ('s-many', 'turn-1', '2099-01-01T00:00:00Z', 0, 'never-seen-provider',
                     'user');",
    );

    let port = server.port();
    assert_eq!(
        refusal(port, &root, "s-many").await,
        "session_has_queued_messages"
    );
    let (status, body) = http(
        port,
        Method::DELETE,
        "/api/sessions/s-many/queue/q-many",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        refusal(port, &root, "s-many").await,
        "session_has_pending_approval"
    );
    change(&root, "UPDATE inbox_items SET status = 'resolved';");
    assert_eq!(
        refusal(port, &root, "s-many").await,
        "session_has_running_check"
    );
    change(
        &root,
        "UPDATE completion_check_chains
             SET state = 'reported', status = 'not_run', stopped_by = 'cancel';",
    );
    assert_eq!(
        refusal(port, &root, "s-many").await,
        "session_has_scheduled_resume"
    );
    archive(port, "s-many").await;
    let (status, body) = delete(port, "s-many").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_that_starts_while_a_delete_waits_to_write_is_still_seen() {
    let root = temp_root("late-work");
    let server = start(&root).await;
    for id in ["s-late", "s-pm"] {
        seed_conversation(&root, id);
    }
    change(&root, PM_PLAN_NOTE);
    let cases = [
        (
            "s-late",
            "INSERT INTO queued_messages (id, session_id, input, created_at)
                 VALUES ('q-late', 's-late', '{}', '2026-12-01T00:00:00Z');"
                .to_string(),
            "session_has_queued_messages",
        ),
        (
            "s-pm",
            work_slice("task-late", "approved", 999, "s-pm", "NULL"),
            "session_has_open_work",
        ),
    ];
    for (id, new_work, code) in cases {
        let writer = database(&root);
        writer
            .execute_batch("BEGIN IMMEDIATE;")
            .expect("hold the write lock");
        let port = server.port();
        let waiting = tokio::spawn(async move { delete(port, id).await });
        tokio::time::sleep(Duration::from_millis(700)).await;
        writer
            .execute_batch(&format!("{new_work} COMMIT;"))
            .expect("commit the new work");
        let (status, body) = waiting.await.expect("delete request");
        assert_eq!(status, StatusCode::CONFLICT, "{id}: {body}");
        assert_eq!(body["error"]["code"], code, "{body}");
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn a_withdrawn_task_is_let_go_and_a_resumable_failure_still_holds() {
    let root = temp_root("finished-work");
    let server = start(&root).await;
    for id in ["s-pm", "s-failed", "s-gone-pm"] {
        seed_conversation(&root, id);
    }
    change(
        &root,
        &format!(
            "{PM_PLAN_NOTE}
             UPDATE sessions SET role = 'pm', project_id = 'p-work' WHERE id = 's-gone-pm';
             UPDATE sessions SET parent_session_id = 's-pm' WHERE id = 's-failed';
             UPDATE turns SET status = 'failed' WHERE session_id = 's-failed';
             {withdrawn}
             {failed}",
            withdrawn = work_slice("task-withdrawn", "withdrawn", 0, "s-gone-pm", "NULL"),
            failed = work_slice("task-failed", "submitted", 0, "s-pm", "'s-failed'"),
        ),
    );

    let port = server.port();
    assert_eq!(
        refusal(port, &root, "s-failed").await,
        "session_has_open_work"
    );
    assert_eq!(refusal(port, &root, "s-pm").await, "session_has_open_work");
    let (status, body) = delete(port, "s-gone-pm").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

fn board_run(id: &str, state: &str, desired: &str) -> (Value, Value) {
    let origin = format!("card:{id}");
    let card = json!({ "key": origin, "origin": origin, "card_state": state, "run": id });
    let run = json!({
        "run": id, "origin": origin, "desired": desired, "card_state": state,
        "provider": "claude", "worktree": "/tmp"
    });
    (card, run)
}

fn write_board(root: &Path, runs: &[(&str, &str, &str)]) {
    let (cards, runs): (Vec<Value>, Vec<Value>) = runs
        .iter()
        .map(|(id, state, desired)| board_run(id, state, desired))
        .unzip();
    let board = json!({
        "schema": "af-board/1",
        "projects": [{
            "id": "p-work",
            "path": root.join("p-work").display().to_string(),
            "cards": cards,
            "runs": runs,
        }],
        "global": {}
    });
    fs::write(root.join("board.json"), board.to_string()).expect("write board");
}

fn install_fake_af(root: &Path) {
    let script = root.join("fake-af.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\ncase \"${{1:-}}\" in\n  state-root) printf '{{\"resolved\":\"{0}/state-root\",\"source\":\"env\"}}\\n' ;;\n  status) cat \"{0}/board.json\" ;;\nesac\n",
            root.display()
        ),
    )
    .expect("write fake af");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        root.join("data").join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": script.display().to_string() } }).to_string(),
    )
    .expect("tools lock");
}

#[tokio::test]
async fn a_checks_run_holds_until_the_board_says_it_ended() {
    let root = temp_root("checks-run");
    fs::create_dir_all(root.join("p-work")).expect("project folder");
    install_fake_af(&root);
    let server = start(&root).await;
    let ids = [
        "s-pm-live",
        "s-pm-paused",
        "s-pm-done",
        "s-pm-aborted",
        "s-pm-failed",
        "s-pm-withdrawn",
    ];
    for id in ids {
        seed_conversation(&root, id);
        change(
            &root,
            &format!("UPDATE sessions SET role = 'pm', project_id = 'p-work' WHERE id = '{id}';"),
        );
    }
    change(
        &root,
        &format!(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-work', 'repo', 'work', 'work', '{path}', '2026-12-01T00:00:00Z',
                         '2026-12-01T00:00:00Z');
             INSERT INTO pm_swarm_notes
                 (note_id, project_id, kind, body_json, plan_id, plan_sha, approved_at,
                  consumed_at, created_at, updated_at)
                 VALUES ('note-1', 'p-work', 'plan', '{{}}', 'plan-1', 'sha',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');",
            path = root.join("p-work").display()
        ),
    );
    for id in ids {
        let state = if id == "s-pm-withdrawn" {
            "withdrawn"
        } else {
            "submitted"
        };
        change(
            &root,
            &format!(
                "INSERT INTO pm_swarm_slices
                     (slice_id, project_id, mode, state, provenance, declared_owned_paths_json,
                      plan_id, plan_sha, authorized_estop_epoch, request_id, pinned_provider,
                      pinned_model, executor, completion_kind, parent_session_id, created_at,
                      updated_at)
                     VALUES ('task-{id}', 'p-work', 'single', '{state}', 'user', '[]', 'plan-1',
                             'sha', 0, 'plan-1:task-{id}', 'claude', 'm', 'af_run', 'checks',
                             '{id}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');"
            ),
        );
    }
    change(
        &root,
        "UPDATE pm_swarm_slices SET stopped_at = '2026-12-01T00:00:00Z', stop_reason = 'user'
             WHERE slice_id = 'task-s-pm-paused';",
    );
    let board = [
        ("task-s-pm-live", "WORKING", "live"),
        ("task-s-pm-paused", "WORKING", "live"),
        ("task-s-pm-done", "DONE", "done"),
        ("task-s-pm-aborted", "ABORTED", "aborted"),
        ("task-s-pm-failed", "FAILED", "live"),
    ];
    write_board(&root, &board);

    let port = server.port();
    assert_eq!(
        refusal(port, &root, "s-pm-live").await,
        "session_has_running_work"
    );
    let (status, body) = delete(port, "s-pm-paused").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "session_has_open_work", "{body}");
    assert_eq!(
        body["error"]["message"],
        "끝나지 않은 작업이 있어 지울 수 없어요. 결과를 승인해 끝내면 지울 수 있어요. 지금은 보관할 수 있어요.",
        "{body}"
    );
    for id in &ids[2..] {
        let (status, body) = delete(port, id).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
    write_board(&root, &[("task-s-pm-live", "DONE", "done")]);
    let (status, body) = delete(port, "s-pm-live").await;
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
            .env("XDG_STATE_HOME", root.join("xdg-state"))
            .env_remove("AGENT_FLOW_STATE_ROOT")
            .env_remove("AF_BIN")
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
    let server = start_after_first_purge_round(&root).await;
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
    wait_until_server_releases_database(&root).await;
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
        None,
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
    db.delete_session("s-gone", |_| None)
        .expect("accept delete");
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
    db.delete_session("s-long", |_| None)
        .expect("accept delete");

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
    db.delete_session("s-gone", |_| None)
        .expect("accept delete");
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
    db.delete_session("s-gone", |_| None)
        .expect("accept delete");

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
    db.delete_session("s-before", |_| None)
        .expect("accept delete");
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
             VALUES ('{id}', 'item-said', 'SEARCHWORD said in {id}');
         UPDATE item_search_bigram_state
             SET unindexed_upper_rowid = COALESCE((SELECT MAX(rowid) FROM items), 0),
                 target_rowid = COALESCE((SELECT MAX(rowid) FROM items), 0),
                 done = 0
             WHERE id = 1;"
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

#[test]
fn purge_writes_recall_invalidation_tombstone_and_preserves_revoked_status() {
    let root = temp_root("recall-tombstone");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db_path = root.join("data").join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations)).expect("open db");
    db.close().expect("close initial db");

    seed_conversation(&root, "s-recall");
    database(&root)
        .execute_batch(
            "INSERT INTO approved_recall_memories
                 (memory_id, approved_by, source_session_id, source_item_id, content_revision,
                  content_sha256, target_kind, visibility_scope, approved_at, status,
                  status_reason, updated_at)
                 VALUES ('mem-s-recall-revoked', 'owner', 's-recall', 'item-1', 1, 'sha2',
                         'project', 'project', '2026-12-01T00:00:00Z', 'revoked',
                         'approval_revoked', '2026-12-01T00:00:00Z');
             INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at)
                 VALUES ('recall:approved', 'mem-s-recall-revoked', 3, 1);",
        )
        .expect("seed revoked recall memory");

    let db = DeskDb::open(&db_path, Some(&migrations)).expect("reopen db");
    db.delete_session("s-recall", |_| None)
        .expect("delete session");
    db.close().expect("close db before purge");

    finish_purge(&root);

    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM approved_recall_memories
             WHERE memory_id = 'mem-s-recall' AND status = 'invalidated'"
        ),
        1
    );
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM bot_memory_tombstones
             WHERE bot_id = 'recall:approved' AND note_id = 'mem-s-recall' AND rev = 1"
        ),
        1
    );
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM approved_recall_memories
             WHERE memory_id = 'mem-s-recall-revoked' AND status = 'revoked'"
        ),
        1
    );
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM bot_memory_tombstones
             WHERE bot_id = 'recall:approved' AND note_id = 'mem-s-recall-revoked' AND rev = 3"
        ),
        1
    );
    let _ = fs::remove_dir_all(root);
}
