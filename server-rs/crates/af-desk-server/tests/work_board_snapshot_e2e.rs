#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-work-board-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn send_with_auth(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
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
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn send(port: u16, method: &str, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
    send_with_auth(port, method, path, Some(TEST_TOKEN), body).await
}

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    lock_dir: PathBuf,
    port: u16,
    state: Arc<ServerState>,
    task: tokio::task::JoinHandle<()>,
}

impl Harness {
    async fn start_at(root: PathBuf, data_dir: PathBuf, lock_dir: PathBuf, label: &str) -> Self {
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.0.0-work-board".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            instance_id: format!("inst-work-board-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir.clone(),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(cfg, port, None)
                .await
                .expect("from_config"),
        );
        let signals = ShutdownSignals::register().expect("signals");
        let srv_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });
        Self {
            root,
            data_dir,
            lock_dir,
            port,
            state,
            task,
        }
    }

    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        Self::start_at(root, data_dir, lock_dir, label).await
    }

    fn db(&self) -> &DeskDb {
        self.state.db.as_deref().expect("db")
    }

    async fn restart(self, label: &str) -> Self {
        self.task.abort();
        let _ = self.task.await;
        drop(self.state);
        Self::start_at(self.root, self.data_dir, self.lock_dir, label).await
    }

    fn stop(self) {
        self.task.abort();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn object_keys(v: &Value) -> BTreeSet<String> {
    v.as_object()
        .expect("expected json object")
        .keys()
        .cloned()
        .collect()
}

fn load_shared_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../design/fixtures/work-board/snapshot-v1.json");
    let raw = fs::read_to_string(&path).expect("read shared work-board fixture");
    serde_json::from_str(&raw).expect("parse shared work-board fixture")
}

