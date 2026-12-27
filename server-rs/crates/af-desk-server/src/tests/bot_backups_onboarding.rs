use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::oneshot;

use crate::config::{Config, HostMode};
use crate::host_adopt::{HostAdoptErrorCode, OfflineBackupRestoreOptions, restore_backup_offline};
use crate::host_cli::{CliDeps, execute as execute_host_cli};
use crate::server::spawn_server_with_isolated_discovery;

const TOKEN: &str = "bots-817-memory-tombstone-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-817-e2e-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp root");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
}

struct Harness {
    port: u16,
    data_dir: PathBuf,
    root: PathBuf,
    stop: oneshot::Sender<()>,
    stopped: oneshot::Receiver<()>,
}

impl Harness {
    async fn start_at(root: PathBuf) -> Self {
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");

        let config = Config {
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
            version: "0.7.14-817".to_string(),
            instance_id: "817-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let (ready, started) = oneshot::channel();
        let (stop, stop_requested) = oneshot::channel();
        let (exited, stopped) = oneshot::channel();
        std::thread::spawn(move || {
            let process = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("server runtime");
            process.block_on(async move {
                let server = spawn_server_with_isolated_discovery(
                    config,
                    discovery_home,
                    discovery_bin,
                    true,
                )
                .await
                .expect("spawn test server");
                server.set_test_disk_free_bytes(Some(4u64 * 1024 * 1024 * 1024));
                let _ = ready.send(server.local_addr.port());
                let _ = stop_requested.await;
                server.shutdown().await;
            });
            drop(process);
            let _ = exited.send(());
        });
        Self {
            port: started.await.expect("server started"),
            data_dir,
            root,
            stop,
            stopped,
        }
    }

    fn port(&self) -> u16 {
        self.port
    }

    async fn shutdown(self) {
        let _ = self.stop.send(());
        self.stopped.await.expect("server exited");
    }

    async fn shutdown_and_cleanup(self) {
        let root = self.root.clone();
        self.shutdown().await;
        let _ = fs::remove_dir_all(root);
    }
}

async fn req_json_with_token(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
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

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let bytes = if let Some(val) = body {
        builder = builder.header("content-type", "application/json");
        Bytes::from(serde_json::to_vec(&val).expect("serialize body"))
    } else {
        Bytes::new()
    };
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let collected = resp.into_body().collect().await.expect("collect body");
    let val: Value = serde_json::from_slice(&collected.to_bytes()).unwrap_or(Value::Null);
    (status, val)
}

async fn req_json(port: u16, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    req_json_with_token(port, method, path, Some(TOKEN), body).await
}

fn deleted_history_state(data_dir: &std::path::Path) -> (String, bool, i64) {
    let conn = af_desk_db::rusqlite::Connection::open(data_dir.join("agentflow.db"))
        .expect("open restored db");
    conn.query_row(
        "SELECT
             (SELECT state FROM p4_rooms WHERE room_id = 'room-2977'),
             (SELECT archived_at IS NOT NULL FROM bot_conversations
              WHERE conversation_id = 'conv-2977'),
             (SELECT COUNT(*) FROM blob_pin
              WHERE kind = 'chat_message' AND owner_id IN ('room-2977', 'conv-2977'))",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .expect("read deleted history state")
}

fn purge_and_expect_history_gone(data_dir: &std::path::Path) {
    let db = af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open restored db");
    for _ in 0..4 {
        db.run_history_purge_batch(50).expect("purge batch");
    }
    db.with_conn(|conn| {
        let left: i64 = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM p4_room_messages WHERE room_id = 'room-2977')
                  + (SELECT COUNT(*) FROM bot_chat_messages
                     WHERE conversation_id = 'conv-2977')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(left, 0);
        Ok(())
    })
    .expect("purged rows stay purged");
    db.close().expect("close restored db");
}

#[tokio::test]
async fn restored_backup_keeps_deleted_rooms_and_bot_conversations_deleted() {
    let root = temp_root("restore-keeps-deletions");
    let h = Harness::start_at(root.clone()).await;
    let data_dir = h.data_dir.clone();
    let lock_home = root.join("home");

    let (st, bind) = req_json(
        h.port(),
        "PUT",
        "/api/bots/provider-bindings/bind-2977",
        Some(json!({
            "harness": "codex",
            "model": "gpt-5",
            "authMode": "host_cli_login"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bind}");
    let (st, bot) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Purge Bot",
            "slug": "purge-bot",
            "role": "Assistant",
            "bindingId": "bind-2977"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    let bot_id = bot["bot"]["botId"].as_str().expect("botId").to_string();
    let (st, room) = req_json(
        h.port(),
        "POST",
        "/api/bots/rooms",
        Some(json!({
            "roomId": "room-2977",
            "name": "Purge Room",
            "mode": "coordinator",
            "members": [bot_id],
            "autoRun": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");

    let seed = af_desk_db::rusqlite::Connection::open(data_dir.join("agentflow.db"))
        .expect("open live db");
    seed.execute_batch(&format!(
        "PRAGMA busy_timeout = 5000;
         INSERT INTO bot_conversations (conversation_id, bot_id, created_at, updated_at)
         VALUES ('conv-2977', '{bot_id}', 1, 1);
         INSERT INTO bot_chat_messages
             (message_id, conversation_id, bot_id, seq, role, content, created_at)
         VALUES ('msg-bot-2977', 'conv-2977', '{bot_id}', 1, 'user', 'BOT-2977', 1);
         INSERT INTO p4_room_messages
             (msg_id, room_id, origin_class, author_ref, taint, body_ref, body_text,
              body_sha256, created_at, seq_order)
         VALUES ('msg-room-2977', 'room-2977', 'owner', 'owner', 0, 'ref-2977', 'ROOM-2977',
                 'sha-2977', 1, 1);
         INSERT INTO temp_blob (id, relpath, kind, expires_ms, created_at)
         VALUES ('blob-room-2977', 'chat-attachments/room-2977.txt', 'chat_attachment',
                 9999999999999, 1),
                ('blob-bot-2977', 'chat-attachments/bot-2977.txt', 'chat_attachment',
                 9999999999999, 1);
         INSERT INTO blob_pin (blob_id, kind, owner_id, created_at)
         VALUES ('blob-room-2977', 'chat_message', 'room-2977', 1),
                ('blob-bot-2977', 'chat_message', 'conv-2977', 1);"
    ))
    .expect("seed history and attachment pins");
    drop(seed);

    let (st, before) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{before}");
    let (st, deleted_room) = req_json(h.port(), "DELETE", "/api/bots/rooms/room-2977", None).await;
    assert_eq!(st, StatusCode::OK, "{deleted_room}");
    let (st, deleted_conv) = req_json(
        h.port(),
        "DELETE",
        &format!("/api/bots/{bot_id}/conversations/conv-2977"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deleted_conv}");
    let (st, after) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{after}");
    h.shutdown().await;

    let restore = |backup: &Value| {
        let name = backup["fileName"].as_str().expect("fileName");
        let mut opts =
            OfflineBackupRestoreOptions::new(data_dir.clone(), data_dir.join("backups").join(name));
        opts.lock_home = Some(lock_home.clone());
        opts.migrations_dir = Some(migrations_dir());
        restore_backup_offline(opts).expect("offline restore");
    };

    restore(&before);
    assert_eq!(
        deleted_history_state(&data_dir),
        ("ARCHIVED".to_string(), true, 0)
    );

    let h = Harness::start_at(root.clone()).await;
    let (st, rooms) = req_json(h.port(), "GET", "/api/bots/rooms", None).await;
    assert_eq!(st, StatusCode::OK, "{rooms}");
    assert!(
        rooms["rooms"]
            .as_array()
            .expect("rooms array")
            .iter()
            .all(|r| r["roomId"] != "room-2977"),
        "{rooms}"
    );
    let (st, gone_room) = req_json(h.port(), "GET", "/api/bots/rooms/room-2977", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{gone_room}");
    let (st, messages) = req_json(
        h.port(),
        "GET",
        &format!("/api/bots/{bot_id}/messages?conversationId=conv-2977"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{messages}");
    assert_eq!(messages["messages"], json!([]), "{messages}");
    h.shutdown().await;

    purge_and_expect_history_gone(&data_dir);
    restore(&before);
    purge_and_expect_history_gone(&data_dir);

    for name in ["agentflow.db", "agentflow.db-wal", "agentflow.db-shm"] {
        let _ = fs::remove_file(data_dir.join(name));
    }
    restore(&after);
    assert_eq!(
        deleted_history_state(&data_dir),
        ("ARCHIVED".to_string(), true, 0)
    );
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn forgotten_memory_stays_absent_across_http_restore_and_restart_while_normal_memory_restores()
 {
    let root = temp_root("http-restore-restart");
    let h = Harness::start_at(root.clone()).await;

    let (st, bind_resp) = req_json(
        h.port(),
        "PUT",
        "/api/bots/provider-bindings/bind-c55",
        Some(json!({
            "harness": "codex",
            "model": "gpt-5",
            "authMode": "host_cli_login"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{bind_resp}");

    let (st, bot_resp) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Memory Guard Bot",
            "slug": "memory-guard-bot",
            "role": "Assistant",
            "bindingId": "bind-c55"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (st, revoked_resp) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/memory"),
        Some(json!({
            "noteId": "qax-revoked-note",
            "title": "Revoked Canary",
            "body": "QAXREVOKED secret memory content",
            "pinned": true,
            "priority": 10
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{revoked_resp}");

    let (st, normal_resp) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/memory"),
        Some(json!({
            "noteId": "qax-normal-note",
            "title": "Normal Memory",
            "body": "QAXNORMAL retained memory content",
            "pinned": false,
            "priority": 5
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{normal_resp}");

    let projected_dir = h.data_dir.join("bots").join(&bot_id);
    fs::create_dir_all(&projected_dir).expect("mkdir projected bot dir");
    let projected_memory = projected_dir.join("MEMORY.md");
    fs::write(&projected_memory, "QAXREVOKED stale disk projection").expect("write stale memory");

    let (st, prep_before) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/turns/prepare"),
        Some(json!({
            "conversationId": "conv-e2e-1",
            "turnKey": "turn-before",
            "userText": "remember"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prep_before}");
    assert!(
        prep_before["memoryRenderedText"]
            .as_str()
            .unwrap_or("")
            .contains("QAXREVOKED")
    );
    let cached_key_before = prep_before["cacheKey"].clone();

    let (st, backup_resp) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{backup_resp}");
    let file_name = backup_resp["fileName"]
        .as_str()
        .expect("fileName")
        .to_string();

    let (st, preview_list) = req_json(h.port(), "GET", "/api/bots/backups", None).await;
    assert_eq!(st, StatusCode::OK, "{preview_list}");
    let preview_entry = preview_list["backups"]
        .as_array()
        .expect("backups preview array")
        .iter()
        .find(|b| b["fileName"].as_str() == Some(&file_name))
        .expect("backup preview entry");
    assert_eq!(preview_entry["integrityOk"], true);
    assert_eq!(preview_entry["foreignKeysOk"], true);

    let (st, forget_resp) = req_json(
        h.port(),
        "DELETE",
        &format!("/api/bots/{bot_id}/memory/qax-revoked-note?expectedRev=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{forget_resp}");
    assert_eq!(forget_resp["ok"], true);

    let (st, list_after_forget) = req_json(
        h.port(),
        "GET",
        &format!("/api/bots/{bot_id}/memory?includeInactive=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_after_forget}");
    let notes_after_forget = list_after_forget["notes"].as_array().expect("notes array");
    assert_eq!(notes_after_forget.len(), 1);
    assert_eq!(notes_after_forget[0]["noteId"], "qax-normal-note");

    let (st, unauth_restore) = req_json_with_token(
        h.port(),
        "POST",
        "/api/bots/backups/restore",
        None,
        Some(json!({ "fileName": file_name })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{unauth_restore}");
    assert!(projected_memory.exists());

    let (st, scoped_restore) = req_json(
        h.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": file_name, "scope": "bot" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{scoped_restore}");
    assert_eq!(scoped_restore["error"]["code"], "invalid_restore_request");
    assert!(projected_memory.exists());

    let (st, live_note_resp) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/memory"),
        Some(json!({
            "noteId": "qax-live-before-ro-fail",
            "title": "Live Before Readonly Fail",
            "body": "MUST_STAY_WHEN_MEMORY_MD_LOCKED"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{live_note_resp}");

    let (st, online_rejected) = req_json(
        h.port(),
        "POST",
        "/api/bots/backups/restore",
        Some(json!({ "fileName": file_name })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{online_rejected}");
    assert_eq!(online_rejected["error"]["code"], "offline_restore_required");
    assert!(projected_memory.exists());

    let data_dir = h.data_dir.clone();
    let lock_home = root.join("home");
    let backup_file = data_dir.join("backups").join(&file_name);

    let mut running_opts = OfflineBackupRestoreOptions::new(data_dir.clone(), backup_file.clone());
    running_opts.lock_home = Some(lock_home.clone());
    running_opts.migrations_dir = Some(migrations_dir());
    let lock_err = restore_backup_offline(running_opts)
        .expect_err("offline restore must reject while Desk server holds desk.server.lock");
    assert_eq!(lock_err.code, HostAdoptErrorCode::ServerLockHeld);

    h.shutdown().await;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&projected_dir, fs::Permissions::from_mode(0o555))
            .expect("chmod readonly projected dir");
        let mut ro_opts = OfflineBackupRestoreOptions::new(data_dir.clone(), backup_file.clone());
        ro_opts.lock_home = Some(lock_home.clone());
        ro_opts.migrations_dir = Some(migrations_dir());
        let ro_err =
            restore_backup_offline(ro_opts).expect_err("readonly projected dir must fail closed");
        fs::set_permissions(&projected_dir, fs::Permissions::from_mode(0o755))
            .expect("restore projected dir permissions");
        assert_eq!(ro_err.code, HostAdoptErrorCode::AdoptStagingFailed);
        assert!(ro_err.message.contains("projected_memory_cleanup_failed"));
        assert!(projected_memory.exists());

        let check_db =
            af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
                .expect("reopen live db after failed offline restore");
        let notes = check_db
            .list_bot_memory_notes(&bot_id, true)
            .expect("list preserved live notes");
        assert!(
            notes
                .iter()
                .any(|n| n["noteId"] == "qax-live-before-ro-fail")
        );
        check_db.close().expect("close check db");
    }

    let cli_args = vec![
        "host".to_string(),
        "restore".to_string(),
        "--backup".to_string(),
        file_name.clone(),
        "--home".to_string(),
        data_dir.to_string_lossy().to_string(),
        "--lock-home".to_string(),
        lock_home.to_string_lossy().to_string(),
        "--json".to_string(),
    ];
    let cli_out = execute_host_cli(
        &cli_args,
        &CliDeps {
            skip_server_discovery: true,
            ..Default::default()
        },
    )
    .await;
    assert_eq!(
        cli_out.exit_code, 0,
        "stdout={} stderr={}",
        cli_out.stdout, cli_out.stderr
    );
    let restore_resp: Value =
        serde_json::from_str(&cli_out.stdout).expect("parse cli restore json");
    assert_eq!(restore_resp["ok"], true);
    assert_eq!(restore_resp["restored"], true);
    assert_eq!(
        restore_resp["memoryTombstoneSanitization"]["preservedTombstones"],
        1
    );
    assert_eq!(
        restore_resp["memoryTombstoneSanitization"]["purgedMemoryNotes"],
        1
    );
    assert_eq!(
        restore_resp["memoryTombstoneSanitization"]["clearedProjectedMemoryFiles"],
        1
    );
    assert!(!projected_memory.exists());

    let h2 = Harness::start_at(root.clone()).await;

    let (st, list_after_restore) = req_json(
        h2.port(),
        "GET",
        &format!("/api/bots/{bot_id}/memory?includeInactive=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_after_restore}");
    let notes_after_restore = list_after_restore["notes"].as_array().expect("notes");
    assert_eq!(notes_after_restore.len(), 1);
    assert_eq!(notes_after_restore[0]["noteId"], "qax-normal-note");

    let (st, pack_after_restore) = req_json(
        h2.port(),
        "GET",
        &format!("/api/bots/{bot_id}/memory/pack"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pack_after_restore}");
    let pack_rendered = pack_after_restore["renderedText"].as_str().unwrap_or("");
    assert!(!pack_rendered.contains("QAXREVOKED"));
    assert!(pack_rendered.contains("QAXNORMAL"));

    let (st, prep_after_restore) = req_json(
        h2.port(),
        "POST",
        &format!("/api/bots/{bot_id}/turns/prepare"),
        Some(json!({
            "conversationId": "conv-e2e-1",
            "turnKey": "turn-after-restore",
            "userText": "remember again",
            "cachedKey": cached_key_before
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prep_after_restore}");
    assert_eq!(prep_after_restore["cacheHit"], false);
    assert!(
        prep_after_restore["memoryGeneration"].as_i64().unwrap_or(0)
            > prep_before["memoryGeneration"].as_i64().unwrap_or(0)
    );
    let turn_rendered = prep_after_restore["memoryRenderedText"]
        .as_str()
        .unwrap_or("");
    assert!(!turn_rendered.contains("QAXREVOKED"));
    assert!(turn_rendered.contains("QAXNORMAL"));
    assert_eq!(
        prep_after_restore["memoryNoteIds"],
        json!(["qax-normal-note"])
    );

    let (st, readd_err) = req_json(
        h2.port(),
        "POST",
        &format!("/api/bots/{bot_id}/memory"),
        Some(json!({
            "noteId": "qax-revoked-note",
            "title": "Attempt Resurrect",
            "body": "QAXREVOKED retry"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{readd_err}");
    assert_eq!(readd_err["error"]["code"], "note_forgotten");

    let (st, search_resp) = req_json(
        h2.port(),
        "GET",
        "/api/search/transcripts?q=QAXREVOKED",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{search_resp}");
    assert_eq!(
        search_resp["hits"]
            .as_array()
            .expect("transcript search hits array")
            .len(),
        0
    );

    let (st, owner_new_note) = req_json(
        h2.port(),
        "POST",
        &format!("/api/bots/{bot_id}/memory"),
        Some(json!({
            "noteId": "qax-owner-explicit-after-restore",
            "title": "Owner Explicit Post-Restore",
            "body": "QAXOWNER_EXPLICIT_DECISION"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{owner_new_note}");

    let session_dir = h2.data_dir.join("session-export");
    fs::create_dir_all(&session_dir).expect("mkdir session export");
    let (st, mat) = req_json(
        h2.port(),
        "POST",
        &format!("/api/bots/{bot_id}/home/materialize"),
        Some(json!({
            "sessionDir": session_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{mat}");
    let mem_export =
        fs::read_to_string(mat["memoryPath"].as_str().expect("memoryPath")).expect("read");
    assert!(!mem_export.contains("QAXREVOKED"));
    assert!(mem_export.contains("QAXNORMAL"));
    assert!(mem_export.contains("QAXOWNER_EXPLICIT_DECISION"));
    let agents_export = fs::read_to_string(
        mat["sessionProjection"]["agentsMdPath"]
            .as_str()
            .expect("agentsMdPath"),
    )
    .expect("read AGENTS.md");
    assert!(!agents_export.contains("QAXREVOKED"));
    assert!(agents_export.contains("QAXNORMAL"));

    h2.shutdown().await;

    let h3 = Harness::start_at(root).await;

    let (st, list_restarted) = req_json(
        h3.port(),
        "GET",
        &format!("/api/bots/{bot_id}/memory?includeInactive=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_restarted}");
    let notes_restarted = list_restarted["notes"].as_array().expect("notes");
    assert_eq!(notes_restarted.len(), 2);
    assert!(
        !notes_restarted
            .iter()
            .any(|n| n["noteId"] == "qax-revoked-note")
    );
    assert!(
        notes_restarted
            .iter()
            .any(|n| n["noteId"] == "qax-normal-note")
    );
    assert!(
        notes_restarted
            .iter()
            .any(|n| n["noteId"] == "qax-owner-explicit-after-restore")
    );

    let (st, pack_restarted) = req_json(
        h3.port(),
        "GET",
        &format!("/api/bots/{bot_id}/memory/pack"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pack_restarted}");
    let restarted_pack = pack_restarted["renderedText"].as_str().unwrap_or("");
    assert!(!restarted_pack.contains("QAXREVOKED"));
    assert!(restarted_pack.contains("QAXNORMAL"));
    assert!(restarted_pack.contains("QAXOWNER_EXPLICIT_DECISION"));

    let (st, prep_restarted) = req_json(
        h3.port(),
        "POST",
        &format!("/api/bots/{bot_id}/turns/prepare"),
        Some(json!({
            "conversationId": "conv-e2e-1",
            "turnKey": "turn-after-restart",
            "userText": "remember after restart"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prep_restarted}");
    let restarted_prompt = prep_restarted["memoryRenderedText"].as_str().unwrap_or("");
    assert!(!restarted_prompt.contains("QAXREVOKED"));
    assert!(restarted_prompt.contains("QAXNORMAL"));
    assert!(restarted_prompt.contains("QAXOWNER_EXPLICIT_DECISION"));
    let restarted_ids = prep_restarted["memoryNoteIds"]
        .as_array()
        .expect("memoryNoteIds");
    assert!(!restarted_ids.iter().any(|id| id == "qax-revoked-note"));
    assert!(restarted_ids.iter().any(|id| id == "qax-normal-note"));

    h3.shutdown_and_cleanup().await;
}

#[tokio::test]
async fn http_two_hop_restore_across_missing_bot_backup_still_blocks_revoked_memory() {
    let root = temp_root("two-hop-http");
    let h = Harness::start_at(root.clone()).await;

    let (st, bot1_resp) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Bot One",
            "slug": "bot-one-two-hop",
            "role": "Assistant"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot1_resp}");

    let (st, backup0_resp) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{backup0_resp}");
    let backup0_name = backup0_resp["fileName"]
        .as_str()
        .expect("backup0 fileName")
        .to_string();

    let (st, bot2_resp) = req_json(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "displayName": "Bot Two",
            "slug": "bot-two-two-hop",
            "role": "Assistant"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot2_resp}");
    let bot2_id = bot2_resp["bot"]["botId"]
        .as_str()
        .expect("bot2 id")
        .to_string();

    let (st, _) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot2_id}/memory"),
        Some(json!({
            "noteId": "bot2-revoked",
            "title": "Bot2 Revoked",
            "body": "QAXREVOKED_HTTP_HOP2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = req_json(
        h.port(),
        "POST",
        &format!("/api/bots/{bot2_id}/memory"),
        Some(json!({
            "noteId": "bot2-normal",
            "title": "Bot2 Normal",
            "body": "QAXNORMAL_HTTP_HOP2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, backup1_resp) = req_json(h.port(), "POST", "/api/bots/backups", Some(json!({}))).await;
    assert_eq!(st, StatusCode::CREATED, "{backup1_resp}");
    let backup1_name = backup1_resp["fileName"]
        .as_str()
        .expect("backup1 fileName")
        .to_string();

    let (st, forget_resp) = req_json(
        h.port(),
        "DELETE",
        &format!("/api/bots/{bot2_id}/memory/bot2-revoked?expectedRev=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{forget_resp}");

    let data_dir = h.data_dir.clone();
    let lock_home = root.join("home");
    h.shutdown().await;

    let mut hop1_opts = OfflineBackupRestoreOptions::new(
        data_dir.clone(),
        data_dir.join("backups").join(&backup0_name),
    );
    hop1_opts.lock_home = Some(lock_home.clone());
    hop1_opts.migrations_dir = Some(migrations_dir());
    let hop1_res = restore_backup_offline(hop1_opts).expect("offline hop 1 restore");
    assert_eq!(
        hop1_res.memory_tombstone_sanitization.preserved_tombstones,
        1
    );
    assert_eq!(
        hop1_res.memory_tombstone_sanitization.purged_memory_notes,
        0
    );

    let mut hop2_opts = OfflineBackupRestoreOptions::new(
        data_dir.clone(),
        data_dir.join("backups").join(&backup1_name),
    );
    hop2_opts.lock_home = Some(lock_home);
    hop2_opts.migrations_dir = Some(migrations_dir());
    let hop2_res = restore_backup_offline(hop2_opts).expect("offline hop 2 restore");
    assert_eq!(
        hop2_res.memory_tombstone_sanitization.preserved_tombstones,
        1
    );
    assert_eq!(
        hop2_res.memory_tombstone_sanitization.purged_memory_notes,
        1
    );

    let h2 = Harness::start_at(root).await;

    let (st, list_after) = req_json(
        h2.port(),
        "GET",
        &format!("/api/bots/{bot2_id}/memory?includeInactive=true"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_after}");
    let notes = list_after["notes"].as_array().expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["noteId"], "bot2-normal");

    let (st, pack_after) = req_json(
        h2.port(),
        "GET",
        &format!("/api/bots/{bot2_id}/memory/pack"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pack_after}");
    let rendered = pack_after["renderedText"].as_str().unwrap_or("");
    assert!(!rendered.contains("QAXREVOKED_HTTP_HOP2"));
    assert!(rendered.contains("QAXNORMAL_HTTP_HOP2"));

    h2.shutdown_and_cleanup().await;
}
