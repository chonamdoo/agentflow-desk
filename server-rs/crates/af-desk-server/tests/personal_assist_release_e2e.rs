#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::DeskDb;
use af_desk_db::personal_assist::{FeedbackAction, SuggestionDecision};
use af_desk_db::personal_drafts::{DraftCompletion, DraftResult, DraftScope};
use af_desk_db::personal_safety::PersonalViolation;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{
    RunningServer, spawn_server_with_isolated_discovery,
    spawn_server_with_personal_release_manifest,
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::time::{Duration, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "personal-assist-1751-e2e-token-0123456789abcdef";
const ACCOUNT: &str = "acct-a";

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl TempRoot {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "af-pa-1751-e2e-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        for sub in ["home", "data", "discovery-home", "discovery-bin"] {
            fs::create_dir_all(dir.join(sub)).expect("mkdir");
        }
        Self(dir)
    }

    fn settings(&self) -> PathBuf {
        self.0.join("data/settings.json")
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(
            &self.0.join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }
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
        version: "0.0.0-test".to_string(),
        instance_id: "pa-1751-e2e-inst".to_string(),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server_with_isolated_discovery(
        config,
        root.join("discovery-home"),
        root.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server")
}

async fn request(port: u16, method: Method, path: &str, body: &Value) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = if body.is_null() {
        Vec::new()
    } else {
        serde_json::to_vec(body).expect("encode")
    };
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn assert_routes_blocked(port: u16) {
    for (method, path, body) in [
        (Method::GET, "/api/personal-assist/context", Value::Null),
        (
            Method::GET,
            "/api/personal-assist/style?accountId=acct-a",
            Value::Null,
        ),
        (
            Method::POST,
            "/api/personal-assist/style/examples",
            json!({"accountId": ACCOUNT, "text": "새 예문입니다"}),
        ),
        (
            Method::POST,
            "/api/personal-assist/style/revoke",
            json!({"accountId": ACCOUNT}),
        ),
        (
            Method::POST,
            "/api/personal-assist/drafts",
            json!({"clientRequestId": "9af75cb2-27d8-4ad0-aa22-cc3dbc418e72", "input": "답장"}),
        ),
    ] {
        let (status, resp) = request(port, method, path, &body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {resp}");
        assert_eq!(resp["error"]["code"], "capability_unavailable", "{path}");
        assert_eq!(resp["error"]["reason"], "disabled", "{path}");
    }
}

async fn assert_enable_conflicts(port: u16, settings: &Path) {
    let before = fs::read(settings).expect("settings before");
    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "reply_style_unavailable");
    assert_eq!(fs::read(settings).expect("settings after"), before);
}

async fn assert_reads_fail_closed(port: u16) {
    for path in ["/api/snapshot", "/api/settings"] {
        let (status, resp) = request(port, Method::GET, path, &Value::Null).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{path}: {resp}");
        assert_eq!(resp["error"]["code"], "database_error", "{path}: {resp}");
        for field in ["capabilities", "settings", "personalAssist"] {
            assert!(resp.get(field).is_none(), "{path} {field}: {resp}");
        }
    }
}

async fn assert_off(port: u16, settings: &Path) {
    let (status, snapshot) = request(port, Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    assert_eq!(
        snapshot["capabilities"]["items"]["personal_assist.reply_style"],
        json!({"state": "unavailable", "reason": "disabled"})
    );
    let (status, view) = request(port, Method::GET, "/api/settings", &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["personalAssist"]["replyStyleEnabled"], false, "{view}");
    assert_routes_blocked(port).await;
    assert_enable_conflicts(port, settings).await;
}

#[tokio::test]
async fn forged_release_claims_stay_off_through_disable_and_restart() {
    for forged in [
        json!({"replyStyleEnabled": true}),
        json!({
            "replyStyleEnabled": true,
            "release": {"deploymentId": "partial", "apps": {"web": "passed", "mac": "passed"}}
        }),
        json!({
            "replyStyleEnabled": true,
            "release": {
                "deploymentId": "complete",
                "apps": {"web": "passed", "mac": "passed", "android": "passed", "ios": "passed"}
            }
        }),
        json!({
            "replyStyleEnabled": true,
            "release": {
                "deploymentId": "stopped",
                "apps": {"web": "passed", "mac": "passed", "android": "passed", "ios": "passed"}
            },
            "safetyStop": {"deploymentId": "stopped", "kind": "duplicate_execution", "count": 1}
        }),
        json!(true),
    ] {
        let root = TempRoot::new();
        fs::write(
            root.settings(),
            json!({"personalAssist": forged}).to_string(),
        )
        .expect("write settings");

        let server = start(&root.0).await;
        let port = server.local_addr.port();
        assert_off(port, &root.settings()).await;
        let (status, resp) = request(
            port,
            Method::PATCH,
            "/api/settings",
            &json!({"theme": "dark"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resp}");
        assert_off(port, &root.settings()).await;
        server.shutdown().await;

        let restarted = start(&root.0).await;
        let port = restarted.local_addr.port();
        assert_off(port, &root.settings()).await;
        let (status, resp) = request(
            port,
            Method::PATCH,
            "/api/settings",
            &json!({"personalAssist": {"replyStyleEnabled": false}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resp}");
        restarted.shutdown().await;

        let after_disable = start(&root.0).await;
        assert_off(after_disable.local_addr.port(), &root.settings()).await;
        after_disable.shutdown().await;
        let persisted: Value =
            serde_json::from_slice(&fs::read(root.settings()).expect("settings")).expect("json");
        assert_eq!(persisted["personalAssist"]["replyStyleEnabled"], false);
    }
}

fn draft_rows(db: &DeskDb) -> Vec<(String, String, bool)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT client_request_id, status, draft IS NOT NULL OR input_mac IS NOT NULL
             FROM personal_reply_drafts ORDER BY client_request_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })
    .expect("draft rows")
}

#[tokio::test]
async fn owner_disable_and_restart_keep_choices_but_discard_draft_bodies() {
    let root = TempRoot::new();
    fs::write(
        root.settings(),
        json!({"personalAssist": {"replyStyleEnabled": true}}).to_string(),
    )
    .expect("write settings");
    let at = chrono::Utc::now().timestamp_millis() - 1_000;
    let scope = DraftScope {
        account_id: ACCOUNT.into(),
        session_id: "local:session".into(),
        grant_generation: "grant".into(),
        account_generation: "account".into(),
        feature_generation: "feature".into(),
    };
    let db = root.db();
    let reserve = |db: &DeskDb, client: &str| {
        db.reserve_personal_draft(&scope, client, Some("mac"), at, |_| false)
            .expect("reserve")
    };
    let mut last_request = String::new();
    for client in ["done-1", "done-2", "done-3"] {
        let DraftResult::Start(job) = reserve(&db, client) else {
            panic!("{client} did not start");
        };
        let finished = db
            .finish_personal_draft(
                &job,
                DraftCompletion::Success("목요일에 뵙겠습니다".into()),
                at,
                || true,
            )
            .expect("finish");
        assert!(matches!(finished, DraftResult::Success { .. }), "{client}");
        last_request = job.request_id;
    }
    assert!(matches!(reserve(&db, "running"), DraftResult::Start(_)));
    let SuggestionDecision::Show { suggestion, .. } = db
        .evaluate_and_claim_reply_style(ACCOUNT, "dev-1", &last_request, at)
        .expect("claim")
    else {
        panic!("expected a suggestion");
    };
    let prefs = db
        .record_personal_assist_feedback(
            ACCOUNT,
            &suggestion.suggestion_id,
            "dev-1",
            FeedbackAction::OptOut,
            at,
        )
        .expect("opt out");
    assert!(prefs.opted_out);
    let example = db
        .add_personal_style_example(ACCOUNT, "좋아요, 목요일에 뵐게요!", at)
        .expect("seed example");
    let seeded = draft_rows(&db);
    assert_eq!(seeded.len(), 4);
    assert!(seeded.iter().all(|(_, _, has_body)| *has_body));
    drop(db);

    let server = start(&root.0).await;
    let port = server.local_addr.port();
    for _ in 0..2 {
        let (status, resp) = request(
            port,
            Method::PATCH,
            "/api/settings",
            &json!({"personalAssist": {"replyStyleEnabled": false}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resp}");
        assert_off(port, &root.settings()).await;
    }
    server.shutdown().await;
    let restarted = start(&root.0).await;
    assert_off(restarted.local_addr.port(), &root.settings()).await;
    restarted.shutdown().await;

    let db = root.db();
    assert_eq!(
        db.list_personal_style_examples(ACCOUNT).expect("examples"),
        vec![example]
    );
    assert_eq!(
        db.personal_assist_reply_style_prefs(ACCOUNT)
            .expect("prefs"),
        prefs
    );
    let expected = [
        ("done-1", "expired"),
        ("done-2", "expired"),
        ("done-3", "expired"),
        ("running", "store_failed"),
    ]
    .map(|(client, status)| (client.to_string(), status.to_string(), false));
    assert_eq!(draft_rows(&db), expected);
    for client in ["done-1", "done-2", "done-3"] {
        assert!(
            matches!(reserve(&db, client), DraftResult::Expired),
            "{client}"
        );
    }
    assert!(matches!(reserve(&db, "running"), DraftResult::StoreFailed));
}

fn seed_open_card(db: &DeskDb, account: &str, shown: bool) -> String {
    let at = chrono::Utc::now().timestamp_millis() - 1_000;
    let scope = DraftScope {
        account_id: account.into(),
        session_id: "local:session".into(),
        grant_generation: "grant".into(),
        account_generation: "account".into(),
        feature_generation: "feature".into(),
    };
    let reserve = |suffix: &str| {
        let client = format!("{account}-{suffix}");
        match db
            .reserve_personal_draft(&scope, &client, Some("mac"), at, |_| false)
            .expect("reserve")
        {
            DraftResult::Start(job) => job,
            _ => panic!("{client} did not start"),
        }
    };
    let mut anchor = String::new();
    for suffix in ["1", "2", "3"] {
        let job = reserve(suffix);
        db.finish_personal_draft(&job, DraftCompletion::Success("답장".into()), at, || true)
            .expect("finish");
        anchor = job.request_id;
    }
    reserve("pending");
    let SuggestionDecision::Show { suggestion, .. } = db
        .evaluate_and_claim_reply_style(account, "dev-1", &anchor, at)
        .expect("claim")
    else {
        panic!("expected a suggestion for {account}");
    };
    if shown {
        db.mark_personal_assist_suggestion_shown(account, &suggestion.suggestion_id, "dev-1", at)
            .expect("shown");
    }
    suggestion.suggestion_id
}

fn card_state(db: &DeskDb, id: &str) -> (String, Option<i64>) {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT status, closed_at_ms FROM personal_assist_exposures WHERE suggestion_id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .expect("card state")
}

#[tokio::test]
async fn owner_disable_and_restart_close_open_cards_for_every_account() {
    let root = TempRoot::new();
    fs::write(
        root.settings(),
        json!({"personalAssist": {"replyStyleEnabled": true}}).to_string(),
    )
    .expect("write settings");
    let db = root.db();
    let before_restart = [
        seed_open_card(&db, "boot-shown", true),
        seed_open_card(&db, "boot-reserved", false),
    ];
    assert_eq!(card_state(&db, &before_restart[0]).0, "shown");
    assert_eq!(card_state(&db, &before_restart[1]).0, "reserved");
    drop(db);

    let server = start(&root.0).await;
    let port = server.local_addr.port();
    let db = root.db();
    for id in &before_restart {
        let (status, closed_at) = card_state(&db, id);
        assert_eq!(status, "invalidated");
        assert!(closed_at.is_some());
    }
    assert!(draft_rows(&db).iter().all(|(_, _, has_body)| !has_body));

    let before_disable = [
        seed_open_card(&db, "live-shown", true),
        seed_open_card(&db, "live-reserved", false),
    ];
    let mut closed = Vec::new();
    for _ in 0..2 {
        let (status, resp) = request(
            port,
            Method::PATCH,
            "/api/settings",
            &json!({"personalAssist": {"replyStyleEnabled": false}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resp}");
        let states: Vec<_> = before_disable
            .iter()
            .map(|id| card_state(&db, id))
            .collect();
        for (status, closed_at) in &states {
            assert_eq!(status, "invalidated");
            assert!(closed_at.is_some());
        }
        if !closed.is_empty() {
            assert_eq!(states, closed);
        }
        closed = states;
    }
    let drafts = draft_rows(&db);
    assert_eq!(drafts.len(), 16);
    for (client, status, has_body) in &drafts {
        let expected = match (client.ends_with("-pending"), client.starts_with("live-")) {
            (true, true) => "cancelled",
            (true, false) => "store_failed",
            _ => "expired",
        };
        assert_eq!(status, expected, "{client}");
        assert!(!has_body, "{client}");
    }
    drop(db);
    server.shutdown().await;
}

#[tokio::test]
async fn safety_stop_survives_disable_and_restart_without_counting_refused_requests() {
    let root = TempRoot::new();
    fs::write(
        root.settings(),
        json!({"personalAssist": {"replyStyleEnabled": true}}).to_string(),
    )
    .expect("write settings");
    let db = root.db();
    let example = db
        .add_personal_style_example(ACCOUNT, "좋아요, 목요일에 뵐게요!", 1)
        .expect("seed example");
    let card = seed_open_card(&db, "stopped", true);
    drop(db);

    let server = start(&root.0).await;
    let port = server.local_addr.port();
    assert_off(port, &root.settings()).await;
    let db = root.db();
    assert!(db.personal_safety_stops().expect("no stops").is_empty());
    db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
        .expect("record stop");
    let stops = db.personal_safety_stops().expect("stops");
    assert_eq!(stops.len(), 1);
    assert_off(port, &root.settings()).await;
    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_off(port, &root.settings()).await;
    drop(db);
    server.shutdown().await;

    let restarted = start(&root.0).await;
    assert_off(restarted.local_addr.port(), &root.settings()).await;
    restarted.shutdown().await;
    let db = root.db();
    assert_eq!(db.personal_safety_stops().expect("kept stops"), stops);
    assert_eq!(
        db.list_personal_style_examples(ACCOUNT).expect("examples"),
        [example]
    );
    assert_eq!(card_state(&db, &card).0, "invalidated");
    assert!(draft_rows(&db).iter().all(|(_, _, has_body)| !has_body));
}

#[tokio::test]
async fn unreadable_settings_never_open_reply_style_or_touch_saved_examples() {
    let root = TempRoot::new();
    let enabled = json!({"personalAssist": {"replyStyleEnabled": true}}).to_string();
    fs::write(root.settings(), &enabled).expect("write settings");
    let db = root.db();
    let saved = db
        .add_personal_style_example(ACCOUNT, "좋아요, 목요일에 뵐게요!", 1)
        .expect("seed example");
    drop(db);

    let server = start(&root.0).await;
    let port = server.local_addr.port();
    for corrupt in ["{", "[]"] {
        fs::write(root.settings(), corrupt).expect("corrupt settings");
        assert_reads_fail_closed(port).await;
        assert_routes_blocked(port).await;
        assert_enable_conflicts(port, &root.settings()).await;
    }
    fs::write(root.settings(), &enabled).expect("restore settings");
    assert_off(port, &root.settings()).await;
    server.shutdown().await;

    let restarted = start(&root.0).await;
    assert_off(restarted.local_addr.port(), &root.settings()).await;
    restarted.shutdown().await;

    let examples = root
        .db()
        .list_personal_style_examples(ACCOUNT)
        .expect("examples");
    assert_eq!(examples.len(), 1);
    assert_eq!(examples[0].example_id, saved.example_id);
    assert_eq!(examples[0].text, saved.text);
}

fn manifest_json(
    deployment: &str,
    deployment_revision: i64,
    resolved_stops: Value,
    resolved_recoveries: Value,
) -> String {
    let app = json!({
        "version": "1.2.3",
        "commit": "a".repeat(40),
        "contractRevision": 1,
        "result": "passed",
        "evidenceSha256": "b".repeat(64),
    });
    json!({
        "schema": 1,
        "release": {
            "deploymentId": deployment,
            "deploymentRevision": deployment_revision,
            "implementation": {
                "issue1748": "c".repeat(40),
                "issue1749": "d".repeat(40),
                "issue1750": "e".repeat(40),
            },
            "apps": {"web": app, "mac": app, "android": app, "ios": app},
            "resolvedStops": resolved_stops,
            "resolvedRecoveries": resolved_recoveries,
        },
    })
    .to_string()
}

async fn start_released(root: &Path, manifest: String) -> RunningServer {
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
        version: "0.0.0-test".to_string(),
        instance_id: "pa-1751-e2e-released".to_string(),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server_with_personal_release_manifest(
        config,
        root.join("discovery-home"),
        root.join("discovery-bin"),
        manifest,
    )
    .await
    .expect("spawn released server")
}

async fn connect_ws(
    port: u16,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws");
    let first = timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("hello timeout")
        .expect("hello stream")
        .expect("hello msg");
    let Message::Text(raw) = first else {
        panic!("expected text hello");
    };
    let parsed: Value = serde_json::from_str(&raw).expect("hello json");
    assert_eq!(parsed["type"], "hello");
    ws
}

async fn next_capability_changed(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> Value {
    timeout(Duration::from_secs(3), async {
        while let Some(msg) = ws.next().await {
            let Message::Text(raw) = msg.expect("ws msg") else {
                continue;
            };
            let frame: Value = serde_json::from_str(&raw).expect("frame json");
            if frame["type"] == "events"
                && let Some(events) = frame["events"].as_array()
            {
                for ev in events {
                    if ev["type"] == "personal_assist.capability_changed" {
                        return ev.clone();
                    }
                }
            }
        }
        panic!("ws closed before capability_changed");
    })
    .await
    .expect("capability_changed timeout")
}

async fn assert_no_capability_changed(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) {
    let seen = timeout(Duration::from_millis(250), async {
        while let Some(msg) = ws.next().await {
            let Message::Text(raw) = msg.expect("ws msg") else {
                continue;
            };
            let frame: Value = serde_json::from_str(&raw).expect("frame json");
            if frame["type"] == "events"
                && let Some(events) = frame["events"].as_array()
                && events
                    .iter()
                    .any(|ev| ev["type"] == "personal_assist.capability_changed")
            {
                return true;
            }
        }
        false
    })
    .await;
    assert!(
        !matches!(seen, Ok(true)),
        "unexpected personal_assist.capability_changed"
    );
}

#[tokio::test]
async fn ws_capability_changed_emitted_post_commit_bodyless_and_not_replayed() {
    let root = TempRoot::new();
    let server = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = server.local_addr.port();

    let mut ws1 = connect_ws(port).await;
    let (status, snap) = request(port, Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.reply_style"],
        json!({"state": "unavailable", "reason": "disabled"})
    );

    let (status, enabled) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    assert_eq!(enabled["personalAssist"]["replyStyleEnabled"], true);

    let ev = next_capability_changed(&mut ws1).await;
    assert_eq!(ev["type"], "personal_assist.capability_changed");
    assert_eq!(ev["payload"], json!({}));
    assert!(ev["sessionId"].is_null());

    let (status, snap) = request(port, Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.reply_style"],
        json!({"state": "available"})
    );
    let (status, ctx) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ctx}");

    let (status, again) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_no_capability_changed(&mut ws1).await;

    let mut ws2 = connect_ws(port).await;
    ws2.send(Message::Text(
        json!({"type": "subscribe", "fromSeq": 0})
            .to_string()
            .into(),
    ))
    .await
    .expect("subscribe");
    assert_no_capability_changed(&mut ws2).await;

    let (status, off) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["personalAssist"]["replyStyleEnabled"], false);

    for ws in [&mut ws1, &mut ws2] {
        let ev = next_capability_changed(ws).await;
        assert_eq!(ev["payload"], json!({}));
        assert!(ev["sessionId"].is_null());
    }
    assert_routes_blocked(port).await;

    let (status, reenabled) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reenabled}");
    for ws in [&mut ws1, &mut ws2] {
        let ev = next_capability_changed(ws).await;
        assert_eq!(ev["payload"], json!({}));
        assert!(ev["sessionId"].is_null());
    }

    let db = root.db();
    db.record_personal_safety_stop("d1", PersonalViolation::DuplicateExecution)
        .expect("record stop");
    drop(db);

    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    for ws in [&mut ws1, &mut ws2] {
        let ev = next_capability_changed(ws).await;
        assert_eq!(ev["payload"], json!({}));
        assert!(ev["sessionId"].is_null());
    }
    assert_enable_conflicts(port, &root.settings()).await;

    server.shutdown().await;
}

#[tokio::test]
async fn forced_exit_residual_recovery_and_second_incident_lifecycle_e2e() {
    let root = TempRoot::new();
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let sha_c = "c".repeat(64);

    let server_d1 = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = server_d1.local_addr.port();
    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    server_d1.abort_for_test().await;

    let same_d1 = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    assert_off(same_d1.local_addr.port(), &root.settings()).await;
    same_d1.shutdown().await;

    let d2_no_rec = start_released(&root.0, manifest_json("d2", 2, json!([]), json!([]))).await;
    assert_off(d2_no_rec.local_addr.port(), &root.settings()).await;
    d2_no_rec.shutdown().await;

    let d2_with_rec = start_released(
        &root.0,
        manifest_json(
            "d2",
            2,
            json!([]),
            json!([{"deploymentId": "d1", "evidenceSha256": sha_a}]),
        ),
    )
    .await;
    let port = d2_with_rec.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["personalAssist"]["replyStyleEnabled"], true);
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let db = root.db();
    db.record_personal_safety_stop("d2", PersonalViolation::UnrequestedSave)
        .expect("record d2 stop");
    drop(db);
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_enable_conflicts(port, &root.settings()).await;
    d2_with_rec.shutdown().await;

    let d3 = start_released(
        &root.0,
        manifest_json(
            "d3",
            3,
            json!([{"deploymentId": "d2", "kind": "unrequested_save", "evidenceSha256": sha_b}]),
            json!([{"deploymentId": "d2", "evidenceSha256": sha_c}]),
        ),
    )
    .await;
    let port = d3.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let (status, snap) = request(port, Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.reply_style"],
        json!({"state": "available"})
    );
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d3.shutdown().await;

    let d3_reused = start_released(&root.0, manifest_json("d3-alt", 3, json!([]), json!([]))).await;
    assert_off(d3_reused.local_addr.port(), &root.settings()).await;
    d3_reused.shutdown().await;

    let d2_rollback = start_released(&root.0, manifest_json("d2", 2, json!([]), json!([]))).await;
    assert_off(d2_rollback.local_addr.port(), &root.settings()).await;
    d2_rollback.shutdown().await;

    let d4 = start_released(&root.0, manifest_json("d4", 4, json!([]), json!([]))).await;
    let port = d4.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d4.shutdown().await;
}

#[tokio::test]
async fn violation_free_transient_error_recovers_after_clean_shutdown_for_same_deployment_e2e() {
    let root = TempRoot::new();
    let server = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = server.local_addr.port();
    let mut ws = connect_ws(port).await;

    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let _ = next_capability_changed(&mut ws).await;
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let db = root.db();
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER transient_probe_block BEFORE INSERT ON personal_assist_safety_stops
             BEGIN SELECT 1; END;",
        )?)
    })
    .expect("inject transient read error");
    drop(db);

    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let ev = next_capability_changed(&mut ws).await;
    assert_eq!(ev["payload"], json!({}));

    let db = root.db();
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER transient_probe_block;")?))
        .expect("restore clean state");
    assert!(db.personal_safety_stops().expect("stops").is_empty());
    drop(db);

    assert_enable_conflicts(port, &root.settings()).await;
    server.shutdown().await;

    let restarted = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = restarted.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let (status, _) = request(
        port,
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    restarted.shutdown().await;
}

#[tokio::test]
async fn disable_transitions_never_auto_enable_after_unreleased_or_unarmed_error_and_unrelated_patch_keeps_flag()
 {
    let root = TempRoot::new();
    let server = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = server.local_addr.port();
    let (status, enabled) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");

    let (status, themed) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"theme": "dark"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{themed}");
    assert_eq!(
        themed["personalAssist"]["replyStyleEnabled"], true,
        "{themed}"
    );

    let db = root.db();
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER transient_unarmed_err BEFORE INSERT ON personal_assist_safety_stops
             BEGIN SELECT 1; END;",
        )?)
    })
    .expect("inject unarmed error");
    drop(db);

    let (status, snap) = request(port, Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.reply_style"],
        json!({"state": "unavailable", "reason": "disabled"})
    );

    let db = root.db();
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER transient_unarmed_err;")?))
        .expect("drop trigger");
    drop(db);
    server.shutdown().await;

    let after_unarmed_err =
        start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = after_unarmed_err.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    after_unarmed_err.shutdown().await;

    let unreleased = start(&root.0).await;
    assert_off(unreleased.local_addr.port(), &root.settings()).await;
    unreleased.shutdown().await;

    let redeployed = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    assert_routes_blocked(redeployed.local_addr.port()).await;
    redeployed.shutdown().await;
}