fn assert_snapshot_matches_contract(snap: &Value, fixture: &Value) {
    assert_eq!(
        object_keys(snap),
        object_keys(fixture),
        "snapshot keys: {snap}"
    );
    assert_eq!(snap["kind"], "snapshot");
    assert!(snap["epoch"].as_i64().is_some_and(|n| n >= 0));
    assert!(snap["seq"].as_i64().is_some_and(|n| n >= 0));
    assert!(snap["asOf"].as_i64().is_some_and(|n| n >= 0));
    assert!(snap["workingCount"].as_i64().is_some_and(|n| n >= 0));
    assert!(snap["needsYouCount"].as_i64().is_some_and(|n| n >= 0));
    assert!(
        snap["nextCursor"].is_null() || snap["nextCursor"].as_str().is_some_and(|s| !s.is_empty())
    );

    let expected_bot_keys = object_keys(&fixture["bots"][0]);
    for bot in snap["bots"].as_array().expect("bots array") {
        assert_eq!(object_keys(bot), expected_bot_keys, "bot keys: {bot}");
        assert!(bot["botId"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(bot["displayName"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(bot["workingCount"].as_i64().is_some_and(|n| n >= 0));
        assert!(bot["needsYouCount"].as_i64().is_some_and(|n| n >= 0));
        assert!(bot["activeRing"].is_boolean());
        assert!(bot["estopped"].is_boolean());
    }

    let expected_row_keys = object_keys(&fixture["rows"][0]);
    for row in snap["rows"].as_array().expect("rows array") {
        assert_eq!(object_keys(row), expected_row_keys, "row keys: {row}");
        assert_eq!(row["truth"], "bot");
        assert!(row["rowId"].as_str().is_some_and(|s| s.starts_with("bot:")));
        assert!(matches!(
            row["bucket"].as_str(),
            Some("needs_you" | "in_progress" | "planned" | "closed" | "automations")
        ));
        assert!(row["botId"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(row["runId"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(row["botRunState"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(row["deliverableSealed"].is_boolean());
        assert!(row["title"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(row["unread"], false);
        assert!(row["updatedAt"].as_i64().is_some_and(|n| n >= 0));
        if !row["stopReason"].is_null() {
            match row["stopReason"]["kind"].as_str() {
                Some("estop") => {
                    assert_eq!(
                        object_keys(&row["stopReason"]),
                        object_keys(&json!({"kind": "", "estopEpoch": 0}))
                    );
                    assert!(
                        row["stopReason"]["estopEpoch"]
                            .as_i64()
                            .is_some_and(|n| n >= 0)
                    );
                }
                Some("human_hold") => {
                    assert_eq!(
                        object_keys(&row["stopReason"]),
                        object_keys(&json!({"kind": "", "mode": ""}))
                    );
                    assert!(matches!(
                        row["stopReason"]["mode"].as_str(),
                        Some("held" | "paused")
                    ));
                }
                other => panic!("unexpected stopReason kind {other:?}: {row}"),
            }
        }
    }
}

fn insert_run(
    db: &DeskDb,
    run_id: &str,
    bot_id: &str,
    routine_id: Option<&str>,
    state: &str,
    updated_at: i64,
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES (?1, ?2, 'custom', ?3, ?4, 'owner', 0, 1, 1, ?5, 10000, ?6, ?6)",
            params![run_id, bot_id, format!("chain-{run_id}"), routine_id, state, updated_at],
        )?;
        Ok(())
    })
    .expect("insert run");
}

fn insert_routine_title(
    db: &DeskDb,
    watch_id: &str,
    bot_id: &str,
    routine_id: &str,
    title: &str,
    updated_at: i64,
) {
    let wm = json!({ "routineMeta": { "title": title } }).to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, watermark_json, updated_at) \
             VALUES (?1, ?2, ?3, 1, ?4, ?5)",
            params![watch_id, bot_id, routine_id, wm, updated_at],
        )?;
        Ok(())
    })
    .expect("insert routine cursor");
}

fn insert_sealed_deliverable(db: &DeskDb, deliverable_id: &str, run_id: &str, bot_id: &str) {
    let sha = "a".repeat(64);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_deliverables (deliverable_id, run_id, bot_id, type, artifact_sha256, bytes, vault_ref, receipt_state, required, signoff_required, sealed_sha256, sealed_at) \
             VALUES (?1, ?2, ?3, 'research_report', ?4, 128, 'vault:test', 'SEALED', 1, 0, ?4, 1766361600000)",
            params![deliverable_id, run_id, bot_id, sha],
        )?;
        Ok(())
    })
    .expect("insert sealed deliverable");
}

#[tokio::test]
async fn work_board_snapshot_contract_default_compat_auth_and_restart_epoch() {
    let fixture = load_shared_fixture();
    let fx = Harness::start("contract").await;

    let (st, created) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({
            "displayName": "Alpha Bot",
            "slug": "alpha-bot",
            "role": "researcher",
            "agentHarness": "claude",
            "model": "offline-model"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    let (st, archived_created) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({
            "displayName": "Archived Bot",
            "slug": "archived-bot",
            "role": "researcher",
            "agentHarness": "claude",
            "model": "offline-model"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{archived_created}");
    let archived_id = archived_created["bot"]["botId"]
        .as_str()
        .expect("archived botId")
        .to_string();

    insert_routine_title(fx.db(), "w-1", &bot_id, "rt-digest", "Daily Digest", 1_000);
    insert_routine_title(
        fx.db(),
        "w-2",
        &bot_id,
        "rt-digest",
        "Daily Digest Latest",
        2_000,
    );
    insert_run(
        fx.db(),
        "run-digest",
        &bot_id,
        Some("rt-digest"),
        "WAITING_APPROVAL",
        1_766_361_590_000,
    );
    insert_run(
        fx.db(),
        "run-plain",
        &bot_id,
        None,
        "RUNNING",
        1_766_361_580_000,
    );
    insert_run(
        fx.db(),
        "run-sealed",
        &bot_id,
        None,
        "DONE",
        1_766_361_570_000,
    );
    insert_sealed_deliverable(fx.db(), "del-1", "run-sealed", &bot_id);
    insert_run(
        fx.db(),
        "run-archived",
        &archived_id,
        None,
        "RUNNING",
        1_766_361_595_000,
    );
    fx.db().archive_bot(&archived_id).expect("archive bot");

    let (st_unauth_def, _) = send_with_auth(fx.port, "GET", "/api/bots/board", None, None).await;
    let (st_unauth_snap, _) =
        send_with_auth(fx.port, "GET", "/api/bots/board?view=snapshot", None, None).await;
    let (st_bad_snap, _) = send_with_auth(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot",
        Some("bad-token"),
        None,
    )
    .await;
    assert_eq!(st_unauth_def, StatusCode::UNAUTHORIZED);
    assert_eq!(st_unauth_snap, st_unauth_def);
    assert_eq!(st_bad_snap, st_unauth_def);

    let (st, default_body) = send(fx.port, "GET", "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{default_body}");
    assert_eq!(
        object_keys(&default_body),
        object_keys(&json!({ "items": [], "bots": [], "approvals": [] }))
    );
    assert!(
        default_body["bots"]
            .as_array()
            .is_some_and(|b| b.len() == 1)
    );
    assert!(default_body["bots"][0]["effectiveWriteScope"].is_object());

    let (st, bad_view) = send(fx.port, "GET", "/api/bots/board?view=bogus", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_view}");
    assert_eq!(bad_view["error"]["code"], "invalid_view");

    let (st, bad_bucket) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&bucket=bogus",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_bucket}");
    assert_eq!(bad_bucket["error"]["code"], "invalid_bucket");

    let (st, bad_limit) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&limit=0",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_limit}");
    assert_eq!(bad_limit["error"]["code"], "invalid_limit");

    let (st, bad_cursor) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&cursor=bad",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_cursor}");
    assert_eq!(bad_cursor["error"]["code"], "invalid_cursor");

    let (st, neg_cursor) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&cursor=-1:bot:run-digest",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{neg_cursor}");
    assert_eq!(neg_cursor["error"]["code"], "invalid_cursor");

    let (st, snap1) = send(fx.port, "GET", "/api/bots/board?view=snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap1}");
    assert_snapshot_matches_contract(&snap1, &fixture);
    assert_eq!(snap1["epoch"], 1);
    assert_eq!(snap1["seq"], 1);
    assert_eq!(snap1["workingCount"], 1);
    assert_eq!(snap1["needsYouCount"], 1);
    let rows = snap1["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["rowId"], "bot:run-digest");
    assert_eq!(rows[0]["title"], "Daily Digest Latest");
    assert_eq!(rows[0]["bucket"], "needs_you");
    assert_eq!(rows[0]["unread"], false);
    assert_eq!(rows[1]["rowId"], "bot:run-plain");
    assert_eq!(rows[1]["title"], "Alpha Bot");
    assert_eq!(rows[1]["bucket"], "in_progress");
    assert_eq!(rows[1]["deliverableSealed"], false);
    assert_eq!(rows[2]["rowId"], "bot:run-sealed");
    assert_eq!(rows[2]["bucket"], "closed");
    assert_eq!(rows[2]["deliverableSealed"], true);

    let (st, auto_snap) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&bucket=automations",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{auto_snap}");
    assert_snapshot_matches_contract(&auto_snap, &fixture);
    assert_eq!(auto_snap["epoch"], 1);
    assert_eq!(auto_snap["seq"], 2);
    assert_eq!(auto_snap["rows"].as_array().expect("rows").len(), 0);

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = ?1",
                params![&bot_id],
            )?;
            Ok(())
        })
        .expect("pause bot");
    let (st, paused_snap) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&search=alpha",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{paused_snap}");
    assert_snapshot_matches_contract(&paused_snap, &fixture);
    let paused_rows = paused_snap["rows"].as_array().expect("paused rows");
    assert_eq!(paused_rows.len(), 1);
    assert_eq!(paused_rows[0]["rowId"], "bot:run-plain");
    assert_eq!(
        paused_rows[0]["stopReason"],
        json!({ "kind": "human_hold", "mode": "paused" })
    );

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = ?1",
                params![&bot_id],
            )?;
            conn.execute(
                "UPDATE bot_runs SET state = 'ESTOPPED' WHERE run_id = 'run-plain'",
                [],
            )?;
            Ok(())
        })
        .expect("estop run");
    let (st, estop_snap) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&search=run-plain",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_snap}");
    assert_snapshot_matches_contract(&estop_snap, &fixture);
    let estop_rows = estop_snap["rows"].as_array().expect("estop rows");
    assert_eq!(estop_rows.len(), 1);
    assert_eq!(estop_rows[0]["stopReason"]["kind"], "estop");

    let fx2 = fx.restart("contract-restarted").await;
    let (st, snap_after_restart) =
        send(fx2.port, "GET", "/api/bots/board?view=snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap_after_restart}");
    assert_snapshot_matches_contract(&snap_after_restart, &fixture);
    assert_eq!(snap_after_restart["epoch"], 2);
    assert_eq!(snap_after_restart["seq"], 1);

    let stored_epoch: String = fx2
        .db()
        .with_conn(|conn| {
            let v: String = conn.query_row(
                "SELECT value FROM desk_flags WHERE key = 'work_board_epoch' LIMIT 1",
                [],
                |r| r.get(0),
            )?;
            Ok(v)
        })
        .expect("read stored epoch");
    assert_eq!(stored_epoch, "2");

    fx2.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE desk_flags SET value = 'corrupt' WHERE key = 'work_board_epoch'",
                [],
            )?;
            Ok(())
        })
        .expect("corrupt epoch");
    let fx3 = fx2.restart("contract-corrupt-epoch").await;
    let (st, corrupt_resp) = send(fx3.port, "GET", "/api/bots/board?view=snapshot", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{corrupt_resp}");
    assert_eq!(corrupt_resp["error"]["code"], "invalid_work_board_epoch");
    fx3.stop();
}

