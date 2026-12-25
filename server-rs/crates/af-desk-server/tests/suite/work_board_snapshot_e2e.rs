#![forbid(unsafe_code)]

use std::collections::BTreeSet;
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
        write_phones(&data_dir, port);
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

fn row_ids(snap: &Value) -> Vec<String> {
    snap["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .map(|row| row["rowId"].as_str().expect("rowId").to_string())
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
async fn work_board_snapshot_matches_contract_and_keeps_default_view_and_refusal() {
    let fixture = load_shared_fixture();
    let fx = Harness::start("contract").await;

    let (st, created) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({
            "displayName": "Alpha Bot",
            "slug": "alpha-bot",
            "role": "researcher"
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
            "role": "researcher"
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

    for bearer in [None, Some("bad-token")] {
        let refused_default = send_with_auth(fx.port, "GET", "/api/bots/board", bearer, None).await;
        let refused_snapshot = send_with_auth(
            fx.port,
            "GET",
            "/api/bots/board?view=snapshot",
            bearer,
            None,
        )
        .await;
        assert_eq!(refused_default.0, StatusCode::UNAUTHORIZED);
        assert_eq!(refused_snapshot, refused_default);
    }

    let (st, default_body) = send(fx.port, "GET", "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{default_body}");
    assert_eq!(
        object_keys(&default_body),
        object_keys(&json!({ "items": [], "bots": [], "approvals": [] }))
    );
    let (st, bot_list) = send(fx.port, "GET", "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK, "{bot_list}");
    assert_eq!(bot_list["bots"].as_array().map(Vec::len), Some(1));
    assert_eq!(default_body["bots"], bot_list["bots"]);
    assert_eq!(default_body["items"], bot_list["bots"]);
    assert_eq!(default_body["approvals"], json!([]));

    let (st, bad_view) = send(fx.port, "GET", "/api/bots/board?view=bogus", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_view}");
    assert_eq!(bad_view["error"]["code"], "invalid_view");

    for (param, code) in [
        ("bucket=bogus", "invalid_bucket"),
        ("limit=0", "invalid_limit"),
        ("limit=201", "invalid_limit"),
        ("limit=abc", "invalid_limit"),
        ("cursor=bad", "invalid_cursor"),
        ("cursor=4000:bot:run-digest", "invalid_cursor"),
        ("cursor=4000:5000:bot:run-digest", "invalid_cursor"),
    ] {
        let uri = format!("/api/bots/board?view=snapshot&{param}");
        let (st, body) = send(fx.port, "GET", &uri, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{param}: {body}");
        assert_eq!(body["error"]["code"], code, "{param}");
    }

    let hex = "0".repeat(64);
    for cursor in [
        format!("-1:1:{hex}:bot:run-digest"),
        format!("4000:0:{hex}:bot:run-digest"),
        format!("4000:1001:{hex}:bot:run-digest"),
        format!("4000:1:{}:bot:run-digest", "z".repeat(64)),
        format!("4000:1:{}:bot:run-digest", "0".repeat(63)),
        format!("4000:1:{hex}:"),
    ] {
        let uri = format!("/api/bots/board?view=snapshot&cursor={cursor}");
        let (st, body) = send(fx.port, "GET", &uri, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{cursor}: {body}");
        assert_eq!(body["error"]["code"], "invalid_cursor", "{cursor}");
    }

    let (st, snap1) = send(fx.port, "GET", "/api/bots/board?view=snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap1}");
    assert_snapshot_matches_contract(&snap1, &fixture);
    let first_epoch = snap1["epoch"].as_i64().expect("epoch");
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
    assert_eq!(auto_snap["epoch"], first_epoch);
    assert_eq!(auto_snap["seq"], 2);
    assert_eq!(auto_snap["rows"].as_array().expect("rows").len(), 0);
    for (filter, expected) in [
        ("bucket=needs_you", vec!["bot:run-digest"]),
        ("bucket=in_progress", vec!["bot:run-plain"]),
        ("bucket=planned", vec![]),
        ("bucket=closed", vec!["bot:run-sealed"]),
        ("botId=missing", vec![]),
    ] {
        let uri = format!("/api/bots/board?view=snapshot&{filter}");
        let (st, filtered) = send(fx.port, "GET", &uri, None).await;
        assert_eq!(st, StatusCode::OK, "{filter}: {filtered}");
        assert_eq!(row_ids(&filtered), expected, "{filter}");
    }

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
    assert_eq!(row_ids(&paused_snap), ["bot:run-plain", "bot:run-sealed"]);
    assert_eq!(
        paused_snap["rows"][0]["stopReason"],
        json!({ "kind": "human_hold", "mode": "paused" })
    );
    assert!(paused_snap["rows"][1]["stopReason"].is_null());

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

    let (st, default_after) = send(fx.port, "GET", "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{default_after}");
    assert_eq!(
        object_keys(&default_after["bots"][0]),
        object_keys(&default_body["bots"][0])
    );
    fx.stop();
}

const PHONE_A: &str = "cds_phone_project_a";
const PHONE_A_READONLY: &str = "cds_phone_project_a_readonly";
const PHONE_ALL: &str = "cds_phone_every_project";

fn write_phones(data_dir: &std::path::Path, port: u16) {
    let devices: Vec<Value> = [
        (PHONE_A, "mobile:standard", json!(["proj-a"])),
        (PHONE_A_READONLY, "mobile:readonly", json!(["proj-a"])),
        (PHONE_ALL, "mobile:standard", json!([])),
    ]
    .into_iter()
    .map(|(token, scope, projects)| {
        json!({
            "id": format!("dev-{token}"),
            "tokenHash": af_desk_db::write::sha256_lower_hex(token.as_bytes()),
            "label": "Test phone",
            "scope": scope,
            "boundHost": format!("127.0.0.1:{port}"),
            "expiresAt": "2099-01-01T00:00:00Z",
            "projectIds": projects
        })
    })
    .collect();
    fs::write(
        data_dir.join("remote-access.json"),
        json!({ "devices": devices }).to_string(),
    )
    .expect("write remote-access");
}

#[tokio::test]
async fn work_board_hides_bots_and_runs_of_other_projects_from_a_phone_limited_to_one_project() {
    let fx = Harness::start("phone-scope").await;
    for id in ["proj-a", "proj-b"] {
        fx.db()
            .create_project(&json!({ "id": id, "name": id, "path": fx.root.join(id) }))
            .expect("create project");
    }
    let mut bot_ids = Vec::new();
    for (name, slug, project) in [
        ("Mine Bot", "mine-bot", json!("proj-a")),
        ("Theirs Secret Bot", "theirs-bot", json!("proj-b")),
        ("Unbound Bot", "unbound-bot", Value::Null),
    ] {
        let mut body = json!({ "displayName": name, "slug": slug, "role": "researcher" });
        if !project.is_null() {
            body["projectId"] = project;
        }
        let (st, created) = send(fx.port, "POST", "/api/bots", Some(&body)).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        bot_ids.push(created["bot"]["botId"].as_str().expect("botId").to_string());
    }
    for index in 0..3 {
        insert_run(
            fx.db(),
            &format!("mine-{index}"),
            &bot_ids[0],
            None,
            "RUNNING",
            1_000 - index,
        );
        insert_run(
            fx.db(),
            &format!("theirs-{index}"),
            &bot_ids[1],
            None,
            "RUNNING",
            9_000 - index,
        );
        insert_run(
            fx.db(),
            &format!("unbound-{index}"),
            &bot_ids[2],
            None,
            "RUNNING",
            500 - index,
        );
    }
    let board = async |token: &str, params: &str| {
        let uri = format!("/api/bots/board?view=snapshot{params}");
        let (st, snap) = send_with_auth(fx.port, "GET", &uri, Some(token), None).await;
        assert_eq!(st, StatusCode::OK, "{token} {params}: {snap}");
        snap
    };

    for token in [TEST_TOKEN, PHONE_ALL] {
        let snap = board(token, "").await;
        assert_eq!(snap["bots"].as_array().map(Vec::len), Some(3), "{token}");
        assert_eq!(row_ids(&snap).len(), 9, "{token}");
        assert_eq!(snap["workingCount"], 9, "{token}");
    }
    for token in [PHONE_A, PHONE_A_READONLY] {
        let first = board(token, "&limit=4").await;
        let visible_bots: BTreeSet<&str> = first["bots"]
            .as_array()
            .expect("bots")
            .iter()
            .map(|bot| bot["botId"].as_str().expect("botId"))
            .collect();
        assert_eq!(
            visible_bots,
            BTreeSet::from([bot_ids[0].as_str(), bot_ids[2].as_str()]),
            "{token}"
        );
        assert_eq!(first["workingCount"], 6, "{token}");
        assert_eq!(
            row_ids(&first),
            ["bot:mine-0", "bot:mine-1", "bot:mine-2", "bot:unbound-0"],
            "{token}"
        );
        let cursor = first["nextCursor"].as_str().expect("cursor");
        let second = board(token, &format!("&limit=4&cursor={cursor}")).await;
        assert_eq!(
            row_ids(&second),
            ["bot:unbound-1", "bot:unbound-2"],
            "{token}"
        );
        assert!(second["nextCursor"].is_null(), "{token}");

        let missing = board(token, "&botId=missing-bot").await;
        for hidden in [
            board(token, &format!("&botId={}", bot_ids[1])).await,
            board(token, "&search=theirs").await,
            board(token, "&search=secret").await,
        ] {
            assert_eq!(hidden["rows"], json!([]), "{token}");
            assert_eq!(hidden["bots"], missing["bots"], "{token}");
            assert_eq!(hidden["nextCursor"], missing["nextCursor"], "{token}");
        }
        for snap in [first, second] {
            let text = snap.to_string();
            assert!(!text.contains("Secret"), "{token}: {text}");
            assert!(!text.contains("theirs"), "{token}: {text}");
        }
    }
    fx.stop();
}

async fn snapshot_epoch(port: u16) -> i64 {
    let (st, snap) = send(port, "GET", "/api/bots/board?view=snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(snap["seq"], 1);
    snap["epoch"].as_i64().expect("epoch")
}

fn store_epoch(db: &DeskDb, epoch: i64) {
    db.set_policy_flag("work_board_epoch", &epoch.to_string())
        .expect("store epoch");
}

#[tokio::test]
async fn work_board_epoch_never_goes_back_across_restart_clock_rollback_or_restored_database() {
    let fx = Harness::start("epoch").await;
    let first = snapshot_epoch(fx.port).await;

    let fx = fx.restart("epoch-restarted").await;
    let restarted = snapshot_epoch(fx.port).await;
    assert!(restarted > first, "{restarted} <= {first}");

    let ahead_of_clock = restarted + 86_400_000;
    store_epoch(fx.db(), ahead_of_clock);
    let fx = fx.restart("epoch-clock-rollback").await;
    assert_eq!(snapshot_epoch(fx.port).await, ahead_of_clock + 1);

    store_epoch(fx.db(), first - 1);
    let fx = fx.restart("epoch-restored-database").await;
    let restored = snapshot_epoch(fx.port).await;
    assert!(restored > restarted, "{restored} <= {restarted}");
    fx.stop();
}

#[tokio::test]
async fn work_board_epoch_follows_startup_order_not_first_request_order() {
    let older = Harness::start("epoch-older").await;
    let newer = Harness::start_at(
        older.root.clone(),
        older.data_dir.clone(),
        older.root.join("lock-newer"),
        "epoch-newer",
    )
    .await;
    let newer_epoch = snapshot_epoch(newer.port).await;
    let older_epoch = snapshot_epoch(older.port).await;
    assert!(older_epoch < newer_epoch, "{older_epoch} >= {newer_epoch}");
    newer.stop();
    older.stop();
}

#[tokio::test]
async fn work_board_seq_is_unique_and_ordered_for_concurrent_requests() {
    let fx = Harness::start("seq").await;
    let port = fx.port;
    let requests: Vec<_> = (0..16)
        .map(|_| {
            tokio::spawn(
                async move { send(port, "GET", "/api/bots/board?view=snapshot", None).await },
            )
        })
        .collect();
    let mut stamps = Vec::new();
    for request in requests {
        let (st, snap) = request.await.expect("join");
        assert_eq!(st, StatusCode::OK, "{snap}");
        stamps.push((
            snap["seq"].as_i64().expect("seq"),
            snap["asOf"].as_i64().expect("asOf"),
            snap["epoch"].as_i64().expect("epoch"),
        ));
    }
    stamps.sort_unstable();
    let seqs: Vec<i64> = stamps.iter().map(|stamp| stamp.0).collect();
    assert_eq!(seqs, (1..=16).collect::<Vec<i64>>());
    assert!(stamps.windows(2).all(|pair| pair[0].1 <= pair[1].1));
    assert!(stamps.iter().all(|stamp| stamp.2 == stamps[0].2));
    fx.stop();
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
            "role": "researcher"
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
    let touch = |run_id: &str, updated_at: i64| {
        fx.db()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE bot_runs SET updated_at = ?2 WHERE run_id = ?1",
                    params![run_id, updated_at],
                )?;
                Ok(())
            })
            .expect("touch run");
    };

    touch("r-5", 6_000);
    let p2_uri = format!("/api/bots/board?view=snapshot&limit=1&cursor={c1}");
    let (st, p2) = send(fx.port, "GET", &p2_uri, None).await;
    assert_eq!(st, StatusCode::OK, "{p2}");
    assert_snapshot_matches_contract(&p2, &fixture);
    assert_eq!(p2["seq"], 2);
    assert_eq!(row_ids(&p2), ["bot:r-3"]);
    let c2 = p2["nextCursor"].as_str().expect("cursor 2").to_string();

    touch("r-1", 4_500);
    let zeros = "0".repeat(64);
    for cursor in [c2, format!("0:1:{zeros}:bot:z")] {
        let uri = format!("/api/bots/board?view=snapshot&limit=1&cursor={cursor}");
        let (st, refused) = send(fx.port, "GET", &uri, None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{refused}");
        assert_eq!(refused["error"]["code"], "cursor_stale");
        assert!(refused.get("rows").is_none(), "{refused}");
    }

    let mut served = Vec::new();
    let mut cursor = String::new();
    loop {
        let uri = format!("/api/bots/board?view=snapshot&limit=2&cursor={cursor}");
        let (st, page) = send(fx.port, "GET", &uri, None).await;
        assert_eq!(st, StatusCode::OK, "{page}");
        served.extend(row_ids(&page));
        match page["nextCursor"].as_str() {
            Some(next) => cursor = next.to_string(),
            None => break,
        }
    }
    assert_eq!(
        served,
        ["bot:r-5", "bot:r-1", "bot:r-4", "bot:r-3", "bot:r-2"]
    );
    fx.stop();
}