#[tokio::test]
async fn failed_disable_retries_cleanup_before_reenable_allows_access() {
    let root = TempRoot::new();
    let server = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = server.local_addr.port();
    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let db = root.db();
    let card = seed_open_card(&db, ACCOUNT, true);
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_disable_save BEFORE INSERT ON events
             BEGIN SELECT RAISE(ABORT, 'disable save failed'); END;
             CREATE TRIGGER fail_disable_cleanup BEFORE UPDATE ON personal_assist_exposures
             BEGIN SELECT RAISE(ABORT, 'cleanup blocked'); END;",
        )?)
    })
    .expect("inject disable failure");
    drop(db);

    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_routes_blocked(port).await;

    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "reply_style_unavailable");

    let db = root.db();
    db.with_conn(|conn| {
        Ok(conn
            .execute_batch("DROP TRIGGER fail_disable_save; DROP TRIGGER fail_disable_cleanup;")?)
    })
    .expect("clear triggers");
    drop(db);

    let (status, resp) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    let db = root.db();
    assert_eq!(card_state(&db, &card).0, "invalidated");
    assert!(draft_rows(&db).iter().all(|(_, _, has_body)| !has_body));
    drop(db);
    server.shutdown().await;
}

#[tokio::test]
async fn unarmed_forced_crash_never_auto_enables_and_failed_disable_stays_off_across_restart() {
    let root = TempRoot::new();
    let server = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = server.local_addr.port();
    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    server.abort_for_test().await;

    let restarted = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let port = restarted.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let db = root.db();
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_events_on_disable BEFORE INSERT ON events
             BEGIN SELECT RAISE(ABORT, 'events fail'); END;",
        )?)
    })
    .expect("inject events failure");
    drop(db);

    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    restarted.abort_for_test().await;

    let db = root.db();
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_events_on_disable;")?))
        .expect("drop trigger");
    drop(db);

    let after_failed_disable =
        start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    assert_routes_blocked(after_failed_disable.local_addr.port()).await;
    after_failed_disable.shutdown().await;
}

