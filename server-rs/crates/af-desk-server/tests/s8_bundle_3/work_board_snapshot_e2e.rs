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
const PHONE_A: &str = "cds_phone_project_a";
const PHONE_A_READONLY: &str = "cds_phone_project_a_readonly";
const PHONE_ALL: &str = "cds_phone_every_project";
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
            enable_ssh_attach: false,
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

fn assert_strict_snapshot_shape(snap: &Value) {
    let expected_top: BTreeSet<String> = [
        "kind",
        "epoch",
        "seq",
        "asOf",
        "workingCount",
        "needsYouCount",
        "bots",
        "rows",
        "nextCursor",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(object_keys(snap), expected_top, "{snap}");
    assert_eq!(snap["kind"], "snapshot");
    assert!(snap["epoch"].as_u64().is_some());
    assert!(snap["seq"].as_u64().is_some());
    assert!(snap["asOf"].as_u64().is_some());
    assert!(snap["workingCount"].as_u64().is_some());
    assert!(snap["needsYouCount"].as_u64().is_some());
    assert!(
        snap["nextCursor"].is_null() || snap["nextCursor"].as_str().is_some_and(|s| !s.is_empty())
    );

    let expected_bot: BTreeSet<String> = [
        "botId",
        "displayName",
        "workingCount",
        "needsYouCount",
        "activeRing",
        "estopped",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    for bot in snap["bots"].as_array().expect("bots array") {
        assert_eq!(object_keys(bot), expected_bot, "{bot}");
        assert!(bot["botId"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(bot["displayName"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(bot["workingCount"].as_u64().is_some());
        assert!(bot["needsYouCount"].as_u64().is_some());
        assert!(bot["activeRing"].is_boolean());
        assert!(bot["estopped"].is_boolean());
    }

    let expected_row: BTreeSet<String> = [
        "truth",
        "rowId",
        "bucket",
        "botId",
        "runId",
        "botRunState",
        "deliverableSealed",
        "title",
        "unread",
        "updatedAt",
        "stopReason",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    for row in snap["rows"].as_array().expect("rows array") {
        assert_eq!(object_keys(row), expected_row, "{row}");
        assert_eq!(row["truth"], "bot");
        assert!(row["rowId"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(row["title"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(row["unread"], false);
        assert!(row["deliverableSealed"].is_boolean());
        assert!(row["updatedAt"].as_u64().is_some());
        let reason = &row["stopReason"];
        assert!(
            reason.is_null()
                || (reason["kind"] == "human_hold"
                    && matches!(reason["mode"].as_str(), Some("held" | "paused")))
                || (reason["kind"] == "estop" && reason["estopEpoch"].as_u64().is_some()),
            "unexpected stopReason: {reason}"
        );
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
            "INSERT INTO bot_runs (run_id, bot_id, routine_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 'custom', ?1, 'owner', 0, 1, 1, ?4, 1, ?5, ?5)",
            params![run_id, bot_id, routine_id, state, updated_at],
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
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, change_seq, watermark_json, consecutive_errors, watch_disabled, updated_at) \
             VALUES (?1, ?2, ?3, 1, 1, ?4, 0, 0, ?5)",
            params![
                watch_id,
                bot_id,
                routine_id,
                json!({ "routineMeta": { "title": title } }).to_string(),
                updated_at
            ],
        )?;
        Ok(())
    })
    .expect("insert routine title");
}

fn insert_sealed_deliverable(db: &DeskDb, deliverable_id: &str, run_id: &str, bot_id: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_deliverables (deliverable_id, run_id, bot_id, type, artifact_sha256, bytes, vault_ref, receipt_state, signoff_required) \
             VALUES (?1, ?2, ?3, 'research_report', ?4, 10, 'vault:test', 'SEALED', 0)",
            params![deliverable_id, run_id, bot_id, "a".repeat(64)],
        )?;
        Ok(())
    })
    .expect("insert deliverable");
}

#[tokio::test]
async fn work_board_snapshot_matches_contract_and_keeps_legacy_default_compatible() {
    let fx = Harness::start("contract").await;

    let (st_unauth_default, body_unauth_default) =
        send_with_auth(fx.port, "GET", "/api/bots/board", None, None).await;
    let (st_unauth_snap, body_unauth_snap) =
        send_with_auth(fx.port, "GET", "/api/bots/board?view=snapshot", None, None).await;
    assert_eq!(st_unauth_snap, st_unauth_default);
    assert_eq!(st_unauth_snap, StatusCode::UNAUTHORIZED);
    assert_eq!(body_unauth_snap, body_unauth_default);

    let (st, created_alpha) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({ "displayName": "Alpha Bot", "slug": "alpha", "role": "researcher" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_alpha}");
    let bot_alpha = created_alpha["bot"]["botId"]
        .as_str()
        .expect("bot_alpha")
        .to_string();

    let (st, created_paused) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({ "displayName": "Paused Bot", "slug": "paused-bot", "role": "writer" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_paused}");
    let bot_paused = created_paused["bot"]["botId"]
        .as_str()
        .expect("bot_paused")
        .to_string();

    let (st, created_archived) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({ "displayName": "Archived Bot", "slug": "archived-bot", "role": "writer" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_archived}");
    let bot_archived = created_archived["bot"]["botId"]
        .as_str()
        .expect("bot_archived")
        .to_string();

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = ?1",
                [&bot_paused],
            )?;
            conn.execute(
                "UPDATE bots SET state = 'archived' WHERE bot_id = ?1",
                [&bot_archived],
            )?;
            Ok(())
        })
        .expect("update bot states");

    insert_routine_title(fx.db(), "w-1", &bot_alpha, "daily", "Daily Digest", 10);
    insert_run(
        fx.db(),
        "run-wait",
        &bot_alpha,
        Some("daily"),
        "WAITING_APPROVAL",
        300,
    );
    insert_run(fx.db(), "run-work", &bot_paused, None, "RUNNING", 200);
    insert_run(fx.db(), "run-done", &bot_alpha, None, "DONE", 150);
    insert_run(fx.db(), "run-estop", &bot_alpha, None, "ESTOPPED", 100);
    insert_run(fx.db(), "run-plan", &bot_alpha, None, "QUEUED", 50);
    insert_run(fx.db(), "run-arch", &bot_archived, None, "RUNNING", 999);
    insert_sealed_deliverable(fx.db(), "del-1", "run-done", &bot_alpha);

    let (st, strict) = send(fx.port, "GET", "/api/bots/board?view=snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{strict}");
    assert_strict_snapshot_shape(&strict);
    assert_eq!(strict["workingCount"], 1);
    assert_eq!(strict["needsYouCount"], 1);
    assert_eq!(
        row_ids(&strict),
        [
            "bot:run-wait",
            "bot:run-work",
            "bot:run-done",
            "bot:run-estop",
            "bot:run-plan"
        ]
    );
    assert_eq!(strict["rows"][0]["title"], "Daily Digest");
    assert_eq!(strict["rows"][0]["bucket"], "needs_you");
    assert_eq!(strict["rows"][0]["stopReason"], Value::Null);
    assert_eq!(strict["rows"][1]["title"], "Paused Bot");
    assert_eq!(
        strict["rows"][1]["stopReason"],
        json!({ "kind": "human_hold", "mode": "paused" })
    );
    assert_eq!(strict["rows"][2]["deliverableSealed"], true);
    assert_eq!(strict["rows"][2]["bucket"], "closed");
    assert_eq!(strict["rows"][3]["stopReason"]["kind"], "estop");
    assert_eq!(strict["rows"][4]["bucket"], "planned");
    assert!(strict["nextCursor"].is_null());

    let (st, default_board) = send(fx.port, "GET", "/api/bots/board", None).await;
    assert_eq!(st, StatusCode::OK, "{default_board}");
    for field in [
        "kind",
        "epoch",
        "seq",
        "asOf",
        "workingCount",
        "needsYouCount",
        "bots",
        "rows",
        "nextCursor",
        "items",
        "approvals",
    ] {
        assert!(
            default_board.get(field).is_some(),
            "missing {field}: {default_board}"
        );
    }
    assert_eq!(default_board["kind"], "snapshot");
    assert_eq!(default_board["workingCount"], 1);
    assert_eq!(default_board["needsYouCount"], 1);
    assert_eq!(default_board["rows"], strict["rows"]);
    assert_eq!(default_board["items"], default_board["bots"]);
    assert!(default_board["approvals"].is_array());
    let alpha_entry = default_board["bots"]
        .as_array()
        .expect("bots")
        .iter()
        .find(|b| b["botId"] == bot_alpha.as_str())
        .expect("alpha entry");
    assert_eq!(alpha_entry["needsYouCount"], 1);
    assert_eq!(alpha_entry["workingCount"], 0);
    assert_eq!(alpha_entry["activeRing"], false);
    assert_eq!(alpha_entry["estopped"], false);
    assert!(alpha_entry["effectiveWriteScope"]["direct"]["mode"].is_string());

    let (st, filtered) = send(
        fx.port,
        "GET",
        &format!("/api/bots/board?botId={bot_alpha}&bucket=needs_you&search=digest"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{filtered}");
    assert_eq!(row_ids(&filtered), ["bot:run-wait"]);
    assert_eq!(filtered["workingCount"], 0);
    assert_eq!(filtered["needsYouCount"], 1);

    let (st, automations) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&bucket=automations",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{automations}");
    assert_eq!(automations["rows"], json!([]));
    assert!(automations["nextCursor"].is_null());

    let (st_view, err_view) = send(fx.port, "GET", "/api/bots/board?view=unknown", None).await;
    assert_eq!(st_view, StatusCode::BAD_REQUEST, "{err_view}");
    assert_eq!(err_view["error"]["code"], "invalid_view", "{err_view}");

    for (query, code) in [
        ("view=", "invalid_view"),
        ("view=snapshot&bucket=bad", "invalid_bucket"),
        ("bucket=bad", "invalid_bucket"),
        ("view=snapshot&limit=0", "invalid_limit"),
        ("limit=201", "invalid_limit"),
        ("view=snapshot&limit=abc", "invalid_limit"),
        ("view=snapshot&cursor=bad", "invalid_cursor"),
        ("cursor=bad", "invalid_cursor"),
        (
            &format!("view=snapshot&cursor=-1:1:{}:bot:a", "0".repeat(64)),
            "invalid_cursor",
        ),
        (
            &format!("view=snapshot&cursor=1:1:{}:bot:a", "F".repeat(64)),
            "invalid_cursor",
        ),
    ] {
        let (st, err) = send(fx.port, "GET", &format!("/api/bots/board?{query}"), None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{query}: {err}");
        assert_eq!(err["error"]["code"], code, "{query}: {err}");
    }

    fx.stop();
}

#[tokio::test]
async fn work_board_hides_foreign_projects_across_both_views() {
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

    fx.db()
        .with_conn(|conn| {
            for (approval_id, bot_id, run_id) in [
                ("action-mine", &bot_ids[0], "mine-0"),
                ("action-secret", &bot_ids[1], "theirs-0"),
                ("action-free", &bot_ids[2], "unbound-0"),
            ] {
                conn.execute(
                    "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?1, 'send', 0, 0, ?4, 1, 'pending', 1, 9999999999999)",
                    params![approval_id, bot_id, run_id, "b".repeat(64)],
                )?;
            }
            Ok(())
        })
        .expect("seed approvals");

    for token in [TEST_TOKEN, PHONE_ALL] {
        let (st, snap) = send_with_auth(
            fx.port,
            "GET",
            "/api/bots/board?view=snapshot",
            Some(token),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{token}: {snap}");
        assert_eq!(snap["bots"].as_array().map(Vec::len), Some(3), "{token}");
        assert_eq!(row_ids(&snap).len(), 9, "{token}");
        assert_eq!(snap["workingCount"], 9, "{token}");
    }

    for token in [PHONE_A, PHONE_A_READONLY] {
        for suffix in ["?view=snapshot&limit=4", "?limit=4"] {
            let uri = format!("/api/bots/board{suffix}");
            let (st, first) = send_with_auth(fx.port, "GET", &uri, Some(token), None).await;
            assert_eq!(st, StatusCode::OK, "{token} {suffix}: {first}");
            let visible_bots: BTreeSet<&str> = first["bots"]
                .as_array()
                .expect("bots")
                .iter()
                .map(|bot| bot["botId"].as_str().expect("botId"))
                .collect();
            assert_eq!(
                visible_bots,
                BTreeSet::from([bot_ids[0].as_str(), bot_ids[2].as_str()]),
                "{token} {suffix}"
            );
            assert_eq!(first["workingCount"], 6, "{token} {suffix}");
            assert_eq!(
                row_ids(&first),
                ["bot:mine-0", "bot:mine-1", "bot:mine-2", "bot:unbound-0"],
                "{token} {suffix}"
            );
            let cursor = first["nextCursor"].as_str().expect("cursor");
            let next_uri = if suffix.contains("view=snapshot") {
                format!("/api/bots/board?view=snapshot&limit=4&cursor={cursor}")
            } else {
                format!("/api/bots/board?limit=4&cursor={cursor}")
            };
            let (st, second) = send_with_auth(fx.port, "GET", &next_uri, Some(token), None).await;
            assert_eq!(st, StatusCode::OK, "{token} {next_uri}: {second}");
            assert_eq!(
                row_ids(&second),
                ["bot:unbound-1", "bot:unbound-2"],
                "{token}"
            );
            assert!(second["nextCursor"].is_null(), "{token}");

            for snap in [&first, &second] {
                let text = snap.to_string();
                assert!(!text.contains("Secret"), "{token} {suffix}: {text}");
                assert!(!text.contains("theirs"), "{token} {suffix}: {text}");
                assert!(!text.contains("action-secret"), "{token} {suffix}: {text}");
            }
            if !suffix.contains("view=snapshot") {
                let approval_ids: BTreeSet<&str> = first["approvals"]
                    .as_array()
                    .expect("approvals")
                    .iter()
                    .map(|a| a["approvalId"].as_str().expect("approvalId"))
                    .collect();
                assert_eq!(
                    approval_ids,
                    BTreeSet::from(["action-mine", "action-free"]),
                    "{token}"
                );
            }
        }

        let (st, missing) = send_with_auth(
            fx.port,
            "GET",
            "/api/bots/board?view=snapshot&botId=missing-bot",
            Some(token),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{token}: {missing}");
        for query in [
            format!("view=snapshot&botId={}", bot_ids[1]),
            "view=snapshot&search=theirs".to_string(),
            "view=snapshot&search=secret".to_string(),
        ] {
            let (st, hidden) = send_with_auth(
                fx.port,
                "GET",
                &format!("/api/bots/board?{query}"),
                Some(token),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{token} {query}: {hidden}");
            assert_eq!(hidden["rows"], json!([]), "{token} {query}");
            assert_eq!(hidden["bots"], missing["bots"], "{token} {query}");
            assert_eq!(
                hidden["nextCursor"], missing["nextCursor"],
                "{token} {query}"
            );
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
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('work_board_epoch', ?1, ?1) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            [epoch.to_string()],
        )?;
        Ok(())
    })
    .expect("store epoch");
}

#[tokio::test]
async fn work_board_epoch_is_monotonic_and_seq_increases_concurrently() {
    let fx = Harness::start("epoch-seq").await;
    let first = snapshot_epoch(fx.port).await;

    let mut handles = Vec::new();
    for _ in 0..8 {
        let port = fx.port;
        handles.push(tokio::spawn(async move {
            let (st, snap) = send(port, "GET", "/api/bots/board?view=snapshot", None).await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            snap["seq"].as_i64().expect("seq")
        }));
    }
    let mut seqs = BTreeSet::new();
    for h in handles {
        let seq = h.await.expect("join");
        assert!(seqs.insert(seq), "duplicate seq {seq}");
    }
    assert_eq!(seqs.len(), 8);
    assert_eq!(*seqs.iter().min().expect("min"), 2);
    assert_eq!(*seqs.iter().max().expect("max"), 9);

    let fx = fx.restart("epoch-restart").await;
    let after_restart = snapshot_epoch(fx.port).await;
    assert!(after_restart > first, "{after_restart} <= {first}");

    let future_epoch = after_restart + 1_000_000;
    store_epoch(fx.db(), future_epoch);
    let fx = fx.restart("epoch-rollback").await;
    let after_rollback = snapshot_epoch(fx.port).await;
    assert_eq!(after_rollback, future_epoch + 1);

    fx.stop();
}

#[tokio::test]
async fn work_board_paging_handles_ties_updates_and_stale_cursors() {
    let fx = Harness::start("paging").await;
    let (st, created) = send(
        fx.port,
        "POST",
        "/api/bots",
        Some(&json!({ "displayName": "Pager Bot", "slug": "pager", "role": "researcher" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();

    insert_run(fx.db(), "run-c", &bot_id, None, "RUNNING", 500);
    insert_run(fx.db(), "run-b", &bot_id, None, "RUNNING", 500);
    insert_run(fx.db(), "run-a", &bot_id, None, "RUNNING", 500);
    insert_run(fx.db(), "run-0", &bot_id, None, "DONE", 100);

    let (st, page1) = send(fx.port, "GET", "/api/bots/board?limit=2", None).await;
    assert_eq!(st, StatusCode::OK, "{page1}");
    assert_eq!(row_ids(&page1), ["bot:run-c", "bot:run-b"]);
    let cursor = page1["nextCursor"].as_str().expect("cursor").to_string();

    fx.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bot_runs SET state = 'DONE' WHERE run_id = 'run-c'",
                [],
            )?;
            Ok(())
        })
        .expect("update already sent row");

    let (st, page2) = send(
        fx.port,
        "GET",
        &format!("/api/bots/board?limit=2&cursor={cursor}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page2}");
    assert_eq!(row_ids(&page2), ["bot:run-a", "bot:run-0"]);
    assert!(page2["nextCursor"].is_null());

    insert_run(fx.db(), "run-new", &bot_id, None, "RUNNING", 900);
    let (st, stale) = send(
        fx.port,
        "GET",
        &format!("/api/bots/board?view=snapshot&limit=2&cursor={cursor}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "cursor_stale", "{stale}");

    let (st, stale_default) = send(
        fx.port,
        "GET",
        &format!("/api/bots/board?limit=2&cursor={cursor}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_default}");
    assert_eq!(
        stale_default["error"]["code"], "cursor_stale",
        "{stale_default}"
    );

    let (st, filtered_page1) = send(
        fx.port,
        "GET",
        "/api/bots/board?view=snapshot&bucket=in_progress&limit=2",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{filtered_page1}");
    assert_eq!(row_ids(&filtered_page1), ["bot:run-new", "bot:run-b"]);
    let filter_cursor = filtered_page1["nextCursor"]
        .as_str()
        .expect("filter cursor")
        .to_string();

    for path in [
        format!("/api/bots/board?view=snapshot&limit=2&cursor={filter_cursor}"),
        format!(
            "/api/bots/board?view=snapshot&bucket=in_progress&search=run-&limit=2&cursor={filter_cursor}"
        ),
        format!(
            "/api/bots/board?view=snapshot&bucket=in_progress&botId={bot_id}&limit=2&cursor={filter_cursor}"
        ),
    ] {
        let (st, body) = send(fx.port, "GET", &path, None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{path}: {body}");
        assert_eq!(body["error"]["code"], "cursor_stale", "{path}: {body}");
    }

    let fx = fx.restart("paging-epoch-change").await;
    let (st, after_restart) = send(
        fx.port,
        "GET",
        &format!("/api/bots/board?view=snapshot&bucket=in_progress&limit=2&cursor={filter_cursor}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{after_restart}");
    assert_eq!(
        after_restart["error"]["code"], "cursor_stale",
        "{after_restart}"
    );

    fx.stop();
}