#[tokio::test]
async fn work_board_snapshot_paging_handles_ties_and_live_updates_without_loss_or_duplicates() {
    let fixture = load_shared_fixture();
    let fx = Harness::start("paging").await;

    let (st, created) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({
            "displayName": "Pager Bot",
            "slug": "pager-bot",
            "role": "researcher",
            "agentHarness": "claude",
            "model": "offline-model"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    insert_run(fx.db(), "r-5", &bot_id, None, "RUNNING", 5_000);
    insert_run(fx.db(), "r-4", &bot_id, None, "RUNNING", 4_000);
    insert_run(fx.db(), "r-3", &bot_id, None, "QUEUED", 4_000);
    insert_run(fx.db(), "r-2", &bot_id, None, "DONE", 2_000);
    insert_run(fx.db(), "r-1", &bot_id, None, "DONE", 1_000);

    let (st, p1) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&limit=2",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p1}");
    assert_snapshot_matches_contract(&p1, &fixture);
    assert_eq!(p1["seq"], 1);
    let p1_rows = p1["rows"].as_array().expect("p1 rows");
    assert_eq!(p1_rows.len(), 2);
    assert_eq!(p1_rows[0]["rowId"], "bot:r-5");
    assert_eq!(p1_rows[1]["rowId"], "bot:r-4");
    let c1 = p1["nextCursor"].as_str().expect("cursor 1").to_string();
    assert_eq!(c1, "4000:bot:r-4");

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_runs SET updated_at = 9000, state = 'DONE' WHERE run_id = 'r-5'",
                [],
            )?;
            Ok(())
        })
        .expect("update page 1 row");

    let p2_uri = format!("/api/bots/board?view=snapshot&limit=2&cursor={c1}");
    let (st, p2) = send(fx.port, "GET", &p2_uri, None).await;
    assert_eq!(st, StatusCode::OK, "{p2}");
    assert_snapshot_matches_contract(&p2, &fixture);
    assert_eq!(p2["seq"], 2);
    let p2_rows = p2["rows"].as_array().expect("p2 rows");
    assert_eq!(p2_rows.len(), 2);
    assert_eq!(p2_rows[0]["rowId"], "bot:r-3");
    assert_eq!(p2_rows[1]["rowId"], "bot:r-2");
    let c2 = p2["nextCursor"].as_str().expect("cursor 2").to_string();

    let p3_uri = format!("/api/bots/board?view=snapshot&limit=2&cursor={c2}");
    let (st, p3) = send(fx.port, "GET", &p3_uri, None).await;
    assert_eq!(st, StatusCode::OK, "{p3}");
    assert_snapshot_matches_contract(&p3, &fixture);
    assert_eq!(p3["seq"], 3);
    let p3_rows = p3["rows"].as_array().expect("p3 rows");
    assert_eq!(p3_rows.len(), 1);
    assert_eq!(p3_rows[0]["rowId"], "bot:r-1");
    assert!(p3["nextCursor"].is_null());

    let mut seen = HashSet::new();
    for row in p1_rows.iter().chain(p2_rows.iter()).chain(p3_rows.iter()) {
        let rid = row["rowId"].as_str().expect("rowId");
        assert!(seen.insert(rid.to_string()), "duplicate rowId {rid}");
    }
    assert_eq!(seen.len(), 5);
    fx.stop();
}
