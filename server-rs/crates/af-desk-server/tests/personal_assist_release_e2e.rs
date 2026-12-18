#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::DeskDb;
use af_desk_db::personal_assist::{FeedbackAction, SuggestionDecision};
use af_desk_db::personal_drafts::{DraftCompletion, DraftResult, DraftScope};
use af_desk_db::personal_safety::PersonalViolation;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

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