#[tokio::test]
async fn clean_restart_preserves_enabled_on_same_or_higher_revision_but_downgrade_or_unreleased_disables()
 {
    let root = TempRoot::new();

    let unreleased_initial = start(&root.0).await;
    unreleased_initial.shutdown().await;
    let db = root.db();
    let events_after_unreleased: i64 = db
        .with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?))
        .expect("count events");
    assert_eq!(events_after_unreleased, 0);
    drop(db);

    let d1 = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let (status, _) = request(
        d1.local_addr.port(),
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d1.shutdown().await;

    let d1_again = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    let (status, _) = request(
        d1_again.local_addr.port(),
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d1_again.shutdown().await;

    let d2 = start_released(&root.0, manifest_json("d2", 2, json!([]), json!([]))).await;
    let (status, _) = request(
        d2.local_addr.port(),
        Method::GET,
        "/api/personal-assist/context",
        &Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d2.shutdown().await;

    let d1_downgrade = start_released(&root.0, manifest_json("d1", 1, json!([]), json!([]))).await;
    assert_routes_blocked(d1_downgrade.local_addr.port()).await;
    d1_downgrade.shutdown().await;

    let d2_after_downgrade =
        start_released(&root.0, manifest_json("d2", 2, json!([]), json!([]))).await;
    let port = d2_after_downgrade.local_addr.port();
    assert_routes_blocked(port).await;
    let (status, _) = request(
        port,
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d2_after_downgrade.shutdown().await;

    let d2_mismatch =
        start_released(&root.0, manifest_json("d2-alt", 2, json!([]), json!([]))).await;
    assert_routes_blocked(d2_mismatch.local_addr.port()).await;
    d2_mismatch.shutdown().await;

    let d2_re = start_released(&root.0, manifest_json("d2", 2, json!([]), json!([]))).await;
    let (status, _) = request(
        d2_re.local_addr.port(),
        Method::PATCH,
        "/api/settings",
        &json!({"personalAssist": {"replyStyleEnabled": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    d2_re.shutdown().await;

    let unreleased_mid = start(&root.0).await;
    assert_off(unreleased_mid.local_addr.port(), &root.settings()).await;
    unreleased_mid.shutdown().await;

    let d2_after_unreleased =
        start_released(&root.0, manifest_json("d2", 2, json!([]), json!([]))).await;
    assert_routes_blocked(d2_after_unreleased.local_addr.port()).await;
    d2_after_unreleased.shutdown().await;
}
